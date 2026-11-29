use std::time::Instant;

use eframe::egui::{self, CursorIcon, Pos2, Rect, Stroke, Vec2, vec2};
use serde_json::json;
use vidcut_core::effect_keys::Keyed;
use vidcut_core::model::{Effect, EffectValue, Picture};
use vidcut_core::place::{OnFrame, point_value};

use super::placing::{effect_frame, target};
use super::timeline::tools::landing;
use super::workspace::Workspace;

const GRAB: f32 = 6.0;
const ARM: f32 = 10.0;
const PLACES: i32 = 4;

#[derive(Debug, Clone)]
struct Held {
    clip: String,
    effect: usize,
    value: EffectValue,
    from: Pos2,
    point: [f64; 2],
    on: OnFrame,
    frame: i64,
    start: Picture,
    now: Picture,
}

#[derive(Debug, Default)]
pub struct Grab {
    held: Option<Held>,
    landing: Option<(String, Picture, Instant, Picture)>,
}

#[derive(Debug, Clone, Copy)]
struct Spot {
    effect: usize,
    value: EffectValue,
    point: [f64; 2],
    at: Pos2,
}

pub(super) fn has_point(e: &Effect) -> bool {
    e.on && point_value(&e.kind).is_some()
}

fn rounded(v: f64) -> f64 {
    let k = 10f64.powi(PLACES);
    (v * k).round() / k
}

fn spots(on: &OnFrame, p: &Picture, frame: i64, screen: impl Fn([f64; 2]) -> Pos2) -> Vec<Spot> {
    p.effects
        .iter()
        .enumerate()
        .filter(|(_, e)| e.on)
        .filter_map(|(effect, e)| {
            let (value, point) = on.point_of(&e.sampled(frame as f64).kind)?;
            Some(Spot {
                effect,
                value,
                point,
                at: screen(point),
            })
        })
        .collect()
}

fn moved(h: &Held, d: Vec2, scale: Vec2) -> Option<Picture> {
    let e = h.start.effects.get(h.effect)?;
    let to = [
        h.point[0] + f64::from(d.x / scale.x),
        h.point[1] + f64::from(d.y / scale.y),
    ];
    let place = h.on.place_of(&e.sampled(h.frame as f64).kind, to)?;
    let (lo, hi) = e.range_of(h.value)?;
    let place = place.map(|v| rounded(v.clamp(lo, hi)));
    let mut now = h.start.clone();
    let e = &mut now.effects[h.effect];
    match e.keys_of(h.value).is_empty() {
        true => e.write_point(h.value, place),
        false => e.put_point(h.value, h.frame, place),
    }
    Some(now)
}

impl Workspace {
    pub(super) fn effects_overlay_shown(&self) -> bool {
        let g = &self.timeline.picture_grab;
        g.effects && g.tool.is_none() && !g.color && !g.reframe
    }

    pub(super) fn show_effects_overlay(&mut self) {
        let g = &mut self.timeline.picture_grab;
        (g.tool, g.color, g.reframe, g.effects) = (None, false, false, true);
        self.select_shown();
    }

    pub(super) fn effects_overlay_button(&mut self, ui: &mut egui::Ui, found: bool) {
        let lit = self.effects_overlay_shown();
        let b = egui::Button::selectable(lit, "Effects Overlay");
        if ui.add_enabled(found || lit, b).clicked() {
            match lit {
                true => self.timeline.picture_grab.effects = false,
                false => self.show_effects_overlay(),
            }
        }
    }

    pub(super) fn effect_wanted(&self) -> Option<(String, Picture)> {
        let g = &self.timeline.picture_grab.effect;
        if let Some(h) = &g.held {
            return Some((h.clip.clone(), h.now.clone()));
        }
        let (clip, to, since, from) = g.landing.as_ref()?;
        let stored = self
            .project()?
            .clip(clip)?
            .picture
            .clone()
            .unwrap_or_default();
        let landed = landing(to, since.elapsed(), from, &stored)?;
        Some((clip.clone(), landed.clone()))
    }

    pub(super) fn settle_effect_landing(&mut self) {
        if self.effect_wanted().is_none() {
            self.timeline.picture_grab.effect.landing = None;
        }
    }

    fn land_effect(&mut self, h: Held) {
        let Some(e) = h.now.effects.get(h.effect).filter(|_| h.now != h.start) else {
            return;
        };
        let mut params = json!({ "clip": h.clip, "effect": h.effect });
        params[h.value.name()] = json!(e.point_at(h.value, h.frame as f64));
        if h.start.effects.get(h.effect).is_some_and(Effect::has_keys) {
            params["at"] = json!(self.snap.timeline.position);
        }
        self.send("effects.set", params);
        self.timeline.picture_grab.effect.landing = Some((h.clip, h.now, Instant::now(), h.start));
    }

    pub(super) fn effect_controls(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
    ) -> bool {
        let p = self.project_shared();
        let at = self.snap.player(crate::live::PlayerId::Timeline).position;
        let found = p
            .as_deref()
            .and_then(|p| Some((p, target(p, &self.snap.selection.clips, at)?)));
        let sized = picture.width() > 0.0 && picture.height() > 0.0;
        let (Some((p, c)), true, true) = (found, sized, self.effects_overlay_shown()) else {
            self.timeline.picture_grab.effect.held = None;
            return false;
        };
        let (w, h) = (f64::from(p.width()), f64::from(p.height()));
        let scale = vec2(picture.width() / w as f32, picture.height() / h as f32);
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * scale.x, y as f32 * scale.y);
        let frame = c.content_at(at);
        let stored = c.picture.as_deref().cloned().unwrap_or_default();
        let shown_of = |ws: &Self| {
            ws.picture_wanted()
                .into_iter()
                .find(|(id, _)| *id == c.id)
                .map_or_else(|| stored.clone(), |(_, x)| x)
        };
        let shown = shown_of(self);
        let on = effect_frame(p, c, shown.clone(), at);
        let marks = spots(&on, &shown, frame, screen);
        let near = |q: Pos2| {
            marks
                .iter()
                .rev()
                .map(|s| (s, s.at.distance(q)))
                .filter(|(_, d)| *d <= GRAB * 1.6)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(s, _)| *s)
        };
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let g = &mut self.timeline.picture_grab.effect;
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some(s) = near(press)
        {
            g.held = Some(Held {
                clip: c.id.clone(),
                effect: s.effect,
                value: s.value,
                from: press,
                point: s.point,
                on,
                frame,
                start: stored.clone(),
                now: stored.clone(),
            });
        }
        if resp.dragged()
            && let (Some(h), Some(to)) = (g.held.as_mut(), pointer)
            && let Some(now) = moved(h, to - h.from, scale)
        {
            h.now = now;
        }
        let hover = pointer.filter(|_| resp.hovered()).and_then(near);
        let mut busy = g.held.is_some() || hover.is_some();
        if busy {
            ui.ctx().set_cursor_icon(CursorIcon::Move);
        }
        if resp.drag_stopped()
            && let Some(h) = g.held.take()
        {
            busy = true;
            self.land_effect(h);
        }
        self.sync_picture_preview();
        let shown = shown_of(self);
        let on = effect_frame(p, c, shown.clone(), at);
        let painter = ui.painter_at(picture);
        let line = Stroke::new(1.5, super::theme::colors().accent);
        for s in spots(&on, &shown, frame, screen) {
            painter.circle_stroke(s.at, GRAB, line);
            for arm in [vec2(ARM, 0.0), vec2(0.0, ARM)] {
                painter.line_segment([s.at - arm, s.at + arm], line);
            }
        }
        busy
    }
}

#[cfg(test)]
mod tests {
    use vidcut_core::model::{
        Clip, EffectKind, EffectType, MosaicBlur, Project, Settings, Vignette, VignetteMode,
    };

    use super::*;

    fn clip() -> Clip {
        serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true
        }))
        .expect("clip")
    }

    fn held(e: Effect, frame: i64) -> Held {
        let start = Picture {
            effects: vec![e],
            ..Picture::default()
        };
        let on = effect_frame(
            &Project::new(Settings::default()),
            &clip(),
            start.clone(),
            0,
        );
        let (value, point) = on.point_of(&start.effects[0].kind).expect("point");
        Held {
            clip: "c1".into(),
            effect: 0,
            value,
            from: Pos2::ZERO,
            point,
            on,
            frame,
            now: start.clone(),
            start,
        }
    }

    fn advanced() -> Effect {
        let mut e = EffectType::Vignette.made();
        e.kind = EffectKind::Vignette(Vignette {
            operating_mode: Some(VignetteMode::Advanced),
            ..Vignette::default()
        });
        e
    }

    #[test]
    fn a_drag_moves_the_mosaic_position_by_the_frame_pixels() {
        let mut e = EffectType::MosaicBlur.made();
        e.kind = EffectKind::MosaicBlur(MosaicBlur::default());
        let now = moved(&held(e, 0), vec2(96.0, -54.0), vec2(0.5, 0.5)).expect("moved");
        assert_eq!(now.effects[0].point(EffectValue::Position), [0.6, 0.6]);
    }

    #[test]
    fn a_drag_keys_a_keyed_vignette_center_and_keeps_its_plain_value() {
        let mut e = advanced();
        e.put_point(EffectValue::Center, 0, [0.5, 0.5]);
        let now = moved(&held(e, 10), vec2(96.0, -54.0), vec2(0.5, 0.5)).expect("moved");
        let e = &now.effects[0];
        assert_eq!(
            (
                e.keys_of(EffectValue::Center).len(),
                e.point_at(EffectValue::Center, 10.0),
                e.point(EffectValue::Center),
            ),
            (2, [0.6, 0.6], [0.5, 0.5])
        );
    }

    #[test]
    fn a_drag_far_past_the_frame_stops_at_the_end_of_the_range() {
        let now = moved(&held(advanced(), 0), vec2(1e9, 0.0), vec2(0.5, 0.5)).expect("moved");
        assert_eq!(now.effects[0].point(EffectValue::Center), [1e6, 0.5]);
    }

    #[test]
    fn an_adjustment_clip_puts_the_handle_where_its_transform_does_not_reach() {
        let mut c = clip();
        (c.adjustment, c.media) = (true, String::new());
        let mut e = EffectType::MosaicBlur.made();
        e.kind = EffectKind::MosaicBlur(MosaicBlur::default());
        e.write_point(EffectValue::Position, [0.75, 0.5]);
        let shown = Picture {
            zoom: Some([2.0, 2.0]),
            position: Some([0.75, 0.5]),
            effects: vec![e],
            ..Picture::default()
        };
        let on = effect_frame(&Project::new(Settings::default()), &c, shown.clone(), 0);
        assert_eq!(
            on.point_of(&shown.effects[0].kind),
            Some((EffectValue::Position, [1440.0, 540.0]))
        );
    }

    #[test]
    fn an_effect_that_is_off_has_no_handle() {
        let mut e = advanced();
        e.on = false;
        assert!(!has_point(&e));
    }
}
