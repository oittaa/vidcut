use std::path::Path;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use vidcut_commands::Envelope;
use vidcut_core::store::FileId;
use vidcut_core::{Editor, Store};
use vidcut_engine::env::AvEnv;
use vidcut_project::model::{Clip, TrackView};

const ROUNDS: usize = 9;
const STEP: i64 = 12;

struct Open {
    store: Store,
    editor: Editor,
    env: AvEnv,
    id: Option<FileId>,
    version: Option<i64>,
}

impl Open {
    fn apply(&mut self, method: &str, params: &Value) -> Result<[f64; 2]> {
        let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
        let start = Instant::now();
        let mut edited = 0.0;
        let out = self.store.mutate_live(
            &mut self.id,
            &mut self.version,
            &mut self.editor,
            1,
            |editor| {
                let done = editor.apply(Envelope::new(request), &self.env, Some(0));
                edited = start.elapsed().as_secs_f64() * 1000.0;
                done
            },
        );
        let whole = start.elapsed().as_secs_f64() * 1000.0;
        let wrong = |e: vidcut_project::Error| anyhow!("{method}: {}", e.message);
        let out = out.map_err(wrong)?;
        out.result.map_err(wrong)?;
        out.saved.context("nothing was saved")?.map_err(wrong)?;
        Ok([edited, whole - edited])
    }
}

pub fn time(project: &Path) -> Result<()> {
    let wrong = |e: vidcut_project::Error| anyhow!(e.message);
    let store = Store::open(project).map_err(wrong)?;
    let (mut id, mut version) = (None, None);
    let editor = store.load_live(&mut id, &mut version).map_err(wrong)?;
    let tracks = editor.project().tracks.iter();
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
    let (one, start, length) =
        cut(editor.project().tracks.at(0)).context("no clip on V1 fits the edits")?;
    let mut open = Open {
        store,
        editor,
        env: AvEnv::for_project(project),
        id,
        version,
    };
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
    for part in ["edit", "saving", "undo", "saving"] {
        print!("{part:>9}{:>9}", "slowest");
    }
    println!();
    for (name, method, params) in edits {
        let mut times: [Vec<f64>; 4] = Default::default();
        for _ in 0..ROUNDS {
            let [edit, saving] = open.apply(method, &params)?;
            let [undo, back] = open.apply("history.undo", &json!({}))?;
            for (list, ms) in times.iter_mut().zip([edit, saving, undo, back]) {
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
    Ok(())
}
