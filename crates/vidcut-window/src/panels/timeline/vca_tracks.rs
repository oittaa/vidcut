use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, pos2, vec2};
use vidcut_commands::{Request, SoundCommand, VcaSet};
use vidcut_project::automation::Param;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Project, TrackOrVca, Vca, VcaId};

use super::automation::Lane;
use super::geometry::Scale;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::workspace::{Workspace, dim};
use crate::panels::sound::mixer::{fader_text, own_fader, shown_fader};
use vidcut_project::lookup::automation::Strip;

pub(crate) const ROW_HEIGHT: f32 = 64.0;
pub(crate) const PANEL_MAX: f32 = 220.0;
const DEFAULT_HEADER: f32 = 200.0;
const DOT: f32 = 3.5;

#[derive(Debug, Clone, Default)]
pub(super) struct VcaTracksUi {
    pub(super) panel_height: Option<f32>,
}

fn member_count(p: &Project, sheet_id: &SheetId, id: VcaId) -> usize {
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.has_sound() && t.vca == Some(id))
        .count();
    let buses = p.buses().iter().filter(|b| b.vca == Some(id)).count();
    let vcas = p.vcas().iter().filter(|v| v.vca == Some(id)).count();
    tracks + buses + vcas
}

impl Workspace {
    pub(crate) fn vca_tracks_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if !p.compound_path.is_empty() || p.vcas().is_empty() {
            return;
        }
        let c = theme::colors();
        let left = ui.max_rect().left();
        let (header_w, scale) = match &self.timeline.layout {
            Some(layout) => (
                (layout.lower.area.left() - left).clamp(120.0, 260.0),
                Scale {
                    origin: layout.lower_scale.origin,
                    ppf: layout.lower_scale.ppf,
                },
            ),
            None => (
                DEFAULT_HEADER,
                Scale {
                    origin: f64::from(left + DEFAULT_HEADER),
                    ppf: self.timeline.options.ppf,
                },
            ),
        };
        let playhead = self.landed_playhead() as f64;
        let playhead_color = if self.timeline.dynamic.is_some() {
            Color32::from_rgb(240, 200, 40)
        } else {
            c.playhead
        };
        egui::ScrollArea::vertical()
            .id_salt("vca-tracks-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for v in p.vcas() {
                    let w = ui.available_width().max(header_w + 40.0);
                    let (row_rect, _) = ui.allocate_exact_size(vec2(w, ROW_HEIGHT), Sense::hover());
                    let split = (row_rect.left() + header_w).min(row_rect.right());
                    let header_rect =
                        Rect::from_min_max(row_rect.min, pos2(split, row_rect.bottom()));
                    let lane_rect = Rect::from_min_max(pos2(split, row_rect.top()), row_rect.max);
                    self.vca_track_header(ui, &p, sheet_id, v, header_rect, playhead);
                    self.vca_track_lane(ui, &p, v, lane_rect, scale, playhead, playhead_color);
                }
            });
    }

    fn vca_track_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        v: &Vca,
        rect: Rect,
        now: f64,
    ) {
        let id = TrackOrVca::Vca(v.id);
        let c = theme::colors();
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, c.panel);
        let stripe = Rect::from_min_max(rect.left_top(), pos2(rect.left() + 3.0, rect.bottom()));
        painter.rect_filled(stripe, 0.0, c.ok);
        painter.vline(rect.right(), rect.y_range(), Stroke::new(1.0, c.line));
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));

        let header_resp = ui.interact(
            rect,
            ui.scope_id().with(("vca-header", v.id)),
            Sense::click(),
        );
        if header_resp.clicked() {
            self.timeline.automation.unpick();
            self.timeline.automation.focus = self.automation_row(&id).map(|param| (id, param));
        }
        header_resp.context_menu(|ui| {
            self.timeline.automation.clear_item(ui, v.into());
            if ui.button("VCA Assign…").clicked() {
                let _ = self.open_vca_assign();
                ui.close();
            }
        });

        let above = p.vca_level_at(v.vca, now);
        let auto = |param: Param| {
            (!p.followed_vca(v).points(param).is_empty())
                .then(|| Strip::Vca(v).value_at(param, now))
        };
        let fader_auto = auto(Param::Fader);
        let mute_auto = auto(Param::Mute);
        let pass = self.pass_frame();
        let rec_fader = self.recorded(p, v, Param::Fader);
        let rec_mute = self.recorded(p, v, Param::Mute);
        let fader_above = match rec_fader.as_ref().is_some_and(|r| r.trim) {
            true => 0.0,
            false => above.volume_db,
        };

        let inner = rect.shrink2(vec2(6.0, 4.0));
        let mid_y = inner.center().y;
        let top_row = Rect::from_min_max(
            pos2(inner.left() + 2.0, inner.top()),
            pos2(inner.right(), mid_y - 1.0),
        );
        let bot_row = Rect::from_min_max(
            pos2(inner.left() + 2.0, mid_y + 1.0),
            pos2(inner.right(), inner.bottom()),
        );

        let btn_w = 22.0;
        let gap = 3.0;
        let fader_w = 60.0;
        let m_rect = Rect::from_min_max(
            pos2(top_row.right() - btn_w, top_row.top()),
            top_row.right_bottom(),
        );
        let s_rect = Rect::from_min_max(
            pos2(m_rect.left() - gap - btn_w, top_row.top()),
            pos2(m_rect.left() - gap, top_row.bottom()),
        );
        let fader_rect = Rect::from_min_max(
            pos2(
                (s_rect.left() - gap - fader_w).max(top_row.left()),
                top_row.top(),
            ),
            pos2(s_rect.left() - gap, top_row.bottom()),
        );
        let name_rect = Rect::from_min_max(
            top_row.left_top(),
            pos2(
                (fader_rect.left() - gap).max(top_row.left()),
                top_row.bottom(),
            ),
        );

        let mut name_ui = ui.new_child(egui::UiBuilder::new().max_rect(name_rect));
        name_ui.add(egui::Label::new(RichText::new(v.name()).strong()).truncate());

        if let Some((frame, r)) = pass.zip(rec_fader.as_ref()) {
            let grab = ui.make_persistent_id(("vca-held-fader", v.id));
            let own = r.value.or(fader_auto).unwrap_or(v.volume_db);
            let shown = shown_fader(own, fader_above);
            let mut value = ui.data(|d| d.get_temp::<f64>(grab)).unwrap_or(shown);
            let look = r.color().or(fader_auto.map(|_| theme::AUTOMATION));
            let resp = ui
                .scope(|ui| {
                    if let Some(color) = look {
                        ui.visuals_mut().override_text_color = Some(color);
                    }
                    ui.put(
                        fader_rect,
                        Number::new(&mut value)
                            .range(vidcut_project::fader::FADER)
                            .speed(0.1)
                            .custom_formatter(|val, _| fader_text(val))
                            .custom_parser(|text| {
                                let number = text.trim().trim_end_matches("dB").trim();
                                number.replace('∞', "inf").parse().ok()
                            })
                            .update_while_editing(false),
                    )
                })
                .inner;
            let value = (value * 10.0).round() / 10.0;
            let own = own_fader(value, fader_above);
            let held = resp.dragged().then_some(own);
            ui.data_mut(|d| {
                d.remove::<f64>(grab);
                if held.is_some() {
                    d.insert_temp(grab, value);
                }
            });
            self.sound.record((grab, &id, Param::Fader), frame, held);
            if held.is_none() && resp.changed() && value != shown {
                self.sound.record_click(&id, Param::Fader, frame, own);
            }
        } else if let Some(own) = fader_auto {
            self.automated_fader(ui, fader_rect, own, above.volume_db);
        } else {
            self.vca_fader_field(ui, fader_rect, v, above.volume_db);
        }

        let s_text = RichText::new("S").small();
        let s_btn = match v.solo || above.solo {
            true => egui::Button::selectable(true, s_text.color(Color32::BLACK)).fill(c.ok),
            false => egui::Button::selectable(false, s_text),
        };
        if ui.put(s_rect, s_btn).clicked() {
            self.send_request(Request::Sound(SoundCommand::VcaSet(VcaSet {
                solo: Some(!v.solo),
                ..VcaSet::new(v.id)
            })));
        }

        match (pass.zip(rec_mute.as_ref()), mute_auto) {
            (Some((frame, r)), _) => {
                let on = r.value.or(mute_auto).map_or(v.muted, |m| m == 1.0);
                let look = r.color().or(mute_auto.map(|_| theme::AUTOMATION));
                let text = match look {
                    Some(color) => RichText::new("M").small().color(color),
                    None => RichText::new("M").small(),
                };
                if ui
                    .put(m_rect, egui::Button::selectable(on || above.muted, text))
                    .clicked()
                {
                    let to = if on { 0.0 } else { 1.0 };
                    self.sound.record_click(&id, Param::Mute, frame, to);
                }
            }
            (None, Some(m)) => {
                let text = RichText::new("M").small().color(theme::AUTOMATION);
                ui.add_enabled_ui(false, |ui| {
                    ui.put(
                        m_rect,
                        egui::Button::selectable(m == 1.0 || above.muted, text),
                    );
                });
            }
            (None, None) => {
                if ui
                    .put(
                        m_rect,
                        egui::Button::selectable(
                            v.muted || above.muted,
                            RichText::new("M").small(),
                        ),
                    )
                    .clicked()
                {
                    self.send_request(Request::Sound(SoundCommand::VcaSet(VcaSet {
                        muted: Some(!v.muted),
                        ..VcaSet::new(v.id)
                    })));
                }
            }
        }

        let mut bot_ui = ui.new_child(egui::UiBuilder::new().max_rect(bot_row));
        bot_ui.horizontal(|ui| {
            if p.automation_on() {
                let width = (bot_row.width() - 48.0).max(70.0);
                self.timeline.automation.row_menu(ui, v.into(), width);
                let arm = RichText::new("Arm").small();
                if ui.selectable_label(v.automation_armed, arm).clicked() {
                    self.send_request(Request::Sound(SoundCommand::VcaSet(VcaSet {
                        automation_armed: Some(!v.automation_armed),
                        ..VcaSet::new(v.id)
                    })));
                }
            } else {
                let n = member_count(p, sheet_id, v.id);
                let summary = match n {
                    1 => "1 strip".to_string(),
                    _ => format!("{n} strips"),
                };
                ui.label(dim(summary));
                if let Some(parent) = v.vca {
                    ui.label(RichText::new(parent.name()).small().color(c.ok));
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn vca_track_lane(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        v: &Vca,
        rect: Rect,
        scale: Scale,
        playhead: f64,
        playhead_color: Color32,
    ) {
        let id = TrackOrVca::Vca(v.id);
        let c = theme::colors();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, c.panel_dark);
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));

        if let Some(param) = self.automation_row(&id) {
            let lane = Lane::new(v.into(), param, rect, scale);
            self.paint_vca_automation(&painter, p, v, &lane, rect);
            let resp = ui.interact(
                rect,
                ui.scope_id().with(("vca-lane", v.id)),
                Sense::click_and_drag(),
            );
            let view = &mut self.timeline.automation;
            resp.context_menu(|ui| view.clear_item(ui, v.into()));
            if let Some(pos) = resp.hover_pos()
                && let Some(icon) = view.hover_icon(ui, &lane, pos, || true)
            {
                ui.ctx().set_cursor_icon(icon);
            }
            self.lane_pointer(ui, &resp, p, &lane);
        } else {
            let resp = ui.interact(rect, ui.scope_id().with(("vca-lane", v.id)), Sense::click());
            if resp.clicked() {
                self.timeline.automation.unpick();
                self.timeline.automation.focus = None;
            }
        }

        let px = scale.x(playhead);
        if rect.x_range().contains(px) {
            painter.vline(px, rect.y_range(), Stroke::new(1.5, playhead_color));
        }
    }

    fn paint_vca_automation(
        &self,
        painter: &egui::Painter,
        p: &Project,
        v: &Vca,
        lane: &Lane<'_>,
        rect: Rect,
    ) {
        let recorded = self.recording_points(p, v.into(), lane.param());
        let (points, chosen) = (self.timeline.automation).paint_line(painter, lane, recorded, 90);
        for k in &points {
            let at = lane.pos_of(k);
            if rect.x_range().contains(at.x) {
                let fill = match chosen.binary_search(&k.frame) {
                    Ok(_) => theme::colors().accent,
                    Err(_) => Color32::WHITE,
                };
                let ring = Stroke::new(1.0, Color32::from_black_alpha(200));
                painter.circle(at, DOT, fill, ring);
            }
        }
    }
}
