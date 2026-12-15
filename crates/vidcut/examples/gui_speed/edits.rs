use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use vidcut_bridge::{Bridge, Card};
use vidcut_commands::Envelope;
use vidcut_core::Store;
use vidcut_engine::live;
use vidcut_media::card::device;
use vidcut_project::model::{Clip, Project, TrackView};

pub const ROUNDS: usize = 5;
const STEP: i64 = 12;
const EDITS: usize = 70;
const REST: Duration = Duration::from_millis(250);

pub struct Open {
    pub live: Bridge,
    news: Receiver<()>,
    store: Store,
    session: JoinHandle<()>,
}

impl Open {
    pub fn start(project: &Path) -> Result<Self> {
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
        Ok(Self {
            live,
            news,
            store,
            session,
        })
    }

    fn rev(&self) -> u64 {
        self.live.snapshot().project().map_or(0, |p| p.rev)
    }

    pub fn show(&self, method: &str, params: &Value) -> Result<Instant> {
        while self.news.try_recv().is_ok() {}
        let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
        let (was, sent) = (self.rev(), Instant::now());
        self.live.send(Envelope::new(request));
        while self.rev() == was {
            let seen = self.news.recv_timeout(super::PATIENCE);
            seen.with_context(|| format!("{method}: vidcut does not answer"))?;
        }
        Ok(sent)
    }

    pub fn apply(&self, method: &str, params: &Value) -> Result<[f64; 3]> {
        std::thread::sleep(REST);
        let sent = self.show(method, params)?;
        let shown = ms(sent);
        super::call(&*self.live, "bins.list", json!({}))?;
        let answers = ms(sent);
        let now = self.rev();
        while self.store.rev().map_err(|e| anyhow!(e.message))? < now {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok([shown, answers, ms(sent)])
    }

    pub fn close(self) {
        self.live.shutdown();
        let _ = self.session.join();
    }
}

pub fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn joined(t: TrackView<'_>, c: &Clip) -> bool {
    let held = |end: &Option<String>| end.as_deref() == Some(c.id.as_str());
    t.transitions.iter().any(|x| held(&x.from) || held(&x.to))
}

fn plain(c: &Clip) -> bool {
    c.enabled && c.compound.is_none() && c.speed.is_none()
}

pub fn pick(t: TrackView<'_>) -> Option<(String, i64, i64)> {
    let bare = |c: &Clip| {
        let graded = c.picture.as_ref().is_some_and(|p| p.grade.is_some());
        graded && plain(c) && !joined(t, c)
    };
    (t.clips.pairs().zip(t.clips.iter().skip(2)))
        .skip(t.clips.len() / 2)
        .find(|([a, b], c)| a.end() == b.start && c.start > b.end() + STEP && bare(b))
        .map(|([_, b], _)| (b.id.clone(), b.start, b.duration))
}

pub fn many(p: &Project, middle: i64) -> Vec<(&'static str, Value)> {
    let t = p.tracks.at(0);
    let free =
        |c: &&Clip| !joined(t, c) && c.enabled && c.compound.is_none() && c.duration > STEP * 2;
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

const LIST: &str = r#"[
["Switch one clip off", "clip.set", {"clips": ["$one"], "enabled": false}],
["Rename one clip", "clip.set", {"clips": ["$one"], "name": "Hero"}],
["Change the volume of one sound clip", "clip.set", {"clips": ["$sound"], "gain_db": -6.0}],
["Mute one sound clip", "clip.set", {"clips": ["$sound"], "muted": true}],
["Change the zoom of one clip", "picture.set", {"clips": ["$one"], "zoom": 1.4}],
["Turn and fade one clip", "picture.set", {"clips": ["$one"], "opacity": 0.75, "rotation": 15.0}],
["Change the zoom of 200 clips", "picture.set", {"clips": "$some", "zoom": 1.25}],
["Change the grade of one clip", "grade.set", {"clips": ["$one"], "saturation": 70.0}],
["Change the grade of 200 clips", "grade.set", {"clips": "$some", "saturation": 80.0}],
["Add a blur", "effects.add", {"clips": ["$one"], "kind": "gaussian_blur"}],
["Add a zoom keyframe", "keyframes.add", {"clips": ["$one"], "param": "zoom", "at": "$middle", "value": 1.3}],
["Add a marker", "markers.add", {"at": 500}],
["Add a marker to a clip", "markers.add", {"clip": "$one", "at": "$inside"}],
["Rename a marker", "markers.set", {"marker": "$marker", "name": "Edited"}],
["Remove a marker", "markers.remove", {"marker": "$marker"}],
["Add a subtitle", "subtitles.add", {"text": "Speed", "at": "$after", "duration": 24}],
["Change the text of a subtitle", "subtitles.set", {"cue": "$cue", "text": "Changed"}],
["Remove a subtitle", "subtitles.remove", {"cues": ["$cue"]}],
["Add a dissolve", "edit.dissolve", {"clips": ["$one"], "length": 16}],
["Remove a dissolve", "edit.remove_transition", {"at": "$cut", "track": "V1", "picture": true, "sound": false}],
["Split one clip", "edit.split", {"clips": ["$one"], "at": "$middle"}],
["Move one clip", "edit.move", {"clips": ["$one"], "to": "$later", "mode": "overwrite", "gap": true}],
["Nudge one clip", "edit.nudge", {"clips": ["$one"], "by": 6}],
["Make one clip shorter", "edit.trim", {"clip": "$one", "edge": "tail", "by": -4, "ripple": false}],
["Trim the head of one clip", "edit.trim", {"clip": "$one", "edge": "head", "by": 4, "ripple": false}],
["Make one clip shorter, ripple", "edit.trim", {"clip": "$one", "edge": "tail", "by": -4, "ripple": true}],
["Roll an edit", "edit.roll", {"clip": "$roll", "edge": "tail", "by": -2, "alone": true}],
["Slip one clip", "edit.slip", {"clip": "$slip", "by": -2, "alone": true}],
["Delete one clip", "edit.delete", {"clips": ["$one"], "lift": true}],
["Delete one clip, ripple", "edit.delete", {"clips": ["$one"], "lift": false}],
["Close a gap", "edit.close_gap", {"at": "$gap"}],
["Cut two seconds out of all tracks", "edit.delete_range", {"range": "100f..148f", "across": true}],
["Add a clip at the end", "edit.append", {"media": "$media"}],
["Change the speed of one clip", "edit.change_speed", {"clips": ["$one"], "speed": 1.5}],
["Change the volume of a track", "track.set", {"track": "A1", "volume_db": -3.0}],
["Add a video track", "track.add", {"kind": "video"}],
["Rename all clips", "clip.set", {"clips": "$all", "name": "Batch"}],
["Switch all clips off", "clip.set", {"clips": "$all", "enabled": false}],
["Color all clips", "clip.set", {"clips": "$all", "color": "teal"}]
]"#;

fn fill(v: &mut Value, with: &Value) -> Result<()> {
    match v {
        Value::String(s) if s.starts_with('$') => {
            let name = &s[1..];
            *v = with
                .get(name)
                .with_context(|| format!("no {name} in the project"))?
                .clone();
        }
        Value::Array(list) => list.iter_mut().try_for_each(|v| fill(v, with))?,
        Value::Object(map) => map.values_mut().try_for_each(|v| fill(v, with))?,
        _ => {}
    }
    Ok(())
}

fn edits(p: &Project) -> Result<Vec<(String, String, Value)>> {
    let v1 = p.tracks.at(0);
    let (one, start, length) = pick(v1).context("no clip on V1 fits the edits")?;
    let a1 = p
        .tracks
        .iter()
        .find(|t| t.id == "A1")
        .context("no track A1")?;
    let sound = (a1.clips.iter().skip(a1.clips.len() / 2))
        .find(|c| plain(c) && c.audio.as_ref().is_some_and(|a| a.gain_keys.is_empty()))
        .context("no plain sound clip on A1")?;
    let dissolve = v1.transitions.get(v1.transitions.len() / 2);
    let cut = dissolve
        .and_then(|x| x.from.as_deref().and_then(|id| v1.clip(id)))
        .map(Clip::end)
        .context("no dissolve in the middle of V1")?;
    let source = |c: &Clip| {
        plain(c) && !c.media.is_empty() && c.title.is_none() && c.source_in >= 4 && !joined(v1, c)
    };
    let pairs = || v1.clips.pairs().skip(v1.clips.len() / 2);
    let roll = pairs()
        .find(|[a, b]| {
            a.end() == b.start && source(a) && source(b) && a.duration.min(b.duration) >= STEP
        })
        .context("no two clips on V1 fit a roll")?[0];
    let slip = (v1.clips.iter().skip(v1.clips.len() / 2))
        .find(|c| source(c))
        .context("no clip on V1 fits a slip")?;
    let gap = pairs()
        .find(|[a, b]| a.end() + STEP <= b.start)
        .map(|[a, _]| a.end() + STEP / 2)
        .context("no gap on V1")?;
    let some: Vec<&str> = v1
        .clips
        .iter()
        .skip(v1.clips.len() / 3)
        .take(200)
        .map(|c| c.id.as_str())
        .collect();
    let marker = &p.markers.get(p.markers.len() / 2).context("no markers")?.id;
    let cues = &p.subtitles.first().context("no subtitles")?.cues;
    let cue = &cues.get(cues.len() / 2).context("no cues")?.id;
    let last = p
        .subtitles
        .iter()
        .flat_map(|s| s.cues.iter().map(|c| c.end()))
        .max();
    let media = &v1.clip(&one).context("no clip")?.media;
    let all: Vec<&str> = (p.tracks.iter())
        .flat_map(|t| t.clips)
        .map(|c| c.id.as_str())
        .collect();
    let with = json!({
        "one": one, "sound": sound.id, "some": some, "all": all, "marker": marker, "cue": cue,
        "cut": cut, "roll": roll.id, "slip": slip.id, "gap": gap, "media": media,
        "middle": start + length / 2, "later": start + STEP, "inside": start + 5,
        "after": last.unwrap_or(0) + 20,
    });
    let mut list: Vec<(String, String, Value)> = serde_json::from_str(LIST)?;
    for (_, _, params) in &mut list {
        fill(params, &with)?;
    }
    Ok(list)
}

pub fn time(project: &Path) -> Result<()> {
    let open = Open::start(project)?;
    let edits = edits(open.live.snapshot().project().context("no project")?)?;
    println!("ms, the middle and the slowest of {ROUNDS} runs");
    print!("{:<36}", "");
    for part in ["shown", "answers", "saved", "undo", "answers", "saved"] {
        print!("{part:>9}{:>9}", "slowest");
    }
    println!();
    for (name, method, params) in edits {
        let mut times: [Vec<f64>; 6] = Default::default();
        for _ in 0..ROUNDS {
            let edit = open.apply(&method, &params)?;
            let undo = open.apply("history.undo", &json!({}))?;
            for (list, ms) in times.iter_mut().zip(edit.into_iter().chain(undo)) {
                list.push(ms);
            }
        }
        print!("{name:<36}");
        for mut list in times {
            list.sort_by(f64::total_cmp);
            print!("{:>9.1}{:>9.1}", list[ROUNDS / 2], list[ROUNDS - 1]);
        }
        println!();
    }
    open.close();
    Ok(())
}
