use vidcut_plan::place::{Lookup, Merging};
use vidcut_project::model::{FilterMethod, Merge, WindowMethod};
use vidcut_project::place::Masks;

#[test]
fn a_sinc_merge_sends_its_filter_and_its_window_by_their_places_in_the_menus() {
    let usual = Merging::of(&Merge::default(), 1.0, (4.0, 4.0), Masks::default());
    let m = Merging {
        filter: FilterMethod::Sinc,
        window: WindowMethod::Blackman,
        ..usual
    };
    let bytes = super::merge_bytes(&m, false, None);
    let at = |k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
    assert_eq!((at(17), at(18)), (9.0, 2.0));
}

#[test]
fn a_bilinear_corner_lookup_sends_its_kind_its_affine_and_its_corners() {
    let usual = Merging::of(&Merge::default(), 1.0, (4.0, 4.0), Masks::default());
    let m = Merging {
        back: Some(Lookup::Bilinear {
            corners: [[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0]],
            affine: [10.0, 0.0, 0.5, 0.0, 20.0, -0.5],
            inverse: true,
        }),
        widens: false,
        ..usual
    };
    let bytes = super::merge_bytes(&m, false, None);
    let floats: Vec<f32> = (0..bytes.len() / 4)
        .map(|k| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()))
        .collect();
    let sent = [&floats[..8], &floats[19..20], &floats[36..48]].concat();
    assert_eq!(
        sent,
        [
            10.0, 0.0, 0.5, 1.0, 0.0, 20.0, -0.5, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 1.0, 2.0, 3.0, 4.0,
            5.0, 6.0, 7.0, 8.0
        ]
    );
}

#[test]
fn color_transform_uniforms_pack_tone_gamut_and_drt_sliders() {
    use vidcut_plan::place::{Converting, GamutMapping, Toning, Work, Working};
    use vidcut_project::color_spaces::{Curve, IDENTITY, Light};
    use vidcut_project::model::TransformToneMapping;

    let converting = Converting {
        input: Curve::Linear,
        output: Curve::Linear,
        white: 203.0,
        matrix: IDENTITY,
        inverse: None,
        forward: None,
        gamut: GamutMapping::Compress {
            knee: 0.8,
            max: 1.1,
            luma: [0.2126, 0.7152, 0.0722],
        },
        tone: Some(Toning {
            method: TransformToneMapping::SaturationPreserving,
            input: Light::Linear,
            output: Light::Linear,
            to_scene: false,
            to_display: false,
            max_input: Some(1000.0),
            max_output: Some(100.0),
            adaptation: 25.0,
            sat_rolloff_start: 50.0,
            sat_rolloff_limit: 2000.0,
            in_luma: [0.2627, 0.678, 0.0593],
        }),
        pre_divide_post_multiply: true,
    };
    let working = Working {
        work: Work::Convert(Box::new(converting)),
        blend: 1.0,
        use_alpha: true,
        masks: Masks::default(),
    };
    let bytes = super::convert_bytes(&converting, &working);
    let u = |k: usize| u32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
    let f = |k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
    assert_eq!(
        (
            bytes.len(),
            u(138),
            u(139),
            [f(140), f(141), f(142), f(143)],
            f(147),
            f(151),
            f(7),
        ),
        (608, 5, 2, [10.0, 0.25, 0.5, 20.0], 0.8, 1.1, 0.0)
    );
    let raw_converting = Converting {
        pre_divide_post_multiply: false,
        ..converting
    };
    let raw_bytes = super::convert_bytes(&raw_converting, &working);
    assert_eq!(
        f32::from_le_bytes(raw_bytes[28..32].try_into().unwrap()),
        1.0
    );
}

#[test]
fn simple_sdr_to_scene_and_hdr_pack_distinct_output_light_codes() {
    use vidcut_plan::place::{Converting, GamutMapping, Toning, Work, Working};
    use vidcut_project::color_spaces::{Curve, IDENTITY, Light};
    use vidcut_project::model::{TransformGamma, TransformToneMapping};

    let pack = |output: Light, to_ootf: bool| {
        let converting = Converting {
            input: TransformGamma::Gamma24.curve(),
            output: Curve::Linear,
            white: 203.0,
            matrix: IDENTITY,
            inverse: None,
            forward: None,
            gamut: GamutMapping::None,
            tone: Some(Toning {
                method: TransformToneMapping::Simple,
                input: Light::Display,
                output,
                to_scene: to_ootf,
                to_display: to_ootf,
                max_input: None,
                max_output: None,
                adaptation: 9.0,
                sat_rolloff_start: 100.0,
                sat_rolloff_limit: 10000.0,
                in_luma: [0.2126, 0.7152, 0.0722],
            }),
            pre_divide_post_multiply: true,
        };
        let working = Working {
            work: Work::Convert(Box::new(converting)),
            blend: 1.0,
            use_alpha: true,
            masks: Masks::default(),
        };
        let bytes = super::convert_bytes(&converting, &working);
        let u = |k: usize| u32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        (u(3), u(136), u(137), u(138))
    };
    assert_eq!(
        (
            pack(Light::Scene { top: None }, false),
            pack(
                Light::Hdr {
                    nits: 1000.0,
                    limit: 1000.0
                },
                true
            ),
        ),
        ((32, 0, 2, 2), (56, 0, 3, 2))
    );
}

#[test]
fn separable_resample_skips_rotated_and_tilted_levels() {
    let mut rotated = vidcut_project::place::Level::centered((3840, 2160), (1920, 1080));
    rotated.back[1] = 1e-4;
    let mut tilted = vidcut_project::place::Level::centered((3840, 2160), (1920, 1080));
    tilted.back[6] = 1e-4;
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let bounds = [0, 0, 1920, 1080];
    assert_eq!(
        (
            super::ResampleSpec::of_level(&rotated, (3840, 2160), bounds, how, 8192).is_some(),
            super::ResampleSpec::of_level(&tilted, (3840, 2160), bounds, how, 8192).is_some(),
        ),
        (false, false)
    );
}

#[test]
fn separable_resample_skips_unscaled_whole_pixel_rect() {
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let whole = super::ResampleSpec::of_rect(
        [0.0, 0.0, 1920.0, 1080.0],
        (1920, 1080),
        (1920, 1080),
        how,
        8192,
    );
    let shifted = super::ResampleSpec::of_rect(
        [0.25, 0.0, 1920.0, 1080.0],
        (1920, 1080),
        (1920, 1080),
        how,
        8192,
    );
    assert_eq!((whole.is_some(), shifted.is_some()), (false, true));
}

#[test]
fn separable_resample_accepts_odd_mip_dimensions() {
    let level = vidcut_project::place::Level::centered((1921, 1081), (192, 108));
    let how = (super::super::RESIZE | super::super::WIDENS, 4, 0, false);
    let spec = super::ResampleSpec::of_level(&level, (1921, 1081), [0, 0, 192, 108], how, 8192)
        .expect("odd mip spec");
    assert_eq!(
        (spec.origin, spec.dst, spec.swapped, spec.plan()),
        (
            [0, 0],
            (192, 108),
            false,
            super::ResamplePlan::XFirst((192, 540))
        )
    );
}

#[test]
fn separable_resample_accepts_quarter_turn_levels() {
    let mut level = vidcut_project::place::Level::centered((400, 200), (200, 400));
    level.back = [0.0, 1.0 / 400.0, 0.0, -1.0 / 200.0, 0.0, 1.0, 0.0, 0.0];
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    assert!(
        super::ResampleSpec::of_level(&level, (400, 200), [0, 0, 200, 400], how, 8192).is_none()
    );
    let mut shifted = level;
    shifted.back[2] = 0.25 / 400.0;
    let shift = super::ResampleSpec::of_level(&shifted, (400, 200), [0, 0, 200, 400], how, 8192)
        .expect("shifted quarter-turn spec");
    assert_eq!(
        (shift.origin, shift.dst, shift.swapped, shift.plan()),
        ([0, 0], (200, 400), true, super::ResamplePlan::SingleY)
    );
    let mut scaled = level;
    scaled.back = [0.0, -1.0 / 200.0, 1.0, 1.0 / 100.0, 0.0, 0.0, 0.0, 0.0];
    let down = super::ResampleSpec::of_level(&scaled, (400, 200), [0, 0, 100, 200], how, 8192)
        .expect("scaled quarter-turn spec");
    assert_eq!(
        (down.origin, down.dst, down.swapped, down.spans),
        ([0, 0], (100, 200), true, [2.0, 2.0])
    );
}

#[test]
fn separable_resample_picks_single_pass_and_smaller_intermediate() {
    use vidcut_project::model::ResizeFilter;

    let sharper = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let single_x = super::ResampleSpec::of_rect(
        [0.0, 0.0, 1920.0, 1080.0],
        (1440, 1080),
        (1920, 1080),
        sharper,
        8192,
    )
    .expect("single_x");
    let single_y = super::ResampleSpec::of_rect(
        [0.0, 0.0, 1920.0, 540.0],
        (1920, 1080),
        (1920, 540),
        sharper,
        8192,
    )
    .expect("single_y");
    let box_up = super::ResampleSpec::of_rect(
        [0.0, 0.0, 3840.0, 2160.0],
        (1920, 1080),
        (3840, 2160),
        (
            super::super::filter_kernel(ResizeFilter::Box) | super::super::WIDENS,
            0,
            0,
            false,
        ),
        8192,
    )
    .expect("box_up");
    let y_first = super::ResampleSpec::of_rect(
        [0.0, 0.0, 3840.0, 540.0],
        (1920, 1080),
        (3840, 540),
        sharper,
        8192,
    )
    .expect("y_first");
    let smoother = super::ResampleSpec::of_rect(
        [0.0, 0.0, 1920.0, 1080.0],
        (1440, 1080),
        (1920, 1080),
        (
            super::super::filter_kernel(ResizeFilter::Smoother) | super::super::WIDENS,
            0,
            0,
            false,
        ),
        8192,
    )
    .expect("smoother");
    assert_eq!(
        (
            single_x.plan(),
            single_y.plan(),
            box_up.plan(),
            y_first.plan(),
            smoother.plan(),
        ),
        (
            super::ResamplePlan::SingleX,
            super::ResamplePlan::SingleY,
            super::ResamplePlan::SingleX,
            super::ResamplePlan::YFirst((1920, 540)),
            super::ResamplePlan::YFirst((1440, 1080)),
        )
    );
}

#[test]
fn separable_resample_clips_flipped_level_to_destination_box() {
    let mut level = vidcut_project::place::Level::centered((400, 200), (200, 100));
    level.back = [-1.0 / 100.0, 0.0, 1.5, 0.0, 1.0 / 50.0, -0.5, 0.0, 0.0];
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let spec =
        super::ResampleSpec::of_level(&level, (400, 200), [0, 0, 200, 100], how, 8192).unwrap();
    assert_eq!(
        (spec.origin, spec.dst, spec.spans),
        ([48, 23], (104, 54), [4.0, 4.0])
    );
}

#[test]
fn write_rgba_bytes_packs_hdr_and_negative_floats() {
    let src = [[-0.25_f32, 0.5, 1.5, 1.0]];
    let mut dst = [0u8; 16];
    super::write_rgba_bytes(&src, &mut dst);
    let got: [f32; 4] =
        std::array::from_fn(|i| f32::from_le_bytes(dst[4 * i..4 * i + 4].try_into().unwrap()));
    assert_eq!(got, [-0.25, 0.5, 1.5, 1.0]);
}

#[test]
fn image_fill_and_soft_over_bytes_pack_unmasked_flag() {
    use crate::burn::Imaged;
    use vidcut_project::model::{ImageEdges, ImageSampling, ShadingMapping};

    let f = |b: &[u8], k: usize| f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
    let img = Imaged {
        fit: ShadingMapping::MaintainAspect,
        edges: ImageEdges::Wrap,
        sampling: ImageSampling::Pixel,
        soft_fill: false,
    };
    let off = super::image_fill_bytes(img, true, [0, 0, 64, 32]);
    let on = super::image_fill_bytes(img, false, [0, 0, 64, 32]);
    assert_eq!((f(&off, 2), f(&on, 2)), (1.0, 0.0));
    let over_off = super::soft_over_bytes(2.0, 0.5, true, [10, 20, 64, 32]);
    let over_on = super::soft_over_bytes(2.0, 0.5, false, [10, 20, 64, 32]);
    assert_eq!(
        (
            [f(&over_off, 0), f(&over_off, 1), f(&over_off, 2)],
            [f(&over_on, 0), f(&over_on, 1), f(&over_on, 2)],
        ),
        ([2.0, 0.5, 1.0], [2.0, 0.5, 0.0])
    );
}

#[test]
fn matte_map_respects_lock_pan_tilt_zoom_and_clockwise_rotate() {
    use vidcut_project::model::MatteTransform;

    let edit_back = [
        1.0 / 64.0,
        0.0,
        -10.0 / 64.0,
        0.0,
        1.0 / 36.0,
        0.0,
        0.0,
        0.0,
    ];
    let free = vidcut_project::place::frame_back((64.0, 36.0));
    let spot = super::Spot::of(&edit_back, free, [64.0, 36.0]);
    let eval = |m: [f64; 9], x: f64, y: f64| -> [f64; 2] {
        let z = m[6] * x + m[7] * y + m[8];
        [
            (m[0] * x + m[1] * y + m[2]) / z,
            (m[3] * x + m[4] * y + m[5]) / z,
        ]
    };
    assert_eq!(eval(super::matte_map(&spot, None), 10.5, 0.5), [0.5, 0.5]);
    let tr = MatteTransform {
        pan: 1024.0,
        tilt: 1024.0,
        ..MatteTransform::default()
    };
    assert_eq!(
        eval(super::matte_map(&spot, Some(&tr)), 16.5, 0.5),
        [0.5, 9.5]
    );
    let rot = MatteTransform {
        rotate: 90.0,
        ..MatteTransform::default()
    };
    let p = eval(super::matte_map(&spot, Some(&rot)), 32.0, 28.0);
    assert!((p[0] - 42.0).abs() < 1e-9 && (p[1] - 18.0).abs() < 1e-9);
}

#[test]
fn grain_bytes_packs_skew_flag_only_off_center() {
    use vidcut_plan::place::{GrainTile, Graining, Work, Working};
    use vidcut_project::model::BlendMode;
    use vidcut_project::place::Masks;

    let make = |skewed: bool, only: bool| {
        let grain = Graining {
            tile: GrainTile {
                ring: 0.16,
                width: 0.1,
                scale: 1.0,
                aspect: 1.0,
                seed: 1,
            },
            frame: 0,
            amount: 0.265,
            saturation: 1.0,
            curve: [0.0, 1.0, 0.0, 0.0],
            tails: [1.0, 1.0, 0.09],
            gains: [1.0; 3],
            offset: 0.5,
            softness: 0.0,
            detail: 0.0,
            tones: [0.5; 3],
            opacity: 1.0,
            mode: BlendMode::Overlay,
            only,
            skewed,
        };
        let working = Working {
            work: Work::Grain(Box::new(grain.clone())),
            blend: 1.0,
            use_alpha: true,
            masks: Masks::default(),
        };
        let bytes = super::grain_bytes(&grain, &working, ([0, 0], false));
        i32::from_le_bytes(bytes[92..96].try_into().unwrap())
    };
    assert_eq!(
        (
            make(false, false),
            make(false, true),
            make(true, false),
            make(true, true)
        ),
        (0, 1, 4, 5)
    );
}

#[test]
fn glow_grid_at_wide_spread_covers_mirror_bounds() {
    use vidcut_plan::place::GlowSpread;

    let spread = GlowSpread {
        across: [1267.2; 3],
        down: [1267.2; 3],
        grid: [32, 32],
    };
    let grid = super::GlowGrid::of(&spread, (1920, 1080), false);
    assert_eq!(
        (
            grid.step,
            grid.low,
            grid.last,
            grid.nodes,
            grid.ways().len()
        ),
        ([8, 8], [-16, -16], [1904, 1072], [241, 137], 2)
    );
}

#[test]
fn merge_bytes_packs_multi_step_fold_chain_and_frame_size() {
    use vidcut_plan::place::{Fold, FoldStep};
    use vidcut_project::model::MergeEdges;

    let usual = Merging::of(&Merge::default(), 1.0, (512.0, 256.0), Masks::default());
    let m = Merging {
        fold: Some(Box::new(Fold {
            steps: vec![
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Duplicate,
                },
                FoldStep {
                    place: [1.0, 0.0, 50.0, 0.0, 1.0, -10.0],
                    edges: MergeEdges::Wrap,
                },
            ],
            after: [1.0, 0.0, 25.0, 0.0, 1.0, 5.0],
            frame: [512.0, 256.0],
        })),
        ..usual
    };
    let bytes = super::merge_bytes(&m, false, None);
    assert_eq!(bytes.len(), 496);
    let f: Vec<f32> = (0..bytes.len() / 4)
        .map(|k| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()))
        .collect();
    assert_eq!(&f[48..52], &[2.0, 512.0, 256.0, 0.0]);
    assert_eq!(&f[52..60], &[1.0, 0.0, 25.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
    assert_eq!(&f[60..68], &[1.0, 0.0, 100.0, 2.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(&f[68..76], &[1.0, 0.0, 50.0, 1.0, 0.0, 1.0, -10.0, 0.0]);
    assert_eq!(&f[76..84], &[0.0; 8]);
}

#[test]
fn merge_columns_enables_two_pass_for_canvas_and_axis_aligned_fold_chain() {
    use vidcut_plan::place::{Fold, FoldStep};
    use vidcut_project::model::MergeEdges;

    let small = Merge {
        size: Some(0.05),
        filter_method: Some(FilterMethod::Sinc),
        ..Merge::default()
    };
    let canvas = Merging::of(&small, 1.0, (512.0, 256.0), Masks::default());
    assert_eq!(super::merge_columns(&canvas, (512, 256)), Some((0, 512)));
    let aligned_fold = Merging {
        edges: MergeEdges::Wrap,
        fold: Some(Box::new(Fold {
            steps: vec![
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Duplicate,
                },
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Wrap,
                },
            ],
            after: [20.0, 0.0, -4864.0, 0.0, 20.0, -2432.0],
            frame: [512.0, 256.0],
        })),
        ..canvas.clone()
    };
    assert_eq!(
        super::merge_columns(&aligned_fold, (512, 256)),
        Some((0, 512))
    );
    let tilted_fold = Merging {
        fold: Some(Box::new(Fold {
            steps: vec![FoldStep {
                place: [0.866, -0.5, 0.0, 0.5, 0.866, 0.0],
                edges: MergeEdges::Wrap,
            }],
            after: [20.0, 0.0, 0.0, 0.0, 20.0, 0.0],
            frame: [512.0, 256.0],
        })),
        ..aligned_fold
    };
    assert_eq!(super::merge_columns(&tilted_fold, (512, 256)), None);
}

#[test]
fn merge_columns_enables_separable_upscale_and_rows_for_turned_merge() {
    let make = |size: f64, angle: f64, filter: FilterMethod| {
        let merge = Merge {
            size: Some(size),
            angle: Some(angle),
            filter_method: Some(filter),
            ..Merge::default()
        };
        Merging::of(&merge, 1.0, (512.0, 256.0), Masks::default())
    };
    let sinc_up = make(2.0, 0.0, FilterMethod::Sinc);
    let linear_up = make(2.0, 0.0, FilterMethod::Linear);
    let box_up = make(2.0, 0.0, FilterMethod::Box);
    let gauss_one = make(1.0, 0.0, FilterMethod::Gaussian);
    let turned = make(2.0, 15.0, FilterMethod::Sinc);
    assert_eq!(
        (
            super::merge_columns(&sinc_up, (512, 256)),
            super::merge_rows(&sinc_up, (512, 256)),
            super::merge_columns(&linear_up, (512, 256)),
            super::merge_columns(&box_up, (512, 256)),
            super::merge_columns(&gauss_one, (512, 256)),
            super::merge_columns(&turned, (512, 256)).is_some(),
            super::merge_rows(&turned, (512, 256)).is_some(),
        ),
        (Some((0, 512)), None, None, None, Some((0, 512)), true, true,)
    );
}

#[test]
fn separable_resample_unpacks_high_bit_bilinear_and_box_kernels() {
    use vidcut_project::model::ResizeFilter;

    for (filter, want_kind) in [(ResizeFilter::Bilinear, 8u32), (ResizeFilter::Box, 9u32)] {
        let kernel = super::super::filter_kernel(filter) | super::super::WIDENS;
        let scaled = super::ResampleSpec::of_rect(
            [0.0, 0.0, 128.0, 64.0],
            (32, 16),
            (128, 64),
            (kernel, 0, 0, false),
            8192,
        )
        .expect("scaled spec");
        assert_eq!(scaled.kind, want_kind);
        let shifted = super::ResampleSpec::of_rect(
            [0.25, 0.0, 32.0, 16.0],
            (32, 16),
            (32, 16),
            (kernel, 0, 0, false),
            8192,
        )
        .expect("subpixel shifted spec");
        assert_eq!(shifted.kind, want_kind);
        let whole = super::ResampleSpec::of_rect(
            [0.0, 0.0, 32.0, 16.0],
            (32, 16),
            (32, 16),
            (kernel, 0, 0, false),
            8192,
        );
        assert!(whole.is_none());
    }
}

#[test]
fn separable_resample_keeps_quarter_turn_spans_per_axis() {
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let mut shrink_u = vidcut_project::place::Level::centered((400, 200), (200, 200));
    shrink_u.back = [0.0, 1.0 / 200.0, 0.0, -1.0 / 200.0, 0.0, 1.0, 0.0, 0.0];
    let spec_u = super::ResampleSpec::of_level(&shrink_u, (400, 200), [0, 0, 200, 200], how, 8192)
        .expect("quarter-turn u shrink");
    let mut shrink_v = vidcut_project::place::Level::centered((400, 200), (100, 400));
    shrink_v.back = [0.0, 1.0 / 400.0, 0.0, -1.0 / 100.0, 0.0, 1.0, 0.0, 0.0];
    let spec_v = super::ResampleSpec::of_level(&shrink_v, (400, 200), [0, 0, 100, 400], how, 8192)
        .expect("quarter-turn v shrink");
    assert_eq!(
        (spec_u.spans, spec_u.plan(), spec_v.spans, spec_v.plan()),
        (
            [1.0, 2.0],
            super::ResamplePlan::SingleY,
            [2.0, 1.0],
            super::ResamplePlan::SingleX,
        )
    );
}

#[test]
fn separable_resample_checks_both_endpoints_before_snapping_axis() {
    let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
    let drift_x = super::ResampleSpec::of_rect(
        [0.0, 0.0, 3840.0 / 1.00009, 2160.0],
        (3840, 2160),
        (3840, 2160),
        how,
        8192,
    )
    .expect("near-unit x drift must still resample");
    let drift_y = super::ResampleSpec::of_rect(
        [0.0, 0.0, 3840.0, 2160.0 / 1.00009],
        (1920, 2160),
        (3840, 2160),
        how,
        8192,
    )
    .expect("near-unit y drift with x scale");
    assert_eq!(
        (drift_x.plan(), drift_y.plan()),
        (
            super::ResamplePlan::SingleX,
            super::ResamplePlan::YFirst((1920, 2160)),
        )
    );
}

#[test]
fn uniform_ring_cursor_wraps_circularly_and_protects_concurrent_batches() {
    use super::{RingCursor, RingStep};

    let mut ring = RingCursor::new(256, 1024);
    let b1 = [
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
    ];
    let flush1 = ring.finish_batch(true, 0);
    let b2 = [
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
        ring.allocate(100, 256, false),
    ];
    let flush2 = ring.finish_batch(true, 0);
    let mut overlap = RingCursor::new(256, 1024);
    let o1 = overlap.allocate(100, 256, true);
    let o_flush = overlap.finish_batch(false, 0);
    let o2 = overlap.allocate(600, 256, true);
    let o3 = overlap.allocate(100, 256, true);
    overlap.sync_epoch(1);
    let o4 = overlap.allocate(600, 256, false);
    let o5 = overlap.allocate(100, 256, false);
    assert_eq!(
        (b1, flush1, b2, flush2, (o1, o_flush, o2, o3, o4, o5)),
        (
            [
                RingStep::Write(0),
                RingStep::Write(256),
                RingStep::Write(512),
            ],
            (0, 768),
            [
                RingStep::Write(768),
                RingStep::Wrap {
                    flush: (768, 1024),
                    at: 0,
                },
                RingStep::Write(256),
                RingStep::Write(512),
                RingStep::Grow {
                    flush: (0, 768),
                    cap: 2048,
                },
            ],
            (0, 256),
            (
                RingStep::Write(0),
                (0, 256),
                RingStep::Write(256),
                RingStep::Grow {
                    flush: (256, 1024),
                    cap: 1024,
                },
                RingStep::Write(256),
                RingStep::Wrap {
                    flush: (0, 1024),
                    at: 0,
                },
            ),
        )
    );
}
