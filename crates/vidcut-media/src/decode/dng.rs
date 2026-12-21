use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Default)]
pub(crate) struct BayerCache(Arc<Mutex<ByBytes<u64, Arc<BayerPlane>>>>);

impl BayerCache {
    pub(crate) fn get(&self, key: u64) -> Option<Arc<BayerPlaneHandle>> {
        let mut guard = self.0.lock().ok()?;
        guard
            .get(&key)
            .cloned()
            .map(|p| Arc::new(BayerPlaneHandle(p)))
    }

    fn insert(&self, key: u64, plane: Arc<BayerPlane>) {
        let bytes = plane.samples.len() * std::mem::size_of::<f32>();
        if let Ok(mut guard) = self.0.lock() {
            guard.insert(key, plane, bytes);
            guard.fit(RAW_BAYER_BYTES);
        }
    }
}

use vidcut_base::lru::ByBytes;
use vidcut_project::camera_raw::{
    CinemaDngSettings, DNG_DEFAULT_KELVIN, DngColorSpace, DngGamma, KELVIN_RANGE, RawColorScience,
    RawDecodeQuality, RawFormat, RawInfo, TINT_RANGE,
};
use vidcut_project::color_spaces::{self, Xy};
use vidcut_project::time::Rational;

use crate::ffmpeg::{ffi, format, frame};

const RAW_BAYER_BYTES: usize = 128 * 1024 * 1024;
const HEADROOM_GAIN: f64 = 2.15603;

const SOFT_CLIP_KNOTS: [(f64, f64); 21] = [
    (0.0000, 0.000000),
    (0.0050, 0.003939),
    (0.0100, 0.008293),
    (0.0200, 0.021020),
    (0.0250, 0.029024),
    (0.0500, 0.077097),
    (0.0900, 0.169610),
    (0.1000, 0.194932),
    (0.1500, 0.320719),
    (0.1800, 0.388079),
    (0.2000, 0.429383),
    (0.2500, 0.520696),
    (0.3000, 0.597198),
    (0.3600, 0.673455),
    (0.3750, 0.690348),
    (0.4500, 0.764061),
    (0.5000, 0.804860),
    (0.6000, 0.870786),
    (0.7500, 0.939857),
    (0.9000, 0.982658),
    (1.0000, 1.000000),
];

const D50_WHITE: Xy = [0.34567, 0.35850];
const D65_WHITE: Xy = [0.3127, 0.3290];
const P3_D60_WHITE: Xy = [0.32168, 0.33767];
const P3_PRIMARIES: [Xy; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];
const BMD_PRIMARIES: [Xy; 3] = [
    [0.7177215, 0.3171181],
    [0.2280410, 0.8615690],
    [0.1005841, -0.0820452],
];

const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_MODEL: u16 = 272;
const TAG_SUB_IFDS: u16 = 330;
const TAG_CFA_PATTERN: u16 = 33422;
const TAG_EXIF_IFD: u16 = 34665;
const TAG_ISO: u16 = 34855;
const TAG_DNG_VERSION: u16 = 50706;
const TAG_UNIQUE_CAMERA_MODEL: u16 = 50708;
const TAG_COLOR_MATRIX_1: u16 = 50721;
const TAG_COLOR_MATRIX_2: u16 = 50722;
const TAG_CAMERA_CALIB_1: u16 = 50723;
const TAG_CAMERA_CALIB_2: u16 = 50724;
const TAG_ANALOG_BALANCE: u16 = 50727;
const TAG_AS_SHOT_NEUTRAL: u16 = 50728;
const TAG_AS_SHOT_WHITE_XY: u16 = 50729;
const TAG_BASELINE_EXPOSURE: u16 = 50730;
const TAG_CALIB_ILLUM_1: u16 = 50778;
const TAG_CALIB_ILLUM_2: u16 = 50779;
const TAG_PROFILE_TONE_CURVE: u16 = 50940;
const TAG_FORWARD_MATRIX_1: u16 = 50964;
const TAG_FORWARD_MATRIX_2: u16 = 50965;
const TAG_TIME_CODES: u16 = 51043;
const TAG_FRAME_RATE: u16 = 51044;

const PHOTOMETRIC_CFA: u32 = 32803;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CfaPattern {
    Rggb,
    Bggr,
    Gbrg,
    Grbg,
}

impl CfaPattern {
    pub(crate) fn from_pixel(p: format::Pixel) -> Option<Self> {
        use format::Pixel as P;
        match p {
            P::BAYER_RGGB8 | P::BAYER_RGGB16LE | P::BAYER_RGGB16BE => Some(Self::Rggb),
            P::BAYER_BGGR8 | P::BAYER_BGGR16LE | P::BAYER_BGGR16BE => Some(Self::Bggr),
            P::BAYER_GBRG8 | P::BAYER_GBRG16LE | P::BAYER_GBRG16BE => Some(Self::Gbrg),
            P::BAYER_GRBG8 | P::BAYER_GRBG16LE | P::BAYER_GRBG16BE => Some(Self::Grbg),
            _ => None,
        }
    }

    fn from_bytes(b: [u8; 4]) -> Option<Self> {
        match b {
            [0, 1, 1, 2] => Some(Self::Rggb),
            [2, 1, 1, 0] => Some(Self::Bggr),
            [1, 2, 0, 1] => Some(Self::Gbrg),
            [1, 0, 2, 1] => Some(Self::Grbg),
            _ => None,
        }
    }

    #[inline]
    fn channel(self, x: usize, y: usize) -> usize {
        let idx = ((y & 1) << 1) | (x & 1);
        match self {
            Self::Rggb => [0, 1, 1, 2][idx],
            Self::Bggr => [2, 1, 1, 0][idx],
            Self::Gbrg => [1, 2, 0, 1][idx],
            Self::Grbg => [1, 0, 2, 1][idx],
        }
    }

    #[inline]
    fn red_on_row(self, y: usize) -> bool {
        match self {
            Self::Rggb | Self::Grbg => (y & 1) == 0,
            Self::Bggr | Self::Gbrg => (y & 1) == 1,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DngMeta {
    pub(crate) is_dng: bool,
    pub(crate) camera_model: Option<String>,
    pub(crate) cfa_pattern: Option<CfaPattern>,
    pub(crate) bits_per_sample: u16,
    pub(crate) color_matrix1: Option<[[f64; 3]; 3]>,
    pub(crate) color_matrix2: Option<[[f64; 3]; 3]>,
    pub(crate) camera_calibration1: Option<[[f64; 3]; 3]>,
    pub(crate) camera_calibration2: Option<[[f64; 3]; 3]>,
    pub(crate) forward_matrix1: Option<[[f64; 3]; 3]>,
    pub(crate) forward_matrix2: Option<[[f64; 3]; 3]>,
    pub(crate) analog_balance: [f64; 3],
    pub(crate) as_shot_neutral: Option<[f64; 3]>,
    pub(crate) as_shot_white_xy: Option<[f64; 2]>,
    pub(crate) baseline_exposure: f64,
    pub(crate) calibration_illuminant1: u16,
    pub(crate) calibration_illuminant2: u16,
    pub(crate) profile_tone_curve: Vec<(f64, f64)>,
    pub frame_rate: Option<Rational>,
    pub timecode: Option<String>,
    pub iso: Option<u32>,
}

impl Default for DngMeta {
    fn default() -> Self {
        Self {
            is_dng: false,
            camera_model: None,
            cfa_pattern: None,
            bits_per_sample: 16,
            color_matrix1: None,
            color_matrix2: None,
            camera_calibration1: None,
            camera_calibration2: None,
            forward_matrix1: None,
            forward_matrix2: None,
            analog_balance: [1.0, 1.0, 1.0],
            as_shot_neutral: None,
            as_shot_white_xy: None,
            baseline_exposure: 0.0,
            calibration_illuminant1: 21,
            calibration_illuminant2: 0,
            profile_tone_curve: Vec::new(),
            frame_rate: None,
            timecode: None,
            iso: None,
        }
    }
}

struct BayerPlane {
    width: usize,
    height: usize,
    cfa: CfaPattern,
    samples: Vec<f32>,
}

pub(crate) fn is_dng_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dng"))
}

pub(crate) fn is_bayer_pixel(p: format::Pixel) -> bool {
    CfaPattern::from_pixel(p).is_some()
}

pub(crate) fn parse_dng_meta(bytes: &[u8]) -> Option<DngMeta> {
    if bytes.len() < 8 {
        return None;
    }
    let le = match &bytes[0..4] {
        [b'I', b'I', 42, 0] => true,
        [b'M', b'M', 0, 42] => false,
        _ => return None,
    };
    let first_ifd = read_u32(bytes, 4, le)? as usize;
    let mut meta = DngMeta::default();
    let mut is_cfa = false;
    let mut sub_ifds = Vec::new();
    let mut exif_ifd = None;
    parse_ifd(
        bytes,
        first_ifd,
        le,
        &mut meta,
        &mut is_cfa,
        &mut sub_ifds,
        &mut exif_ifd,
    );
    for off in sub_ifds {
        let mut nested = Vec::new();
        let mut nested_exif = None;
        parse_ifd(
            bytes,
            off,
            le,
            &mut meta,
            &mut is_cfa,
            &mut nested,
            &mut nested_exif,
        );
    }
    if let Some(off) = exif_ifd {
        let mut nested = Vec::new();
        let mut nested_exif = None;
        parse_ifd(
            bytes,
            off,
            le,
            &mut meta,
            &mut is_cfa,
            &mut nested,
            &mut nested_exif,
        );
    }
    if meta.is_dng || (is_cfa && meta.cfa_pattern.is_some()) {
        meta.is_dng = true;
        Some(meta)
    } else {
        None
    }
}

pub(crate) fn probe_dng_file(path: &Path) -> Option<(DngMeta, RawInfo)> {
    let bytes = std::fs::read(path).ok()?;
    let meta = parse_dng_meta(&bytes)?;
    let info = raw_info_of(&meta);
    Some((meta, info))
}

pub(crate) fn raw_info_of(meta: &DngMeta) -> RawInfo {
    let (color_temp, tint) = as_shot_kelvin_tint(meta);
    let dng_default = CinemaDngSettings {
        exposure: 0.0,
        color_temp,
        tint,
        ..CinemaDngSettings::default()
    };
    RawInfo {
        format: RawFormat::CinemaDng,
        camera: meta.camera_model.clone(),
        color_science: Some(RawColorScience::Gen4),
        color_space: Some(DngColorSpace::Rec709.title().into()),
        gamma: Some(DngGamma::Rec709.title().into()),
        iso: meta.iso,
        iso_list: Vec::new(),
        exposure: 0.0,
        color_temp,
        tint,
        sidecar: false,
        dng_default: Some(dng_default),
        braw_default: None,
    }
}

pub(crate) fn strip_dng_wb_tags(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 8 {
        return None;
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    if read_u16(bytes, 2, le)? != 42 {
        return None;
    }
    let first_ifd = read_u32(bytes, 4, le)? as usize;
    let mut out = bytes.to_vec();
    let mut stack = vec![first_ifd];
    let mut visited = 0usize;
    let mut stripped = false;
    while let Some(off) = stack.pop() {
        visited += 1;
        if visited > 16 || off + 2 > out.len() {
            continue;
        }
        let Some(count) = read_u16(&out, off, le).map(usize::from) else {
            continue;
        };
        let end = off + 2 + count * 12 + 4;
        if count > 512 || end > out.len() {
            continue;
        }
        let mut kept: Vec<[u8; 12]> = Vec::with_capacity(count);
        for i in 0..count {
            let pos = off + 2 + i * 12;
            let Some(tag) = read_u16(&out, pos, le) else {
                continue;
            };
            if tag == TAG_SUB_IFDS {
                let typ = read_u16(&out, pos + 2, le).unwrap_or(0);
                let cnt = read_u32(&out, pos + 4, le).unwrap_or(0) as usize;
                let sub = read_u32_list(&out, typ, cnt, pos + 8, le);
                for s in sub {
                    stack.push(s as usize);
                }
            }
            if matches!(
                tag,
                TAG_COLOR_MATRIX_1
                    | TAG_COLOR_MATRIX_2
                    | TAG_CAMERA_CALIB_1
                    | TAG_CAMERA_CALIB_2
                    | TAG_ANALOG_BALANCE
                    | TAG_AS_SHOT_NEUTRAL
                    | TAG_AS_SHOT_WHITE_XY
                    | TAG_BASELINE_EXPOSURE
            ) {
                stripped = true;
                continue;
            }
            let mut entry = [0u8; 12];
            entry.copy_from_slice(&out[pos..pos + 12]);
            kept.push(entry);
        }
        let next_ifd = read_u32(&out, off + 2 + count * 12, le).unwrap_or(0);
        if next_ifd != 0 {
            stack.push(next_ifd as usize);
        }
        if kept.len() != count {
            let new_count = kept.len() as u16;
            let count_bytes = if le {
                new_count.to_le_bytes()
            } else {
                new_count.to_be_bytes()
            };
            out[off..off + 2].copy_from_slice(&count_bytes);
            for (i, entry) in kept.iter().enumerate() {
                let pos = off + 2 + i * 12;
                out[pos..pos + 12].copy_from_slice(entry);
            }
            let next_bytes = if le {
                next_ifd.to_le_bytes()
            } else {
                next_ifd.to_be_bytes()
            };
            let next_pos = off + 2 + kept.len() * 12;
            out[next_pos..next_pos + 4].copy_from_slice(&next_bytes);
        }
    }
    stripped.then_some(out)
}

pub(crate) fn packet_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (bytes.len() / 4096).max(1);
    let mut i = 0;
    while i < bytes.len() {
        h ^= u64::from(bytes[i]);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += step;
    }
    h ^ (bytes.len() as u64)
}

pub(crate) fn cached_bayer_plane(cache: &BayerCache, key: u64) -> Option<Arc<BayerPlaneHandle>> {
    cache.get(key)
}

pub(crate) struct BayerPlaneHandle(Arc<BayerPlane>);

fn extract_and_cache_bayer(
    frame: &frame::Video,
    meta: &DngMeta,
    key: u64,
    cache: &BayerCache,
) -> Option<Arc<BayerPlaneHandle>> {
    let cfa = meta
        .cfa_pattern
        .or_else(|| CfaPattern::from_pixel(frame.format()))?;
    let plane = Arc::new(extract_bayer_plane(frame, cfa)?);
    cache.insert(key, Arc::clone(&plane));
    Some(Arc::new(BayerPlaneHandle(plane)))
}

pub(crate) fn develop_from_frame(
    bayer: &frame::Video,
    meta: &DngMeta,
    quality: RawDecodeQuality,
    settings: &CinemaDngSettings,
    cache_key: Option<u64>,
    cache: &BayerCache,
) -> Option<frame::Video> {
    let plane = if let Some(key) = cache_key {
        if let Some(hit) = cached_bayer_plane(cache, key) {
            Arc::clone(&hit.0)
        } else {
            Arc::clone(&extract_and_cache_bayer(bayer, meta, key, cache)?.0)
        }
    } else {
        let cfa = meta
            .cfa_pattern
            .or_else(|| CfaPattern::from_pixel(bayer.format()))?;
        Arc::new(extract_bayer_plane(bayer, cfa)?)
    };
    let mut out = develop_plane(&plane, meta, quality, settings)?;
    copy_frame_timing(bayer, &mut out);
    Some(out)
}

pub(crate) fn develop_cached(
    handle: &BayerPlaneHandle,
    meta: &DngMeta,
    quality: RawDecodeQuality,
    settings: &CinemaDngSettings,
) -> Option<frame::Video> {
    develop_plane(&handle.0, meta, quality, settings)
}

fn copy_frame_timing(src: &frame::Video, dst: &mut frame::Video) {
    // SAFETY: copying timestamp metadata fields between two valid frames.
    unsafe {
        let s = &*src.as_ptr();
        let d = &mut *dst.as_mut_ptr();
        d.pts = s.pts;
        d.pkt_dts = s.pkt_dts;
        d.duration = s.duration;
        d.best_effort_timestamp = s.best_effort_timestamp;
        d.sample_aspect_ratio = s.sample_aspect_ratio;
    }
}

fn extract_bayer_plane(frame: &frame::Video, cfa: CfaPattern) -> Option<BayerPlane> {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    if w < 2 || h < 2 {
        return None;
    }
    let stride = frame.stride(0);
    let data = frame.data(0);
    let pix = frame.format();
    let mut samples = vec![0.0f32; w * h];
    use format::Pixel as P;
    match pix {
        P::BAYER_RGGB16LE | P::BAYER_BGGR16LE | P::BAYER_GBRG16LE | P::BAYER_GRBG16LE => {
            let inv = 1.0f32 / 65535.0;
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 2];
                let dst = &mut samples[y * w..(y + 1) * w];
                for x in 0..w {
                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]);
                    dst[x] = f32::from(v) * inv;
                }
            }
        }
        P::BAYER_RGGB16BE | P::BAYER_BGGR16BE | P::BAYER_GBRG16BE | P::BAYER_GRBG16BE => {
            let inv = 1.0f32 / 65535.0;
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 2];
                let dst = &mut samples[y * w..(y + 1) * w];
                for x in 0..w {
                    let v = u16::from_be_bytes([row[x * 2], row[x * 2 + 1]]);
                    dst[x] = f32::from(v) * inv;
                }
            }
        }
        P::BAYER_RGGB8 | P::BAYER_BGGR8 | P::BAYER_GBRG8 | P::BAYER_GRBG8 => {
            let inv = 1.0f32 / 255.0;
            for y in 0..h {
                let row = &data[y * stride..y * stride + w];
                let dst = &mut samples[y * w..(y + 1) * w];
                for x in 0..w {
                    dst[x] = f32::from(row[x]) * inv;
                }
            }
        }
        _ => return None,
    }
    Some(BayerPlane {
        width: w,
        height: h,
        cfa,
        samples,
    })
}

fn develop_plane(
    plane: &BayerPlane,
    meta: &DngMeta,
    quality: RawDecodeQuality,
    settings: &CinemaDngSettings,
) -> Option<frame::Video> {
    let quality = quality.for_format(RawFormat::CinemaDng);
    let (out_w, out_h, mut rgb) = match quality {
        RawDecodeQuality::Full => {
            let rgb = demosaic_mhc(&plane.samples, plane.width, plane.height, plane.cfa);
            (plane.width, plane.height, rgb)
        }
        RawDecodeQuality::Half => {
            demosaic_box(&plane.samples, plane.width, plane.height, plane.cfa, 2)
        }
        RawDecodeQuality::Quarter | RawDecodeQuality::Eighth => {
            demosaic_box(&plane.samples, plane.width, plane.height, plane.cfa, 4)
        }
    };
    if out_w == 0 || out_h == 0 {
        return None;
    }

    let (cam_to_target, wb) = build_color_pipeline(meta, settings);
    let exp_gain = 2.0f64.powf(settings.exposure);
    let use_profile_curve = settings.apply_pre_tone_curve && meta.profile_tone_curve.len() >= 2;
    let use_soft_clip = settings.apply_pre_tone_curve || settings.apply_soft_clip;
    let profile_spline = if use_profile_curve {
        Some(Spline::new(&meta.profile_tone_curve))
    } else {
        None
    };
    let soft_clip_spline = default_soft_clip_spline();

    let mat = [
        [
            cam_to_target[0][0] as f32,
            cam_to_target[0][1] as f32,
            cam_to_target[0][2] as f32,
        ],
        [
            cam_to_target[1][0] as f32,
            cam_to_target[1][1] as f32,
            cam_to_target[1][2] as f32,
        ],
        [
            cam_to_target[2][0] as f32,
            cam_to_target[2][1] as f32,
            cam_to_target[2][2] as f32,
        ],
    ];
    let wb32 = [wb[0] as f32, wb[1] as f32, wb[2] as f32];
    let exp32 = exp_gain as f32;
    let headroom32 = HEADROOM_GAIN as f32;
    let hl_rec = settings.highlight_recovery;
    let gamma = settings.gamma;

    let has_tone = settings.lift != 0.0
        || settings.gain != 0.0
        || settings.contrast != 0.0
        || settings.highlights != 0.0
        || settings.shadows != 0.0
        || settings.color_boost != 0.0
        || settings.saturation != 0.0;

    for px in rgb.as_chunks_mut::<3>().0 {
        let mut r = px[0];
        let mut g = px[1];
        let mut b = px[2];
        if hl_rec {
            let (nr, ng, nb) = recover_highlights(r, g, b, wb32);
            r = nr;
            g = ng;
            b = nb;
        } else {
            r *= wb32[0];
            g *= wb32[1];
            b *= wb32[2];
        }
        r *= exp32;
        g *= exp32;
        b *= exp32;

        let mut tr = mat[0][0] * r + mat[0][1] * g + mat[0][2] * b;
        let mut tg = mat[1][0] * r + mat[1][1] * g + mat[1][2] * b;
        let mut tb = mat[2][0] * r + mat[2][1] * g + mat[2][2] * b;

        if use_soft_clip {
            let sp = profile_spline.as_ref().unwrap_or(soft_clip_spline);
            tr = sp.eval(tr.max(0.0) as f64) as f32;
            tg = sp.eval(tg.max(0.0) as f64) as f32;
            tb = sp.eval(tb.max(0.0) as f64) as f32;
        } else {
            tr *= headroom32;
            tg *= headroom32;
            tb *= headroom32;
        }

        tr = apply_dng_gamma(tr, gamma);
        tg = apply_dng_gamma(tg, gamma);
        tb = apply_dng_gamma(tb, gamma);

        if has_tone {
            let (ar, ag, ab) = apply_dng_sliders([tr, tg, tb], settings);
            tr = ar;
            tg = ag;
            tb = ab;
        }

        px[0] = tr;
        px[1] = tg;
        px[2] = tb;
    }

    if settings.midtone_detail != 0.0 || settings.sharpness > 0.0 {
        apply_spatial_filters(
            &mut rgb,
            out_w,
            out_h,
            settings.midtone_detail,
            settings.sharpness,
        );
    }

    let mut out = frame::Video::new(format::Pixel::RGBAF32LE, out_w as u32, out_h as u32);
    let stride = out.stride(0);
    let dst_bytes = out.data_mut(0);
    for y in 0..out_h {
        let src_row = &rgb[y * out_w * 3..(y + 1) * out_w * 3];
        let dst_row = &mut dst_bytes[y * stride..y * stride + out_w * 16];
        for x in 0..out_w {
            let s = &src_row[x * 3..x * 3 + 3];
            let d = &mut dst_row[x * 16..x * 16 + 16];
            d[0..4].copy_from_slice(&s[0].to_le_bytes());
            d[4..8].copy_from_slice(&s[1].to_le_bytes());
            d[8..12].copy_from_slice(&s[2].to_le_bytes());
            d[12..16].copy_from_slice(&1.0f32.to_le_bytes());
        }
    }
    // SAFETY: setting color metadata on a freshly allocated frame owned by this function.
    unsafe {
        let raw = &mut *out.as_mut_ptr();
        raw.color_range = ffi::AVColorRange::AVCOL_RANGE_JPEG;
        raw.colorspace = ffi::AVColorSpace::AVCOL_SPC_RGB;
        raw.color_primaries = ffi::AVColorPrimaries::AVCOL_PRI_BT709;
        raw.color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
    }
    Some(out)
}

fn recover_highlights(r: f32, g: f32, b: f32, wb: [f32; 3]) -> (f32, f32, f32) {
    let thresh = 0.985f32;
    let cr = r >= thresh;
    let cg = g >= thresh;
    let cb = b >= thresh;
    let wr = r * wb[0];
    let wg = g * wb[1];
    let wbv = b * wb[2];
    let clipped = u8::from(cr) + u8::from(cg) + u8::from(cb);
    if clipped == 0 {
        return (wr, wg, wbv);
    }
    let peak = wr.max(wg).max(wbv);
    if clipped == 3 {
        return (peak, peak, peak);
    }
    let unclipped_max = [(!cr, wr), (!cg, wg), (!cb, wbv)]
        .into_iter()
        .filter(|(ok, _)| *ok)
        .map(|(_, v)| v)
        .fold(0.0f32, f32::max);
    let clip_ratio = ((r.max(g).max(b) - thresh) / (1.0 - thresh)).clamp(0.0, 1.0);
    let target = peak.max(unclipped_max);
    let mix = |v: f32, is_clipped: bool| {
        if is_clipped {
            v + (target - v) * clip_ratio
        } else {
            v + (target - v) * (clip_ratio * 0.5)
        }
    };
    (mix(wr, cr), mix(wg, cg), mix(wbv, cb))
}

fn demosaic_mhc(bayer: &[f32], w: usize, h: usize, cfa: CfaPattern) -> Vec<f32> {
    let mut rgb = vec![0.0f32; w * h * 3];
    let at = |x: isize, y: isize| -> f32 {
        let cx = x.clamp(0, w as isize - 1) as usize;
        let cy = y.clamp(0, h as isize - 1) as usize;
        bayer[cy * w + cx]
    };
    for y in 0..h {
        let yi = y as isize;
        let red_row = cfa.red_on_row(y);
        for x in 0..w {
            let xi = x as isize;
            let c = at(xi, yi);
            let ch = cfa.channel(x, y);
            let (r, g, b) = match ch {
                0 | 2 => {
                    let g_val = (4.0 * c
                        + 2.0
                            * (at(xi - 1, yi) + at(xi + 1, yi) + at(xi, yi - 1) + at(xi, yi + 1))
                        - (at(xi - 2, yi) + at(xi + 2, yi) + at(xi, yi - 2) + at(xi, yi + 2)))
                        * 0.125;
                    let opp = (6.0 * c
                        + 2.0
                            * (at(xi - 1, yi - 1)
                                + at(xi + 1, yi - 1)
                                + at(xi - 1, yi + 1)
                                + at(xi + 1, yi + 1))
                        - 1.5
                            * (at(xi - 2, yi) + at(xi + 2, yi) + at(xi, yi - 2) + at(xi, yi + 2)))
                        * 0.125;
                    if ch == 0 {
                        (c, g_val.max(0.0), opp.max(0.0))
                    } else {
                        (opp.max(0.0), g_val.max(0.0), c)
                    }
                }
                _ => {
                    let horiz = (5.0 * c + 4.0 * (at(xi - 1, yi) + at(xi + 1, yi))
                        - (at(xi - 2, yi)
                            + at(xi + 2, yi)
                            + at(xi - 1, yi - 1)
                            + at(xi + 1, yi - 1)
                            + at(xi - 1, yi + 1)
                            + at(xi + 1, yi + 1))
                        + 0.5 * (at(xi, yi - 2) + at(xi, yi + 2)))
                        * 0.125;
                    let vert = (5.0 * c + 4.0 * (at(xi, yi - 1) + at(xi, yi + 1))
                        - (at(xi, yi - 2)
                            + at(xi, yi + 2)
                            + at(xi - 1, yi - 1)
                            + at(xi + 1, yi - 1)
                            + at(xi - 1, yi + 1)
                            + at(xi + 1, yi + 1))
                        + 0.5 * (at(xi - 2, yi) + at(xi + 2, yi)))
                        * 0.125;
                    if red_row {
                        (horiz.max(0.0), c, vert.max(0.0))
                    } else {
                        (vert.max(0.0), c, horiz.max(0.0))
                    }
                }
            };
            let idx = (y * w + x) * 3;
            rgb[idx] = r;
            rgb[idx + 1] = g;
            rgb[idx + 2] = b;
        }
    }
    rgb
}

fn demosaic_box(
    bayer: &[f32],
    w: usize,
    h: usize,
    cfa: CfaPattern,
    step: usize,
) -> (usize, usize, Vec<f32>) {
    let ow = (w / step).max(1);
    let oh = (h / step).max(1);
    let mut rgb = vec![0.0f32; ow * oh * 3];
    for oy in 0..oh {
        let y0 = oy * step;
        let y1 = (y0 + step).min(h);
        for ox in 0..ow {
            let x0 = ox * step;
            let x1 = (x0 + step).min(w);
            let mut sum = [0.0f32; 3];
            let mut cnt = [0u32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let ch = cfa.channel(x, y);
                    sum[ch] += bayer[y * w + x];
                    cnt[ch] += 1;
                }
            }
            let idx = (oy * ow + ox) * 3;
            for c in 0..3 {
                rgb[idx + c] = if cnt[c] > 0 {
                    sum[c] / cnt[c] as f32
                } else {
                    0.0
                };
            }
        }
    }
    (ow, oh, rgb)
}

fn apply_dng_gamma(x: f32, gamma: DngGamma) -> f32 {
    match gamma {
        DngGamma::Linear => x,
        DngGamma::Rec709 => {
            if x < 0.018 {
                4.5 * x
            } else {
                1.099 * x.powf(0.45) - 0.099
            }
        }
        DngGamma::Gamma24 => {
            if x <= 0.0 {
                0.0
            } else {
                x.powf(1.0 / 2.4)
            }
        }
        DngGamma::Gamma26 => {
            if x <= 0.0 {
                0.0
            } else {
                x.powf(1.0 / 2.6)
            }
        }
        DngGamma::Srgb => {
            if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            }
        }
        DngGamma::BlackmagicDesignFilm => bmd_film_gen5_oetf(x),
        DngGamma::BlackmagicDesignVideo => {
            let v = x.max(0.0);
            let knee = v / (v + 0.25) * 1.25;
            if knee < 0.018 {
                4.5 * knee
            } else {
                1.099 * knee.powf(0.45) - 0.099
            }
        }
    }
}

fn bmd_film_gen5_oetf(x: f32) -> f32 {
    let a = 0.086_928_76f32;
    let b = 0.005_494_072_4f32;
    let c = 0.530_013_3f32;
    let d = 8.283_606f32;
    let e = 0.092_465_75f32;
    let cut = 0.005f32;
    if x < cut {
        d * x + e
    } else {
        a * (x + b).ln() + c
    }
}

fn apply_dng_sliders(mut rgb: [f32; 3], s: &CinemaDngSettings) -> (f32, f32, f32) {
    let lift = (s.lift / 100.0) as f32 * 0.25;
    let gain = 1.0 + (s.gain / 100.0) as f32;
    let contrast = (s.contrast / 100.0) as f32;
    let highlights = (s.highlights / 100.0) as f32;
    let shadows = (s.shadows / 100.0) as f32;

    if lift != 0.0 || gain != 1.0 {
        for c in &mut rgb {
            *c = (*c + lift * (1.0 - *c)) * gain;
        }
    }
    if contrast != 0.0 {
        let slope = 2.0f32.powf(contrast);
        for c in &mut rgb {
            *c = (*c - 0.5) * slope + 0.5;
        }
    }
    if highlights != 0.0 || shadows != 0.0 {
        let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let yc = y.clamp(0.0, 1.0);
        let hi_w = (yc * yc).clamp(0.0, 1.0);
        let sh_w = ((1.0 - yc) * (1.0 - yc)).clamp(0.0, 1.0);
        let delta = highlights * 0.25 * hi_w + shadows * 0.25 * sh_w;
        for c in &mut rgb {
            *c += delta;
        }
    }
    if s.color_boost != 0.0 || s.saturation != 0.0 {
        let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let sat_scale = (1.0 + (s.saturation / 100.0) as f32).max(0.0);
        let boost = (s.color_boost / 100.0) as f32;
        let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
        let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
        let chroma = (max_c - min_c).clamp(0.0, 1.0);
        let boost_scale = (1.0 + boost * (1.0 - chroma)).max(0.0);
        let total = sat_scale * boost_scale;
        for c in &mut rgb {
            *c = y + (*c - y) * total;
        }
    }
    (rgb[0], rgb[1], rgb[2])
}

fn apply_spatial_filters(rgb: &mut [f32], w: usize, h: usize, midtone: f64, sharpness: f64) {
    if w < 3 || h < 3 {
        return;
    }
    let orig = rgb.to_vec();
    let sharp_amt = ((sharpness / 100.0) * 0.6) as f32;
    let mid_amt = ((midtone / 100.0) * 0.5) as f32;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let idx = (y * w + x) * 3;
            let mut blur = [0.0f32; 3];
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    let ni = ((y as isize + dy) as usize * w + (x as isize + dx) as usize) * 3;
                    blur[0] += orig[ni];
                    blur[1] += orig[ni + 1];
                    blur[2] += orig[ni + 2];
                }
            }
            for b in &mut blur {
                *b *= 1.0 / 9.0;
            }
            let detail = [
                orig[idx] - blur[0],
                orig[idx + 1] - blur[1],
                orig[idx + 2] - blur[2],
            ];
            let y_val = (0.2126 * orig[idx] + 0.7152 * orig[idx + 1] + 0.0722 * orig[idx + 2])
                .clamp(0.0, 1.0);
            let mid_w = 4.0 * y_val * (1.0 - y_val);
            let gain = sharp_amt + mid_amt * mid_w;
            rgb[idx] = orig[idx] + detail[0] * gain;
            rgb[idx + 1] = orig[idx + 1] + detail[1] * gain;
            rgb[idx + 2] = orig[idx + 2] + detail[2] * gain;
        }
    }
}

fn build_color_pipeline(meta: &DngMeta, settings: &CinemaDngSettings) -> ([[f64; 3]; 3], [f64; 3]) {
    let wb_xy = kelvin_tint_to_xy(settings.color_temp, settings.tint);
    let cm = interpolated_color_matrix(meta, settings.color_temp);
    let ab_cc = mat_mul(
        diag(meta.analog_balance),
        interpolated_calib(meta, settings.color_temp),
    );
    let xyz_to_cam = mat_mul(ab_cc, cm);
    let wb_xyz = xy_to_xyz(wb_xy);
    let (cam_neutral, wb_xy) = if settings.white_balance
        == vidcut_project::camera_raw::WhiteBalancePreset::AsShot
        && let Some(asn) = meta.as_shot_neutral
    {
        let inv = mat_inv(xyz_to_cam).unwrap_or(IDENTITY);
        let xyz = mat_vec(inv, asn);
        let sum = xyz[0] + xyz[1] + xyz[2];
        let xy = if sum > 1e-9 {
            [xyz[0] / sum, xyz[1] / sum]
        } else {
            wb_xy
        };
        (asn, xy)
    } else {
        (mat_vec(xyz_to_cam, wb_xyz), wb_xy)
    };
    let max_n = cam_neutral[0]
        .max(cam_neutral[1])
        .max(cam_neutral[2])
        .max(1e-6);
    let wb = [
        max_n / cam_neutral[0].max(1e-6),
        max_n / cam_neutral[1].max(1e-6),
        max_n / cam_neutral[2].max(1e-6),
    ];

    let xyz_d50_to_target = target_from_xyz_d50(settings.color_space);
    let has_fm = interpolated_forward_matrix(meta, settings.color_temp).is_some();
    let cam_to_xyz_d50 = if let Some(fm) = interpolated_forward_matrix(meta, settings.color_temp) {
        let inv_ab_cc = mat_inv(ab_cc).unwrap_or(IDENTITY);
        mat_mul(fm, inv_ab_cc)
    } else {
        let inv_cm = mat_inv(xyz_to_cam).unwrap_or(IDENTITY);
        let adapt = chromatic_adaptation(wb_xy, D50_WHITE);
        mat_mul(adapt, inv_cm)
    };
    let raw_to_target = mat_mul(xyz_d50_to_target, cam_to_xyz_d50);
    let post_wb = if has_fm {
        raw_to_target
    } else {
        let undo_wb = diag([1.0 / wb[0], 1.0 / wb[1], 1.0 / wb[2]]);
        mat_mul(raw_to_target, undo_wb)
    };
    let white_after_wb = [max_n, max_n, max_n];
    let mapped_neutral = mat_vec(post_wb, white_after_wb);
    let norm = [
        if mapped_neutral[0].abs() > 1e-6 {
            max_n / mapped_neutral[0]
        } else {
            1.0
        },
        if mapped_neutral[1].abs() > 1e-6 {
            max_n / mapped_neutral[1]
        } else {
            1.0
        },
        if mapped_neutral[2].abs() > 1e-6 {
            max_n / mapped_neutral[2]
        } else {
            1.0
        },
    ];
    let balanced = mat_mul(diag(norm), post_wb);
    let base_gain = 2.0f64.powf(meta.baseline_exposure);
    let scaled = scale_mat(balanced, base_gain);
    (scaled, wb)
}

fn target_from_xyz_d50(space: DngColorSpace) -> [[f64; 3]; 3] {
    let (primaries, white) = match space {
        DngColorSpace::Rec709 => (color_spaces::BT709, D65_WHITE),
        DngColorSpace::P3D60 => (P3_PRIMARIES, P3_D60_WHITE),
        DngColorSpace::BlackmagicDesign => (BMD_PRIMARIES, D65_WHITE),
    };
    let to_xyz = color_spaces::to_xyz(primaries, white);
    let xyz_to_rgb = mat_inv(to_xyz).unwrap_or(IDENTITY);
    let adapt = chromatic_adaptation(D50_WHITE, white);
    mat_mul(xyz_to_rgb, adapt)
}

fn as_shot_kelvin_tint(meta: &DngMeta) -> (f64, f64) {
    if let Some(xy) = meta.as_shot_white_xy {
        return xy_to_kelvin_tint(xy);
    }
    let Some(neutral) = meta.as_shot_neutral else {
        return (DNG_DEFAULT_KELVIN, 0.0);
    };
    let mut xy = D50_WHITE;
    for _ in 0..8 {
        let (k, _) = xy_to_kelvin_tint(xy);
        let cm = interpolated_color_matrix(meta, k);
        let ab_cc = mat_mul(diag(meta.analog_balance), interpolated_calib(meta, k));
        let xyz_to_cam = mat_mul(ab_cc, cm);
        let inv = mat_inv(xyz_to_cam).unwrap_or(IDENTITY);
        let xyz = mat_vec(inv, neutral);
        let sum = xyz[0] + xyz[1] + xyz[2];
        if sum <= 1e-9 {
            break;
        }
        let next = [xyz[0] / sum, xyz[1] / sum];
        if (next[0] - xy[0]).abs() + (next[1] - xy[1]).abs() < 1e-7 {
            xy = next;
            break;
        }
        xy = next;
    }
    xy_to_kelvin_tint(xy)
}

fn illuminant_cct(code: u16) -> f64 {
    match code {
        1 | 4 | 9 => 5500.0,
        2 => 4200.0,
        3 | 17 => 2856.0,
        10 => 6500.0,
        11 => 7500.0,
        18 => 4874.0,
        19 => 6774.0,
        20 => 5503.0,
        21 => 6504.0,
        22 => 7504.0,
        23 => 5003.0,
        24 => 3200.0,
        _ => 6504.0,
    }
}

fn interp_weight(meta: &DngMeta, cct: f64) -> Option<f64> {
    if meta.calibration_illuminant2 == 0 {
        return None;
    }
    let t1 = illuminant_cct(meta.calibration_illuminant1);
    let t2 = illuminant_cct(meta.calibration_illuminant2);
    if (t1 - t2).abs() < 1.0 {
        return None;
    }
    let inv = 1.0 / cct.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
    let inv1 = 1.0 / t1;
    let inv2 = 1.0 / t2;
    Some(((inv - inv1) / (inv2 - inv1)).clamp(0.0, 1.0))
}

fn interpolated_color_matrix(meta: &DngMeta, cct: f64) -> [[f64; 3]; 3] {
    let m1 = meta.color_matrix1.unwrap_or_else(default_xyz_d50_to_srgb);
    let Some(m2) = meta.color_matrix2 else {
        return m1;
    };
    let Some(g) = interp_weight(meta, cct) else {
        return m1;
    };
    lerp_mat(m1, m2, g)
}

fn interpolated_calib(meta: &DngMeta, cct: f64) -> [[f64; 3]; 3] {
    let c1 = meta.camera_calibration1.unwrap_or(IDENTITY);
    let Some(c2) = meta.camera_calibration2 else {
        return c1;
    };
    let Some(g) = interp_weight(meta, cct) else {
        return c1;
    };
    lerp_mat(c1, c2, g)
}

fn interpolated_forward_matrix(meta: &DngMeta, cct: f64) -> Option<[[f64; 3]; 3]> {
    let f1 = meta.forward_matrix1?;
    let Some(f2) = meta.forward_matrix2 else {
        return Some(f1);
    };
    let Some(g) = interp_weight(meta, cct) else {
        return Some(f1);
    };
    Some(lerp_mat(f1, f2, g))
}

fn default_xyz_d50_to_srgb() -> [[f64; 3]; 3] {
    target_from_xyz_d50(DngColorSpace::Rec709)
}

fn kelvin_tint_to_xy(kelvin: f64, tint: f64) -> Xy {
    let t = kelvin.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
    let base = cct_to_xy_locus(t);
    let (u, v) = xy_to_uv(base);
    let delta = (t * 0.01).max(10.0);
    let (u1, v1) = xy_to_uv(cct_to_xy_locus((t - delta).max(1667.0)));
    let (u2, v2) = xy_to_uv(cct_to_xy_locus(t + delta));
    let du = u2 - u1;
    let dv = v2 - v1;
    let len = (du * du + dv * dv).sqrt().max(1e-9);
    let nx = -dv / len;
    let ny = du / len;
    let shift = -tint / 3000.0;
    uv_to_xy(u + nx * shift, v + ny * shift)
}

fn xy_to_kelvin_tint(xy: Xy) -> (f64, f64) {
    let (u, v) = xy_to_uv(xy);
    let mut lo = *KELVIN_RANGE.start();
    let mut hi = *KELVIN_RANGE.end();
    for _ in 0..32 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        let (u1, v1) = xy_to_uv(cct_to_xy_locus(m1));
        let (u2, v2) = xy_to_uv(cct_to_xy_locus(m2));
        let d1 = (u - u1).powi(2) + (v - v1).powi(2);
        let d2 = (u - u2).powi(2) + (v - v2).powi(2);
        if d1 < d2 {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let t = 0.5 * (lo + hi);
    let (u0, v0) = xy_to_uv(cct_to_xy_locus(t));
    let delta = (t * 0.01).max(10.0);
    let (ua, va) = xy_to_uv(cct_to_xy_locus((t - delta).max(1667.0)));
    let (ub, vb) = xy_to_uv(cct_to_xy_locus(t + delta));
    let du = ub - ua;
    let dv = vb - va;
    let len = (du * du + dv * dv).sqrt().max(1e-9);
    let nx = -dv / len;
    let ny = du / len;
    let duv = (u - u0) * nx + (v - v0) * ny;
    let tint = (-duv * 3000.0).clamp(*TINT_RANGE.start(), *TINT_RANGE.end());
    (t.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end()), tint)
}

fn cct_to_xy_locus(t: f64) -> Xy {
    let inv = 1000.0 / t;
    let x = if t <= 4000.0 {
        -0.266_123_9 * inv.powi(3) - 0.234_358_9 * inv.powi(2) + 0.877_695_6 * inv + 0.179_910
    } else {
        -3.025_846_9 * inv.powi(3) + 2.107_037_9 * inv.powi(2) + 0.222_634_7 * inv + 0.240_390
    };
    let y = if t <= 2222.0 {
        -1.106_381_4 * x.powi(3) - 1.348_110_2 * x.powi(2) + 2.185_558_3 * x - 0.202_196_8
    } else if t <= 4000.0 {
        -0.954_947_6 * x.powi(3) - 1.374_185_9 * x.powi(2) + 2.091_370_2 * x - 0.167_488_7
    } else {
        3.081_758_0 * x.powi(3) - 5.873_386_7 * x.powi(2) + 3.751_129_97 * x - 0.370_014_8
    };
    [x, y]
}

fn xy_to_uv(xy: Xy) -> (f64, f64) {
    let denom = (-2.0 * xy[0] + 12.0 * xy[1] + 3.0).max(1e-9);
    (4.0 * xy[0] / denom, 6.0 * xy[1] / denom)
}

fn uv_to_xy(u: f64, v: f64) -> Xy {
    let denom = (2.0 * u - 8.0 * v + 4.0).max(1e-9);
    [3.0 * u / denom, 2.0 * v / denom]
}

fn xy_to_xyz(xy: Xy) -> [f64; 3] {
    let y = xy[1].max(1e-6);
    [xy[0] / y, 1.0, (1.0 - xy[0] - xy[1]) / y]
}

fn chromatic_adaptation(src: Xy, dst: Xy) -> [[f64; 3]; 3] {
    const BRADFORD: [[f64; 3]; 3] = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let inv_bradford = mat_inv(BRADFORD).unwrap_or(IDENTITY);
    let src_cone = mat_vec(BRADFORD, xy_to_xyz(src));
    let dst_cone = mat_vec(BRADFORD, xy_to_xyz(dst));
    let scale = diag([
        dst_cone[0] / src_cone[0].max(1e-9),
        dst_cone[1] / src_cone[1].max(1e-9),
        dst_cone[2] / src_cone[2].max(1e-9),
    ]);
    mat_mul(inv_bradford, mat_mul(scale, BRADFORD))
}

struct Spline {
    xs: Vec<f64>,
    ys: Vec<f64>,
    ms: Vec<f64>,
}

impl Spline {
    fn new(knots: &[(f64, f64)]) -> Self {
        let n = knots.len();
        let xs: Vec<f64> = knots.iter().map(|p| p.0).collect();
        let ys: Vec<f64> = knots.iter().map(|p| p.1).collect();
        let mut d = vec![0.0; n.saturating_sub(1)];
        for i in 0..d.len() {
            let dx = (xs[i + 1] - xs[i]).max(1e-9);
            d[i] = (ys[i + 1] - ys[i]) / dx;
        }
        let mut ms = vec![0.0; n];
        if n >= 2 {
            ms[0] = d[0];
            ms[n - 1] = d[n - 2];
            for i in 1..n - 1 {
                if d[i - 1] * d[i] <= 0.0 {
                    ms[i] = 0.0;
                } else {
                    ms[i] = 0.5 * (d[i - 1] + d[i]);
                }
            }
            for i in 0..d.len() {
                if d[i].abs() < 1e-12 {
                    ms[i] = 0.0;
                    ms[i + 1] = 0.0;
                } else {
                    let a = ms[i] / d[i];
                    let b = ms[i + 1] / d[i];
                    let h = (a * a + b * b).sqrt();
                    if h > 3.0 {
                        let tau = 3.0 / h;
                        ms[i] = tau * a * d[i];
                        ms[i + 1] = tau * b * d[i];
                    }
                }
            }
        }
        Self { xs, ys, ms }
    }

    fn eval(&self, x: f64) -> f64 {
        let n = self.xs.len();
        if n == 0 {
            return x;
        }
        if x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }
        let i = match self.xs.binary_search_by(|v| v.total_cmp(&x)) {
            Ok(idx) => return self.ys[idx],
            Err(idx) => idx.saturating_sub(1).min(n - 2),
        };
        let h = (self.xs[i + 1] - self.xs[i]).max(1e-9);
        let t = (x - self.xs[i]) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * self.ys[i] + h10 * h * self.ms[i] + h01 * self.ys[i + 1] + h11 * h * self.ms[i + 1]
    }
}

fn default_soft_clip_spline() -> &'static Spline {
    static SPLINE: OnceLock<Spline> = OnceLock::new();
    SPLINE.get_or_init(|| Spline::new(&SOFT_CLIP_KNOTS))
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn diag(v: [f64; 3]) -> [[f64; 3]; 3] {
    [[v[0], 0.0, 0.0], [0.0, v[1], 0.0], [0.0, 0.0, v[2]]]
}

fn scale_mat(m: [[f64; 3]; 3], s: f64) -> [[f64; 3]; 3] {
    [
        [m[0][0] * s, m[0][1] * s, m[0][2] * s],
        [m[1][0] * s, m[1][1] * s, m[1][2] * s],
        [m[2][0] * s, m[2][1] * s, m[2][2] * s],
    ]
}

fn lerp_mat(a: [[f64; 3]; 3], b: [[f64; 3]; 3], t: f64) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][c] * (1.0 - t) + b[r][c] * t;
        }
    }
    out
}

fn mat_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

fn mat_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mat_inv(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        [
            c00 * inv,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv,
        ],
        [
            c01 * inv,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv,
        ],
        [
            c02 * inv,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv,
        ],
    ])
}

fn parse_ifd(
    data: &[u8],
    offset: usize,
    le: bool,
    meta: &mut DngMeta,
    is_cfa: &mut bool,
    sub_ifds: &mut Vec<usize>,
    exif_ifd: &mut Option<usize>,
) {
    let Some(count) = read_u16(data, offset, le) else {
        return;
    };
    let count = usize::from(count).min(512);
    for i in 0..count {
        let entry = offset + 2 + i * 12;
        if entry + 12 > data.len() {
            break;
        }
        let Some(tag) = read_u16(data, entry, le) else {
            continue;
        };
        let Some(typ) = read_u16(data, entry + 2, le) else {
            continue;
        };
        let Some(cnt) = read_u32(data, entry + 4, le) else {
            continue;
        };
        let cnt = cnt as usize;
        let val_off = entry + 8;
        match tag {
            TAG_DNG_VERSION => meta.is_dng = true,
            TAG_PHOTOMETRIC => {
                if read_u32_list(data, typ, cnt, val_off, le).first().copied()
                    == Some(PHOTOMETRIC_CFA)
                {
                    *is_cfa = true;
                }
            }
            TAG_BITS_PER_SAMPLE => {
                if let Some(bits) = read_u32_list(data, typ, cnt, val_off, le).first().copied()
                    && (1..=32).contains(&bits)
                {
                    meta.bits_per_sample = bits as u16;
                }
            }
            TAG_UNIQUE_CAMERA_MODEL => {
                if let Some(s) = read_ascii(data, cnt, val_off, le) {
                    meta.camera_model = Some(s);
                }
            }
            TAG_MODEL => {
                if meta.camera_model.is_none()
                    && let Some(s) = read_ascii(data, cnt, val_off, le)
                {
                    meta.camera_model = Some(s);
                }
            }
            TAG_SUB_IFDS => {
                for off in read_u32_list(data, typ, cnt, val_off, le) {
                    sub_ifds.push(off as usize);
                }
            }
            TAG_EXIF_IFD => {
                if let Some(off) = read_u32_list(data, typ, cnt, val_off, le).first().copied() {
                    *exif_ifd = Some(off as usize);
                }
            }
            TAG_ISO => {
                if let Some(iso) = read_u32_list(data, typ, cnt, val_off, le).first().copied()
                    && iso > 0
                {
                    meta.iso = Some(iso);
                }
            }
            TAG_CFA_PATTERN => {
                let bytes = read_bytes(data, typ, cnt, val_off, le);
                if bytes.len() >= 4 {
                    meta.cfa_pattern =
                        CfaPattern::from_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                }
            }
            TAG_COLOR_MATRIX_1 => meta.color_matrix1 = read_mat3(data, typ, cnt, val_off, le),
            TAG_COLOR_MATRIX_2 => meta.color_matrix2 = read_mat3(data, typ, cnt, val_off, le),
            TAG_CAMERA_CALIB_1 => meta.camera_calibration1 = read_mat3(data, typ, cnt, val_off, le),
            TAG_CAMERA_CALIB_2 => meta.camera_calibration2 = read_mat3(data, typ, cnt, val_off, le),
            TAG_FORWARD_MATRIX_1 => meta.forward_matrix1 = read_mat3(data, typ, cnt, val_off, le),
            TAG_FORWARD_MATRIX_2 => meta.forward_matrix2 = read_mat3(data, typ, cnt, val_off, le),
            TAG_ANALOG_BALANCE => {
                let v = read_f64_list(data, typ, cnt, val_off, le);
                if v.len() >= 3 {
                    meta.analog_balance = [v[0], v[1], v[2]];
                }
            }
            TAG_AS_SHOT_NEUTRAL => {
                let v = read_f64_list(data, typ, cnt, val_off, le);
                if v.len() >= 3 {
                    meta.as_shot_neutral = Some([v[0], v[1], v[2]]);
                }
            }
            TAG_AS_SHOT_WHITE_XY => {
                let v = read_f64_list(data, typ, cnt, val_off, le);
                if v.len() >= 2 {
                    meta.as_shot_white_xy = Some([v[0], v[1]]);
                }
            }
            TAG_BASELINE_EXPOSURE => {
                if let Some(v) = read_f64_list(data, typ, cnt, val_off, le).first().copied() {
                    meta.baseline_exposure = v;
                }
            }
            TAG_CALIB_ILLUM_1 => {
                if let Some(v) = read_u32_list(data, typ, cnt, val_off, le).first().copied() {
                    meta.calibration_illuminant1 = v as u16;
                }
            }
            TAG_CALIB_ILLUM_2 => {
                if let Some(v) = read_u32_list(data, typ, cnt, val_off, le).first().copied() {
                    meta.calibration_illuminant2 = v as u16;
                }
            }
            TAG_PROFILE_TONE_CURVE => {
                let v = read_f64_list(data, typ, cnt, val_off, le);
                if v.len() >= 4 && v.len().is_multiple_of(2) {
                    meta.profile_tone_curve =
                        v.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
                }
            }
            TAG_FRAME_RATE => {
                if typ == 10 && cnt >= 1 {
                    let off = read_u32(data, val_off, le).unwrap_or(0) as usize;
                    if let (Some(n), Some(d)) =
                        (read_i32(data, off, le), read_i32(data, off + 4, le))
                        && n > 0
                        && d > 0
                    {
                        meta.frame_rate = Rational::new(i64::from(n), i64::from(d)).ok();
                    }
                }
            }
            TAG_TIME_CODES => {
                let bytes = read_bytes(data, typ, cnt, val_off, le);
                if bytes.len() >= 8 {
                    meta.timecode = decode_smpte_timecode(&bytes[0..8]);
                }
            }
            _ => {}
        }
    }
}

fn decode_smpte_timecode(b: &[u8]) -> Option<String> {
    let f = (b[0] & 0x0f) + 10 * ((b[0] >> 4) & 0x03);
    let df = (b[0] & 0x40) != 0;
    let s = (b[1] & 0x0f) + 10 * ((b[1] >> 4) & 0x07);
    let m = (b[2] & 0x0f) + 10 * ((b[2] >> 4) & 0x07);
    let h = (b[3] & 0x0f) + 10 * ((b[3] >> 4) & 0x03);
    if h > 23 || m > 59 || s > 59 || f > 59 {
        return None;
    }
    let sep = if df { ';' } else { ':' };
    Some(format!("{h:02}:{m:02}:{s:02}{sep}{f:02}"))
}

fn type_size(typ: u16) -> Option<usize> {
    match typ {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

fn data_offset(data: &[u8], typ: u16, cnt: usize, val_off: usize, le: bool) -> Option<usize> {
    let elem = type_size(typ)?;
    let total = elem.checked_mul(cnt)?;
    let off = if total <= 4 {
        val_off
    } else {
        read_u32(data, val_off, le)? as usize
    };
    if off.checked_add(total)? <= data.len() {
        Some(off)
    } else {
        None
    }
}

fn read_bytes(data: &[u8], typ: u16, cnt: usize, val_off: usize, le: bool) -> Vec<u8> {
    let Some(off) = data_offset(data, typ, cnt, val_off, le) else {
        return Vec::new();
    };
    let n = cnt.min(64);
    data[off..off + n].to_vec()
}

fn read_ascii(data: &[u8], cnt: usize, val_off: usize, le: bool) -> Option<String> {
    let off = data_offset(data, 2, cnt, val_off, le)?;
    let raw = &data[off..off + cnt.min(256)];
    let trimmed = raw
        .iter()
        .position(|&b| b == 0)
        .map_or(raw, |end| &raw[..end]);
    let s = String::from_utf8_lossy(trimmed).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn read_u32_list(data: &[u8], typ: u16, cnt: usize, val_off: usize, le: bool) -> Vec<u32> {
    let Some(off) = data_offset(data, typ, cnt, val_off, le) else {
        return Vec::new();
    };
    let n = cnt.min(16);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = match typ {
            1 => data.get(off + i).map(|&b| u32::from(b)),
            3 => read_u16(data, off + i * 2, le).map(u32::from),
            4 | 13 => read_u32(data, off + i * 4, le),
            _ => None,
        };
        if let Some(v) = v {
            out.push(v);
        }
    }
    out
}

fn read_f64_list(data: &[u8], typ: u16, cnt: usize, val_off: usize, le: bool) -> Vec<f64> {
    let Some(off) = data_offset(data, typ, cnt, val_off, le) else {
        return Vec::new();
    };
    let n = cnt.min(512);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = match typ {
            1 => data.get(off + i).map(|&b| f64::from(b)),
            3 => read_u16(data, off + i * 2, le).map(f64::from),
            4 => read_u32(data, off + i * 4, le).map(f64::from),
            5 => read_u32(data, off + i * 8, le)
                .zip(read_u32(data, off + i * 8 + 4, le))
                .and_then(|(a, b)| (b != 0).then(|| f64::from(a) / f64::from(b))),
            8 => read_i16(data, off + i * 2, le).map(f64::from),
            9 => read_i32(data, off + i * 4, le).map(f64::from),
            10 => read_i32(data, off + i * 8, le)
                .zip(read_i32(data, off + i * 8 + 4, le))
                .and_then(|(a, b)| (b != 0).then(|| f64::from(a) / f64::from(b))),
            11 => read_f32(data, off + i * 4, le).map(f64::from),
            12 => read_f64(data, off + i * 8, le),
            _ => None,
        };
        if let Some(v) = v
            && v.is_finite()
        {
            out.push(v);
        }
    }
    out
}

fn read_mat3(data: &[u8], typ: u16, cnt: usize, val_off: usize, le: bool) -> Option<[[f64; 3]; 3]> {
    let v = read_f64_list(data, typ, cnt, val_off, le);
    if v.len() < 9 {
        return None;
    }
    Some([[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]])
}

fn read_u16(data: &[u8], off: usize, le: bool) -> Option<u16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(if le {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    })
}

fn read_i16(data: &[u8], off: usize, le: bool) -> Option<i16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(if le {
        i16::from_le_bytes(b)
    } else {
        i16::from_be_bytes(b)
    })
}

fn read_u32(data: &[u8], off: usize, le: bool) -> Option<u32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

fn read_i32(data: &[u8], off: usize, le: bool) -> Option<i32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(if le {
        i32::from_le_bytes(b)
    } else {
        i32::from_be_bytes(b)
    })
}

fn read_f32(data: &[u8], off: usize, le: bool) -> Option<f32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(if le {
        f32::from_le_bytes(b)
    } else {
        f32::from_be_bytes(b)
    })
}

fn read_f64(data: &[u8], off: usize, le: bool) -> Option<f64> {
    let b: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
    Some(if le {
        f64::from_le_bytes(b)
    } else {
        f64::from_be_bytes(b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_dng_header() -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II\x2a\x00");
        buf.extend_from_slice(&8u32.to_le_bytes());
        let entries: u16 = 7;
        buf.extend_from_slice(&entries.to_le_bytes());
        let data_start = 8 + 2 + usize::from(entries) * 12 + 4;
        let mut extra = Vec::new();
        let mut push_entry = |tag: u16, typ: u16, cnt: u32, payload: &[u8]| {
            buf.extend_from_slice(&tag.to_le_bytes());
            buf.extend_from_slice(&typ.to_le_bytes());
            buf.extend_from_slice(&cnt.to_le_bytes());
            if payload.len() <= 4 {
                let mut v = [0u8; 4];
                v[..payload.len()].copy_from_slice(payload);
                buf.extend_from_slice(&v);
            } else {
                let off = (data_start + extra.len()) as u32;
                buf.extend_from_slice(&off.to_le_bytes());
                extra.extend_from_slice(payload);
            }
        };
        push_entry(TAG_PHOTOMETRIC, 3, 1, &32803u16.to_le_bytes());
        push_entry(TAG_CFA_PATTERN, 1, 4, &[0, 1, 1, 2]);
        push_entry(TAG_DNG_VERSION, 1, 4, &[1, 4, 0, 0]);
        push_entry(TAG_UNIQUE_CAMERA_MODEL, 2, 10, b"CinemaCam\0");
        let mut neut = Vec::new();
        for (n, d) in [(600u32, 1000u32), (1000, 1000), (1400, 1000)] {
            neut.extend_from_slice(&n.to_le_bytes());
            neut.extend_from_slice(&d.to_le_bytes());
        }
        push_entry(TAG_AS_SHOT_NEUTRAL, 5, 3, &neut);
        let mut exp = Vec::new();
        exp.extend_from_slice(&1000i32.to_le_bytes());
        exp.extend_from_slice(&1000i32.to_le_bytes());
        push_entry(TAG_BASELINE_EXPOSURE, 10, 1, &exp);
        let mut fps = Vec::new();
        fps.extend_from_slice(&24000i32.to_le_bytes());
        fps.extend_from_slice(&1001i32.to_le_bytes());
        push_entry(TAG_FRAME_RATE, 10, 1, &fps);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&extra);
        buf
    }

    #[test]
    fn parses_dng_tags_baseline_exposure_and_frame_rate() {
        let bytes = synthetic_dng_header();
        let meta = parse_dng_meta(&bytes).unwrap();
        assert!(meta.is_dng);
        assert_eq!(meta.camera_model.as_deref(), Some("CinemaCam"));
        assert_eq!(meta.cfa_pattern, Some(CfaPattern::Rggb));
        assert_eq!(meta.as_shot_neutral, Some([0.6, 1.0, 1.4]));
        assert_eq!(meta.baseline_exposure, 1.0);
        assert_eq!(meta.frame_rate, Rational::new(24_000, 1001).ok());

        let stripped = strip_dng_wb_tags(&bytes).unwrap();
        let after = parse_dng_meta(&stripped).unwrap();
        assert!(after.is_dng);
        assert_eq!(after.cfa_pattern, Some(CfaPattern::Rggb));
        assert_eq!(after.as_shot_neutral, None);
        assert_eq!(after.baseline_exposure, 0.0);
    }

    #[test]
    fn demosaic_recovers_uniform_patch_across_qualities() {
        let (w, h) = (16, 16);
        let mut bayer = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                bayer[y * w + x] = match CfaPattern::Rggb.channel(x, y) {
                    0 => 0.50,
                    1 => 0.25,
                    _ => 0.10,
                };
            }
        }
        let full = demosaic_mhc(&bayer, w, h, CfaPattern::Rggb);
        let c = (8 * w + 8) * 3;
        assert!((full[c] - 0.50).abs() < 1e-5);
        assert!((full[c + 1] - 0.25).abs() < 1e-5);
        assert!((full[c + 2] - 0.10).abs() < 1e-5);

        let (hw, hh, half) = demosaic_box(&bayer, w, h, CfaPattern::Rggb, 2);
        assert_eq!((hw, hh), (8, 8));
        assert!((half[0] - 0.50).abs() < 1e-5);
        assert!((half[1] - 0.25).abs() < 1e-5);
        assert!((half[2] - 0.10).abs() < 1e-5);
    }

    #[test]
    fn soft_clip_and_linear_match_reference_midgray_and_white() {
        let sp = default_soft_clip_spline();
        let mid_on = apply_dng_gamma(sp.eval(0.18) as f32, DngGamma::Rec709);
        let white_on = apply_dng_gamma(sp.eval(1.0) as f32, DngGamma::Rec709);
        let mid_off = apply_dng_gamma((0.18 * HEADROOM_GAIN) as f32, DngGamma::Rec709);
        let white_off = apply_dng_gamma((1.0 * HEADROOM_GAIN) as f32, DngGamma::Rec709);
        assert!((mid_on - 0.61881).abs() < 5e-4);
        assert!((white_on - 1.00000).abs() < 5e-4);
        assert!((mid_off - 0.61881).abs() < 5e-4);
        assert!((white_off - 1.45390).abs() < 5e-4);
    }

    #[test]
    fn kelvin_tint_round_trips_d50_and_d65() {
        let (k50, t50) = xy_to_kelvin_tint(D50_WHITE);
        assert!((k50 - 5003.0).abs() < 30.0);
        let back = kelvin_tint_to_xy(k50, t50);
        assert!((back[0] - D50_WHITE[0]).abs() < 1e-3);
        assert!((back[1] - D50_WHITE[1]).abs() < 1e-3);

        let (k65, t65) = xy_to_kelvin_tint(D65_WHITE);
        assert!((k65 - 6504.0).abs() < 30.0);
        let back65 = kelvin_tint_to_xy(k65, t65);
        assert!((back65[0] - D65_WHITE[0]).abs() < 1e-3);
        assert!((back65[1] - D65_WHITE[1]).abs() < 1e-3);
    }

    #[test]
    fn video_reader_normalizes_bggr_dng_with_black_and_white_level() {
        let (w, h) = (36u32, 12u32);
        let cm1 = [
            3.1339f64, -1.6169, -0.4906, -0.9788, 1.9161, 0.0335, 0.0719, -0.2290, 1.4052,
        ];
        let mut extra = Vec::new();
        let entries_n = 19u16;
        let data_start = 8 + 2 + usize::from(entries_n) * 12 + 4;
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&42u16.to_le_bytes());
        buf.extend_from_slice(&8u32.to_le_bytes());
        buf.extend_from_slice(&entries_n.to_le_bytes());
        let mut add = |tag: u16, typ: u16, cnt: u32, payload: &[u8]| {
            buf.extend_from_slice(&tag.to_le_bytes());
            buf.extend_from_slice(&typ.to_le_bytes());
            buf.extend_from_slice(&cnt.to_le_bytes());
            if payload.len() <= 4 {
                let mut v = [0u8; 4];
                v[..payload.len()].copy_from_slice(payload);
                buf.extend_from_slice(&v);
            } else {
                let off = (data_start + extra.len()) as u32;
                buf.extend_from_slice(&off.to_le_bytes());
                extra.extend_from_slice(payload);
            }
        };
        let mut cm_bytes = Vec::new();
        for v in cm1 {
            cm_bytes.extend_from_slice(&((v * 10000.0).round() as i32).to_le_bytes());
            cm_bytes.extend_from_slice(&10000i32.to_le_bytes());
        }
        let mut asn_bytes = Vec::new();
        for _ in 0..3 {
            asn_bytes.extend_from_slice(&1000u32.to_le_bytes());
            asn_bytes.extend_from_slice(&1000u32.to_le_bytes());
        }
        add(254, 4, 1, &0u32.to_le_bytes());
        add(256, 4, 1, &w.to_le_bytes());
        add(257, 4, 1, &h.to_le_bytes());
        add(258, 3, 1, &16u16.to_le_bytes());
        add(259, 3, 1, &1u16.to_le_bytes());
        add(262, 3, 1, &32803u16.to_le_bytes());
        add(273, 4, 1, &0u32.to_le_bytes());
        add(277, 3, 1, &1u16.to_le_bytes());
        add(278, 4, 1, &h.to_le_bytes());
        add(279, 4, 1, &(w * h * 2).to_le_bytes());
        add(33421, 3, 2, &[2, 0, 2, 0]);
        add(33422, 1, 4, &[2, 1, 1, 0]);
        add(50706, 1, 4, &[1, 4, 0, 0]);
        add(50714, 4, 1, &256u32.to_le_bytes());
        add(50717, 4, 1, &4095u32.to_le_bytes());
        add(50721, 10, 9, &cm_bytes);
        add(50728, 5, 3, &asn_bytes);
        add(50730, 10, 1, &[0; 8]);
        add(50778, 3, 1, &21u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&extra);
        let actual_strip_off = buf.len() as u32;
        let p = 8 + 2 + 6 * 12 + 8;
        buf[p..p + 4].copy_from_slice(&actual_strip_off.to_le_bytes());
        for _y in 0..h {
            for x in 0..w {
                let raw: u16 = if x < 12 {
                    256
                } else if x < 24 {
                    256 + (0.18f64 * (4095.0 - 256.0)).round() as u16
                } else {
                    4095
                };
                buf.extend_from_slice(&raw.to_le_bytes());
            }
        }
        crate::init();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bggr_black.dng");
        std::fs::write(&file, &buf).unwrap();
        let mut reader = crate::decode::VideoReader::open(&file).unwrap();
        let frame = reader.next_frame().unwrap().unwrap();
        assert_eq!(frame.format(), format::Pixel::RGBAF32LE);
        let stride = frame.stride(0);
        let data = frame.data(0);
        let px = |x: usize| {
            let o = 6 * stride + x * 16;
            f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]])
        };
        assert!(px(6).abs() < 1e-4, "black={}", px(6));
        assert!((px(18) - 0.6188).abs() < 2e-3, "g18={}", px(18));
        assert!((px(30) - 1.0).abs() < 1e-3, "white={}", px(30));
    }
}
