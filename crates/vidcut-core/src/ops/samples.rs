use std::collections::BTreeMap;

use super::{linked, locate};
use crate::error::{Error, Result};
use crate::model::{Project, SampleRun};
use crate::shared::Shared;

fn runs_of(edits: BTreeMap<(u16, i64), f32>) -> Vec<SampleRun> {
    let mut runs: Vec<SampleRun> = Vec::new();
    for ((channel, at), value) in edits {
        match runs.last_mut() {
            Some(r) if r.channel == channel && r.at + r.values.len() as i64 == at => {
                r.values.push(value);
            }
            _ => runs.push(SampleRun {
                channel,
                at,
                values: vec![value],
            }),
        }
    }
    runs
}

pub fn set(p: &mut Project, id: &str, channel: u16, at: i64, values: &[f32]) -> Result<()> {
    if values.is_empty() {
        return Err(Error::usage("give at least one value"));
    }
    if at < 0 {
        return Err(Error::invalid("`at` must be 0 or more"));
    }
    if let Some(v) = values.iter().find(|v| !(-1.0..=1.0).contains(*v)) {
        return Err(Error::invalid(format!("{v} is outside -1 to 1")));
    }
    let id = linked::sounds(p, &[id.to_string()])
        .into_iter()
        .next()
        .unwrap_or_else(|| id.to_string());
    let (ti, ci) = locate(p, &id)?;
    let channels = p.tracks[ti].format.channels();
    if usize::from(channel) >= channels {
        return Err(Error::invalid(format!(
            "track {} has {channels} channels, from 0",
            p.tracks[ti].id
        )));
    }
    let Some(a) = p.tracks[ti].clips[ci].audio.as_mut() else {
        return Err(Error::invalid(format!("clip {id} has no sound")));
    };
    let mut edits: BTreeMap<(u16, i64), f32> = (a.samples.iter())
        .flat_map(|runs| runs.iter())
        .flat_map(|r| {
            (r.values.iter().enumerate()).map(|(i, v)| ((r.channel, r.at + i as i64), *v))
        })
        .collect();
    for (i, v) in values.iter().enumerate() {
        edits.insert((channel, at + i as i64), *v);
    }
    a.samples = Some(Shared::new(runs_of(edits)));
    Ok(())
}

pub fn reset(p: &mut Project, ids: &[String]) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for id in linked::sounds(p, ids) {
        let (ti, ci) = locate(p, &id)?;
        let a = p.tracks[ti].clips[ci].audio.as_mut();
        if let Some(a) = a.filter(|a| a.samples.is_some()) {
            a.samples = None;
            done.push(id);
        }
    }
    if done.is_empty() {
        return Err(Error::invalid("no clip of these has edited samples"));
    }
    Ok(done)
}
