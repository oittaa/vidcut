use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Sense, Shape, Stroke, vec2};
use vidcut_commands::{Request, TimelineCommand, TrackSet};
use vidcut_project::equalizer::track::{
    self, GAIN, Q, SLOPES, TYPES, kinds, label_of, takes_q, takes_slope,
};
use vidcut_project::model::{EqKind, Project, TrackEqualizer, TrackId, TrackView};
use vidcut_project::sound_sets::TrackEqualizerSet;

use super::compressor::value_row_if;
use super::equalizer::{
    CopiedEqualizer, Draft, Limits, band_changes, band_row, curve, full_bands, graph,
};
use crate::controls::dialog;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::tools::landing;

const WIDTH: f32 = 560.0;
const GRAPH_DB: f64 = 20.0;
const MENU_WIDTH: f32 = 64.0;

#[derive(Debug, Clone, Default)]
pub(super) struct TrackEqualizerUi {
    open: Option<TrackId>,
    draft: Option<Draft<TrackEqualizer, TrackId>>,
}

pub(super) fn full_track(eq: &TrackEqualizer) -> TrackEqualizerSet {
    TrackEqualizerSet {
        on: Some(eq.on),
        r#type: Some(eq.r#type),
        hi_pass_slope: Some(eq.hi_pass_slope),
        lo_pass_slope: Some(eq.lo_pass_slope),
        gain_db: Some(eq.gain_db),
        bands: full_bands(&eq.bands),
        ..TrackEqualizerSet::default()
    }
}

pub(super) fn change(from: &TrackEqualizer, to: &TrackEqualizer) -> Option<TrackEqualizerSet> {
    if from == to {
        return None;
    }
    Some(TrackEqualizerSet {
        on: Some(to.on),
        r#type: (from.r#type != to.r#type).then_some(to.r#type),
        hi_pass_slope: (from.hi_pass_slope != to.hi_pass_slope).then_some(to.hi_pass_slope),
        lo_pass_slope: (from.lo_pass_slope != to.lo_pass_slope).then_some(to.lo_pass_slope),
        gain_db: (from.gain_db != to.gain_db).then_some(to.gain_db),
        bands: band_changes(&from.bands, &to.bands),
        ..TrackEqualizerSet::default()
    })
}

fn slope_menu(ui: &mut egui::Ui, i: usize, slope: &mut u32) {
    egui::ComboBox::from_id_salt(("track-equalizer-slope", i))
        .selected_text(format!("{slope} dB"))
        .width(MENU_WIDTH)
        .show_ui(ui, |ui| {
            for s in SLOPES {
                ui.selectable_value(slope, s, format!("{s} dB"));
            }
        });
}

fn preset_row(ui: &mut egui::Ui, eq: &mut TrackEqualizer) {
    let first = TrackEqualizer {
        on: eq.on,
        ..track::first()
    };
    let shown = if *eq == first {
        "Default"
    } else {
        track::preset_of(eq).map_or("Custom", track::preset_name)
    };
    dialog::row(ui, "Preset", |ui| {
        egui::ComboBox::from_id_salt("track-equalizer-preset")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for p in track::PRESETS {
                    let name = track::preset_name(p);
                    if ui.selectable_label(shown == name, name).clicked() {
                        *eq = track::preset(p);
                    }
                }
            });
    });
}

fn stored(p: &Project, sheet_id: &SheetId, id: TrackId) -> Option<TrackEqualizer> {
    p.tracks(sheet_id)
        .by_id(id)
        .map(|t| t.equalizer.clone().unwrap_or_else(track::usual))
}

impl Workspace {
    pub(crate) fn open_track_equalizer(&mut self, id: TrackId) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let t = p
            .tracks(&p.open_sheet())
            .by_id(id)
            .ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{} has no sound", t.place()));
        }
        self.sound.track_equalizer = TrackEqualizerUi {
            open: Some(id),
            draft: None,
        };
        Ok(())
    }

    pub(super) fn equalizer_controls(&mut self, ui: &mut egui::Ui, p: &Project, t: TrackView<'_>) {
        let eq = t.equalizer.clone().unwrap_or_else(track::usual);
        ui.horizontal(|ui| {
            ui.label("EQ");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
            let c = theme::colors();
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
            painter.hline(rect.x_range(), rect.center().y, Stroke::new(1.0, c.line));
            let color = if eq.on { c.selection } else { c.text_dim };
            let bands = TrackEqualizer {
                gain_db: 0.0,
                ..eq.clone()
            };
            let points = curve(&bands, p.settings.sample_rate, rect.shrink(1.0), GRAPH_DB);
            painter.add(Shape::line(points, Stroke::new(1.0, color)));
            let r = r.on_hover_text("Click To Bypass, Double-Click To Open");
            let has_copy = self.sound.copied_equalizer.is_some();
            let (mut menu_copy, mut menu_paste) = (false, false);
            r.context_menu(|ui| {
                if ui.button("Copy").clicked() {
                    menu_copy = true;
                    ui.close();
                }
                if ui
                    .add_enabled(has_copy, egui::Button::new("Paste"))
                    .clicked()
                {
                    menu_paste = true;
                    ui.close();
                }
            });
            if menu_copy {
                self.sound.copied_equalizer = Some(CopiedEqualizer::Track(eq));
            } else if menu_paste
                && let Some(target) = self
                    .sound
                    .copied_equalizer
                    .as_ref()
                    .map(|c| c.for_track(&eq))
            {
                self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    equalizer: Some(Some(full_track(&target))),
                    ..TrackSet::new(t.id.into())
                })));
            } else if r.double_clicked() {
                let _ = self.open_track_equalizer(t.id);
            } else if r.clicked() {
                self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    equalizer: Some(Some(TrackEqualizerSet {
                        on: Some(!eq.on),
                        ..TrackEqualizerSet::default()
                    })),
                    ..TrackSet::new(t.id.into())
                })));
            }
        });
    }

    pub(crate) fn track_equalizer_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(id) = self.sound.track_equalizer.open else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let (Some(stored), Some(t)) = (stored(&p, sheet_id, id), p.tracks(sheet_id).by_id(id))
        else {
            self.sound.track_equalizer = TrackEqualizerUi::default();
            return;
        };
        let draft = self.sound.track_equalizer.draft.take().filter(|d| {
            d.owners == [id]
                && d.since
                    .is_none_or(|s| landing(&d.to, s.elapsed(), &d.from, &stored).is_some())
        });
        let shown = draft
            .as_ref()
            .map_or_else(|| stored.clone(), |d| d.to.clone());
        let mut eq = shown.clone();
        let name = t.name.clone().unwrap_or_else(|| t.place());
        let rate = p.settings.sample_rate;
        let mut open = true;
        let (mut held, mut reset, mut close, mut copy, mut paste) =
            (false, false, false, false, false);
        let has_copy = self.sound.copied_equalizer.is_some();
        let title = format!("Equalizer - {name}");
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            dialog::form(ui, "track-equalizer-form", |ui| {
                preset_row(ui, &mut eq);
                dialog::row(ui, "Equalizer", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut eq.on, false, "Off");
                        ui.selectable_value(&mut eq.on, true, "On");
                    });
                });
                dialog::row(ui, "Type", |ui| {
                    dialog::pick(ui, "track-equalizer-type", &mut eq.r#type, TYPES, |kind| {
                        label_of(kind)
                    });
                });
                let on = eq.on;
                held |= value_row_if(ui, on, "Gain", &mut eq.gain_db, GAIN, 1, " dB");
            });
            ui.add_enabled_ui(eq.on, |ui| {
                let gain = std::mem::take(&mut eq.gain_db);
                held |= graph(ui, &mut eq, rate, GAIN, GRAPH_DB);
                eq.gain_db = gain;
                let of = eq.r#type;
                let takes = move |kind: EqKind| takes_q(kind, of);
                egui::Grid::new("track-equalizer-bands")
                    .num_columns(6)
                    .spacing([6.0, 6.0])
                    .show(ui, |ui| {
                        for name in ["Band", "Filter", "Frequency", "Gain", "Q", "Slope"] {
                            ui.label(dim(name));
                        }
                        ui.end_row();
                        for i in 0..eq.bands.len() {
                            let limits = Limits {
                                kinds: kinds(i),
                                gain: GAIN,
                                q: Q,
                                takes_q: &takes,
                            };
                            held |= band_row(ui, i, &mut eq.bands[i], &limits);
                            let slopes = takes_slope(eq.bands[i].kind, of);
                            match i {
                                0 if slopes => slope_menu(ui, i, &mut eq.hi_pass_slope),
                                5 if slopes => slope_menu(ui, i, &mut eq.lo_pass_slope),
                                _ => {
                                    ui.label("");
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                let changed = stored != track::usual();
                reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
                paste = ui
                    .add_enabled(has_copy, egui::Button::new("Paste"))
                    .clicked();
                copy = ui.button("Copy").clicked();
            });
        });
        for (band, was) in eq.bands.iter_mut().zip(&shown.bands) {
            if band.q != was.q {
                band.q = track::stepped(band.q);
            }
        }
        let now = Some(Instant::now());
        let draft_of = |from: TrackEqualizer, to: TrackEqualizer, since| Draft {
            owners: vec![id],
            from,
            to,
            since,
        };
        self.sound.track_equalizer.draft = if copy {
            self.sound.copied_equalizer = Some(CopiedEqualizer::Track(shown));
            draft
        } else if paste
            && let Some(target) = self
                .sound
                .copied_equalizer
                .as_ref()
                .map(|c| c.for_track(&shown))
        {
            self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                equalizer: Some(Some(full_track(&target))),
                ..TrackSet::new(id.into())
            })));
            Some(draft_of(stored, target, now))
        } else if reset {
            self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                equalizer: Some(None),
                ..TrackSet::new(id.into())
            })));
            Some(draft_of(stored, track::usual(), now))
        } else if held {
            Some(draft_of(stored, eq, None))
        } else if eq != shown || draft.as_ref().is_some_and(|d| d.since.is_none()) {
            match change(&stored, &eq) {
                Some(set) => {
                    self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        equalizer: Some(Some(set)),
                        ..TrackSet::new(id.into())
                    })));
                    Some(draft_of(stored, eq, now))
                }
                None => None,
            }
        } else {
            draft
        };
        if !open || close {
            self.sound.track_equalizer = TrackEqualizerUi::default();
        }
    }
}

impl crate::panels::sound::SoundUi {
    pub(super) fn close_track_equalizer(&mut self) {
        self.track_equalizer = TrackEqualizerUi::default();
    }

    pub(super) fn track_equalizer_open(&self) -> bool {
        self.track_equalizer.open.is_some()
    }
}
