use eframe::egui::{
    self, Align, Color32, Layout, Painter, Rect, RichText, Sense, Stroke, StrokeKind, TextStyle,
    vec2,
};
use vidcut_commands::{
    ClipRef, EditCommand, EditPlaceOnTop, EditSmartInsert, OneOrMany, Page, PictureCommand,
    PluginsAdd, Request,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, ClipId, EffectType};
use vidcut_project::time::TimeSpec;

use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use crate::panels::library::{ADJUSTMENT_KEY, cards_area, effect_key, favorite_star, plugin_key};
use vidcut_project::lookup;

type Card = (&'static str, EffectType);

pub(crate) const GROUPS: [(&str, &[Card]); 5] = [
    (
        "Blur",
        &[
            ("Gaussian Blur", EffectType::GaussianBlur),
            ("Mosaic Blur", EffectType::MosaicBlur),
        ],
    ),
    ("Light", &[("Glow", EffectType::Glow)]),
    (
        "Color",
        &[("Color Space Transform", EffectType::ColorSpaceTransform)],
    ),
    (
        "Film Emulation",
        &[
            ("Film Grain", EffectType::FilmGrain),
            ("Vignette", EffectType::Vignette),
        ],
    ),
    ("Sharpen", &[("Sharpen", EffectType::Sharpen)]),
];

const CARD_WIDTH: f32 = 120.0;
const CARD_HEIGHT: f32 = 68.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum EffectsTab {
    #[default]
    Video,
    Audio,
    Generators,
    Favorites,
}

pub(crate) fn paint_effect_card(painter: &Painter, rect: Rect, kind: EffectType) {
    paint(painter, rect, kind);
}

fn paint(painter: &Painter, rect: Rect, kind: EffectType) {
    let colors = theme::colors();
    painter.rect_filled(rect, 0.0, colors.track);
    match kind {
        EffectType::GaussianBlur => {
            let c = rect.center();
            let r = rect.height() * 0.3;
            for k in (1..=8).rev() {
                let t = k as f32 / 8.0;
                let a = ((1.0 - t) * 90.0) as u8 + 20;
                let fill = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    a,
                );
                painter.circle_filled(c, r * (0.6 + t), fill);
            }
        }
        EffectType::MosaicBlur => {
            let side = rect.height() / 5.0;
            for row in 0..5 {
                for column in 0..(rect.width() / side).ceil() as i32 {
                    let a = (20 + (column * 7 + row * 13).rem_euclid(5) * 22) as u8;
                    let fill = Color32::from_rgba_unmultiplied(
                        colors.text.r(),
                        colors.text.g(),
                        colors.text.b(),
                        a,
                    );
                    let at = rect.min + vec2(column as f32, row as f32) * side;
                    let cell = Rect::from_min_size(at, vec2(side, side)).intersect(rect);
                    painter.rect_filled(cell, 0.0, fill);
                }
            }
        }
        EffectType::Glow => {
            let c = rect.center();
            let r = rect.height() * 0.42;
            for k in (1..=8).rev() {
                let t = k as f32 / 8.0;
                let fill = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    ((1.0 - t) * 60.0) as u8 + 8,
                );
                painter.circle_filled(c, r * t, fill);
            }
            painter.circle_filled(c, r * 0.18, colors.text);
        }
        EffectType::FilmGrain => {
            for k in 0..240_i32 {
                let across = (k * 37).rem_euclid(64) as f32 / 64.0;
                let down = (k * 23).rem_euclid(64) as f32 / 64.0;
                let at = rect.min + vec2(across * rect.width(), down * rect.height());
                let fill = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    (60 + (k * 13).rem_euclid(160)) as u8,
                );
                painter.circle_filled(at, 1.0, fill);
            }
        }
        EffectType::Vignette => {
            let c = rect.center();
            let r = rect.height() * 0.32;
            for k in (1..=8).rev() {
                let t = k as f32 / 8.0;
                let a = ((1.0 - t) * 180.0) as u8 + 20;
                let fill = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    a,
                );
                let reach = vec2(r * (1.0 + t) * rect.aspect_ratio(), r * (1.0 + t));
                let oval = egui::epaint::EllipseShape::filled(c, reach, fill);
                painter.add(oval);
            }
        }
        EffectType::Sharpen => {
            let middle = rect.center().x;
            let line = rect.width() / 16.0;
            for k in 0..8 {
                let a = (150 - k * 18) as u8;
                let fill = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    a,
                );
                let at = middle - line * (k + 1) as f32;
                let band = Rect::from_x_y_ranges(at..=at + line, rect.y_range());
                painter.rect_filled(band, 0.0, fill);
            }
            let edge = Rect::from_x_y_ranges(middle..=middle + line, rect.y_range());
            painter.rect_filled(edge, 0.0, colors.text);
        }
        EffectType::ColorSpaceTransform => {
            let c = rect.center();
            let r = rect.height() * 0.4;
            for (k, scale) in [(0, 1.0), (1, 0.6)] {
                let corners: Vec<_> = (0..3)
                    .map(|i| {
                        let turn = std::f32::consts::TAU * (i as f32 / 3.0 + 0.25);
                        c + vec2(turn.cos(), -turn.sin()) * r * scale
                    })
                    .collect();
                let a = if k == 0 { 110 } else { 255 };
                let line = Color32::from_rgba_unmultiplied(
                    colors.text.r(),
                    colors.text.g(),
                    colors.text.b(),
                    a,
                );
                painter.add(egui::Shape::closed_line(corners, Stroke::new(1.5, line)));
            }
        }
    }
}

fn paint_audio_plugin(painter: &Painter, rect: Rect, badge: &str) {
    let colors = theme::colors();
    painter.rect_filled(rect, 0.0, colors.track);
    let bars = [0.35f32, 0.72, 0.52, 0.88, 0.44, 0.68, 0.30];
    let step = rect.width() / (bars.len() as f32 + 3.0);
    let base_x = rect.left() + step * 1.5;
    let mid_y = rect.center().y;
    for (i, &h) in bars.iter().enumerate() {
        let x = base_x + i as f32 * step;
        let half = rect.height() * 0.34 * h;
        let bar = Rect::from_center_size(egui::pos2(x, mid_y), vec2(step * 0.48, half * 2.0));
        painter.rect_filled(bar, 1.5, colors.accent);
    }
    painter.text(
        rect.right_top() + vec2(-5.0, 4.0),
        egui::Align2::RIGHT_TOP,
        badge,
        egui::FontId::proportional(9.5),
        colors.text_dim,
    );
}

fn paint_adjustment(painter: &Painter, rect: Rect) {
    let colors = theme::colors();
    painter.rect_filled(rect, 0.0, colors.track);
    let inset = rect.shrink2(vec2(rect.width() * 0.24, rect.height() * 0.22));
    let below = inset.translate(vec2(-6.0, 5.0));
    let above = inset.translate(vec2(6.0, -5.0));
    let dim_fill =
        Color32::from_rgba_unmultiplied(colors.text.r(), colors.text.g(), colors.text.b(), 35);
    let top_fill = Color32::from_rgba_unmultiplied(
        colors.accent.r(),
        colors.accent.g(),
        colors.accent.b(),
        70,
    );
    painter.rect_filled(below, 2.0, dim_fill);
    painter.rect_stroke(
        below,
        2.0,
        Stroke::new(1.0, colors.text_dim),
        StrokeKind::Inside,
    );
    painter.rect_filled(above, 2.0, top_fill);
    painter.rect_stroke(
        above,
        2.0,
        Stroke::new(1.2, colors.accent),
        StrokeKind::Inside,
    );
}

fn card_frame(
    ui: &mut egui::Ui,
    cell: egui::Vec2,
    label: &str,
    fav: (bool, &str),
    draw: impl FnOnce(&Painter, Rect),
) -> (egui::Response, bool) {
    ui.allocate_ui_with_layout(cell, Layout::top_down(Align::Min), |ui| {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(CARD_WIDTH, CARD_HEIGHT), Sense::click_and_drag());
        draw(ui.painter(), rect);
        if resp.hovered() {
            ui.painter().rect_stroke(
                rect,
                2.0,
                Stroke::new(1.5, theme::colors().accent),
                StrokeKind::Inside,
            );
        }
        let toggled = favorite_star(ui, rect, resp.hovered(), fav.0, fav.1);
        ui.label(label);
        (resp, toggled)
    })
    .inner
}

impl Workspace {
    pub(super) fn pictured_selection(&self, sheet_id: &SheetId) -> Vec<ClipId> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        self.snap
            .selection
            .clips
            .iter()
            .copied()
            .filter(|&id| {
                p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
                    lookup::picture::takes_effects(&p.tracks(sheet_id).at(ti).clips.at(ci))
                })
            })
            .collect()
    }

    pub(super) fn audio_selection(&self, sheet_id: &SheetId) -> Vec<ClipId> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        self.snap
            .selection
            .clips
            .iter()
            .copied()
            .filter(|&id| {
                p.find_clip(sheet_id, id)
                    .is_some_and(|(ti, ci)| p.tracks(sheet_id).at(ti).clips[ci].audio.is_some())
            })
            .collect()
    }

    pub(crate) fn effects_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if self.project_shared().is_none() {
            ui.label(dim("Open a project to add effects"));
            return;
        }
        ui.horizontal(|ui| {
            for (tab, label) in [
                (EffectsTab::Video, "Video"),
                (EffectsTab::Audio, "Audio"),
                (EffectsTab::Generators, "Generators"),
                (EffectsTab::Favorites, "Favorites"),
            ] {
                if ui
                    .selectable_label(self.library.effects_tab == tab, label)
                    .clicked()
                {
                    self.library.effects_tab = tab;
                }
            }
        });
        if self.library.effects_tab == EffectsTab::Audio {
            self.audio_plugin_cards(sheet_id, ui, false);
            return;
        }
        if self.library.effects_tab == EffectsTab::Generators {
            self.generators_panel(ui);
            return;
        }
        if self.library.effects_tab == EffectsTab::Favorites {
            self.favorites_cards(sheet_id, ui, false);
            return;
        }
        self.effect_cards(sheet_id, ui, false, (true, true));
    }

    pub(super) fn audio_plugin_cards(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, flat: bool) {
        self.audio_plugin_cards_filtered(sheet_id, ui, flat, false);
    }

    pub(super) fn audio_plugin_cards_filtered(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        flat: bool,
        favorites_only: bool,
    ) -> bool {
        let groups = self.sound.plugins_by_category();
        let selected = self.audio_selection(sheet_id);
        let cell = vec2(
            CARD_WIDTH,
            CARD_HEIGHT + ui.spacing().item_spacing.y + ui.text_style_height(&TextStyle::Body),
        );
        let mut grabbed = None;
        let mut doubled = None;
        let mut added = None;
        let mut toggle_fav: Option<String> = None;
        let mut shown = false;
        cards_area(ui, flat, |ui| {
            if !favorites_only && self.sound.scanning_plugins() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(dim("Scanning Audio Plugins"));
                });
                return;
            }
            if !favorites_only && groups.is_empty() {
                ui.label(dim("No Audio Plugins"));
                return;
            }
            for (category, plugins) in &groups {
                let items: Vec<_> = plugins
                    .iter()
                    .filter(|info| {
                        !favorites_only
                            || self.is_favorite_effect(&plugin_key(info.format, &info.id))
                    })
                    .collect();
                if items.is_empty() {
                    continue;
                }
                shown = true;
                ui.label(RichText::new(category).strong());
                ui.horizontal_wrapped(|ui| {
                    for info in items {
                        let key = plugin_key(info.format, &info.id);
                        let is_fav = self.is_favorite_effect(&key);
                        let (resp, toggled) =
                            card_frame(ui, cell, &info.name, (is_fav, &key), |painter, rect| {
                                paint_audio_plugin(painter, rect, info.format.label());
                            });
                        if toggled {
                            toggle_fav = Some(key);
                        } else {
                            if resp.drag_started()
                                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                            {
                                grabbed =
                                    Some((info.format, info.id.clone(), info.name.clone(), press));
                            }
                            if resp.double_clicked() {
                                doubled = Some((info.format, info.id.clone()));
                            }
                        }
                        resp.context_menu(|ui| {
                            let item = egui::Button::new("Add to Selected Clips");
                            if ui.add_enabled(!selected.is_empty(), item).clicked() {
                                added = Some((info.format, info.id.clone()));
                                ui.close();
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(key) = toggle_fav {
            self.toggle_favorite_effect(&key);
        }
        if let Some((format, id, label, press)) = grabbed {
            self.timeline
                .start_audio_plugin_drag(format, id, label, press);
        }
        if let Some((format, id)) = doubled
            && let Some(&first) = selected.first()
        {
            self.send_request(Request::Picture(PictureCommand::PluginsAdd(PluginsAdd {
                format: Some(format),
                ..PluginsAdd::new(OneOrMany::One(ClipRef::Id(first)), id)
            })));
        }
        if let Some((format, id)) = added.filter(|_| !selected.is_empty()) {
            let clips = OneOrMany::Many(selected.into_iter().map(ClipRef::Id).collect());
            self.send_request(Request::Picture(PictureCommand::PluginsAdd(PluginsAdd {
                format: Some(format),
                ..PluginsAdd::new(clips, id)
            })));
        }
        shown
    }

    pub(super) fn effect_cards(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        flat: bool,
        (adjustment, filters): (bool, bool),
    ) {
        self.effect_cards_filtered(sheet_id, ui, flat, (adjustment, filters), false);
    }

    pub(super) fn effect_cards_filtered(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        flat: bool,
        (adjustment, filters): (bool, bool),
        favorites_only: bool,
    ) -> bool {
        let cell = vec2(
            CARD_WIDTH,
            CARD_HEIGHT + ui.spacing().item_spacing.y + ui.text_style_height(&TextStyle::Body),
        );
        let selected = self.pictured_selection(sheet_id);
        let mut adj_grab = None;
        let mut adj_smart = false;
        let mut adj_top = false;
        let mut grabbed = None;
        let mut added = None;
        let mut doubled = None;
        let mut toggle_fav: Option<String> = None;
        let mut shown = false;
        cards_area(ui, flat, |ui| {
            let adj_fav = self.is_favorite_effect(ADJUSTMENT_KEY);
            if adjustment && (!favorites_only || adj_fav) {
                shown = true;
                ui.label(RichText::new("Effects").strong());
                ui.horizontal_wrapped(|ui| {
                    let (resp, toggled) = card_frame(
                        ui,
                        cell,
                        Clip::ADJUSTMENT_CLIP,
                        (adj_fav, ADJUSTMENT_KEY),
                        paint_adjustment,
                    );
                    if toggled {
                        toggle_fav = Some(ADJUSTMENT_KEY.to_string());
                    } else {
                        if resp.drag_started()
                            && let Some(press) = ui.input(|i| i.pointer.press_origin())
                        {
                            adj_grab = Some(press);
                        }
                        if resp.double_clicked() {
                            adj_smart = true;
                        }
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Smart Insert").clicked() {
                            adj_smart = true;
                            ui.close();
                        }
                        if ui.button("Place On Top").clicked() {
                            adj_top = true;
                            ui.close();
                        }
                    });
                });
                ui.add_space(6.0);
            }
            for (group, cards) in GROUPS.into_iter().filter(|_| filters) {
                let items: Vec<_> = cards
                    .iter()
                    .filter(|(_, kind)| {
                        !favorites_only || self.is_favorite_effect(effect_key(*kind))
                    })
                    .collect();
                if items.is_empty() {
                    continue;
                }
                shown = true;
                ui.label(RichText::new(group).strong());
                ui.horizontal_wrapped(|ui| {
                    for (label, kind) in items {
                        let key = effect_key(*kind);
                        let is_fav = self.is_favorite_effect(key);
                        let (resp, toggled) =
                            card_frame(ui, cell, label, (is_fav, key), |painter, rect| {
                                paint(painter, rect, *kind);
                            });
                        if toggled {
                            toggle_fav = Some(key.to_string());
                        } else {
                            if resp.drag_started()
                                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                            {
                                grabbed = Some(((*kind, *label), press));
                            }
                            if resp.double_clicked() {
                                doubled = Some(*kind);
                            }
                        }
                        resp.context_menu(|ui| {
                            let item = egui::Button::new("Add to Selected Clips");
                            if ui.add_enabled(!selected.is_empty(), item).clicked() {
                                added = Some(*kind);
                                ui.close();
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(key) = toggle_fav {
            self.toggle_favorite_effect(&key);
        }
        if let Some(press) = adj_grab {
            let len = self.project().map_or(150, lookup::titles::default_length);
            self.timeline.start_adjustment_drag(len, press);
        }
        if adj_smart {
            let mut smart = EditSmartInsert::new(TimeSpec::Frames(self.snap.timeline.position));
            smart.source.adjustment = true;
            smart.use_marks = false;
            self.send_request(Request::Edit(EditCommand::EditSmartInsert(smart)));
        }
        if adj_top {
            let mut top = EditPlaceOnTop::default();
            top.source.adjustment = true;
            top.to_edit = self.desk.page == Page::Cut;
            self.send_request(Request::Edit(EditCommand::EditPlaceOnTop(top)));
        }
        if let Some((card, press)) = grabbed {
            self.timeline.start_effect_drag(card, press);
        }
        if let Some(kind) = doubled
            && let Some(&first) = selected.first()
        {
            self.send_request(Request::Picture(PictureCommand::EffectsAdd {
                clips: OneOrMany::One(ClipRef::Id(first)),
                kind,
            }));
        }
        if let Some(kind) = added.filter(|_| !selected.is_empty()) {
            let clips = OneOrMany::Many(selected.into_iter().map(ClipRef::Id).collect());
            self.send_request(Request::Picture(PictureCommand::EffectsAdd { clips, kind }));
        }
        shown
    }
}
