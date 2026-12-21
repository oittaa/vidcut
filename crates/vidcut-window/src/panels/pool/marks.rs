use crate::frame::workspace::Workspace;
use vidcut_commands::{
    MediaCommand, MediaMarksSet, Page, Request, TimelineCommand, TimelineRef, TimelineSet,
    ViewerMarksSet, ViewerMode, WindowCommand,
};
use vidcut_project::lookup;
use vidcut_project::model::{MediaId, RenderRange, SheetId};
use vidcut_project::time::TimeSpec;

impl Workspace {
    fn send_viewer_marks_set(&self, mark_in: Option<TimeSpec>, out: Option<TimeSpec>) {
        let on_clip = self.snap.open_timeline_clip().is_some();
        let alone = on_clip && !self.linked_selection();
        let across = matches!(
            self.trim_ripple(),
            crate::panels::timeline::edits::Ripple::Across
        );
        let ripple = on_clip && across;
        self.send_request(Request::Window(WindowCommand::ViewerMarksSet(
            ViewerMarksSet {
                mark_in,
                out,
                ripple,
                alone,
                ..ViewerMarksSet::default()
            },
        )));
    }

    pub(crate) fn mark_clip(&self, sheet_id: &SheetId) {
        if self.desk.page == Page::Export {
            return;
        }
        if let Some(crate::panels::pool::PoolHover::Timeline(id, f)) = &self.pool.hover {
            let auto_select = self.desk.page == Page::Edit;
            self.send_request(Request::Timeline(TimelineCommand::MarksClip {
                at: Some(TimeSpec::Frames(*f)),
                auto_select,
                timeline: Some(TimelineRef::Id(*id)),
            }));
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            return;
        }
        if self.pool.hover.is_none()
            && let Some(t) = self.snap.open_source_timeline()
        {
            let auto_select = self.desk.page == Page::Edit;
            self.send_request(Request::Timeline(TimelineCommand::MarksClip {
                at: Some(TimeSpec::Frames(self.snap.source.position)),
                auto_select,
                timeline: Some(TimelineRef::Id(t.id)),
            }));
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frames = self.snap.source.frames;
            if frames > 0 {
                self.send_viewer_marks_set(
                    Some(TimeSpec::Frames(0)),
                    Some(TimeSpec::Frames(frames)),
                );
            }
            return;
        }
        let (media, frame) = self.mark_target();
        match media {
            Some(m) => {
                let frames = self.clip_frames(m);
                if frames > 0 {
                    self.send_request(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                        media: Some(m),
                        mark_in: Some(TimeSpec::Frames(0)),
                        out: Some(TimeSpec::Frames(frames)),
                        ..MediaMarksSet::default()
                    })));
                }
            }
            None if self.active_tab_empty() => {}
            None => {
                let auto_select = self.desk.page == Page::Edit;
                let Some(p) = self.project() else { return };
                if lookup::mark_clip_span(p, sheet_id, frame, auto_select).is_none() {
                    return;
                }
                let clip = Request::Timeline(TimelineCommand::MarksClip {
                    at: Some(TimeSpec::Frames(frame)),
                    auto_select,
                    timeline: None,
                });
                if matches!(self.desk.page, Page::Cut | Page::Edit)
                    && self.render_mode() != RenderRange::InOut
                {
                    self.send_requests(
                        vec![
                            clip,
                            Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                                render: Some(RenderRange::InOut),
                                ..TimelineSet::default()
                            })),
                        ],
                        None,
                    );
                } else {
                    self.send_request(clip);
                }
            }
        }
    }

    pub(crate) fn mark(&self, is_in: bool) {
        if self.desk.page == Page::Export {
            self.export_mark(is_in);
            return;
        }
        if let Some(crate::panels::pool::PoolHover::Timeline(id, f)) = &self.pool.hover {
            let frames = self.timeline_frames(*id);
            if frames > 0 {
                let value = if is_in { *f } else { f + 1 }.clamp(0, frames);
                let mut set = MediaMarksSet {
                    timeline: Some(TimelineRef::Id(*id)),
                    ..MediaMarksSet::default()
                };
                if is_in {
                    set.mark_in = Some(TimeSpec::Frames(value));
                } else {
                    set.out = Some(TimeSpec::Frames(value));
                }
                self.send_request(Request::Media(MediaCommand::MediaMarksSet(set)));
            }
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            let order = self.tape_order();
            if order.is_empty() {
                return;
            }
            let frame = self.snap.source.position;
            let value = TimeSpec::Frames(if is_in { frame } else { frame + 1 });
            self.send_request(Request::Timeline(TimelineCommand::TapeMarksSet {
                mark_in: is_in.then_some(value.clone()),
                out: (!is_in).then_some(value),
                order,
            }));
            return;
        }
        if self.pool.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frame = self.snap.source.position;
            let value = TimeSpec::Frames(if is_in { frame } else { frame + 1 });
            self.send_viewer_marks_set(is_in.then_some(value.clone()), (!is_in).then_some(value));
            return;
        }
        let (media, frame) = self.mark_target();
        let value = if is_in { frame } else { frame + 1 };
        match media {
            Some(m) => {
                let frames = self.clip_frames(m);
                let clamped = TimeSpec::Frames(value.clamp(0, frames));
                self.send_request(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                    media: Some(m),
                    mark_in: is_in.then_some(clamped.clone()),
                    out: (!is_in).then_some(clamped),
                    ..MediaMarksSet::default()
                })));
            }
            None if self.active_tab_empty() => {}
            None if matches!(self.desk.page, Page::Cut | Page::Edit) => {
                let mark = TimeSpec::Frames(value);
                let marks = Request::Timeline(TimelineCommand::MarksSet {
                    part: None,
                    mark_in: is_in.then_some(mark.clone()),
                    out: (!is_in).then_some(mark),
                    duration: None,
                });
                if self.render_mode() == RenderRange::InOut {
                    self.send_request(marks);
                } else {
                    self.send_requests(
                        vec![
                            marks,
                            Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                                render: Some(RenderRange::InOut),
                                ..TimelineSet::default()
                            })),
                        ],
                        None,
                    );
                }
            }
            None => {
                let mark = TimeSpec::Frames(value);
                self.send_request(Request::Timeline(TimelineCommand::MarksSet {
                    part: None,
                    mark_in: is_in.then_some(mark.clone()),
                    out: (!is_in).then_some(mark),
                    duration: None,
                }));
            }
        }
    }

    pub(crate) fn mark_target(&self) -> (Option<MediaId>, i64) {
        match (&self.pool.hover, self.snap.source_at()) {
            (Some(crate::panels::pool::PoolHover::Media(m, f)), _) => (Some(*m), *f),
            (Some(crate::panels::pool::PoolHover::Timeline(_, f)), _) => (None, *f),
            (None, Some((m, f))) => (Some(m), f),
            (None, None) => (None, self.snap.timeline.position),
        }
    }

    pub(crate) fn clear_marks(&self, sheet_id: &SheetId) {
        if self.desk.page == Page::Export {
            self.export_clear_marks(sheet_id);
            return;
        }
        match &self.pool.hover {
            Some(crate::panels::pool::PoolHover::Timeline(id, _)) => {
                self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                    media: None,
                    compound: None,
                    timeline: Some(TimelineRef::Id(*id)),
                    part: None,
                }));
                return;
            }
            Some(crate::panels::pool::PoolHover::Media(id, _)) => {
                self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                    media: Some(*id),
                    compound: None,
                    timeline: None,
                    part: None,
                }));
                return;
            }
            None => {}
        }
        if self.snap.viewer == ViewerMode::SourceTape {
            let media = self.snap.source_at().map(|(m, _)| m);
            self.send_request(Request::Timeline(TimelineCommand::TapeMarksClear { media }));
            return;
        }
        if self.snap.open_timeline_clip().is_some() {
            return;
        }
        if self.snap.viewer_marks().is_some() {
            self.send_request(Request::Window(WindowCommand::ViewerMarksClear {}));
            return;
        }
        match self.snap.source_at() {
            Some((media, _)) => {
                self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                    media: Some(media),
                    compound: None,
                    timeline: None,
                    part: None,
                }));
            }
            None if self.active_tab_empty() => {}
            None if matches!(self.desk.page, Page::Cut | Page::Edit) => {
                self.export_clear_marks(sheet_id)
            }
            None => {
                self.send_request(Request::Timeline(TimelineCommand::MarksClear {
                    part: None,
                }));
            }
        }
    }
}
