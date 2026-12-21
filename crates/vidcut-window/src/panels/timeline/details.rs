use std::rc::Rc;
use vidcut_project::model::{SheetId, Timed, TimelineId};

use eframe::egui::{Align2, Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, pos2, vec2};
use vidcut_project::model::{Clip, Media, Project, Speed, Title};
use vidcut_project::time::Rational;

use super::board::{Font, Pen, Run, Text, Texts};
use super::geometry::{
    FADE_HANDLE, KEY_GRAB, Scale, TrackRect, VOLUME_BAND, elastic_close, elastic_strip,
    fade_handle, fade_point, sound_band, speed_keyframes, speed_labels, speed_strip,
};
use super::paint::{Assets, Look, ink_on, marker_color};
use crate::bridge;
use crate::controls::theme;
use vidcut_project::lookup;

const NAME: Font = Font::plain(11.0);
const BADGE: Font = Font::plain(10.0);
const SMALL: Font = Font::plain(9.0);
const LENGTH: Font = Font::mono(10.0);
const SECTION: Font = Font::plain(12.0);
const FLAG: f32 = 9.0;

#[derive(Debug)]
pub(super) struct Detail {
    name: Rc<Text>,
    badges: f32,
    length: Rc<Text>,
    late: Option<Rc<Text>>,
    effects: Option<Rc<Text>>,
    sounds: Option<Rc<Text>>,
    speed: Option<Rc<Text>>,
    flags: u16,
    keyed: bool,
    pub(super) offline: bool,
}

pub(super) struct Placed<'a> {
    pub(super) painter: &'a Painter,
    pub(super) tr: &'a TrackRect,
    pub(super) scale: &'a Scale,
    pub(super) assets: &'a Assets<'a>,
    pub(super) look: Look,
    pub(super) locked: Option<bool>,
    pub(super) silent: bool,
}

impl Detail {
    pub(super) fn of(
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        assets: &Assets<'_>,
        texts: &mut Texts,
    ) -> Self {
        use egui_phosphor::regular::{CHAT_TEXT, FILM_STRIP, SQUARES_FOUR, STACK};
        let media = c.media().and_then(|m| assets.pool.get(m));
        let compound = p.clip_played(&c);
        let generator = || {
            let generator = c.generator();
            generator.map(|g| vidcut_project::generators::name(g).to_string())
        };
        let name = (p.clip_name(&c))
            .or_else(|| c.title().map(Title::label))
            .or_else(generator)
            .or_else(|| compound.map(|k| bridge::ask().compound_kind(k)));
        let nested = |id: TimelineId| vidcut_project::nesting::is_nested(p, id);
        let badges = [
            (c.takes.is_some(), STACK),
            (
                c.audio.is_some() && c.media().is_some_and(|m| assets.transcribed.contains(&m)),
                CHAT_TEXT,
            ),
            (c.compound().is_some_and(nested), FILM_STRIP),
            (
                c.angle().is_some() && compound.is_some_and(|k| k.multicam()),
                SQUARES_FOUR,
            ),
        ];
        let badges = badges.iter().filter(|b| b.0).map(|b| b.1);
        let lead: String = badges.clone().map(|b| format!("{b} ")).collect();
        let second = p.fps().as_f64().round().max(1.0) as i64;
        let length = format!("{}:{:02}", c.duration / second, c.duration % second);
        let late = lookup::linked::offset(p, sheet_id, c).map(|d| late_text(d, p.fps()));
        let mut effects = |names: Vec<String>| {
            let listed = format!("fx {}", names.join(", "));
            (!names.is_empty()).then(|| texts.of(SMALL, &listed))
        };
        Self {
            effects: effects(picture_effects(&c)),
            sounds: effects(sound_effects(&c)),
            badges: badges.count() as f32,
            name: texts.led(NAME, lead, name.unwrap_or_default()),
            length: texts.of(LENGTH, &length),
            late: late.map(|d| texts.of(BADGE, &d)),
            speed: c.speed.as_ref().map(|s| texts.of(BADGE, &s.label())),
            flags: flags_of(media),
            keyed: is_keyed(&c),
            offline: c.media().is_some_and(|m| assets.missing.contains(&m))
                || media.is_some_and(|m| m.removed)
                || c.is_offline(),
        }
    }

    pub(super) fn written(
        &self,
        at: &Placed<'_>,
        c: Timed<&Clip>,
        video: Rect,
        own: Rect,
        pen: &mut Pen<'_>,
    ) {
        let Placed {
            tr,
            scale,
            assets,
            look,
            ..
        } = *at;
        let (rect, has_picture) = (tr.rect, c.video && video.height() > 2.0);
        let (x0, x1, width) = (video.left(), video.right(), video.width());
        self.heard(at, c, pen);
        let controls = (look.elastic && assets.elastic_view == Some(c.id))
            .then(|| elastic_strip(tr, scale, c))
            .flatten();
        let strip = look
            .speed_keyframes
            .then(|| speed_strip(tr, scale, c))
            .flatten()
            .or(controls);
        if let Some(strip) = strip {
            let bottom = if c.audio.is_some() {
                rect.bottom()
            } else {
                video.bottom()
            };
            speed_marks(pen, own, tr, scale, c, strip, bottom);
        }
        if let Some(strip) = controls {
            let close = elastic_close(strip);
            pen.fill(own, close, 2.0, theme::colors().clip);
            centered(pen, own, close, (SECTION, "×"), Color32::WHITE);
        }
        let seen = x0.max(own.left());
        let mut left = seen + if self.keyed { 12.0 } else { 0.0 };
        let top = strip.map_or(video.top().min(tr.audio_top), |s| s.bottom());
        if look.status
            && width > 30.0
            && let Some(late) = self.late.as_ref().filter(|_| assets.sync)
        {
            let run = pen.whole(late);
            let badge = Rect::from_min_size(pos2(left + 2.0, top + 2.0), run.size + vec2(4.0, 1.0));
            let at = badge.min + vec2(2.0, 0.0);
            let back = (badge, 2.0, theme::colors().error);
            pen.tag(own, back, (run, at, Color32::WHITE));
            left = badge.right();
        }
        let below = look.below && has_picture;
        let mut after_name = seen + 4.0;
        let mut bar = left;
        let mut bar_top = match below {
            true => video.bottom() - 16.0,
            false => top + 2.0,
        };
        let flagged = self.flags & look.flags;
        let flag_room = match flagged.count_ones() {
            0 => 0.0,
            n => FLAG * n as f32 + 4.0,
        };
        if look.names && width > 30.0 {
            let room = x1 - left - 16.0 * self.badges - flag_room;
            let run = pen.cut(&self.name, ((room - 8.0) / 6.5).max(3.0) as usize);
            let pos = match below {
                true => pos2(left + 4.0, video.bottom() - 3.0 - run.size.y),
                false => pos2(left + 4.0, top + 2.0),
            };
            let back = Rect::from_min_size(pos - vec2(2.0, 0.0), run.size + vec2(4.0, 1.0));
            let dark = (back, 2.0, Color32::from_black_alpha(110));
            pen.tag(own, dark, (run, pos, Color32::WHITE));
            bar = back.right();
            bar_top = pos.y;
            if below {
                after_name = bar + 4.0;
            }
        }
        if width > 30.0 {
            let x = (bar + 2.0).min(x1 - flag_room);
            let end = flags(pen, own, flagged, pos2(x, bar_top), x1 - 2.0);
            if let Some(end) = end.filter(|_| below) {
                after_name = after_name.max(end + 4.0);
            }
        }
        if look.durations && width > 70.0 && video.height() > 30.0 {
            let colors = theme::colors();
            let run = pen.whole(&self.length);
            let at = pos2(after_name, video.bottom() - 3.0 - run.size.y);
            let back = Rect::from_min_size(at, run.size).expand2(vec2(3.0, 1.0));
            let dark = (back, 3.0, colors.panel_dark.gamma_multiply(0.92));
            pen.tag(own, dark, (run, at, colors.text));
        }
        if look.status && has_picture {
            effects_badge(pen, own, video, self.effects.as_deref());
            if let Some(speed) = self.speed.as_ref().filter(|_| strip.is_none()) {
                speed_badge(pen, own, video, speed);
            }
        }
        if look.status && has_picture && width > 40.0 {
            if self.offline {
                centered(pen, own, video, (BADGE, "offline"), Color32::WHITE);
            } else if !c.enabled {
                let dim = theme::colors().text_dim;
                centered(pen, own, video, (BADGE, "disabled"), dim);
            }
        }
    }

    pub(super) fn heard(&self, at: &Placed<'_>, c: Timed<&Clip>, pen: &mut Pen<'_>) {
        let Placed {
            tr,
            scale,
            assets,
            look,
            ..
        } = *at;
        let Some(audio) = sound_band(tr, scale, c) else {
            return;
        };
        let own = tr.rect.intersect(audio.expand(1.0));
        let own = own.intersect(at.painter.clip_rect());
        let muted = c.audio.as_ref().is_some_and(|x| x.muted) || at.silent;
        let near = assets.fading == Some(c.id)
            || (assets.pointer).is_some_and(|q| audio.expand(KEY_GRAB).contains(q));
        if look.fades && near && at.locked == Some(false) && audio.height() >= VOLUME_BAND {
            fade_handles(&at.painter.with_clip_rect(own), audio, scale, c);
        }
        if !look.status {
            return;
        }
        if muted {
            let word = pen.texts.of(SMALL, "muted");
            let run = pen.whole(&word);
            let at = audio.left_center() + vec2(4.0, 0.0);
            let at = Align2::LEFT_CENTER.anchor_size(at, run.size).min;
            pen.write(own, run, at, theme::colors().text_dim);
        }
        effects_badge(pen, own, audio, self.sounds.as_deref());
        if !c.video
            && (!look.speed_keyframes || speed_strip(tr, scale, c).is_none())
            && let Some(speed) = &self.speed
        {
            speed_badge(pen, own, audio, speed);
        }
    }
}

fn centered(pen: &mut Pen<'_>, own: Rect, within: Rect, (font, words): (Font, &str), ink: Color32) {
    let text = pen.texts.of(font, words);
    let run = pen.whole(&text);
    pen.write(own, run, middle(within, run), ink);
}

fn middle(within: Rect, run: Run) -> eframe::egui::Pos2 {
    let placed = Align2::CENTER_CENTER.anchor_size(within.center(), run.size);
    placed.min
}

pub(super) fn is_keyed(c: &Clip) -> bool {
    let sound = c.audio.as_ref();
    sound.is_some_and(|a| a.is_keyed() || a.is_pan_keyed())
        || c.picture.as_ref().is_some_and(|p| p.is_keyed())
        || c.title().is_some_and(|t| t.is_keyed())
}

fn flags_of(media: Option<&Media>) -> u16 {
    let held = |color: &str| media.is_some_and(|m| m.flags.iter().any(|f| f == color));
    let colors = lookup::MARKER_COLORS.iter().enumerate();
    colors
        .filter(|(_, c)| held(c))
        .fold(0, |all, (i, _)| all | 1 << i)
}

fn flags(
    pen: &mut Pen<'_>,
    own: Rect,
    shown: u16,
    at: eframe::egui::Pos2,
    right: f32,
) -> Option<f32> {
    let fit = ((right - at.x - 2.0) / FLAG).max(0.0) as usize;
    let count = fit.min(shown.count_ones() as usize);
    if count == 0 {
        return None;
    }
    let back = Rect::from_min_size(at, vec2(FLAG * count as f32 + 2.0, 13.0));
    pen.fill(own, back, 2.0, Color32::from_black_alpha(110));
    let colors = lookup::MARKER_COLORS.iter().enumerate();
    let colors = colors
        .filter(|(i, _)| shown & (1 << i) != 0)
        .map(|(_, c)| c);
    for (i, color) in colors.take(count).enumerate() {
        let pole = at + vec2(2.0 + FLAG * i as f32, 1.0);
        let wood = Rect::from_min_max(pole - vec2(0.5, 0.0), pole + vec2(0.5, 11.0));
        pen.fill(own, wood, 0.0, Color32::WHITE);
        let cloth = Rect::from_min_size(pole + vec2(1.0, 0.0), vec2(6.0, 6.0));
        pen.fill(own, cloth, 0.0, marker_color(color));
    }
    Some(back.right())
}

fn late_text(d: i64, fps: Rational) -> String {
    let base = fps.timecode_base().max(1);
    let n = d.abs();
    let sign = if d < 0 { '-' } else { '+' };
    format!(
        "{sign}{:02}:{:0w$}",
        n / base,
        n % base,
        w = fps.frame_digits()
    )
}

fn fade_handles(painter: &Painter, band: Rect, scale: &Scale, c: Timed<&Clip>) {
    if band.width() < 4.0 * FADE_HANDLE {
        return;
    }
    let edge = Stroke::new(1.0, Color32::from_black_alpha(180));
    for falling in [false, true] {
        let at = fade_handle(band, scale, c, falling);
        let r = Rect::from_center_size(at, vec2(FADE_HANDLE * 1.5, FADE_HANDLE * 1.5));
        painter.rect_filled(r, CornerRadius::same(1), Color32::WHITE);
        painter.rect_stroke(r, CornerRadius::same(1), edge, StrokeKind::Outside);
        if let Some(q) = fade_point(band, scale, c, falling) {
            painter.circle(q, 3.0, theme::colors().accent, edge);
        }
    }
}

fn picture_effects(c: &Clip) -> Vec<String> {
    let own = c.picture.iter().flat_map(|p| &p.effects);
    let kept = c.effects.iter().flat_map(|e| e.names());
    let mut names: Vec<String> = Vec::new();
    for n in own.map(|e| e.kind().name().to_string()).chain(kept) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names
}

fn sound_effects(c: &Clip) -> Vec<String> {
    let Some(a) = &c.audio else {
        return Vec::new();
    };
    let plugins = a.plugins.iter().map(|p| p.display_name().to_string());
    plugins
        .chain(a.effects.iter().flat_map(|e| e.names()))
        .collect()
}

fn effects_badge(pen: &mut Pen<'_>, own: Rect, band: Rect, names: Option<&Text>) {
    let right = band.right().min(own.right());
    let room = right - band.left().max(own.left()) - 40.0;
    let Some(names) = names.filter(|_| room >= 16.0 && band.height() >= 13.0) else {
        return;
    };
    let run = match (room / 5.5) as usize {
        fits @ 6.. => pen.cut(names, fits),
        _ => {
            let short = pen.texts.of(SMALL, "fx");
            pen.whole(&short)
        }
    };
    let pos = pos2(right - run.size.x - 4.0, band.bottom() - run.size.y - 2.0);
    let back = Rect::from_min_size(pos - vec2(2.0, 0.0), run.size + vec2(4.0, 1.0));
    let dark = (back, 2.0, Color32::from_black_alpha(140));
    pen.tag(own, dark, (run, pos, theme::colors().accent));
}

fn speed_badge(pen: &mut Pen<'_>, own: Rect, band: Rect, speed: &Text) {
    let right = band.right().min(own.right());
    if right - band.left().max(own.left()) < 40.0 || band.height() < 17.0 {
        return;
    }
    let accent = theme::colors().accent;
    let run = pen.whole(speed);
    let pill = Rect::from_min_max(
        pos2(right - 11.0 - run.size.x, band.top() + 3.0),
        pos2(right - 3.0, band.top() + 16.0),
    );
    pen.fill(own, pill.expand(1.0), 4.0, Color32::from_black_alpha(120));
    let at = pill.center() - run.size / 2.0;
    pen.tag(own, (pill, 3.0, accent), (run, at, ink_on(accent)));
}

fn speed_marks(
    pen: &mut Pen<'_>,
    own: Rect,
    tr: &TrackRect,
    scale: &Scale,
    c: Timed<&Clip>,
    strip: Rect,
    bottom: f32,
) {
    pen.fill(own, strip, 0.0, Color32::BLACK);
    for t in speed_keyframes(c) {
        let x = scale.xf(t);
        let line = Rect::from_x_y_ranges(x - 1.0..=x + 1.0, strip.top()..=bottom);
        pen.fill(own, line, 0.0, Color32::WHITE);
        let key = Rect::from_center_size(pos2(x, strip.top() + 4.0), vec2(9.0, 8.0));
        pen.fill(own, key, 1.0, Color32::WHITE);
    }
    for l in speed_labels(tr, scale, c) {
        let color = if l.speed > 0.0 {
            Color32::WHITE
        } else {
            theme::colors().text_dim
        };
        let text = format!("{}%", Speed::percent(l.speed));
        for dx in [0.0, 1.0] {
            let within = l.rect.translate(vec2(dx, 0.0));
            centered(pen, own, within, (SECTION, &text), color);
        }
    }
}
