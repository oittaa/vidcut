use crate::render::Placed;
use vidcut_project::model::*;

use super::super::*;
use vidcut_project::place::*;

#[test]
fn a_keyed_blur_takes_its_strength_on_the_source_frame() {
    let mut effect = vidcut_project::model::EffectType::GaussianBlur.made();
    effect.keys = vec![vidcut_project::model::EffectKeys {
        value: vidcut_project::model::EffectValue::Strength,
        keys: vec![vidcut_project::model::Keyframe {
            frame: 30,
            value: 0.6,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        }],
        y: Vec::new(),
    }];
    let placed = Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture: Picture {
            effects: vec![effect],
            ..Picture::default()
        },
        mapped: None,
        run: None,
        source: 30,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    let placing = Placing::whole(&[placed], (1920.0, 1080.0));
    let Work::Blur(b) = &placing.effects[0].work else {
        panic!("a blur");
    };
    assert_eq!((b.across[0] * 100.0).round(), 3888.0);
}

#[test]
fn a_blur_on_a_portrait_frame_follows_the_area_of_its_picture() {
    let placed = Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture: Picture {
            effects: vec![vidcut_project::model::EffectType::GaussianBlur.made()],
            ..Picture::default()
        },
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    let placing = Placing::whole(&[placed], (1080.0, 1920.0));
    let Work::Blur(b) = &placing.effects[0].work else {
        panic!("a blur");
    };
    assert_eq!((b.across[0] * 1000.0).round(), 17280.0);
    assert_eq!((b.down[0] * 1000.0).round(), 17280.0);
}

#[test]
fn the_largest_zoom_key_sets_the_detail() {
    let picture = Picture {
        zoom_keys: vec![
            vidcut_project::model::Keyframe {
                frame: 0,
                value: 0.1,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            },
            vidcut_project::model::Keyframe {
                frame: 30,
                value: 0.4,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            },
        ],
        zoom_y_keys: vidcut_project::keyframes::y_keys(
            &[vidcut_project::model::Keyframe {
                frame: 0,
                value: 0.1,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            }],
            &[0.1],
        ),
        ..Picture::default()
    };
    let placed = Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture,
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    assert_eq!(detail(&[placed]), 0.4);
}

fn framed(size: [f64; 2], turn: f64, fit: [f64; 4]) -> OnFrame {
    OnFrame {
        size,
        middle: [960.0, 540.0],
        turn,
        frame: 0,
        held: 0,
        fit,
        canvas: [1920.0, 1080.0],
        back: frame_back((1920.0, 1080.0)),
    }
}

fn mosaic_at(place: [f64; 2]) -> EffectKind {
    EffectKind::MosaicBlur(MosaicBlur {
        position: Some(place),
        ..MosaicBlur::default()
    })
}

fn vignette_at(mode: VignetteMode, center: [f64; 2]) -> EffectKind {
    EffectKind::Vignette(Vignette {
        operating_mode: Some(mode),
        center: Some(center),
        ..Vignette::default()
    })
}

pub(super) fn whole(p: [f64; 2]) -> [f64; 2] {
    p.map(|v| (v * 1e6).round() / 1e6)
}

#[test]
fn a_mosaic_position_turns_with_the_picture() {
    let on = framed([1000.0, 500.0], 90.0, [0.0, 0.0, 1920.0, 1080.0]);
    let (value, at) = on.point_of(&mosaic_at([0.75, 0.5])).expect("point");
    assert_eq!((value, whole(at)), (EffectValue::Position, [960.0, 290.0]));
}

#[test]
fn a_frame_point_gives_the_mosaic_position_on_the_turned_picture() {
    let on = framed([1000.0, 500.0], 90.0, [0.0, 0.0, 1920.0, 1080.0]);
    let place = on.place_of(&mosaic_at([0.5, 0.5]), [960.0, 290.0]);
    assert_eq!(place.map(whole), Some([0.75, 0.5]));
}

#[test]
fn a_vignette_center_counts_in_the_fitted_picture() {
    let on = framed([2880.0, 2160.0], 0.0, [240.0, 0.0, 1440.0, 1080.0]);
    let kind = vignette_at(VignetteMode::Advanced, [0.25, 0.75]);
    assert_eq!(
        on.point_of(&kind),
        Some((EffectValue::Center, [600.0, 270.0]))
    );
}

#[test]
fn a_frame_point_gives_the_vignette_center_in_the_fitted_picture() {
    let on = framed([1440.0, 1080.0], 30.0, [240.0, 0.0, 1440.0, 1080.0]);
    let kind = vignette_at(VignetteMode::Advanced, [0.5, 0.5]);
    assert_eq!(on.place_of(&kind, [600.0, 270.0]), Some([0.25, 0.75]));
}

#[test]
fn a_basic_vignette_has_no_point() {
    let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
    let kind = vignette_at(VignetteMode::Basic, [0.25, 0.75]);
    assert_eq!(on.point_of(&kind), None);
}

#[test]
fn a_gaussian_blur_has_no_point() {
    let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
    let kind = EffectKind::GaussianBlur(vidcut_project::model::GaussianBlur::default());
    assert_eq!(on.point_of(&kind), None);
}

#[test]
fn the_zoom_is_the_picture_over_its_fit() {
    let on = framed([2880.0, 1080.0], 0.0, [240.0, 0.0, 1440.0, 1080.0]);
    assert_eq!(on.zoom(), [2.0, 1.0]);
}

#[test]
fn default_color_space_transform_uses_davinci_tone_mapping() {
    let c = Converting::of(&ColorSpaceTransform::default());
    let tone = c.tone.expect("tone");
    assert_eq!(
        (tone.method, tone.adaptation, c.gamut, c.still()),
        (
            TransformToneMapping::DaVinci,
            9.0,
            GamutMapping::None,
            false
        )
    );
}

#[test]
fn none_tone_mapping_with_matching_sides_is_still() {
    let t = ColorSpaceTransform {
        tone_mapping: Some(TransformToneMapping::None),
        ..ColorSpaceTransform::default()
    };
    assert!(Converting::of(&t).still());
}

#[test]
fn saturation_compression_carries_output_luminance_and_sliders() {
    let t = ColorSpaceTransform {
        output_color_space: Some(vidcut_project::model::TransformSpace::Rec709),
        gamut_mapping: Some(TransformGamutMapping::SaturationCompression),
        saturation_knee: Some(0.8),
        saturation_max: Some(1.1),
        ..ColorSpaceTransform::default()
    };
    let GamutMapping::Compress { knee, max, luma } = Converting::of(&t).gamut else {
        panic!("compress");
    };
    let rounded = luma.map(|v| (v * 1e6).round() / 1e6);
    assert_eq!(
        (knee, max, rounded),
        (0.8, 1.1, [0.212639, 0.715169, 0.072192])
    );
}

#[test]
fn saturation_preserving_carries_input_luminance_and_rolloff() {
    let t = ColorSpaceTransform {
        input_color_space: Some(vidcut_project::model::TransformSpace::Rec2020),
        tone_mapping: Some(TransformToneMapping::SaturationPreserving),
        sat_rolloff_start: Some(50.0),
        sat_rolloff_limit: Some(2000.0),
        ..ColorSpaceTransform::default()
    };
    let tone = Converting::of(&t).tone.expect("tone");
    let rounded = tone.in_luma.map(|v| (v * 1e6).round() / 1e6);
    assert_eq!(
        (tone.sat_rolloff_start, tone.sat_rolloff_limit, rounded),
        (50.0, 2000.0, [0.2627, 0.677998, 0.059302])
    );
}

#[test]
fn custom_max_input_applies_only_to_drt_methods() {
    let max_in = |method| {
        let t = ColorSpaceTransform {
            tone_mapping: Some(method),
            custom_max_input: Some(true),
            max_input: Some(1000.0),
            ..ColorSpaceTransform::default()
        };
        Converting::of(&t).tone.and_then(|x| x.max_input)
    };
    assert_eq!(
        [
            max_in(TransformToneMapping::Clip),
            max_in(TransformToneMapping::Simple),
            max_in(TransformToneMapping::DaVinci),
        ],
        [None, None, Some(1000.0)]
    );
}

#[test]
fn simple_display_to_scene_skips_ootf_steps() {
    let t = ColorSpaceTransform {
        input_gamma: Some(vidcut_project::model::TransformGamma::Gamma24),
        output_gamma: Some(vidcut_project::model::TransformGamma::SonySLog3),
        tone_mapping: Some(TransformToneMapping::Simple),
        ..ColorSpaceTransform::default()
    };
    let tone = Converting::of(&t).tone.expect("tone");
    assert_eq!(
        (tone.input, tone.output, tone.to_scene, tone.to_display),
        (
            vidcut_project::color_spaces::Light::Display,
            vidcut_project::color_spaces::Light::Scene { top: None },
            false,
            false
        )
    );
}

#[test]
fn simple_display_to_hdr_enables_ootf_steps() {
    let t = ColorSpaceTransform {
        input_gamma: Some(vidcut_project::model::TransformGamma::Gamma24),
        output_gamma: Some(vidcut_project::model::TransformGamma::Rec2100St2084),
        tone_mapping: Some(TransformToneMapping::Simple),
        ..ColorSpaceTransform::default()
    };
    let tone = Converting::of(&t).tone.expect("tone");
    assert_eq!(
        (tone.to_scene, tone.to_display, tone.output.code()),
        (true, true, 3)
    );
}

#[test]
fn both_ootf_boxes_match_forward_only_regardless_of_standard_or_tone_mapping() {
    use vidcut_project::model::TransformGamma as G;

    for (in_g, out_g, standard, tone) in [
        (
            G::Rec2100Hlg,
            G::Rec2100St2084,
            false,
            TransformToneMapping::None,
        ),
        (
            G::Rec2100Hlg,
            G::Rec2100St2084,
            true,
            TransformToneMapping::None,
        ),
        (G::SonySLog3, G::Gamma24, true, TransformToneMapping::Clip),
        (
            G::Gamma24,
            G::Rec2100St2084,
            false,
            TransformToneMapping::DaVinci,
        ),
    ] {
        let base = ColorSpaceTransform {
            input_gamma: Some(in_g),
            output_gamma: Some(out_g),
            hdr_standard_conversion: Some(standard),
            tone_mapping: Some(tone),
            forward_ootf: Some(true),
            ..ColorSpaceTransform::default()
        };
        let both = ColorSpaceTransform {
            inverse_ootf: Some(true),
            ..base.clone()
        };
        assert_eq!(
            Converting::of(&both),
            Converting::of(&base),
            "{in_g:?}->{out_g:?} standard={standard} tone={tone:?}"
        );
    }
}

#[test]
fn forward_ootf_preserves_hdr_and_dci_output_light_without_double_ootf() {
    use vidcut_project::model::TransformGamma as G;

    let pq = ColorSpaceTransform {
        input_gamma: Some(G::SonySLog3),
        output_gamma: Some(G::Rec2100St2084),
        tone_mapping: Some(TransformToneMapping::Clip),
        forward_ootf: Some(true),
        ..ColorSpaceTransform::default()
    };
    let pq_tone = Converting::of(&pq).tone.expect("tone");
    assert_eq!(
        (pq_tone.output, pq_tone.to_scene, pq_tone.to_display),
        (
            vidcut_project::color_spaces::Light::Hdr {
                nits: 1000.0,
                limit: 1000.0
            },
            false,
            false
        )
    );
    let dci = ColorSpaceTransform {
        input_gamma: Some(G::SonySLog3),
        output_gamma: Some(G::Dci),
        tone_mapping: Some(TransformToneMapping::Clip),
        forward_ootf: Some(true),
        custom_max_output: Some(true),
        max_output: Some(48.0),
        ..ColorSpaceTransform::default()
    };
    let dci_tone = Converting::of(&dci).tone.expect("tone");
    assert_eq!(
        (
            dci_tone.output,
            dci_tone.to_scene,
            dci_tone.to_display,
            dci_tone.max_output
        ),
        (
            vidcut_project::color_spaces::Light::Display,
            false,
            false,
            Some(48.0)
        )
    );
}

#[test]
fn film_grain_skewed_flag_and_curve_do_not_depend_on_strength() {
    let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
    let centered = Graining::of(&FilmGrain::default(), &on);
    let low = Graining::of(
        &FilmGrain {
            symmetry: Some(0.2),
            grain_strength: Some(0.25),
            ..FilmGrain::default()
        },
        &on,
    );
    let high = Graining::of(
        &FilmGrain {
            symmetry: Some(0.2),
            grain_strength: Some(1.0),
            ..FilmGrain::default()
        },
        &on,
    );
    assert_eq!(
        (
            centered.skewed,
            centered.curve,
            low.skewed,
            high.skewed,
            low.curve,
            high.curve,
        ),
        (
            false,
            [0.0, 1.0, 0.0, 0.0],
            true,
            true,
            [-0.07522, 0.71945, -0.6292, -5.30187],
            [-0.07522, 0.71945, -0.6292, -5.30187],
        )
    );
}

#[test]
fn glow_spread_scales_sigma_and_grid_with_zoom() {
    let zoomed = framed([3840.0, 2160.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
    let wide = Glowing::of(
        &Glow {
            spread: Some(3.0),
            ..Glow::default()
        },
        &zoomed,
    );
    let wider = Glowing::of(
        &Glow {
            spread: Some(6.0),
            ..Glow::default()
        },
        &zoomed,
    );
    let round = |v: f64| (v * 1e5).round() / 1e5;
    assert_eq!(
        (
            round(wide.first.across[0]),
            wide.first.grid,
            round(wider.first.across[0]),
            wider.first.grid,
        ),
        (1267.2, [32, 32], 2534.4, [64, 64])
    );
}

#[test]
fn film_grain_freeze_before_first_keyframe_uses_clip_start_frame() {
    use crate::place::Placing;
    use crate::render::Placed;
    use vidcut_project::effect_keys::Keyed;
    use vidcut_project::model::{Effect, EffectType, EffectValue, Picture};

    let grain_frame = |e: &Effect, frame: i64, source: i64| -> i64 {
        let p = Placed {
            clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
            transition: None,
            picture: Picture {
                effects: vec![e.clone()],
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source,
            frame,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        let placed = Placing::whole(&[p], (1920.0, 1080.0));
        match &placed.effects[0].work {
            Work::Grain(g) => g.frame,
            _ => panic!("expected grain"),
        }
    };

    let mut single = EffectType::FilmGrain.made();
    single.put_point(EffectValue::Freeze, 12, [1.0, 0.0]);
    assert_eq!(grain_frame(&single, 0, 0), 0);
    assert_eq!(grain_frame(&single, 5, 5), 0);
    assert_eq!(grain_frame(&single, 12, 12), 12);
    assert_eq!(grain_frame(&single, 18, 18), 12);

    let mut trimmed = EffectType::FilmGrain.made();
    trimmed.put_point(EffectValue::Freeze, 22, [1.0, 0.0]);
    assert_eq!(grain_frame(&trimmed, 5, 15), 0);
    assert_eq!(grain_frame(&trimmed, 15, 25), 12);

    let mut ramp = EffectType::FilmGrain.made();
    ramp.put_point(EffectValue::Freeze, 3, [0.0, 0.0]);
    ramp.put_point(EffectValue::Freeze, 6, [1.0, 0.0]);
    assert_eq!(grain_frame(&ramp, 4, 4), 4);
    assert_eq!(grain_frame(&ramp, 5, 5), 3);
    assert_eq!(grain_frame(&ramp, 7, 7), 6);
}
