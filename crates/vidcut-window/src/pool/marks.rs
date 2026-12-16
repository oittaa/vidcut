use crate::workspace::Workspace;
use serde_json::json;
use vidcut_commands::Page;
use vidcut_commands::ViewerMode;
use vidcut_project::lookup;
use vidcut_project::model::SheetId;

impl Workspace {
    pub(crate) fn mark_clip(&self, sheet_id: &SheetId) {
        if self.desk.page == Page::Export {
            return;
        }
        if let Some(crate::pool::PoolHover::Timeline(id, f)) = &self.pool.hover {
            let auto_select = self.desk.page == Page::Edit;
            self.send(
                "marks.clip",
                json!({ "timeline": id, "at": f, "auto_select": auto_select }),
            );
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            return;
        }
        if self.pool.hover.is_none()
            && let Some(t) = self.snap.open_source_timeline()
        {
            let auto_select = self.desk.page == Page::Edit;
            self.send(
                "marks.clip",
                json!({
                    "timeline": t.id,
                    "at": self.snap.source.position,
                    "auto_select": auto_select,
                }),
            );
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frames = self.snap.source.frames;
            if frames > 0 {
                self.set_viewer_marks(json!({ "in": 0, "out": frames }));
            }
            return;
        }
        let (media, frame) = self.mark_target();
        match media {
            Some(m) => {
                let frames = self.clip_frames(&m);
                if frames > 0 {
                    self.send(
                        "media.marks.set",
                        json!({ "media": m, "in": 0, "out": frames }),
                    );
                }
            }
            None if self.active_tab_empty() => {}
            None => {
                let auto_select = self.desk.page == Page::Edit;
                let Some(p) = self.project() else { return };
                if lookup::mark_clip_span(p, sheet_id, frame, auto_select).is_none() {
                    return;
                }
                let params = json!({ "at": frame, "auto_select": auto_select });
                if matches!(self.desk.page, Page::Cut | Page::Edit)
                    && self.render_mode() != vidcut_project::model::RenderRange::InOut
                {
                    let commands = json!([
                        { "method": "marks.clip", "params": params },
                        { "method": "timeline.set", "params": { "render": vidcut_project::model::RenderRange::InOut } },
                    ]);
                    self.send("apply", json!({ "commands": commands }));
                } else {
                    self.send("marks.clip", params);
                }
            }
        }
    }

    pub(crate) fn mark(&self, is_in: bool) {
        if self.desk.page == Page::Export {
            self.export_mark(is_in);
            return;
        }
        if let Some(crate::pool::PoolHover::Timeline(id, f)) = &self.pool.hover {
            let frames = self.timeline_frames(id);
            if frames > 0 {
                let key = if is_in { "in" } else { "out" };
                let value = if is_in { *f } else { f + 1 };
                self.send(
                    "media.marks.set",
                    json!({ "timeline": id, key: value.clamp(0, frames) }),
                );
            }
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            let order = self.tape_order();
            if order.is_empty() {
                return;
            }
            let frame = self.snap.source.position;
            let value = if is_in { frame } else { frame + 1 };
            let key = if is_in { "in" } else { "out" };
            self.send("tape.marks.set", json!({ key: value, "order": order }));
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frame = self.snap.source.position;
            let (key, value) = if is_in {
                ("in", frame)
            } else {
                ("out", frame + 1)
            };
            self.set_viewer_marks(json!({ key: value }));
            return;
        }
        let (media, frame) = self.mark_target();
        let key = if is_in { "in" } else { "out" };
        let value = if is_in { frame } else { frame + 1 };
        match media {
            Some(m) => {
                let frames = self.clip_frames(&m);
                self.send(
                    "media.marks.set",
                    json!({ "media": m, key: value.clamp(0, frames) }),
                );
            }
            None if self.active_tab_empty() => {}
            None if matches!(self.desk.page, Page::Cut | Page::Edit) => {
                self.mark_in_out(key, value)
            }
            None => self.send("marks.set", json!({ key: value })),
        }
    }

    pub(crate) fn mark_target(&self) -> (Option<String>, i64) {
        match (&self.pool.hover, self.snap.source_at()) {
            (Some(crate::pool::PoolHover::Media(m, f)), _) => (Some(m.clone()), *f),
            (Some(crate::pool::PoolHover::Timeline(_, f)), _) => (None, *f),
            (None, Some((m, f))) => (Some(m.to_string()), f),
            (None, None) => (None, self.snap.timeline.position),
        }
    }

    pub(crate) fn clear_marks(&self, sheet_id: &SheetId) {
        if self.desk.page == Page::Export {
            self.export_clear_marks(sheet_id);
            return;
        }
        match &self.pool.hover {
            Some(crate::pool::PoolHover::Timeline(id, _)) => {
                self.send("media.marks.clear", json!({ "timeline": id }));
                return;
            }
            Some(crate::pool::PoolHover::Media(id, _)) => {
                self.send("media.marks.clear", json!({ "media": id }));
                return;
            }
            None => {}
        }
        if self.snap.viewer == ViewerMode::SourceTape {
            let media = self.snap.source_at().map(|(m, _)| m.to_string());
            self.send("tape.marks.clear", json!({ "media": media }));
            return;
        }
        if self.snap.open_timeline_clip().is_some() {
            return;
        }
        if self.snap.viewer_marks().is_some() {
            self.send("viewer.marks.clear", json!({}));
            return;
        }
        match self.snap.source_at() {
            Some((media, _)) => self.send("media.marks.clear", json!({ "media": media })),
            None if self.active_tab_empty() => {}
            None if matches!(self.desk.page, Page::Cut | Page::Edit) => {
                self.export_clear_marks(sheet_id)
            }
            None => self.send("marks.clear", json!({})),
        }
    }
}
