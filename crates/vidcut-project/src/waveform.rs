const STEP: usize = 8;

const BUCKET: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Column {
    pub lo: f32,
    pub hi: f32,
    pub bands: [f32; 3],
}

impl Column {
    #[cfg(test)]
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            bands: [
                self.bands[0].max(other.bands[0]),
                self.bands[1].max(other.bands[1]),
                self.bands[2].max(other.bands[2]),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    lo: i8,
    hi: i8,
    bands: [u8; 3],
}

impl Bucket {
    pub const SILENT: Self = Self {
        lo: 0,
        hi: 0,
        bands: [0; 3],
    };

    pub fn of(lo: f32, hi: f32, bands: [f32; 3]) -> Self {
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        Self {
            lo: q(lo),
            hi: q(hi),
            bands: quantize_bands(bands),
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            bands: std::array::from_fn(|i| self.bands[i].max(other.bands[i])),
        }
    }

    fn column(self) -> Column {
        Column {
            lo: f32::from(self.lo) / 127.0,
            hi: f32::from(self.hi) / 127.0,
            bands: self.bands.map(|b| f32::from(b) / 255.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Lane {
    levels: Vec<Vec<Bucket>>,
}

impl Lane {
    fn new(buckets: Vec<Bucket>) -> Self {
        let mut levels = vec![buckets];
        while let Some(last) = levels.last().filter(|l| l.len() >= STEP) {
            let wider = (last.as_chunks::<STEP>().0.iter())
                .map(|part| part.iter().copied().fold(part[0], Bucket::merge))
                .collect();
            levels.push(wider);
        }
        Self { levels }
    }

    fn buckets(&self) -> &[Bucket] {
        &self.levels[0]
    }

    fn joined(lanes: &[&Self]) -> Vec<Bucket> {
        let len = lanes.iter().map(|l| l.buckets().len()).max().unwrap_or(0);
        let at = |k: usize| {
            lanes
                .iter()
                .filter_map(move |l| l.buckets().get(k).copied())
        };
        (0..len)
            .filter_map(|k| at(k).reduce(Bucket::merge))
            .collect()
    }

    fn over(&self, mut a: usize, mut b: usize) -> Option<Bucket> {
        let mut sum: Option<Bucket> = None;
        let mut add = |part: &[Bucket]| {
            sum = (part.iter().copied()).fold(sum, |sum, b| Some(sum.map_or(b, |s| s.merge(b))));
        };
        for level in &self.levels {
            let (x, y) = (a.next_multiple_of(STEP), b / STEP * STEP);
            if x >= y {
                add(level.get(a..b)?);
                break;
            }
            add(&level[a..x]);
            add(&level[y..b]);
            (a, b) = (x / STEP, y / STEP);
        }
        sum
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Packed {
    pub len: u32,
    pub coarse: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    per_second: u32,
    start: f64,
    mixed: Lane,
    channels: Vec<Lane>,
    pub sources: Vec<Waveform>,
}

impl Waveform {
    pub fn new(
        per_second: u32,
        start: f64,
        mixed: Vec<Bucket>,
        channels: Vec<Vec<Bucket>>,
    ) -> Self {
        Self {
            per_second,
            start,
            mixed: Lane::new(mixed),
            channels: channels.into_iter().map(Lane::new).collect(),
            sources: Vec::new(),
        }
    }

    pub fn channels(&self) -> usize {
        self.channels.len()
    }

    pub fn column(&self, a: f64, b: f64) -> Option<Column> {
        self.read(&self.mixed, a, b)
    }

    fn channel_range(&self, channel: usize, a: f64, b: f64) -> Option<(f32, f32)> {
        let c = self.channel_column(channel, a, b)?;
        Some((c.lo, c.hi))
    }

    pub fn channel_column(&self, channel: usize, a: f64, b: f64) -> Option<Column> {
        self.read(self.channels.get(channel)?, a, b)
    }

    pub fn channel_peak(&self, channel: usize, a: f64, b: f64) -> f32 {
        self.channel_range(channel, a, b)
            .map(|(lo, hi)| lo.abs().max(hi.abs()))
            .unwrap_or(0.0)
    }

    pub fn start(&self) -> f64 {
        self.start
    }

    pub fn per_second(&self) -> u32 {
        self.per_second
    }

    pub fn packed_size(&self, coarse: u32) -> usize {
        let levels = &self.mixed.levels;
        let first = (coarse as usize).min(levels.len() - 1);
        levels[first..].iter().map(Vec::len).sum::<usize>() * BUCKET
    }

    pub fn packed(&self, channels: &[u32], coarse: u32) -> Packed {
        let held = channels.iter();
        let held: Vec<&Lane> = held
            .filter_map(|&k| self.channels.get(k as usize))
            .collect();
        let joined;
        let lane = match held[..] {
            [only] => only,
            _ => {
                joined = Lane::new(Lane::joined(&held));
                &joined
            }
        };
        let coarse = coarse.min(lane.levels.len() as u32 - 1);
        let levels = &lane.levels[coarse as usize..];
        let mut bytes = Vec::with_capacity(self.packed_size(coarse));
        for b in levels.iter().flatten() {
            bytes.extend([b.lo as u8, b.hi as u8, b.bands[0], b.bands[1], b.bands[2]]);
        }
        Packed {
            len: levels[0].len() as u32,
            coarse,
            bytes,
        }
    }

    fn read(&self, lane: &Lane, a: f64, b: f64) -> Option<Column> {
        let rate = f64::from(self.per_second);
        let i = ((a - self.start) * rate).floor().max(0.0) as usize;
        let j = ((b - self.start) * rate).ceil().max(0.0) as usize;
        let j = j.min(lane.buckets().len());
        (i < j)
            .then(|| lane.over(i, j))
            .flatten()
            .map(Bucket::column)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"VCW4".to_vec();
        for w in std::iter::once(self).chain(&self.sources) {
            let own = w.own_bytes();
            out.extend_from_slice(&(own.len() as u32).to_le_bytes());
            out.extend_from_slice(&own);
        }
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let mut b = b.strip_prefix(b"VCW4")?;
        let mut all = Vec::new();
        while !b.is_empty() {
            let len = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
            all.push(Self::from_own(b.get(4..4 + len)?)?);
            b = &b[4 + len..];
        }
        let mut all = all.into_iter();
        let mut w = all.next()?;
        w.sources = all.collect();
        Some(w)
    }

    fn own_bytes(&self) -> Vec<u8> {
        let mixed = self.mixed.buckets();
        let parts: Vec<Bucket> = (mixed.iter().copied())
            .chain((0..mixed.len()).flat_map(|k| self.channels.iter().map(move |c| c.buckets()[k])))
            .collect();
        let mut out = Vec::with_capacity(16 + parts.len() * 5);
        out.extend_from_slice(&self.per_second.to_le_bytes());
        out.extend_from_slice(&(self.channels.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.start.to_le_bytes());
        out.extend(parts.iter().flat_map(|b| [b.lo as u8, b.hi as u8]));
        out.extend(parts.iter().flat_map(|b| b.bands));
        out
    }

    fn from_own(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        let ch = usize::from(u16::from_le_bytes(b[4..6].try_into().ok()?));
        let stride = 5 * (1 + ch);
        let body = &b[16..];
        if ch == 0 || !body.len().is_multiple_of(stride) {
            return None;
        }
        let buckets = body.len() / stride;
        let (peaks, bands) = body.split_at(buckets * (1 + ch) * 2);
        let parts: Vec<Bucket> = (peaks.as_chunks::<2>().0.iter())
            .zip(bands.as_chunks::<3>().0)
            .map(|(&[lo, hi], &bands)| Bucket {
                lo: lo as i8,
                hi: hi as i8,
                bands,
            })
            .collect();
        let (mixed, each) = parts.split_at(buckets);
        Some(Self {
            per_second: u32::from_le_bytes(b[0..4].try_into().ok()?),
            start: f64::from_le_bytes(b[8..16].try_into().ok()?),
            mixed: Lane::new(mixed.to_vec()),
            channels: (0..ch)
                .map(|c| Lane::new(each.iter().skip(c).step_by(ch).copied().collect()))
                .collect(),
            sources: Vec::new(),
        })
    }
}

fn quantize_bands(b: [f32; 3]) -> [u8; 3] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(b[0]), q(b[1]), q(b[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane(buckets: &[(i8, i8, [u8; 3])]) -> Lane {
        Lane::new(
            (buckets
                .iter()
                .copied()
                .map(|(lo, hi, bands)| Bucket { lo, hi, bands }))
            .collect(),
        )
    }

    #[test]
    fn vcw4_roundtrips_peaks_bands_and_sources() {
        let child = Waveform {
            per_second: 100,
            start: 0.25,
            mixed: lane(&[(-50, 80, [10, 40, 200]), (-120, 127, [240, 80, 15])]),
            channels: vec![
                lane(&[(-50, 80, [10, 40, 200]), (-120, 127, [240, 80, 15])]),
                lane(&[(-10, 20, [5, 10, 30]), (-60, 60, [100, 90, 80])]),
            ],
            sources: Vec::new(),
        };
        let parent = Waveform {
            sources: vec![child.clone()],
            ..child
        };
        let bytes = parent.to_bytes();
        assert!(bytes.starts_with(b"VCW4"));
        assert_eq!(Waveform::from_bytes(&bytes), Some(parent));
        let mut stale = bytes;
        stale[3] = b'3';
        assert_eq!(Waveform::from_bytes(&stale), None);
    }

    #[test]
    fn column_and_channel_column_merge_peaks_and_bands() {
        let w = Waveform {
            per_second: 10,
            start: 0.0,
            mixed: lane(&[(-64, 32, [255, 0, 51]), (-16, 127, [0, 204, 102])]),
            channels: vec![
                lane(&[(-64, 32, [255, 0, 51]), (-16, 127, [0, 204, 102])]),
                lane(&[(-10, 10, [10, 20, 30]), (-20, 40, [40, 50, 60])]),
            ],
            sources: Vec::new(),
        };
        let mono = w.column(0.0, 0.2).unwrap();
        assert_eq!(mono.lo, -64.0 / 127.0);
        assert_eq!(mono.hi, 1.0);
        assert_eq!(mono.bands, [1.0, 204.0 / 255.0, 102.0 / 255.0]);

        let merged = w
            .channel_column(0, 0.0, 0.1)
            .unwrap()
            .merge(w.channel_column(1, 0.0, 0.1).unwrap());
        assert_eq!(merged.lo, -64.0 / 127.0);
        assert_eq!(merged.hi, 32.0 / 127.0);
        assert_eq!(merged.bands, [1.0, 20.0 / 255.0, 51.0 / 255.0]);
    }
}
