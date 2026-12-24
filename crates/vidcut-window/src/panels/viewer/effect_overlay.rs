use crate::bridge::Picked;
use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, Vec2, vec2};
use vidcut_commands::{ClipRef, EffectChange, KindChange, PictureCommand, Request};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::{
    Clip, ClipId, Effect, EffectValue, Picture, Project, Timed, TrackKind,
};
use vidcut_project::place::OnFrame;
use vidcut_project::time::TimeSpec;

use crate::bridge::ask;
use crate::controls::kept::landing;
use crate::panels::viewer::placing::{Overlay, overlay_button, topmost};
use vidcut_project::lookup::picture::has_picture;

const ARM: f32 = 8.5;
const SLANT: f32 = 6.0;
const GRAB: f32 = 7.0;
const LINE: f32 = 2.0;
const PLACES: i32 = 4;

#[derive(Debug, Clone)]
struct Held {
    clip: ClipId,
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
pub(super) struct Grab {
    held: Option<Held>,
    landing: Option<(ClipId, Picture, Instant, Picture)>,
}

#[derive(Debug, Clone, Copy)]
struct Spot {
    value: EffectValue,
    point: [f64; 2],
    at: Pos2,
    zoom: Vec2,
}

fn inspected<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    selected: impl Iterator<Item = ClipId>,
    at: i64,
) -> Option<Timed<&'a Clip>> {
    let mut shown = selected.filter_map(|id| {
        let (ti, ci) = p.find_clip(sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        (p.tracks(sheet_id).at(ti).kind == TrackKind::Video && has_picture(&c)).then_some(c)
    });
    match (shown.next(), shown.next()) {
        (Some(c), None) => Some(c),
        (None, _) => p.clip(sheet_id, topmost(p, sheet_id, at)?),
        _ => None,
    }
}

fn spot(on: &OnFrame, e: &Effect, frame: i64, screen: impl Fn([f64; 2]) -> Pos2) -> Option<Spot> {
    let (value, point) = on
        .point_of(&e.sampled(frame as f64).kind)
        .filter(|_| e.on)?;
    let [zx, zy] = on.zoom();
    Some(Spot {
        value,
        point,
        at: screen(point),
        zoom: vec2(zx as f32, zy as f32),
    })
}

fn reach(s: &Spot) -> f32 {
    GRAB * s.zoom.x.max(s.zoom.y).max(1.0)
}

fn asterisk(painter: &egui::Painter, s: &Spot) {
    let line = Stroke::new(LINE, Color32::WHITE);
    let arms = [
        vec2(ARM, 0.0),
        vec2(0.0, ARM),
        vec2(SLANT, SLANT),
        vec2(SLANT, -SLANT),
    ];
    for arm in arms.map(|a| a * s.zoom) {
        painter.line_segment([s.at - arm, s.at + arm], line);
    }
}

fn rounded(v: f64) -> f64 {
    let k = 10f64.powi(PLACES);
    (v * k).round() / k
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

pub(crate) struct EffectInteract<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) selected: Picked<'a, ClipId>,
    pub(crate) at: i64,
    pub(crate) position: i64,
    pub(crate) shown: &'a dyn Fn(ClipId, &Picture) -> Picture,
    pub(crate) picked: &'a dyn Fn(ClipId, usize) -> Option<usize>,
}

pub(crate) struct EffectInteractOut {
    pub(crate) busy: bool,
    pub(crate) send: Option<Request>,
    pub(crate) mark: Option<(ClipId, Option<usize>)>,
}

pub(crate) struct EffectMark<'a> {
    pub(crate) project: &'a Project,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) clip: Timed<&'a Clip>,
    pub(crate) shown: Picture,
    pub(crate) picked: Option<usize>,
    pub(crate) at: i64,
}

impl crate::panels::viewer::ViewerUi {
    pub(super) fn effect_wanted(
        &self,
        project: Option<&Project>,
        sheet_id: &SheetId,
    ) -> Option<(ClipId, Picture)> {
        let g = &self.picture_grab.effect;
        if let Some(h) = &g.held {
            return Some((h.clip, h.now.clone()));
        }
        let (clip, to, since, from) = g.landing.as_ref()?;
        let stored = project?
            .clip(sheet_id, *clip)?
            .picture
            .clone()
            .unwrap_or_default();
        let landed = landing(to, since.elapsed(), from, &stored)?;
        Some((*clip, landed.clone()))
    }

    pub(super) fn settle_effect_landing(&mut self, project: Option<&Project>, sheet_id: &SheetId) {
        if self.effect_wanted(project, sheet_id).is_none() {
            self.picture_grab.effect.landing = None;
        }
    }

    fn land_effect(&mut self, h: Held, position: i64) -> Option<Request> {
        let e = h.now.effects.get(h.effect).filter(|_| h.now != h.start)?;
        let point = e.point_at(h.value, h.frame as f64).to_vec();
        let mut values = KindChange::default();
        match h.value {
            EffectValue::Position => values.position = Some(point),
            EffectValue::Center => values.center = Some(point),
            _ => return None,
        }
        let at = h
            .start
            .effects
            .get(h.effect)
            .is_some_and(Effect::has_keys)
            .then_some(TimeSpec::Frames(position));
        let req = Request::Picture(PictureCommand::EffectsSet {
            clip: ClipRef::Id(h.clip),
            effect: h.effect,
            at,
            change: Box::new(EffectChange {
                values,
                ..Default::default()
            }),
        });
        self.picture_grab.effect.landing = Some((h.clip, h.now, Instant::now(), h.start));
        Some(req)
    }

    pub(crate) fn effect_interact(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        env: EffectInteract<'_>,
    ) -> EffectInteractOut {
        let found = env
            .project
            .and_then(|p| Some((p, inspected(p, env.sheet_id, env.selected.iter(), env.at)?)));
        let sized = picture.width() > 0.0 && picture.height() > 0.0;
        let (Some((p, c)), true, true) = (found, sized, self.effects_overlay_shown()) else {
            self.picture_grab.effect.held = None;
            return EffectInteractOut {
                busy: false,
                send: None,
                mark: None,
            };
        };
        let (w, h) = (f64::from(p.width()), f64::from(p.height()));
        let scale = vec2(picture.width() / w as f32, picture.height() / h as f32);
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * scale.x, y as f32 * scale.y);
        let frame = c.content_at(env.at);
        let stored = c.picture.as_deref().cloned().unwrap_or_default();
        let shown = (env.shown)(c.id, &stored);
        let picked = (env.picked)(c.id, shown.effects.len());
        let on = ask().effect_frame(p, env.sheet_id, c, shown, env.at);
        let mark = picked.and_then(|k| {
            let shown = (env.shown)(c.id, &stored);
            Some((k, spot(&on, shown.effects.get(k)?, frame, screen)?))
        });
        let near = |q: Pos2| mark.filter(|(_, s)| (q - s.at).abs().max_elem() <= reach(s));
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let g = &mut self.picture_grab.effect;
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some((effect, s)) = near(press)
        {
            g.held = Some(Held {
                clip: c.id,
                effect,
                value: s.value,
                from: press,
                point: s.point,
                on,
                frame,
                start: stored.clone(),
                now: stored,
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
        let mut send = None;
        if resp.drag_stopped()
            && let Some(h) = g.held.take()
        {
            busy = true;
            send = self.land_effect(h, env.position);
        }
        EffectInteractOut {
            busy,
            send,
            mark: Some((c.id, picked)),
        }
    }

    pub(crate) fn paint_effect_mark(&self, ui: &egui::Ui, picture: Rect, env: EffectMark<'_>) {
        let Some(picked) = env.picked else {
            return;
        };
        let (w, h) = (
            f64::from(env.project.width()),
            f64::from(env.project.height()),
        );
        let scale = vec2(picture.width() / w as f32, picture.height() / h as f32);
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * scale.x, y as f32 * scale.y);
        let frame = env.clip.content_at(env.at);
        let on = ask().effect_frame(
            env.project,
            env.sheet_id,
            env.clip,
            env.shown.clone(),
            env.at,
        );
        if let Some(s) = env
            .shown
            .effects
            .get(picked)
            .and_then(|e| spot(&on, e, frame, screen))
        {
            asterisk(&ui.painter_at(picture), &s);
        }
    }
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn effects_overlay_shown(&self) -> bool {
        let g = &self.picture_grab;
        g.effects && g.tool.is_none() && !g.color && !g.reframe
    }

    pub(crate) fn effects_overlay_clip(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        selected: impl Iterator<Item = ClipId>,
        at: i64,
    ) -> Option<ClipId> {
        let shown = self.effects_overlay_shown();
        shown.then(|| inspected(p, sheet_id, selected, at).map(|c| c.id))?
    }

    pub(crate) fn show_effects_overlay(&mut self) {
        self.picture_grab.show(Overlay::Effects);
    }

    pub(super) fn effects_overlay_button(&mut self, ui: &mut egui::Ui, found: bool) {
        let lit = self.effects_overlay_shown();
        let dim = self.picture_grab.hidden() == Some(Overlay::Effects);
        if overlay_button(ui, "Effects Overlay", (lit, dim), found).clicked() {
            self.show_effects_overlay();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vidcut_project::model::{
        EffectKind, EffectType, MosaicBlur, NextIds, Settings, Track, Vignette, VignetteMode,
    };

    use super::*;

    fn clip_at(id: ClipId, start: i64) -> Timed {
        serde_json::from_value(json!({
            "id": id, "media": "m1", "start": start, "duration": 100,
            "source_in": 0, "video": true, "enabled": true
        }))
        .expect("clip")
    }

    fn clip() -> Timed {
        clip_at(NextIds::first().alloc_clip(), 0)
    }

    fn inspected_of(selected: &[ClipId], at: i64) -> Option<ClipId> {
        let mut p = Project::new(Settings::default());
        p.tracks_mut(&p.open_sheet()).remove(0);
        let id = p.alloc_track_id();
        let (c1, c2) = (p.alloc_clip_id(), p.alloc_clip_id());
        p.tracks_mut(&p.open_sheet()).insert(
            0,
            Track {
                clips: vec![clip_at(c1, 0), clip_at(c2, 100)].into(),
                ..Track::new(id, TrackKind::Video)
            },
        );
        inspected(&p, &p.open_sheet(), selected.iter().copied(), at).map(|c| c.id)
    }

    fn held(e: Effect, frame: i64) -> Held {
        let c = clip();
        let start = Picture {
            effects: vec![e],
            ..Picture::default()
        };
        let on = ask().effect_frame(
            &Project::new(Settings::default()),
            &vidcut_project::model::SheetId::Draft,
            c.view(),
            start.clone(),
            0,
        );
        let (value, point) = on.point_of(&start.effects[0].kind).expect("point");
        Held {
            clip: c.id,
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
        assert_eq!(now.effects[0].point(EffectValue::Center), [1.0, 0.5]);
    }

    #[test]
    fn an_adjustment_clip_puts_the_handle_where_its_transform_does_not_reach() {
        let mut c = clip();
        c.source = vidcut_project::model::ClipSource::Adjustment;
        let mut e = EffectType::MosaicBlur.made();
        e.kind = EffectKind::MosaicBlur(MosaicBlur::default());
        e.write_point(EffectValue::Position, [0.75, 0.5]);
        let shown = Picture {
            zoom: Some([2.0, 2.0]),
            position: Some([0.75, 0.5]),
            effects: vec![e],
            ..Picture::default()
        };
        let on = ask().effect_frame(
            &Project::new(Settings::default()),
            &vidcut_project::model::SheetId::Draft,
            c.view(),
            shown.clone(),
            0,
        );
        assert_eq!(
            on.point_of(&shown.effects[0].kind),
            Some((EffectValue::Position, [1440.0, 540.0]))
        );
    }

    #[test]
    fn an_effect_that_is_off_has_no_handle() {
        let mut e = advanced();
        e.on = false;
        let p = Project::new(Settings::default());
        let on = ask().effect_frame(&p, &p.open_sheet(), clip().view(), Picture::default(), 0);
        assert!(spot(&on, &e, 0, |_| Pos2::ZERO).is_none());
    }

    #[test]
    fn a_selected_clip_away_from_the_playhead_keeps_its_handle() {
        let mut ids = NextIds::first();
        let (_, c2) = (ids.alloc_clip(), ids.alloc_clip());
        assert_eq!(inspected_of(&[c2], 50), Some(c2));
    }

    #[test]
    fn with_no_clip_selected_the_clip_at_the_playhead_has_the_handle() {
        let mut ids = NextIds::first();
        let (_, c2) = (ids.alloc_clip(), ids.alloc_clip());
        assert_eq!(inspected_of(&[], 150), Some(c2));
    }

    #[test]
    fn two_selected_clips_have_no_handle() {
        let mut ids = NextIds::first();
        let (c1, c2) = (ids.alloc_clip(), ids.alloc_clip());
        assert_eq!(inspected_of(&[c1, c2], 50), None);
    }
}
