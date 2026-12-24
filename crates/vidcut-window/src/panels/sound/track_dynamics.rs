use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    pos2, vec2,
};
use egui_phosphor::regular::{PLUS, X};
use vidcut_commands::{BusSet, Request, SoundCommand, TimelineCommand, TrackOrBusRef, TrackSet};
use vidcut_project::compressor::{HOLD_MS, RELEASE_MS};
use vidcut_project::dynamics::{
    self, EXPANDER_ATTACK_MS, EXPANDER_RATIO, EXPANDER_THRESHOLD_DB, LIMITER_ATTACK_MS,
    LIMITER_THRESHOLD_DB, MAKEUP_DB, RANGE_DB, steady_db_kind,
};
use vidcut_project::model::{
    Bus, BusOrTrack, Compressor, Expander, Limiter, Project, Sidechain, TrackDynamics, TrackFormat,
    TrackView,
};
use vidcut_project::sound_sets::{
    CompressorSet, ExpanderSet, LimiterSet, SidechainSet, TrackDynamicsSet,
};
use vidcut_settings::dynamics::{self as dynamics_presets, DynamicsUserPreset};

use super::compressor::{compressor_rows, value_row, value_row_if};
use super::equalizer::Draft;
use crate::controls::dialog;
use crate::controls::kept::landing;
use crate::controls::theme;
use crate::controls::theme::dim;

const WIDTH: f32 = 800.0;
const GRAPH_SIZE: f32 = 150.0;
const METER_STRIP_W: f32 = 132.0;
const FLOOR_DB: f64 = -60.0;
const METER_FLOOR_DB: f32 = -50.0;

#[derive(Debug, Default)]
pub(super) struct TrackDynamicsUi {
    open: Option<BusOrTrack>,
    draft: Option<Draft<TrackDynamics, BusOrTrack>>,
    users: Vec<DynamicsUserPreset>,
    save_prompt: Option<(String, bool)>,
    confirm_replace: Option<(String, TrackDynamics)>,
    pending: Option<crate::controls::ask::Ask>,
}

#[derive(Debug, Clone, Copy, Default)]
struct MeterView {
    input: f32,
    output: f32,
    gr_db: [f32; 3],
    sidechain: f32,
}

fn expander_change(from: &Expander, to: &Expander) -> Option<ExpanderSet> {
    (from != to).then(|| ExpanderSet {
        on: (from.on != to.on).then_some(to.on),
        gate: (from.gate != to.gate).then_some(to.gate),
        threshold_db: (from.threshold_db != to.threshold_db).then_some(to.threshold_db),
        range_db: (from.range_db != to.range_db).then_some(to.range_db),
        ratio: (from.ratio != to.ratio).then_some(to.ratio),
        attack_ms: (from.attack_ms != to.attack_ms).then_some(to.attack_ms),
        hold_ms: (from.hold_ms != to.hold_ms).then_some(to.hold_ms),
        release_ms: (from.release_ms != to.release_ms).then_some(to.release_ms),
    })
}

fn compressor_change(from: &Compressor, to: &Compressor) -> Option<CompressorSet> {
    (from != to).then(|| CompressorSet {
        on: (from.on != to.on).then_some(to.on),
        threshold_db: (from.threshold_db != to.threshold_db).then_some(to.threshold_db),
        ratio: (from.ratio != to.ratio).then_some(to.ratio),
        knee: (from.knee != to.knee).then_some(to.knee),
        mix: (from.mix != to.mix).then_some(to.mix),
        attack_ms: (from.attack_ms != to.attack_ms).then_some(to.attack_ms),
        hold_ms: (from.hold_ms != to.hold_ms).then_some(to.hold_ms),
        release_ms: (from.release_ms != to.release_ms).then_some(to.release_ms),
        makeup_db: None,
    })
}

fn limiter_change(from: &Limiter, to: &Limiter) -> Option<LimiterSet> {
    (from != to).then(|| LimiterSet {
        on: (from.on != to.on).then_some(to.on),
        threshold_db: (from.threshold_db != to.threshold_db).then_some(to.threshold_db),
        attack_ms: (from.attack_ms != to.attack_ms).then_some(to.attack_ms),
        hold_ms: (from.hold_ms != to.hold_ms).then_some(to.hold_ms),
        release_ms: (from.release_ms != to.release_ms).then_some(to.release_ms),
    })
}

fn change(from: &TrackDynamics, to: &TrackDynamics, bus: bool) -> Option<TrackDynamicsSet> {
    if from == to {
        return None;
    }
    Some(TrackDynamicsSet {
        on: Some(to.on),
        expander: (!bus)
            .then(|| expander_change(&from.expander, &to.expander))
            .flatten(),
        compressor: compressor_change(&from.compressor, &to.compressor),
        limiter: limiter_change(&from.limiter, &to.limiter),
        makeup_db: (from.makeup_db != to.makeup_db).then_some(to.makeup_db),
        sidechain: (from.sidechain != to.sidechain).then(|| SidechainSet {
            on: Some(to.sidechain.on),
            source: Some(to.sidechain.source.map(TrackOrBusRef::Id)),
        }),
        ..TrackDynamicsSet::default()
    })
}

fn plot<S>(ui: &egui::Ui, rect: Rect, d: &TrackDynamics<S>, bus: bool) {
    let c = theme::colors();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let inner = rect.shrink(1.0);
    let at = |input: f64, output: f64| {
        let x = (input - FLOOR_DB) / -FLOOR_DB;
        let y = (output - FLOOR_DB) / -FLOOR_DB;
        Pos2::new(
            inner.left() + x as f32 * inner.width(),
            inner.bottom() - y as f32 * inner.height(),
        )
    };
    painter.line_segment(
        [at(FLOOR_DB, FLOOR_DB), at(0.0, 0.0)],
        Stroke::new(1.0, c.line),
    );
    let steps = inner.width().max(2.0) as usize;
    let points = (0..=steps)
        .map(|i| {
            let input = FLOOR_DB - FLOOR_DB * i as f64 / steps as f64;
            let output = if d.on {
                steady_db_kind(d, input, bus)
            } else {
                input
            };
            at(input, output)
        })
        .collect();
    let heard = if bus { d.bus_heard() } else { d.heard() };
    let color = if heard { c.selection } else { c.text_dim };
    painter.add(Shape::line(points, Stroke::new(1.0, color)));
}

fn linear_to_pos50(level: f32) -> f32 {
    if level <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * level.log10();
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

fn paint_level_bar(painter: &egui::Painter, rect: Rect, level: f32, enabled: bool) {
    let bg = if enabled {
        theme::colors().panel_dark
    } else {
        Color32::from_gray(30)
    };
    painter.rect_filled(rect, CornerRadius::same(2), bg);
    if enabled && level > 0.0 {
        let pos = linear_to_pos50(level);
        let h = rect.height();
        let y = |p: f32| rect.bottom() - p * h;
        let top = y(pos);
        let yellow = ((-12.0 - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
        let red = ((-3.0 - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
        for (from, to, color) in [
            (0.0, yellow, Color32::from_rgb(70, 190, 90)),
            (yellow, red, Color32::from_rgb(220, 200, 60)),
            (red, 1.0, Color32::from_rgb(225, 70, 60)),
        ] {
            let (a, b) = (y(to).max(top), y(from));
            if a < b {
                painter.rect_filled(
                    Rect::from_x_y_ranges(rect.x_range(), a..=b),
                    CornerRadius::ZERO,
                    color,
                );
            }
        }
    }
    let stroke_color = if enabled {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_white_alpha(12)
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );
}

fn paint_gr_bar(painter: &egui::Painter, rect: Rect, gr_db: f32, enabled: bool) {
    let bg = if enabled {
        theme::colors().panel_dark
    } else {
        Color32::from_gray(30)
    };
    painter.rect_filled(rect, CornerRadius::same(2), bg);
    if enabled && gr_db < 0.0 {
        let frac = (-gr_db / -METER_FLOOR_DB).clamp(0.0, 1.0);
        let bottom = rect.top() + frac * rect.height();
        if bottom > rect.top() {
            painter.rect_filled(
                Rect::from_x_y_ranges(rect.x_range(), rect.top()..=bottom),
                CornerRadius::ZERO,
                Color32::from_rgb(70, 150, 235),
            );
        }
    }
    let stroke_color = if enabled {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_white_alpha(12)
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );
}

fn paint_meters(ui: &egui::Ui, rect: Rect, meters: MeterView, bus: bool, has_source: bool) {
    let painter = ui.painter_at(rect);
    let label_h = 14.0;
    let bar_top = rect.top() + 2.0;
    let bar_bottom = (rect.bottom() - label_h).max(bar_top + 10.0);
    let scale_w = 22.0;
    let font = FontId::proportional(9.5);
    let dim_color = theme::colors().text_dim;
    painter.text(
        pos2(rect.left() + scale_w - 2.0, bar_top),
        Align2::RIGHT_TOP,
        "0",
        font.clone(),
        dim_color,
    );
    painter.text(
        pos2(rect.left() + scale_w - 2.0, bar_bottom),
        Align2::RIGHT_BOTTOM,
        "-50",
        font.clone(),
        dim_color,
    );
    let labels = ["In", "E", "C", "L", "Out", "SC"];
    let count = labels.len();
    let avail = (rect.width() - scale_w - 4.0).max(30.0);
    let gap = 4.0;
    let bar_w = ((avail - gap * (count - 1) as f32) / count as f32).max(6.0);
    for (i, label) in labels.iter().enumerate() {
        let x = rect.left() + scale_w + 2.0 + i as f32 * (bar_w + gap);
        let bar = Rect::from_min_max(pos2(x, bar_top), pos2(x + bar_w, bar_bottom));
        match i {
            0 => paint_level_bar(&painter, bar, meters.input, true),
            1 => paint_gr_bar(&painter, bar, meters.gr_db[0], !bus),
            2 => paint_gr_bar(&painter, bar, meters.gr_db[1], true),
            3 => paint_gr_bar(&painter, bar, meters.gr_db[2], true),
            4 => paint_level_bar(&painter, bar, meters.output, true),
            _ => paint_level_bar(&painter, bar, meters.sidechain, has_source),
        }
        let color = if (i == 1 && bus) || (i == 5 && !has_source) {
            Color32::from_gray(85)
        } else {
            dim_color
        };
        painter.text(
            pos2(bar.center().x, rect.bottom()),
            Align2::CENTER_BOTTOM,
            *label,
            font.clone(),
            color,
        );
    }
}

fn module_switch(ui: &mut egui::Ui, on: &mut bool) {
    dialog::switch(ui, |ui| {
        ui.selectable_value(on, false, "Off");
        ui.selectable_value(on, true, "On");
    });
}

fn expander_column(ui: &mut egui::Ui, d: &mut TrackDynamics, enabled: bool) -> bool {
    let e = &mut d.expander;
    let mut held = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.label(dim("Expander/Gate"));
        dialog::form(ui, "track-dynamics-expander", |ui| {
            dialog::row(ui, "Mode", |ui| {
                dialog::switch(ui, |ui| {
                    if ui.selectable_label(!e.on, "Off").clicked() {
                        e.on = false;
                    }
                    if ui.selectable_label(e.on && !e.gate, "Expander").clicked() {
                        (e.on, e.gate) = (true, false);
                    }
                    if ui.selectable_label(e.on && e.gate, "Gate").clicked() {
                        (e.on, e.gate) = (true, true);
                    }
                });
            });
            let free = enabled && e.on;
            held |= value_row_if(
                ui,
                free,
                "Threshold",
                &mut e.threshold_db,
                EXPANDER_THRESHOLD_DB,
                1,
                " dB",
            );
            held |= value_row_if(ui, free, "Range", &mut e.range_db, RANGE_DB, 1, " dB");
            held |= value_row_if(
                ui,
                free && !e.gate,
                "Ratio",
                &mut e.ratio,
                EXPANDER_RATIO,
                1,
                ":1",
            );
            held |= value_row_if(
                ui,
                free,
                "Attack",
                &mut e.attack_ms,
                EXPANDER_ATTACK_MS,
                1,
                " ms",
            );
            held |= value_row_if(ui, free, "Hold", &mut e.hold_ms, HOLD_MS, 0, " ms");
            held |= value_row_if(ui, free, "Release", &mut e.release_ms, RELEASE_MS, 0, " ms");
        });
    });
    if !enabled {
        e.on = false;
    }
    held
}

struct SidechainSources {
    tracks: Vec<(BusOrTrack, String)>,
    buses: Vec<(BusOrTrack, String)>,
}

impl SidechainSources {
    fn name(&self, id: Option<BusOrTrack>) -> &str {
        self.tracks
            .iter()
            .chain(&self.buses)
            .find(|(s, _)| Some(*s) == id)
            .map_or("--", |(_, name)| name.as_str())
    }
}

fn sidechain_rows(ui: &mut egui::Ui, c: &mut Sidechain, sources: &SidechainSources) {
    dialog::row(ui, "Source", |ui| {
        egui::ComboBox::from_id_salt("track-dynamics-source")
            .selected_text(sources.name(c.source))
            .show_ui(ui, |ui| {
                if ui.selectable_label(c.source.is_none(), "--").clicked() {
                    (c.source, c.on) = (None, false);
                }
                for &(id, ref name) in &sources.tracks {
                    let picked = c.source == Some(id);
                    if ui.selectable_label(picked, name).clicked() {
                        c.source = Some(id);
                    }
                }
                if !sources.buses.is_empty() {
                    ui.separator();
                    for &(id, ref name) in &sources.buses {
                        let picked = c.source == Some(id);
                        if ui.selectable_label(picked, name).clicked() {
                            c.source = Some(id);
                        }
                    }
                }
            });
    });
    dialog::row(ui, "Sidechain", |ui| {
        ui.add_enabled_ui(c.source.is_some(), |ui| module_switch(ui, &mut c.on));
    });
}

fn compressor_column(ui: &mut egui::Ui, d: &mut TrackDynamics, sources: &SidechainSources) -> bool {
    let c = &mut d.compressor;
    let mut held = false;
    ui.label(dim("Compressor"));
    dialog::form(ui, "track-dynamics-compressor", |ui| {
        dialog::row(ui, "Compressor", |ui| module_switch(ui, &mut c.on));
        let free = c.on;
        held = compressor_rows(ui, free, c);
        sidechain_rows(ui, &mut d.sidechain, sources);
    });
    held
}

enum PresetAction {
    None,
    Save,
    Delete(String),
}

fn preset_row(
    ui: &mut egui::Ui,
    d: &mut TrackDynamics,
    users: &[DynamicsUserPreset],
    bus: bool,
) -> PresetAction {
    let first = TrackDynamics {
        sidechain: d.sidechain.clone(),
        ..dynamics::first()
    };
    let builtin = dynamics::preset_of_kind(d, bus);
    let user = if builtin.is_none() {
        dynamics_presets::user_preset_of(users, d, bus)
    } else {
        None
    };
    let shown = if *d == first {
        "Default".to_string()
    } else if let Some(p) = builtin {
        format!("{} *", dynamics::preset_name(p))
    } else if let Some(u) = user {
        format!("{u} *")
    } else {
        "Custom".to_string()
    };
    let mut action = PresetAction::None;
    dialog::row(ui, "Preset", |ui| {
        egui::ComboBox::from_id_salt("track-dynamics-preset")
            .selected_text(&shown)
            .show_ui(ui, |ui| {
                for p in dynamics::PRESETS {
                    let name = dynamics::preset_name(p);
                    if ui.selectable_label(builtin == Some(p), name).clicked() {
                        *d = dynamics::preset_for(p, d.sidechain.clone(), bus);
                    }
                }
                if !users.is_empty() {
                    ui.separator();
                    for u in users {
                        let picked = user == Some(u.name.as_str());
                        if ui.selectable_label(picked, &u.name).clicked() {
                            *d = dynamics_presets::user_to_dynamics(u, d.sidechain.clone(), bus);
                        }
                    }
                }
            });
        if ui.small_button(PLUS).on_hover_text("Save Preset").clicked() {
            action = PresetAction::Save;
        }
        if let Some(name) = user
            && ui.small_button(X).on_hover_text("Delete Preset").clicked()
        {
            action = PresetAction::Delete(name.to_string());
        }
    });
    action
}

fn limiter_column(ui: &mut egui::Ui, d: &mut TrackDynamics) -> bool {
    let l = &mut d.limiter;
    let mut held = false;
    ui.label(dim("Limiter"));
    dialog::form(ui, "track-dynamics-limiter", |ui| {
        dialog::row(ui, "Limiter", |ui| module_switch(ui, &mut l.on));
        let free = l.on;
        held |= value_row_if(
            ui,
            free,
            "Threshold",
            &mut l.threshold_db,
            LIMITER_THRESHOLD_DB,
            1,
            " dB",
        );
        held |= value_row_if(
            ui,
            free,
            "Attack",
            &mut l.attack_ms,
            LIMITER_ATTACK_MS,
            2,
            " ms",
        );
        held |= value_row_if(ui, free, "Hold", &mut l.hold_ms, HOLD_MS, 0, " ms");
        held |= value_row_if(ui, free, "Release", &mut l.release_ms, RELEASE_MS, 0, " ms");
    });
    held
}

fn stored(
    p: &Project,
    sheet_id: &SheetId,
    id: BusOrTrack,
) -> Option<(TrackDynamics, String, bool)> {
    match id {
        BusOrTrack::Bus(bus) => {
            let b = p.bus(bus)?;
            let mut d = b.dynamics.unwrap_or_else(dynamics::first);
            d.expander.on = false;
            Some((d, b.name, true))
        }
        BusOrTrack::Track(tid) => {
            p.tracks(sheet_id)
                .by_id(tid)
                .filter(|t| t.has_sound())
                .map(|t| {
                    let place = t.place();
                    (
                        t.dynamics.clone().unwrap_or_else(dynamics::first),
                        t.name.clone().unwrap_or(place),
                        false,
                    )
                })
        }
    }
}

fn reset(stored: &TrackDynamics) -> TrackDynamics {
    TrackDynamics {
        sidechain: Sidechain {
            on: false,
            source: stored.sidechain.source,
        },
        ..dynamics::first()
    }
}

fn sources(p: &Project, sheet_id: &SheetId, id: BusOrTrack) -> SidechainSources {
    let own_bus = id.bus();
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.has_sound() && BusOrTrack::Track(t.id) != id)
        .map(|t| {
            (
                BusOrTrack::Track(t.id),
                t.name.clone().unwrap_or_else(|| t.place()),
            )
        })
        .collect();
    let buses = if own_bus.is_some() {
        p.buses()
            .iter()
            .filter(|b| Some(b.id) != own_bus)
            .map(|b| (BusOrTrack::Bus(b.id), b.name.clone()))
            .collect()
    } else {
        Vec::new()
    };
    SidechainSources { tracks, buses }
}

fn to_dynamics_set(d: &TrackDynamics) -> TrackDynamicsSet {
    TrackDynamicsSet {
        on: Some(d.on),
        expander: Some(ExpanderSet {
            on: Some(d.expander.on),
            gate: Some(d.expander.gate),
            threshold_db: Some(d.expander.threshold_db),
            range_db: Some(d.expander.range_db),
            ratio: Some(d.expander.ratio),
            attack_ms: Some(d.expander.attack_ms),
            hold_ms: Some(d.expander.hold_ms),
            release_ms: Some(d.expander.release_ms),
        }),
        compressor: Some(CompressorSet {
            on: Some(d.compressor.on),
            threshold_db: Some(d.compressor.threshold_db),
            ratio: Some(d.compressor.ratio),
            knee: Some(d.compressor.knee),
            mix: Some(d.compressor.mix),
            attack_ms: Some(d.compressor.attack_ms),
            hold_ms: Some(d.compressor.hold_ms),
            release_ms: Some(d.compressor.release_ms),
            makeup_db: None,
        }),
        limiter: Some(LimiterSet {
            on: Some(d.limiter.on),
            threshold_db: Some(d.limiter.threshold_db),
            attack_ms: Some(d.limiter.attack_ms),
            hold_ms: Some(d.limiter.hold_ms),
            release_ms: Some(d.limiter.release_ms),
        }),
        makeup_db: Some(d.makeup_db),
        ..TrackDynamicsSet::default()
    }
}

#[derive(Default)]
pub(crate) struct DynamicsOut {
    pub(crate) send: Option<Request>,
    pub(crate) say: Option<String>,
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_track_dynamics(
        &mut self,
        project: Option<&Project>,
        id: BusOrTrack,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        match id {
            BusOrTrack::Bus(bus) => {
                if p.bus(bus).is_none() {
                    return Err(format!("no track or bus {bus}"));
                }
            }
            BusOrTrack::Track(tid) => {
                let t = p
                    .tracks(&p.open_sheet())
                    .by_id(tid)
                    .ok_or_else(|| format!("no track or bus {tid}"))?;
                if !t.has_sound() {
                    return Err(format!("{} has no sound", t.place()));
                }
            }
        }
        let users = crate::bridge::ask().dynamics_user_presets();
        self.track_dynamics = TrackDynamicsUi {
            open: Some(id),
            users,
            ..TrackDynamicsUi::default()
        };
        Ok(())
    }

    pub(super) fn dynamics_controls(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        t: TrackView<'_>,
    ) -> Option<Request> {
        let d = t.dynamics.clone().unwrap_or_else(dynamics::first);
        let mut send = None;
        ui.horizontal(|ui| {
            ui.label("DY");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
            plot(ui, rect, &d, false);
            let r = r.on_hover_text("Dynamics: Click To Bypass, Double-Click To Open");
            if r.double_clicked() {
                let _ = self.open_track_dynamics(Some(p), BusOrTrack::Track(t.id));
            } else if r.clicked() {
                send = Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    dynamics: Some(Some(Box::new(TrackDynamicsSet {
                        on: Some(!d.on),
                        ..TrackDynamicsSet::default()
                    }))),
                    ..TrackSet::new(t.id.into())
                })));
            }
        });
        send
    }

    pub(super) fn bus_dynamics_controls(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        b: &Bus,
    ) -> Option<Request> {
        let d = b.dynamics.clone().unwrap_or_else(dynamics::first);
        let mut send = None;
        ui.horizontal(|ui| {
            ui.label("DY");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
            plot(ui, rect, &d, true);
            let r = r.on_hover_text("Dynamics: Click To Bypass, Double-Click To Open");
            if r.double_clicked() {
                let _ = self.open_track_dynamics(Some(p), BusOrTrack::Bus(b.id));
            } else if r.clicked() {
                send = Some(Request::Sound(SoundCommand::BusSet(BusSet {
                    dynamics: Some(Some(Box::new(TrackDynamicsSet {
                        on: Some(!d.on),
                        ..TrackDynamicsSet::default()
                    }))),
                    ..BusSet::new(b.id)
                })));
            }
        });
        send
    }

    fn live_dynamics_meters(
        &self,
        p: &Project,
        playing: bool,
        id: BusOrTrack,
        source: Option<BusOrTrack>,
    ) -> MeterView {
        let Some(levels) = self.levels.as_ref().filter(|_| playing) else {
            return MeterView::default();
        };
        let own = levels.strips.iter().find(|s| s.id == id);
        let mut out = MeterView {
            input: own.map_or(0.0, |s| s.input),
            output: own.map_or(0.0, |s| s.output),
            gr_db: own.map_or([0.0; 3], |s| s.gr_db),
            sidechain: own.map_or(0.0, |s| s.sidechain),
        };
        if out.sidechain == 0.0
            && let Some(src) = source
            && let Some(m) = levels.strips.iter().find(|s| s.id == src)
        {
            let stereo_bus = src
                .bus()
                .and_then(|b| p.bus(b))
                .is_some_and(|b| b.format == TrackFormat::Stereo);
            out.sidechain = if stereo_bus {
                m.post_fader.first().copied().unwrap_or(0.0)
            } else {
                m.post_fader.iter().copied().fold(0.0, f32::max)
            };
        }
        out
    }

    pub(crate) fn track_dynamics_window(
        &mut self,
        project: Option<&Project>,
        live: &crate::bridge::Bridge,
        playing: bool,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> DynamicsOut {
        let mut out = DynamicsOut::default();
        let Some(id) = self.track_dynamics.open else {
            return out;
        };
        let Some(p) = project else {
            return out;
        };
        let Some((stored, name, bus)) = stored(p, sheet_id, id) else {
            self.track_dynamics = TrackDynamicsUi::default();
            return out;
        };
        let draft = self.track_dynamics.draft.take().filter(|d| {
            d.owners == [id]
                && d.since
                    .is_none_or(|s| landing(&d.to, s.elapsed(), &d.from, &stored).is_some())
        });
        let shown = draft
            .as_ref()
            .map_or_else(|| stored.clone(), |d| d.to.clone());
        let mut d = shown.clone();
        let sources = sources(p, sheet_id, id);
        let users = self.track_dynamics.users.clone();
        let meters = self.live_dynamics_meters(p, playing, id, d.sidechain.source);
        let mut open = true;
        let (mut held, mut reset_clicked, mut close) = (false, false, false);
        let mut preset_action = PresetAction::None;
        let title = format!("Dynamics - {name}");
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            ui.horizontal_top(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(GRAPH_SIZE, GRAPH_SIZE), Sense::hover());
                plot(ui, rect, &d, bus);
                let (mrect, _) =
                    ui.allocate_exact_size(vec2(METER_STRIP_W, GRAPH_SIZE), Sense::hover());
                paint_meters(ui, mrect, meters, bus, d.sidechain.source.is_some());
                ui.vertical(|ui| {
                    dialog::form(ui, "track-dynamics-form", |ui| {
                        preset_action = preset_row(ui, &mut d, &users, bus);
                        dialog::row(ui, "Dynamics", |ui| module_switch(ui, &mut d.on));
                        held |= value_row(ui, "Make Up", &mut d.makeup_db, MAKEUP_DB, 1, " dB");
                    });
                });
            });
            ui.add_enabled_ui(d.on, |ui| {
                ui.columns(3, |cols| {
                    held |= expander_column(&mut cols[0], &mut d, !bus);
                    held |= compressor_column(&mut cols[1], &mut d, &sources);
                    held |= limiter_column(&mut cols[2], &mut d);
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                let changed = stored != reset(&stored);
                reset_clicked = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
            });
        });
        if let Some(res) = self
            .track_dynamics
            .pending
            .as_ref()
            .and_then(crate::controls::ask::Ask::take)
        {
            self.track_dynamics.pending = None;
            match res {
                Ok(_) => {
                    self.track_dynamics.users = crate::bridge::ask().dynamics_user_presets();
                }
                Err(e) => out.say = Some(e.message),
            }
        }
        match preset_action {
            PresetAction::None => {}
            PresetAction::Save => {
                self.track_dynamics.confirm_replace = None;
                self.track_dynamics.save_prompt = Some((String::new(), true));
            }
            PresetAction::Delete(preset_name) => {
                self.track_dynamics.pending = Some(crate::controls::ask::Ask::send_request(
                    live,
                    ctx,
                    Request::Sound(SoundCommand::DynamicsPresetsDelete { name: preset_name }),
                ));
            }
        }
        if let Some((mut preset_name, mut focus)) = self.track_dynamics.save_prompt.take() {
            let prompt = dialog::NamePrompt {
                title: "Save Dynamics Preset",
                form_id: "dynamics-preset-save-form",
                ok: "Save",
                empty_why: Some("Enter a preset name"),
            };
            match dialog::name_window(ctx, prompt, &mut preset_name, &mut focus, |_, _| {}) {
                Some(true) => {
                    let want = preset_name.trim().to_lowercase();
                    let exists = self
                        .track_dynamics
                        .users
                        .iter()
                        .any(|p| p.name.to_lowercase() == want);
                    if exists {
                        self.track_dynamics.confirm_replace =
                            Some((preset_name.trim().to_string(), d.clone()));
                    } else {
                        self.track_dynamics.pending =
                            Some(crate::controls::ask::Ask::send_request(
                                live,
                                ctx,
                                Request::Sound(SoundCommand::DynamicsPresetsSave {
                                    name: preset_name,
                                    track: None,
                                    dynamics: Some(Box::new(to_dynamics_set(&d))),
                                    overwrite: false,
                                }),
                            ));
                    }
                }
                Some(false) => {}
                None => self.track_dynamics.save_prompt = Some((preset_name, focus)),
            }
        }
        if let Some((replace_name, snap)) = self.track_dynamics.confirm_replace.take() {
            let (mut keep, mut replace) = (true, false);
            let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            dialog::window(ctx, "Replace Preset", &mut keep, |ui| {
                ui.label(format!("Replace {replace_name}?"));
                dialog::footer(ui, |ui| {
                    replace = dialog::main_button(ui, "Replace", true);
                    cancel |= ui.button("Cancel").clicked();
                });
            });
            if replace {
                self.track_dynamics.pending = Some(crate::controls::ask::Ask::send_request(
                    live,
                    ctx,
                    Request::Sound(SoundCommand::DynamicsPresetsSave {
                        name: replace_name,
                        track: None,
                        dynamics: Some(Box::new(to_dynamics_set(&snap))),
                        overwrite: true,
                    }),
                ));
            } else if keep && !cancel {
                self.track_dynamics.confirm_replace = Some((replace_name, snap));
            }
        }
        let dynamics_req = |set: Option<TrackDynamicsSet>| {
            let dynamics = Some(set.map(Box::new));
            match id {
                BusOrTrack::Bus(bid) => Request::Sound(SoundCommand::BusSet(BusSet {
                    dynamics,
                    ..BusSet::new(bid)
                })),
                BusOrTrack::Track(tid) => Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    dynamics,
                    ..TrackSet::new(tid.into())
                })),
            }
        };
        let now = Some(Instant::now());
        let draft_of = |from: TrackDynamics, to: TrackDynamics, since| Draft {
            owners: vec![id],
            from,
            to,
            since,
        };
        self.track_dynamics.draft = if reset_clicked {
            let to = reset(&stored);
            let set = match to.sidechain.source {
                Some(_) => change(&stored, &to, bus),
                None => None,
            };
            out.send = Some(dynamics_req(set));
            Some(draft_of(stored.clone(), to, now))
        } else if held {
            Some(draft_of(stored.clone(), d, None))
        } else if d != shown || draft.as_ref().is_some_and(|d| d.since.is_none()) {
            match change(&stored, &d, bus) {
                Some(set) => {
                    out.send = Some(dynamics_req(Some(set)));
                    Some(draft_of(stored.clone(), d, now))
                }
                None => None,
            }
        } else {
            draft
        };
        if playing {
            ctx.request_repaint_after(super::METER_FRAME);
        }
        if !open || close {
            self.track_dynamics = TrackDynamicsUi::default();
        }
        out
    }
}

impl crate::panels::sound::SoundUi {
    pub(super) fn close_track_dynamics(&mut self) {
        self.track_dynamics = TrackDynamicsUi::default();
    }

    pub(super) fn track_dynamics_open(&self) -> bool {
        self.track_dynamics.open.is_some()
    }
}
