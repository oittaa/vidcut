use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Rect, Sense, Stroke, pos2,
};
use vidcut_commands::{Page, ViewerMode};
use vidcut_project::waveform::Waveform;

use crate::bridge::PlayerId;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::paint::wave_columns;

pub(super) const SPANS: [(f64, &str); 7] = [
    (0.5, "0.5 s"),
    (1.0, "1 s"),
    (2.0, "2 s"),
    (5.0, "5 s"),
    (10.0, "10 s"),
    (30.0, "30 s"),
    (60.0, "1 min"),
];
pub(super) const USUAL_SPAN: usize = 3;
const OVERVIEW: f32 = 36.0;
const GAP: f32 = 4.0;
const LANE_GAP: f32 = 2.0;

struct Sound {
    wave: Arc<Waveform>,
    origin: f64,
    rate: f64,
    frames: i64,
    at: i64,
    marks: (i64, i64),
}

impl Sound {
    fn secs(&self, frame: f64) -> f64 {
        self.origin + frame / self.rate
    }

    fn lanes(&self) -> Vec<(&Waveform, usize)> {
        let streams: Vec<&Waveform> = match self.wave.sources.is_empty() {
            true => vec![&*self.wave],
            false => self.wave.sources.iter().collect(),
        };
        streams
            .into_iter()
            .flat_map(|w| (0..w.channels()).map(move |ch| (w, ch)))
            .collect()
    }
}

impl Workspace {
    pub(super) fn audio_track_on(&self, mode: ViewerMode) -> bool {
        self.desk.page == Page::Edit
            && self.two_viewers()
            && mode.is_source()
            && self.pages.edit().audio_track
    }

    fn open_sound(&self) -> Option<Sound> {
        let (media, at) = self.snap.source_at()?;
        let p = self.project()?;
        let m = p.media(media)?;
        Some(Sound {
            wave: self.snap.waveforms.get(&media)?.clone(),
            origin: m.origin(),
            rate: m.rate(p.settings.fps).as_f64().max(1.0),
            frames: p.clip_frames(m).max(1),
            at,
            marks: self.marked_range(media),
        })
    }

    fn open_silent(&self) -> bool {
        let Some((media, _)) = self.snap.source_at() else {
            return false;
        };
        self.project()
            .and_then(|p| p.media(media))
            .is_some_and(|m| m.info.audio.is_empty())
    }

    pub(super) fn audio_track_view(&mut self, ui: &mut egui::Ui, area: Rect, idle: bool) {
        let sense = match idle {
            true => Sense::hover(),
            false => Sense::click_and_drag(),
        };
        let resp = ui.allocate_rect(area, sense);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let Some(s) = self.open_sound() else {
            if !self.open_silent() {
                return;
            }
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "The open clip has no sound",
                FontId::proportional(14.0),
                theme::colors().text_dim,
            );
            return;
        };
        let overview = Rect::from_min_max(area.min, pos2(area.right(), area.top() + OVERVIEW));
        let main = Rect::from_min_max(pos2(area.left(), overview.bottom() + GAP), area.max);
        let span = self.viewer.audio_zoom() * s.rate;
        let start = s.at as f64 - span / 2.0;
        let whole = |x: f32| {
            f64::from(x - overview.left()) / f64::from(overview.width().max(1.0)) * s.frames as f64
        };
        let near =
            |x: f32| start + f64::from(x - main.left()) / f64::from(main.width().max(1.0)) * span;
        let style = self.timeline.options().waveform_style;
        paint_overview(&painter, overview, &s, (start, start + span), style);
        paint_lanes(&painter, main, &s, (start, span), style);
        if idle {
            return;
        }
        let Some(q) = resp.interact_pointer_pos() else {
            return;
        };
        let key = ui.scope_id().with("audio-track-press");
        if resp.drag_started() {
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(q);
            ui.data_mut(|d| d.insert_temp(key, (press.x, s.at, overview.contains(press))));
        }
        let held = ui.data(|d| d.get_temp::<(f32, i64, bool)>(key));
        let width = f64::from(main.width().max(1.0));
        let to = match (resp.clicked(), resp.dragged(), held) {
            (true, _, _) if overview.contains(q) => Some(whole(q.x)),
            (true, _, _) => Some(near(q.x)),
            (_, true, Some((_, _, true))) => Some(whole(q.x)),
            (_, true, Some((x, at, false))) => Some(at as f64 - f64::from(q.x - x) / width * span),
            _ => None,
        };
        if let Some(to) = to {
            let to = (to.round() as i64).clamp(0, s.frames - 1);
            if to != s.at {
                let place = self.snap.source_position(to);
                self.seek(PlayerId::Source, place, resp.dragged());
            }
        }
    }
}

fn marked(painter: &Painter, rect: Rect, (a, b): (f32, f32)) {
    let r = Rect::from_x_y_ranges(a.max(rect.left())..=b.min(rect.right()), rect.y_range());
    if r.width() > 0.0 {
        painter.rect_filled(r, CornerRadius::ZERO, Color32::from_white_alpha(18));
    }
}

fn paint_overview(
    painter: &Painter,
    rect: Rect,
    s: &Sound,
    (from, to): (f64, f64),
    style: vidcut_commands::WaveformStyle,
) {
    painter.rect_filled(rect, CornerRadius::same(2), theme::colors().audio);
    let per_px = s.frames as f64 / f64::from(rect.width().max(1.0));
    let x = |f: f64| rect.left() + (f / per_px) as f32;
    if s.marks != (0, s.frames) {
        marked(painter, rect, (x(s.marks.0 as f64), x(s.marks.1 as f64)));
    }
    wave_columns(painter, rect, style, |px| {
        let f = f64::from(px - rect.left()) * per_px;
        s.wave.column(s.secs(f), s.secs(f + per_px))
    });
    let window = Rect::from_x_y_ranges(x(from)..=x(to).max(x(from) + 2.0), rect.y_range());
    painter.rect_stroke(
        window,
        CornerRadius::same(1),
        Stroke::new(1.0, Color32::WHITE),
        egui::StrokeKind::Inside,
    );
    let at = x(s.at as f64);
    painter.vline(at, rect.y_range(), Stroke::new(1.0, theme::colors().accent));
}

fn paint_lanes(
    painter: &Painter,
    rect: Rect,
    s: &Sound,
    (start, span): (f64, f64),
    style: vidcut_commands::WaveformStyle,
) {
    let lanes = s.lanes();
    let n = lanes.len().max(1) as f32;
    let h = ((rect.height() - LANE_GAP * (n - 1.0)) / n).max(4.0);
    let per_px = span / f64::from(rect.width().max(1.0));
    let x = |f: f64| rect.left() + ((f - start) / per_px) as f32;
    for (i, (w, ch)) in lanes.into_iter().enumerate() {
        let top = rect.top() + i as f32 * (h + LANE_GAP);
        let lane = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), top + h));
        painter.rect_filled(lane, CornerRadius::same(2), theme::colors().audio);
        if s.marks != (0, s.frames) {
            marked(painter, lane, (x(s.marks.0 as f64), x(s.marks.1 as f64)));
        }
        wave_columns(painter, lane, style, |px| {
            let f = start + f64::from(px - rect.left()) * per_px;
            if f < 0.0 || f >= s.frames as f64 {
                return None;
            }
            w.channel_column(ch, s.secs(f), s.secs(f + per_px))
        });
        painter.text(
            lane.left_top() + egui::vec2(4.0, 2.0),
            Align2::LEFT_TOP,
            (i + 1).to_string(),
            FontId::proportional(10.0),
            theme::colors().text_dim,
        );
    }
    let at = x(s.at as f64);
    painter.vline(at, rect.y_range(), Stroke::new(1.0, theme::colors().accent));
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn audio_zoom(&self) -> f64 {
        SPANS[self.audio_zoom.min(SPANS.len() - 1)].0
    }

    pub(crate) fn set_audio_zoom(&mut self, seconds: f64) -> Result<(), String> {
        match SPANS.iter().position(|(s, _)| *s == seconds) {
            Some(i) => {
                self.audio_zoom = i;
                Ok(())
            }
            None => Err("The zoom is 0.5, 1, 2, 5, 10, 30 or 60 seconds".into()),
        }
    }

    pub(super) fn audio_zoom_menu(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let mut at = self.audio_zoom.min(SPANS.len() - 1);
        let r = egui::ComboBox::from_id_salt("audio-track-zoom")
            .selected_text(SPANS[at].1)
            .width(64.0)
            .show_ui(ui, |ui| {
                for (i, (_, name)) in SPANS.iter().enumerate() {
                    ui.selectable_value(&mut at, i, *name);
                }
            });
        self.audio_zoom = at;
        r.response.on_hover_text("Audio Zoom")
    }
}
