use crate::gui::theme;
use eframe::egui;
use eframe::egui::Color32;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::Shape;
use eframe::egui::Stroke;
use eframe::egui::pos2;
use vidcut_core::effect_keys::Keyed;
use vidcut_core::generators;
use vidcut_core::keyframes::PictureValue;
use vidcut_core::keyframes::keep_repeats;
use vidcut_core::model::Clip;
use vidcut_core::model::Generator;
use vidcut_core::model::KeyRepeat;
use vidcut_core::model::Keyframe;
use vidcut_core::model::LowerThirdLine;
use vidcut_core::model::Picture;
use vidcut_core::model::Project;
use vidcut_core::ops::picture::has_picture;
use vidcut_core::request::EffectParam;
use vidcut_core::request::KeyParam;
use vidcut_core::request::KeyframeFilter;

use super::model::{
    Axis, GROUPS, Group, HIT, Lane, Plot, Shift, Shown, TimeMap, effect_name, group_of, is_cue,
    paired, speed_keys, takes_speed,
};

pub(super) fn retime_frame_at(clip: &Clip, source: f64) -> f64 {
    let pace = clip.pace();
    let k = clip.time_of(source) - clip.start as f64;
    let x = pace.skip as f64 + k;
    let pos = if pace.map.len() == 1 && pace.map[0].speed < 0.0 {
        pace.position(x + 1.0)
    } else {
        pace.position(x)
    };
    clip.source_in as f64 + pos - pace.shown() as f64
}

pub(super) fn retime_speed_at(clip: &Clip, source: f64, legacy: bool) -> f64 {
    let pace = clip.pace();
    let k = clip.time_of(source) - clip.start as f64;
    let x = pace.skip as f64 + k;
    if legacy {
        pace.section_speed(x)
    } else {
        pace.instantaneous_speed(x)
    }
}

pub(super) fn retime_frame_keys(clip: &Clip) -> Vec<Keyframe> {
    speed_keys(clip)
        .into_iter()
        .map(|k| Keyframe {
            value: retime_frame_at(clip, k.frame as f64),
            ..k
        })
        .collect()
}

pub(super) fn speed_segments(clip: &Clip) -> Vec<(usize, f64, f64, f64)> {
    let pace = clip.pace();
    let start = clip.start as f64;
    let end = clip.end() as f64;
    let mut out = Vec::new();
    for (i, s) in pace.map.iter().enumerate() {
        let a = (start + (s.at - pace.skip) as f64).max(start);
        let b = pace
            .map
            .get(i + 1)
            .map_or(end, |n| (start + (n.at - pace.skip) as f64).min(end));
        if b > a {
            out.push((i, a, b, s.speed));
        }
    }
    out
}

pub(super) fn speed_section_at(clip: &Clip, t: f64) -> Option<(usize, i64, f64)> {
    for (i, a, b, speed) in speed_segments(clip) {
        if t >= a && t <= b {
            let mid = ((a + b) * 0.5).floor() as i64;
            let at = mid.clamp(a.ceil() as i64, (b.ceil() as i64 - 1).max(a.ceil() as i64));
            return Some((i, at, speed));
        }
    }
    None
}

pub(super) fn clip_is_retimed(clip: &Clip) -> bool {
    clip.speed.as_ref().is_some_and(|s| {
        s.sections.len() > 1
            || s.sections
                .first()
                .is_some_and(|x| (x.speed - 1.0).abs() > 1e-6)
    })
}

pub(super) fn curve_ends_for(
    param: KeyParam,
    rows: &[Shown],
    clip: &Clip,
    speed_drag: Option<(usize, i64, f64)>,
) -> (f64, f64) {
    match param {
        KeyParam::RetimeFrame => {
            let mut lo = f64::MAX;
            let mut hi = f64::MIN;
            let mut push = |v: f64| {
                lo = lo.min(v);
                hi = hi.max(v);
            };
            push(retime_frame_at(clip, clip.key_at(clip.start as f64)));
            push(retime_frame_at(clip, clip.key_at(clip.end() as f64)));
            for row in rows {
                push(row.key.value);
            }
            if !lo.is_finite() {
                (0.0, 1.0)
            } else {
                (lo, hi)
            }
        }
        KeyParam::Speed => {
            let mut lo = f64::MAX;
            let mut hi = f64::MIN;
            for (i, _, _, speed) in speed_segments(clip) {
                let v = match speed_drag {
                    Some((idx, _, next)) if idx == i => next,
                    _ => speed,
                };
                lo = lo.min(v);
                hi = hi.max(v);
            }
            if !lo.is_finite() {
                (0.0, 2.0)
            } else {
                (lo, hi)
            }
        }
        _ => curve_ends(rows, clip),
    }
}

pub(super) fn curve_ends(rows: &[Shown], clip: &Clip) -> (f64, f64) {
    let (lo, hi) = value_ends(rows);
    let last = clip.key_at(clip.end() as f64);
    let keys: Vec<&Keyframe> = rows.iter().map(|r| &r.key).collect();
    let mut ends = (lo, hi);
    for (s, k) in keys.iter().enumerate() {
        if k.repeat != Some(KeyRepeat::Relative) {
            continue;
        }
        let Some(e) = keys[s + 1..].iter().position(|k| k.repeat.is_some()) else {
            continue;
        };
        let end = keys[s + 1 + e];
        let span = (end.frame - k.frame) as f64;
        let until = keys.get(s + 2 + e).map_or(last, |n| n.frame as f64);
        if span <= 0.0 || until <= k.frame as f64 {
            continue;
        }
        let reach = ((until - k.frame as f64) / span).floor() * (end.value - k.value);
        ends = (ends.0.min(lo + reach), ends.1.max(hi + reach));
    }
    ends
}

pub(super) fn value_ends(rows: &[Shown]) -> (f64, f64) {
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    let push = |lo: &mut f64, hi: &mut f64, v: f64| {
        *lo = lo.min(v);
        *hi = hi.max(v);
    };
    for row in rows {
        push(&mut lo, &mut hi, row.key.value);
        if row.paired {
            push(&mut lo, &mut hi, row.y);
        }
        for h in [row.key.in_handle, row.key.out_handle]
            .into_iter()
            .flatten()
        {
            push(&mut lo, &mut hi, row.key.value + h.value);
        }
    }
    if !lo.is_finite() {
        (0.0, 1.0)
    } else {
        (lo, hi)
    }
}

pub(super) fn clip_span(clip: &Clip) -> (f64, f64) {
    let lo = clip.start as f64;
    (lo, (clip.end() as f64).max(lo + 1.0))
}

pub(super) fn clip_band(map: TimeMap, clip: &Clip, rect: Rect) -> Rect {
    let a = map.x(clip.start as f64).max(rect.left());
    let b = map.x(clip.end() as f64).min(rect.right());
    Rect::from_x_y_ranges(a..=b.max(a), rect.y_range())
}

pub(super) fn lanes_of(p: Option<&Project>, clip: &Clip, keyed_only: bool) -> Vec<Lane> {
    let mut out = Vec::new();
    if let Some(Generator::FourColorGradient(g)) = &clip.generator {
        for (param, axis) in [
            (KeyParam::CenterX, generators::Axis::X),
            (KeyParam::CenterY, generators::Axis::Y),
        ] {
            let keys = g.keys(axis);
            if !keyed_only || !keys.is_empty() {
                out.push(Lane {
                    param,
                    keys: keys.to_vec(),
                    extra: Vec::new(),
                });
            }
        }
    }
    if has_picture(clip) {
        let picture = clip.picture.clone().unwrap_or_default();
        for v in PictureValue::TRACKS {
            if v == PictureValue::Anchor && is_cue(clip) {
                continue;
            }
            if !keyed_only || picture.has_keys(v) {
                out.push(lane_from(&picture, v));
            }
        }
        for (effect, e) in picture.effects.iter().enumerate() {
            for value in e.values() {
                let keys = e.keys_of(value);
                if !keyed_only || !keys.is_empty() {
                    out.push(Lane {
                        param: KeyParam::Effect(EffectParam { effect, value }),
                        keys: keys.to_vec(),
                        extra: e.y_of(value).to_vec(),
                    });
                }
            }
        }
    }
    if let Some(t) = clip.title.as_deref() {
        let high = t.upper_view();
        let lines = match &t.upper {
            Some(_) => vec![
                (&high, Some(LowerThirdLine::Upper)),
                (t, Some(LowerThirdLine::Lower)),
            ],
            None => vec![(t, None)],
        };
        for (view, line) in lines {
            let picture = view.as_picture();
            for v in PictureValue::ALL {
                if view.takes_keys(v) && (!keyed_only || picture.has_keys(v)) {
                    let mut lane = lane_from(&picture, v);
                    if let Some(text) = KeyParam::of_text(v) {
                        lane.param = line.map_or(text, |l| text.for_line(l));
                    }
                    out.push(lane);
                }
            }
        }
        for v in Keyed::values(t) {
            let keys = Keyed::keys_of(t, v);
            if let Some(param) = KeyParam::of_style(v).filter(|_| !keyed_only || !keys.is_empty()) {
                out.push(Lane {
                    param,
                    keys: keys.to_vec(),
                    extra: t.y_of(v).to_vec(),
                });
            }
        }
    }
    let speed = speed_keys(clip);
    if takes_speed(p, clip) && (!keyed_only || !speed.is_empty()) {
        out.push(Lane {
            param: KeyParam::RetimeFrame,
            keys: retime_frame_keys(clip),
            extra: Vec::new(),
        });
        out.push(Lane {
            param: KeyParam::Speed,
            keys: speed,
            extra: Vec::new(),
        });
    }
    if let Some(audio) = clip.audio.as_ref().filter(|a| !keyed_only || a.is_keyed()) {
        out.push(Lane {
            param: KeyParam::Volume,
            keys: audio.gain_keys.clone(),
            extra: Vec::new(),
        });
    }
    if let Some(audio) = clip
        .audio
        .as_ref()
        .filter(|a| !keyed_only || a.is_pan_keyed())
    {
        out.push(Lane {
            param: KeyParam::Pan,
            keys: audio.pan_keys.clone(),
            extra: Vec::new(),
        });
    }
    out
}

pub(super) fn filter_lanes(
    p: Option<&Project>,
    clip: &Clip,
    filter: KeyframeFilter,
    picked: &[KeyParam],
) -> Vec<Lane> {
    match filter {
        KeyframeFilter::All => lanes_of(p, clip, false),
        KeyframeFilter::Keyed => lanes_of(p, clip, true),
        KeyframeFilter::Video => lanes_of(p, clip, false)
            .into_iter()
            .filter(|l| group_of(l.param) != Group::Audio)
            .collect(),
        KeyframeFilter::Selected => lanes_of(p, clip, false)
            .into_iter()
            .filter(|l| picked.contains(&l.param))
            .collect(),
    }
}

pub(super) struct ParamMenu {
    pub(super) video: Vec<Vec<KeyParam>>,
    pub(super) audio: Vec<KeyParam>,
    pub(super) effects: Vec<(String, Vec<KeyParam>)>,
}

impl ParamMenu {
    pub(super) fn is_empty(&self) -> bool {
        self.video.is_empty() && self.audio.is_empty() && self.effects.is_empty()
    }
}

pub(super) fn param_menu(p: Option<&Project>, clips: &[Clip]) -> ParamMenu {
    let all: Vec<Vec<Lane>> = clips.iter().map(|c| lanes_of(p, c, false)).collect();
    let mut video = Vec::new();
    for group in GROUPS {
        if group == Group::Audio {
            continue;
        }
        let mut params = Vec::new();
        for lane in all.iter().flatten().filter(|l| group_of(l.param) == group) {
            if !params.contains(&lane.param) {
                params.push(lane.param);
            }
        }
        if !params.is_empty() {
            video.push(params);
        }
    }
    let mut audio = Vec::new();
    for lane in all
        .iter()
        .flatten()
        .filter(|l| group_of(l.param) == Group::Audio)
    {
        if !audio.contains(&lane.param) {
            audio.push(lane.param);
        }
    }
    let mut effects: Vec<(String, Vec<KeyParam>)> = Vec::new();
    for (clip, lanes) in clips.iter().zip(&all) {
        let count = clip.picture.as_ref().map_or(0, |p| p.effects.len());
        for n in 0..count {
            let name = effect_name(clip, n);
            let params: Vec<KeyParam> = lanes
                .iter()
                .filter(|l| group_of(l.param) == Group::Effect(n))
                .map(|l| l.param)
                .collect();
            if !params.is_empty()
                && !effects
                    .iter()
                    .any(|(seen, ps)| *seen == name && *ps == params)
            {
                effects.push((name, params));
            }
        }
    }
    ParamMenu {
        video,
        audio,
        effects,
    }
}

pub(super) fn lane_from(picture: &Picture, v: PictureValue) -> Lane {
    let param = match v {
        PictureValue::Position => KeyParam::Position,
        PictureValue::Zoom => KeyParam::Zoom,
        PictureValue::Rotation => KeyParam::Rotation,
        PictureValue::Anchor => KeyParam::Anchor,
        PictureValue::Pitch => KeyParam::Pitch,
        PictureValue::Yaw => KeyParam::Yaw,
        PictureValue::CropLeft => KeyParam::CropLeft,
        PictureValue::CropRight => KeyParam::CropRight,
        PictureValue::CropTop => KeyParam::CropTop,
        PictureValue::CropBottom => KeyParam::CropBottom,
        PictureValue::CropSoftness => KeyParam::CropSoftness,
        PictureValue::Distortion => KeyParam::Distortion,
        PictureValue::Opacity => KeyParam::Opacity,
        PictureValue::PositionX => KeyParam::PositionX,
        PictureValue::PositionY => KeyParam::PositionY,
        PictureValue::ZoomX => KeyParam::ZoomX,
        PictureValue::ZoomY => KeyParam::ZoomY,
    };
    let (keys, extra) = match v.pair() {
        true => picture.paired(v),
        false => (picture.keys_of(v).into_owned(), Vec::new()),
    };
    Lane { param, keys, extra }
}

pub(super) fn lane_items(clip: &Clip, lanes: &[&Lane]) -> Vec<(KeyParam, i64, i64)> {
    lanes
        .iter()
        .flat_map(|lane| {
            lane.keys
                .iter()
                .map(|k| (lane.param, k.frame, clip.key_time(k.frame).round() as i64))
        })
        .collect()
}

pub(super) fn shown_lane(lane: &Lane, shift: Option<&Shift>) -> Vec<Shown> {
    let paired = paired(lane.param) && lane.extra.len() == lane.keys.len();
    let extra: Vec<f64> = if paired {
        lane.extra.clone()
    } else {
        vec![0.0; lane.keys.len()]
    };
    let mut rows: Vec<Shown> = lane
        .keys
        .iter()
        .zip(&extra)
        .map(|(k, y)| Shown {
            from: k.frame,
            key: *k,
            y: *y,
            paired,
        })
        .collect();
    let Some(shift) = shift else {
        return rows;
    };
    for edit in shift.handles.iter().filter(|e| e.mark.param == lane.param) {
        if let Some(row) = rows.iter_mut().find(|r| r.from == edit.mark.frame) {
            if edit.out {
                row.key.out_handle = Some(edit.handle);
            } else {
                row.key.in_handle = Some(edit.handle);
            }
        }
    }
    for row in &mut rows {
        let hit = shift
            .marks
            .iter()
            .any(|m| m.param == lane.param && m.frame == row.from);
        if !hit {
            continue;
        }
        match shift.axis {
            Axis::X => row.key.value += shift.dv,
            Axis::Y => row.y += shift.dv,
            Axis::None => {}
        }
        if shift.dt != 0 {
            row.key.frame += shift.dt;
        }
    }
    if let Some(s) = shift.scaled.as_ref().filter(|s| s.param == lane.param) {
        let was: Vec<Keyframe> = (rows.iter())
            .map(|r| Keyframe {
                frame: r.from,
                ..r.key
            })
            .collect();
        let mut kept = was.clone();
        keep_repeats(&was, &mut kept, |f| (!s.frames.contains(&f)).then_some(f));
        for (row, k) in rows.iter_mut().zip(kept) {
            row.key.repeat = k.repeat;
            if let Some((_, k)) = s.placed.iter().find(|(from, _)| *from == row.from) {
                row.key = *k;
            }
        }
    }
    rows.sort_by_key(|r| r.key.frame);
    rows
}

pub(super) fn pressed_at(ui: &egui::Ui, resp: &egui::Response, pos: Pos2) -> Pos2 {
    if resp.drag_started() {
        ui.input(|i| i.pointer.press_origin()).unwrap_or(pos)
    } else {
        pos
    }
}

pub(super) fn near(a: Pos2, b: Pos2) -> bool {
    a.distance(b) <= HIT
}

pub(super) fn closest<T>(items: &[T], pos: Pos2, at: impl Fn(&T) -> Pos2) -> Option<&T> {
    items
        .iter()
        .filter(|item| near(at(item), pos))
        .min_by(|a, b| at(a).distance(pos).total_cmp(&at(b).distance(pos)))
}

pub(in crate::gui) fn diamond(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            pos2(at.x, at.y - r),
            pos2(at.x + r, at.y),
            pos2(at.x, at.y + r),
            pos2(at.x - r, at.y),
        ],
        color,
        Stroke::NONE,
    ));
}

pub(in crate::gui) fn dot(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.circle_filled(at, r, color);
}

pub(super) fn edge_arrows(painter: &egui::Painter, rect: Rect, times: &[f64], map: TimeMap) {
    let y = rect.center().y;
    let color = theme::colors().text_dim;
    if times.iter().any(|&t| t < map.lo) {
        let x = rect.left() + 2.0;
        painter.add(Shape::convex_polygon(
            vec![pos2(x, y), pos2(x + 6.0, y - 4.0), pos2(x + 6.0, y + 4.0)],
            color,
            Stroke::NONE,
        ));
    }
    if times.iter().any(|&t| t > map.hi) {
        let x = rect.right() - 2.0;
        painter.add(Shape::convex_polygon(
            vec![pos2(x, y), pos2(x - 6.0, y + 4.0), pos2(x - 6.0, y - 4.0)],
            color,
            Stroke::NONE,
        ));
    }
}

pub(super) fn time_line(
    painter: &egui::Painter,
    map: TimeMap,
    rect: Rect,
    at: i64,
    color: Color32,
) {
    let t = at as f64;
    if (map.lo..=map.hi).contains(&t) {
        let x = map.x(t);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, color),
        );
    }
}

pub(super) fn playhead(painter: &egui::Painter, map: TimeMap, rect: Rect, plot: Plot) {
    time_line(painter, map, rect, plot.play, theme::colors().playhead);
    if let Some(at) = plot.snap {
        time_line(painter, map, rect, at, Color32::WHITE);
    }
}
