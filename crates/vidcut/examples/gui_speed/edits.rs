use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use vidcut_bridge::{Bridge, Card};
use vidcut_commands::Envelope;
use vidcut_core::Store;
use vidcut_engine::live;
use vidcut_media::card::device;
use vidcut_project::Project;
use vidcut_project::model::{ClipRef, TrackView};

const ROUNDS: usize = 9;
const ROUNDS_ALL: usize = 5;
const STEP: i64 = 12;
const REST: Duration = Duration::from_millis(250);
const REST_ALL: Duration = Duration::from_millis(120);

struct Open {
    live: Bridge,
    news: Receiver<()>,
    store: Store,
}

impl Open {
    fn rev(&self) -> u64 {
        self.live.snapshot().project().map_or(0, |p| p.rev)
    }

    fn apply_with_rest(&self, method: &str, params: &Value, rest: Duration) -> Result<[f64; 3]> {
        std::thread::sleep(rest);
        while self.news.try_recv().is_ok() {}
        let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
        let (was, start) = (self.rev(), Instant::now());
        let passed = || start.elapsed().as_secs_f64() * 1000.0;
        self.live.send(Envelope::new(request));
        while self.rev() == was {
            let seen = self.news.recv_timeout(super::PATIENCE);
            seen.with_context(|| format!("{method}: vidcut does not answer"))?;
        }
        let shown = passed();
        super::call(&*self.live, "bins.list", json!({}))?;
        let answers = passed();
        let now = self.rev();
        while self.store.rev().map_err(|e| anyhow!(e.message))? < now {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok([shown, answers, passed()])
    }

    fn apply(&self, method: &str, params: &Value) -> Result<[f64; 3]> {
        self.apply_with_rest(method, params, REST)
    }
}

fn boot_open(project: &Path) -> Result<(Open, std::thread::JoinHandle<()>)> {
    let (tell, news) = channel();
    let (adapter, device, queue) = device("gui_speed", None).map_err(|e| anyhow!(e))?;
    let card = Card {
        device,
        queue,
        adapter: adapter.get_info(),
    };
    let wake = Arc::new(move || {
        let _ = tell.send(());
    });
    let start = live::for_window(Some(project.to_path_buf()));
    let started = start(&card, wake, Arc::new(super::NoWindow));
    let (live, session) = (started.engine, started.session);
    while live.snapshot().project().is_none() {
        news.recv_timeout(super::PATIENCE)?;
    }
    let store = Store::open(project).map_err(|e| anyhow!(e.message))?;
    Ok((Open { live, news, store }, session))
}

fn pick_one(t: TrackView<'_>) -> Option<(String, i64, i64)> {
    let bare = |c: ClipRef<'_>| {
        let held = |end: &Option<String>| end.as_deref() == Some(c.id.as_str());
        let joined = t.transitions.iter().any(|x| held(&x.from) || held(&x.to));
        let graded = c.picture.as_ref().is_some_and(|p| p.grade.is_some());
        graded && !joined && c.enabled && c.compound.is_none() && c.speed.is_none()
    };
    (t.clips.pairs().zip(t.clips.iter().skip(2)))
        .skip(t.clips.len() / 2)
        .find(|([a, b], c)| a.end() == b.start && c.start > b.end() + STEP && bare(*b))
        .map(|([_, b], _)| (b.id.clone(), b.start, b.duration))
}

fn finish_open(open: Open, session: std::thread::JoinHandle<()>) {
    open.live.shutdown();
    let _ = session.join();
}

fn print_header(rounds: usize) {
    println!("ms, the middle and the slowest of {rounds} runs");
    print!("{:<34}", "");
    for part in ["shown", "answers", "saved", "undo", "answers", "saved"] {
        print!("{part:>9}{:>9}", "slowest");
    }
    println!();
}

fn print_row(name: &str, times: [Vec<f64>; 6], rounds: usize) {
    print!("{name:<34}");
    for mut list in times {
        list.sort_by(f64::total_cmp);
        print!("{:>9.1}{:>9.1}", list[rounds / 2], list[rounds - 1]);
    }
    println!();
}

pub fn time(project: &Path) -> Result<()> {
    let (open, session) = boot_open(project)?;
    let snap = open.live.snapshot();
    let p = snap.project().context("no project")?;
    let all: Vec<String> = (p.tracks.iter())
        .flat_map(|t| t.clips)
        .map(|c| c.id.clone())
        .collect();
    let (one, start, length) = pick_one(p.tracks.at(0)).context("no clip on V1 fits the edits")?;
    drop(snap);
    let edits = [
        (
            "Switch one clip off",
            "clip.set",
            json!({ "clips": [one], "enabled": false }),
        ),
        ("Add a marker", "markers.add", json!({ "at": 500 })),
        (
            "Add a dissolve",
            "edit.dissolve",
            json!({ "clips": [one], "length": 16 }),
        ),
        (
            "Change the zoom of one clip",
            "picture.set",
            json!({ "clips": [one], "zoom": 1.4 }),
        ),
        (
            "Change the grade of one clip",
            "grade.set",
            json!({ "clips": [one], "saturation": 70.0 }),
        ),
        (
            "Split one clip",
            "edit.split",
            json!({ "clips": [one], "at": start + length / 2 }),
        ),
        (
            "Move one clip",
            "edit.move",
            json!({ "clips": [one], "to": start + STEP, "mode": "overwrite", "gap": true }),
        ),
        (
            "Make one clip shorter",
            "edit.trim",
            json!({ "clip": one, "edge": "tail", "by": -4, "ripple": false }),
        ),
        (
            "Make one clip shorter, ripple",
            "edit.trim",
            json!({ "clip": one, "edge": "tail", "by": -4, "ripple": true }),
        ),
        (
            "Delete one clip",
            "edit.delete",
            json!({ "clips": [one], "lift": true }),
        ),
        (
            "Cut two seconds out of all tracks",
            "edit.delete_range",
            json!({ "range": "100f..148f", "across": true }),
        ),
        (
            "Switch all clips off",
            "clip.set",
            json!({ "clips": &all, "enabled": false }),
        ),
        (
            "Color all clips",
            "clip.set",
            json!({ "clips": &all, "color": "teal" }),
        ),
        (
            "Switch one clip off (after)",
            "clip.set",
            json!({ "clips": [one], "enabled": false }),
        ),
    ];
    print_header(ROUNDS);
    for (name, method, params) in edits {
        let mut times: [Vec<f64>; 6] = Default::default();
        for _ in 0..ROUNDS {
            let edit = open.apply(method, &params)?;
            let undo = open.apply("history.undo", &json!({}))?;
            for (list, ms) in times.iter_mut().zip(edit.into_iter().chain(undo)) {
                list.push(ms);
            }
        }
        print_row(name, times, ROUNDS);
    }
    finish_open(open, session);
    Ok(())
}

struct Targets {
    one: String,
    start: i64,
    length: i64,
    aud: String,
    mid_tr_cut: i64,
    roll_clip: String,
    slip_clip: String,
    gap_at: i64,
    batch200: Vec<String>,
    mk_id: String,
    cue_id: String,
    sub_at: i64,
    media_id: String,
    all: Vec<String>,
}

fn find_targets(p: &Project) -> Result<Targets> {
    let v1 = p.tracks.at(0);
    let (one, start, length) = pick_one(v1).context("no clip on V1 fits the edits")?;
    let a1 = p
        .tracks
        .iter()
        .find(|t| t.id == "A1")
        .context("missing A1 track")?;
    let aud = a1
        .clips
        .iter()
        .skip(a1.clips.len() / 2)
        .find(|c| {
            c.enabled
                && c.compound.is_none()
                && c.speed.is_none()
                && c.audio.as_ref().is_some_and(|a| a.gain_keys.is_empty())
        })
        .context("no plain audio clip on A1")?
        .id
        .clone();
    let mid_tr = &v1.head.transitions[v1.transitions.len() / 2];
    let mid_tr_cut = mid_tr
        .from
        .as_deref()
        .and_then(|id| v1.clip(id).map(|c| c.end()))
        .or_else(|| {
            mid_tr
                .to
                .as_deref()
                .and_then(|id| v1.clip(id).map(|c| c.start))
        })
        .context("middle transition has no anchor clip")?;
    let roll_clip = v1
        .clips
        .pairs()
        .skip(v1.clips.len() / 2)
        .find(|[a, b]| {
            a.end() == b.start
                && a.compound.is_none()
                && b.compound.is_none()
                && a.speed.is_none()
                && b.speed.is_none()
                && !a.media.is_empty()
                && !b.media.is_empty()
                && a.title.is_none()
                && b.title.is_none()
                && a.duration >= 12
                && b.duration >= 12
                && b.source_in >= 4
                && v1.transitions.places(a.id).is_empty()
                && v1.transitions.places(b.id).is_empty()
        })
        .map(|[a, _]| a.id.clone())
        .context("no clip pair on V1 fits roll")?;
    let slip_clip = v1
        .clips
        .iter()
        .skip(v1.clips.len() / 2)
        .find(|c| {
            c.compound.is_none()
                && c.speed.is_none()
                && !c.media.is_empty()
                && c.title.is_none()
                && c.source_in >= 4
        })
        .map(|c| c.id.clone())
        .context("no clip on V1 fits slip")?;
    let gap_at = v1
        .clips
        .pairs()
        .skip(v1.clips.len() / 2)
        .find(|[a, b]| a.end() + 12 <= b.start)
        .map(|[a, _]| a.end() + 6)
        .context("no gap on V1")?;
    let batch200: Vec<String> = v1
        .clips
        .iter()
        .skip(v1.clips.len() / 3)
        .take(200)
        .map(|c| c.id.clone())
        .collect();
    let mk_id = p.markers[p.markers.len() / 2].id.clone();
    let cue_id = p.subtitles[0].cues[p.subtitles[0].cues.len() / 2]
        .id
        .clone();
    let sub_at = p
        .subtitles
        .iter()
        .flat_map(|s| s.cues.iter().map(|c| c.end()))
        .max()
        .unwrap_or(0)
        + 20;
    let media_id = v1
        .clip(&one)
        .map(|c| c.media.clone())
        .filter(|m| !m.is_empty())
        .or_else(|| p.pool_media().next().map(|m| m.id.clone()))
        .context("no pool media")?;
    let all = (p.tracks.iter())
        .flat_map(|t| t.clips)
        .map(|c| c.id.clone())
        .collect();
    Ok(Targets {
        one,
        start,
        length,
        aud,
        mid_tr_cut,
        roll_clip,
        slip_clip,
        gap_at,
        batch200,
        mk_id,
        cue_id,
        sub_at,
        media_id,
        all,
    })
}

pub fn time_all(project: &Path) -> Result<()> {
    let started = Instant::now();
    let (open, session) = boot_open(project)?;
    let snap = open.live.snapshot();
    let t = find_targets(snap.project().context("no project")?)?;
    drop(snap);
    let edits = [
        (
            "Switch one clip off",
            "clip.set",
            json!({ "clips": [t.one], "enabled": false }),
        ),
        (
            "Rename one clip",
            "clip.set",
            json!({ "clips": [t.one], "name": "Hero" }),
        ),
        (
            "Adjust one clip gain",
            "clip.set",
            json!({ "clips": [t.aud], "gain_db": -6.0 }),
        ),
        (
            "Mute one audio clip",
            "clip.set",
            json!({ "clips": [t.aud], "muted": true }),
        ),
        (
            "Rotate & fade one clip",
            "picture.set",
            json!({ "clips": [t.one], "opacity": 0.75, "rotation": 15.0 }),
        ),
        (
            "Zoom 200 clips",
            "picture.set",
            json!({ "clips": t.batch200, "zoom": 1.25 }),
        ),
        (
            "Grade one clip contrast",
            "grade.set",
            json!({ "clips": [t.one], "contrast": 1.15 }),
        ),
        (
            "Grade 200 clips saturation",
            "grade.set",
            json!({ "clips": t.batch200, "saturation": 80.0 }),
        ),
        (
            "Add Gaussian blur effect",
            "effects.add",
            json!({ "clips": [t.one], "kind": "gaussian_blur" }),
        ),
        (
            "Add zoom keyframe",
            "keyframes.add",
            json!({ "clips": [t.one], "param": "zoom", "at": t.start + t.length / 2, "value": 1.3 }),
        ),
        ("Add timeline marker", "markers.add", json!({ "at": 500 })),
        (
            "Add clip marker",
            "markers.add",
            json!({ "clip": t.one, "at": t.start + 5 }),
        ),
        (
            "Edit timeline marker",
            "markers.set",
            json!({ "marker": t.mk_id, "name": "Edited" }),
        ),
        (
            "Remove timeline marker",
            "markers.remove",
            json!({ "marker": t.mk_id }),
        ),
        (
            "Add subtitle cue",
            "subtitles.add",
            json!({ "text": "Speed check", "at": t.sub_at, "duration": 24 }),
        ),
        (
            "Edit subtitle cue",
            "subtitles.set",
            json!({ "cue": t.cue_id, "text": "Updated cue" }),
        ),
        (
            "Remove subtitle cue",
            "subtitles.remove",
            json!({ "cues": [t.cue_id] }),
        ),
        (
            "Add a dissolve",
            "edit.dissolve",
            json!({ "clips": [t.one], "length": 16 }),
        ),
        (
            "Remove middle transition",
            "edit.remove_transition",
            json!({ "at": t.mid_tr_cut, "track": "V1", "picture": true, "sound": false }),
        ),
        (
            "Split one clip",
            "edit.split",
            json!({ "clips": [t.one], "at": t.start + t.length / 2 }),
        ),
        (
            "Move one clip",
            "edit.move",
            json!({ "clips": [t.one], "to": t.start + STEP, "mode": "overwrite", "gap": true }),
        ),
        (
            "Nudge one clip",
            "edit.nudge",
            json!({ "clips": [t.one], "by": 6 }),
        ),
        (
            "Trim head of one clip",
            "edit.trim",
            json!({ "clip": t.one, "edge": "head", "by": 4, "ripple": false }),
        ),
        (
            "Trim tail ripple",
            "edit.trim",
            json!({ "clip": t.one, "edge": "tail", "by": -4, "ripple": true }),
        ),
        (
            "Roll an edit point",
            "edit.roll",
            json!({ "clip": t.roll_clip, "edge": "tail", "by": -2, "alone": true }),
        ),
        (
            "Slip one clip",
            "edit.slip",
            json!({ "clip": t.slip_clip, "by": -2, "alone": true }),
        ),
        (
            "Lift delete one clip",
            "edit.delete",
            json!({ "clips": [t.one], "lift": true }),
        ),
        (
            "Ripple delete one clip",
            "edit.delete",
            json!({ "clips": [t.one], "lift": false }),
        ),
        ("Close one gap", "edit.close_gap", json!({ "at": t.gap_at })),
        (
            "Cut two seconds all tracks",
            "edit.delete_range",
            json!({ "range": "100f..148f", "across": true }),
        ),
        (
            "Append pool clip at end",
            "edit.append",
            json!({ "media": t.media_id }),
        ),
        (
            "Change speed of one clip",
            "edit.change_speed",
            json!({ "clips": [t.one], "speed": 1.5 }),
        ),
        (
            "Adjust track volume",
            "track.set",
            json!({ "track": "A1", "volume_db": -3.0 }),
        ),
        ("Add a video track", "track.add", json!({ "kind": "video" })),
        (
            "Rename all 30k clips",
            "clip.set",
            json!({ "clips": &t.all, "name": "Batch" }),
        ),
        (
            "Switch all 30k clips off",
            "clip.set",
            json!({ "clips": &t.all, "enabled": false }),
        ),
        (
            "Color all 30k clips",
            "clip.set",
            json!({ "clips": &t.all, "color": "teal" }),
        ),
    ];
    print_header(ROUNDS_ALL);
    let mut medians = Vec::with_capacity(edits.len() + 1);
    for (name, method, params) in edits {
        let mut times: [Vec<f64>; 6] = Default::default();
        for _ in 0..ROUNDS_ALL {
            let edit = open.apply_with_rest(method, &params, REST_ALL)?;
            let undo = open.apply_with_rest("history.undo", &json!({}), REST_ALL)?;
            for (list, ms) in times.iter_mut().zip(edit.into_iter().chain(undo)) {
                list.push(ms);
            }
        }
        let mut sorted_shown = times[0].clone();
        sorted_shown.sort_by(f64::total_cmp);
        medians.push(sorted_shown[ROUNDS_ALL / 2]);
        print_row(name, times, ROUNDS_ALL);
    }
    let mut batch_times: [Vec<f64>; 6] = Default::default();
    let prep = [
        ("clip.set", json!({ "clips": [t.one], "enabled": false })),
        ("markers.add", json!({ "at": 505 })),
        ("picture.set", json!({ "clips": [t.one], "zoom": 1.2 })),
        ("grade.set", json!({ "clips": [t.one], "contrast": 1.1 })),
        ("track.set", json!({ "track": "A1", "volume_db": -2.0 })),
    ];
    for (method, params) in &prep {
        open.apply_with_rest(method, params, REST_ALL)?;
    }
    for _ in 0..ROUNDS_ALL {
        let u5 = open.apply_with_rest("history.undo", &json!({ "steps": 5 }), REST_ALL)?;
        let r5 = open.apply_with_rest("history.redo", &json!({ "steps": 5 }), REST_ALL)?;
        for (list, ms) in batch_times.iter_mut().zip(u5.into_iter().chain(r5)) {
            list.push(ms);
        }
    }
    open.apply_with_rest("history.undo", &json!({ "steps": 5 }), REST_ALL)?;
    let mut sorted_batch = batch_times[0].clone();
    sorted_batch.sort_by(f64::total_cmp);
    medians.push(sorted_batch[ROUNDS_ALL / 2]);
    print_row("Batch 5-step undo / redo", batch_times, ROUNDS_ALL);

    let fast = medians.iter().filter(|&&m| m <= 2.0).count();
    let mid = medians.iter().filter(|&&m| m > 2.0 && m <= 15.0).count();
    let bulk = medians.iter().filter(|&&m| m > 15.0).count();
    println!(
        "summary: {} operations in {:.1}s (median <=2.0ms: {}, 2.0..=15.0ms: {}, >15.0ms: {})",
        medians.len(),
        started.elapsed().as_secs_f64(),
        fast,
        mid,
        bulk
    );
    finish_open(open, session);
    Ok(())
}
