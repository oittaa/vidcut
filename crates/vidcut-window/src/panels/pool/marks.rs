use vidcut_commands::{
    MediaCommand, MediaMarksSet, Page, Request, TimelineCommand, TimelineRef, TimelineSet,
    ViewerMarksSet, ViewerMode, WindowCommand,
};
use vidcut_project::lookup;
use vidcut_project::model::{MediaId, Project, RenderRange, SheetId, TimelineId};
use vidcut_project::time::TimeSpec;

pub(crate) struct MarkEnv<'a> {
    pub(crate) page: Page,
    pub(crate) hover: Option<&'a crate::controls::pool_types::PoolHover>,
    pub(crate) viewer: ViewerMode,
    pub(crate) source_position: i64,
    pub(crate) source_frames: i64,
    pub(crate) source_at: Option<(MediaId, i64)>,
    pub(crate) timeline_position: i64,
    pub(crate) open_timeline_clip: bool,
    pub(crate) open_source_timeline: Option<TimelineId>,
    pub(crate) viewer_marks: bool,
    pub(crate) linked_selection: bool,
    pub(crate) ripple_across: bool,
    pub(crate) active_tab_empty: bool,
    pub(crate) render_mode: RenderRange,
    pub(crate) project: Option<&'a Project>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) clip_frames: i64,
    pub(crate) timeline_frames: i64,
    pub(crate) tape_order: &'a [MediaId],
}

pub(crate) enum MarkOut {
    None,
    Send(Box<Request>),
    Batch(Vec<Request>),
    ExportMark(bool),
    ExportClear,
}

fn send(req: Request) -> MarkOut {
    MarkOut::Send(Box::new(req))
}

fn viewer_marks_set(
    env: &MarkEnv<'_>,
    mark_in: Option<TimeSpec>,
    out: Option<TimeSpec>,
) -> Request {
    let on_clip = env.open_timeline_clip;
    let alone = on_clip && !env.linked_selection;
    let ripple = on_clip && env.ripple_across;
    Request::Window(WindowCommand::ViewerMarksSet(ViewerMarksSet {
        mark_in,
        out,
        ripple,
        alone,
        ..ViewerMarksSet::default()
    }))
}

pub(crate) fn mark_clip(env: &MarkEnv<'_>) -> MarkOut {
    if env.page == Page::Export {
        return MarkOut::None;
    }
    if let Some(crate::controls::pool_types::PoolHover::Timeline(id, f)) = env.hover {
        let auto_select = env.page == Page::Edit;
        return send(Request::Timeline(TimelineCommand::MarksClip {
            at: Some(TimeSpec::Frames(*f)),
            auto_select,
            timeline: Some(TimelineRef::Id(*id)),
        }));
    }
    if env.hover.is_none() && env.viewer == ViewerMode::SourceTape {
        return MarkOut::None;
    }
    if env.hover.is_none()
        && let Some(id) = env.open_source_timeline
    {
        let auto_select = env.page == Page::Edit;
        return send(Request::Timeline(TimelineCommand::MarksClip {
            at: Some(TimeSpec::Frames(env.source_position)),
            auto_select,
            timeline: Some(TimelineRef::Id(id)),
        }));
    }
    if env.hover.is_none() && env.viewer_marks {
        if env.source_frames > 0 {
            return send(viewer_marks_set(
                env,
                Some(TimeSpec::Frames(0)),
                Some(TimeSpec::Frames(env.source_frames)),
            ));
        }
        return MarkOut::None;
    }
    let (media, frame) = mark_target(env);
    match media {
        Some(m) => {
            if env.clip_frames > 0 {
                return send(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                    media: Some(m),
                    mark_in: Some(TimeSpec::Frames(0)),
                    out: Some(TimeSpec::Frames(env.clip_frames)),
                    ..MediaMarksSet::default()
                })));
            }
            MarkOut::None
        }
        None if env.active_tab_empty => MarkOut::None,
        None => {
            let auto_select = env.page == Page::Edit;
            let Some(p) = env.project else {
                return MarkOut::None;
            };
            if lookup::mark_clip_span(p, env.sheet_id, frame, auto_select).is_none() {
                return MarkOut::None;
            }
            let clip = Request::Timeline(TimelineCommand::MarksClip {
                at: Some(TimeSpec::Frames(frame)),
                auto_select,
                timeline: None,
            });
            if matches!(env.page, Page::Cut | Page::Edit) && env.render_mode != RenderRange::InOut {
                MarkOut::Batch(vec![
                    clip,
                    Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                        render: Some(RenderRange::InOut),
                        ..TimelineSet::default()
                    })),
                ])
            } else {
                send(clip)
            }
        }
    }
}

pub(crate) fn mark(env: &MarkEnv<'_>, is_in: bool) -> MarkOut {
    if env.page == Page::Export {
        return MarkOut::ExportMark(is_in);
    }
    if let Some(crate::controls::pool_types::PoolHover::Timeline(id, f)) = env.hover {
        if env.timeline_frames > 0 {
            let value = if is_in { *f } else { f + 1 }.clamp(0, env.timeline_frames);
            let mut set = MediaMarksSet {
                timeline: Some(TimelineRef::Id(*id)),
                ..MediaMarksSet::default()
            };
            if is_in {
                set.mark_in = Some(TimeSpec::Frames(value));
            } else {
                set.out = Some(TimeSpec::Frames(value));
            }
            return send(Request::Media(MediaCommand::MediaMarksSet(set)));
        }
        return MarkOut::None;
    }
    if env.hover.is_none() && env.viewer == ViewerMode::SourceTape {
        if env.tape_order.is_empty() {
            return MarkOut::None;
        }
        let frame = env.source_position;
        let value = TimeSpec::Frames(if is_in { frame } else { frame + 1 });
        return send(Request::Timeline(TimelineCommand::TapeMarksSet {
            mark_in: is_in.then_some(value.clone()),
            out: (!is_in).then_some(value),
            order: env.tape_order.to_vec(),
        }));
    }
    if env.hover.is_none() && env.viewer_marks {
        let frame = env.source_position;
        let value = TimeSpec::Frames(if is_in { frame } else { frame + 1 });
        return send(viewer_marks_set(
            env,
            is_in.then_some(value.clone()),
            (!is_in).then_some(value),
        ));
    }
    let (media, frame) = mark_target(env);
    let value = if is_in { frame } else { frame + 1 };
    match media {
        Some(m) => {
            let clamped = TimeSpec::Frames(value.clamp(0, env.clip_frames));
            send(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                media: Some(m),
                mark_in: is_in.then_some(clamped.clone()),
                out: (!is_in).then_some(clamped),
                ..MediaMarksSet::default()
            })))
        }
        None if env.active_tab_empty => MarkOut::None,
        None if matches!(env.page, Page::Cut | Page::Edit) => {
            let mark = TimeSpec::Frames(value);
            let marks = Request::Timeline(TimelineCommand::MarksSet {
                part: None,
                mark_in: is_in.then_some(mark.clone()),
                out: (!is_in).then_some(mark),
                duration: None,
            });
            if env.render_mode == RenderRange::InOut {
                send(marks)
            } else {
                MarkOut::Batch(vec![
                    marks,
                    Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                        render: Some(RenderRange::InOut),
                        ..TimelineSet::default()
                    })),
                ])
            }
        }
        None => {
            let mark = TimeSpec::Frames(value);
            send(Request::Timeline(TimelineCommand::MarksSet {
                part: None,
                mark_in: is_in.then_some(mark.clone()),
                out: (!is_in).then_some(mark),
                duration: None,
            }))
        }
    }
}

pub(crate) fn mark_target(env: &MarkEnv<'_>) -> (Option<MediaId>, i64) {
    match (env.hover, env.source_at) {
        (Some(crate::controls::pool_types::PoolHover::Media(m, f)), _) => (Some(*m), *f),
        (Some(crate::controls::pool_types::PoolHover::Timeline(_, f)), _) => (None, *f),
        (None, Some((m, f))) => (Some(m), f),
        (None, None) => (None, env.timeline_position),
    }
}

pub(crate) fn clear_marks(env: &MarkEnv<'_>) -> MarkOut {
    if env.page == Page::Export {
        return MarkOut::ExportClear;
    }
    match env.hover {
        Some(crate::controls::pool_types::PoolHover::Timeline(id, _)) => {
            return send(Request::Media(MediaCommand::MediaMarksClear {
                media: None,
                compound: None,
                timeline: Some(TimelineRef::Id(*id)),
                part: None,
            }));
        }
        Some(crate::controls::pool_types::PoolHover::Media(id, _)) => {
            return send(Request::Media(MediaCommand::MediaMarksClear {
                media: Some(*id),
                compound: None,
                timeline: None,
                part: None,
            }));
        }
        None => {}
    }
    if env.viewer == ViewerMode::SourceTape {
        let media = env.source_at.map(|(m, _)| m);
        return send(Request::Timeline(TimelineCommand::TapeMarksClear { media }));
    }
    if env.open_timeline_clip {
        return MarkOut::None;
    }
    if env.viewer_marks {
        return send(Request::Window(WindowCommand::ViewerMarksClear {}));
    }
    match env.source_at {
        Some((media, _)) => send(Request::Media(MediaCommand::MediaMarksClear {
            media: Some(media),
            compound: None,
            timeline: None,
            part: None,
        })),
        None if env.active_tab_empty => MarkOut::None,
        None if matches!(env.page, Page::Cut | Page::Edit) => MarkOut::ExportClear,
        None => send(Request::Timeline(TimelineCommand::MarksClear {
            part: None,
        })),
    }
}
