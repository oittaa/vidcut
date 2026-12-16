use crate::test_support::{FakeEnv, Fixture, media_info};
use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_plan::render::{AudioPiece, VideoPiece};
use vidcut_project::model::{AudioInfo, ClipId, MediaId, Project};
use vidcut_project::pace::ClipPlay;
use vidcut_project::time::Rational;

fn req(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

fn rate(num: i64) -> Rational {
    Rational::new(num, 1).unwrap()
}

fn sound_only_info(secs: f64) -> vidcut_project::model::MediaInfo {
    let mut info = media_info(secs, rate(25), false);
    info.video = None;
    info.audio = vec![AudioInfo {
        index: 0,
        codec: "pcm_s16le".into(),
        sample_rate: 48_000,
        channels: 2,
        tracks: Default::default(),
        first_pts: 0.0,
        duration: secs,
    }];
    info
}

fn collect_frames(pieces: &[VideoPiece], out: &mut Vec<Option<i64>>) {
    for p in pieces {
        match p {
            VideoPiece::Black { frames } => out.extend(std::iter::repeat_n(None, *frames as usize)),
            VideoPiece::Source { frames, .. } => {
                for k in 0..*frames {
                    out.push(Some(p.position(k)));
                }
            }
            VideoPiece::Flat {
                pieces,
                skip,
                frames,
                ..
            } => {
                let mut inner = Vec::new();
                collect_frames(pieces, &mut inner);
                let s = (*skip).max(0) as usize;
                let e = (s + (*frames).max(0) as usize).min(inner.len());
                out.extend_from_slice(&inner[s..e]);
            }
            VideoPiece::Mix { under, over } => {
                let mut inner = Vec::new();
                let top = over.last().map_or(under.as_ref(), |o| &o.piece);
                collect_frames(std::slice::from_ref(top), &mut inner);
                out.extend(inner);
            }
            VideoPiece::Generated { frames, .. } | VideoPiece::Adjustment { frames, .. } => {
                out.extend(std::iter::repeat_n(Some(0), *frames as usize));
            }
        }
    }
}

fn shown_frames(p: &Project, a: i64, b: i64) -> Vec<Option<i64>> {
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), a, b).unwrap();
    let mut out = Vec::new();
    collect_frames(&plan.video, &mut out);
    out
}

fn assert_clean(p: &Project) {
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn whole_cross_rate_files_keep_touching_without_black_frames() {
    let mut f = Fixture::new(&[]);
    let info = media_info(0.4, rate(25), false);
    f.env = FakeEnv::default()
        .with("/media/a.mp4", info.clone())
        .with("/media/b.mp4", info);
    f.ok(req(
        "media.add",
        json!({"paths": ["/media/a.mp4", "/media/b.mp4"]}),
    ));
    f.ok(req("timeline.set", json!({"own": {"fps": "24"}})));
    let a = ClipId::deserialize(&f.ok(req("edit.append", json!({"media": "m1"}))).result["clip"])
        .unwrap();
    let b = ClipId::deserialize(&f.ok(req("edit.append", json!({"media": "m2"}))).result["clip"])
        .unwrap();
    for fps in ["30", "60", "24", "30"] {
        f.ok(req("timeline.set", json!({"own": {"fps": fps}})));
        let p = f.editor.project();
        assert_clean(p);
        let c1 = p.clip(&p.open_sheet(), a).unwrap();
        let c2 = p.clip(&p.open_sheet(), b).unwrap();
        assert_eq!(c1.end(), c2.start);
        let frames = shown_frames(p, 0, c2.end());
        assert_eq!(frames.len(), c2.end() as usize);
        assert!(
            frames
                .iter()
                .all(|x| x.is_some_and(|n| (0..10).contains(&n)))
        );
    }
}

#[test]
fn whole_cross_rate_files_at_half_speed_keep_touching_without_black_frames() {
    let mut f = Fixture::new(&[]);
    let info = media_info(0.4, rate(25), false);
    f.env = FakeEnv::default()
        .with("/media/a.mp4", info.clone())
        .with("/media/b.mp4", info);
    f.ok(req(
        "media.add",
        json!({"paths": ["/media/a.mp4", "/media/b.mp4"]}),
    ));
    f.ok(req("timeline.set", json!({"own": {"fps": "24"}})));
    let a = ClipId::deserialize(&f.ok(req("edit.append", json!({"media": "m1"}))).result["clip"])
        .unwrap();
    let b = ClipId::deserialize(&f.ok(req("edit.append", json!({"media": "m2"}))).result["clip"])
        .unwrap();
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [a, b], "speed": 0.5, "ripple": true}),
    ));
    for fps in ["30", "60", "24", "25", "30"] {
        f.ok(req("timeline.set", json!({"own": {"fps": fps}})));
        let p = f.editor.project();
        assert_clean(p);
        let c1 = p.clip(&p.open_sheet(), a).unwrap();
        let c2 = p.clip(&p.open_sheet(), b).unwrap();
        assert_eq!(c1.end(), c2.start);
        let frames = shown_frames(p, 0, c2.end());
        assert!(
            frames
                .iter()
                .all(|x| x.is_some_and(|n| (0..10).contains(&n)))
        );
    }
}

#[test]
fn compound_and_nested_timeline_to_end_keep_touching_after_rate_change() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let t_inner = f.editor.project().timelines[0].id;
    let a = f.append("m1", 0, 12);
    f.ok(req("edit.compound", json!({"clips": [a]})));
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("timeline.new", json!({"name": "Nested25"})));
    let t_nested = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 12);
    f.ok(req(
        "timeline.new",
        json!({"name": "Host24", "own": {"fps": "24"}}),
    ));
    let kc =
        ClipId::deserialize(&f.ok(req("edit.append", json!({"compound": kid}))).result["clip"])
            .unwrap();
    let tail_a = f.append("m1", 0, 12);
    f.ok(req(
        "timeline.new",
        json!({"name": "Host24Nested", "own": {"fps": "24"}}),
    ));
    let nc = ClipId::deserialize(
        &f.ok(req("edit.append", json!({"timeline": t_nested})))
            .result["clip"],
    )
    .unwrap();
    let tail_b = f.append("m1", 0, 12);
    let mut hosts = [(kc, tail_a), (nc, tail_b)];
    for fps in ["25", "30", "24", "30"] {
        for (idx, &(c_id, next_id)) in hosts.iter().enumerate() {
            let tid = if idx == 0 {
                f.editor.project().timelines[2].id
            } else {
                f.editor.project().timelines[3].id
            };
            f.ok(req("timeline.open", json!({"timeline": tid})));
            f.ok(req("timeline.set", json!({"own": {"fps": fps}})));
            let p = f.editor.project();
            assert_clean(p);
            let c1 = p.clip(&p.open_sheet(), c_id).unwrap();
            let c2 = p.clip(&p.open_sheet(), next_id).unwrap();
            assert_eq!(c1.end(), c2.start);
            let frames = shown_frames(p, 0, c2.end());
            assert!(frames.iter().all(Option::is_some));
        }
    }
    let _ = (t_inner, &mut hosts);
}

#[test]
fn full_backward_clip_keeps_full_length_at_30fps_and_half_speed_60fps() {
    let mut f = Fixture::new(&[(20.0, true)]);
    let v = f.append("m1", 0, 500);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [v], "speed": -1.0}),
    ));
    f.ok(req("project.set", json!({"fps": "30"})));
    let p = f.editor.project();
    assert_clean(p);
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.track(&p.open_sheet(), "A1").unwrap().clips[0].clone();
    assert_eq!((vc.duration, ac.duration), (600, 600));
    let frames = shown_frames(p, 0, 600);
    let expected: Vec<Option<i64>> = (0..500).rev().map(Some).collect();
    assert_eq!(frames.len(), 600);
    assert!(frames.iter().all(Option::is_some));
    assert_eq!(
        (frames[0], frames[599]),
        (
            expected.first().copied().flatten(),
            expected.last().copied().flatten()
        )
    );
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 0, 600).unwrap();
    let total_samples: i64 = plan.audio[0].iter().map(AudioPiece::samples).sum();
    assert_eq!(total_samples, 960_000);
    for piece in &plan.audio[0] {
        if let AudioPiece::Source {
            source_sample,
            samples,
            speed,
            ..
        } = piece
        {
            assert!(*source_sample >= 0);
            assert!(*source_sample + (*samples as f64 * *speed).round() as i64 >= 0);
        }
    }
    f.ok(req("history.undo", json!({"steps": 1})));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [v], "speed": -0.5, "ripple": true}),
    ));
    f.ok(req("project.set", json!({"fps": "60"})));
    let p = f.editor.project();
    assert_clean(p);
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.track(&p.open_sheet(), "A1").unwrap().clips[0].clone();
    assert_eq!((vc.duration, ac.duration), (2400, 2400));
    let frames = shown_frames(p, 0, 2400);
    assert!(frames.iter().all(Option::is_some));
    assert_eq!((frames[0], frames[2399]), (Some(499), Some(0)));
}

#[test]
fn full_backward_nested_timeline_has_no_black_frame_at_end() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let inner = f.editor.project().timelines[0].id;
    f.append("m1", 0, 50);
    f.ok(req(
        "timeline.new",
        json!({"name": "Host30", "own": {"fps": "30"}}),
    ));
    let host =
        ClipId::deserialize(&f.ok(req("edit.append", json!({"timeline": inner}))).result["clip"])
            .unwrap();
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [host], "speed": -1.0}),
    ));
    let p = f.editor.project();
    assert_clean(p);
    let c = p.clip(&p.open_sheet(), host).unwrap();
    assert_eq!(c.duration, 60);
    let frames = shown_frames(p, 0, 60);
    assert_eq!(frames.len(), 60);
    assert!(frames.iter().all(Option::is_some));
    assert_eq!((frames[0], frames[59]), (Some(49), Some(0)));
}

#[test]
fn unlinked_sound_starting_on_different_frame_stays_in_sync_after_rate_change() {
    let mut f = Fixture::new(&[]);
    let v_info = media_info(4.0, rate(25), false);
    let a_info = sound_only_info(4.0);
    f.env = FakeEnv::default()
        .with("/media/v.mp4", v_info)
        .with("/media/a.wav", a_info);
    f.ok(req(
        "media.add",
        json!({"paths": ["/media/v.mp4", "/media/a.wav"]}),
    ));
    let v = ClipId::deserialize(
        &f.ok(req(
            "edit.append",
            json!({"media": "m1", "range": "0f..100f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    let a = ClipId::deserialize(
        &f.ok(req(
            "edit.overwrite",
            json!({"media": "m2", "track": "A1", "at": "1f", "range": "1f..100f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    for fps in ["30", "60", "24"] {
        f.ok(req("project.set", json!({"fps": fps})));
        let p = f.editor.project();
        assert_clean(p);
        let vc = p.clip(&p.open_sheet(), v).unwrap();
        let ac = p.clip(&p.open_sheet(), a).unwrap();
        let r = p.fps();
        for t in [10, 40, 70] {
            let sv = ClipPlay::of(p, &vc).sample_at((t - vc.start) as f64, r, 48_000);
            let sa = ClipPlay::of(p, &ac).sample_at((t - ac.start) as f64, r, 48_000);
            assert!((sv - sa).abs() < 1e-3, "fps {fps} t={t}: sv={sv} sa={sa}");
        }
        let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 0, vc.end()).unwrap();
        let src_start = plan.audio[0]
            .iter()
            .find_map(|piece| match piece {
                AudioPiece::Source { source_sample, .. } => Some(*source_sample),
                AudioPiece::Silence { .. } => None,
            })
            .unwrap();
        let want = ClipPlay::of(p, &vc).sample_at((ac.start - vc.start) as f64, r, 48_000);
        assert!((src_start as f64 - want).abs() <= 1.0);
    }
}

#[test]
fn unlinked_sound_starting_on_same_frame_stays_in_sync_after_rate_change() {
    let mut f = Fixture::new(&[]);
    f.env = FakeEnv::default()
        .with("/media/v.mp4", media_info(4.0, rate(25), false))
        .with("/media/a.wav", sound_only_info(4.0));
    f.ok(req(
        "media.add",
        json!({"paths": ["/media/v.mp4", "/media/a.wav"]}),
    ));
    let v = ClipId::deserialize(
        &f.ok(req(
            "edit.append",
            json!({"media": "m1", "range": "0f..100f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    let a = ClipId::deserialize(
        &f.ok(req(
            "edit.overwrite",
            json!({"media": "m2", "track": "A1", "at": "0f", "range": "0f..100f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    for fps in ["30", "60", "24"] {
        f.ok(req("project.set", json!({"fps": fps})));
        let p = f.editor.project();
        assert_clean(p);
        let vc = p.clip(&p.open_sheet(), v).unwrap();
        let ac = p.clip(&p.open_sheet(), a).unwrap();
        let r = p.fps();
        for t in [0, 15, 45] {
            let sv = ClipPlay::of(p, &vc).sample_at((t - vc.start) as f64, r, 48_000);
            let sa = ClipPlay::of(p, &ac).sample_at((t - ac.start) as f64, r, 48_000);
            assert!((sv - sa).abs() < 1e-3, "fps {fps} t={t}: sv={sv} sa={sa}");
        }
    }
}

#[test]
fn nested_timeline_at_another_rate_shows_exact_frames() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let inner = f.editor.project().timelines[0].id;
    f.append("m1", 10, 60);
    f.ok(req(
        "timeline.new",
        json!({"name": "Host30", "own": {"fps": "30"}}),
    ));
    f.ok(req("edit.append", json!({"timeline": inner})));
    let p30 = f.editor.project();
    assert_clean(p30);
    let f30 = shown_frames(p30, 0, 60);
    assert_eq!(f30.len(), 60);
    assert_eq!((f30[0], f30[1], f30[59]), (Some(10), Some(10), Some(59)));
    f.ok(req(
        "timeline.new",
        json!({"name": "Host24", "own": {"fps": "24"}}),
    ));
    f.ok(req("edit.append", json!({"timeline": inner})));
    let p24 = f.editor.project();
    assert_clean(p24);
    let f24 = shown_frames(p24, 0, 48);
    assert_eq!(f24.len(), 48);
    assert_eq!((f24[0], f24[1], f24[47]), (Some(10), Some(11), Some(58)));
}

#[test]
fn linked_jl_cuts_compounds_and_multicam_stay_in_sync_after_rate_change() {
    let mut f = Fixture::new(&[(4.0, true), (4.0, true)]);
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m1", "at": "20f", "range": "20f..80f"}),
    ));
    let v_id = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[0].id;
    let a_id = f.editor.project().track(&f.sheet(), "A1").unwrap().clips[0].id;
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": a_id, "edge": "head", "by": -10}),
    ));
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": a_id, "edge": "tail", "by": 10}),
    ));
    let kv = f.append("m2", 0, 40);
    let comp =
        ClipId::deserialize(&f.ok(req("edit.compound", json!({"clips": [kv]}))).result["clips"][0])
            .unwrap();
    let ka = f.editor.project().tied(&f.sheet(), comp)[0];
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": ka, "edge": "tail", "by": 10}),
    ));
    let mc_id = f
        .ok(req(
            "multicam.clip",
            json!({"media": ["m1", "m2"], "sync": "timecode"}),
        ))
        .result["compound"]
        .clone();
    let mv = ClipId::deserialize(
        &f.ok(req(
            "edit.append",
            json!({"compound": mc_id, "range": "10f..40f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    let ma = f.editor.project().tied(&f.sheet(), mv)[0];
    for fps in ["30", "60", "24"] {
        f.ok(req("project.set", json!({"fps": fps})));
        let p = f.editor.project();
        assert_clean(p);
        let r = p.fps();
        for (vc_id, ac_id) in [(v_id, a_id), (comp, ka), (mv, ma)] {
            let vc = p.clip(&p.open_sheet(), vc_id).unwrap();
            let ac = p.clip(&p.open_sheet(), ac_id).unwrap();
            let t = vc.start.max(ac.start) + 5;
            let sv = ClipPlay::of(p, &vc).sample_at((t - vc.start) as f64, r, 48_000);
            let sa = ClipPlay::heard_of(p, &ac).sample_at((t - ac.start) as f64, r, 48_000);
            assert!(
                (sv - sa).abs() < 1e-3,
                "fps {fps} ({vc_id}, {ac_id}): {sv} vs {sa}"
            );
        }
    }
}

#[test]
fn backward_freeze_and_speed_ramp_clips_survive_rate_changes() {
    let mut f = Fixture::new(&[(8.0, false)]);
    let rev = f.append("m1", 0, 50);
    let frz = f.append("m1", 50, 100);
    let ramp = f.append("m1", 0, 120);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [rev], "speed": -1.0}),
    ));
    f.ok(req(
        "speed.freeze",
        json!({"clips": [frz], "at": format!("{}f", f.editor.project().clip(&f.sheet(), frz).unwrap().start + 10)}),
    ));
    let ramp_start = f.editor.project().clip(&f.sheet(), ramp).unwrap().start;
    f.ok(req(
        "keyframes.add",
        json!({"clips": [ramp], "param": "speed", "at": format!("{}f", ramp_start + 30)}),
    ));
    f.ok(req(
        "speed.set",
        json!({"clips": [ramp], "at": format!("{}f", ramp_start), "speed": 2.0, "ripple": true}),
    ));
    for fps in ["30", "60", "24"] {
        f.ok(req("project.set", json!({"fps": fps})));
        let p = f.editor.project();
        assert_clean(p);
        let v1 = p.track(&p.open_sheet(), "V1").unwrap();
        assert_eq!(v1.clips.len(), 3);
        let frames = shown_frames(p, 0, v1.end());
        assert_eq!(frames.len(), v1.end() as usize);
        assert!(frames.iter().all(Option::is_some));
    }
}

#[test]
fn relink_allows_same_file_after_rate_change_and_refuses_shorter_file() {
    let mut f = Fixture::new(&[]);
    let info10 = media_info(0.4, rate(25), false);
    let info5 = media_info(0.2, rate(25), false);
    f.env = FakeEnv::default()
        .with("/media/clip.mp4", info10.clone())
        .with("/moved/clip.mp4", info10)
        .with("/short/clip.mp4", info5);
    f.ok(req("media.add", json!({"paths": ["/media/clip.mp4"]})));
    f.ok(req("timeline.set", json!({"own": {"fps": "24"}})));
    let cid = ClipId::deserialize(&f.ok(req("edit.append", json!({"media": "m1"}))).result["clip"])
        .unwrap();
    f.ok(req("timeline.set", json!({"own": {"fps": "30"}})));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), cid).unwrap().duration,
        13
    );
    f.ok(req(
        "media.relink",
        json!({"media": "m1", "path": "/moved/clip.mp4"}),
    ));
    assert_clean(f.editor.project());
    let err = f.err(req(
        "media.relink",
        json!({"media": "m1", "path": "/short/clip.mp4"}),
    ));
    assert!(err.message.contains("has frames"));
    let _ = MediaId::new(1);
}

#[test]
fn otio_roundtrip_preserves_backward_and_fractional_phase_clips() {
    let mut f = Fixture::new(&[(8.0, true)]);
    let rev = f.append("m1", 0, 50);
    let fwd = f.append("m1", 1, 51);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [rev], "speed": -1.0}),
    ));
    f.ok(req("timeline.set", json!({"own": {"fps": "24"}})));
    let p1 = f.editor.project();
    let v1_clips: Vec<_> = p1
        .track(&p1.open_sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.clip.clone())
        .collect();
    assert!(v1_clips[1].phase > 0.0);
    let doc = crate::otio::export(
        p1,
        &p1.open_sheet(),
        "OTIO",
        None,
        crate::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[]);
    f2.env = FakeEnv::default().with("/media/1.mp4", media_info(8.0, rate(25), true));
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let p2 = f2.editor.project();
    assert_clean(p2);
    let v2_clips: Vec<_> = p2
        .track(&p2.open_sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.clip.clone())
        .collect();
    for (a, b) in v1_clips.iter().zip(&v2_clips) {
        let pa = ClipPlay::of(p1, a);
        let pb = ClipPlay::of(p2, b);
        for k in [0, a.duration / 2, a.duration - 1] {
            assert_eq!(pa.raw_media_frame(k), pb.raw_media_frame(k));
            let sa = pa.sample_at(k as f64, p1.fps(), 48_000);
            let sb = pb.sample_at(k as f64, p2.fps(), 48_000);
            assert!((sa - sb).abs() < 1e-2);
        }
    }
    let _ = fwd;
}
