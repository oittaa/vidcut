use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{
    DAMAGED_IN_A_ROW, DECODED, Decoder, Input, Reading, VideoDecoder, VideoReader, thread_name,
};
use crate::error::{Error, Result};
use crate::ffmpeg::{self, codec, ffi, format, frame};
use crate::pool::tasks::Ordered;
use vidcut_core::lru::Lru;

const IDLE: Duration = Duration::from_secs(10);

const DECODERS_KEPT: usize = 16;

fn in_flight() -> usize {
    crate::pool::threads_for(Reading::Stream)
}

fn stands_alone(source: &Input, params: &codec::Parameters) -> bool {
    if matches!(source, Input::Sequence { .. }) {
        return true;
    }
    // SAFETY: the parameters' own field; FFmpeg's static descriptor and codec, or null.
    unsafe {
        let id = (*params.as_ptr()).codec_id;
        let descriptor = ffi::avcodec_descriptor_get(id);
        let codec = ffi::avcodec_find_decoder(id);
        !descriptor.is_null()
            && (*descriptor).props & ffi::AV_CODEC_PROP_INTRA_ONLY != 0
            && !codec.is_null()
            && (*codec).capabilities & ffi::AV_CODEC_CAP_FRAME_THREADS as libc::c_int != 0
    }
}

pub(super) struct Kind {
    params: codec::Parameters,
    time_base: ffmpeg::Rational,
    raw: Option<super::RawInput>,
    hash: u64,
}

// SAFETY: only read once made.
unsafe impl Sync for Kind {}

unsafe fn raw_bytes<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        // SAFETY: caller ensures pointer and length come from FFmpeg's codec parameters.
        unsafe { std::slice::from_raw_parts(p, n) }
    }
}

unsafe fn extradata(p: &ffi::AVCodecParameters) -> &[u8] {
    // SAFETY: extradata pointer and size belong to p.
    unsafe { raw_bytes(p.extradata, usize::try_from(p.extradata_size).unwrap_or(0)) }
}

unsafe fn coded_side_data(p: &ffi::AVCodecParameters) -> Vec<(i32, &[u8])> {
    if p.coded_side_data.is_null() {
        return Vec::new();
    }
    let n = usize::try_from(p.nb_coded_side_data).unwrap_or(0);
    (0..n)
        .map(|i| {
            // SAFETY: i is within nb_coded_side_data for p.
            let sd = unsafe { &*p.coded_side_data.add(i) };
            // SAFETY: sd.data and sd.size belong to the side-data entry.
            (sd.type_ as i32, unsafe { raw_bytes(sd.data, sd.size) })
        })
        .collect()
}

fn hash_kind(
    params: &codec::Parameters,
    time_base: ffmpeg::Rational,
    raw: &Option<super::RawInput>,
) -> u64 {
    let mut h = DefaultHasher::new();
    (time_base.numerator(), time_base.denominator()).hash(&mut h);
    raw.hash(&mut h);
    // SAFETY: params' own fields and buffers, read only.
    unsafe {
        let a = &*params.as_ptr();
        (a.codec_type as i32).hash(&mut h);
        (a.codec_id as i32).hash(&mut h);
        a.codec_tag.hash(&mut h);
        a.format.hash(&mut h);
        a.bits_per_coded_sample.hash(&mut h);
        a.bits_per_raw_sample.hash(&mut h);
        a.profile.hash(&mut h);
        a.level.hash(&mut h);
        a.width.hash(&mut h);
        a.height.hash(&mut h);
        (a.sample_aspect_ratio.num, a.sample_aspect_ratio.den).hash(&mut h);
        (a.framerate.num, a.framerate.den).hash(&mut h);
        (a.field_order as i32).hash(&mut h);
        (a.color_range as i32).hash(&mut h);
        (a.color_primaries as i32).hash(&mut h);
        (a.color_trc as i32).hash(&mut h);
        (a.color_space as i32).hash(&mut h);
        (a.chroma_location as i32).hash(&mut h);
        a.video_delay.hash(&mut h);
        extradata(a).hash(&mut h);
        coded_side_data(a).hash(&mut h);
    }
    h.finish()
}

impl Kind {
    fn new(
        params: codec::Parameters,
        time_base: ffmpeg::Rational,
        raw: Option<super::RawInput>,
    ) -> Self {
        let hash = hash_kind(&params, time_base, &raw);
        Self {
            params,
            time_base,
            raw,
            hash,
        }
    }

    fn same(&self, other: &Kind) -> bool {
        // SAFETY: both parameters' own fields and data, read only.
        unsafe {
            let (a, b) = (&*self.params.as_ptr(), &*other.params.as_ptr());
            let ratio = |r: ffi::AVRational| (r.num, r.den);
            (self.time_base.numerator(), self.time_base.denominator())
                == (other.time_base.numerator(), other.time_base.denominator())
                && self.raw == other.raw
                && a.codec_type == b.codec_type
                && a.codec_id == b.codec_id
                && a.codec_tag == b.codec_tag
                && a.format == b.format
                && a.bits_per_coded_sample == b.bits_per_coded_sample
                && a.bits_per_raw_sample == b.bits_per_raw_sample
                && a.profile == b.profile
                && a.level == b.level
                && a.width == b.width
                && a.height == b.height
                && ratio(a.sample_aspect_ratio) == ratio(b.sample_aspect_ratio)
                && ratio(a.framerate) == ratio(b.framerate)
                && a.field_order == b.field_order
                && a.color_range == b.color_range
                && a.color_primaries == b.color_primaries
                && a.color_trc == b.color_trc
                && a.color_space == b.color_space
                && a.chroma_location == b.chroma_location
                && a.video_delay == b.video_delay
                && extradata(a) == extradata(b)
                && coded_side_data(a) == coded_side_data(b)
        }
    }

    fn open(&self) -> Result<VideoDecoder> {
        let mut ctx =
            codec::context::Context::from_parameters(self.params.clone()).map_err(|e| {
                Error::Ffmpeg {
                    context: "creating video decoder context".into(),
                    source: e,
                }
            })?;
        // SAFETY: the context isn't opened yet.
        unsafe { (*ctx.as_mut_ptr()).pkt_timebase = self.time_base.into() };
        crate::buffers::own(&mut ctx);
        ctx.set_threading(one_thread());
        let decoder =
            VideoDecoder::open_with_raw(ctx, None, self.raw.as_ref().map(|r| r.0.clone()))
                .map(VideoDecoder::whole_frames);
        crate::parts::decoder_opened(decoder, self.params.id(), "video")
    }

    fn restore(&self, decoder: &mut VideoDecoder) {
        // SAFETY: the parameters' fields, read; the opened context's, written between packets.
        unsafe {
            let p = &*self.params.as_ptr();
            let ctx = &mut *decoder.as_mut_ptr();
            ctx.color_primaries = p.color_primaries;
            ctx.color_trc = p.color_trc;
            ctx.colorspace = p.color_space;
            ctx.color_range = p.color_range;
            ctx.chroma_sample_location = p.chroma_location;
            ctx.sample_aspect_ratio = p.sample_aspect_ratio;
        }
    }
}

pub(super) fn one_thread() -> codec::threading::Config {
    codec::threading::Config {
        kind: codec::threading::Type::Frame,
        count: 1,
    }
}

struct Job {
    packet: ffmpeg::Packet,
    kind: Arc<Kind>,
}

enum Outcome {
    Frame(frame::Video),
    Damaged,
    Nothing,
    Failed(Error),
}

fn decode(decoder: &mut Option<VideoDecoder>, job: &Job) -> Outcome {
    let d = match decoder {
        Some(d) => d,
        None => match job.kind.open() {
            Ok(d) => decoder.insert(d),
            Err(e) => return Outcome::Failed(e),
        },
    };
    job.kind.restore(d);
    let mut frame = frame::Video::empty();
    let decoded = d
        .send_packet(&job.packet)
        .and_then(|()| d.receive_frame(&mut frame));
    d.flush();
    // SAFETY: the frame's own buffer, or null.
    let shared = unsafe {
        let buf = (*frame.as_ptr()).buf[0];
        !buf.is_null() && ffi::av_buffer_get_ref_count(buf) > 1
    };
    if shared {
        *decoder = None;
    }
    match decoded {
        Ok(()) => Outcome::Frame(frame),
        Err(ffmpeg::Error::InvalidData) => Outcome::Damaged,
        Err(
            ffmpeg::Error::Eof
            | ffmpeg::Error::Other {
                errno: ffmpeg::util::error::EAGAIN,
            },
        ) => Outcome::Nothing,
        Err(e) => Outcome::Failed(Error::Ffmpeg {
            context: "decoding video".into(),
            source: e,
        }),
    }
}

#[derive(Clone)]
struct Key(Arc<Kind>);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.0.hash == other.0.hash && self.0.same(&other.0))
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash.hash(state);
    }
}

thread_local! {
    static KEPT: RefCell<Lru<Key, (VideoDecoder, Instant), DECODERS_KEPT>> =
        const { RefCell::new(Lru::new()) };
}

fn evict_idle<K: Hash + Eq + Clone, V, const N: usize>(
    kept: &mut Lru<K, (V, Instant), N>,
    now: Instant,
) {
    while kept
        .iter()
        .next()
        .is_some_and(|(_, (_, used))| now.saturating_duration_since(*used) >= IDLE)
    {
        kept.pop_oldest();
    }
}

fn next_expiry<K, V, const N: usize>(kept: &Lru<K, (V, Instant), N>) -> Option<Instant> {
    kept.iter().next().map(|(_, (_, used))| *used + IDLE)
}

fn on_pool(job: Job) -> Outcome {
    KEPT.with_borrow_mut(|kept| {
        let key = Key(job.kind.clone());
        let mut decoder = kept.remove(&key).map(|(_, (d, _))| d);
        let had = decoder.is_some();
        let outcome = decode(&mut decoder, &job);
        if let Some(decoder) = decoder {
            kept.insert(key, (decoder, Instant::now()));
            if !had {
                crate::debug!(
                    "decoding",
                    "{}: keeps a decoder for frames that stand alone, {} ({} kept)",
                    thread_name(),
                    job.kind.params.id().name(),
                    kept.len()
                );
            }
        }
        outcome
    })
}

pub(crate) fn close_idle() -> Option<Instant> {
    KEPT.with_borrow_mut(|kept| {
        let before = kept.len();
        evict_idle(kept, Instant::now());
        if kept.len() < before {
            crate::debug!(
                "decoding",
                "{}: closed {} idle decoders for frames that stand alone ({} kept)",
                thread_name(),
                before - kept.len(),
                kept.len()
            );
        }
        next_expiry(kept)
    })
}

struct Times {
    faulty_pts: u64,
    faulty_dts: u64,
    last_pts: i64,
    last_dts: i64,
}

impl Times {
    fn new() -> Self {
        Self {
            faulty_pts: 0,
            faulty_dts: 0,
            last_pts: i64::MIN,
            last_dts: i64::MIN,
        }
    }

    fn flushed(&mut self) {
        self.last_pts = i64::MIN;
        self.last_dts = i64::MIN;
    }

    fn guess(&mut self, pts: Option<i64>, dts: Option<i64>) -> Option<i64> {
        if let Some(dts) = dts {
            self.faulty_dts += u64::from(dts <= self.last_dts);
            self.last_dts = dts;
        } else if let Some(pts) = pts {
            self.last_dts = pts;
        }
        if let Some(pts) = pts {
            self.faulty_pts += u64::from(pts <= self.last_pts);
            self.last_pts = pts;
        } else if let Some(dts) = dts {
            self.last_pts = dts;
        }
        match pts {
            Some(_) if self.faulty_pts <= self.faulty_dts || dts.is_none() => pts,
            _ => dts,
        }
    }
}

pub(super) struct Standalone {
    kind: Arc<Kind>,
    frames: Ordered<Job, Outcome>,
    own: Option<VideoDecoder>,
    times: Times,
}

impl Standalone {
    pub(super) fn for_stream(
        source: &Input,
        stream: &format::stream::Stream<'_>,
        reading: Reading,
    ) -> Option<Self> {
        let params = stream.parameters();
        (reading == Reading::Stream && stands_alone(source, &params)).then(|| Self {
            kind: Arc::new(Kind::new(
                params.clone(),
                stream.time_base(),
                source.raw_input(),
            )),
            frames: Ordered::new(on_pool),
            own: None,
            times: Times::new(),
        })
    }

    pub(super) fn flushed(&mut self) {
        self.frames.clear();
        self.times.flushed();
    }

    pub(super) fn note() -> String {
        format!("frames on the pool, {} in flight", in_flight())
    }
}

pub(super) fn decode_one(r: &mut VideoReader) -> Result<Option<frame::Video>> {
    let mut damaged = 0;
    loop {
        crate::cancel::stop()?;
        crate::first::wait()?;
        fill(r)?;
        let s = r.standalone.as_mut().expect("frames that stand alone");
        let own = &mut s.own;
        let taken = s
            .frames
            .take(|job| decode(own, &job), crate::cancel::stop)?;
        match taken {
            None => return Ok(None),
            Some(Outcome::Frame(mut f)) => {
                // SAFETY: the frame's own field.
                let dts = unsafe { (*f.as_ptr()).pkt_dts };
                let dts = (dts != ffi::AV_NOPTS_VALUE).then_some(dts);
                let pts = s.times.guess(f.pts(), dts);
                f.set_pts(pts);
                DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Ok(Some(f));
            }
            Some(Outcome::Damaged) if damaged < DAMAGED_IN_A_ROW => damaged += 1,
            Some(Outcome::Damaged) => {
                return Err(Error::Ffmpeg {
                    context: "decoding video".into(),
                    source: ffmpeg::Error::InvalidData,
                });
            }
            Some(Outcome::Nothing) => {}
            Some(Outcome::Failed(e)) => return Err(e),
        }
    }
}

fn fill(r: &mut VideoReader) -> Result<()> {
    let s = r.standalone.as_mut().expect("frames that stand alone");
    while s.frames.len() < in_flight() && !r.draining {
        let packet = match r.packet.take() {
            Some(p) => Some(p),
            None => loop {
                crate::cancel::stop()?;
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(r.input.as_mut().expect("ffmpeg input")) {
                    Ok(()) if packet.stream() == r.stream => break Some(packet),
                    Ok(()) => continue,
                    Err(ffmpeg::Error::Eof) => break None,
                    Err(e) => {
                        return Err(Error::Ffmpeg {
                            context: "reading packet".into(),
                            source: e,
                        });
                    }
                }
            },
        };
        match packet {
            Some(packet) => s.frames.push(Job {
                packet,
                kind: s.kind.clone(),
            }),
            None => r.draining = true,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{IDLE, Key, Kind, Times, evict_idle, next_expiry};
    use crate::ffmpeg::{self, codec};
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use vidcut_core::lru::Lru;

    fn hash_of(k: &Key) -> u64 {
        let mut h = DefaultHasher::new();
        k.hash(&mut h);
        h.finish()
    }

    #[test]
    fn a_frame_without_a_pts_takes_its_dts() {
        assert_eq!(Times::new().guess(None, Some(5)), Some(5));
    }

    #[test]
    fn dts_gone_back_more_often_than_pts_leave_the_pts() {
        let mut times = Times::new();
        times.guess(Some(10), Some(4));
        assert_eq!(times.guess(Some(11), Some(3)), Some(11));
    }

    #[test]
    fn pts_gone_back_more_often_than_dts_give_the_dts() {
        let mut times = Times::new();
        times.guess(Some(10), Some(1));
        assert_eq!(times.guess(Some(9), Some(2)), Some(2));
    }

    #[test]
    fn idle_decoders_leave_in_lru_order() {
        let base = Instant::now();
        let mut kept: Lru<u32, ((), Instant), 4> = Lru::new();
        kept.insert(1, ((), base));
        kept.insert(2, ((), base + Duration::from_secs(4)));
        kept.insert(3, ((), base + Duration::from_secs(8)));

        evict_idle(&mut kept, base + Duration::from_secs(11));
        assert_eq!(kept.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(
            next_expiry(&kept),
            Some(base + Duration::from_secs(4) + IDLE)
        );

        evict_idle(&mut kept, base + Duration::from_secs(20));
        assert!(kept.is_empty());
        assert_eq!(next_expiry(&kept), None);
    }

    #[test]
    fn equal_stream_kinds_share_key_and_hash() {
        crate::init();
        let a = Key(Arc::new(Kind::new(
            codec::Parameters::new(),
            ffmpeg::Rational(1, 24),
            None,
        )));
        let b = Key(Arc::new(Kind::new(
            codec::Parameters::new(),
            ffmpeg::Rational(1, 24),
            None,
        )));
        let c = Key(Arc::new(Kind::new(
            codec::Parameters::new(),
            ffmpeg::Rational(1, 30),
            None,
        )));
        assert!(a == b);
        assert_eq!(hash_of(&a), hash_of(&b));
        assert!(a != c);
    }
}
