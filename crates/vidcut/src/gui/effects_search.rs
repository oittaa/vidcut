use eframe::egui;
use serde_json::json;
use vidcut_core::model::{EffectType, PluginFormat};
use vidcut_core::plugins::PluginInfo;
use vidcut_core::request::Page;

use super::dialog;
use super::effect_browser::GROUPS;
use super::workspace::Workspace;

#[derive(Clone)]
enum SearchHit {
    Video(String, EffectType),
    Audio(String, PluginFormat, String),
}

impl SearchHit {
    fn label(&self) -> &str {
        match self {
            Self::Video(label, _) | Self::Audio(label, _, _) => label,
        }
    }
}

#[derive(Default)]
pub(super) struct EffectsSearch {
    open: bool,
    text: String,
    at: usize,
    focus: bool,
}

fn found(text: &str, video: bool, plugins: &[PluginInfo]) -> Vec<SearchHit> {
    let text = text.trim().to_lowercase();
    let mut hits: Vec<(bool, SearchHit)> = Vec::new();
    if video {
        for (group, cards) in GROUPS {
            for (label, kind) in cards {
                let name = label.to_lowercase();
                if name.contains(&text) || group.to_lowercase().contains(&text) {
                    hits.push((
                        !name.starts_with(&text),
                        SearchHit::Video((*label).to_string(), *kind),
                    ));
                }
            }
        }
    }
    for info in plugins {
        let name = info.name.to_lowercase();
        let cat = info.category.to_lowercase();
        let fmt = info.format.label().to_lowercase();
        if name.contains(&text) || cat.contains(&text) || fmt.contains(&text) {
            hits.push((
                !name.starts_with(&text),
                SearchHit::Audio(
                    format!("{} ({})", info.name, info.format.label()),
                    info.format,
                    info.id.clone(),
                ),
            ));
        }
    }
    hits.sort_by_key(|(later, _)| *later);
    hits.into_iter().map(|(_, hit)| hit).collect()
}

impl Workspace {
    pub(super) fn open_effects_search(&mut self) {
        let s = &mut self.effects_search;
        s.open = true;
        s.focus = true;
        s.at = 0;
    }

    pub(super) fn close_effects_search(&mut self) {
        self.effects_search.open = false;
    }

    pub(super) fn effects_search_open(&self) -> bool {
        self.effects_search.open
    }

    fn effects_search_clips(&self) -> Vec<String> {
        let under = || {
            let p = self.project()?;
            vidcut_core::ops::gallery::color_clip(p, self.snap.timeline.position)
        };
        match self.effects_page.page {
            Page::Color => self.color_clip().into_iter().collect(),
            _ if self.snap.selection.clips.is_empty() => under().into_iter().collect(),
            _ => self.pictured_selection(),
        }
    }

    pub(super) fn effects_search_window(&mut self, ctx: &egui::Context) {
        if !self.effects_search.open {
            return;
        }
        let clips = self.effects_search_clips();
        let audio_clips = self.audio_selection();
        let plugins = if audio_clips.is_empty() {
            Vec::new()
        } else {
            self.plugins_ui.enabled_plugins()
        };
        let s = &mut self.effects_search;
        let mut open = true;
        let mut add: Option<SearchHit> = None;
        let mut changed = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let (up, down, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });
        dialog::window(ctx, "Effects Search", &mut open, |ui| {
            dialog::form(ui, "effects-search-form", |ui| {
                dialog::row(ui, "Find", |ui| {
                    let output = egui::TextEdit::singleline(&mut s.text)
                        .desired_width(260.0)
                        .show(ui);
                    let edit = output.response;
                    if !edit.has_focus() {
                        edit.request_focus();
                    }
                    if s.focus {
                        let mut state = output.state;
                        let all = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(s.text.chars().count()),
                        );
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), edit.id);
                        s.focus = false;
                    }
                    if edit.changed() {
                        s.at = 0;
                        changed = true;
                    }
                });
            });
            let found = found(&s.text, !clips.is_empty(), &plugins);
            let last = found.len().saturating_sub(1);
            if down {
                s.at = (s.at + 1).min(last);
            }
            if up {
                s.at = s.at.saturating_sub(1);
            }
            let room = ui.spacing();
            let text = ui.text_style_height(&egui::TextStyle::Body);
            let row = room.interact_size.y.max(text + 2.0 * room.button_padding.y);
            let rows = GROUPS.iter().map(|(_, cards)| cards.len()).sum::<usize>() as f32;
            let height = rows * row + (rows - 1.0) * room.item_spacing.y;
            egui::ScrollArea::vertical()
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if found.is_empty() {
                        ui.label("No Results Found");
                    }
                    for (k, hit) in found.iter().enumerate() {
                        let row = ui.selectable_label(k == s.at, hit.label());
                        if k == s.at && (up || down || changed) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            s.at = k;
                            add = Some(hit.clone());
                        }
                    }
                });
            let picked = found.get(s.at).cloned();
            dialog::footer(ui, |ui| {
                let ready = picked.is_some();
                if (dialog::main_button(ui, "Add", ready) || enter) && add.is_none() {
                    add = picked;
                }
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if add.is_some() || cancel || !open {
            self.effects_search.open = false;
        }
        match add {
            Some(SearchHit::Video(_, kind)) if !clips.is_empty() => {
                self.send("effects.add", json!({ "clips": clips, "kind": kind }));
            }
            Some(SearchHit::Audio(_, format, id)) if !audio_clips.is_empty() => {
                self.send(
                    "plugins.add",
                    json!({ "clips": audio_clips, "plugin": id, "format": format }),
                );
            }
            _ => {}
        }
    }
}
