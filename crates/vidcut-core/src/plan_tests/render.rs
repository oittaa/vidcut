use serde_json::json;

use crate::test_support::{self, Fixture};
use vidcut_project::model::*;

use vidcut_plan::render::*;

mod audio;
mod video;

pub(super) fn fixture() -> Fixture {
    Fixture::new(&[(10.0, true), (4.0, true), (8.0, false)])
}

pub(super) fn req(f: &mut Fixture, method: &str, params: serde_json::Value) {
    f.ok(json!({"method": method, "params": params}));
}

pub(super) fn dissolve(
    f: &Fixture,
    from: Option<ClipId>,
    to: Option<ClipId>,
    before: i64,
    after: i64,
) -> Project {
    let mut p = f.editor.project().clone();
    let id = p.alloc_transition_id();
    let sheet = p.open_sheet();
    test_support::track_mut(&mut p, &sheet, "V1")
        .unwrap()
        .transitions
        .push(vidcut_project::model::Transition {
            id,
            from,
            to,
            before,
            after,
            otio: json!({"OTIO_SCHEMA": "Transition.1", "transition_type": "SMPTE_Dissolve"})
                .into(),
        });
    p
}

pub(super) fn cross_fade(
    f: &Fixture,
    from: Option<ClipId>,
    to: Option<ClipId>,
    before: i64,
    after: i64,
) -> Project {
    let mut p = f.editor.project().clone();
    let id = p.alloc_transition_id();
    let sheet = p.open_sheet();
    test_support::track_mut(&mut p, &sheet, "A1")
        .unwrap()
        .transitions
        .push(vidcut_project::model::Transition {
            id,
            from,
            to,
            before,
            after,
            otio: json!({
                "OTIO_SCHEMA": "Transition.1",
                "transition_type": "Custom_Transition",
                "metadata": {"Resolve_OTIO": {"Effects": {"Type": 41}}}
            })
            .into(),
        });
    p
}

pub(super) fn heard(plan: &RenderPlan) -> Vec<Vec<String>> {
    plan.audio
        .iter()
        .map(|lane| {
            lane.iter()
                .map(|p| match p {
                    AudioPiece::Source {
                        source_sample,
                        samples,
                        fade,
                        ..
                    } => {
                        let name = p.file().map_or("mix".to_string(), |f| f.media.to_string());
                        match fade {
                            None => format!("{name}@{source_sample}+{samples}"),
                            Some(f) => format!(
                                "{name}@{source_sample}+{samples} {} {:?} at {}/{}",
                                if f.falling { "falling" } else { "rising" },
                                f.curve,
                                f.at,
                                f.of
                            ),
                        }
                    }
                    AudioPiece::Silence { samples } => format!("silence+{samples}"),
                })
                .collect()
        })
        .collect()
}

pub(super) fn audio_pieces(f: &Fixture) -> Vec<AudioPiece> {
    flatten(f.editor.project(), &f.sheet(), 0, 100)
        .unwrap()
        .audio[0]
        .clone()
}

pub(super) fn shown(plan: &RenderPlan) -> Vec<String> {
    fn one(p: &VideoPiece) -> String {
        match p {
            VideoPiece::Source {
                media,
                source_frame,
                frames,
                ..
            } => format!(
                "{}@{source_frame}+{frames}",
                media.map(|m| m.to_string()).unwrap_or_default()
            ),
            VideoPiece::Black { frames, .. } => format!("black+{frames}"),
            VideoPiece::Generated { frames, .. } => format!("generated+{frames}"),
            VideoPiece::Adjustment { frames, .. } => format!("adjustment+{frames}"),
            VideoPiece::Flat { frames, .. } => format!("flat+{frames}"),
            VideoPiece::Mix { under, over } => {
                let over: Vec<String> = over
                    .iter()
                    .map(|o| match o.ramp {
                        Some(r) => {
                            let fall = if r.falling { " falling" } else { "" };
                            format!("{} at {}/{}{fall}", one(&o.piece), r.at, r.of)
                        }
                        None => one(&o.piece),
                    })
                    .collect();
                format!("{} over {}", over.join(", "), one(under))
            }
        }
    }
    plan.video.iter().map(one).collect()
}
