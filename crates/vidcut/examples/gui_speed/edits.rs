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
use vidcut_project::model::{Clip, Project, TrackView};

const ROUNDS: usize = 9;
const STEP: i64 = 12;
const EDITS: usize = 70;
const REST: Duration = Duration::from_millis(250);

struct Open {
    live: Bridge,
    news: Receiver<()>,
    store: Store,
}

impl Open {
    fn rev(&self) -> u64 {
        self.live.snapshot().project().map_or(0, |p| p.rev)
    }

    fn apply(&self, method: &str, params: &Value) -> Result<[f64; 3]> {
        std::thread::sleep(REST);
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
}

pub fn many(p: &Project, middle: i64) -> Vec<(&'static str, Value)> {
    let t = p.tracks.at(0);
    let free = |c: &&Clip| {
        let held = |end: &Option<String>| end.as_deref() == Some(c.id.as_str());
        let joined = t.transitions.iter().any(|x| held(&x.from) || held(&x.to));
        !joined && c.enabled && c.compound.is_none() && c.duration > STEP * 2
    };
    let near = t.clips.iter().filter(|c| c.start >= middle - STEP * 100);
    let edits = near
        .filter(free)
        .take(EDITS)
        .enumerate()
        .map(|(n, c)| match n % 7 {
            0 => ("clip.set", json!({ "clips": [c.id], "enabled": false })),
            1 => ("picture.set", json!({ "clips": [c.id], "zoom": 1.4 })),
            2 => (
                "edit.split",
                json!({ "clips": [c.id], "at": c.start + STEP }),
            ),
            3 => (
                "edit.trim",
                json!({ "clip": c.id, "edge": "tail", "by": -4, "ripple": false }),
            ),
            4 => ("grade.set", json!({ "clips": [c.id], "saturation": 70.0 })),
            5 => ("edit.delete", json!({ "clips": [c.id], "lift": true })),
            _ => ("markers.add", json!({ "at": c.start })),
        });
    edits.collect()
}

pub fn time(project: &Path) -> Result<()> {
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
    let snap = live.snapshot();
    let p = snap.project().context("no project")?;
    let tracks = p.tracks.iter();
    let all: Vec<String> = tracks.flat_map(|t| t.clips).map(|c| c.id.clone()).collect();
    let cut = |t: TrackView<'_>| {
        let bare = |c: &Clip| {
            let held = |end: &Option<String>| end.as_deref() == Some(c.id.as_str());
            let joined = t.transitions.iter().any(|x| held(&x.from) || held(&x.to));
            let graded = c.picture.as_ref().is_some_and(|p| p.grade.is_some());
            graded && !joined && c.enabled && c.compound.is_none() && c.speed.is_none()
        };
        (t.clips.pairs().zip(t.clips.iter().skip(2)))
            .skip(t.clips.len() / 2)
            .find(|([a, b], c)| a.end() == b.start && c.start > b.end() + STEP && bare(b))
            .map(|([_, b], _)| (b.id.clone(), b.start, b.duration))
    };
    let (one, start, length) = cut(p.tracks.at(0)).context("no clip on V1 fits the edits")?;
    drop(snap);
    let store = Store::open(project).map_err(|e| anyhow!(e.message))?;
    let open = Open { live, news, store };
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
            json!({ "clips": all, "enabled": false }),
        ),
    ];
    println!("ms, the middle and the slowest of {ROUNDS} runs");
    print!("{:<34}", "");
    for part in ["shown", "answers", "saved", "undo", "answers", "saved"] {
        print!("{part:>9}{:>9}", "slowest");
    }
    println!();
    for (name, method, params) in edits {
        let mut times: [Vec<f64>; 6] = Default::default();
        for _ in 0..ROUNDS {
            let edit = open.apply(method, &params)?;
            let undo = open.apply("history.undo", &json!({}))?;
            for (list, ms) in times.iter_mut().zip(edit.into_iter().chain(undo)) {
                list.push(ms);
            }
        }
        print!("{name:<34}");
        for mut list in times {
            list.sort_by(f64::total_cmp);
            print!("{:>9.1}{:>9.1}", list[ROUNDS / 2], list[ROUNDS - 1]);
        }
        println!();
    }
    open.live.shutdown();
    let _ = session.join();
    Ok(())
}
