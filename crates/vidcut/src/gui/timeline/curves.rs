use eframe::egui::{Pos2, Rect, pos2, vec2};
use vidcut_core::model::{Clip, Project, Track, TrackKind};
use vidcut_core::request::Page;

use super::geometry::{Rows, Scale};
use crate::gui::workspace::Workspace;
use crate::live::CurveEditor;

pub const BAND: f32 = 120.0;
pub const BUTTON: f32 = 16.0;
const EDGE_ROOM: f32 = 6.0;

pub fn button(rect: Rect, x0: f32, x1: f32) -> Option<Rect> {
    let (x0, x1) = (x0.max(rect.left()), x1.min(rect.right()));
    let fits = x1 - x0 >= 3.0 * BUTTON && rect.height() >= BUTTON + 4.0;
    fits.then(|| {
        Rect::from_min_size(
            pos2(x1 - BUTTON - EDGE_ROOM, rect.bottom() - BUTTON - 2.0),
            vec2(BUTTON, BUTTON),
        )
    })
}

pub fn takes(t: &Track, c: &Clip) -> bool {
    t.kind == TrackKind::Audio && c.audio.is_some()
}

fn holder<'a>(p: &'a Project, clip: &str) -> Option<(&'a Track, &'a Clip)> {
    let (ti, ci) = p.find_clip(clip)?;
    let t = &p.tracks[ti];
    Some((t, &t.clips[ci])).filter(|(t, c)| takes(t, c))
}

impl Workspace {
    pub(crate) fn open_curves(&mut self, open: CurveEditor) -> Result<(), String> {
        if self.effects_page.page != Page::Edit {
            return Err("The Curve Editor is on the Edit page".into());
        }
        let p = self.project_shared().ok_or("Open a project first")?;
        if p.clip(&open.clip).is_none() {
            return Err(format!("no clip {}", open.clip));
        }
        if holder(&p, &open.clip).is_none() {
            return Err(format!("{} is not a sound clip", open.clip));
        }
        self.timeline.curves = Some(open);
        Ok(())
    }

    pub(super) fn toggle_curves(&mut self, clip: &str) {
        self.timeline.curves = match self.timeline.curves.take() {
            Some(open) if open.clip == clip => None,
            other => Some(CurveEditor {
                clip: clip.to_string(),
                curve: other.map(|o| o.curve).unwrap_or_default(),
            }),
        };
    }

    pub(super) fn curve_track(&self, p: &Project) -> Option<String> {
        let open = self.timeline.curves.as_ref()?;
        (self.effects_page.page == Page::Edit)
            .then(|| holder(p, &open.clip).map(|(t, _)| t.id.clone()))
            .flatten()
    }

    pub(super) fn curve_button_at(
        &self,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> Option<String> {
        if self.effects_page.page != Page::Edit {
            return None;
        }
        let row = rows.at(pos.y)?;
        let t = p.track(&row.track)?;
        t.clips
            .iter()
            .filter(|c| takes(t, c))
            .find(|c| {
                button(row.rect.rect, scale.xf(c.start), scale.xf(c.end()))
                    .is_some_and(|b| b.contains(pos))
            })
            .map(|c| c.id.clone())
    }
}
