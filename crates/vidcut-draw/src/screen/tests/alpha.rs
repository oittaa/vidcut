use std::sync::Arc;

use super::{assert_rgba, exr_split, offscreen_test_lock, placed_with_grade, read_rgba, uv_ramp};
use crate::screen::drawing;
use vidcut_media::card::offscreen;

#[test]
#[ignore]
fn alpha_output_preserves_straight_rgb_where_media_alpha_is_zero() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    grade.nodes[0].key.gain = 0.5;
    grade.alpha = Some(AlphaOutput {
        link: Some(GradeLink::key(1)),
    });
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.1, 0.05, 0.5]);
    assert_rgba(read_rgba(&out, 12, 8), [0.4, 0.1, 0.05, 0.5]);
}

#[test]
#[ignore]
fn alpha_output_composites_zero_alpha_rgb_over_background() {
    use crate::screen::Over;
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let bg = crate::screen::Picture::new(
        exr_split([0.2, 0.4, 0.6, 1.0], [0.2, 0.4, 0.6, 1.0]),
        0,
        None,
        None,
    );
    let fg = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let base = Arc::new(bg.with_over(vec![Over {
        picture: fg,
        weight: vidcut_plan::render::WHOLE,
    }]));
    let mut grade = Grade::usual([16.0, 16.0]);
    grade.nodes[0].key.gain = 0.5;
    grade.alpha = Some(AlphaOutput {
        link: Some(GradeLink::key(1)),
    });
    let placed = [
        vec![placed_with_grade(None)],
        vec![placed_with_grade(Some(grade))],
    ];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(&on),
        Some(&base),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 12, 8), [0.5, 0.3, 0.35, 1.0]);
}

#[test]
#[ignore]
fn alpha_output_preserves_premultiplied_rgb_where_media_alpha_is_zero() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Grade, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.4, 0.1, 0.05, 0.5], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Premultiplied),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    grade.alpha = Some(AlphaOutput { link: None });
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
    assert_rgba(read_rgba(&out, 12, 8), [0.8, 0.2, 0.1, 1.0]);
}

#[test]
#[ignore]
fn without_alpha_output_straight_alpha_still_zeroes_transparent_rgb() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, Grade, GradeTool, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
        c.gain = [0.5, 0.5, 0.5, 0.5];
    }
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.1, 0.05, 1.0]);
    assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 0.0]);
}

#[test]
#[ignore]
fn alpha_output_grades_zero_alpha_rgb() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Grade, GradeTool, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.4, 0.2, 0.0], [0.8, 0.4, 0.2, 1.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
        c.gain = [0.5, 0.5, 0.5, 0.5];
    }
    grade.alpha = Some(AlphaOutput { link: None });
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.2, 0.1, 1.0]);
}

#[test]
#[ignore]
fn alpha_output_keeps_cropped_region_black() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Crop, Grade, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.4, 0.2, 0.0], [0.8, 0.4, 0.2, 1.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    grade.alpha = Some(AlphaOutput { link: None });
    let mut placed_item = placed_with_grade(Some(grade));
    placed_item.picture.crop = Crop {
        right: 0.5,
        ..Crop::default()
    };
    let placed = [vec![placed_item]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
#[ignore]
fn without_alpha_output_graded_premultiplied_still_zeroes_zero_alpha() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, Grade, GradeTool, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.4, 0.1, 0.05, 0.5], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Premultiplied),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
        c.gain = [0.5, 0.5, 0.5, 0.5];
    }
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 4, 8), [0.2, 0.05, 0.025, 0.5]);
    assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 0.0]);
}

#[test]
#[ignore]
fn alpha_output_on_last_node_stack_layer_keeps_zero_alpha_rgb() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let pic = Arc::new(
        crate::screen::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.0, 0.6, 0.9, 0.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let mut grade = Grade::usual([16.0, 16.0]);
    grade.nodes[0].key.gain = 0.25;
    grade.alpha = Some(AlphaOutput {
        link: Some(GradeLink::key(1)),
    });
    let mut layer2 = Grade::usual([16.0, 16.0]);
    layer2.alpha = Some(AlphaOutput { link: None });
    grade.layers.push(layer2);
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.6, 0.9, 1.0]);
}

#[test]
#[ignore]
fn screen_viewer_alpha_keeps_clear_areas_and_opaque_clip() {
    use vidcut_project::model::TimelineSpace;

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let pic = Arc::new(crate::screen::Picture::new(uv_ramp(w, h), 0, None, None));
    let mut item = placed_with_grade(None);
    item.picture.zoom = Some([0.5, 0.5]);
    let placed = [vec![item]];
    let at = |img: &super::super::Image, x: u32, y: u32| -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        [
            img.rgba[i],
            img.rgba[i + 1],
            img.rgba[i + 2],
            img.rgba[i + 3],
        ]
    };

    let mut screen = super::super::Screen::new();
    screen.set_alpha(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let direct = screen.read(drawing(&on)).expect("direct viewer read");
    assert_eq!(at(&direct, 2, 2), [0, 0, 0, 0]);
    assert_eq!(at(&direct, 32, 18)[3], 255);

    screen.scoping(true);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let wide_sdr = screen.read(drawing(&on)).expect("wide sdr viewer read");
    assert_eq!(at(&wide_sdr, 2, 2), [0, 0, 0, 0]);
    assert_eq!(at(&wide_sdr, 32, 18)[3], 255);

    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Pq),
        w,
        h,
    );
    let wide_pq = screen.read(drawing(&on)).expect("wide pq viewer read");
    assert_eq!(at(&wide_pq, 2, 2), [0, 0, 0, 0]);
    assert_eq!(at(&wide_pq, 32, 18)[3], 255);

    screen.set_alpha(false);
    screen.scoping(false);
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let opaque = screen.read(drawing(&on)).expect("opaque viewer read");
    assert_eq!(at(&opaque, 2, 2), [0, 0, 0, 255]);
    assert_eq!(at(&opaque, 32, 18)[3], 255);
}
