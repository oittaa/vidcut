use crate::bridge::Picked;
use eframe::egui::{self, RichText};
use egui_phosphor::regular::{CARET_DOWN, FLAG};
use vidcut_commands::{
    ClipRef, MediaCommand, OneOrMany, Request, SelectionSet, TimelineCommand, ViewerMode,
};
use vidcut_project::model::{ClipId, MediaId, Project, SheetId};
use vidcut_settings::shortcuts::Action;

use crate::controls::theme;
use crate::panels::timeline::paint::marker_color;
use vidcut_project::lookup::MARKER_COLORS;

enum FlagTarget {
    Media(MediaId),
    Clips(Vec<ClipId>),
}

pub(crate) struct FlagEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) viewer: ViewerMode,
    pub(crate) source_media: Option<MediaId>,
    pub(crate) selected_clips: Picked<'a, ClipId>,
}

fn flag_target(env: &FlagEnv<'_>) -> Option<FlagTarget> {
    let p = env.project?;
    if env.viewer == ViewerMode::SourceClip {
        let media = env.source_media?;
        return p.pooled(media).map(|_| FlagTarget::Media(media));
    }
    let clips: Vec<ClipId> = clips_to_flag(env).collect();
    (!clips.is_empty()).then_some(FlagTarget::Clips(clips))
}

fn clips_to_flag<'a>(env: &FlagEnv<'a>) -> impl Iterator<Item = ClipId> + 'a {
    let sheet_id = env.sheet_id;
    let selected_clips = env.selected_clips;
    env.project.into_iter().flat_map(move |p| {
        selected_clips.iter().filter(move |&id| {
            p.clip(sheet_id, id)
                .is_some_and(|c| c.media().is_some_and(|m| p.pooled(m).is_some()))
        })
    })
}

fn flag_clips_request(env: &FlagEnv<'_>, color: Option<&str>) -> Option<Request> {
    let clips: Vec<ClipRef> = clips_to_flag(env).map(ClipRef::Id).collect();
    if clips.is_empty() {
        return None;
    }
    let clips = Some(OneOrMany::Many(clips));
    Some(Request::Media(match color {
        Some(color) => MediaCommand::MediaFlagsAdd {
            media: None,
            clips,
            color: color.to_string(),
        },
        None => MediaCommand::MediaFlagsClear {
            media: None,
            clips,
            color: None,
        },
    }))
}

fn add_flag_request(env: &FlagEnv<'_>, color: &str) -> Option<Request> {
    let (media, clips) = match flag_target(env)? {
        FlagTarget::Media(m) => (Some(OneOrMany::One(m)), None),
        FlagTarget::Clips(c) => (
            None,
            Some(OneOrMany::Many(c.into_iter().map(ClipRef::Id).collect())),
        ),
    };
    Some(Request::Media(MediaCommand::MediaFlagsAdd {
        media,
        clips,
        color: color.to_string(),
    }))
}

pub(crate) fn select_by_flag_menu(
    ui: &mut egui::Ui,
    p: &Project,
    sheet_id: &SheetId,
) -> Option<Request> {
    let mut send = None;
    for c in MARKER_COLORS {
        if ui.button(theme::color_title(c)).clicked() {
            let clips: Vec<ClipRef> = (p.tracks(sheet_id).low_clips())
                .filter(|k| {
                    (k.media().and_then(|m| p.pooled(m)))
                        .is_some_and(|m| m.flags.iter().any(|f| f == c))
                })
                .map(|k| ClipRef::Id(k.id))
                .collect();
            ui.close();
            send = Some(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(clips)),
                    ..SelectionSet::default()
                },
            )));
        }
    }
    send
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn flag_tool(
        &mut self,
        env: &FlagEnv<'_>,
        bindings: &vidcut_settings::shortcuts::Bindings,
        ui: &mut egui::Ui,
    ) -> (egui::Response, Option<Request>) {
        profiling::function_scope!();
        let current = self.options.flag_color.clone();
        let tip = bindings.named("Flag", Action::AddFlag);
        let mut send = None;
        let response = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let text = RichText::new(FLAG).size(15.0).color(marker_color(&current));
                let r = ui.add(egui::Button::selectable(false, text));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Flag"));
                if r.on_hover_text(tip).clicked() {
                    send = flag_clips_request(env, Some(&current));
                }
                ui.menu_button(CARET_DOWN, |ui| {
                    let any = clips_to_flag(env).next().is_some();
                    let clear = ui.add_enabled(any, egui::Button::new("Clear All"));
                    if clear.clicked() {
                        send = flag_clips_request(env, None);
                        ui.close();
                    }
                    ui.separator();
                    for c in MARKER_COLORS {
                        if ui
                            .selectable_label(current == *c, theme::color_title(c))
                            .clicked()
                        {
                            self.options.flag_color = c.to_string();
                            super::save_options(&self.options);
                            ui.close();
                        }
                    }
                });
            })
            .response;
        (response, send)
    }

    pub(crate) fn flag_keys(&self, env: &FlagEnv<'_>, pressed: &[Action]) -> Vec<Request> {
        let mut send = Vec::new();
        if pressed.contains(&Action::AddFlag)
            && let Some(req) = add_flag_request(env, &self.options.flag_color)
        {
            send.push(req);
        }
        for (color, action) in MARKER_COLORS.iter().zip(Action::FLAGS) {
            if pressed.contains(&action)
                && let Some(req) = add_flag_request(env, color)
            {
                send.push(req);
            }
        }
        send
    }

    pub(crate) fn add_flag_menu(
        &self,
        env: &FlagEnv<'_>,
        bindings: &vidcut_settings::shortcuts::Bindings,
        ui: &mut egui::Ui,
    ) -> Option<Request> {
        let on = flag_target(env).is_some();
        let current = self.options.flag_color.clone();
        let items = std::iter::once(("Current Selected".to_string(), current, Action::AddFlag));
        let colors = (MARKER_COLORS.iter().zip(Action::FLAGS))
            .map(|(c, a)| (theme::color_title(c), c.to_string(), a));
        let mut send = None;
        for (label, color, action) in items.chain(colors) {
            let mut button = egui::Button::new(label);
            if let Some(key) = bindings.first(action) {
                button = button.shortcut_text(key);
            }
            if ui.add_enabled(on, button).clicked() {
                ui.close();
                send = add_flag_request(env, &color);
            }
        }
        send
    }

    pub(crate) fn show_flags_menu(&mut self, ui: &mut egui::Ui) {
        let o = &mut self.options;
        let before = o.hidden_flags.clone();
        if ui.button("All").clicked() {
            o.hidden_flags.clear();
        }
        for c in MARKER_COLORS {
            let mut on = !o.hidden_flags.iter().any(|h| h == c);
            if ui.checkbox(&mut on, theme::color_title(c)).clicked() {
                o.hidden_flags.retain(|h| h != c);
                if !on {
                    o.hidden_flags.push(c.to_string());
                }
                o.hidden_flags
                    .sort_by_key(|h| MARKER_COLORS.iter().position(|x| x == h));
            }
        }
        if o.hidden_flags != before {
            super::save_options(o);
        }
    }
}
