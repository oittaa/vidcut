use crate::bridge::Model;
use crate::bridge::Picked;
use crate::controls::dialog;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::panels::viewer::placing::{ease_label, mode_label};
use crate::panels::viewer::timecode_input;
use eframe::egui;
use eframe::egui::{Align, Layout, RichText, vec2};
use egui_phosphor::regular::{
    ARROW_COUNTER_CLOCKWISE, CARET_LEFT, CARET_RIGHT, CHECK, DIAMOND, FLIP_HORIZONTAL,
    FLIP_VERTICAL, LINK_SIMPLE, LINK_SIMPLE_BREAK,
};
use std::ops::RangeInclusive;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, EffectChange, EffectMaskSet, NodeChange, OneOrMany, PictureChange, PictureCommand,
    Request,
};
use vidcut_project::generators::Axis;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Clip, ClipId, ClipResizeFilter, ClipRetime, ClipScaling, CompositeMode, DynamicZoom, Ease,
    EbuLevel, Effect, EffectMask, EffectValue, Generator, Gradient, KeyParam, Keyframe, PathFollow,
    Picture, PictureTool, Project, Retime, Speed, Timed, cleared,
};
use vidcut_project::model::{CueId, SheetId};
use vidcut_project::place::{crop_unit, mapped};
use vidcut_project::time::TimeSpec;
use vidcut_settings::looks::LookKind;

use super::fields::{Direction, FIELD_WIDTH, Field, Key, Part, Shape};
use vidcut_project::lookup;
use vidcut_project::lookup::motion::{PathOption, available_paths};

pub(super) fn typed(text: &str) -> Option<f64> {
    let t = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '%' | '°'))
        .map(|c| if c == '−' { '-' } else { c })
        .collect::<String>()
        .to_ascii_lowercase();
    t.strip_suffix("db")
        .or_else(|| t.strip_suffix("fps"))
        .unwrap_or(&t)
        .parse()
        .ok()
}

pub(super) fn frames(
    p: &Project,
    sheet_id: &SheetId,
    text: &str,
    shown: &str,
    dropped: i64,
) -> Option<f64> {
    let spec = TimeSpec::parse(&timecode_input(
        text,
        shown,
        dropped,
        p.fps().frame_digits(),
    )?)
    .ok()?;
    let n = p.time_context(sheet_id, None).duration(&spec).ok()?;
    Some(n as f64)
}

pub(super) fn rate(p: &Project, c: &Clip) -> f64 {
    p.clip_media(c)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| !v.still)
        .map_or(p.fps(), |v| v.fps)
        .as_f64()
}

pub(crate) fn plain_shape(p: &Project) -> Shape {
    let frame = [f64::from(p.width().max(1)), f64::from(p.height().max(1))];
    Shape {
        frame,
        mapped: frame,
        crop: frame,
    }
}

pub(crate) fn shape(p: &Project, c: &Clip) -> Shape {
    let (w, h) = (p.width().max(1), p.height().max(1));
    let frame = [f64::from(w), f64::from(h)];
    let (mapped, crop) = p
        .clip_media(c)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map_or((frame, frame), |v| {
            let sar = (v.sar[0], v.sar[1]);
            let scaling = c
                .picture
                .as_ref()
                .map_or(ClipScaling::Project, |q| q.scaling);
            let to = scaling.or(p.scaling());
            let [_, _, fw, fh] = mapped(to, (v.width, v.height), sar, v.rotation, (w, h));
            let size = [fw.max(1.0), fh.max(1.0)];
            (size, crop_unit(size, sar, v.rotation))
        });
    Shape {
        frame,
        mapped,
        crop,
    }
}

pub(super) fn name(p: &Project, c: &Clip) -> String {
    match (&c.name, &c.generator()) {
        (Some(n), _) if !n.is_empty() => n.clone(),
        (_, Some(g)) => vidcut_project::generators::name(g).to_string(),
        _ => p.clip_name(c).unwrap_or_else(|| c.id.to_string()),
    }
}

pub(super) fn uses(p: &Picture, tool: PictureTool) -> bool {
    cleared(p, tool) != *p
}

pub(super) fn merged_picture(at: i64, changes: Vec<(ClipId, PictureChange)>) -> Vec<Request> {
    let Some((_, first)) = changes.first() else {
        return Vec::new();
    };
    if changes.iter().all(|(_, c)| c == first) {
        let clips = OneOrMany::Many(changes.iter().map(|(id, _)| ClipRef::Id(*id)).collect());
        return vec![Request::Picture(PictureCommand::PictureSet {
            clips,
            at: Some(TimeSpec::Frames(at)),
            change: Box::new(first.clone()),
        })];
    }
    changes
        .into_iter()
        .map(|(id, change)| {
            Request::Picture(PictureCommand::PictureSet {
                clips: OneOrMany::One(ClipRef::Id(id)),
                at: Some(TimeSpec::Frames(at)),
                change: Box::new(change),
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(super) struct Chosen {
    pub(super) id: ClipId,
    pub(super) stored: Picture,
    pub(super) shown: Picture,
    pub(super) shape: Shape,
    pub(super) frame: i64,
    pub(super) effect_keys: Vec<KeyMark>,
}

#[derive(Debug, Clone)]
pub(super) struct Finding {
    pub(super) asks: Vec<Request>,
    pub(super) wanted: Model,
}

#[derive(Debug, Clone)]
pub(super) struct Sound {
    pub(super) id: ClipId,
    pub(super) stored: f64,
    pub(super) gain: f64,
    pub(super) muted: bool,
    pub(super) keyed: bool,
    pub(super) pan: f64,
    pub(super) pan_on: bool,
    pub(super) pan_keyed: bool,
}

pub(super) type Lists<'a> = (&'a [Chosen], &'a [Sound], &'a [Paced]);

pub(super) type Pace = (f64, i64);

#[derive(Debug, Clone)]
pub(super) struct Paced {
    pub(super) id: ClipId,
    pub(super) stored: Pace,
    pub(super) shown: Pace,
    pub(super) rate: f64,
    pub(super) retime: ClipRetime,
    pub(super) project: Retime,
    pub(super) at: i64,
    pub(super) ramped: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Retimed {
    pub(super) since: Instant,
    pub(super) clips: Vec<(ClipId, Pace, Pace)>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Look<'a> {
    pub(super) speed: Option<f64>,
    pub(super) units: Option<[f64; 2]>,
    pub(super) width: Option<f32>,
    pub(super) off: bool,
    pub(super) why: Option<&'static str>,
    pub(super) timecode: Option<(&'a Project, i64)>,
    pub(super) dead_reset: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Held {
    pub(super) owner: egui::Id,
    pub(super) field: Key,
    pub(super) value: f64,
    pub(super) from: f64,
    pub(super) start: Vec<Chosen>,
    pub(super) dragging: bool,
    pub(super) from_tools: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Landing {
    pub(super) since: Instant,
    pub(super) pictures: Vec<(ClipId, Picture, Picture)>,
}

#[derive(Debug, Clone)]
pub(super) struct Gained {
    pub(super) since: Instant,
    pub(super) from: Vec<(ClipId, f64)>,
    pub(super) to: f64,
}

pub(super) struct PickingClipImage {
    pub(super) clip: ClipId,
    pub(super) node: String,
    pub(super) element: u8,
    pub(super) frame: i64,
    pub(super) picked: crate::panels::export::Picked,
}

#[derive(Default)]
pub(crate) struct Inspector {
    pub(super) held: Option<Held>,
    pub(super) landing: Option<Landing>,
    pub(super) gained: Option<Gained>,
    pub(super) retimed: Option<Retimed>,
    pub(super) ripple: Option<bool>,
    pub(super) seen: Option<(Picked<ClipId>, Picked<CueId>)>,
    pub(super) focus: Option<egui::Id>,
    pub(super) moved: bool,
    pub(super) commit: bool,
    pub(super) recolored: Option<Recolored>,
    pub(super) tinted: Option<Tinted>,
    pub(super) naming: Option<Naming>,
    pub(super) find_open: bool,
    pub(super) finding: Option<Finding>,
    pub(super) stopping: Option<bool>,
    pub(super) pattern_picked: Option<(ClipId, String, usize)>,
    pub(super) tab: Tab,
    pub(super) effect_picked: Option<usize>,
    pub(super) effect_shut: bool,
    pub(super) effects_seen: Option<(ClipId, Vec<Effect>)>,
    pub(super) marks: Vec<(usize, Option<Part>, EffectValue, KeyMark)>,
    pub(super) watched: Option<(std::sync::Weak<Project>, Picked<ClipId>)>,
    pub(super) timeline: vidcut_project::model::TimelineSpace,
    pub(super) audio_track: Option<vidcut_project::model::TrackId>,
    pub(super) mixer_seen: Vec<vidcut_project::model::Strip>,
    pub(super) pinned: Option<ClipId>,
    pub(super) looks: crate::panels::inspector::looks::Looks,
    pub(super) isolation: crate::panels::inspector::isolation::IsolationUi,
    pub(super) models_asking: Option<(Box<Request>, Vec<vidcut_project::catalog::Need>)>,
    pub(super) path_settings: crate::panels::inspector::path_settings::PathSettingsUi,
    pub(super) leveler: Option<crate::panels::inspector::leveler::GainDrag>,
    pub(super) steady: Option<crate::panels::inspector::stabilize::Drag>,
    pub(super) noise: Option<crate::panels::inspector::noise::NoiseDialog>,
    pub(super) reverb: Option<crate::panels::inspector::reverb::ReverbDialog>,
    pub(super) title_dialog: Option<crate::panels::inspector::titles::TitleDialog>,
    pub(super) adding_title: Option<crate::panels::export::Ask>,
    pub(super) picking_clip_images: Vec<PickingClipImage>,
    pub(super) text_plus: crate::panels::inspector::text_plus_text::TextPlusText,
}

impl Inspector {
    pub(crate) fn is_pinned(&self) -> bool {
        self.pinned.is_some()
    }

    pub(crate) fn switch_project(&mut self) {
        (self.pinned, self.seen) = (None, None);
        self.noise = None;
        self.reverb = None;
        self.leveler = None;
        self.steady = None;
        self.title_dialog = None;
        self.adding_title = None;
        self.picking_clip_images.clear();
    }

    pub(crate) fn looks(&mut self, kind: LookKind) -> &[vidcut_settings::looks::Look] {
        self.looks.of(kind)
    }

    pub(crate) fn reread_looks(&mut self) {
        self.looks.reread();
    }

    pub(crate) fn pattern(&self) -> Option<&(ClipId, String, usize)> {
        self.pattern_picked.as_ref()
    }

    pub(crate) fn pick_pattern(&mut self, clip: ClipId, node: &str, pattern: usize) {
        self.pattern_picked = Some((clip, node.to_string(), pattern));
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping.is_some()
    }

    pub(crate) fn add_title_after(&mut self, ask: crate::panels::export::Ask) {
        self.adding_title = Some(ask);
    }

    pub(crate) fn title_dialog(&self) -> Option<&crate::panels::inspector::titles::TitleDialog> {
        self.title_dialog.as_ref()
    }

    pub(crate) fn title_placed(&mut self, clip: ClipId, now: &vidcut_project::model::Title) {
        if let Some(d) = self.title_dialog.as_mut().filter(|d| d.clip() == clip) {
            d.placed(now);
        }
    }

    pub(crate) fn insert_open(&self) -> bool {
        self.reverb.as_ref().is_some_and(|d| d.on_insert())
            || self.noise.as_ref().is_some_and(|d| d.on_insert())
    }

    pub(crate) fn close_inserts(&mut self) {
        self.reverb = self.reverb.take().filter(|d| !d.on_insert());
        self.noise = self.noise.take().filter(|d| !d.on_insert());
    }

    pub(crate) fn node_effect_dragging(&self) -> bool {
        self.held.is_some() || self.tinted.as_ref().is_some_and(|t| t.clip.is_none())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    #[default]
    Video,
    Audio,
    Effects,
}

impl Tab {
    pub(super) const ALL: [Tab; 3] = [Tab::Video, Tab::Audio, Tab::Effects];

    pub(super) fn name(self) -> &'static str {
        match self {
            Tab::Video => "Video",
            Tab::Audio => "Audio",
            Tab::Effects => "Effects",
        }
    }
}

#[derive(Debug)]
pub(super) struct Naming {
    pub(super) clip: ClipId,
    pub(super) node: String,
    pub(super) pattern: usize,
    pub(super) text: String,
}

#[derive(Debug, Default)]
pub(super) struct Tinted {
    pub(super) clip: Option<ClipId>,
    pub(super) effect: usize,
    pub(super) from: [u8; 3],
    pub(super) to: [u8; 3],
    pub(super) since: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GeneratorColor {
    Color,
    UpperLeft,
    UpperRight,
    LowerLeft,
    LowerRight,
}

#[derive(Debug)]
pub(super) struct Recolored {
    pub(super) clip: ClipId,
    pub(super) param: GeneratorColor,
    pub(super) from: [u8; 3],
    pub(super) to: [u8; 3],
    pub(super) since: Option<Instant>,
}

pub(super) struct ColorRow {
    pub(super) label: &'static str,
    pub(super) param: GeneratorColor,
    pub(super) stored: [u8; 3],
    pub(super) usual: [u8; 3],
}

pub(super) fn color_rows(c: &Clip) -> Vec<ColorRow> {
    let row = |label, param, stored, usual| ColorRow {
        label,
        param,
        stored,
        usual,
    };
    let u = Gradient::default();
    match c.generator() {
        Some(Generator::SolidColor { color }) => {
            vec![row("Color", GeneratorColor::Color, *color, [0, 0, 0])]
        }
        Some(Generator::FourColorGradient(g)) => vec![
            row(
                "Upper Left Color",
                GeneratorColor::UpperLeft,
                g.upper_left,
                u.upper_left,
            ),
            row(
                "Upper Right Color",
                GeneratorColor::UpperRight,
                g.upper_right,
                u.upper_right,
            ),
            row(
                "Lower Left Color",
                GeneratorColor::LowerLeft,
                g.lower_left,
                u.lower_left,
            ),
            row(
                "Lower Right Color",
                GeneratorColor::LowerRight,
                g.lower_right,
                u.lower_right,
            ),
        ],
        _ => Vec::new(),
    }
}

pub(super) enum Act {
    Hold(egui::Id, Key, f64),
    Drag(egui::Id, Key, f64),
    Land(egui::Id, Key),
    Put(Key, f64),
    Edit(egui::Id, Key, f64),
    Release(egui::Id, Key),
    Compress(bool),
    Denoise(bool),
    Reverb(bool),
    Direction(Direction),
    SpeedEase(Ease),
    Ripple(bool),
    FullSpeed,
    Retime(ClipRetime),
    Mute(bool),
    PanOn(bool),
    Link(bool),
    Flips([Option<bool>; 2]),
    Zooming(bool),
    Boxes,
    Ease(Ease),
    Mode(CompositeMode),
    Scaling(ClipScaling),
    ResizeFilter(ClipResizeFilter),
    ResetScaling,
    Follow(Option<PathFollow>),
    Swap,
    Clear(PictureTool),
    Switch(PictureTool, bool),
    AnalyzeLens(Vec<ClipId>),
    Unkey(Key),
    Step(Key, i64),
    Toggle(Key),
    KeyEase(Key, Ease),
    ResetChannel(Field),
    ResetCenter(Axis),
    EffectSet(usize, Box<EffectChange>),
    NodeSet(usize, Box<NodeChange>),
    EffectStep(usize, i64),
    EffectKey(usize, Option<Ease>),
    GroupStep(PictureTool, i64),
    GroupKey(PictureTool, Option<Ease>),
    AudioGroupStep(i64),
    AudioGroupKey(Option<Ease>),
    AudioGroupReset,
    EffectReset(usize),
    EffectRemove(usize),
    EffectMove(usize, usize),
    EffectOpen(usize),
    Tab(Tab),
    Tint(usize, [u8; 3], [u8; 3]),
    NodeReset,
    NodeActive,
    ViewOn(Option<usize>),
    Element(u8),
    PickClipImage(u8, crate::panels::export::Picked),
}

pub(super) fn picture_key(v: PictureValue) -> KeyParam {
    match v {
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
    }
}

pub(super) fn param_key(key: Key) -> Option<KeyParam> {
    match key {
        Key::Volume => Some(KeyParam::Volume),
        Key::Pan => Some(KeyParam::Pan),
        Key::Picture(f) => f.channel().map(picture_key),
        Key::Speed => Some(KeyParam::Speed),
        Key::Center(Axis::X) => Some(KeyParam::CenterX),
        Key::Center(Axis::Y) => Some(KeyParam::CenterY),
        _ => None,
    }
}

pub(super) fn key_clips(key: Key, (chosen, sounds, paced): Lists<'_>) -> Vec<ClipId> {
    match key {
        Key::Volume | Key::Pan => sounds.iter().map(|s| s.id).collect(),
        Key::Picture(_) => chosen.iter().map(|c| c.id).collect(),
        Key::Center(_) => chosen.iter().take(1).map(|c| c.id).collect(),
        Key::Speed => paced.iter().map(|c| c.id).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn gradient_of(c: &Clip) -> Option<&Gradient> {
    match c.generator() {
        Some(Generator::FourColorGradient(g)) => Some(g),
        _ => None,
    }
}

pub(super) fn ebu_level_of(c: &Clip) -> Option<EbuLevel> {
    match c.generator() {
        Some(Generator::EbuColorBar { level }) => Some(*level),
        _ => None,
    }
}

pub(super) fn ebu_level_label(level: EbuLevel) -> &'static str {
    match level {
        EbuLevel::Percent75 => "75% (SMPTE)",
        EbuLevel::Percent100 => "100%",
    }
}

pub(super) fn key_times(c: Timed<&Clip>, key: Key) -> Vec<i64> {
    let keys = match key {
        Key::Volume => c.audio.as_ref().map(|a| a.gain_keys.clone()),
        Key::Pan => c.audio.as_ref().map(|a| a.pan_keys.clone()),
        Key::Picture(f) => f
            .channel()
            .and_then(|v| c.picture.as_ref().map(|pic| pic.keys_of(v).to_vec())),
        Key::Center(axis) => gradient_of(&c).map(|g| g.keys(axis).to_vec()),
        Key::Speed => c.speed.as_ref().map(Speed::keyframes),
        _ => None,
    };
    keys.unwrap_or_default()
        .iter()
        .map(|k| c.key_time(k.frame).round() as i64)
        .collect()
}

pub(crate) fn label(ui: &mut egui::Ui, text: &str, set: bool) {
    let c = theme::colors();
    ui.label(RichText::new(text).color(if set { c.accent } else { c.text_dim }));
}

pub(crate) fn reset(ui: &mut egui::Ui, shown: bool) -> bool {
    let r = ui.add_visible(
        shown,
        egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, shown, "Reset"));
    r.clicked()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn number(
    ui: &mut egui::Ui,
    f: Field,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let several = chosen.len() > 1;
    let keyed = f
        .channel()
        .is_some_and(|v| chosen.iter().any(|c| c.stored.has_keys(v)));
    let off = several && keyed;
    let set = !off && (keyed || chosen.iter().any(|c| !f.is_usual(&c.stored)));
    let shown = f.read(&first.shown, &first.shape, Some(first.frame));
    let range = f.range(&first.shape);
    let keys = key_mark(f, p, sheet_id, at, chosen);
    field(
        sheet_id,
        ui,
        Key::Picture(f),
        i,
        (set, shown, range),
        keyed_look(off),
        keys,
        acts,
    );
}

pub(super) fn key_mark(
    f: Field,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
) -> Option<KeyMark> {
    f.channel().filter(|_| chosen.len() == 1).and_then(|v| {
        let c = p.clip(sheet_id, chosen[0].id)?;
        let picture = c.picture.clone().unwrap_or_default();
        Some(mark(c, &picture.keys_of(v), at))
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pair_row(
    ui: &mut egui::Ui,
    (name, [a, b], link): (&str, [Field; 2], Option<bool>),
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let keyed = a
        .channel()
        .is_some_and(|v| chosen.iter().any(|c| c.stored.has_keys(v)));
    let look = keyed_look(chosen.len() > 1 && keyed);
    let moved = chosen
        .iter()
        .any(|c| !a.is_usual(&c.stored) || !b.is_usual(&c.stored));
    let set = !look.off && (keyed || moved);
    label(ui, name, set);
    ui.horizontal(|ui| {
        if look.off {
            ui.disable();
        }
        let number_box = |ui: &mut egui::Ui, f: Field, acts: &mut Vec<Act>| {
            let shown = f.read(&first.shown, &first.shape, Some(first.frame));
            let range = f.range(&first.shape);
            drag(
                sheet_id,
                ui,
                Key::Picture(f),
                i,
                (shown, range),
                &look,
                acts,
            );
        };
        number_box(ui, a, acts);
        if let Some(lit) = link {
            link_button(ui, lit, acts);
        }
        number_box(ui, b, acts);
        if let Some(keys) = key_mark(a, p, sheet_id, at, chosen) {
            key_acts(ui, Key::Picture(a), &keys, acts);
        }
    });
    if reset(ui, set || look.dead_reset) && !look.dead_reset {
        acts.push(Act::ResetChannel(a));
    }
    ui.end_row();
}

pub(super) fn link_button(ui: &mut egui::Ui, lit: bool, acts: &mut Vec<Act>) {
    if link_toggle(ui, lit) {
        acts.push(Act::Link(!lit));
    }
}

pub(super) fn link_toggle(ui: &mut egui::Ui, lit: bool) -> bool {
    let icon = if lit { LINK_SIMPLE } else { LINK_SIMPLE_BREAK };
    let b = ui.add(egui::Button::selectable(lit, icon));
    b.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, "Link Zoom"));
    b.clicked()
}

pub(super) fn keyed_look(off: bool) -> Look<'static> {
    Look {
        off,
        why: off.then_some("Select one clip to change its keyframes"),
        dead_reset: off,
        ..Look::default()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct KeyMark {
    pub(super) on: bool,
    pub(super) prev: bool,
    pub(super) next: bool,
}

pub(super) enum KeyClick {
    Step(i64),
    Toggle,
    Ease(Ease),
}

pub(crate) fn key_diamond(on: bool) -> egui::Button<'static> {
    tinted_diamond(on, theme::KEY_ON)
}

pub(super) fn tinted_diamond(on: bool, color: egui::Color32) -> egui::Button<'static> {
    let icon = RichText::new(DIAMOND);
    let icon = if on { icon.color(color) } else { icon };
    egui::Button::selectable(on, icon).frame(false)
}

pub(super) fn key_buttons(
    ui: &mut egui::Ui,
    keys: &KeyMark,
    eases: &[Ease],
    now: Option<Ease>,
) -> Option<KeyClick> {
    let mut click = None;
    let prev = ui.add_enabled(keys.prev, egui::Button::new(CARET_LEFT).frame(false));
    if prev.clicked() {
        click = Some(KeyClick::Step(-1));
    }
    let diamond = ui.add(key_diamond(keys.on));
    if diamond.clicked() {
        click = Some(KeyClick::Toggle);
    }
    if keys.on && !eases.is_empty() {
        diamond.context_menu(|ui| {
            for &e in eases {
                let text = match now {
                    Some(n) if n == e => format!("{CHECK}  {}", ease_label(e)),
                    Some(_) => format!("     {}", ease_label(e)),
                    None => ease_label(e).to_string(),
                };
                if ui.button(text).clicked() {
                    click = Some(KeyClick::Ease(e));
                }
            }
        });
    }
    let next = ui.add_enabled(keys.next, egui::Button::new(CARET_RIGHT).frame(false));
    if next.clicked() {
        click = Some(KeyClick::Step(1));
    }
    click
}

pub(crate) fn next_key(times: impl Iterator<Item = i64>, at: i64, dir: i64) -> Option<i64> {
    if dir < 0 {
        times.filter(|t| *t < at).max()
    } else {
        times.filter(|t| *t > at).min()
    }
}

pub(super) fn frame_mark(keys: &[Keyframe], at: i64) -> KeyMark {
    KeyMark {
        on: keys.iter().any(|k| k.frame == at),
        prev: keys.iter().any(|k| k.frame < at),
        next: keys.iter().any(|k| k.frame > at),
    }
}

pub(super) fn mark(c: Timed<&Clip>, keys: &[Keyframe], at: i64) -> KeyMark {
    let time = |k: &Keyframe| c.key_time(k.frame).round() as i64;
    KeyMark {
        on: keys.iter().any(|k| time(k) == at),
        prev: keys.iter().any(|k| time(k) < at),
        next: keys.iter().any(|k| time(k) > at),
    }
}

pub(super) fn effect_marks(c: Timed<&Clip>, at: i64) -> Vec<KeyMark> {
    let effects = c.picture.as_ref().map_or(&[][..], |p| &p.effects);
    effects
        .iter()
        .map(|e| {
            let keys: Vec<Keyframe> = e.keys.iter().flat_map(|k| k.keys.clone()).collect();
            mark(c, &keys, at)
        })
        .collect()
}

pub(super) fn speed_mark(c: Timed<&Clip>, keys: &[Keyframe], at: i64) -> KeyMark {
    let inside: Vec<Keyframe> = keys
        .iter()
        .copied()
        .filter(|k| (c.start..c.end()).contains(&(c.key_time(k.frame).round() as i64)))
        .collect();
    KeyMark {
        on: mark(c, keys, at).on,
        ..mark(c, &inside, at)
    }
}

pub(super) fn drag(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (shown, range): (f64, RangeInclusive<f64>),
    look: &Look<'_>,
    acts: &mut Vec<Act>,
) {
    let owner = ui.scope_id().with(f);
    let held = i.held.as_ref().filter(|h| h.field == f && h.owner == owner);
    let mut v = held.map_or(shown, |h| h.value);
    let before = v;
    let (fewest, most) = f.decimals();
    let width = look.width.unwrap_or(FIELD_WIDTH);
    let r = ui
        .push_id(f, |ui| {
            let mut drag = Number::new(&mut v)
                .update_while_editing(false)
                .range(range)
                .speed(look.speed.unwrap_or_else(|| f.speed()))
                .min_decimals(fewest)
                .max_decimals(most)
                .prefix(f.prefix())
                .suffix(f.suffix())
                .custom_parser(typed)
                .min_size(vec2(width, ui.spacing().interact_size.y));
            let axis = match f {
                Key::Node(_, _, a) | Key::Part(_, _, _, a) => a,
                _ => 0,
            };
            if let Some(u) = look.units.map(|u| u[axis]) {
                drag = drag
                    .custom_formatter(move |n, d| {
                        egui::emath::format_with_decimals_in_range(n * u, d)
                    })
                    .custom_parser(move |t| typed(t).map(|x| x / u));
            }
            if let Some((p, dropped)) = look.timecode {
                let now = p.length_timecode(before.round() as i64);
                drag = drag
                    .custom_formatter(|n, _| p.length_timecode(n.round() as i64))
                    .custom_parser(move |t| frames(p, sheet_id, t, &now, dropped));
            }
            ui.add(drag)
        })
        .inner;
    let r = match look.why {
        Some(why) => r.on_disabled_hover_text(why),
        None => r,
    };
    if r.drag_started() {
        acts.push(Act::Hold(owner, f, before));
    }
    if r.dragged() && r.changed() {
        acts.push(Act::Drag(owner, f, v));
    }
    if r.drag_stopped() || (held.is_some_and(|h| h.dragging) && !r.dragged()) {
        acts.push(Act::Land(owner, f));
    } else if r.changed() && !r.dragged() {
        acts.push(Act::Put(f, v));
    } else if r.has_focus() {
        acts.push(Act::Edit(owner, f, v));
    } else if held.is_some() && !r.dragged() {
        acts.push(Act::Release(owner, f));
    }
}

pub(super) fn key_acts(ui: &mut egui::Ui, f: Key, keys: &KeyMark, acts: &mut Vec<Act>) {
    let linear = matches!(f, Key::Picture(Field::AnchorX | Field::AnchorY));
    let eases: &[Ease] = if linear { &[] } else { &Ease::ALL };
    match key_buttons(ui, keys, eases, None) {
        Some(KeyClick::Step(dir)) => acts.push(Act::Step(f, dir)),
        Some(KeyClick::Toggle) => acts.push(Act::Toggle(f)),
        Some(KeyClick::Ease(e)) => acts.push(Act::KeyEase(f, e)),
        None => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn field(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (set, shown, range): (bool, f64, RangeInclusive<f64>),
    look: Look<'_>,
    keys: Option<KeyMark>,
    acts: &mut Vec<Act>,
) {
    label(ui, f.label(), set);
    field_rest(sheet_id, ui, f, i, (set, shown, range), look, keys, acts);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn field_rest(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (set, shown, range): (bool, f64, RangeInclusive<f64>),
    look: Look<'_>,
    keys: Option<KeyMark>,
    acts: &mut Vec<Act>,
) {
    ui.horizontal(|ui| {
        if look.off {
            ui.disable();
        }
        drag(sheet_id, ui, f, i, (shown, range), &look, acts);
        if let Some(keys) = keys {
            key_acts(ui, f, &keys, acts);
        }
    });
    if reset(ui, set || look.dead_reset) && !look.dead_reset {
        acts.push(match f {
            Key::Volume | Key::Pan => Act::Unkey(f),
            Key::Picture(field) if field.channel().is_some() => Act::ResetChannel(field),
            Key::Center(axis) => Act::ResetCenter(axis),
            f => Act::Put(f, f.usual()),
        });
    }
    ui.end_row();
}

pub(super) fn shut_group(ui: &mut egui::Ui, name: &str) {
    ui.add_enabled_ui(false, |ui| {
        let id = ui.make_persistent_id(("inspector-shut", name));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| ui.label(RichText::new(name).strong()))
            .body(|_| {});
    });
}

pub(crate) fn group<R>(
    ui: &mut egui::Ui,
    name: &str,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> R {
    switched_group(ui, name, None, header, rows).1
}

pub(crate) fn switched_group<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    switched_fold(ui, name, switch, header, |ui| {
        egui::Grid::new(("inspector-rows", name))
            .num_columns(3)
            .min_col_width(84.0)
            .spacing([8.0, 6.0])
            .show(ui, rows);
    })
}

pub(crate) fn switched_fold<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    body: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    let id = ui.make_persistent_id(("inspector", name));
    let (_, header, _) =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
            .show_header(ui, |ui| {
                let flipped = switch.and_then(|now| {
                    let mut on = now;
                    ui.checkbox(&mut on, "").clicked().then_some(on)
                });
                ui.label(RichText::new(name).strong());
                (flipped, header(ui))
            })
            .body(body);
    header.inner
}

pub(super) fn section(
    ui: &mut egui::Ui,
    (name, tool): (&str, PictureTool),
    (set, switch, keys): (bool, Option<bool>, Option<KeyMark>),
    acts: &mut Vec<Act>,
    rows: impl FnOnce(&mut egui::Ui, &mut Vec<Act>),
) {
    let header = |ui: &mut egui::Ui| {
        let click = keys
            .as_ref()
            .and_then(|k| key_buttons(ui, k, &Ease::ALL, None));
        let reset = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(set, egui::Button::new("Reset")).clicked()
            })
            .inner;
        (reset, click)
    };
    let (flipped, (cleared, click)) = switched_group(ui, name, switch, header, |ui| rows(ui, acts));
    if let Some(on) = flipped {
        acts.push(Act::Switch(tool, on));
    }
    if cleared {
        acts.push(Act::Clear(tool));
    }
    match click {
        Some(KeyClick::Step(dir)) => acts.push(Act::GroupStep(tool, dir)),
        Some(KeyClick::Toggle) => acts.push(Act::GroupKey(tool, None)),
        Some(KeyClick::Ease(e)) => acts.push(Act::GroupKey(tool, Some(e))),
        None => {}
    }
}

pub(super) fn group_values(tool: PictureTool) -> &'static [PictureValue] {
    match tool {
        PictureTool::Transform => &[
            PictureValue::Zoom,
            PictureValue::Position,
            PictureValue::Rotation,
            PictureValue::Anchor,
            PictureValue::Pitch,
            PictureValue::Yaw,
        ],
        PictureTool::Crop => &[
            PictureValue::CropLeft,
            PictureValue::CropRight,
            PictureValue::CropTop,
            PictureValue::CropBottom,
            PictureValue::CropSoftness,
        ],
        PictureTool::Composite => &[PictureValue::Opacity],
        PictureTool::LensCorrection => &[PictureValue::Distortion],
        PictureTool::DynamicZoom | PictureTool::Composition | PictureTool::Stabilization => &[],
    }
}

pub(super) fn value_times(c: Timed<&Clip>, v: PictureValue) -> Vec<i64> {
    let keys = (c.picture.as_ref()).map_or_else(Vec::new, |pic| pic.keys_of(v).into_owned());
    keys.iter()
        .map(|k| c.key_time(k.frame).round() as i64)
        .collect()
}

pub(super) fn group_mark(
    tool: PictureTool,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
) -> Option<KeyMark> {
    let [one] = chosen else {
        return None;
    };
    let c = p.clip(sheet_id, one.id)?;
    let keys: Vec<Keyframe> = group_values(tool)
        .iter()
        .flat_map(|v| {
            (c.picture.as_ref()).map_or_else(Vec::new, |pic| pic.keys_of(*v).into_owned())
        })
        .collect();
    Some(mark(c, &keys, at))
}

pub(super) fn audio_group_mark(
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    sounds: &[Sound],
) -> Option<KeyMark> {
    let [one] = sounds else {
        return None;
    };
    let c = p.clip(sheet_id, one.id)?;
    let a = c.audio.as_ref()?;
    let keys: Vec<Keyframe> = a
        .gain_keys
        .iter()
        .chain(a.pan_keys.iter())
        .copied()
        .collect();
    Some(mark(c, &keys, at))
}

pub(super) fn transform(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let set = chosen
        .iter()
        .any(|c| uses(&c.shown, PictureTool::Transform));
    let keys = group_mark(PictureTool::Transform, p, sheet_id, at, chosen);
    section(
        ui,
        ("Transform", PictureTool::Transform),
        (set, Some(!first.shown.transform_off), keys),
        acts,
        |ui, acts| {
            let linked = first.shown.zoom_link != Some(false);
            let zoom = if linked {
                [Field::Zoom, Field::LinkedZoomY]
            } else {
                [Field::ZoomX, Field::ZoomY]
            };
            let rows = [
                ("Zoom", zoom, Some(linked)),
                ("Position", [Field::X, Field::Y], None),
            ];
            for row in rows {
                pair_row(ui, row, i, p, sheet_id, at, chosen, acts);
            }
            number(ui, Field::Rotation, i, p, sheet_id, at, chosen, acts);
            let anchor = ("Anchor Point", [Field::AnchorX, Field::AnchorY], None);
            pair_row(ui, anchor, i, p, sheet_id, at, chosen, acts);
            number(ui, Field::Pitch, i, p, sheet_id, at, chosen, acts);
            number(ui, Field::Yaw, i, p, sheet_id, at, chosen, acts);
            let flipped = chosen
                .iter()
                .any(|c| c.shown.flip_horizontal || c.shown.flip_vertical);
            label(ui, "Flip", flipped);
            ui.horizontal(|ui| {
                let p = &first.shown;
                for (k, icon, text, on) in [
                    (0, FLIP_HORIZONTAL, "Horizontal", p.flip_horizontal),
                    (1, FLIP_VERTICAL, "Vertical", p.flip_vertical),
                ] {
                    let b = egui::Button::selectable(on, format!("{icon} {text}"));
                    if ui.add(b).clicked() {
                        let mut to = [None; 2];
                        to[k] = Some(!on);
                        acts.push(Act::Flips(to));
                    }
                }
            });
            if reset(ui, flipped) {
                acts.push(Act::Flips([Some(false); 2]));
            }
            ui.end_row();
        },
    );
}

pub(super) fn path_option_label(o: &PathOption) -> String {
    let base = format!("{} - {} - {}", o.clip_name, o.node, o.pattern_name);
    match o.has_path {
        true => base,
        false => format!("{base} (Empty)"),
    }
}

pub(super) fn mask_set(m: &EffectMask) -> EffectMaskSet {
    EffectMaskSet {
        on: Some(m.on),
        shape: Some(m.shape),
        center: Some(m.center),
        size: Some(m.size),
        points: Some(m.points.clone()),
        rotation: Some(m.rotation),
        soft: Some(m.soft),
        invert: Some(m.invert),
        follow: Some(
            m.follow
                .as_ref()
                .map(|f| Box::new(crate::panels::viewer::placing::follow_set(f))),
        ),
    }
}

pub(super) fn follow_picker(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    current: Option<&PathFollow>,
    paths: &[PathOption],
) -> Option<Option<PathFollow>> {
    let mut picked = None;
    let shown = match current {
        None => "None".to_string(),
        Some(f) => paths
            .iter()
            .find(|o| o.clip == f.clip && o.node == f.node && o.pattern == f.pattern)
            .map(path_option_label)
            .unwrap_or_else(|| format!("{} - {} #{}", f.clip, f.node, f.pattern)),
    };
    egui::ComboBox::from_id_salt(id)
        .width(170.0)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "None").clicked() && current.is_some() {
                picked = Some(None);
            }
            for opt in paths {
                let active = current.is_some_and(|f| {
                    f.clip == opt.clip && f.node == opt.node && f.pattern == opt.pattern
                });
                if ui
                    .selectable_label(active, path_option_label(opt))
                    .clicked()
                    && !active
                {
                    let next = match current {
                        Some(f) => PathFollow {
                            clip: opt.clip,
                            node: opt.node.clone(),
                            pattern: opt.pattern,
                            ..f.clone()
                        },
                        None => PathFollow::new(opt.clip, opt.node.clone(), opt.pattern),
                    };
                    picked = Some(Some(next));
                }
            }
        });
    picked
}

pub(super) fn follow_rows(ui: &mut egui::Ui, f: &PathFollow) -> Option<PathFollow> {
    let mut next = f.clone();
    let mut dirty = false;
    label(ui, "Track", true);
    ui.horizontal(|ui| {
        dirty |= ui.toggle_value(&mut next.position, "Position").changed();
        dirty |= ui.toggle_value(&mut next.scale, "Scale").changed();
        dirty |= ui.toggle_value(&mut next.rotation, "Rotation").changed();
        dirty |= ui.toggle_value(&mut next.relative, "Relative").changed();
    });
    ui.end_row();
    label(ui, "Offset", next.offset != [0.0, 0.0]);
    ui.horizontal(|ui| {
        for v in &mut next.offset {
            dirty |= ui
                .add(
                    Number::new(v)
                        .speed(0.005)
                        .range(-10.0..=10.0)
                        .fixed_decimals(3),
                )
                .changed();
        }
    });
    if reset(ui, next.offset != [0.0, 0.0]) {
        next.offset = [0.0, 0.0];
        dirty = true;
    }
    ui.end_row();
    dirty.then_some(next)
}

pub(super) fn follow_section(
    ui: &mut egui::Ui,
    p: &Project,
    sheet_id: &SheetId,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let current = first.shown.follow.as_ref();
    let any = chosen.iter().any(|c| c.shown.follow.is_some());
    let paths: Vec<PathOption> = available_paths(p, sheet_id)
        .into_iter()
        .filter(|o| !chosen.iter().any(|c| c.id == o.clip))
        .collect();
    let switch = current.map(|f| f.on);
    let header = |ui: &mut egui::Ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(any, egui::Button::new("Reset")).clicked()
        })
        .inner
    };
    let mut next: Option<Option<PathFollow>> = None;
    let (toggled, cleared) = switched_group(ui, "Follow Path", switch, header, |ui| {
        label(ui, "Path", current.is_some());
        if let Some(pick) = follow_picker(ui, "inspector-follow-path", current, &paths) {
            next = Some(pick);
        }
        ui.end_row();
        if let Some(f) = current
            && let Some(updated) = follow_rows(ui, f)
        {
            next = Some(Some(updated));
        }
    });
    if cleared {
        acts.push(Act::Follow(None));
    } else if let Some(on) = toggled
        && let Some(f) = current
    {
        acts.push(Act::Follow(Some(PathFollow { on, ..f.clone() })));
    } else if let Some(pick) = next {
        acts.push(Act::Follow(pick));
    }
}

pub(super) fn crop(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let set = chosen.iter().any(|c| uses(&c.shown, PictureTool::Crop));
    let switch = Some(!chosen[0].shown.crop_off);
    let keys = group_mark(PictureTool::Crop, p, sheet_id, at, chosen);
    section(
        ui,
        ("Crop", PictureTool::Crop),
        (set, switch, keys),
        acts,
        |ui, acts| {
            for f in [
                Field::Left,
                Field::Right,
                Field::Top,
                Field::Bottom,
                Field::Softness,
            ] {
                number(ui, f, i, p, sheet_id, at, chosen, acts);
            }
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn lens_correction(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    running: bool,
    acts: &mut Vec<Act>,
) {
    let set = chosen
        .iter()
        .any(|c| uses(&c.shown, PictureTool::LensCorrection));
    let switch = Some(!chosen[0].shown.lens_correction_off);
    let keys = group_mark(PictureTool::LensCorrection, p, sheet_id, at, chosen);
    let analyzable: Vec<ClipId> = chosen
        .iter()
        .filter(|c| lookup::picture::lens_analyzable(p, sheet_id, c.id).is_ok())
        .map(|c| c.id)
        .collect();
    section(
        ui,
        ("Lens Correction", PictureTool::LensCorrection),
        (set, switch, keys),
        acts,
        |ui, acts| {
            number(ui, Field::Distortion, i, p, sheet_id, at, chosen, acts);
            label(ui, "", false);
            let button = egui::Button::new("Analyze");
            if ui
                .add_enabled(!analyzable.is_empty() && !running, button)
                .clicked()
            {
                acts.push(Act::AnalyzeLens(analyzable));
            }
            ui.end_row();
        },
    );
}

pub(super) fn composite(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let set = chosen
        .iter()
        .any(|c| uses(&c.shown, PictureTool::Composite));
    let section_name = ("Composite", PictureTool::Composite);
    let keys = group_mark(PictureTool::Composite, p, sheet_id, at, chosen);
    section(ui, section_name, (set, None, keys), acts, |ui, acts| {
        let now = chosen[0].shown.mode();
        let mixed = chosen
            .iter()
            .any(|c| c.shown.mode() != CompositeMode::Normal);
        label(ui, "Composite Mode", mixed);
        egui::ComboBox::from_id_salt("inspector-mode")
            .selected_text(mode_label(now))
            .show_ui(ui, |ui| {
                for m in CompositeMode::ALL {
                    if ui.selectable_label(m == now, mode_label(m)).clicked() {
                        acts.push(Act::Mode(m));
                    }
                }
            });
        if reset(ui, mixed) {
            acts.push(Act::Mode(CompositeMode::Normal));
        }
        ui.end_row();
        number(ui, Field::Opacity, i, p, sheet_id, at, chosen, acts);
    });
}

pub(super) fn scaling(ui: &mut egui::Ui, chosen: &[Chosen], acts: &mut Vec<Act>) {
    let now = chosen[0].shown.scaling;
    let scaling_set = chosen.iter().any(|c| !c.shown.scaling.is_project());
    let filter_now = chosen[0].shown.resize_filter;
    let filter_set = chosen.iter().any(|c| !c.shown.resize_filter.is_project());
    let any_set = scaling_set || filter_set;
    let header = |ui: &mut egui::Ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(any_set, egui::Button::new("Reset"))
                .clicked()
        })
        .inner
    };
    let cleared = group(ui, "Scaling", header, |ui| {
        label(ui, "Scaling", scaling_set);
        egui::ComboBox::from_id_salt("inspector-scaling")
            .selected_text(now.title())
            .show_ui(ui, |ui| {
                for s in ClipScaling::ALL {
                    if ui.selectable_label(s == now, s.title()).clicked() && s != now {
                        acts.push(Act::Scaling(s));
                    }
                }
            });
        if reset(ui, scaling_set) {
            acts.push(Act::Scaling(ClipScaling::Project));
        }
        ui.end_row();
        label(ui, "Resize Filter", filter_set);
        egui::ComboBox::from_id_salt("inspector-resize-filter")
            .selected_text(filter_now.title())
            .show_ui(ui, |ui| {
                for f in ClipResizeFilter::ALL {
                    if ui.selectable_label(f == filter_now, f.title()).clicked() && f != filter_now
                    {
                        acts.push(Act::ResizeFilter(f));
                    }
                }
            });
        if reset(ui, filter_set) {
            acts.push(Act::ResizeFilter(ClipResizeFilter::Project));
        }
        ui.end_row();
    });
    if cleared {
        acts.push(Act::ResetScaling);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dynamic_zoom(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    chosen: &[Chosen],
    boxes: bool,
    acts: &mut Vec<Act>,
) {
    let zooms: Vec<DynamicZoom> = chosen.iter().filter_map(|c| c.shown.dynamic_zoom).collect();
    let on = !zooms.is_empty();
    let first = chosen[0].shown.dynamic_zoom;
    let section_name = ("Dynamic Zoom", PictureTool::DynamicZoom);
    section(ui, section_name, (on, None, None), acts, |ui, acts| {
        label(ui, "Dynamic Zoom", on);
        dialog::switch(ui, |ui| {
            if ui
                .add(egui::Button::selectable(first.is_none(), "Off"))
                .clicked()
                && on
            {
                acts.push(Act::Zooming(false));
            }
            if ui
                .add(egui::Button::selectable(first.is_some(), "On"))
                .clicked()
                && zooms.len() < chosen.len()
            {
                acts.push(Act::Zooming(true));
            }
        });
        if reset(ui, on) {
            acts.push(Act::Zooming(false));
        }
        ui.end_row();
        for f in [
            Field::StartZoom,
            Field::StartX,
            Field::StartY,
            Field::EndZoom,
            Field::EndX,
            Field::EndY,
        ] {
            number(ui, f, i, p, sheet_id, at, chosen, acts);
        }
        let eased = zooms.iter().any(|z| z.ease != Ease::Linear);
        label(ui, "Ease", eased);
        ui.add_enabled_ui(first.is_some(), |ui| {
            let now = first.map_or(Ease::Linear, |z| z.ease);
            egui::ComboBox::from_id_salt("inspector-ease")
                .selected_text(ease_label(now))
                .show_ui(ui, |ui| {
                    for e in Ease::ALL {
                        if ui.selectable_label(e == now, ease_label(e)).clicked() {
                            acts.push(Act::Ease(e));
                        }
                    }
                });
        });
        if reset(ui, eased) {
            acts.push(Act::Ease(Ease::Linear));
        }
        ui.end_row();
        label(ui, "", false);
        ui.horizontal(|ui| {
            let show = egui::Button::selectable(boxes, "Show Boxes");
            if ui.add(show).clicked() {
                acts.push(Act::Boxes);
            }
            if ui.add_enabled(on, egui::Button::new("Swap")).clicked() {
                acts.push(Act::Swap);
            }
        });
        ui.end_row();
    });
}
