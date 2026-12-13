use serde_json::{Value, json};

use vidcut_project::automation::{Move, Param};
use vidcut_project::error::{Error, Result};
use vidcut_project::lookup::recording::{Pass, latched, latched_vca, written, written_vca};
use vidcut_project::model::Project;

pub fn record(p: &mut Project, moves: &[Move], stop: i64, glide_ms: u32) -> Result<Value> {
    if moves.is_empty() {
        return Err(Error::usage("give the moves of the pass"));
    }
    if stop < 0 {
        return Err(Error::invalid(
            "the stop is before the start of the timeline",
        ));
    }
    let pass = Pass::of(p, glide_ms);
    let mut controls: Vec<(&str, Param)> = Vec::new();
    for m in moves {
        if !controls.contains(&(m.track.as_str(), m.param)) {
            controls.push((m.track.as_str(), m.param));
        }
    }
    let mut out = Vec::new();
    for &(track, param) in &controls {
        super::automation::check_shown(p, track, param)?;
        let mine: Vec<&Move> = (moves.iter())
            .filter(|m| m.track == track && m.param == param)
            .collect();
        let (points, span) = if let Some(v) = p.vca(track) {
            let latch = latched_vca(p, v, param)?;
            written_vca(v, param, &mine, &pass, latch, stop)?
        } else {
            let t = p.track(track).expect("found");
            let latch = latched(p, t, param)?;
            written(t, param, &mine, &pass, latch, stop)?
        };
        out.push((track, param, points, span));
    }
    let mut spans = Vec::new();
    for (track, param, points, (from, to)) in out {
        *super::automation::points_mut_shown(p, track, param)? = points;
        let mut v = json!({ "track": track, "param": param, "from": from });
        if let Some(to) = to {
            v["to"] = json!(to);
        }
        spans.push(v);
    }
    Ok(json!(spans))
}
