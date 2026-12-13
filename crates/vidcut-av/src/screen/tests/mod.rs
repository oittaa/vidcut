use std::sync::Arc;

use super::{Kind, Takes, numbered, shown_from_gpu};
use crate::player::{TitleOver, TitlePicture};

mod alpha;
mod compose;
mod effects;
mod grade;
mod sizing;

fn drawing() -> Arc<TitlePicture> {
    Arc::new(TitlePicture {
        left: 0,
        top: 0,
        width: 1,
        height: 1,
        lift: 0.0,
        travel: 0.0,
        frame: (1, 1),
        float: false,
        rgba: vec![0; 4],
    })
}

fn over(picture: &Arc<TitlePicture>) -> TitleOver {
    TitleOver {
        picture: picture.clone(),
        dx: 0,
        dy: 0,
        turn: [0.0, 0.0, 1.0, 0.0],
        alpha: 1.0,
        placed: Vec::new(),
        nth: 0,
    }
}

#[test]
fn titles_with_one_drawing_each_get_their_own_number() {
    let (a, b) = (drawing(), drawing());
    let titles = [over(&a), over(&b), over(&a)];
    let got: Vec<usize> = numbered(&titles).iter().map(|t| t.nth).collect();
    assert_eq!(got, [0, 0, 1]);
}

#[test]
fn a_busy_picture_buffer_stays_when_the_next_picture_is_larger() {
    assert!(super::shared_kept(1_000, 4_000, false));
}

#[test]
fn a_free_picture_buffer_that_is_too_small_is_dropped() {
    assert!(!super::shared_kept(1_000, 4_000, true));
}

#[test]
fn a_free_picture_buffer_that_is_too_small_is_not_reused() {
    assert!(!super::shared_usable(1_000, 4_000, true));
}

#[test]
fn planes_left_out_of_the_display_are_reclaimed() {
    let mut left = vec!["y", "uv"];
    let mut freed = Vec::new();
    super::reclaim(&mut left, |plane| freed.push(plane));
    assert_eq!(freed, ["y", "uv"]);
    assert!(left.is_empty());
}

#[test]
fn a_display_on_cudas_gpu_shows_vulkans_pictures_from_gpu_memory() {
    let takes = Takes {
        shares: true,
        wide: true,
        on_cudas_gpu: true,
        ..Takes::default()
    };
    assert_eq!(shown_from_gpu(&takes), [Kind::Nvdec, Kind::Vulkan]);
}

#[test]
fn a_display_on_another_gpu_than_cudas_doesnt_take_vulkans_pictures() {
    let takes = Takes {
        shares: true,
        wide: true,
        on_cudas_gpu: false,
        ..Takes::default()
    };
    assert!(!shown_from_gpu(&takes).contains(&Kind::Vulkan));
}

#[test]
fn the_shader_compiles() {
    let module = naga::front::wgsl::parse_str(super::shader()).unwrap();
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap();
}

#[test]
fn mask_run_pairs_stacked_masks_with_foreground() {
    let fg = super::CompositeMode::Foreground.code();
    let alpha = super::CompositeMode::Alpha.code();
    let lum = super::CompositeMode::Lum.code();
    assert_eq!(super::mask_run(&[0, alpha, lum, fg], 1), Some(3));
}

#[test]
fn mask_run_breaks_on_normal_layer() {
    let fg = super::CompositeMode::Foreground.code();
    let lum = super::CompositeMode::Lum.code();
    assert_eq!(super::mask_run(&[lum, 0, fg], 0), None);
}

#[test]
fn mask_run_stops_at_first_foreground() {
    let fg = super::CompositeMode::Foreground.code();
    let lum = super::CompositeMode::Lum.code();
    assert_eq!(super::mask_run(&[lum, fg, fg], 0), Some(1));
}

#[test]
fn mask_run_ignores_unpaired_foreground() {
    let fg = super::CompositeMode::Foreground.code();
    assert_eq!(super::mask_run(&[fg], 0), None);
}

#[test]
fn plain_one_to_one_accepts_integer_aligned_unscaled_rects() {
    assert!(super::plain_one_to_one(
        None,
        [0.0, 0.0, 1920.0, 1080.0],
        (1920, 1080)
    ));
    assert!(super::plain_one_to_one(
        None,
        [960.0, 540.0, 1920.0, 1080.0],
        (1920, 1080)
    ));
    assert!(!super::plain_one_to_one(
        None,
        [0.5, 0.0, 1920.0, 1080.0],
        (1920, 1080)
    ));
    assert!(!super::plain_one_to_one(
        None,
        [0.0, 0.0, 960.0, 540.0],
        (1920, 1080)
    ));
}

#[test]
fn plain_one_to_one_rejects_scaled_shifted_or_rotated_levels() {
    let identity = super::Level::centered((1920, 1080), (1920, 1080));
    assert!(super::plain_one_to_one(
        Some(&identity),
        [0.0; 4],
        (1920, 1080)
    ));
    let mut flipped = identity;
    flipped.back = [-1.0 / 1920.0, 0.0, 1.0, 0.0, 1.0 / 1080.0, 0.0, 0.0, 0.0];
    assert!(super::plain_one_to_one(
        Some(&flipped),
        [0.0; 4],
        (1920, 1080)
    ));
    let mut shifted = identity;
    shifted.back[2] = -0.5 / 1920.0;
    assert!(!super::plain_one_to_one(
        Some(&shifted),
        [0.0; 4],
        (1920, 1080)
    ));
    let mut rotated = identity;
    rotated.back[1] = 0.001;
    assert!(!super::plain_one_to_one(
        Some(&rotated),
        [0.0; 4],
        (1920, 1080)
    ));
    let scaled = super::Level::centered((3840, 2160), (1920, 1080));
    assert!(!super::plain_one_to_one(
        Some(&scaled),
        [0.0; 4],
        (3840, 2160)
    ));
}

#[test]
fn has_alpha_output_is_false_without_alpha_output() {
    use vidcut_plan::place::Working;
    use vidcut_project::model::{Grade, GradeTool};

    let mut plain = Grade::usual([16.0, 16.0]);
    if let GradeTool::Corrector(c) = &mut plain.nodes[0].tool {
        c.gain = [1.2, 1.2, 1.2, 1.0];
    }
    let back = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let on = vidcut_plan::place::OnFrame::plain((16.0, 16.0), 0);
    let w_plain = Working::graded(&plain, back, on).expect("plain grade");
    assert!(!super::has_alpha_output(&[w_plain]));
}

#[test]
fn has_alpha_output_is_true_with_alpha_output() {
    use vidcut_plan::place::Working;
    use vidcut_project::model::{AlphaOutput, Grade};

    let mut with_alpha = Grade::usual([16.0, 16.0]);
    with_alpha.alpha = Some(AlphaOutput { link: None });
    let back = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let on = vidcut_plan::place::OnFrame::plain((16.0, 16.0), 0);
    let w_alpha = Working::graded(&with_alpha, back, on).expect("alpha grade");
    assert!(super::has_alpha_output(&[w_alpha]));
}

fn exr_split(left: [f32; 4], right: [f32; 4]) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use crate::ffmpeg::util::color;

    let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, 16, 16);
    f.set_color_primaries(color::Primaries::BT709);
    f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
    f.set_color_space(color::Space::RGB);
    f.set_color_range(color::Range::JPEG);
    for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..16 {
            let row = &mut data[y * stride..y * stride + 16 * 4];
            for x in 0..16 {
                let v = if x < 8 { left[ch] } else { right[ch] };
                row[x * 4..(x + 1) * 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

fn read_rgba(f: &crate::ffmpeg::frame::Video, x: usize, y: usize) -> [f32; 4] {
    let off = y * f.stride(0) + x * 16;
    let d = &f.data(0)[off..off + 16];
    [
        f32::from_le_bytes([d[0], d[1], d[2], d[3]]),
        f32::from_le_bytes([d[4], d[5], d[6], d[7]]),
        f32::from_le_bytes([d[8], d[9], d[10], d[11]]),
        f32::from_le_bytes([d[12], d[13], d[14], d[15]]),
    ]
}

fn placed_with_grade(grade: Option<vidcut_project::model::Grade>) -> vidcut_plan::render::Placed {
    let picture = vidcut_project::model::Picture {
        grade,
        ..Default::default()
    };
    vidcut_plan::render::Placed {
        clip: "c1".into(),
        picture,
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: false,
        ramp: None,
        crossing: false,
        moving: None,
        clock: vidcut_plan::render::FileClock::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    }
}

#[test]
fn layer_kernel_sets_alpha_out_flag() {
    assert_eq!(
        super::layer_kernel(
            0,
            vidcut_project::model::ResizeFilter::Sharper,
            true,
            true,
            true
        ),
        super::RESIZE | super::WIDENS | super::ALPHA | super::ALPHA_OUT
    );
}

#[test]
fn layer_kernel_leaves_alpha_out_clear_when_disabled() {
    assert_eq!(
        super::layer_kernel(
            0,
            vidcut_project::model::ResizeFilter::Sharper,
            true,
            true,
            false
        ),
        super::RESIZE | super::WIDENS | super::ALPHA
    );
}

#[test]
fn slot_converted_matches_when_alpha_out_is_unchanged() {
    use vidcut_project::model::TimelineSpace;

    let pic = Arc::new(crate::player::Picture::new(
        exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
        0,
        None,
        None,
    ));
    let plan = super::Program::default();
    let slot = super::Slot {
        converted_from: Some((
            Arc::downgrade(&pic),
            TimelineSpace::Sdr,
            plan.clone(),
            true,
            0,
        )),
        ..Default::default()
    };
    assert!(super::converted_matches(
        slot.converted_from.as_ref(),
        &pic,
        TimelineSpace::Sdr,
        &plan,
        true,
        0,
    ));
}

#[test]
fn slot_converted_misses_when_alpha_out_changes() {
    use vidcut_project::model::TimelineSpace;

    let pic = Arc::new(crate::player::Picture::new(
        exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
        0,
        None,
        None,
    ));
    let plan = super::Program::default();
    let slot = super::Slot {
        converted_from: Some((
            Arc::downgrade(&pic),
            TimelineSpace::Sdr,
            plan.clone(),
            false,
            0,
        )),
        ..Default::default()
    };
    assert!(!super::converted_matches(
        slot.converted_from.as_ref(),
        &pic,
        TimelineSpace::Sdr,
        &plan,
        true,
        0,
    ));
}

#[test]
fn plain_one_to_one_rejects_lens_distortion() {
    let mut level = vidcut_plan::place::Level::centered((64, 64), (64, 64));
    assert!(super::plain_one_to_one(
        Some(&level),
        [0.0, 0.0, 64.0, 64.0],
        (64, 64),
    ));
    level.lens = 0.25;
    assert!(!super::plain_one_to_one(
        Some(&level),
        [0.0, 0.0, 64.0, 64.0],
        (64, 64),
    ));
}

pub(super) fn offscreen_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn assert_rgba(got: [f32; 4], want: [f32; 4]) {
    for i in 0..4 {
        assert!(
            (got[i] - want[i]).abs() < 1e-4,
            "channel {i}: got {got:?}, want {want:?}"
        );
    }
}

fn uv_ramp(w: u32, h: u32) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use crate::ffmpeg::util::color;

    let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
    f.set_color_primaries(color::Primaries::BT709);
    f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
    f.set_color_space(color::Space::RGB);
    f.set_color_range(color::Range::JPEG);
    let (wf, hf) = (w as f32, h as f32);
    for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..h as usize {
            let row = &mut data[y * stride..y * stride + w as usize * 4];
            for x in 0..w as usize {
                let v = match ch {
                    0 => (x as f32 + 0.5) / wf,
                    1 => (y as f32 + 0.5) / hf,
                    2 => 0.0_f32,
                    _ => 1.0_f32,
                };
                row[x * 4..(x + 1) * 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

#[test]
fn params_of_same_requires_matching_gamma26() {
    use crate::ffmpeg::{ffi, format, frame};
    use ffi::AVColorPrimaries as P;
    use ffi::AVColorRange as R;
    use ffi::AVColorSpace as S;
    use ffi::AVColorTransferCharacteristic as T;
    use vidcut_project::model::TimelineSpace;

    for (pri, mat, trc, timeline, want_same) in [
        (
            P::AVCOL_PRI_SMPTE431,
            S::AVCOL_SPC_BT709,
            T::AVCOL_TRC_BT709,
            TimelineSpace::P3Dci,
            0.0f32,
        ),
        (
            P::AVCOL_PRI_SMPTE431,
            S::AVCOL_SPC_BT709,
            T::AVCOL_TRC_SMPTE428,
            TimelineSpace::P3Dci,
            1.0,
        ),
        (
            P::AVCOL_PRI_BT2020,
            S::AVCOL_SPC_BT2020_NCL,
            T::AVCOL_TRC_SMPTE428,
            TimelineSpace::Rec2020,
            0.0,
        ),
        (
            P::AVCOL_PRI_BT2020,
            S::AVCOL_SPC_BT2020_NCL,
            T::AVCOL_TRC_BT709,
            TimelineSpace::Rec2020,
            1.0,
        ),
        (
            P::AVCOL_PRI_BT709,
            S::AVCOL_SPC_BT709,
            T::AVCOL_TRC_SMPTE428,
            TimelineSpace::Sdr,
            0.0,
        ),
        (
            P::AVCOL_PRI_BT709,
            S::AVCOL_SPC_BT709,
            T::AVCOL_TRC_BT709,
            TimelineSpace::Sdr,
            1.0,
        ),
        (
            P::AVCOL_PRI_UNSPECIFIED,
            S::AVCOL_SPC_BT709,
            T::AVCOL_TRC_SMPTE428,
            TimelineSpace::P3D60,
            1.0,
        ),
    ] {
        let mut f = frame::Video::new(format::Pixel::YUV420P, 16, 16);
        // SAFETY: plain fields of a frame this test owns.
        unsafe {
            let raw = &mut *f.as_mut_ptr();
            raw.color_primaries = pri;
            raw.colorspace = mat;
            raw.color_trc = trc;
            raw.color_range = R::AVCOL_RANGE_MPEG;
        }
        let pic = crate::player::Picture::new(f, 0, None, None);
        let bytes = super::params_of(
            &pic,
            (16, 16),
            false,
            (1.0, 1.0),
            (None, 0, timeline, 0.0),
            (0, 0),
            [0, 0],
        );
        let same = f32::from_le_bytes(bytes[27 * 4..28 * 4].try_into().unwrap());
        assert_eq!(same, want_same, "{pri:?} {trc:?} on {timeline:?}");
    }
}

#[test]
fn filter_kernel_packs_all_ten_resize_filters_without_flag_collision() {
    use vidcut_project::model::ResizeFilter as F;

    let flags = super::WIDENS
        | super::ALPHA
        | super::PRE_RESAMPLED
        | super::INLINE_CONVERT
        | super::ALPHA_OUT;
    let expected = [
        (F::Sharper, super::RESIZE),
        (F::Smoother, super::SMOOTHER),
        (F::Mitchell, super::SMOOTHER),
        (F::Bicubic, super::BICUBIC),
        (F::Lanczos, super::LANCZOS3),
        (F::Sinc, super::SINC),
        (F::Quadratic, super::QUADRATIC),
        (F::Bilinear, super::BILINEAR),
        (F::Box, super::BOX),
        (F::NearestNeighbor, super::BOX),
    ];
    for (filter, want_kind) in expected {
        let packed = super::filter_kernel(filter);
        assert_eq!(packed & flags, 0, "{filter:?} collides with flags");
        assert_eq!(super::kernel_kind(packed | flags), want_kind);
        assert_eq!(
            super::kernel_kind(super::layer_kernel(0, filter, true, true, true)),
            want_kind
        );
    }
    assert_eq!(
        super::filter_kernel(F::Smoother),
        super::filter_kernel(F::Mitchell)
    );
    assert_eq!(
        super::filter_kernel(F::Box),
        super::filter_kernel(F::NearestNeighbor)
    );
}
