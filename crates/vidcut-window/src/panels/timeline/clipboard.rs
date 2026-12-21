use eframe::egui;
use serde_json::json;
use vidcut_commands::{
    ClipRef, CueRef, EditCommand, EditCopy, EditCut, EditPaste, OneOrMany, Page, Request,
};
use vidcut_project::lookup;
use vidcut_project::model::SheetId;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use crate::bridge;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clipping {
    Copy,
    Cut,
    RippleCut,
}

pub(crate) struct ClipboardEnv<'a> {
    pub(crate) project: Option<&'a vidcut_project::model::Project>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) page: Page,
    pub(crate) prioritize_in_out: bool,
    pub(crate) source_focused: bool,
    pub(crate) empty_tab: bool,
    pub(crate) ranges: &'a [vidcut_commands::FrameRange],
    pub(crate) clips: &'a [vidcut_project::model::ClipId],
    pub(crate) cues: &'a [vidcut_project::model::CueId],
}

pub(crate) struct ClipboardMenuEnv<'a> {
    pub(crate) has_project: bool,
    pub(crate) page: Page,
    pub(crate) source_focused: bool,
    pub(crate) empty_tab: bool,
    pub(crate) has_selection: bool,
    pub(crate) has_source_selection: bool,
    pub(crate) in_out: bool,
    pub(crate) clipboard: usize,
    pub(crate) bindings: &'a vidcut_settings::shortcuts::Bindings,
}

pub(crate) enum ClipboardMenuAct {
    Clip(Clipping),
    Paste(bool),
}

pub(crate) fn in_out_range(
    prioritize: bool,
    page: Page,
    project: Option<&vidcut_project::model::Project>,
) -> Option<(i64, i64)> {
    if !prioritize || page != Page::Edit {
        return None;
    }
    let p = project?;
    let (a, b) = (
        p.marks(&p.open_sheet()).mark_in?,
        p.marks(&p.open_sheet()).mark_out?,
    );
    (b > a).then_some((a, b))
}

pub(crate) fn clip_selection(
    env: &ClipboardEnv<'_>,
    ctx: &egui::Context,
    how: Clipping,
) -> (Option<Request>, bool) {
    if env.source_focused {
        return (None, how == Clipping::Copy);
    }
    if env.empty_tab {
        return (None, false);
    }
    if !env.ranges.is_empty() {
        let ranges: Vec<RangeSpec> = env
            .ranges
            .iter()
            .map(|r| RangeSpec {
                start: TimeSpec::Frames(r.start),
                end: RangeEnd::At(TimeSpec::Frames(r.end)),
            })
            .collect();
        let auto_select = env.page == Page::Edit;
        if let Some(p) = env.project
            && let Ok(data) = bridge::ask().copied_ranges(p, env.sheet_id, env.ranges, auto_select)
        {
            ctx.copy_text(json!(data).to_string());
        }
        let req = match how {
            Clipping::Copy => Request::Edit(EditCommand::EditCopyRanges {
                ranges,
                timeline: None,
                auto_select,
            }),
            Clipping::Cut | Clipping::RippleCut => Request::Edit(EditCommand::EditCut(EditCut {
                ranges: Some(ranges),
                lift: how == Clipping::Cut && env.page != Page::Cut,
                across: how == Clipping::RippleCut,
                auto_select,
                ..Default::default()
            })),
        };
        return (Some(req), false);
    }
    if let Some((a, b)) = in_out_range(env.prioritize_in_out, env.page, env.project) {
        if let Some(p) = env.project
            && let Ok(data) = bridge::ask().copied_range(p, env.sheet_id, (a, b))
        {
            ctx.copy_text(json!(data).to_string());
        }
        let range = Some(RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::At(TimeSpec::Frames(b)),
        });
        let req = Request::Edit(match how {
            Clipping::Copy => EditCommand::EditCopy(EditCopy {
                range,
                auto_select: true,
                ..Default::default()
            }),
            Clipping::Cut => EditCommand::EditCut(EditCut {
                range,
                lift: true,
                auto_select: true,
                ..Default::default()
            }),
            Clipping::RippleCut => EditCommand::EditCut(EditCut {
                range,
                across: true,
                auto_select: true,
                ..Default::default()
            }),
        });
        return (Some(req), false);
    }
    if !env.clips.is_empty() {
        let clips = env.clips.to_vec();
        if let Some(p) = env.project
            && let Ok(data) = lookup::copy_clips(p, env.sheet_id, &clips)
        {
            ctx.copy_text(json!(data).to_string());
        }
        let clips = Some(OneOrMany::Many(
            clips.into_iter().map(ClipRef::Id).collect(),
        ));
        let req = Request::Edit(match how {
            Clipping::Copy => EditCommand::EditCopy(EditCopy {
                clips,
                ..Default::default()
            }),
            Clipping::Cut => EditCommand::EditCut(EditCut {
                clips,
                lift: env.page == Page::Edit,
                ..Default::default()
            }),
            Clipping::RippleCut => EditCommand::EditCut(EditCut {
                clips,
                across: true,
                ..Default::default()
            }),
        });
        return (Some(req), false);
    }
    if !env.cues.is_empty() {
        let cues = env.cues.to_vec();
        if let Some(p) = env.project
            && let Ok(data) = lookup::subtitles::copy_cues(p, env.sheet_id, &cues)
        {
            ctx.copy_text(json!(data).to_string());
        }
        let cues = Some(OneOrMany::Many(cues.into_iter().map(CueRef::Id).collect()));
        let req = Request::Edit(match how {
            Clipping::Copy => EditCommand::EditCopy(EditCopy {
                cues,
                ..Default::default()
            }),
            Clipping::Cut | Clipping::RippleCut => EditCommand::EditCut(EditCut {
                cues,
                ..Default::default()
            }),
        });
        return (Some(req), false);
    }
    (None, false)
}

pub(crate) fn paste_request(
    empty_tab: bool,
    clipboard: usize,
    page: Page,
    insert: bool,
    layering: bool,
    in_out: Option<(i64, i64)>,
) -> Option<Request> {
    if empty_tab {
        return None;
    }
    let clips = clipboard > 0;
    let mut paste = match page {
        Page::Cut => EditPaste {
            insert: clips,
            ..Default::default()
        },
        Page::Edit if insert => EditPaste {
            insert: clips,
            across: clips,
            ..Default::default()
        },
        _ => EditPaste::default(),
    };
    if clips && let Some((a, b)) = in_out {
        paste.at = Some(TimeSpec::Frames(a));
        paste.duration = Some(TimeSpec::Frames(b - a));
    }
    if page == Page::Audio && layering {
        paste.layered = true;
    }
    Some(Request::Edit(EditCommand::EditPaste(paste)))
}

pub(crate) fn clipboard_menu(
    env: &ClipboardMenuEnv<'_>,
    ui: &mut egui::Ui,
) -> Option<ClipboardMenuAct> {
    let open = env.has_project && !matches!(env.page, Page::Export | Page::Effects);
    let edit = open && env.page == Page::Edit;
    let chosen = !env.source_focused && !env.empty_tab && (env.has_selection || env.in_out);
    let copy_chosen = chosen || (env.source_focused && env.has_source_selection);
    let pasted = env.clipboard > 0;
    let items = [
        ("Cut", Action::Cut, open && chosen),
        ("Copy", Action::Copy, open && copy_chosen),
        ("Paste", Action::Paste, open && !env.empty_tab),
        ("Ripple Cut", Action::RippleCut, edit && chosen),
        (
            "Paste Insert",
            Action::PasteInsert,
            edit && pasted && !env.empty_tab,
        ),
    ];
    let mut picked = None;
    for (label, action, on) in items {
        let mut button = egui::Button::new(label);
        if let Some(key) = env.bindings.first(action) {
            button = button.shortcut_text(key);
        }
        if !ui.add_enabled(on, button).clicked() {
            continue;
        }
        picked = Some(match action {
            Action::Copy => ClipboardMenuAct::Clip(Clipping::Copy),
            Action::Cut => ClipboardMenuAct::Clip(Clipping::Cut),
            Action::RippleCut => ClipboardMenuAct::Clip(Clipping::RippleCut),
            Action::Paste => ClipboardMenuAct::Paste(false),
            _ => ClipboardMenuAct::Paste(true),
        });
    }
    picked
}
