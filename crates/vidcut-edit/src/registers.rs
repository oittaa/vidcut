use vidcut_base::error::{Error, Result};
use vidcut_commands::{ClipAttribute, PasteKeyTiming, RegisterScope};
use vidcut_project::model::{ClipId, Project, SheetId, TrackClip, TrackSlot};

use crate::ops;

pub use vidcut_commands::registers::*;

#[allow(clippy::too_many_arguments)]
pub fn capture(
    p: &Project,
    sheet_id: &SheetId,
    clip_id: ClipId,
    name: Option<String>,
    attributes: Option<Vec<ClipAttribute>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
    scope: RegisterScope,
    saved_at: Option<i64>,
) -> Result<Register> {
    let (ti, ci) = p
        .find_clip(sheet_id, clip_id)
        .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
    let mut clips = Vec::new();
    let push_one =
        |clips: &mut Vec<TrackClip>, track: TrackSlot, clip: vidcut_project::model::Timed| {
            clips.push(TrackClip {
                track,
                clip,
                automation: vidcut_project::automation::Automation::default(),
            });
        };
    push_one(
        &mut clips,
        TrackSlot::of(p.tracks(sheet_id).at(ti)),
        p.tracks(sheet_id).at(ti).clips.at(ci).cloned(),
    );
    for tied in p.tied(sheet_id, clip_id) {
        if let Some((tti, tci)) = p.find_clip(sheet_id, tied) {
            push_one(
                &mut clips,
                TrackSlot::of(p.tracks(sheet_id).at(tti)),
                p.tracks(sheet_id).at(tti).clips.at(tci).cloned(),
            );
        }
    }
    let color = p.clip_color(&clips[0].clip).map(str::to_owned);
    clips[0].clip.color = color;
    let flags = clips
        .iter()
        .find_map(|tc| p.clip_media(&tc.clip).map(|m| m.flags.clone()))
        .unwrap_or_default();
    let label = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            p.clip_name(&clips[0].clip)
                .unwrap_or_else(|| clip_id.to_string())
        });
    let raw_clips: Vec<vidcut_project::model::Timed> =
        clips.iter().map(|tc| tc.clip.clone()).collect();
    let chosen = match attributes {
        Some(list) => list,
        None => {
            let mut list = ops::attributes::picked_at_open(p, &raw_clips);
            if raw_clips
                .first()
                .is_some_and(|c| c.takes_speed() && c.constant_speed() != Some(1.0))
                && !list.contains(&ClipAttribute::Speed)
            {
                list.push(ClipAttribute::Speed);
            }
            list
        }
    };
    if chosen.is_empty() {
        return Err(Error::usage("no attributes selected to save in register"));
    }
    if chosen.iter().any(|a| {
        matches!(
            a,
            ClipAttribute::VoiceIsolation | ClipAttribute::DialogueLeveler
        )
    }) {
        return Err(Error::usage(
            "voice_isolation and dialogue_leveler go only to clip.remove_attributes",
        ));
    }
    for tc in &mut clips {
        let rates = vidcut_project::pace::FileClock::of(p, &tc.clip).rates;
        if let Some(pic) = tc.clip.picture.as_mut() {
            if let Some(g) = &mut pic.grade {
                g.unshared();
                if scope == RegisterScope::Global {
                    g.visit_nodes_mut(&mut |d| {
                        if let vidcut_project::model::GradeTool::Matte(m) = &mut d.tool {
                            m.media = None;
                            d.label.clear();
                        }
                    });
                }
            }
            pic.rate = rates.map(|[_, file]| file);
        }
        if tc.clip.media().is_some() {
            tc.clip.source = vidcut_project::model::ClipSource::Offline;
        }
    }
    Ok(Register {
        name: label,
        clips,
        fps: p.fps(),
        attributes: chosen,
        keyframes,
        ripple,
        flags,
        saved_at,
    })
}
