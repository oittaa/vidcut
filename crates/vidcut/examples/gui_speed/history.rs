use std::path::Path;
use std::time::Instant;

use anyhow::{Context as _, Result};
use serde_json::json;
use vidcut_core::editor::HISTORY_CAP;

use super::edits::{Open, ROUNDS, ms, pick};

const SIZES: [usize; 4] = [1_000, 10_000, 100_000, HISTORY_CAP + 10_000];

fn megabytes(project: &Path) -> f64 {
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let wal = project.with_extension("vidcut-wal");
    (size(project) + size(&wal)) as f64 / 1e6
}

fn grow(open: &Open, edits: usize) -> Result<()> {
    let snap = open.live.snapshot();
    let clips = snap.project().context("no project")?.tracks.at(0).clips;
    let mut clips: Vec<(String, bool)> = (clips.iter())
        .filter(|c| c.compound.is_none())
        .map(|c| (c.id.clone(), c.enabled))
        .collect();
    drop(snap);
    let (mut times, started, count) = (Vec::with_capacity(edits), Instant::now(), clips.len());
    for n in 0..edits {
        let (id, on) = &mut clips[n % count];
        *on = !*on;
        times.push(ms(
            open.show("clip.set", &json!({ "clips": [id], "enabled": on }))?
        ));
    }
    times.sort_by(f64::total_cmp);
    println!(
        "  then {edits} edits, one after the other, in {:.0} s: the middle {:.1} ms, the slowest {:.1} ms",
        started.elapsed().as_secs_f64(),
        times[edits / 2],
        times[edits - 1]
    );
    Ok(())
}

pub fn time(project: &Path) -> Result<()> {
    println!(
        "Each edit switches one clip on or off. The edit and the undo are the middle of {ROUNDS} runs."
    );
    print!("{:>9}{:>9}{:>9}", "steps", "file MB", "open ms");
    for part in ["edit", "saved", "undo", "saved", "list", "to 0", "back"] {
        print!("{part:>9}");
    }
    println!();
    let first = Open::start(project)?;
    grow(&first, SIZES[0])?;
    first.close();
    for (n, &size) in SIZES.iter().enumerate() {
        let file = megabytes(project);
        let started = Instant::now();
        let open = Open::start(project)?;
        let opened = ms(started);
        let snap = open.live.snapshot();
        let v1 = snap.project().context("no project")?.tracks.at(0);
        let (one, ..) = pick(v1).context("no clip on V1 fits the edits")?;
        drop(snap);
        let mut times: [Vec<f64>; 4] = Default::default();
        for _ in 0..ROUNDS {
            let [edit, _, saved] =
                open.apply("picture.set", &json!({ "clips": [one], "zoom": 1.4 }))?;
            let [undo, _, unsaved] = open.apply("history.undo", &json!({}))?;
            for (list, ms) in times.iter_mut().zip([edit, saved, undo, unsaved]) {
                list.push(ms);
            }
        }
        let asked = Instant::now();
        let got = super::call(&*open.live, "history.get", json!({}))?;
        let listed = ms(asked);
        let count = |key: &str| got[key].as_u64().context("history.get gives no step count");
        let (undo, redo) = (count("undo_steps")?, count("redo_steps")?);
        let first = ms(open.show("history.go", &json!({ "step": 0 }))?);
        let back = ms(open.show("history.go", &json!({ "step": undo }))?);
        print!("{:>9}{file:>9.1}{opened:>9.0}", undo + redo);
        for mut list in times {
            list.sort_by(f64::total_cmp);
            print!("{:>9.1}", list[ROUNDS / 2]);
        }
        println!("{listed:>9.1}{first:>9.1}{back:>9.1}");
        if let Some(next) = SIZES.get(n + 1) {
            grow(&open, next - size)?;
        }
        open.close();
    }
    Ok(())
}
