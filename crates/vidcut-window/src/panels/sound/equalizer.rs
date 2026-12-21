use std::ops::RangeInclusive;
use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, Sense, Shape, Stroke, pos2, vec2};
use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::equalizer::{self, Curve, FREQUENCY, GAIN, Q, kinds, label, response_db};
use vidcut_project::model::{ClipId, EqBand, EqKind, Equalizer, Project, TrackEqualizer};
use vidcut_project::sound_sets::{EqBandSet, EqualizerSet};

use crate::controls::number::Number;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use crate::panels::inspector::switched_fold;
use crate::panels::timeline::tools::landing;

const GRAPH_HEIGHT: f32 = 120.0;
const GRAPH_DB: f64 = 24.0;
const GRID_HZ: [f64; 3] = [100.0, 1000.0, 10000.0];
const MENU_WIDTH: f32 = 72.0;
const HANDLE: f32 = 8.0;

#[derive(Debug, Clone)]
pub(crate) struct Draft<E = Equalizer, K = ClipId> {
    pub(crate) owners: Vec<K>,
    pub(crate) from: E,
    pub(crate) to: E,
    pub(crate) since: Option<Instant>,
}

pub(super) trait Bands: Curve + PartialEq {
    fn bands_mut(&mut self) -> &mut [EqBand; 6];
    fn switched_on(&self) -> Self;
}

impl Bands for Equalizer {
    fn bands_mut(&mut self) -> &mut [EqBand; 6] {
        &mut self.bands
    }

    fn switched_on(&self) -> Self {
        Self {
            on: true,
            ..self.clone()
        }
    }
}

impl Bands for TrackEqualizer {
    fn bands_mut(&mut self) -> &mut [EqBand; 6] {
        &mut self.bands
    }

    fn switched_on(&self) -> Self {
        Self {
            on: true,
            ..self.clone()
        }
    }
}

pub(super) struct Limits<'a> {
    pub(super) kinds: &'static [EqKind],
    pub(super) gain: RangeInclusive<f64>,
    pub(super) q: RangeInclusive<f64>,
    pub(super) takes_q: &'a dyn Fn(EqKind) -> bool,
}

fn across(hz: f64) -> f32 {
    let (low, high) = (*FREQUENCY.start(), *FREQUENCY.end());
    ((hz / low).log10() / (high / low).log10()) as f32
}

pub(super) fn hertz(share: f32) -> f64 {
    let (low, high) = (*FREQUENCY.start(), *FREQUENCY.end());
    low * (high / low).powf(f64::from(share))
}

pub(super) fn curve<E: Bands>(eq: &E, rate: u32, rect: Rect, top: f64) -> Vec<egui::Pos2> {
    let shape = eq.switched_on();
    let half = rect.height() / 2.0;
    let steps = rect.width().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let share = i as f32 / steps as f32;
            let db = response_db(&shape, hertz(share), rate).clamp(-top, top);
            pos2(
                rect.left() + share * rect.width(),
                rect.center().y - (db / top) as f32 * half,
            )
        })
        .collect()
}

pub(super) fn graph<E: Bands>(
    ui: &mut egui::Ui,
    eq: &mut E,
    rate: u32,
    gain: RangeInclusive<f64>,
    top: f64,
) -> bool {
    let size = vec2(ui.available_width(), GRAPH_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let c = theme::colors();
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let line = Stroke::new(1.0, c.line);
    for hz in GRID_HZ {
        let x = rect.left() + across(hz) * rect.width();
        painter.vline(x, rect.y_range(), line);
    }
    painter.hline(rect.x_range(), rect.center().y, line);
    let half = rect.height() / 2.0;
    let height_of = |db: f64| rect.center().y - (db / top) as f32 * half;
    let mut held = false;
    for (i, band) in eq.bands_mut().iter_mut().enumerate().filter(|(_, b)| b.on) {
        let lifts = equalizer::takes_gain(band.kind);
        let place = |b: &EqBand| {
            let db = if lifts { b.gain.clamp(-top, top) } else { 0.0 };
            pos2(rect.left() + across(b.freq) * rect.width(), height_of(db))
        };
        let hit = Rect::from_center_size(place(band), vec2(HANDLE, HANDLE) * 2.0);
        let id = ui.scope_id().with(("equalizer-handle", i));
        let response = ui.interact(hit, id, Sense::drag());
        held |= response.dragged();
        if let Some(p) = response
            .interact_pointer_pos()
            .filter(|_| response.dragged())
        {
            let share = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            band.freq = hertz(share).round();
            if lifts {
                let db = f64::from((rect.center().y - p.y) / half) * top;
                band.gain = ((db * 10.0).round() / 10.0).clamp(*gain.start(), *gain.end());
            }
        }
        let at = place(band);
        painter.circle_filled(at, HANDLE, c.selection);
        let font = FontId::proportional(11.0);
        let number = (i + 1).to_string();
        painter.text(at, Align2::CENTER_CENTER, number, font, c.selected_text);
    }
    let points = curve(eq, rate, rect, top);
    painter.add(Shape::line(points, Stroke::new(1.5, c.selection)));
    held
}

pub(super) fn number(
    ui: &mut egui::Ui,
    free: bool,
    value: &mut f64,
    range: RangeInclusive<f64>,
    speed: f64,
    decimals: usize,
    unit: &str,
) -> bool {
    let kept = *value;
    let shown = format!("{kept:.decimals$}");
    let typed_unit: String = unit.chars().filter(|c| !c.is_whitespace()).collect();
    ui.add_enabled(
        free,
        Number::new(value)
            .update_while_editing(false)
            .range(range)
            .speed(speed)
            .fixed_decimals(decimals)
            .custom_formatter(move |v, _| format!("{v:.decimals$}"))
            .custom_parser(move |text| {
                let text: String = text
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .map(|c| if c == '\u{2212}' { '-' } else { c })
                    .collect();
                let text = text.strip_suffix(typed_unit.as_str()).unwrap_or(&text);
                if text == shown {
                    Some(kept)
                } else {
                    text.parse().ok()
                }
            })
            .suffix(unit),
    )
    .dragged()
}

pub(super) fn band_row(ui: &mut egui::Ui, i: usize, band: &mut EqBand, limits: &Limits) -> bool {
    ui.checkbox(&mut band.on, (i + 1).to_string());
    egui::ComboBox::from_id_salt(("equalizer-kind", i))
        .selected_text(label(band.kind))
        .width(MENU_WIDTH)
        .show_ui(ui, |ui| {
            for kind in limits.kinds {
                ui.selectable_value(&mut band.kind, *kind, label(*kind));
            }
        });
    let speed = band.freq * 0.01;
    let mut held = number(ui, true, &mut band.freq, FREQUENCY, speed, 0, " Hz");
    let gain = equalizer::takes_gain(band.kind);
    held |= number(ui, gain, &mut band.gain, limits.gain.clone(), 0.1, 1, " dB");
    if (limits.takes_q)(band.kind) {
        held |= number(ui, true, &mut band.q, limits.q.clone(), 0.02, 1, "");
    } else {
        ui.label("");
    }
    held
}

pub(super) fn band_changes(from: &[EqBand; 6], to: &[EqBand; 6]) -> Vec<EqBandSet> {
    from.iter()
        .zip(to)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| EqBandSet {
            band: (i + 1) as u32,
            on: (a.on != b.on).then_some(b.on),
            kind: (a.kind != b.kind).then_some(b.kind),
            freq: (a.freq != b.freq).then_some(b.freq),
            gain: (a.gain != b.gain).then_some(b.gain),
            q: (a.q != b.q).then_some(b.q),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum CopiedEqualizer {
    Clip(Equalizer),
    Track(TrackEqualizer),
}

impl CopiedEqualizer {
    pub(super) fn for_clip(&self) -> Equalizer {
        match self {
            Self::Clip(eq) => eq.clone(),
            Self::Track(eq) => equalizer::from_track(eq),
        }
    }

    pub(super) fn for_track(&self, base: &TrackEqualizer) -> TrackEqualizer {
        match self {
            Self::Track(eq) => eq.clone(),
            Self::Clip(eq) => equalizer::track::from_clip(eq, base),
        }
    }
}

pub(super) fn full_bands(bands: &[EqBand; 6]) -> Vec<EqBandSet> {
    bands
        .iter()
        .enumerate()
        .map(|(i, b)| EqBandSet {
            band: (i + 1) as u32,
            on: Some(b.on),
            kind: Some(b.kind),
            freq: Some(b.freq),
            gain: Some(b.gain),
            q: Some(b.q),
        })
        .collect()
}

pub(super) fn full_clip(eq: &Equalizer) -> EqualizerSet {
    EqualizerSet {
        on: Some(eq.on),
        bands: full_bands(&eq.bands),
    }
}

fn change(from: &Equalizer, to: &Equalizer) -> Option<EqualizerSet> {
    let bands = band_changes(&from.bands, &to.bands);
    (from.on != to.on || !bands.is_empty()).then_some(EqualizerSet {
        on: Some(to.on),
        bands,
    })
}

fn clip_refs(clips: &[ClipId]) -> OneOrMany<ClipRef> {
    OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect())
}

impl Workspace {
    pub(crate) fn equalizer_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
    ) {
        let stored_of = |&id: &ClipId| {
            p.clip(sheet_id, id)
                .and_then(|c| c.clip.audio.as_ref())
                .and_then(|a| a.equalizer.clone())
                .unwrap_or_else(equalizer::usual)
        };
        let stored = stored_of(&clips[0]);
        let draft = self.sound.clip_equalizer.take().filter(|d| {
            d.owners == clips
                && d.since
                    .is_none_or(|t| landing(&d.to, t.elapsed(), &d.from, &stored).is_some())
        });
        let shown = draft
            .as_ref()
            .map_or_else(|| stored.clone(), |d| d.to.clone());
        let mut eq = shown.clone();
        let changed = clips.iter().any(|id| stored_of(id) != equalizer::usual());
        let has_copy = self.sound.copied_equalizer.is_some();
        let count = clips.len();
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
                let paste = ui
                    .add_enabled(has_copy, egui::Button::new("Paste"))
                    .clicked();
                let copy = ui.button("Copy").clicked();
                if count > 1 {
                    ui.label(dim(format!("{count} clips")));
                }
                (copy, paste, reset)
            })
            .inner
        };
        let rate = p.settings.sample_rate;
        let mut held = false;
        let (flipped, (copy, paste, reset)) =
            switched_fold(ui, "Equalizer", Some(shown.on), header, |ui| {
                ui.add_enabled_ui(eq.on, |ui| {
                    held |= graph(ui, &mut eq, rate, GAIN, GRAPH_DB);
                    egui::Grid::new("inspector-equalizer")
                        .num_columns(5)
                        .spacing([6.0, 6.0])
                        .show(ui, |ui| {
                            for name in ["Band", "Filter", "Frequency", "Gain", "Q"] {
                                ui.label(dim(name));
                            }
                            ui.end_row();
                            for (i, band) in eq.bands.iter_mut().enumerate() {
                                let limits = Limits {
                                    kinds: kinds(i),
                                    gain: GAIN,
                                    q: Q,
                                    takes_q: &equalizer::takes_q,
                                };
                                held |= band_row(ui, i, band, &limits);
                                ui.end_row();
                            }
                        });
                });
            });
        let draft_of = |from: Equalizer, to: Equalizer, since: Option<Instant>| Draft {
            owners: clips.to_vec(),
            from,
            to,
            since,
        };
        let now = Some(Instant::now());
        if copy {
            self.sound.copied_equalizer = Some(CopiedEqualizer::Clip(shown));
            self.sound.clip_equalizer = draft;
        } else if paste
            && let Some(target) = self
                .sound
                .copied_equalizer
                .as_ref()
                .map(CopiedEqualizer::for_clip)
        {
            self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                equalizer: Some(Some(full_clip(&target))),
                ..ClipSet::new(clip_refs(clips))
            })));
            self.sound.clip_equalizer = Some(draft_of(stored, target, now));
        } else if reset {
            let ids: Vec<ClipId> = clips
                .iter()
                .copied()
                .filter(|id| stored_of(id) != equalizer::usual())
                .collect();
            self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                equalizer: Some(None),
                ..ClipSet::new(clip_refs(&ids))
            })));
            self.sound.clip_equalizer = Some(draft_of(stored, equalizer::usual(), now));
        } else if let Some(on) = flipped {
            let ids: Vec<ClipId> = clips
                .iter()
                .copied()
                .filter(|id| stored_of(id).on != on)
                .collect();
            if !ids.is_empty() {
                self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                    equalizer: Some(Some(EqualizerSet {
                        on: Some(on),
                        ..EqualizerSet::default()
                    })),
                    ..ClipSet::new(clip_refs(&ids))
                })));
                let to = Equalizer { on, ..shown };
                self.sound.clip_equalizer = Some(draft_of(stored, to, now));
            }
        } else if held {
            self.sound.clip_equalizer = Some(draft_of(stored, eq, None));
        } else if eq != shown || draft.as_ref().is_some_and(|d| d.since.is_none()) {
            if let Some(change) = change(&stored, &eq) {
                self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                    equalizer: Some(Some(change)),
                    ..ClipSet::new(clip_refs(clips))
                })));
                self.sound.clip_equalizer = Some(draft_of(stored, eq, now));
            }
        } else {
            self.sound.clip_equalizer = draft;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_equalizer_roundtrips_clip_and_track_payloads() {
        let mut clip_eq = equalizer::first();
        clip_eq.bands[3].gain = 18.0;
        let copied = CopiedEqualizer::Clip(clip_eq.clone());
        assert_eq!(copied.for_clip(), clip_eq);
        let set = full_clip(&copied.for_clip());
        assert!(equalizer::check(&set).is_ok());

        let tr = copied.for_track(&equalizer::track::first());
        assert_eq!(tr.bands[3].gain, 18.0);
        assert_eq!(CopiedEqualizer::Track(tr).for_clip().bands[3].gain, 18.0);
    }
}
