use std::collections::HashMap;
use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, CornerRadius, Rect, RichText, Stroke, StrokeKind, pos2, vec2};
use vidcut_base::lru::Lru;
use vidcut_commands::{
    BusSet, Page, ProjectCommand, Request, SendSet, SoundCommand, StripRef, TimelineCommand,
    TrackSet, VcaSet, ViewerMode, WindowCommand,
};
use vidcut_project::automation::Param;
pub(crate) use vidcut_project::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_project::model::{
    Bus, BusId, BusOrTrack, BusSend, EffectsOrder, MediaId, Project, SENDS_MOST,
    Strip as MixerStrip, StripStage, TrackFormat, TrackId, TrackOrVca, TrackView, Vca, VcaId,
};
use vidcut_settings::window::MixerOptions;

use super::bus_sends::{SendOwner, can_add_send_target, send_add_commands, send_menu_bus_rows};
use super::vca_assign::can_assign_vca_strip;
use crate::controls::number::{Number, slider};
use crate::controls::theme;
use crate::controls::theme::dim;
use vidcut_project::lookup;
use vidcut_project::lookup::automation::Strip;
use vidcut_project::lookup::buses::send_count;

const HOLDS_KEPT: usize = 1024;

pub(super) fn load_mixer_options() -> MixerOptions {
    crate::bridge::ask().mixer_options()
}

pub(super) fn save_mixer_options(options: &MixerOptions) {
    crate::bridge::ask().save_mixer_options(options);
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum DragKey {
    Track(TrackId),
    Bus(BusId),
    Vca(VcaId),
    Send(BusOrTrack, Option<BusId>, &'static str),
}

#[derive(Default)]
pub(super) struct Mixer {
    holds: Lru<String, (f32, Instant), HOLDS_KEPT>,
    dragging: HashMap<DragKey, f64>,
    rows: f32,
    pub(super) options: MixerOptions,
    pub(super) bus_format: Option<super::bus_format::BusFormat>,
    pub(super) bus_assign: Option<super::bus_assign::BusAssign>,
    pub(super) vca_assign: Option<super::vca_assign::VcaAssign>,
    pub(super) bus_sends: super::bus_sends::BusSendsUi,
    pub(super) pending_sends: Option<(BusOrTrack, Vec<BusId>)>,
    pub(super) selected: Vec<MixerStrip>,
    pub(super) picked_track: Option<TrackId>,
    last_selected: Option<MixerStrip>,
    pub(super) copied: Option<super::inserts::Copied>,
    pub(super) copied_effect: Option<super::inserts::CopiedEffect>,
    pub(super) menu: Option<(BusOrTrack, usize)>,
}

impl Mixer {
    pub(super) fn load() -> Self {
        Self {
            options: load_mixer_options(),
            ..Self::default()
        }
    }
}

const HOLD_SECS: f32 = 1.5;

const BAR_W: f32 = 10.0;

const FADER_ZERO_TICK: f64 = 17.0;

const FADER_TICKS: [f64; 9] = [
    0.0,
    FADER_ZERO_TICK,
    35.0,
    42.7,
    47.7,
    51.7,
    57.0,
    60.0,
    63.0,
];

const STRIP_SPARE_W: f32 = 66.0;

const BARS_LEAST: f32 = 40.0;

const BUS_STRIP_W: f32 = 96.0;

const VCAS_LISTED: usize = 10;

fn linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

fn db(level: f32) -> f32 {
    if level <= 0.0 {
        f32::NEG_INFINITY
    } else {
        20.0 * level.log10()
    }
}

fn position(level: f32) -> f32 {
    ((db(level) + 60.0) / 60.0).clamp(0.0, 1.0)
}

pub(crate) use crate::controls::mixer::{fader_text, own_fader, shown_fader, solo_look};

fn fader_y(px: f64, rect: Rect, handle: egui::style::HandleShape) -> f32 {
    let mut radius = rect.width() / 2.5;
    if let egui::style::HandleShape::Rect { aspect_ratio } = handle {
        radius *= aspect_ratio;
    }
    let (top, bottom) = (rect.top() + radius, rect.bottom() - radius);
    top + (bottom - top) * (px / FADER_TRAVEL) as f32
}

fn fader_ticks(slider: Rect, handle: egui::style::HandleShape) -> egui::Shape {
    let ticks = FADER_TICKS
        .iter()
        .map(|&px| {
            let (reach, stroke) = if px == FADER_ZERO_TICK {
                (3.0, Stroke::new(2.0, theme::colors().text))
            } else {
                (-2.0, Stroke::new(1.0, theme::colors().text_dim))
            };
            let y = fader_y(px, slider, handle);
            egui::Shape::line_segment(
                [
                    pos2(slider.left() - reach, y),
                    pos2(slider.right() + reach, y),
                ],
                stroke,
            )
        })
        .collect();
    egui::Shape::Vec(ticks)
}

fn project_channels(p: &Project) -> usize {
    usize::from(p.settings.channels.max(1))
}

fn meter_column_width(n: usize) -> f32 {
    let n = n.max(1);
    BAR_W * n as f32 + 2.0 * (n - 1) as f32
}

fn map_channels(src: &[f32], n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n.max(1)];
    if src.len() == 1 && out.len() > 1 {
        out.fill(src[0]);
    } else {
        for (o, s) in out.iter_mut().zip(src) {
            *o = *s;
        }
    }
    out
}

type Waves = HashMap<MediaId, std::sync::Arc<vidcut_project::waveform::Waveform>>;

fn source_peaks(w: &vidcut_project::waveform::Waveform, a: f64, b: f64) -> Vec<f32> {
    (0..w.channels())
        .map(|ch| w.channel_peak(ch, a, b))
        .collect()
}

fn loudness_ui(snap: &crate::bridge::Snapshot, ui: &mut egui::Ui, height: f32) -> Option<Request> {
    let reading = (snap.loudness.lock())
        .unwrap_or_else(|e| e.into_inner())
        .reading();
    let (target, scale) = snap.project().map_or(
        (
            vidcut_project::loudness::TARGET,
            vidcut_project::model::LoudnessScale::Ebu9,
        ),
        |p| (p.settings.target_loudness, p.settings.loudness_scale),
    );
    super::loudness::loudness_meter(
        ui,
        height,
        &reading,
        (target, scale, snap.loudness_absolute),
    )
}

fn track_channels(p: &Project, t: TrackView<'_>, at: i64, waveforms: &Waves) -> Vec<f32> {
    let n = project_channels(p);
    let fps = p.fps().as_f64();
    let mut level = vec![0.0; n];
    let fades = vidcut_project::transitions::cross_fades_at(p, t, at);
    let (from, to) = (fades.iter().map(|f| f.frames))
        .filter(|f| f.0 <= at && at < f.1)
        .fold((at, at + 1), |a, b| (a.0.min(b.0), a.1.max(b.1)));
    for c in t.clips.within(from - 1, to + 1) {
        let Some(audio) = c.audio.as_ref().filter(|a| !a.muted) else {
            continue;
        };
        let Some(share) = vidcut_project::transitions::heard_at(&fades, c, at) else {
            continue;
        };
        let Some(w) = c.media().and_then(|m| waveforms.get(&m)) else {
            continue;
        };
        let (Some(m), Some(src)) = (p.clip_media(&c), w.sources.get(audio.stream as usize)) else {
            continue;
        };
        let play = vidcut_project::pace::ClipPlay::heard_of(p, &c);
        let k = at - c.start;
        let a = play.exact_pos(k as f64) / fps + m.origin();
        let b = play.exact_pos((k + 1) as f64) / fps + m.origin();
        let (lo, hi) = (a.min(b), a.max(b));
        let mut played = m.info.heard(audio);
        played.truncate(t.format.channels());
        let peaks: Vec<f32> = if hi - lo <= vidcut_project::pace::TIME_EPS / fps {
            vec![0.0; played.len()]
        } else {
            played
                .iter()
                .map(|&ch| src.channel_peak(ch as usize, lo, hi))
                .collect()
        };
        let gained = match (t.format.spreads_mono(), &peaks[..]) {
            (false, [one]) => map_channels(&[*one, 0.0], n),
            _ => map_channels(&peaks, n),
        };
        let gain = c.gain_at(at as f64).unwrap_or(audio.gain_db);
        let g = linear(gain + p.fader_db_at(t, at as f64)) * share as f32;
        for (dst, src) in level.iter_mut().zip(gained) {
            *dst = f32::max(*dst, src * g);
        }
    }
    level
}

fn sum_channels(tracks: &[Vec<f32>], n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n];
    for t in tracks {
        for (o, s) in out.iter_mut().zip(t) {
            *o += *s;
        }
    }
    out
}

pub(crate) struct TimelineMeters {
    tracks: Vec<(TrackId, Vec<f32>)>,
    pub(crate) mix: Vec<f32>,
}

impl TimelineMeters {
    pub(crate) fn of(&self, track: TrackId) -> Vec<f32> {
        self.tracks
            .iter()
            .find(|(id, _)| *id == track)
            .map_or_else(|| vec![0.0; self.mix.len().max(1)], |l| l.1.clone())
    }
}

fn timeline_meters(p: &Project, sheet_id: &SheetId, at: i64, waveforms: &Waves) -> TimelineMeters {
    let n = project_channels(p);
    let any_solo = p.any_solo(sheet_id);
    let mut audible = Vec::new();
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .map(|t| {
            let raw = track_channels(p, t, at, waveforms);
            if p.audible_at(t, any_solo, at as f64) {
                audible.push(raw.clone());
                (t.id, raw)
            } else {
                (t.id, vec![0.0; n])
            }
        })
        .collect();
    let mix = sum_channels(&audible, n);
    TimelineMeters { tracks, mix }
}

fn heard_meters(
    p: &Project,
    sheet_id: &SheetId,
    levels: &vidcut_project::playback::Levels,
) -> TimelineMeters {
    let n = project_channels(p);
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .map(|t| {
            let heard = levels.tracks.get(&t.id);
            let level = heard.map_or_else(|| vec![0.0; n], |peaks| map_channels(peaks, n));
            (t.id, level)
        })
        .collect();
    TimelineMeters {
        tracks,
        mix: map_channels(&levels.mix, n),
    }
}

pub(super) fn solo_click_request(
    r: &egui::Response,
    t: TrackView<'_>,
    exclusive: bool,
) -> Option<Request> {
    if !r.clicked() {
        return None;
    }
    let keys = r.ctx.input(|i| i.modifiers);
    if keys.command && keys.shift {
        Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
            solo_safe: Some(!t.solo_safe),
            ..TrackSet::new(t.id.into())
        })))
    } else {
        Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
            solo: Some(!t.solo),
            exclusive,
            ..TrackSet::new(t.id.into())
        })))
    }
}

pub(crate) fn solo_clicked_request(
    r: &egui::Response,
    t: TrackView<'_>,
    exclusive: bool,
) -> Option<Request> {
    solo_click_request(r, t, exclusive)
}

#[derive(Default)]
pub(crate) struct MixerOut {
    pub(crate) send: Vec<Request>,
    pub(crate) open_insert: Option<(BusOrTrack, usize)>,
    pub(crate) inspect: Option<TrackId>,
    pub(crate) open_path: Option<TrackId>,
    pub(crate) toggle_exclusive_solo: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct MixerEnv<'a> {
    pub(crate) snap: &'a crate::bridge::Snapshot,
    pub(crate) exclusive_solo: bool,
    pub(crate) meters_open: bool,
    pub(crate) page: Page,
}

const METER_FRAME: std::time::Duration = std::time::Duration::from_millis(33);

fn loudest(levels: &[f32]) -> f32 {
    levels.iter().copied().fold(0.0, f32::max)
}

fn held_level(prev: Option<(f32, f32)>, level: f32) -> f32 {
    match prev {
        Some((h, age)) if h >= level && age < HOLD_SECS => h,
        _ => level,
    }
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn timeline_levels(
        &self,
        snap: &crate::bridge::Snapshot,
        sheet_id: &SheetId,
    ) -> TimelineMeters {
        let Some(p) = snap.project() else {
            return TimelineMeters {
                tracks: Vec::new(),
                mix: Vec::new(),
            };
        };
        let timeline = &snap.timeline;
        if let Some(levels) = self
            .levels
            .as_ref()
            .filter(|_| snap.viewer == ViewerMode::Timeline && timeline.playing)
        {
            return heard_meters(p, sheet_id, levels);
        }
        if self.mixer.dragging.is_empty() {
            return timeline_meters(p, sheet_id, snap.timeline.position, &snap.waveforms);
        }
        let mut p = p.clone();
        let at = snap.timeline.position as f64;
        let tracks = p.tracks_mut(sheet_id);
        for i in 0..tracks.len() {
            let key = DragKey::Track(tracks.at(i).id);
            if let Some(v) = self.mixer.dragging.get(&key) {
                tracks.head_mut(i).volume_db = *v;
            }
        }
        let vca_ids: Vec<VcaId> = p.vcas().iter().map(|v| v.id).collect();
        for vca in vca_ids {
            if let Some(&shown) = self.mixer.dragging.get(&DragKey::Vca(vca)) {
                let above = p
                    .vca(vca)
                    .map_or(0.0, |v| p.vca_level_at(v.vca, at).volume_db);
                if let Some(tl) = p.timeline_mut()
                    && let Some(v) = tl.vcas.iter_mut().find(|v| v.id == vca)
                {
                    v.volume_db = own_fader(shown, above);
                }
            }
        }
        timeline_meters(&p, sheet_id, snap.timeline.position, &snap.waveforms)
    }

    fn viewer_channels(&self, snap: &crate::bridge::Snapshot, sheet_id: &SheetId) -> Vec<f32> {
        let Some(p) = snap.project() else {
            return vec![0.0; 2];
        };
        let n = project_channels(p);
        if snap.player(crate::bridge::PlayerId::Timeline).muted {
            return vec![0.0; n];
        }
        if snap.viewer == ViewerMode::Timeline {
            return self.timeline_levels(snap, sheet_id).mix;
        }
        if let Some(levels) = self.levels.as_ref().filter(|_| snap.active().playing) {
            return map_channels(&levels.mix, n);
        }
        let Some((media, frame)) = snap.source_at() else {
            return vec![0.0; n];
        };
        let Some(w) = snap.waveforms.get(&media) else {
            return vec![0.0; n];
        };
        let m = p.media(media);
        let fps = m.map_or(p.fps(), |m| m.rate(p.settings.fps)).as_f64();
        let origin = m.map_or(0.0, |m| m.origin());
        let s = frame as f64 / fps + origin;
        map_channels(&source_peaks(w, s, s + 1.0 / fps), n)
    }

    pub(crate) fn viewer_meter_width(&self, project: Option<&Project>) -> f32 {
        let n = project.map_or(2, |p| usize::from(p.settings.channels.max(1)));
        meter_column_width(n)
    }

    fn hold(&mut self, key: &str, level: f32) -> f32 {
        let now = Instant::now();
        let prev = self.mixer.holds.get(key).copied();
        let age = prev.map(|(_, at)| at.elapsed().as_secs_f32());
        let kept = held_level(prev.map(|(h, _)| (h, age.unwrap_or(0.0))), level);
        let still = prev.is_some_and(|(h, _)| h >= level && age.unwrap_or(0.0) < HOLD_SECS);
        if !still {
            self.mixer.holds.insert(key.to_string(), (kept, now));
        }
        kept
    }

    fn hold_channels(&mut self, key: &str, levels: &[f32]) -> Vec<f32> {
        levels
            .iter()
            .enumerate()
            .map(|(i, level)| self.hold(&format!("{key}:{i}"), *level))
            .collect()
    }

    pub(crate) fn keep_meters_live(&self, ctx: &egui::Context, levels: &[f32], playing: bool) {
        if self.meters_live(levels, playing) {
            ctx.request_repaint_after(METER_FRAME);
        }
    }

    pub(crate) fn track_meter(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        track: &str,
        level: &[f32],
    ) {
        let held = self.hold_channels(track, level);
        paint_meters(painter, rect, level, &held);
    }

    pub(crate) fn automated_fader(&mut self, ui: &mut egui::Ui, at: Rect, own: f64, above: f64) {
        let db = (shown_fader(own, above) * 10.0).round() / 10.0;
        let text = RichText::new(fader_text(db)).color(theme::AUTOMATION);
        ui.put(at, egui::Label::new(text).selectable(false));
    }

    pub(crate) fn fader_field(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        t: TrackView<'_>,
        above: f64,
    ) -> (egui::Response, Option<Request>) {
        let mut send = None;
        let key = DragKey::Track(t.id);
        let shown = shown_fader(t.volume_db, above);
        let mut value = self.mixer.dragging.get(&key).copied().unwrap_or(shown);
        let r = ui.put(
            at,
            Number::new(&mut value)
                .range(vidcut_project::fader::FADER)
                .speed(0.1)
                .custom_formatter(|v, _| fader_text(v))
                .custom_parser(|text| {
                    let number = text.trim().trim_end_matches("dB").trim();
                    number.replace('∞', "inf").parse().ok()
                })
                .update_while_editing(false),
        );
        let value = (value * 10.0).round() / 10.0;
        if r.changed() && r.dragged() {
            if self.mixer.dragging.get(&key) != Some(&value) {
                send = Some(Request::Sound(SoundCommand::MixerPreview {
                    strip: t.id.into(),
                    volume_db: value,
                }));
            }
            self.mixer.dragging.insert(key.clone(), value);
        } else if r.changed() {
            self.mixer.dragging.remove(&key);
            if value != shown {
                let own = own_fader(value, above);
                send = Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    volume_db: Some(own),
                    ..TrackSet::new(t.id.into())
                })));
            }
        }
        if r.drag_stopped()
            && let Some(v) = self.mixer.dragging.remove(&key)
            && v != shown
        {
            let own = own_fader(v, above);
            send = Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                volume_db: Some(own),
                ..TrackSet::new(t.id.into())
            })));
        }
        (r, send)
    }

    pub(crate) fn vca_fader_field(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        v: &Vca,
        above: f64,
    ) -> (egui::Response, Option<Request>) {
        let mut send = None;
        let key = DragKey::Vca(v.id);
        let shown = shown_fader(v.volume_db, above);
        let mut value = self.mixer.dragging.get(&key).copied().unwrap_or(shown);
        let r = ui.put(
            at,
            Number::new(&mut value)
                .range(vidcut_project::fader::FADER)
                .speed(0.1)
                .custom_formatter(|v, _| fader_text(v))
                .custom_parser(|text| {
                    let number = text.trim().trim_end_matches("dB").trim();
                    number.replace('∞', "inf").parse().ok()
                })
                .update_while_editing(false),
        );
        let value = (value * 10.0).round() / 10.0;
        if r.changed() && r.dragged() {
            if self.mixer.dragging.get(&key) != Some(&value) {
                send = Some(Request::Sound(SoundCommand::MixerPreview {
                    strip: v.id.into(),
                    volume_db: value,
                }));
            }
            self.mixer.dragging.insert(key.clone(), value);
        } else if r.changed() {
            self.mixer.dragging.remove(&key);
            if value != shown {
                let own = own_fader(value, above);
                send = Some(Request::Sound(SoundCommand::VcaSet(VcaSet {
                    volume_db: Some(own),
                    ..VcaSet::new(v.id)
                })));
            }
        }
        if r.drag_stopped()
            && let Some(val) = self.mixer.dragging.remove(&key)
            && val != shown
        {
            let own = own_fader(val, above);
            send = Some(Request::Sound(SoundCommand::VcaSet(VcaSet {
                volume_db: Some(own),
                ..VcaSet::new(v.id)
            })));
        }
        (r, send)
    }

    pub(crate) fn meter_row(
        &mut self,
        snap: &crate::bridge::Snapshot,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
    ) -> Option<Request> {
        let p = snap.project()?;
        let meters = self.timeline_levels(snap, sheet_id);
        let full = ui.available_height();
        let gap = ui.spacing().item_spacing.y;
        let label = ui.text_style_height(&egui::TextStyle::Small) + gap;
        let height = (full - label).max(1.0);
        let mut send = None;
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for t in p.tracks(sheet_id).iter().filter(|t| t.has_sound()) {
                    let place = t.place();
                    self.labeled_meter(ui, &place, &place, &meters.of(t.id), height);
                }
                ui.separator();
                self.labeled_meter(ui, "mix", "Mix", &meters.mix, height);
                ui.separator();
                if let Some(req) = loudness_ui(snap, ui, full) {
                    send = Some(req);
                }
            });
        });
        self.keep_meters_live(ui.ctx(), &meters.mix, snap.timeline.playing);
        send
    }

    fn labeled_meter(&mut self, ui: &mut egui::Ui, key: &str, name: &str, level: &[f32], h: f32) {
        ui.vertical(|ui| {
            let n = level.len().max(1);
            ui.set_width(meter_column_width(n).max(24.0));
            let held = self.hold_channels(key, level);
            self.channel_bars(ui, level, &held, h, &format!("{name} meter"));
            ui.add(egui::Label::new(RichText::new(name).small()).truncate());
        });
    }

    pub(crate) fn mixer_panel(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: MixerEnv<'_>,
        isolation: &mut crate::controls::isolation::IsolationUi,
    ) -> MixerOut {
        profiling::function_scope!();
        let mut out = MixerOut::default();
        let Some(p) = env.snap.project() else {
            return out;
        };
        ui.horizontal(|ui| {
            ui.heading("Mixer");
            ui.label(dim("Mute and solo apply to export too"));
            ui.menu_button(egui_phosphor::regular::DOTS_THREE, |ui| {
                let mut ex = env.exclusive_solo;
                if ui.checkbox(&mut ex, "Exclusive Solo").changed() {
                    out.toggle_exclusive_solo = true;
                    ui.close();
                }
                if ui.checkbox(&mut self.mixer.options.vca, "VCA").changed() {
                    super::mixer::save_mixer_options(&self.mixer.options);
                    ui.close();
                }
                let can_bus = p.compound_path.is_empty();
                ui.separator();
                if ui
                    .add_enabled(can_bus, egui::Button::new("Bus Format…"))
                    .clicked()
                {
                    self.open_bus_format(Some(p));
                    ui.close();
                }
                if ui
                    .add_enabled(can_bus, egui::Button::new("Bus Assign…"))
                    .clicked()
                {
                    let _ = self.open_bus_assign(Some(p));
                    ui.close();
                }
                if ui
                    .add_enabled(can_bus, egui::Button::new("VCA Assign…"))
                    .clicked()
                {
                    let _ = self.open_vca_assign(Some(p));
                    ui.close();
                }
            });
        });
        ui.separator();
        let mut order: Vec<MixerStrip> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| t.has_sound())
            .map(|t| MixerStrip::Track(t.id))
            .collect();
        if p.compound_path.is_empty() {
            order.extend(p.buses().iter().map(|b| MixerStrip::Bus(b.id)));
            order.extend(p.vcas().iter().map(|v| MixerStrip::Vca(v.id)));
        }
        self.mixer.selected.retain(|id| order.contains(id));
        if self
            .mixer
            .last_selected
            .as_ref()
            .is_some_and(|id| !order.contains(id))
        {
            self.mixer.last_selected = None;
        }
        let meters = self.timeline_levels(env.snap, sheet_id);
        egui::ScrollArea::both().show(ui, |ui| {
            let s = &ui.spacing().scroll;
            let bar = s.bar_inner_margin + s.bar_width + s.bar_outer_margin;
            let line = ui.cursor().top() + ui.available_height() - bar - self.mixer.rows;
            let mut rows = 0.0f32;
            ui.horizontal_top(|ui| {
                for t in p.tracks(sheet_id).iter() {
                    if !t.has_sound() {
                        continue;
                    }
                    let level = meters
                        .tracks
                        .iter()
                        .find(|(id, _)| *id == t.id)
                        .map(|l| l.1.clone())
                        .unwrap_or_else(|| vec![0.0; project_channels(p)]);
                    rows = rows.max(self.strip(
                        ui, p, sheet_id, t, &level, line, &order, env, isolation, &mut out,
                    ));
                    ui.separator();
                }
                if p.compound_path.is_empty() {
                    for i in 0..p.buses().len() {
                        rows = rows.max(
                            self.bus_strip(ui, p, sheet_id, i, line, &order, env.snap, &mut out),
                        );
                        ui.separator();
                    }
                    for v in p.vcas() {
                        rows = rows.max(
                            self.vca_strip(ui, p, sheet_id, v, line, &order, env.snap, &mut out),
                        );
                        ui.separator();
                    }
                }
                let (mix, below) = self.master_strip(ui, &meters.mix, line);
                rows = rows.max(below);
                if !(env.page == Page::Audio && env.meters_open) {
                    ui.separator();
                    if let Some(req) = loudness_ui(env.snap, ui, mix) {
                        out.send.push(req);
                    }
                }
            });
            if (rows - self.mixer.rows).abs() > 0.5 {
                self.mixer.rows = rows;
                ui.ctx().request_discard("the Mixer rows changed");
            }
        });
        if self.meters_live(&meters.mix, env.snap.timeline.playing) {
            ui.ctx().request_repaint_after(METER_FRAME);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn strip(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
        level: &[f32],
        line: f32,
        order: &[MixerStrip],
        env: MixerEnv<'_>,
        isolation: &mut crate::controls::isolation::IsolationUi,
        out: &mut MixerOut,
    ) -> f32 {
        let place = t.place();
        let strip_id = MixerStrip::Track(t.id);
        let rec_id = TrackOrVca::Track(t.id);
        let n = level.len().max(1);
        let now = env.snap.player(crate::bridge::PlayerId::Timeline).position as f64;
        let vca = p.vca_level_at(t.vca, now);
        let auto = |param: vidcut_project::automation::Param| {
            (!p.followed(t).points(param).is_empty()).then(|| Strip::from(t).value_at(param, now))
        };
        let fader_auto = auto(Param::Fader);
        let mute_auto = auto(Param::Mute);
        let pan_auto = auto(Param::Pan);
        let tl = &env.snap.timeline;
        let pass = super::recording::pass_frame(tl.playing, tl.speed, tl.position);
        let rec_key = (env.snap.automation_glide_ms, tl.position);
        let rec_fader = self.recorded(p, rec_key, t, Param::Fader);
        let rec_mute = self.recorded(p, rec_key, t, Param::Mute);
        let rec_pan = self.recorded(p, rec_key, t, Param::Pan);
        let fader_above = match rec_fader.as_ref().is_some_and(|r| r.trim) {
            true => 0.0,
            false => vca.volume_db,
        };
        ui.vertical(|ui| {
            ui.set_width(meter_column_width(n) + STRIP_SPARE_W);
            let name = t.name.clone().unwrap_or_else(|| place.clone());
            let selected = self.mixer.selected.contains(&strip_id);
            let header =
                egui::Button::selectable(selected, RichText::new(&name).strong()).truncate();
            ui.horizontal(|ui| {
                let r = ui.add(header).on_hover_text(&name);
                if r.clicked() {
                    let mods = ui.input(|i| i.modifiers);
                    select_strip(
                        &mut self.mixer.selected,
                        &mut self.mixer.last_selected,
                        order,
                        &strip_id,
                        mods.command,
                        mods.shift,
                    );
                    if self.mixer.selected.contains(&strip_id) {
                        self.mixer.picked_track = Some(t.id);
                        ui.ctx().request_repaint();
                    }
                }
                r.context_menu(|ui| {
                    let res = self.strip_menu(Some(p), sheet_id, ui, t);
                    if let Some(id) = res.inspect {
                        out.inspect = Some(id);
                    }
                    if let Some(req) = res.send {
                        out.send.push(req);
                    }
                });
                if p.automation_on() && p.compound_path.is_empty() {
                    let arm = RichText::new("Arm").small();
                    if ui.selectable_label(t.automation_armed, arm).clicked() {
                        let armed = !t.automation_armed;
                        out.send
                            .push(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                                automation_armed: Some(armed),
                                ..TrackSet::new(t.id.into())
                            })));
                    }
                }
            });
            let held = self.hold_channels(&place, level);
            let (number, _) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    ui.text_style_height(&egui::TextStyle::Small),
                ),
                egui::Sense::hover(),
            );
            let bars = (line - ui.cursor().top()).max(BARS_LEAST);
            let row = ui.horizontal_top(|ui| {
                self.channel_bars(ui, level, &held, bars, "track meter");
                let f = Fader::Track(t.id);
                let shown = rec_fader.as_ref().and_then(|r| r.value).or(fader_auto);
                let held = shown.is_some() || (pass.is_some() && rec_fader.is_some());
                let own = shown.unwrap_or(t.volume_db);
                self.fader(ui, f, own, fader_above, bars, held, out)
            });
            let (value, fader, dragged) = row.inner;
            if let (Some(now), Some(_), Some(dragged)) = (pass, &rec_fader, dragged) {
                let own = dragged.map(|v| own_fader(v, fader_above));
                let src = egui::Id::unique(("mixer-fader", &t.id));
                self.recording.hold(src, &rec_id, Param::Fader, now, own);
            }
            let look = (rec_fader.as_ref())
                .and_then(super::recording::Recorded::color)
                .or(fader_auto.map(|_| theme::AUTOMATION));
            fader_number(ui, number, fader, value, look);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                match (pass.zip(rec_mute.as_ref()), mute_auto) {
                    (Some((now, r)), _) => {
                        let on = r.value.or(mute_auto).map_or(t.muted, |v| v == 1.0);
                        let look = r.color().or(mute_auto.map(|_| theme::AUTOMATION));
                        let text = match look {
                            Some(c) => RichText::new("M").color(c),
                            None => RichText::new("M"),
                        };
                        if ui
                            .add(egui::Button::selectable(on || vca.muted, text))
                            .clicked()
                        {
                            let to = if on { 0.0 } else { 1.0 };
                            self.recording.click(&rec_id, Param::Mute, now, to);
                        }
                    }
                    (None, Some(v)) => {
                        let text = RichText::new("M").color(theme::AUTOMATION);
                        ui.add_enabled(
                            false,
                            egui::Button::selectable(v == 1.0 || vca.muted, text),
                        );
                    }
                    (None, None) => {
                        if ui.selectable_label(t.muted || vca.muted, "M").clicked() {
                            out.send
                                .push(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                                    muted: Some(!t.muted),
                                    ..TrackSet::new(t.id.into())
                                })));
                        }
                    }
                }
                let solo = ui.add(solo_look(t, vca, RichText::new("S")));
                if let Some(req) = solo_click_request(&solo, t, env.exclusive_solo) {
                    out.send.push(req);
                }
            });
            let on = crate::controls::isolation::Isolate::Track(t.id);
            let amount = t.voice_isolation.filter(|v| v.on).map(|v| v.amount);
            let (_, req) = isolation.controls(Some(p), sheet_id, ui, on, amount, "Voice Isolation");
            if let Some(req) = req {
                out.send.push(req);
            }
            if let Some(req) = self.leveler_controls(Some(p), ui, t) {
                out.send.push(req);
            }
            if let Some(req) = self.ducking_controls(ui, p, sheet_id, t) {
                out.send.push(req);
            }
            let trim_active = t.polarity || t.trim_db != 0.0;
            if ui
                .selectable_label(trim_active, RichText::new("Input").small())
                .on_hover_text("Path Settings")
                .clicked()
            {
                out.open_path = Some(t.id);
            }
            self.effects_order_row(ui, Fader::Track(t.id), t.effects_order, out);
            for stage in t.effects_order.stages() {
                match stage {
                    StripStage::Fx => {
                        let res = self.inserts_row(ui, t);
                        if let Some(req) = res.send {
                            out.send.push(req);
                        }
                        if res.open.is_some() {
                            out.open_insert = res.open;
                        }
                    }
                    StripStage::Dy => {
                        if let Some(req) = self.dynamics_controls(ui, p, t) {
                            out.send.push(req);
                        }
                    }
                    StripStage::Eq => {
                        if let Some(req) = self.equalizer_controls(ui, p, t) {
                            out.send.push(req);
                        }
                    }
                }
            }
            let mut pan = super::track_pan::PanOf::track(t).at(pan_auto);
            if let Some(r) = &rec_pan {
                pan = pan.at(r.value).recording(pass.is_some(), r.color());
            }
            let (dragged, send) = self.pan_controls(ui, p, pan);
            if let Some(req) = send {
                out.send.push(req);
            }
            if let (Some(now), Some(_), Some(dragged)) = (pass, &rec_pan, dragged) {
                let src = egui::Id::unique(("mixer-pan", &t.id));
                self.recording.hold(src, &rec_id, Param::Pan, now, dragged);
            }
            self.outputs_row(ui, p, Fader::Track(t.id), &t.outputs, out);
            if self.mixer.options.vca {
                self.vca_row(ui, p, sheet_id, &strip_id, t.vca, out);
            }
            self.strip_sends_row(ui, p, sheet_id, BusOrTrack::Track(t.id), out);
            ui.min_rect().bottom() - row.response.rect.bottom()
        })
        .inner
    }

    #[allow(clippy::too_many_arguments)]
    fn fader(
        &mut self,
        ui: &mut egui::Ui,
        f: Fader,
        own: f64,
        above: f64,
        bars: f32,
        held: bool,
        out: &mut MixerOut,
    ) -> (f64, Rect, Option<Option<f64>>) {
        let key = f.drag_key();
        let current = shown_fader(own, above);
        let grab = ui.make_persistent_id(("held-fader", &key));
        let mut value = match held {
            true => ui.data(|d| d.get_temp::<f64>(grab)).unwrap_or(current),
            false => self.mixer.dragging.get(&key).copied().unwrap_or(current),
        };
        ui.spacing_mut().slider_width = bars;
        let under = ui.painter().add(egui::Shape::Noop);
        let mut up = FADER_TRAVEL - fader_px(value);
        let r = ui.add(
            slider(&mut up, 0.0..=FADER_TRAVEL)
                .vertical()
                .show_value(false)
                .smart_aim(false),
        );
        if r.changed() {
            value = (fader_db(FADER_TRAVEL - up) * 10.0).round() / 10.0;
        }
        let handle = ui.style().visuals.handle_shape;
        ui.painter().set(under, fader_ticks(r.rect, handle));
        let (top, bottom) = (
            fader_y(0.0, r.rect, handle),
            fader_y(FADER_TRAVEL, r.rect, handle),
        );
        let at = fader_y(FADER_TRAVEL - up, r.rect, handle);
        let grip = Rect::from_center_size(
            pos2(r.rect.center().x, at),
            vec2(r.rect.width(), 2.0 * (top - r.rect.top())),
        );
        let knob = ui.interact(grip, r.id.with("handle"), egui::Sense::click_and_drag());
        if knob.drag_started() {
            ui.data_mut(|d| d.insert_temp(knob.id, FADER_TRAVEL - up));
        }
        if knob.dragged()
            && let Some(from) = ui.data(|d| d.get_temp::<f64>(knob.id))
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            && let Some(now) = knob.interact_pointer_pos()
        {
            let px = from + f64::from(now.y - origin.y) * FADER_TRAVEL / f64::from(bottom - top);
            value = (fader_db(px) * 10.0).round() / 10.0;
        }
        let m = r.union(knob.clone());
        if held {
            let was = ui.data(|d| d.get_temp::<f64>(grab)).is_some();
            let hold = match m.dragged() {
                true => {
                    ui.data_mut(|d| d.insert_temp(grab, value));
                    Some(Some(value))
                }
                false if was => {
                    ui.data_mut(|d| d.remove::<f64>(grab));
                    Some(None)
                }
                false => None,
            };
            return (current, r.rect, hold);
        }
        if knob.double_clicked() {
            self.mixer.dragging.remove(&key);
            if current != 0.0 {
                out.send.push(f.volume_request(own_fader(0.0, above)));
            }
        } else if m.dragged() || m.changed() {
            if m.dragged() && self.mixer.dragging.get(&key) != Some(&value) {
                out.send.push(Request::Sound(SoundCommand::MixerPreview {
                    strip: f.strip_ref(),
                    volume_db: value,
                }));
            }
            self.mixer.dragging.insert(key.clone(), value);
        }
        if (m.drag_stopped() || (m.changed() && !m.dragged()))
            && let Some(v) = self.mixer.dragging.remove(&key)
            && v != current
        {
            out.send.push(f.volume_request(own_fader(v, above)));
        }
        (value, r.rect, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn bus_strip(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        i: usize,
        line: f32,
        order: &[MixerStrip],
        snap: &crate::bridge::Snapshot,
        out: &mut MixerOut,
    ) -> f32 {
        let buses = p.buses();
        let b = &buses[i];
        let strip_id = MixerStrip::Bus(b.id);
        let now = snap.player(crate::bridge::PlayerId::Timeline).position as f64;
        let vca = p.vca_level_at(b.vca, now);
        ui.vertical(|ui| {
            ui.set_width(BUS_STRIP_W);
            let selected = self.mixer.selected.contains(&strip_id);
            let accent = bus_accent(b);
            let header =
                egui::Button::selectable(selected, RichText::new(&b.name).strong()).truncate();
            let r = ui.add(header).on_hover_text(&b.name);
            let bar =
                Rect::from_min_max(r.rect.left_top(), pos2(r.rect.right(), r.rect.top() + 3.0));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, accent);
            if r.clicked() {
                let mods = ui.input(|i| i.modifiers);
                select_strip(
                    &mut self.mixer.selected,
                    &mut self.mixer.last_selected,
                    order,
                    &strip_id,
                    mods.command,
                    mods.shift,
                );
            }
            r.context_menu(|ui| {
                if let Some(req) = self.bus_strip_menu(Some(p), sheet_id, ui, b) {
                    out.send.push(req);
                }
            });
            let (number, _) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    ui.text_style_height(&egui::TextStyle::Small),
                ),
                egui::Sense::hover(),
            );
            let bars = (line - ui.cursor().top()).max(BARS_LEAST);
            let row = ui.horizontal_top(|ui| {
                self.fader(
                    ui,
                    Fader::Bus(b.id),
                    b.volume_db,
                    vca.volume_db,
                    bars,
                    false,
                    out,
                )
            });
            let (value, fader, _) = row.inner;
            fader_number(ui, number, fader, value, None);
            if ui.selectable_label(b.muted || vca.muted, "M").clicked() {
                out.send.push(Request::Sound(SoundCommand::BusSet(BusSet {
                    muted: Some(!b.muted),
                    ..BusSet::new(b.id)
                })));
            }
            ui.label(dim(b.format.title()));
            self.effects_order_row(ui, Fader::Bus(b.id), b.effects_order, out);
            if b.effects_order.fx_before_dy() {
                let res = self.bus_inserts_row(ui, b);
                if let Some(req) = res.send {
                    out.send.push(req);
                }
                if res.open.is_some() {
                    out.open_insert = res.open;
                }
                if let Some(req) = self.bus_dynamics_controls(ui, p, b) {
                    out.send.push(req);
                }
            } else {
                if let Some(req) = self.bus_dynamics_controls(ui, p, b) {
                    out.send.push(req);
                }
                let res = self.bus_inserts_row(ui, b);
                if let Some(req) = res.send {
                    out.send.push(req);
                }
                if res.open.is_some() {
                    out.open_insert = res.open;
                }
            }
            if !b.outputs.is_empty() || !b.sends.is_empty() {
                let (_, send) = self.pan_controls(ui, p, super::track_pan::PanOf::bus(b));
                if let Some(req) = send {
                    out.send.push(req);
                }
            }
            self.outputs_row(ui, p, Fader::Bus(b.id), &b.outputs, out);
            if self.mixer.options.vca {
                self.vca_row(ui, p, sheet_id, &strip_id, b.vca, out);
            }
            self.strip_sends_row(ui, p, sheet_id, BusOrTrack::Bus(b.id), out);
            ui.min_rect().bottom() - row.response.rect.bottom()
        })
        .inner
    }

    fn effects_order_row(
        &mut self,
        ui: &mut egui::Ui,
        f: Fader,
        current: EffectsOrder,
        out: &mut MixerOut,
    ) {
        let mut chosen = None;
        ui.menu_button(RichText::new(current.label()).small().monospace(), |ui| {
            for order in EffectsOrder::ALL {
                if ui
                    .selectable_label(order == current, order.label())
                    .clicked()
                {
                    chosen = Some(order);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Effects Order");
        if let Some(order) = chosen
            && order != current
            && let Some(req) = f.effects_order_request(order)
        {
            out.send.push(req);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn vca_strip(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        v: &Vca,
        line: f32,
        order: &[MixerStrip],
        snap: &crate::bridge::Snapshot,
        out: &mut MixerOut,
    ) -> f32 {
        let strip_id = MixerStrip::Vca(v.id);
        let rec_id = TrackOrVca::Vca(v.id);
        let now = snap.player(crate::bridge::PlayerId::Timeline).position as f64;
        let above = p.vca_level_at(v.vca, now);
        let auto = |param: Param| {
            (!p.followed_vca(v).points(param).is_empty())
                .then(|| Strip::Vca(v).value_at(param, now))
        };
        let fader_auto = auto(Param::Fader);
        let mute_auto = auto(Param::Mute);
        let tl = &snap.timeline;
        let pass = super::recording::pass_frame(tl.playing, tl.speed, tl.position);
        let rec_key = (snap.automation_glide_ms, tl.position);
        let rec_fader = self.recorded(p, rec_key, v, Param::Fader);
        let rec_mute = self.recorded(p, rec_key, v, Param::Mute);
        let fader_above = match rec_fader.as_ref().is_some_and(|r| r.trim) {
            true => 0.0,
            false => above.volume_db,
        };
        ui.vertical(|ui| {
            ui.set_width(BUS_STRIP_W);
            let name = v.name();
            let selected = self.mixer.selected.contains(&strip_id);
            let header =
                egui::Button::selectable(selected, RichText::new(&name).strong()).truncate();
            ui.horizontal(|ui| {
                let r = ui.add(header).on_hover_text(&name);
                if r.clicked() {
                    let mods = ui.input(|i| i.modifiers);
                    select_strip(
                        &mut self.mixer.selected,
                        &mut self.mixer.last_selected,
                        order,
                        &strip_id,
                        mods.command,
                        mods.shift,
                    );
                }
                if p.automation_on() && p.compound_path.is_empty() {
                    let arm = RichText::new("Arm").small();
                    if ui.selectable_label(v.automation_armed, arm).clicked() {
                        let armed = !v.automation_armed;
                        out.send.push(Request::Sound(SoundCommand::VcaSet(VcaSet {
                            automation_armed: Some(armed),
                            ..VcaSet::new(v.id)
                        })));
                    }
                }
            });
            let (number, _) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    ui.text_style_height(&egui::TextStyle::Small),
                ),
                egui::Sense::hover(),
            );
            let bars = (line - ui.cursor().top()).max(BARS_LEAST);
            let row = ui.horizontal_top(|ui| {
                let shown = rec_fader.as_ref().and_then(|r| r.value).or(fader_auto);
                let held = shown.is_some() || (pass.is_some() && rec_fader.is_some());
                let own = shown.unwrap_or(v.volume_db);
                self.fader(ui, Fader::Vca(v.id), own, fader_above, bars, held, out)
            });
            let (value, fader, dragged) = row.inner;
            if let (Some(now), Some(_), Some(dragged)) = (pass, &rec_fader, dragged) {
                let own = dragged.map(|val| own_fader(val, fader_above));
                let src = egui::Id::unique(("mixer-vca-fader", v.id));
                self.recording.hold(src, &rec_id, Param::Fader, now, own);
            }
            let look = (rec_fader.as_ref())
                .and_then(super::recording::Recorded::color)
                .or(fader_auto.map(|_| theme::AUTOMATION));
            fader_number(ui, number, fader, value, look);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                match (pass.zip(rec_mute.as_ref()), mute_auto) {
                    (Some((now, r)), _) => {
                        let on = r.value.or(mute_auto).map_or(v.muted, |m| m == 1.0);
                        let look = r.color().or(mute_auto.map(|_| theme::AUTOMATION));
                        let text = match look {
                            Some(c) => RichText::new("M").color(c),
                            None => RichText::new("M"),
                        };
                        if ui
                            .add(egui::Button::selectable(on || above.muted, text))
                            .clicked()
                        {
                            let to = if on { 0.0 } else { 1.0 };
                            self.recording.click(&rec_id, Param::Mute, now, to);
                        }
                    }
                    (None, Some(m)) => {
                        let text = RichText::new("M").color(theme::AUTOMATION);
                        ui.add_enabled(
                            false,
                            egui::Button::selectable(m == 1.0 || above.muted, text),
                        );
                    }
                    (None, None) => {
                        if ui.selectable_label(v.muted || above.muted, "M").clicked() {
                            out.send.push(Request::Sound(SoundCommand::VcaSet(VcaSet {
                                muted: Some(!v.muted),
                                ..VcaSet::new(v.id)
                            })));
                        }
                    }
                }
                let text = RichText::new("S");
                let solo = match v.solo || above.solo {
                    true => egui::Button::selectable(true, text.color(Color32::BLACK))
                        .fill(theme::colors().ok),
                    false => egui::Button::selectable(false, text),
                };
                if ui.add(solo).clicked() {
                    out.send.push(Request::Sound(SoundCommand::VcaSet(VcaSet {
                        solo: Some(!v.solo),
                        ..VcaSet::new(v.id)
                    })));
                }
            });
            if self.mixer.options.vca {
                self.vca_row(ui, p, sheet_id, &strip_id, v.vca, out);
            }
            ui.min_rect().bottom() - row.response.rect.bottom()
        })
        .inner
    }

    fn vca_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        strip: &MixerStrip,
        on: Option<VcaId>,
        out: &mut MixerOut,
    ) {
        if !p.compound_path.is_empty() {
            return;
        }
        let text = match on {
            Some(id) => RichText::new(id.name()).color(theme::colors().ok),
            None => RichText::new("No VCA").weak(),
        };
        let mut chosen: Option<(Option<VcaId>, bool, bool)> = None;
        let mut open_assign = false;
        ui.menu_button(text.small(), |ui| {
            vca_menu(ui, p, strip, &mut chosen, &mut open_assign)
        });
        if open_assign {
            let _ = self.open_vca_assign(Some(p));
        }
        if let Some((vca, alt, ctrl_alt)) = chosen {
            let targets =
                vca_assign_targets(p, sheet_id, strip, &self.mixer.selected, vca, alt, ctrl_alt);
            if let Some(req) = vca_assign_command(&targets, vca) {
                out.send.push(req);
            }
        }
    }

    fn outputs_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        f: Fader,
        outputs: &[BusId],
        out: &mut MixerOut,
    ) {
        if !p.compound_path.is_empty() {
            return;
        }
        let buses = p.buses();
        let mut chosen: Option<Vec<BusId>> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for &o in outputs {
                let bus = Bus::position(&buses, o).map(|k| &buses[k]);
                if let Some(b) = bus {
                    let (dot, _) = ui.allocate_exact_size(vec2(6.0, 6.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(dot, CornerRadius::same(1), bus_accent(b));
                }
                let name = bus.map(|b| b.name.as_str());
                ui.label(RichText::new(format!("{o}")).small().monospace())
                    .on_hover_text(name.unwrap_or_default());
            }
            ui.menu_button(egui_phosphor::regular::PLUS, |ui| {
                for b in buses.iter() {
                    let id = b.id;
                    if matches!(f, Fader::Bus(cur) if cur == id) {
                        continue;
                    }
                    let mut on = outputs.contains(&id);
                    if ui.checkbox(&mut on, format!("{id} {}", b.name)).clicked() {
                        chosen = Some(toggled(outputs, id, on));
                    }
                }
                ui.separator();
                if ui.button("Bus Assign…").clicked() {
                    let _ = self.open_bus_assign(Some(p));
                    ui.close();
                }
            })
            .response
            .on_hover_text("Bus Outputs");
        });
        if let Some(outputs) = chosen
            && let Some(req) = f.outputs_request(outputs)
        {
            out.send.push(req);
        }
    }

    fn strip_sends_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        owner_id: BusOrTrack,
        out: &mut MixerOut,
    ) {
        if !p.compound_path.is_empty() {
            return;
        }
        let Ok(owner) = SendOwner::of(p, sheet_id, owner_id) else {
            return;
        };
        let buses = p.buses();
        let mut asked: Option<Request> = None;
        let mut open_sends = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(dim("Sends"));
            for s in &owner.sends {
                let bus = s
                    .primary()
                    .and_then(|n| Bus::position(&buses, n))
                    .map(|k| &buses[k]);
                let label = send_button_text(&s.strip_label(&buses), s.level_db);
                let hover = send_button_text(&s.label(&buses), s.level_db);
                let text = RichText::new(&label).small();
                let text = if s.heard() { text } else { text.weak() };
                let accent = bus.map(bus_accent);
                let mut button = egui::Button::new(text).small();
                if let Some(c) = accent {
                    let alpha = if s.heard() { 55 } else { 22 };
                    button =
                        button.fill(Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha));
                }
                let btn = ui.add(button).on_hover_text(hover);
                if let Some(c) = accent {
                    let stripe = Rect::from_min_max(
                        btn.rect.left_top(),
                        pos2(btn.rect.left() + 3.0, btn.rect.bottom()),
                    );
                    let color = match s.heard() {
                        true => c,
                        false => Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 110),
                    };
                    ui.painter().rect_filled(stripe, CornerRadius::ZERO, color);
                }
                if btn.clicked() || btn.double_clicked() {
                    open_sends = true;
                }
                btn.context_menu(|ui| {
                    if let Some(a) = self.send_menu(ui, &buses, &owner, s, &mut open_sends) {
                        asked = Some(a);
                    }
                });
                let stays = egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                let caret = RichText::new(egui_phosphor::regular::CARET_DOWN).small();
                let (menu_btn, _) = egui::containers::menu::MenuButton::new(caret)
                    .config(stays)
                    .ui(ui, |ui| {
                        if let Some(a) = self.send_menu(ui, &buses, &owner, s, &mut open_sends) {
                            asked = Some(a);
                        }
                    });
                menu_btn.on_hover_text("Bus Send Options");
            }
            let used = send_count(&owner.sends);
            if used < SENDS_MOST {
                let room = SENDS_MOST.saturating_sub(used);
                let stays = egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                let (plus, inner) =
                    egui::containers::menu::MenuButton::new(egui_phosphor::regular::PLUS)
                        .config(stays)
                        .ui(ui, |ui| {
                            let ctrl = ui.input(|i| i.modifiers.command);
                            let mut pending = match &mut self.mixer.pending_sends {
                                Some((tid, list)) if *tid == owner.id => std::mem::take(list),
                                _ => Vec::new(),
                            };
                            pending.retain(|&id| can_add_send_target(&buses, &owner, id, &[]));
                            for b in buses.iter() {
                                let id = b.id;
                                let ticked = pending.contains(&id);
                                let can = (ticked || pending.len() < room)
                                    && can_add_send_target(&buses, &owner, id, &pending);
                                let prefix = if ticked {
                                    egui_phosphor::regular::CHECK
                                } else {
                                    "   "
                                };
                                let label = format!("{prefix} {id} {}", b.name);
                                if ui.add_enabled(can, egui::Button::new(label)).clicked()
                                    && let Some(chosen) = super::bus_sends::pending_send_click(
                                        &mut pending,
                                        id,
                                        ctrl,
                                        room,
                                    )
                                {
                                    asked = send_add_commands(owner.track_ref(), &chosen);
                                    ui.close();
                                }
                            }
                            if pending.is_empty() {
                                if self
                                    .mixer
                                    .pending_sends
                                    .as_ref()
                                    .is_some_and(|(tid, _)| *tid == owner.id)
                                {
                                    self.mixer.pending_sends = None;
                                }
                            } else {
                                self.mixer.pending_sends = Some((owner.id, pending));
                            }
                        });
                plus.on_hover_text("Bus Sends");
                if inner.is_none()
                    && self
                        .mixer
                        .pending_sends
                        .as_ref()
                        .is_some_and(|(tid, _)| *tid == owner.id)
                {
                    self.mixer.pending_sends = None;
                }
            }
        });
        if open_sends {
            let _ = self.open_bus_sends(Some(p), owner.id);
        }
        if let Some(req) = asked {
            out.send.push(req);
        }
    }

    fn master_strip(&mut self, ui: &mut egui::Ui, level: &[f32], line: f32) -> (f32, f32) {
        let r = ui.vertical(|ui| {
            ui.set_width(meter_column_width(level.len()).max(48.0));
            ui.add(egui::Label::new(RichText::new("Mix").strong()).extend());
            let held = self.hold_channels("mix", level);
            let bars = (line - ui.cursor().top()).max(BARS_LEAST);
            let meter = self.channel_bars(ui, level, &held, bars, "mix meter");
            let peak = db(loudest(&held));
            let text = if peak.is_finite() {
                format!("{peak:.1} dB")
            } else {
                "-∞ dB".into()
            };
            ui.add(egui::Label::new(RichText::new(text).small().monospace()).extend());
            ui.min_rect().bottom() - meter.bottom()
        });
        (r.response.rect.height(), r.inner)
    }

    fn channel_bars(
        &mut self,
        ui: &mut egui::Ui,
        levels: &[f32],
        held: &[f32],
        height: f32,
        label: &str,
    ) -> Rect {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let n = levels.len().max(1);
            for i in 0..n {
                let level = levels.get(i).copied().unwrap_or(0.0);
                let hold = held.get(i).copied().unwrap_or(level);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(BAR_W, height.max(1.0)), egui::Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
                meter(ui.painter(), rect, level, hold);
            }
        })
        .response
        .rect
    }

    pub(crate) fn viewer_meter(
        &mut self,
        snap: &crate::bridge::Snapshot,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        rect: Rect,
    ) -> Option<Request> {
        let mut send = None;
        let level = self.viewer_channels(snap, sheet_id);
        let held = self.hold_channels("viewer", &level);
        let bar = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 22.0));
        paint_meters(ui.painter(), bar, &level, &held);
        let muted = snap.player(crate::bridge::PlayerId::Timeline).muted;
        let button = Rect::from_min_max(
            pos2(rect.left() - 4.0, rect.bottom() - 20.0),
            rect.max + vec2(4.0, 0.0),
        );
        let r = ui.place(
            button,
            egui::Button::selectable(muted, if muted { "🔇" } else { "🔊" }).small(),
        );
        if r.clicked() {
            send = Some(Request::Window(WindowCommand::PlayerMute {
                mute: Some(!muted),
            }));
        }
        let playing = snap.active().playing;
        if self.meters_live(&level, playing) {
            ui.ctx().request_repaint_after(METER_FRAME);
        }
        send
    }
}

#[derive(Clone, Copy)]
enum Fader {
    Track(TrackId),
    Bus(BusId),
    Vca(VcaId),
}

impl Fader {
    fn drag_key(&self) -> DragKey {
        match *self {
            Self::Track(id) => DragKey::Track(id),
            Self::Bus(id) => DragKey::Bus(id),
            Self::Vca(id) => DragKey::Vca(id),
        }
    }

    fn strip_ref(&self) -> StripRef {
        match *self {
            Self::Track(id) => id.into(),
            Self::Bus(id) => id.into(),
            Self::Vca(id) => id.into(),
        }
    }

    fn volume_request(&self, volume_db: f64) -> Request {
        match *self {
            Self::Track(id) => Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                volume_db: Some(volume_db),
                ..TrackSet::new(id.into())
            })),
            Self::Bus(id) => Request::Sound(SoundCommand::BusSet(BusSet {
                volume_db: Some(volume_db),
                ..BusSet::new(id)
            })),
            Self::Vca(id) => Request::Sound(SoundCommand::VcaSet(VcaSet {
                volume_db: Some(volume_db),
                ..VcaSet::new(id)
            })),
        }
    }

    fn effects_order_request(&self, order: EffectsOrder) -> Option<Request> {
        match *self {
            Self::Track(id) => Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                effects_order: Some(order),
                ..TrackSet::new(id.into())
            }))),
            Self::Bus(id) => Some(Request::Sound(SoundCommand::BusSet(BusSet {
                effects_order: Some(order),
                ..BusSet::new(id)
            }))),
            Self::Vca(_) => None,
        }
    }

    fn outputs_request(&self, outputs: Vec<BusId>) -> Option<Request> {
        match *self {
            Self::Track(id) => Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                outputs: Some(outputs),
                ..TrackSet::new(id.into())
            }))),
            Self::Bus(id) => Some(Request::Sound(SoundCommand::BusSet(BusSet {
                outputs: Some(outputs),
                ..BusSet::new(id)
            }))),
            Self::Vca(_) => None,
        }
    }
}

fn vca_menu(
    ui: &mut egui::Ui,
    p: &Project,
    strip: &MixerStrip,
    chosen: &mut Option<(Option<VcaId>, bool, bool)>,
    open_assign: &mut bool,
) {
    let mods = ui.input(|i| i.modifiers);
    let ctrl_alt = mods.alt && mods.command;
    let alt = mods.alt && !mods.command;
    if ui.button("No VCA").clicked() {
        *chosen = Some((None, alt, ctrl_alt));
        ui.close();
    }
    ui.separator();
    let vcas = p.vcas();
    for vca in VcaId::choices(vcas, VCAS_LISTED) {
        if *strip == MixerStrip::Vca(vca) {
            continue;
        }
        let can = ctrl_alt || alt || can_assign_vca_strip(p, strip, Some(vca));
        if ui.add_enabled(can, egui::Button::new(vca.name())).clicked() {
            *chosen = Some((Some(vca), alt, ctrl_alt));
            ui.close();
        }
    }
    ui.separator();
    if ui.button("VCA Assign…").clicked() {
        *open_assign = true;
        ui.close();
    }
}

fn strip_current_vca(p: &Project, sheet_id: &SheetId, strip: &MixerStrip) -> Option<VcaId> {
    match strip {
        MixerStrip::Track(id) => p.tracks(sheet_id).by_id(*id).and_then(|t| t.vca),
        MixerStrip::Bus(id) => p.bus(*id).and_then(|b| b.vca),
        MixerStrip::Vca(id) => p.vca(*id).and_then(|v| v.vca),
    }
}

pub(super) fn vca_assign_targets(
    p: &Project,
    sheet_id: &SheetId,
    clicked: &MixerStrip,
    selected: &[MixerStrip],
    target: Option<VcaId>,
    alt: bool,
    ctrl_alt: bool,
) -> Vec<MixerStrip> {
    let mut candidates: Vec<MixerStrip> = if ctrl_alt {
        let mut all: Vec<MixerStrip> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| t.has_sound())
            .map(|t| MixerStrip::Track(t.id))
            .collect();
        all.extend(p.buses().iter().map(|b| MixerStrip::Bus(b.id)));
        if clicked.vca().is_some() && !all.contains(clicked) {
            all.push(*clicked);
        }
        all
    } else if alt {
        if selected.is_empty() {
            vec![*clicked]
        } else {
            selected.to_vec()
        }
    } else {
        vec![*clicked]
    };
    candidates.retain(|id| strip_current_vca(p, sheet_id, id) != target);
    let mut sim = p.clone();
    let mut out = Vec::new();
    for id in candidates {
        if !can_assign_vca_strip(&sim, &id, target) {
            continue;
        }
        if let Some(vca_id) = id.vca()
            && let Some(tl) = sim.timeline_mut()
            && let Some(v) = tl.vcas.iter_mut().find(|v| v.id == vca_id)
        {
            v.vca = target;
        }
        out.push(id);
    }
    out
}

pub(super) fn vca_assign_command(targets: &[MixerStrip], target: Option<VcaId>) -> Option<Request> {
    match targets {
        [] => None,
        [one] => Some(Request::Sound(SoundCommand::VcaAssign {
            strip: StripRef::Id(*one),
            vca: target,
        })),
        many => {
            let label = match target {
                Some(vca) => format!("Assign to {}", vca.name()),
                None => "Unassign VCA".into(),
            };
            let commands = many
                .iter()
                .map(|&strip| {
                    Request::Sound(SoundCommand::VcaAssign {
                        strip: StripRef::Id(strip),
                        vca: target,
                    })
                })
                .collect();
            Some(Request::Project(ProjectCommand::Apply {
                commands,
                label: Some(label),
            }))
        }
    }
}

struct Field {
    label: &'static str,
    can: bool,
    key: DragKey,
    now: f64,
    range: std::ops::RangeInclusive<f64>,
    text: fn(f64) -> String,
    typed: fn(&str) -> Option<f64>,
}

pub(super) fn send_text(db: f64) -> String {
    if vidcut_project::fader::fader_silent(db) {
        "-inf".into()
    } else {
        format!("{db:+.1} dB")
    }
}

fn send_button_text(name: &str, db: f64) -> String {
    format!("{name} {}", send_text(db))
}

fn bus_accent(b: &Bus) -> Color32 {
    theme::clip_color(lookup::bus_color(b)).unwrap_or(theme::colors().accent)
}

pub(super) fn send_level(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("-inf") {
        return Some(*vidcut_project::fader::FADER.start());
    }
    text.trim_end_matches("dB").trim().parse().ok()
}

pub(super) fn select_strip(
    selected: &mut Vec<MixerStrip>,
    last: &mut Option<MixerStrip>,
    order: &[MixerStrip],
    id: &MixerStrip,
    ctrl: bool,
    shift: bool,
) {
    if shift
        && let Some(anchor) = last.as_ref()
        && let (Some(a), Some(b)) = (
            order.iter().position(|x| x == anchor),
            order.iter().position(|x| x == id),
        )
    {
        let (lo, hi) = (a.min(b), a.max(b));
        if !ctrl {
            selected.clear();
        }
        for item in &order[lo..=hi] {
            if !selected.contains(item) {
                selected.push(*item);
            }
        }
        return;
    }
    if ctrl {
        if let Some(pos) = selected.iter().position(|x| x == id) {
            selected.remove(pos);
        } else {
            selected.push(*id);
        }
    } else {
        selected.clear();
        selected.push(*id);
    }
    *last = Some(*id);
}

fn toggled(outputs: &[BusId], bus: BusId, on: bool) -> Vec<BusId> {
    let mut out: Vec<BusId> = outputs.iter().copied().filter(|&o| o != bus).collect();
    if on {
        out.push(bus);
        out.sort_unstable();
    }
    out
}

fn fader_number(ui: &mut egui::Ui, number: Rect, fader: Rect, value: f64, color: Option<Color32>) {
    let mut text = RichText::new(fader_text(value)).small().monospace();
    if let Some(c) = color {
        text = text.color(c);
    }
    let text = egui::WidgetText::from(text);
    let galley = text.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let half = galley.size().x / 2.0;
    let x = fader
        .center()
        .x
        .min(number.right() - half)
        .max(number.left() + half);
    let over = Rect::from_center_size(
        pos2(x, number.center().y),
        vec2(galley.size().x, number.height()),
    );
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(over)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    )
    .add(egui::Label::new(galley));
}

fn meter(painter: &egui::Painter, rect: Rect, level: f32, hold: f32) {
    painter.rect_filled(rect, CornerRadius::same(2), theme::colors().panel_dark);
    let h = rect.height();
    let y = |pos: f32| rect.bottom() - pos * h;
    let top = y(position(level));
    for (from, to, color) in [
        (0.0, position(linear(-12.0)), Color32::from_rgb(70, 190, 90)),
        (
            position(linear(-12.0)),
            position(linear(-3.0)),
            Color32::from_rgb(220, 200, 60),
        ),
        (position(linear(-3.0)), 1.0, Color32::from_rgb(225, 70, 60)),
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
    if hold > 0.0 {
        let hy = y(position(hold));
        painter.line_segment(
            [pos2(rect.left(), hy), pos2(rect.right(), hy)],
            Stroke::new(1.5, Color32::WHITE),
        );
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, Color32::from_white_alpha(25)),
        StrokeKind::Inside,
    );
}

fn paint_meters(painter: &egui::Painter, rect: Rect, levels: &[f32], held: &[f32]) {
    let n = levels.len().max(1);
    let gap = if n > 1 { 2.0 } else { 0.0 };
    let w = ((rect.width() - gap * (n - 1) as f32) / n as f32).max(1.0);
    for i in 0..n {
        let x = rect.left() + i as f32 * (w + gap);
        let bar = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        meter(
            painter,
            bar,
            levels.get(i).copied().unwrap_or(0.0),
            held.get(i).copied().unwrap_or(0.0),
        );
    }
}

impl crate::panels::sound::SoundUi {
    fn meters_live(&self, levels: &[f32], playing: bool) -> bool {
        playing
            || levels.iter().any(|l| *l > 0.0)
            || self.mixer.holds.iter().any(|(_, (h, _))| *h > 0.0)
    }

    fn send_menu(
        &mut self,
        ui: &mut egui::Ui,
        buses: &[Bus],
        owner: &SendOwner,
        s: &BusSend,
        open_sends: &mut bool,
    ) -> Option<Request> {
        let target = s.primary();
        let track = owner.track_ref();
        let mut asked = None;
        let (mut mute, mut pre) = (s.mute, s.pre);
        if ui.checkbox(&mut mute, "Mute").clicked()
            && let Some(bus) = target
        {
            asked = Some(Request::Sound(SoundCommand::SendSet(SendSet {
                mute: Some(mute),
                ..SendSet::new(track.clone(), bus)
            })));
        }
        if ui.checkbox(&mut pre, "Pre").clicked()
            && let Some(bus) = target
        {
            asked = Some(Request::Sound(SoundCommand::SendSet(SendSet {
                pre: Some(pre),
                ..SendSet::new(track.clone(), bus)
            })));
        }
        let level = Field {
            label: "Level",
            can: true,
            key: DragKey::Send(owner.id, target, "level"),
            now: s.level_db,
            range: vidcut_project::fader::FADER,
            text: send_text,
            typed: send_level,
        };
        if let Some(v) = self.send_value(ui, level)
            && let Some(bus) = target
        {
            asked = Some(Request::Sound(SoundCommand::SendSet(SendSet {
                level_db: Some((v * 10.0).round() / 10.0),
                ..SendSet::new(track.clone(), bus)
            })));
        }
        let pan = Field {
            label: "Pan",
            can: owner.format == TrackFormat::Mono && !s.mute,
            key: DragKey::Send(owner.id, target, "pan"),
            now: s.pan,
            range: vidcut_project::fader::PAN,
            text: super::track_pan::pan_text,
            typed: super::track_pan::typed_pan,
        };
        if let Some(v) = self.send_value(ui, pan)
            && let Some(bus) = target
        {
            asked = Some(Request::Sound(SoundCommand::SendSet(SendSet {
                pan: Some(v.round()),
                ..SendSet::new(track.clone(), bus)
            })));
        }
        ui.separator();
        if ui.button("Bus Sends…").clicked() {
            *open_sends = true;
            ui.close();
        }
        if ui.button("Remove Bus Send").clicked() {
            ui.close();
            if let Some(bus) = target {
                asked = Some(Request::Sound(SoundCommand::SendRemove {
                    track,
                    bus,
                    only: false,
                }));
            }
        }
        ui.separator();
        for (label, current) in send_menu_bus_rows(buses, &s.buses) {
            let prefix = if current {
                egui_phosphor::regular::CHECK
            } else {
                "   "
            };
            ui.add_enabled(false, egui::Button::new(format!("{prefix} {label}")));
        }
        asked
    }

    fn send_value(&mut self, ui: &mut egui::Ui, f: Field) -> Option<f64> {
        let mut v = self.mixer.dragging.get(&f.key).copied().unwrap_or(f.now);
        let mut put = None;
        ui.add_enabled_ui(f.can, |ui| {
            ui.horizontal(|ui| {
                ui.label(f.label);
                let field = Number::new(&mut v)
                    .range(f.range)
                    .speed(0.1)
                    .update_while_editing(false)
                    .custom_formatter(|v, _| (f.text)(v))
                    .custom_parser(f.typed);
                let r = ui.add(field);
                if r.changed() {
                    self.mixer.dragging.insert(f.key.clone(), v);
                }
                if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
                    && let Some(v) = self.mixer.dragging.remove(&f.key)
                    && v != f.now
                {
                    put = Some(v);
                }
            });
        });
        put
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge;
    use serde_json::json;

    #[test]
    fn channels_map_onto_the_project() {
        assert_eq!(map_channels(&[0.5, 0.25], 2), vec![0.5, 0.25]);
        assert_eq!(map_channels(&[0.4], 2), vec![0.4, 0.4], "mono fills stereo");
        assert_eq!(map_channels(&[0.1, 0.2, 0.9], 2), vec![0.1, 0.2]);
        assert_eq!(
            map_channels(&[0.1, 0.2], 4),
            vec![0.1, 0.2, 0.0, 0.0],
            "a stereo source leaves the extra project channels silent"
        );
    }

    #[test]
    fn peak_hold_is_per_channel_for_one_and_a_half_seconds() {
        assert_eq!(held_level(None, 0.2), 0.2);
        assert_eq!(held_level(Some((0.8, 1.0)), 0.3), 0.8);
        assert_eq!(
            held_level(Some((0.8, 1.4)), 0.9),
            0.9,
            "a new peak replaces"
        );
        assert_eq!(held_level(Some((0.8, HOLD_SECS)), 0.3), 0.3);
        let left = held_level(Some((0.9, 0.2)), 0.1);
        let right = held_level(Some((0.2, 0.2)), 0.4);
        assert_eq!((left, right), (0.9, 0.4));
    }

    #[test]
    fn select_strip_handles_click_ctrl_toggle_and_shift_range() {
        let mut ids = vidcut_project::model::NextIds::first();
        let b1_bus = Bus::first();
        let b2_bus = Bus::next(std::slice::from_ref(&b1_bus), TrackFormat::Stereo);
        let a1 = MixerStrip::Track(ids.alloc_track());
        let a2 = MixerStrip::Track(ids.alloc_track());
        let a3 = MixerStrip::Track(ids.alloc_track());
        let b1 = MixerStrip::Bus(b1_bus.id);
        let b2 = MixerStrip::Bus(b2_bus.id);
        let order = vec![a1, a2, a3, b1, b2];
        let mut selected = Vec::new();
        let mut last = None;
        select_strip(&mut selected, &mut last, &order, &a1, false, false);
        assert_eq!(selected, vec![a1]);
        select_strip(&mut selected, &mut last, &order, &a3, false, true);
        assert_eq!(selected, vec![a1, a2, a3]);
        select_strip(&mut selected, &mut last, &order, &a2, true, false);
        assert_eq!(selected, vec![a1, a3]);
        select_strip(&mut selected, &mut last, &order, &b1, true, false);
        assert_eq!(selected, vec![a1, a3, b1]);
        select_strip(&mut selected, &mut last, &order, &b2, false, false);
        assert_eq!(selected, vec![b2]);
    }

    #[test]
    fn send_button_text_shows_bus_name_and_level_and_accent_follows_bus_color() {
        assert_eq!(send_button_text("Music", -6.0), "Music -6.0 dB");
        assert_eq!(send_button_text("Music", 0.0), "Music +0.0 dB");
        assert_eq!(send_button_text("Music", -100.0), "Music -inf");
        let b1 = Bus::first();
        let mut bus = Bus::next(std::slice::from_ref(&b1), TrackFormat::Stereo);
        assert_eq!(bus_accent(&bus), Color32::from_rgb(235, 110, 30));
        bus.color = Some("teal".into());
        assert_eq!(bus_accent(&bus), Color32::from_rgb(0, 150, 150));
        let mut buses = vec![Bus::first()];
        for _ in 0..3 {
            buses.push(Bus::next(&buses, TrackFormat::Stereo));
        }
        let shared = BusSend::shared(vec![buses[2].id, buses[3].id]);
        assert_eq!(
            send_button_text(&shared.strip_label(&buses), -6.0),
            "+ Bus 3 -6.0 dB"
        );
        assert_eq!(
            send_button_text(&shared.label(&buses), -6.0),
            "Bus 3 + Bus 4 -6.0 dB"
        );
    }

    #[test]
    fn vca_assign_targets_and_commands_cover_plain_alt_and_ctrl_alt() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1_slot =
            vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
                .unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1_slot).is_none() {
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet())
                .push(vidcut_project::model::Track::new(
                    id,
                    vidcut_project::model::TrackKind::Audio,
                ));
        }
        let id = p.alloc_track_id();
        p.tracks_mut(&p.open_sheet())
            .push(vidcut_project::model::Track::new(
                id,
                vidcut_project::model::TrackKind::Audio,
            ));
        bridge::given(
            &mut p,
            json!([
                { "method": "bus.add", "params": { "format": "stereo" } },
                { "method": "vca.assign", "params": { "strip": "A1", "vca": "VCA1" } },
            ]),
        );

        let sheet = p.open_sheet();
        let a2_slot =
            vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 2)
                .unwrap();
        let a1 = MixerStrip::Track(p.tracks(&sheet).id_of_slot(a1_slot).unwrap());
        let a2 = MixerStrip::Track(p.tracks(&sheet).id_of_slot(a2_slot).unwrap());
        let b1 = MixerStrip::Bus(p.buses()[0].id);
        let b2 = MixerStrip::Bus(p.buses()[1].id);
        let mut vcas = VcaId::all();
        let v1 = vcas.next();
        let v2 = vcas.next();

        let plain = vca_assign_targets(&p, &sheet, &a2, &[], v1, false, false);
        assert_eq!(plain, vec![a2]);
        assert_eq!(
            vca_assign_command(&plain, v1),
            Some(Request::Sound(SoundCommand::VcaAssign {
                strip: StripRef::Id(a2),
                vca: v1,
            }))
        );

        let selected = vec![a2, b2];
        let alt = vca_assign_targets(&p, &sheet, &a1, &selected, v1, true, false);
        assert_eq!(alt, vec![a2, b2]);
        let Request::Project(ProjectCommand::Apply { commands, .. }) =
            vca_assign_command(&alt, v1).unwrap()
        else {
            panic!("expected apply");
        };
        assert_eq!(commands.len(), 2);

        let fallback = vca_assign_targets(&p, &sheet, &a2, &[], v1, true, false);
        assert_eq!(fallback, vec![a2]);

        let all = vca_assign_targets(&p, &sheet, &a1, &[], v2, false, true);
        assert_eq!(all, vec![a1, a2, b1, b2]);
    }
}
