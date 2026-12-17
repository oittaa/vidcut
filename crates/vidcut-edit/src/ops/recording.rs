use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::automation::{Move, Param};
use vidcut_project::lookup::automation::Strip;
use vidcut_project::lookup::recording::{Pass, latched, written};
use vidcut_project::model::{Project, TrackOrVcaId};

pub fn record(
    p: &mut Project,
    sheet_id: &SheetId,
    moves: &[Move<TrackOrVcaId>],
    stop: i64,
    glide_ms: u32,
) -> Result<Value> {
    if moves.is_empty() {
        return Err(Error::usage("give the moves of the pass"));
    }
    if stop < 0 {
        return Err(Error::invalid(
            "the stop is before the start of the timeline",
        ));
    }
    let pass = Pass::of(p, glide_ms);
    let mut controls: Vec<(TrackOrVcaId, Param)> = Vec::new();
    for m in moves {
        if !controls.contains(&(m.track, m.param)) {
            controls.push((m.track, m.param));
        }
    }
    let mut out = Vec::new();
    for &(track, param) in &controls {
        super::automation::check_shown(p, sheet_id, track, param)?;
        let mine: Vec<&Move<TrackOrVcaId>> = (moves.iter())
            .filter(|m| m.track == track && m.param == param)
            .collect();
        let strip = Strip::of_id(p, sheet_id, track).expect("found");
        let latch = latched(p, strip, param)?;
        let (points, span) = written(strip, param, &mine, &pass, latch, stop)?;
        out.push((track, strip.id(), param, points, span));
    }
    let mut spans = Vec::new();
    for (track, shown, param, points, (from, to)) in out {
        *super::automation::points_mut_shown(p, sheet_id, track, param)? = points;
        let mut v = json!({ "track": shown, "param": param, "from": from });
        if let Some(to) = to {
            v["to"] = json!(to);
        }
        spans.push(v);
    }
    Ok(json!(spans))
}
