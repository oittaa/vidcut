use std::collections::HashSet;
use vidcut_project::model::SheetId;

use serde::Serialize;

use super::transition;
use vidcut_base::error::{Error, Result};
use vidcut_project::lookup::{linked, locate};
use vidcut_project::model::{
    Clip, ClipId, Project, SoundFade, Timed, TransitionId, USUAL_X_LEVEL, USUAL_X_POINT,
};
use vidcut_project::sound_sets::{BatchCrossFade, BatchFade, CrossFadeKind, FadeEnd};

pub(crate) fn to_playhead(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    fade: FadeEnd,
    at: i64,
) -> Result<Vec<ClipId>> {
    let mut done = Vec::new();
    for id in linked::sounds(p, sheet_id, ids) {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        if !(c.start < at && at < c.end()) {
            continue;
        }
        let frames = match fade {
            FadeEnd::In => at - c.start,
            FadeEnd::Out => c.end() - at,
        } as f64;
        let duration = c.duration;
        let Some(a) = c.audio.as_mut() else {
            continue;
        };
        let end = match fade {
            FadeEnd::In => &mut a.fade_in,
            FadeEnd::Out => &mut a.fade_out,
        };
        *end = Some(match *end {
            Some(f) => SoundFade { frames, ..f },
            None => SoundFade::linear(frames),
        });
        vidcut_project::fades::fitted(id, a, duration)?;
        done.push(id);
    }
    if done.is_empty() {
        return Err(Error::invalid(
            "no sound clip of these clips is under that time",
        ));
    }
    Ok(done)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Batched {
    pub faded: Vec<ClipId>,
    pub cross_faded: Vec<TransitionId>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    pub clip: ClipId,
    pub fade: FadeEnd,
    pub why: &'static str,
}

fn checked(f: Option<BatchFade>) -> Result<Option<SoundFade>> {
    let Some(f) = f else {
        return Ok(None);
    };
    if f.frames < 1 {
        return Err(Error::invalid(format!(
            "a fade of {} frames is less than 1",
            f.frames
        )));
    }
    let fade = SoundFade {
        frames: f.frames as f64,
        x_level: f.x_level.unwrap_or(USUAL_X_LEVEL),
        x_point: f.x_point.unwrap_or(USUAL_X_POINT),
    };
    match vidcut_project::fades::problem(&fade) {
        Some(why) => Err(Error::invalid(why)),
        None => Ok(Some(fade)),
    }
}

pub fn batch(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    fade_in: Option<BatchFade>,
    fade_out: Option<BatchFade>,
    cross: Option<BatchCrossFade>,
) -> Result<Batched> {
    let made = [checked(fade_in)?, checked(fade_out)?];
    let overwrite = [fade_in, fade_out].map(|f| f.is_some_and(|f| f.overwrite));
    if let Some(x) = cross.filter(|x| x.frames < 1) {
        return Err(Error::invalid(format!(
            "a cross fade of {} frames is less than 1",
            x.frames
        )));
    }
    let heard = linked::sounds(p, sheet_id, ids);
    for &id in &heard {
        locate(p, sheet_id, id)?;
    }
    let mut out = Batched::default();
    let mut replaced = transition::Replaced::default();
    let mut joined: HashSet<(ClipId, FadeEnd)> = HashSet::new();
    if let Some(x) = cross {
        let heard: HashSet<ClipId> = heard.iter().copied().collect();
        let hears = |w: &[Timed<&Clip>; 2]| w.iter().all(|c| heard.contains(&c.id));
        let edits: Vec<(usize, i64, ClipId, ClipId)> = p
            .tracks(sheet_id)
            .iter()
            .enumerate()
            .flat_map(|(ti, t)| {
                t.clips
                    .pairs()
                    .filter(|w| w[0].end() == w[1].start)
                    .filter(hears)
                    .map(move |w| (ti, w[1].start, w[0].id, w[1].id))
            })
            .collect();
        for (ti, e, from, to) in edits {
            joined.insert((from, FadeEnd::Out));
            joined.insert((to, FadeEnd::In));
            let why = if transition::has_transition(p, sheet_id, ti, e, &replaced) && !x.overwrite {
                Some("the edit has a transition")
            } else {
                let gain = x.kind == CrossFadeKind::EqualGain;
                match transition::batch_cross_fade(
                    p,
                    sheet_id,
                    ti,
                    e,
                    x.frames,
                    gain,
                    &mut replaced,
                ) {
                    Some(m) => {
                        out.cross_faded.push(m.id);
                        None
                    }
                    None => Some("the clips have too few frames past the edit"),
                }
            };
            if let Some(why) = why {
                out.skipped.push(Skipped {
                    clip: from,
                    fade: FadeEnd::Out,
                    why,
                });
            }
        }
    }
    replaced.clear(p, sheet_id);
    for &id in &heard {
        for (k, end) in [FadeEnd::In, FadeEnd::Out].into_iter().enumerate() {
            let Some(fade) = made[k] else {
                continue;
            };
            if joined.contains(&(id, end)) {
                continue;
            }
            let (ti, ci) = locate(p, sheet_id, id)?;
            let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
            let duration = c.duration;
            let Some(a) = c.audio.as_mut() else {
                continue;
            };
            let mut next = a.clone();
            let slot = match end {
                FadeEnd::In => &mut next.fade_in,
                FadeEnd::Out => &mut next.fade_out,
            };
            let why = if slot.is_some() && !overwrite[k] {
                Some("the clip has a fade there")
            } else {
                *slot = Some(fade);
                (!next.fades_fit(duration)).then_some("the fades are longer than the clip")
            };
            match why {
                Some(why) => out.skipped.push(Skipped {
                    clip: id,
                    fade: end,
                    why,
                }),
                None => {
                    *a = next;
                    if out.faded.last() != Some(&id) {
                        out.faded.push(id);
                    }
                }
            }
        }
    }
    Ok(out)
}
