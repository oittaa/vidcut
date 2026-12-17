use serde_json::json;

use crate::test_support;
use vidcut_project::transitions;

use super::{audio_pieces, cross_fade, fixture, heard, req};
use vidcut_plan::render::*;

#[test]
fn a_cross_fade_plays_the_sound_after_the_cut_on_another_lane() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let a1 = f.track("A1");
    let p = cross_fade(&f, Some(a1[0].0), Some(a1[1].0), 5, 5);
    let plan = flatten(&p, &p.open_sheet(), 0, 100).unwrap();
    assert_eq!(
        heard(&plan),
        [
            vec![
                "m1@0+86400".to_string(),
                "m1@86400+19200 falling Plus3Db at 0/19200".into(),
                "silence+86400".into(),
            ],
            vec![
                "silence+86400".to_string(),
                "m2@9600+19200 rising Plus3Db at 0/19200".into(),
                "m2@28800+86400".into(),
            ],
        ]
    );
}

#[test]
fn a_fade_in_from_silence_stays_on_its_lane() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 50, 100);
    req(&mut f, "edit.delete", json!({"clips": "c1", "lift": true}));
    let c4 = f.track("A1")[0].0;
    let p = cross_fade(&f, None, Some(c4), 0, 10);
    let plan = flatten(&p, &p.open_sheet(), 0, 100).unwrap();
    assert_eq!(
        heard(&plan),
        [vec![
            "silence+96000".to_string(),
            "m1@96000+19200 rising Plus3Db at 0/19200".into(),
            "m1@115200+76800".into(),
        ]]
    );
}

#[test]
fn a_clip_after_a_cross_fades_cut_is_heard_at_its_share_through_it() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let a1 = f.track("A1");
    let p = cross_fade(&f, Some(a1[0].0), Some(a1[1].0), 2, 2);
    let t = test_support::track(&p, &p.open_sheet(), "A1").unwrap();
    let fades = transitions::cross_fades(&p, t);
    assert_eq!(transitions::heard_at(&fades, t.clips.at(1), 49), Some(0.5));
}

#[test]
fn the_middle_of_the_pan_changes_no_side() {
    assert_eq!(PanLaw::Stereo.db(0.0), (0.0, 0.0));
}

#[test]
fn pan_to_the_right_lowers_the_left_and_raises_the_right() {
    assert_eq!(PanLaw::Stereo.db(25.0), (-2.5, 1.9));
}

#[test]
fn pan_to_the_left_mirrors_pan_to_the_right() {
    assert_eq!(PanLaw::Stereo.db(-25.0), (1.9, -2.5));
}

#[test]
fn the_far_side_of_a_pan_stops_at_minus_six_db() {
    assert_eq!(PanLaw::Stereo.db(75.0), (-6.0, 4.9));
}

#[test]
fn a_full_pan_is_six_db_on_each_side() {
    assert_eq!(PanLaw::Stereo.db(100.0), (-6.0, 6.0));
}

#[test]
fn a_pan_moves_in_steps_of_a_tenth_of_a_db() {
    assert_eq!(PanLaw::Stereo.db(1.5), (-0.1, 0.1));
}

#[test]
fn a_centered_pan_has_unity_gains() {
    assert_eq!(PanLaw::Stereo.track_gains(0.0), (1.0, 1.0));
}

#[test]
fn a_mono_track_gives_minus_three_db_on_each_side_at_the_middle() {
    assert_eq!(PanLaw::Mono.db(0.0), (-3.0, -3.0));
}

#[test]
fn a_mono_track_at_half_left_gives_the_measured_gains() {
    assert_eq!(PanLaw::Mono.db(-50.0), (-0.4, -11.8));
}

#[test]
fn a_full_pan_on_a_mono_track_silences_the_far_side() {
    assert_eq!(PanLaw::Mono.db(100.0), (f64::NEG_INFINITY, 0.0));
}

#[test]
fn a_mono_pan_between_two_measured_values_moves_the_root_of_the_gain_in_a_line() {
    assert_eq!(PanLaw::Mono.db(-99.5), (0.0, -90.6));
}

#[test]
fn a_silent_side_of_a_mono_track_leaves_its_gain_to_the_clips() {
    assert_eq!(PanLaw::Mono.track_gains(100.0), (1.0, 1.0));
}

#[test]
fn a_clip_on_a_mono_track_at_full_right_is_silent_on_the_left() {
    assert_eq!(PanLaw::Mono.clip_gains(0.0, 100.0), (0.0, 1.0));
}

#[test]
fn a_clips_pan_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(&mut f, "clip.set", json!({"clips": "c1", "pan": -40.0}));
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source {
            pan,
            pan_keyed: None,
            ..
        } if pan == -40.0
    ));
}

#[test]
fn keyed_pan_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    );
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 20, "value": 100.0}),
    );
    let pieces = audio_pieces(&f);
    let AudioPiece::Source {
        pan,
        pan_keyed: Some(k),
        ..
    } = &pieces[0]
    else {
        panic!("expected pan_keyed piece");
    };
    assert_eq!((*pan, k.pan_at(k.at + 10.0 * k.per_frame)), (0.0, 0.0));
    assert_eq!(k.pan_at(k.at + 20.0 * k.per_frame), 100.0);
}

#[test]
fn pan_on_false_turns_off_keyed_pan() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    );
    req(&mut f, "clip.set", json!({"clips": "c1", "pan_on": false}));
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source {
            pan: 0.0,
            pan_keyed: None,
            ..
        }
    ));
}

#[test]
fn sound_alone_clears_pan_keys() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 100);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": c1, "param": "pan", "at": 0, "value": -80.0}),
    );
    let plan = sound_alone(f.editor.project(), &f.sheet(), c1).unwrap();
    assert!(matches!(
        plan.audio[0][0],
        AudioPiece::Source {
            pan: 0.0,
            pan_keyed: None,
            ..
        }
    ));
}

#[test]
fn a_heard_equalizer_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    let eq = json!({"bands": [{"band": 2, "gain": 3.0}]});
    req(&mut f, "clip.set", json!({"clips": "c1", "equalizer": eq}));
    assert!(matches!(
        &audio_pieces(&f)[0],
        AudioPiece::Source { equalizer: Some(e), .. } if e.bands[1].gain == 3.0
    ));
}

#[test]
fn a_flat_equalizer_does_not_reach_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(&mut f, "clip.set", json!({"clips": "c1", "equalizer": {}}));
    assert!(matches!(
        &audio_pieces(&f)[0],
        AudioPiece::Source {
            equalizer: None,
            ..
        }
    ));
}

#[test]
fn two_clips_with_other_equalizers_stay_two_pieces() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 50, 100);
    let eq = json!({"bands": [{"band": 2, "gain": 3.0}]});
    req(&mut f, "clip.set", json!({"clips": "c2", "equalizer": eq}));
    assert_eq!(audio_pieces(&f).len(), 2);
}

#[test]
fn a_leveler_with_a_process_on_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    let l = json!({"reduce_loud": true});
    req(
        &mut f,
        "clip.set",
        json!({"clips": "c1", "dialogue_leveler": l}),
    );
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source {
            leveler: Some(_),
            ..
        }
    ));
}

#[test]
fn a_leveler_with_no_process_on_does_not_reach_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(
        &mut f,
        "clip.set",
        json!({"clips": "c1", "dialogue_leveler": {}}),
    );
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source { leveler: None, .. }
    ));
}

#[test]
fn a_compressor_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(&mut f, "clip.set", json!({"clips": "c1", "compressor": {}}));
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source {
            compressor: Some(_),
            ..
        }
    ));
}

#[test]
fn a_noise_reduction_reaches_its_piece() {
    let mut f = fixture();
    f.append("m1", 0, 100);
    req(
        &mut f,
        "clip.set",
        json!({"clips": "c1", "noise_reduction": {}}),
    );
    assert!(matches!(
        audio_pieces(&f)[0],
        AudioPiece::Source {
            noise_reduction: Some(_),
            ..
        }
    ));
}

#[test]
fn two_clips_with_other_pans_stay_two_pieces() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 50, 100);
    req(&mut f, "clip.set", json!({"clips": "c2", "pan": 30.0}));
    assert_eq!(audio_pieces(&f).len(), 2);
}

#[test]
fn a_cross_fade_of_plus_3_db_is_half_way_up_a_quarter_in() {
    assert_eq!(Curve::Plus3Db.gain(0.25), 0.5);
}

#[test]
fn a_cross_fade_of_minus_3_db_is_an_eighth_up_a_quarter_in() {
    assert_eq!(Curve::Minus3Db.gain(0.25), 0.125);
}

#[test]
fn a_falling_fade_is_whole_at_its_first_sample() {
    let fade = Fade {
        at: 0,
        of: 100,
        falling: true,
        curve: Curve::ZeroDb,
    };
    assert_eq!(fade.gain(0), 1.0);
}

#[test]
fn a_rising_fade_is_a_quarter_up_a_quarter_in() {
    let fade = Fade {
        at: 20,
        of: 100,
        falling: false,
        curve: Curve::ZeroDb,
    };
    assert_eq!(fade.gain(5), 0.25);
}

#[test]
fn gain_keys_at_elastic_wave_off_use_clip_content_origin() {
    let mut f = fixture();
    let v = f.append("m1", 0, 120);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "speed", "at": "60f"}),
    );
    req(
        &mut f,
        "speed.move",
        json!({"clips": [v], "at": "60f", "to": "80f"}),
    );
    let a = test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .clips[0]
        .id;
    req(&mut f, "edit.split", json!({"clips": [v, a], "at": "80f"}));
    let r_id = test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .clips[1]
        .id;
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [r_id], "param": "volume", "at": "80f", "value": 0.0}),
    );
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [r_id], "param": "volume", "at": "100f", "value": -20.0}),
    );
    req(
        &mut f,
        "clip.set",
        json!({"clips": [r_id], "elastic_wave": "off"}),
    );
    let built = flatten(f.editor.project(), &f.sheet(), 80, 120).unwrap();
    let keyed = built.audio[0]
        .iter()
        .filter_map(|p| match p {
            AudioPiece::Source { keyed: Some(k), .. } => Some(k),
            _ => None,
        })
        .next()
        .unwrap();
    assert_eq!((keyed.at / keyed.per_frame).round() as i64, 80);
    assert!((keyed.gain(keyed.at) - 1.0).abs() < 1e-4);
    assert!((keyed.gain(keyed.at + 20.0 * keyed.per_frame) - 0.1).abs() < 1e-4);
}

#[test]
fn flatten_led_prerolls_track_plugin_strictly_under_one_second_across_fps() {
    let mut f = fixture();
    f.append("m1", 0, 21);
    let mut p = f.editor.project().clone();
    p.set_open_fps(vidcut_project::time::Rational::new(24, 1).unwrap());
    let plug = vidcut_project::model::AudioPlugin::new(
        vidcut_project::model::PluginFormat::Clap,
        "test.echo",
        "Echo",
    );
    let sheet = p.open_sheet();
    test_support::track_mut(&mut p, &sheet, "A1")
        .unwrap()
        .inserts
        .push(vidcut_project::model::Insert::Plugin(plug));

    let hit_24 = flatten_led(&p, &p.open_sheet(), 43, 80).unwrap();
    assert_eq!(hit_24.lead, 23);
    assert_eq!(hit_24.audio.len(), 1);
    assert_eq!(hit_24.strips.len(), 1);
    let miss_24 = flatten_led(&p, &p.open_sheet(), 44, 80).unwrap();
    assert_eq!(miss_24.lead, 0);
    assert!(miss_24.audio.is_empty());

    p.set_open_fps(vidcut_project::time::Rational::new(30, 1).unwrap());
    let hit_30 = flatten_led(&p, &p.open_sheet(), 49, 80).unwrap();
    assert_eq!(hit_30.lead, 29);
    assert_eq!(hit_30.audio.len(), 1);
    let miss_30 = flatten_led(&p, &p.open_sheet(), 50, 80).unwrap();
    assert_eq!(miss_30.lead, 0);
    assert!(miss_30.audio.is_empty());
}

#[test]
fn flatten_led_prerolls_bus_plugin_when_source_clip_ends_before_mark_in() {
    let mut f = fixture();
    f.append("m1", 0, 21);
    let mut p = f.editor.project().clone();
    p.set_open_fps(vidcut_project::time::Rational::new(24, 1).unwrap());
    let plug = vidcut_project::model::AudioPlugin::new(
        vidcut_project::model::PluginFormat::Clap,
        "test.echo",
        "Echo",
    );
    p.buses_mut().unwrap()[0]
        .inserts
        .push(vidcut_project::model::Insert::Plugin(plug));

    let plan = flatten_led(&p, &p.open_sheet(), 40, 80).unwrap();
    assert_eq!(plan.lead, 23);
    assert_eq!(plan.audio.len(), 1);
    assert_eq!(plan.strips.len(), 1);
    assert_eq!(plan.buses[0].inserts.len(), 1);
}

#[test]
fn flatten_led_prerolls_clip_plugin_only_when_clip_spans_mark_in() {
    let mut f = fixture();
    f.append("m1", 0, 80);
    let mut p = f.editor.project().clone();
    p.set_open_fps(vidcut_project::time::Rational::new(24, 1).unwrap());
    let plug = vidcut_project::model::AudioPlugin::new(
        vidcut_project::model::PluginFormat::Clap,
        "test.echo",
        "Echo",
    );
    let sheet = p.open_sheet();
    test_support::rows_mut(&mut p, &sheet, "A1")
        .unwrap()
        .clips()
        .edit(0)
        .audio
        .as_mut()
        .unwrap()
        .plugins
        .push(plug);

    let spanning = flatten_led(&p, &sheet, 40, 80).unwrap();
    assert_eq!(spanning.lead, 23);
    let short_head = flatten_led(&p, &sheet, 10, 80).unwrap();
    assert_eq!(short_head.lead, 10);

    test_support::rows_mut(&mut p, &sheet, "A1")
        .unwrap()
        .clips()
        .edit(0)
        .duration = 25;
    let ended = flatten_led(&p, &sheet, 40, 80).unwrap();
    assert_eq!(ended.lead, 0);
}

#[test]
fn a_cross_fade_with_mixed_fade_in_and_fade_out_applies_each_curve() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.dissolve",
        json!({
            "at": 50,
            "track": "A1",
            "picture": false,
            "sound": true,
            "audio_transition": {
                "type": "cross_fade",
                "curve": "plus_3_db",
                "fade_in": "zero_db",
                "fade_out": "minus_3_db"
            }
        }),
    );
    let p = f.editor.project();
    let plan = flatten(p, &p.open_sheet(), 0, p.end(&p.open_sheet())).unwrap();
    let fades: Vec<(bool, Curve)> = plan
        .audio
        .iter()
        .flat_map(|t| t.iter())
        .filter_map(|p| match p {
            AudioPiece::Source { fade: Some(fd), .. } => Some((fd.falling, fd.curve)),
            _ => None,
        })
        .collect();
    assert_eq!(fades, vec![(true, Curve::Minus3Db), (false, Curve::ZeroDb)]);
}
