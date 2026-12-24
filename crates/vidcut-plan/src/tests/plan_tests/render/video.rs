use serde_json::json;

use crate::test_support::timeline_tape;
use crate::test_support::{Fixture, track, track_mut};
use vidcut_project::model::*;
use vidcut_project::time::Rational;

use super::{dissolve, fixture, req, shown};
use vidcut_plan::render::*;
use vidcut_project::lookup;
use vidcut_project::pace::composed_over;

#[test]
fn sections_of_an_inner_clip_end_with_the_run_of_the_compound_clip() {
    let speed = |list: &[(i64, f64, f64)]| vidcut_project::model::Speed {
        sections: list
            .iter()
            .map(|&(at, from, speed)| Section {
                at,
                from,
                speed,
                ease: None,
            })
            .collect::<Vec<_>>()
            .into(),
        skip: 0,
        effect: None,
    };
    let mut f = fixture();
    let id = f.append("m1", 0, 70);
    let mut c = f.editor.project().clip(&f.sheet(), id).unwrap().cloned();
    c.speed = Some(speed(&[(0, 0.0, 2.0), (10, 20.0, 1.0)]));
    let own = speed(&[(0, 0.0, 1.0), (20, 20.0, 2.0), (40, 60.0, 1.0)]);
    let made = composed_over(&own, &c, 0);
    let got: Vec<_> = made
        .sections
        .iter()
        .map(|s| (s.at, s.from, s.speed))
        .collect();
    assert_eq!(got, [(0, 0.0, 2.0), (10, 20.0, 2.0), (30, 60.0, 1.0)]);
}

fn auto_for_hdr_slow_motion() -> Retime {
    let f = fixture();
    let p = f.editor.project();
    let mut m = p.media.iter().next().unwrap().clone();
    m.info.video.as_mut().unwrap().hdr = Some(vidcut_project::model::Hdr::Pq);
    retime_at(ClipRetime::Project, 0.5, &m, &p.flat_settings())
}

#[cfg(not(target_os = "macos"))]
#[test]
fn auto_gives_hdr_slow_motion_ai_fast() {
    assert_eq!(auto_for_hdr_slow_motion(), Retime::AiFast);
}

#[cfg(target_os = "macos")]
#[test]
fn auto_gives_hdr_slow_motion_the_ai_of_macos() {
    assert_eq!(auto_for_hdr_slow_motion(), Retime::Macos);
}

#[test]
fn a_dissolve_shows_each_frame_at_the_level_of_its_middle() {
    let ramp = Ramp {
        at: 0,
        of: 4,
        falling: false,
        held: false,
        moved: false,
    };
    let levels: Vec<(i64, i64)> = (0..4).map(|k| ramp.fraction(k)).collect();
    assert_eq!(levels, [(1, 8), (3, 8), (5, 8), (7, 8)]);
}

#[test]
fn a_falling_level_starts_where_a_rising_one_ends() {
    let ramp = Ramp {
        at: 0,
        of: 4,
        falling: true,
        held: false,
        moved: false,
    };
    assert_eq!(ramp.fraction(0), (7, 8));
}

#[test]
fn a_weight_is_the_level_in_sixty_five_thousandths_rounded() {
    let ramp = Ramp {
        at: 0,
        of: 3,
        falling: false,
        held: false,
        moved: false,
    };
    assert_eq!(ramp.weight(0), 10923);
}

#[test]
fn a_dip_to_red_brings_the_color_up_then_down() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let dip = json!({"type": "dip_to_color", "color": "#ff0000"});
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "transition": dip}),
    );
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 100).unwrap();
    let halves: Vec<([u8; 3], bool)> = plan
        .video
        .iter()
        .filter_map(|p| {
            p.layers().into_iter().find_map(|(l, ramp)| match l {
                VideoPiece::Generated {
                    picture: Generated::SolidColor { color },
                    ..
                } => Some((*color, ramp?.falling)),
                _ => None,
            })
        })
        .collect();
    assert_eq!(halves, [([255, 0, 0], false), ([255, 0, 0], true)]);
}

#[test]
fn a_fade_from_black_shows_the_clip_over_black() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c3 = f.append("m1", 50, 100);
    req(&mut f, "edit.delete", json!({"clips": c1, "lift": true}));
    let p = dissolve(&f, None, Some(c3), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 0, 100).unwrap();
    assert_eq!(
        shown(&plan),
        ["black+45", "m1@45+10 at 0/10 over black+10", "m1@55+45"]
    );
}

#[test]
fn a_fade_to_black_shows_the_clip_falling_over_black() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c3 = f.append("m1", 50, 100);
    req(&mut f, "edit.delete", json!({"clips": c3, "lift": true}));
    let p = dissolve(&f, Some(c1), None, 0, 10);
    let plan = flatten(&p, &p.open_sheet(), 0, 60).unwrap();
    assert_eq!(
        shown(&plan),
        ["m1@0+50", "m1@50+10 at 0/10 falling over black+10"]
    );
}

#[test]
fn a_cross_dissolve_shows_the_clip_after_the_cut_over_the_one_before() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c3 = f.append("m2", 10, 60);
    let p = dissolve(&f, Some(c1), Some(c3), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 0, 100).unwrap();
    assert_eq!(
        shown(&plan),
        [
            "m1@0+45",
            "m1@45+10 at 0/10 falling, m2@5+10 at 0/10 over black+10",
            "m2@15+45"
        ]
    );
}

#[test]
fn a_plan_starting_inside_a_dissolve_starts_its_ramp_there() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c3 = f.append("m2", 10, 60);
    let p = dissolve(&f, Some(c1), Some(c3), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 48, 52).unwrap();
    assert_eq!(
        shown(&plan),
        ["m1@48+4 at 3/10 falling, m2@8+4 at 3/10 over black+4"]
    );
}

#[test]
fn a_dissolve_whose_frames_hold_another_clip_plays_as_a_cut() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c2 = f.append("m2", 10, 13);
    f.append("m1", 60, 100);
    let p = dissolve(&f, Some(c1), Some(c2), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 0, 93).unwrap();
    assert_eq!(shown(&plan), ["m1@0+50", "m2@10+3", "m1@60+40"]);
}

#[test]
fn a_wipe_plays_as_a_cut() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 50);
    let c2 = f.append("m2", 10, 60);
    let mut p = dissolve(&f, Some(c1), Some(c2), 5, 5);
    let sheet = p.open_sheet();
    let track = track_mut(&mut p, &sheet, "V1").unwrap();
    track
        .transitions
        .change(|list| list[0].kind = TransitionKind::Other);
    let plan = flatten(&p, &sheet, 0, 100).unwrap();
    assert_eq!(shown(&plan), ["m1@0+50", "m2@10+50"]);
}

#[test]
fn video_pieces_follow_clips_gaps_and_disabled_clips() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    f.append("m3", 0, 50);
    f.append("m1", 100, 150);
    req(&mut f, "edit.delete", json!({"clips": "c3", "lift": true}));
    req(&mut f, "clip.set", json!({"clips": "c4", "enabled": false}));
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 200).unwrap();
    let kinds: Vec<(String, i64)> = plan
        .video
        .iter()
        .map(|v| match v {
            VideoPiece::Source {
                media,
                source_frame,
                frames,
                ..
            } => (
                format!(
                    "{}@{source_frame}",
                    media.map(|m| m.to_string()).unwrap_or_default()
                ),
                *frames,
            ),
            VideoPiece::Black { frames, .. } => ("black".into(), *frames),
            VideoPiece::Generated { frames, .. } => ("generated".into(), *frames),
            VideoPiece::Adjustment { frames, .. } => ("adjustment".into(), *frames),
            VideoPiece::Flat { frames, .. } => ("flat".into(), *frames),
            VideoPiece::Mix { .. } => ("mix".into(), v.frames()),
        })
        .collect();
    assert_eq!(kinds, vec![("m1@0".into(), 100), ("black".into(), 100)]);
    assert_eq!(plan.frames, 200);
}

#[test]
fn contiguous_source_pieces_merge() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(&mut f, "edit.split", json!({"at": [30, 60]}));
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 100).unwrap();
    assert_eq!(plan.video.len(), 1, "a split clip renders as one read");
    assert_eq!(plan.audio[0].len(), 1);
}

#[test]
fn paces_show_where_each_frame_begins() {
    let at = |start: f64, speed, skip| {
        let (src, ph) = vidcut_project::pace::split_source_pos(start);
        (0..6)
            .map(|k| {
                vidcut_project::pace::ClipPlay::new(src, ph, Pace::of(speed, skip), Rational::ONE)
                    .raw_media_frame(k)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(at(0.0, 0.5, 0), [0, 0, 1, 1, 2, 2]);
    assert_eq!(at(0.5, 0.5, 1), [0, 1, 1, 2, 2, 3]);
    assert_eq!(at(10.0, -0.5, 0), [9, 9, 8, 8, 7, 7]);
    assert_eq!(at(9.5, -0.5, 1), [9, 8, 8, 7, 7, 6]);
    assert_eq!(at(12.0, -2.0, 0), [10, 8, 6, 4, 2, 0]);
    assert_eq!(at(0.0, 1.0 / 3.0, 0), [0, 0, 0, 1, 1, 1]);
    assert_eq!(at(4.0, 0.0, 0), [4; 6]);
}

#[test]
fn per_clip_plans_leave_out_neighbors() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    let c3 = f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.audio_roll",
        json!({"clip": "c1", "edge": "tail", "by": 5}),
    );
    let plan = flatten_clip(f.editor.project(), &f.sheet(), c3).unwrap();
    assert_eq!(plan.range, (100, 150));
    assert!(matches!(
        plan.video[0],
        VideoPiece::Source {
            source_frame: 10,
            phase: 0.0,
            per_frame: Rational::ONE,
            frames: 50,
            ..
        }
    ));
    assert!(matches!(
        plan.audio[0][1],
        AudioPiece::Source {
            source_sample: 28_800,
            samples: 86_400,
            ..
        }
    ));
    assert_eq!(plan.name, "2");
}

#[test]
fn edge_dissolve_on_compound_clip_applies_ramps_to_both_sides() {
    let mut f = fixture();
    let a = f.append("m1", 0, 60);
    req(&mut f, "edit.compound", json!({"clips": [a]}));
    let comp = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    req(
        &mut f,
        "edit.trim",
        json!({"clip": comp, "edge": "tail", "to": "50f", "ripple": true}),
    );
    f.append("m2", 10, 60);
    let right = f.editor.project().tracks(&f.sheet()).at(0).clips[1].id;
    let p = dissolve(&f, Some(comp), Some(right), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 0, 100).unwrap();
    assert_eq!(plan.video.len(), 3);
    let VideoPiece::Mix { under, over } = &plan.video[1] else {
        panic!("expected mix across edge dissolve");
    };
    let (m1, m2) = (
        p.media.iter().next().unwrap().id,
        p.media.iter().nth(1).unwrap().id,
    );
    let mut pieces: Vec<&VideoPiece> = vec![under.as_ref()];
    pieces.extend(over.iter().map(|o| &o.piece));
    assert!(pieces.iter().any(|p| {
        matches!(p, VideoPiece::Source { media, .. } if *media == Some(m1))
            && p.placed()
                .iter()
                .any(|x| x.ramp.is_some_and(|r| r.falling && (r.at, r.of) == (0, 10)))
    }));
    assert!(over.iter().any(|o| {
        matches!(&o.piece, VideoPiece::Source { media, .. } if *media == Some(m2))
            && o.ramp
                .is_some_and(|r| !r.falling && (r.at, r.of) == (0, 10))
    }));
}

#[test]
fn smooth_cut_on_compound_clip_keeps_smooth_transition() {
    let mut f = fixture();
    let a = f.append("m1", 0, 60);
    req(&mut f, "edit.compound", json!({"clips": [a]}));
    let comp = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    req(
        &mut f,
        "edit.trim",
        json!({"clip": comp, "edge": "tail", "to": "50f", "ripple": true}),
    );
    f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.dissolve",
        json!({
            "track": "V1",
            "at": 50,
            "before": 5,
            "after": 5,
            "transition": {"type": "smooth_cut"},
        }),
    );
    let plan = flatten(f.editor.project(), &f.sheet(), 45, 55).unwrap();
    assert!(plan.video.iter().any(|v| {
        matches!(v, VideoPiece::Mix { over, .. } if over.iter().any(|o| o.smooth.is_some()))
    }));
}

#[test]
fn flatten_layers_adjustment_over_video_and_gap() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    req(
        &mut f,
        "adjustment.add",
        json!({"at": "25f", "duration": "50f", "track": "V2"}),
    );
    req(
        &mut f,
        "adjustment.add",
        json!({"at": "25f", "duration": "25f", "track": "V3"}),
    );
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 75).unwrap();
    assert_eq!(
        shown(&plan),
        vec![
            "m1@0+25",
            "adjustment+25, adjustment+25 over m1@25+25",
            "adjustment+25 over black+25",
        ]
    );
}

#[test]
fn composition_alone_keeps_below_for_adjustment() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(
        &mut f,
        "adjustment.add",
        json!({"at": "20f", "duration": "30f", "track": "V2"}),
    );
    let id = track(f.editor.project(), &f.sheet(), "V2").unwrap().clips[0].id;
    let alone = composition_alone(f.editor.project(), &f.sheet(), id).unwrap();
    assert_eq!(alone.range, (20, 50));
    assert_eq!(shown(&alone), vec!["adjustment+30 over m1@20+30"]);
}

#[test]
fn sdr_timeline_colors_omit_colors_in_json() {
    let mut f = fixture();
    f.append("m1", 0, 30);
    let sdr = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
    assert_eq!(sdr.colors, TimelineSpace::Sdr);
    assert!(serde_json::to_value(&sdr).unwrap().get("colors").is_none());
}

#[test]
fn davinci_wide_gamut_project_timeline_colors_resolve_and_serialize() {
    let mut f = fixture();
    f.append("m1", 0, 30);
    req(
        &mut f,
        "project.set",
        json!({"timeline_colors": "davinci_wide_gamut"}),
    );
    let dwg = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
    assert_eq!(dwg.colors, TimelineSpace::DaVinciWideGamut);
    assert_eq!(
        serde_json::to_value(&dwg).unwrap()["colors"],
        json!("davinci_wide_gamut")
    );
}

#[test]
fn timeline_own_davinci_wide_gamut_overrides_project_sdr() {
    let mut f = fixture();
    f.append("m1", 0, 30);
    let tid = f.editor.project().timelines[0].id;
    req(
        &mut f,
        "timeline.set",
        json!({"timeline": tid, "own": {"timeline_colors": "davinci_wide_gamut"}}),
    );
    let own = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
    assert_eq!(own.colors, TimelineSpace::DaVinciWideGamut);
}

#[test]
fn p3_and_rec2020_timeline_and_output_colors_round_trip() {
    let mut f = fixture();
    f.append("m1", 0, 30);
    for (wire, space) in [
        ("p3_d65", TimelineSpace::P3D65),
        ("p3_d65_gamma24", TimelineSpace::P3D65Gamma24),
        ("p3_dci", TimelineSpace::P3Dci),
        ("p3_d60", TimelineSpace::P3D60),
        ("rec2020", TimelineSpace::Rec2020),
    ] {
        req(&mut f, "project.set", json!({"timeline_colors": wire}));
        let plan = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
        assert_eq!(plan.colors, space);
        assert_eq!(plan.output_colors, None);
        assert_eq!(plan.output_space(None), space);
        assert_eq!(serde_json::to_value(&plan).unwrap()["colors"], json!(wire));
    }
    req(
        &mut f,
        "project.set",
        json!({"timeline_colors": "rec2020", "output_colors": "sdr"}),
    );
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
    assert_eq!(plan.colors, TimelineSpace::Rec2020);
    assert_eq!(plan.output_colors, Some(TimelineSpace::Sdr));
    assert_eq!(plan.output_space(None), TimelineSpace::Sdr);
    assert_eq!(plan.output_space(Some(Hdr::Pq)), TimelineSpace::Pq);
    let tid = f.editor.project().timelines[0].id;
    req(
        &mut f,
        "timeline.set",
        json!({"timeline": tid, "own": {"timeline_colors": "sdr", "output_colors": "p3_dci"}}),
    );
    let own = flatten(f.editor.project(), &f.sheet(), 0, 30).unwrap();
    assert_eq!(own.colors, TimelineSpace::Sdr);
    assert_eq!(own.output_colors, Some(TimelineSpace::P3Dci));
    assert_eq!(own.output_space(None), TimelineSpace::P3Dci);
}

#[test]
fn auto_colors_returns_sdr_when_no_media_is_hdr() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.append("m1", 0, 20);
    f.append("m2", 0, 40);
    assert_eq!(
        auto_colors(f.editor.project(), &f.sheet()),
        TimelineSpace::Sdr
    );
}

#[test]
fn auto_colors_returns_pq_for_majority_pq_media() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.append("m1", 0, 20);
    f.append("m2", 0, 40);
    let mut p = f.editor.project().clone();
    let m2 = p.media.iter().nth(1).unwrap().id;
    p.media
        .get_mut(m2)
        .unwrap()
        .info
        .video
        .as_mut()
        .unwrap()
        .hdr = Some(vidcut_project::model::Hdr::Pq);
    assert_eq!(auto_colors(&p, &p.open_sheet()), TimelineSpace::Pq);
}

#[test]
fn auto_colors_uses_bt709_override_over_pq_stream() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.append("m1", 0, 20);
    f.append("m2", 0, 40);
    let mut p = f.editor.project().clone();
    let m2 = p.media.iter().nth(1).unwrap().id;
    p.media
        .get_mut(m2)
        .unwrap()
        .info
        .video
        .as_mut()
        .unwrap()
        .hdr = Some(vidcut_project::model::Hdr::Pq);
    p.media.get_mut(m2).unwrap().color_space = ColorSpace::Bt709;
    assert_eq!(auto_colors(&p, &p.open_sheet()), TimelineSpace::Sdr);
}

#[test]
fn auto_colors_uses_hlg_override_over_pq_stream() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.append("m1", 0, 20);
    f.append("m2", 0, 40);
    let mut p = f.editor.project().clone();
    let m2 = p.media.iter().nth(1).unwrap().id;
    p.media
        .get_mut(m2)
        .unwrap()
        .info
        .video
        .as_mut()
        .unwrap()
        .hdr = Some(vidcut_project::model::Hdr::Pq);
    p.media.get_mut(m2).unwrap().color_space = ColorSpace::Hlg;
    assert_eq!(auto_colors(&p, &p.open_sheet()), TimelineSpace::Hlg);
}

#[test]
fn flatten_video_in_colors_matches_flatten_video_and_skips_audio() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 50);
    let p = f.editor.project();
    let full = flatten(p, &p.open_sheet(), 10, 11).unwrap();
    let fast = flatten_video_in_colors(p, &p.open_sheet(), 10, 11, TimelineSpace::Pq).unwrap();
    assert_eq!(fast.video, full.video);
    assert_eq!(fast.colors, TimelineSpace::Pq);
    assert!(fast.audio.is_empty());
    assert!(fast.strips.is_empty());
}

#[test]
fn timeline_tape_flattens_inactive_timeline_without_changing_open_timeline() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 40);
    let t1 = f.editor.project().open_id().unwrap();
    req(&mut f, "timeline.new", json!({ "name": "Selects" }));
    f.append("m1", 0, 25);
    let t2 = f.editor.project().open_id().unwrap();
    req(&mut f, "timeline.open", json!({ "timeline": t1 }));

    let plan = timeline_tape(f.editor.project(), t2).unwrap();
    assert_eq!(plan.name, "Selects");
    assert_eq!(plan.frames, 25);
    assert_eq!(f.editor.project().open_id(), Some(t1));
}

#[test]
fn flatten_clip_with_source_resolution_uses_media_size_and_keeps_edit_sizing() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c = f.append("m1", 0, 24);
    req(
        &mut f,
        "picture.set",
        json!({"clips": [c], "zoom": [0.5, 0.5]}),
    );
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    let v = p.media.get_mut(m1).unwrap().info.video.as_mut().unwrap();
    v.width = 320;
    v.height = 180;
    let timeline_plan = flatten_clip_with(
        &p,
        &p.open_sheet(),
        c,
        ClipExport {
            timeline_effects: false,
            source_resolution: false,
        },
    )
    .unwrap();
    assert_eq!((timeline_plan.width, timeline_plan.height), (1920, 1080));
    let source_plan = flatten_clip_with(
        &p,
        &p.open_sheet(),
        c,
        ClipExport {
            timeline_effects: false,
            source_resolution: true,
        },
    )
    .unwrap();
    assert_eq!((source_plan.width, source_plan.height), (320, 180));
    match &source_plan.video[0] {
        VideoPiece::Mix { over, .. } => match &over[0].piece {
            VideoPiece::Source { placed, .. } => {
                assert_eq!(placed[0].picture.zoom, Some([0.5, 0.5]));
            }
            other => panic!("unexpected over piece {other:?}"),
        },
        other => panic!("unexpected piece {other:?}"),
    }
}

#[test]
fn flatten_clip_with_timeline_effects_toggles_upper_overlays_and_keeps_timeline_grade() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c = f.append("m1", 0, 48);
    req(&mut f, "track.add", json!({"kind": "video"}));
    req(
        &mut f,
        "adjustment.add",
        json!({"track": "V2", "at": "12f", "duration": "24f"}),
    );
    let adj = track(f.editor.project(), &f.sheet(), "V2").unwrap().clips[0].id;
    req(
        &mut f,
        "grade.set",
        json!({"clips": [adj], "gain": [1.2, 1.0, 1.0, 1.0]}),
    );
    let mut p = f.editor.project().clone();
    let mut tl_grade = Grade::usual([1920.0, 1080.0]);
    if let vidcut_project::model::GradeTool::Corrector(c) = &mut tl_grade.nodes[0].tool {
        c.gain = [1.0, 1.1, 1.0, 1.0];
    }
    p.timelines[0].grade = Some(tl_grade);
    let off = flatten_clip_with(
        &p,
        &p.open_sheet(),
        c,
        ClipExport {
            timeline_effects: false,
            source_resolution: false,
        },
    )
    .unwrap();
    assert_eq!(shown(&off), vec!["m1@0+48"]);
    assert!(off.timeline_grade.is_some());
    let on = flatten_clip_with(
        &p,
        &p.open_sheet(),
        c,
        ClipExport {
            timeline_effects: true,
            source_resolution: false,
        },
    )
    .unwrap();
    assert_eq!(
        shown(&on),
        vec!["m1@0+12", "adjustment+24 over m1@12+24", "m1@36+12"]
    );
    assert!(on.timeline_grade.is_some());
}

#[test]
fn flatten_clip_with_timeline_effects_keeps_upper_transitions_from_linked_audio() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let _v = f.append("m1", 0, 48);
    let a = track(f.editor.project(), &f.sheet(), "A1").unwrap().clips[0].id;
    req(&mut f, "track.add", json!({"kind": "video"}));
    req(
        &mut f,
        "adjustment.add",
        json!({"track": "V2", "at": "12f", "duration": "24f"}),
    );
    req(
        &mut f,
        "edit.dissolve",
        json!({"track": "V2", "at": 12, "before": 0, "after": 6}),
    );
    let plan = flatten_clip_with(
        f.editor.project(),
        &f.sheet(),
        a,
        ClipExport {
            timeline_effects: true,
            source_resolution: false,
        },
    )
    .unwrap();
    assert_eq!(
        shown(&plan),
        vec![
            "m1@0+12",
            "adjustment+6 at 0/6 over m1@12+6",
            "adjustment+18 over m1@18+18",
            "m1@36+12",
        ]
    );
}

#[test]
fn nested_timeline_grade_emits_flat_and_subtitles_stay_ungraded() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 48);
    req(
        &mut f,
        "subtitles.add",
        json!({"at": "10f", "duration": "20f", "text": "Inner Sub"}),
    );
    req(&mut f, "grade.add", json!({"timeline":true,"add":"serial"}));
    req(
        &mut f,
        "grade.set",
        json!({"timeline": true, "gain": [1.3, 1.0, 1.0, 1.0]}),
    );
    req(&mut f, "timeline.new", json!({"name": "Host"}));
    req(
        &mut f,
        "edit.append",
        json!({"timeline": t1, "range": "4f..36f"}),
    );
    let p = f.editor.project();
    assert!(p.subtitles(&p.open_sheet()).is_empty());
    let plan = flatten_video(p, &p.open_sheet(), 0, 32).unwrap();
    assert!(plan.changes_light());
    let flat = match &plan.video[0] {
        VideoPiece::Flat { .. } => &plan.video[0],
        VideoPiece::Mix { over, .. } => &over[0].piece,
        other => panic!("expected Flat or Mix, got {other:?}"),
    };
    match flat {
        VideoPiece::Flat {
            timeline_grade,
            grade_from,
            frames,
            ..
        } => {
            assert!(timeline_grade.is_some());
            assert_eq!((*grade_from, *frames), (4, 32));
        }
        other => panic!("expected Flat with inner timeline grade, got {other:?}"),
    }
    let (_, cues) = lookup::nested::shown_subtitles(p, &p.open_sheet()).unwrap();
    assert_eq!(cues.len(), 1);
    assert_eq!(
        (cues[0].text.as_str(), cues[0].start, cues[0].duration),
        ("Inner Sub", 6, 20)
    );
}

#[test]
fn nested_timeline_of_other_frame_size_fills_uhd_without_bars() {
    let mut f = Fixture::new(&[(10.0, false)]);
    req(
        &mut f,
        "timeline.new",
        json!({"name": "Vertical", "own": {"width": 1080, "height": 1920}}),
    );
    let vert = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 24);
    req(
        &mut f,
        "timeline.new",
        json!({"name": "UHD", "own": {"width": 3840, "height": 2160}}),
    );
    req(&mut f, "edit.append", json!({"timeline": vert}));
    let clip = track(f.editor.project(), &f.sheet(), "V1").unwrap().clips[0].id;

    let unmapped_of = |plan: &RenderPlan| -> Vec<bool> {
        let src = match &plan.video[0] {
            VideoPiece::Source { placed, .. } => placed,
            VideoPiece::Mix { over, .. } => match &over[0].piece {
                VideoPiece::Source { placed, .. } => placed,
                other => panic!("expected Source in Mix, got {other:?}"),
            },
            other => panic!("expected Source or Mix, got {other:?}"),
        };
        src.iter().map(|p| p.mapped.is_none()).collect()
    };
    let fit = flatten_video(f.editor.project(), &f.sheet(), 0, 24).unwrap();
    assert_eq!((fit.width, fit.height), (3840, 2160));
    assert_eq!(unmapped_of(&fit), vec![true, true]);
    req(
        &mut f,
        "picture.set",
        json!({"clips": [clip], "scaling": "stretch"}),
    );
    let stretch = flatten_video(f.editor.project(), &f.sheet(), 0, 24).unwrap();
    assert_eq!(unmapped_of(&stretch), vec![true, true]);

    req(&mut f, "timeline.open", json!({"timeline": vert}));
    req(&mut f, "grade.add", json!({"timeline":true,"add":"serial"}));
    req(
        &mut f,
        "grade.set",
        json!({"timeline": true, "gain": [1.2, 1.0, 1.0, 1.0]}),
    );
    req(&mut f, "timeline.open", json!({"timeline": "UHD"}));
    let graded = flatten_video(f.editor.project(), &f.sheet(), 0, 24).unwrap();
    let outer = match &graded.video[0] {
        VideoPiece::Flat { .. } => &graded.video[0],
        VideoPiece::Mix { over, .. } => &over[0].piece,
        other => panic!("expected Flat or Mix, got {other:?}"),
    };
    let flat_placed = match outer {
        VideoPiece::Flat { pieces, .. } => match &pieces[0] {
            VideoPiece::Source { placed, .. } => placed,
            VideoPiece::Mix { over, .. } => match &over[0].piece {
                VideoPiece::Source { placed, .. } => placed,
                other => panic!("expected Source in Flat Mix, got {other:?}"),
            },
            other => panic!("expected inner Source, got {other:?}"),
        },
        other => panic!("expected Flat, got {other:?}"),
    };
    assert!(flat_placed.iter().all(|p| p.mapped.is_none()));
}

#[test]
fn nested_timeline_audio_is_a_mix_with_its_buses() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 24);
    req(
        &mut f,
        "bus.add",
        json!({"name": "Sub", "format": "stereo"}),
    );
    req(
        &mut f,
        "bus.set",
        json!({"bus": "B2", "outputs": ["B1"], "volume_db": -6.0}),
    );
    req(
        &mut f,
        "track.set",
        json!({"track": "A1", "outputs": ["B2"]}),
    );
    req(&mut f, "timeline.set", json!({"monitor": "B2"}));
    req(&mut f, "timeline.new", json!({"name": "Host"}));
    req(&mut f, "edit.append", json!({"timeline": t1}));
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 24).unwrap();
    let mix = plan.audio[0][0].mix().expect("a nested mix");
    assert_eq!(mix.buses.len(), 2);
}

#[test]
fn video_piece_source_tags_text_plus_comp_name_and_fps() {
    use vidcut_project::model::{Composition, Node, Picture, TextModifier, TextPlus, Tool};

    let mut f = Fixture::new(&[(10.0, false)]);
    let id = f.append("m1", 0, 24);
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    p.media.get_mut(m1).unwrap().name = "Hero Shot".into();
    let mut comp = Composition::plain();
    comp.nodes.push(Node::new(
        "Text1",
        Tool::TextPlus(Box::new(TextPlus {
            modifiers: vec![TextModifier::CompName],
            ..TextPlus::default()
        })),
        [0.0, 0.0],
    ));
    let (ti, ci) = p.find_clip(&p.open_sheet(), id).unwrap();
    p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
        Picture {
            composition: Some(comp),
            ..Picture::default()
        }
        .into(),
    );
    let plan = flatten(&p, &p.open_sheet(), 0, 24).unwrap();
    let placed = match &plan.video[0] {
        VideoPiece::Source { placed, .. } => placed,
        VideoPiece::Mix { over, .. } => match &over[0].piece {
            VideoPiece::Source { placed, .. } => placed,
            other => panic!("expected source piece, got {other:?}"),
        },
        other => panic!("expected source piece, got {other:?}"),
    };
    let comp = placed[0].picture.composition.as_ref().unwrap();
    let Tool::TextPlus(tp) = &comp.nodes.last().unwrap().tool else {
        panic!("expected text_plus");
    };
    assert_eq!(tp.comp_name.as_deref(), Some("Hero Shot"));
    assert_eq!(tp.comp_fps, Some(25.0));
}

#[test]
fn nested_timeline_grade_transition_handles_render_inner_frames_not_black() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let t1 = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 60);
    req(&mut f, "grade.add", json!({"timeline":true,"add":"serial"}));
    req(
        &mut f,
        "grade.set",
        json!({"timeline": true, "gain": [1.3, 1.0, 1.0, 1.0]}),
    );
    req(&mut f, "timeline.new", json!({"name": "Host"}));
    req(
        &mut f,
        "edit.append",
        json!({"timeline": t1, "range": "10f..34f"}),
    );
    f.append("m1", 10, 34);
    req(
        &mut f,
        "edit.append",
        json!({"timeline": t1, "range": "10f..34f"}),
    );
    req(
        &mut f,
        "edit.dissolve",
        json!({"track": "V1", "at": 24, "before": 5, "after": 5}),
    );
    req(
        &mut f,
        "edit.dissolve",
        json!({"track": "V1", "at": 48, "before": 5, "after": 5}),
    );
    let flat_inner = |plan: &RenderPlan| -> (i64, i64, i64) {
        let flat = plan
            .video
            .iter()
            .flat_map(|p| p.layers().into_iter().map(|(l, _)| l))
            .find(|l| matches!(l, VideoPiece::Flat { .. }))
            .expect("Flat side in transition");
        match flat {
            VideoPiece::Flat {
                pieces, grade_from, ..
            } => {
                assert!(!pieces.iter().any(|p| matches!(p, VideoPiece::Black { .. })));
                let src = match &pieces[0] {
                    VideoPiece::Source { .. } => &pieces[0],
                    VideoPiece::Mix { over, .. } => &over[0].piece,
                    other => panic!("expected inner Source or Mix, got {other:?}"),
                };
                match src {
                    VideoPiece::Source {
                        source_frame,
                        frames,
                        ..
                    } => (*grade_from, *source_frame, *frames),
                    other => panic!("expected inner Source, got {other:?}"),
                }
            }
            other => panic!("expected Flat, got {other:?}"),
        }
    };
    let out_handle = flatten_video(f.editor.project(), &f.sheet(), 24, 29).unwrap();
    assert_eq!(flat_inner(&out_handle), (34, 34, 5));
    let in_handle = flatten_video(f.editor.project(), &f.sheet(), 43, 48).unwrap();
    assert_eq!(flat_inner(&in_handle), (5, 5, 5));

    req(
        &mut f,
        "edit.dissolve",
        json!({
            "track": "V1",
            "at": 24,
            "before": 5,
            "after": 5,
            "transition": {"type": "smooth_cut", "mode": "faster"},
        }),
    );
    let smooth_tail = flatten_video(f.editor.project(), &f.sheet(), 24, 29).unwrap();
    assert_eq!(flat_inner(&smooth_tail), (29, 29, 1));
}

#[test]
fn nested_timeline_grade_retimed_tracks_pace_and_inner_follows() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let t1 = f.editor.project().open_id().unwrap();
    let inner_c = f.append("m1", 0, 60);
    req(
        &mut f,
        "comp.add",
        json!({"clip": inner_c, "tool": "tracker"}),
    );
    req(
        &mut f,
        "motion.set",
        json!({
            "clip": inner_c,
            "node": "Tracker1",
            "pattern": 1,
            "samples": [
                {"frame": 0, "center": [0.2, 0.3], "size": [0.1, 0.1], "rotation": 0.0},
                {"frame": 40, "center": [0.8, 0.7], "size": [0.1, 0.1], "rotation": 0.0}
            ]
        }),
    );
    req(&mut f, "grade.add", json!({"timeline":true,"add":"serial"}));
    req(
        &mut f,
        "grade.set",
        json!({"timeline": true, "gain": [1.3, 1.0, 1.0, 1.0]}),
    );
    req(
        &mut f,
        "grade.window.set",
        json!({
            "timeline": true,
            "node": 1,
            "window": 1,
            "on": true,
            "follow": {"clip": inner_c, "node": "Tracker1", "pattern": 1}
        }),
    );
    req(&mut f, "timeline.new", json!({"name": "Host"}));
    req(
        &mut f,
        "edit.append",
        json!({"timeline": t1, "range": "0f..40f"}),
    );
    let host_c = track(f.editor.project(), &f.sheet(), "V1").unwrap().clips[0].id;

    let inspect = |p: &Project| -> (Vec<i64>, i64, usize, [f64; 9], [f64; 9]) {
        let plan = flatten_video(p, &p.open_sheet(), 0, 10).unwrap();
        let flat = match &plan.video[0] {
            VideoPiece::Flat { .. } => &plan.video[0],
            VideoPiece::Mix { over, .. } => &over[0].piece,
            other => panic!("expected Flat, got {other:?}"),
        };
        let VideoPiece::Flat {
            timeline_grade,
            grade_from,
            grade_phase,
            grade_pace,
            ..
        } = flat
        else {
            unreachable!();
        };
        let sampled: Vec<i64> = (0..5)
            .map(|k| {
                vidcut_project::pace::ClipPlay::new(
                    *grade_from,
                    *grade_phase,
                    grade_pace.clone(),
                    Rational::ONE,
                )
                .raw_media_frame(k)
            })
            .collect();
        let w = &timeline_grade.as_ref().unwrap().node(1).unwrap().windows[1];
        let tr = w.track.as_ref().expect("resolved inner tracker follow");
        let first_m = tr.matrices.first().unwrap().unwrap();
        let last_m = tr.matrices.last().unwrap().unwrap();
        (sampled, tr.first, tr.matrices.len(), first_m, last_m)
    };

    req(
        &mut f,
        "speed.set",
        json!({"clips": [host_c], "speed": 2.0, "at": "0f"}),
    );
    let (s2, first2, len2, m2_a, m2_b) = inspect(f.editor.project());
    assert_eq!((s2, first2, len2), (vec![0, 2, 4, 6, 8], 0, 19));
    assert_ne!(m2_a, m2_b);

    req(
        &mut f,
        "speed.set",
        json!({"clips": [host_c], "speed": -1.0, "at": "0f"}),
    );
    let (sr, firstr, lenr, mr_a, mr_b) = inspect(f.editor.project());
    assert_eq!((sr, firstr, lenr), (vec![39, 38, 37, 36, 35], 30, 10));
    assert_ne!(mr_a, mr_b);
}
