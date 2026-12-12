use super::geometry::MARK_BAND;
use super::geometry::Scale;
use super::gesture::Gesture;
use crate::gui::theme;
use eframe::egui;
use eframe::egui::Align2;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::RichText;
use eframe::egui::Sense;
use eframe::egui::pos2;
use eframe::egui::vec2;
use serde_json::Value;
use serde_json::json;
use vidcut_core::model::Clip;
use vidcut_core::model::MarkPart;
use vidcut_core::model::Project;
use vidcut_core::model::TrackKind;
use vidcut_core::model::TrackView;
use vidcut_core::ops;
use vidcut_core::ops::implied::Implied;

use super::geometry;
use super::paint;
use super::{
    BADGE, BOX_CONTROL, LOWER_ROWS, LOWER_RULER, RING, SWATCH, SWATCH_GAP, UPPER_OTHER,
    UPPER_RULER, UPPER_TRACK,
};

pub(super) mod icon {
    pub use egui_phosphor::regular::{
        ARROW_SQUARE_IN as INSERT_CLIP, ARROWS_IN_LINE_HORIZONTAL as DYNAMIC_TRIM,
        ARROWS_IN_LINE_VERTICAL as SHRINK, ARROWS_LEFT_RIGHT as RIPPLE,
        ARROWS_OUT_LINE_HORIZONTAL as SYNC_LOCK, ARROWS_OUT_LINE_VERTICAL as ENLARGE,
        BOOKMARK_SIMPLE as MARKER, BRACKETS_SQUARE as TRIM_TOOL, CARET_DOWN as CLIP_FILTER,
        CURSOR as SELECTION_TOOL, DIAMONDS_FOUR as KEYFRAMES, EYE as VIDEO_ON,
        EYE_SLASH as VIDEO_OFF, FILM_STRIP as VIDEO_ONLY, KNIFE as BLADE_TOOL,
        LAYOUT as VIEW_OPTIONS, LINK as LINKED, LINK_BREAK as UNLINKED,
        LIST_PLUS as TIMELINE_ACTIONS, LOCK_KEY as POSITION_LOCK, LOCK_SIMPLE as LOCKED,
        LOCK_SIMPLE_OPEN as UNLOCKED, MAGNET as SNAP, MUSIC_NOTES as AUDIO_ONLY,
        PENCIL_SIMPLE as EDIT_ACTIONS, SCISSORS as SPLIT, SLIDERS_HORIZONTAL as TIMELINE_OPTIONS,
        SPEAKER_HIGH as AUDIO_ON, SPEAKER_SLASH as AUDIO_OFF, SWAP as REPLACE_CLIP,
        TRAY_ARROW_DOWN as OVERWRITE_CLIP,
    };
}

pub(super) fn upper_others(p: &Project) -> f32 {
    (p.tracks.len().saturating_sub(1) + p.subtitles.len()).min(6) as f32
}

pub(super) fn upper_height(p: &Project, one: bool) -> f32 {
    match one {
        true => 0.0,
        false => UPPER_RULER + UPPER_TRACK + UPPER_OTHER * upper_others(p) + 6.0,
    }
}

pub(super) fn tracks_least(p: &Project, one: bool) -> f32 {
    upper_height(p, one) + LOWER_RULER + 2.0 + LOWER_ROWS[0]
}

pub(super) fn icon_toggle(ui: &mut egui::Ui, icon: &str, name: &str, on: bool) -> egui::Response {
    let size = (ui.max_rect().width() - 4.0).clamp(11.0, 15.0);
    let r = ui.add(egui::Button::selectable(on, RichText::new(icon).size(size)));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    r
}

pub(super) fn spread(area: Rect, n: usize) -> Vec<Rect> {
    let w = area.width() / n as f32;
    (0..n)
        .map(|i| {
            let x = area.left() + w * i as f32;
            Rect::from_min_max(pos2(x, area.top()), pos2(x + w, area.bottom()))
        })
        .collect()
}

pub(super) fn slot(ui: &mut egui::Ui, cell: Rect) -> egui::Ui {
    let row = Rect::from_center_size(cell.center(), vec2(cell.width(), BOX_CONTROL + 4.0));
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    )
}

pub(in crate::gui) fn label_line(ui: &egui::Ui, label: Rect) {
    let x = label.left().round() - 0.5;
    ui.painter().vline(
        x,
        label.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

pub(super) fn format_label(ui: &egui::Ui, at: Rect, t: TrackView<'_>) {
    ui.painter()
        .with_clip_rect(at.intersect(ui.clip_rect()))
        .text(
            at.right_center() - vec2(2.0, 0.0),
            Align2::RIGHT_CENTER,
            t.format.label(),
            egui::TextStyle::Small.resolve(ui.style()),
            theme::colors().text_dim,
        );
}

pub(in crate::gui) fn track_color_menu(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    let mut picked = None;
    if ui
        .add(egui::Button::selectable(current.is_none(), "Default Color"))
        .clicked()
    {
        picked = Some(String::new());
    }
    for (name, [r, g, b]) in ops::track_colors() {
        let title = theme::color_title(name);
        let clicked = ui
            .horizontal(|ui| {
                let (swatch, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let color = egui::Color32::from_rgb(*r, *g, *b);
                ui.painter().rect_filled(swatch, 2.0, color);
                ui.add(egui::Button::selectable(current == Some(*name), title))
                    .clicked()
            })
            .inner;
        if clicked {
            picked = Some(name.to_string());
        }
    }
    picked
}

pub(super) fn track_title(t: TrackView<'_>) -> String {
    t.name.clone().unwrap_or_else(|| match t.kind {
        TrackKind::Video => format!("Video {}", t.number()),
        TrackKind::Audio => format!("Audio {}", t.number()),
    })
}

pub(super) fn every_track(
    p: &Project,
    kind: Option<TrackKind>,
    field: &str,
    on: bool,
    label: &str,
) -> Value {
    let commands: Vec<Value> = (p.tracks.iter())
        .filter(|x| kind.is_none_or(|k| x.kind == k))
        .map(|x| {
            let mut params = json!({ "track": x.id });
            params[field] = json!(on);
            json!({ "method": "track.set", "params": params })
        })
        .collect();
    json!({ "commands": commands, "label": label })
}

pub(super) fn kind_title(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "All Video Tracks",
        TrackKind::Audio => "All Audio Tracks",
    }
}

pub(super) fn header_button(
    ui: &mut egui::Ui,
    at: Rect,
    icon: &str,
    name: &str,
    lit: bool,
) -> egui::Response {
    let r = ui.put(
        at,
        egui::Button::selectable(lit, RichText::new(icon).size(13.0)),
    );
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, name));
    r
}

pub(super) fn colored_header_button(
    ui: &mut egui::Ui,
    at: Rect,
    icon: &str,
    name: &str,
    (lit, red): (bool, bool),
) -> egui::Response {
    if !red {
        return header_button(ui, at, icon, name, lit);
    }
    let text = RichText::new(icon).size(13.0).color(theme::colors().error);
    let r = ui.put(at, egui::Button::selectable(lit, text));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, name));
    r
}

pub(super) fn held_header_button(ui: &mut egui::Ui, at: Rect, icon: &str, name: &str, lit: bool) {
    let text = RichText::new(icon).size(13.0).color(theme::AUTOMATION);
    let mut held = ui.new_child(egui::UiBuilder::new().max_rect(at).disabled());
    let r = held.put(at, egui::Button::selectable(lit, text));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, false, lit, name));
}

pub(super) fn marker_field() -> f32 {
    let n = ops::MARKER_COLORS.len() as f32;
    n * SWATCH + (n - 1.0) * SWATCH_GAP
}

pub(super) fn marker_colors(ui: &mut egui::Ui, color: &mut String) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SWATCH_GAP;
        for name in ops::MARKER_COLORS {
            if color_button(ui, name, color == name).clicked() {
                *color = name.to_string();
            }
        }
    });
}

pub(super) fn color_button(ui: &mut egui::Ui, name: &str, on: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(SWATCH), Sense::click());
    let title = theme::color_title(name);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &title));
    let c = theme::colors();
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(3), paint::marker_color(name));
    let ring = if on {
        Some(egui::Stroke::new(2.0, c.text))
    } else if r.hovered() {
        Some(egui::Stroke::new(1.0, c.text_dim))
    } else {
        None
    };
    if let Some(ring) = ring {
        painter.rect_stroke(
            rect.expand(RING),
            egui::CornerRadius::same(5),
            ring,
            egui::StrokeKind::Inside,
        );
    }
    r.on_hover_text(title)
}
pub(super) fn on_badge(c: &Clip, r: &geometry::TrackRect, pos: Pos2, x0: f32) -> bool {
    let dy = match c.video && r.audio_top - r.rect.top() > 3.0 {
        true => r.audio_top - pos.y,
        false => pos.y - r.rect.top(),
    };
    (0.0..BADGE).contains(&dy) && pos.x - x0.max(r.rect.left()) < BADGE
}

pub(super) fn mark_grab(
    p: &Project,
    ruler: Rect,
    scale: &Scale,
    pos: Pos2,
    preview: Option<&(String, Implied)>,
) -> Option<Gesture> {
    let split = p.marks.audio.is_some();
    let top = match split {
        true => ruler.top(),
        false => ruler.bottom() - MARK_BAND,
    };
    let band = Rect::from_x_y_ranges(ruler.x_range(), top..=ruler.bottom() + 2.0);
    if !band.contains(pos) {
        return None;
    }
    let near = |f: i64| (scale.xf(f) - pos.x).abs() <= 5.0;
    if let Some(k) = p.markers.iter().find(|k| near(k.at)) {
        return Some(Gesture::Marker {
            id: k.id.clone(),
            from: k.at,
        });
    }
    let part = split.then(|| match pos.y > ruler.center().y + 2.0 {
        true => MarkPart::Audio,
        false => MarkPart::Video,
    });
    let pair = p.marks.of(part.unwrap_or(MarkPart::Video));
    let (is_in, from) = match (pair.mark_in, pair.mark_out) {
        (Some(i), _) if near(i) => (true, i),
        (_, Some(o)) if near(o) => (false, o),
        _ => {
            let (media, implied) = preview.filter(|(_, i)| i.on_timeline() && near(i.frame()))?;
            return Some(Gesture::PreviewMark {
                media: media.clone(),
                implied: *implied,
            });
        }
    };
    Some(Gesture::Mark { is_in, from, part })
}

pub(super) fn focus(m: &crate::gui::history::Marks) -> Option<(i64, i64)> {
    let from = m.spans.iter().map(|s| s.from).min()?;
    let to = m.spans.iter().map(|s| s.to).max()?;
    Some((from, to))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Toolbar {
    ViewOptions,
    Title,
    Insert,
    Overwrite,
    Replace,
    Snap,
    Linked,
    PositionLock,
    Flag,
    Render,
    Clips,
    Filter,
    Monitor,
    BusAssign,
    Automation,
    FollowsEdit,
    Pencil,
    Recording,
    Marks,
    ZoomOut,
    ZoomIn,
    Summary,
}

pub(super) fn renumbered(id: &str, removed: &str) -> Option<String> {
    let split = |x: &str| {
        let n: usize = x.get(1..)?.parse().ok()?;
        Some((x.get(..1)?.to_string(), n))
    };
    let (Some((k, n)), Some((rk, rn))) = (split(id), split(removed)) else {
        return Some(id.to_string());
    };
    match (k == rk, n.cmp(&rn)) {
        (true, std::cmp::Ordering::Equal) => None,
        (true, std::cmp::Ordering::Greater) => Some(format!("{k}{}", n - 1)),
        _ => Some(id.to_string()),
    }
}
