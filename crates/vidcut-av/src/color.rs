use std::ffi::c_void;

use vidcut_core::color_spaces::{self, Xy};
use vidcut_core::model::{ColorSpace, Hdr, TimelineSpace};

use crate::ffmpeg::{ffi, format, frame};

pub const REFERENCE_WHITE: f64 = 203.0;

const PEAK: f64 = 1000.0;

static WIDE_GAMUT_MARK: u8 = 0;

fn wide_mark() -> *mut c_void {
    (&WIDE_GAMUT_MARK as *const u8).cast_mut().cast()
}

pub(crate) fn mark_wide_gamut(f: &mut frame::Video, wide: bool) {
    // SAFETY: `opaque` is user-owned frame metadata copied by FFmpeg without freeing.
    unsafe {
        let raw = f.as_mut_ptr();
        if wide {
            (*raw).opaque = wide_mark();
        } else if (*raw).opaque == wide_mark() {
            (*raw).opaque = std::ptr::null_mut();
        }
    }
}

pub(crate) fn is_wide_gamut(f: &frame::Video) -> bool {
    // SAFETY: reading the frame's own user-owned `opaque` pointer.
    unsafe { (*f.as_ptr()).opaque == wide_mark() }
}

pub fn retag(f: &mut frame::Video, space: ColorSpace) {
    use ffi::AVColorPrimaries as P;
    use ffi::AVColorSpace as S;
    use ffi::AVColorTransferCharacteristic as T;
    use ffi::AVFrameSideDataType as D;
    let (primaries, transfer, matrix) = match space {
        ColorSpace::Tagged => return,
        ColorSpace::Bt709 => (P::AVCOL_PRI_BT709, T::AVCOL_TRC_BT709, S::AVCOL_SPC_BT709),
        ColorSpace::Bt601 => (
            P::AVCOL_PRI_SMPTE170M,
            T::AVCOL_TRC_SMPTE170M,
            S::AVCOL_SPC_SMPTE170M,
        ),
        ColorSpace::Pq => (
            P::AVCOL_PRI_BT2020,
            T::AVCOL_TRC_SMPTE2084,
            S::AVCOL_SPC_BT2020_NCL,
        ),
        ColorSpace::Hlg => (
            P::AVCOL_PRI_BT2020,
            T::AVCOL_TRC_ARIB_STD_B67,
            S::AVCOL_SPC_BT2020_NCL,
        ),
    };
    let raw = unsafe { f.as_mut_ptr() };
    // SAFETY: the frame's own color fields and side data, changed while only this holds it.
    unsafe {
        (*raw).color_primaries = primaries;
        (*raw).color_trc = transfer;
        (*raw).colorspace = matrix;
        for kind in [
            D::AV_FRAME_DATA_MASTERING_DISPLAY_METADATA,
            D::AV_FRAME_DATA_CONTENT_LIGHT_LEVEL,
            D::AV_FRAME_DATA_DYNAMIC_HDR_PLUS,
            D::AV_FRAME_DATA_DOVI_RPU_BUFFER,
            D::AV_FRAME_DATA_DOVI_METADATA,
        ] {
            ffi::av_frame_remove_side_data(raw, kind);
        }
    }
}

pub fn hdr_of(f: &frame::Video) -> Option<Hdr> {
    hdr_of_transfer(unsafe { (*f.as_ptr()).color_trc })
}

pub fn hdr_of_transfer(trc: ffi::AVColorTransferCharacteristic) -> Option<Hdr> {
    use ffi::AVColorTransferCharacteristic as T;
    match trc {
        T::AVCOL_TRC_SMPTE2084 => Some(Hdr::Pq),
        T::AVCOL_TRC_ARIB_STD_B67 => Some(Hdr::Hlg),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Source {
    pub hdr: Option<Hdr>,
    pub wide_gamut: bool,
    matrix: Matrix,
    full_range: bool,
    rgb: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub matrix: Matrix,
    pub full_range: bool,
    pub hdr: Option<Hdr>,
    pub wide_gamut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShaderColors {
    pub kr: f64,
    pub kb: f64,
    pub full_range: bool,
    pub hdr: Option<Hdr>,
    pub wide_gamut: bool,
    pub linear_scale: f64,
    pub gamut: [[f64; 3]; 3],
    pub tone: [f64; 4],
}

pub fn shader_colors(colors: Colors) -> ShaderColors {
    let (kr, kb) = match colors.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (scale, a, b) = mobius();
    ShaderColors {
        kr,
        kb,
        full_range: colors.full_range,
        hdr: colors.hdr,
        wide_gamut: colors.wide_gamut,
        linear_scale: if colors.wide_gamut {
            1.0
        } else {
            match colors.hdr {
                Some(Hdr::Pq) => 10000.0 / REFERENCE_WHITE,
                Some(Hdr::Hlg) => 1000.0 / REFERENCE_WHITE,
                None => 1.0,
            }
        },
        gamut: if colors.wide_gamut {
            gamut(Primaries::DaVinciWideGamut, Primaries::Bt709)
        } else if colors.hdr.is_some() {
            gamut(Primaries::Bt2020, Primaries::Bt709)
        } else {
            identity
        },
        tone: [KNEE, scale, a, b],
    }
}

pub fn timeline_shader(space: TimelineSpace) -> ShaderColors {
    shader_colors(Colors {
        matrix: match space {
            TimelineSpace::Pq | TimelineSpace::Hlg => Matrix::Bt2020,
            TimelineSpace::Sdr | TimelineSpace::DaVinciWideGamut => Matrix::Bt709,
        },
        full_range: false,
        hdr: space.hdr(),
        wide_gamut: space.is_wide(),
    })
}

fn source_primaries(colors: Colors) -> Primaries {
    if colors.wide_gamut {
        return Primaries::DaVinciWideGamut;
    }
    match (colors.hdr, colors.matrix) {
        (Some(_), _) | (None, Matrix::Bt2020) => Primaries::Bt2020,
        (None, Matrix::Bt709) => Primaries::Bt709,
        (None, Matrix::Bt601) => Primaries::Smpte170m,
    }
}

pub fn to_bt2020(colors: Colors) -> [[f64; 3]; 3] {
    gamut(source_primaries(colors), Primaries::Bt2020)
}

pub fn to_timeline(colors: Colors, space: TimelineSpace) -> [[f64; 3]; 3] {
    match space {
        TimelineSpace::Sdr => shader_colors(colors).gamut,
        _ => gamut(source_primaries(colors), timeline(space)),
    }
}

pub fn colors_of(f: &frame::Video) -> Colors {
    let s = Source::of(f);
    Colors {
        matrix: s.matrix,
        full_range: s.full_range,
        hdr: s.hdr,
        wide_gamut: s.wide_gamut,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PqLight {
    pub kr: f64,
    pub kb: f64,
    pub full_range: bool,
    pub rgb: bool,
    pub hdr: Option<Hdr>,
    pub gamut: [[f64; 3]; 3],
}

pub(crate) fn pq_light(f: &frame::Video) -> PqLight {
    let s = Source::of(f);
    let sc = shader_colors(Colors {
        matrix: s.matrix,
        full_range: s.full_range,
        hdr: s.hdr,
        wide_gamut: s.wide_gamut,
    });
    PqLight {
        kr: sc.kr,
        kb: sc.kb,
        full_range: s.full_range,
        rgb: s.rgb,
        hdr: s.hdr,
        gamut: gamut(Primaries::of(s), Primaries::Bt2020),
    }
}

pub(crate) fn is_rgb(p: format::Pixel) -> bool {
    p.descriptor()
        .is_some_and(|d| unsafe { (*d.as_ptr()).flags } & ffi::AV_PIX_FMT_FLAG_RGB as u64 != 0)
}

fn is_deep_rgb(p: format::Pixel) -> bool {
    p.descriptor().is_some_and(|d| {
        // SAFETY: FFmpeg's static descriptor of the format.
        let d = unsafe { &*d.as_ptr() };
        d.flags & ffi::AV_PIX_FMT_FLAG_RGB as u64 != 0 && d.comp[0].depth > 8
    })
}

fn untagged_matrix(width: u32, height: u32) -> Matrix {
    if width >= 1280 || height > 576 {
        Matrix::Bt709
    } else {
        Matrix::Bt601
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tags {
    pub matrix: ffi::AVColorSpace,
    pub range: ffi::AVColorRange,
    pub primaries: ffi::AVColorPrimaries,
    pub transfer: ffi::AVColorTransferCharacteristic,
}

impl Tags {
    pub(crate) fn output(hdr: Option<Hdr>) -> Self {
        use ffi::AVColorPrimaries as P;
        use ffi::AVColorSpace as S;
        use ffi::AVColorTransferCharacteristic as T;
        let (matrix, primaries, transfer) = match hdr {
            None => (S::AVCOL_SPC_BT709, P::AVCOL_PRI_BT709, T::AVCOL_TRC_BT709),
            Some(Hdr::Pq) => (
                S::AVCOL_SPC_BT2020_NCL,
                P::AVCOL_PRI_BT2020,
                T::AVCOL_TRC_SMPTE2084,
            ),
            Some(Hdr::Hlg) => (
                S::AVCOL_SPC_BT2020_NCL,
                P::AVCOL_PRI_BT2020,
                T::AVCOL_TRC_ARIB_STD_B67,
            ),
        };
        Self {
            matrix,
            range: ffi::AVColorRange::AVCOL_RANGE_MPEG,
            primaries,
            transfer,
        }
    }
}

pub(crate) fn chroma_location(pixel: format::Pixel) -> ffi::AVChromaLocation {
    use ffi::AVChromaLocation as L;
    // SAFETY: FFmpeg's table of formats; null for a format it does not know.
    let d = unsafe { ffi::av_pix_fmt_desc_get(pixel.into()) };
    if d.is_null() {
        return L::AVCHROMA_LOC_UNSPECIFIED;
    }
    // SAFETY: a descriptor from that table.
    let (w, h, flags) = unsafe { ((*d).log2_chroma_w, (*d).log2_chroma_h, (*d).flags) };
    if flags & ffi::AV_PIX_FMT_FLAG_RGB as u64 != 0 {
        return L::AVCHROMA_LOC_UNSPECIFIED;
    }
    match (w, h) {
        (1, 1) => L::AVCHROMA_LOC_LEFT,
        (1, 0) => L::AVCHROMA_LOC_TOPLEFT,
        _ => L::AVCHROMA_LOC_UNSPECIFIED,
    }
}

pub(crate) fn default_site(f: &mut frame::Video, codec: crate::ffmpeg::codec::Id) {
    use crate::ffmpeg::codec::Id;
    use ffi::AVChromaLocation as L;
    if !matches!(codec, Id::H264 | Id::HEVC) {
        return;
    }
    let left = chroma_location(crate::hw::sw_format(f)) == L::AVCHROMA_LOC_LEFT;
    // SAFETY: a plain field of a frame the caller owns.
    let f = unsafe { &mut *f.as_mut_ptr() };
    if left && f.chroma_location == L::AVCHROMA_LOC_UNSPECIFIED {
        f.chroma_location = L::AVCHROMA_LOC_LEFT;
    }
}

pub(crate) fn tag_frame(f: &mut frame::Video, space: TimelineSpace) {
    let chroma = chroma_location(crate::hw::sw_format(f));
    let tags = Tags::output(space.hdr());
    let range = match f.format() {
        format::Pixel::RGB24 | format::Pixel::RGBA => ffi::AVColorRange::AVCOL_RANGE_JPEG,
        _ => tags.range,
    };
    // SAFETY: plain fields of a frame the caller owns.
    unsafe {
        let f = &mut *f.as_mut_ptr();
        f.colorspace = tags.matrix;
        f.color_range = range;
        f.color_primaries = tags.primaries;
        f.color_trc = tags.transfer;
        f.chroma_location = chroma;
    }
    mark_wide_gamut(f, space.is_wide());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Primaries {
    Bt709,
    Smpte170m,
    Bt2020,
    DaVinciWideGamut,
}

impl Primaries {
    fn of(src: Source) -> Self {
        if src.wide_gamut {
            return Self::DaVinciWideGamut;
        }
        match src.primaries() {
            "2020" => Self::Bt2020,
            "170m" => Self::Smpte170m,
            _ => Self::Bt709,
        }
    }

    fn xy(self) -> ([Xy; 3], Xy) {
        let p = match self {
            Self::Bt709 => color_spaces::BT709,
            Self::Smpte170m => color_spaces::SMPTE170M,
            Self::Bt2020 => color_spaces::BT2020,
            Self::DaVinciWideGamut => color_spaces::DAVINCI_WIDE_GAMUT,
        };
        (p, color_spaces::D65)
    }

    fn to_xyz(self) -> [[f64; 3]; 3] {
        let (p, white) = self.xy();
        color_spaces::to_xyz(p, white)
    }
}

fn timeline(space: TimelineSpace) -> Primaries {
    match space {
        TimelineSpace::Sdr => Primaries::Bt709,
        TimelineSpace::Pq | TimelineSpace::Hlg => Primaries::Bt2020,
        TimelineSpace::DaVinciWideGamut => Primaries::DaVinciWideGamut,
    }
}

pub fn timeline_to_xyz(space: TimelineSpace) -> [[f64; 3]; 3] {
    timeline(space).to_xyz()
}

pub fn timeline_from_xyz(space: TimelineSpace) -> [[f64; 3]; 3] {
    color_spaces::invert(timeline(space).to_xyz())
}

pub fn output_gamut(from: TimelineSpace, to: TimelineSpace) -> [[f64; 3]; 3] {
    gamut(timeline(from), timeline(to))
}

fn gamut(from: Primaries, to: Primaries) -> [[f64; 3]; 3] {
    color_spaces::between(from.xy(), to.xy())
}

fn mobius() -> (f64, f64, f64) {
    let j = KNEE;
    let peak = mobius_peak();
    let a = -j * j * (peak - 1.0) / (j * j - 2.0 * j + peak);
    let b = (j * j - 2.0 * j * peak + peak) / (peak - 1.0).max(1e-6);
    ((b * b + 2.0 * b * j + j * j) / (b - a), a, b)
}

const KNEE: f64 = 0.8;

fn mobius_peak() -> f64 {
    (PEAK / REFERENCE_WHITE * 1e4).round() / 1e4
}

impl Source {
    pub(crate) fn of(f: &frame::Video) -> Self {
        let raw = unsafe { &*f.as_ptr() };
        let mut s = Self::tagged(
            (raw.colorspace, raw.color_trc, raw.color_range),
            f.format(),
            (f.width(), f.height()),
        );
        s.wide_gamut = is_wide_gamut(f);
        s
    }

    pub(crate) fn of_stream(p: &ffi::AVCodecParameters) -> Self {
        let pixel =
            crate::buffers::pixel_format(p.format).map_or(format::Pixel::None, format::Pixel::from);
        Self::tagged(
            (p.color_space, p.color_trc, p.color_range),
            pixel,
            (p.width.max(0) as u32, p.height.max(0) as u32),
        )
    }

    fn tagged(
        (space, transfer, range): (
            ffi::AVColorSpace,
            ffi::AVColorTransferCharacteristic,
            ffi::AVColorRange,
        ),
        pixel: format::Pixel,
        (width, height): (u32, u32),
    ) -> Self {
        use ffi::AVColorSpace as S;
        use format::Pixel as P;
        let hdr = hdr_of_transfer(transfer);
        let matrix = match space {
            S::AVCOL_SPC_BT709 => Matrix::Bt709,
            S::AVCOL_SPC_BT470BG | S::AVCOL_SPC_SMPTE170M | S::AVCOL_SPC_FCC => Matrix::Bt601,
            S::AVCOL_SPC_BT2020_NCL | S::AVCOL_SPC_BT2020_CL => Matrix::Bt2020,
            _ if hdr.is_some() => Matrix::Bt2020,
            _ if is_deep_rgb(pixel) => Matrix::Bt709,
            _ => untagged_matrix(width, height),
        };
        Self {
            hdr,
            wide_gamut: false,
            matrix,
            full_range: range == ffi::AVColorRange::AVCOL_RANGE_JPEG
                || matches!(pixel, P::YUVJ420P | P::YUVJ422P | P::YUVJ444P),
            rgb: is_rgb(pixel),
        }
    }

    pub(crate) fn timeline_space(self) -> TimelineSpace {
        if self.wide_gamut {
            TimelineSpace::DaVinciWideGamut
        } else {
            TimelineSpace::from_hdr(self.hdr)
        }
    }

    pub(crate) fn is_output(self, hdr: Option<Hdr>) -> bool {
        let matrix = match hdr {
            None => Matrix::Bt709,
            Some(_) => Matrix::Bt2020,
        };
        !self.rgb && !self.full_range && self.hdr == hdr && self.matrix == matrix
    }

    fn primaries(self) -> &'static str {
        match (self.hdr, self.matrix) {
            (Some(_), _) | (None, Matrix::Bt2020) => "2020",
            (None, Matrix::Bt709) => "709",
            (None, Matrix::Bt601) => "170m",
        }
    }
}

pub(crate) const CONVERT: &str = "bicubic+accurate_rnd+full_chroma_int";

pub(crate) fn keep(f: &frame::Video) -> String {
    let src = Source::of(f);
    if src.rgb {
        return String::new();
    }
    let matrix = match src.matrix {
        Matrix::Bt601 => "bt601",
        Matrix::Bt709 => "bt709",
        Matrix::Bt2020 => "bt2020",
    };
    let range = if src.full_range { "full" } else { "limited" };
    format!("in_color_matrix={matrix}:in_range={range}:out_color_matrix={matrix}:out_range={range}")
}

pub(crate) fn tag(ctx: *mut ffi::AVCodecContext, hdr: Option<Hdr>) {
    use ffi::AVColorPrimaries as P;
    use ffi::AVColorSpace as S;
    use ffi::AVColorTransferCharacteristic as T;
    let (p, t, s) = match hdr {
        None => (P::AVCOL_PRI_BT709, T::AVCOL_TRC_BT709, S::AVCOL_SPC_BT709),
        Some(Hdr::Pq) => (
            P::AVCOL_PRI_BT2020,
            T::AVCOL_TRC_SMPTE2084,
            S::AVCOL_SPC_BT2020_NCL,
        ),
        Some(Hdr::Hlg) => (
            P::AVCOL_PRI_BT2020,
            T::AVCOL_TRC_ARIB_STD_B67,
            S::AVCOL_SPC_BT2020_NCL,
        ),
    };
    unsafe {
        (*ctx).color_primaries = p;
        (*ctx).color_trc = t;
        (*ctx).colorspace = s;
        (*ctx).color_range = ffi::AVColorRange::AVCOL_RANGE_MPEG;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gamut_matrix_is_bt2020_to_bt709s() {
        let m = gamut(Primaries::Bt2020, Primaries::Bt709);
        let want = [
            [1.6605, -0.5876, -0.0728],
            [-0.1246, 1.1329, -0.0083],
            [-0.0182, -0.1006, 1.1187],
        ];
        for r in 0..3 {
            assert!((m[r].iter().sum::<f64>() - 1.0).abs() < 1e-9);
            for c in 0..3 {
                assert!((m[r][c] - want[r][c]).abs() < 1e-4, "{m:?}");
            }
        }
    }

    #[test]
    fn untagged_pictures_are_guessed_as_players_guess() {
        for (w, h, hd) in [
            (1280, 534, true),
            (1920, 800, true),
            (1920, 1080, true),
            (720, 1280, true),
            (720, 576, false),
            (720, 480, false),
            (1024, 576, false),
            (640, 360, false),
        ] {
            let want = if hd { Matrix::Bt709 } else { Matrix::Bt601 };
            assert_eq!(untagged_matrix(w, h), want, "{w}x{h}");
        }
    }

    #[test]
    fn davinci_wide_gamut_matrices_round_trip_with_bt709() {
        let to_dwg = to_timeline(
            Colors {
                matrix: Matrix::Bt709,
                full_range: true,
                hdr: None,
                wide_gamut: false,
            },
            TimelineSpace::DaVinciWideGamut,
        );
        let want_in = [
            [0.5628, 0.3235, 0.1137],
            [0.0778, 0.7496, 0.1727],
            [0.0647, 0.1920, 0.7433],
        ];
        let to_709 = output_gamut(TimelineSpace::DaVinciWideGamut, TimelineSpace::Sdr);
        let want_out = [
            [1.8986, -0.7922, -0.1064],
            [-0.1689, 1.4890, -0.3200],
            [-0.1215, -0.3157, 1.4372],
        ];
        for r in 0..3 {
            assert!((to_dwg[r].iter().sum::<f64>() - 1.0).abs() < 1e-9);
            assert!((to_709[r].iter().sum::<f64>() - 1.0).abs() < 1e-9);
            for c in 0..3 {
                assert!((to_dwg[r][c] - want_in[r][c]).abs() < 1e-4, "{to_dwg:?}");
                assert!((to_709[r][c] - want_out[r][c]).abs() < 1e-4, "{to_709:?}");
            }
        }
    }

    #[test]
    fn wide_gamut_marker_survives_frame_ref_and_clears() {
        let mut f = frame::Video::new(format::Pixel::RGBAF32LE, 2, 2);
        assert!(!is_wide_gamut(&f));
        mark_wide_gamut(&mut f, true);
        assert!(is_wide_gamut(&f));
        assert_eq!(
            Source::of(&f).timeline_space(),
            TimelineSpace::DaVinciWideGamut
        );
        let cloned = crate::export::video::frame_ref(&f).unwrap();
        assert!(is_wide_gamut(&cloned));
        mark_wide_gamut(&mut f, false);
        assert!(!is_wide_gamut(&f));
    }
}
