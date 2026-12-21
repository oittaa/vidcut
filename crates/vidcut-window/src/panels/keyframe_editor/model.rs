use crate::bridge::Picked;
use crate::panels::inspector::Shape as Frame;
use crate::panels::timeline::geometry::SNAP_PX;
use eframe::egui::{Color32, Pos2, Rect, Vec2};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, CueRef, HolderRef, KeyPicks, KeyframeFilter, KeyframesPick, KeyframesSet, LoopType,
    OneOrMany, PictureChange, PictureCommand, Request, TimeRulerUnit,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::generators::CENTER;
use vidcut_project::keyframes::{ease_of, eases};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Clip, Ease, EffectValue, Handle, KeyHolder, KeyOwner, KeyParam, KeyRepeat, KeyStep, KeyValue,
    Keyframe, Media, Picture, Project, Speed, TextStroke, Timed, Title, TitleShadow,
};
use vidcut_project::time::TimeSpec;

use super::tray::Tray;
use vidcut_project::lookup;
use vidcut_project::lookup::keyframes::takes_shape;
use vidcut_project::model::KeySkew;

pub(super) const LABEL: f32 = 182.0;
pub(super) const DOT: f32 = 8.0;
pub(super) const RULER_H: f32 = 20.0;
pub(super) const GROUP_H: f32 = 22.0;
pub(super) const TRACK_H: f32 = 26.0;
pub(super) const CURVE_H: f32 = 110.0;
pub(super) const GRAPH_ZOOM_MOST: f64 = 100.0;
pub(super) const PAN_W: f32 = 10.0;
pub(super) const DIMMED: f32 = 0.65;
pub(super) const HUES: [Color32; 6] = [
    Color32::from_rgb(240, 140, 60),
    Color32::from_rgb(90, 170, 250),
    Color32::from_rgb(110, 205, 120),
    Color32::from_rgb(235, 110, 170),
    Color32::from_rgb(225, 205, 80),
    Color32::from_rgb(90, 210, 210),
];
pub(super) const BAR_H: f32 = 68.0;
pub(super) const SCROLL_H: f32 = 12.0;
pub(super) const ZOOM_W: f32 = 72.0;
pub(super) const LEAST_FRAMES: f64 = 4.0;
pub(super) const DETAIL: f64 = 4.0;
pub(super) const HIT: f32 = 8.0;
pub(super) const LINE_HIT: f32 = 6.0;
pub(super) const LEAST_SCALE: f64 = 0.01;
pub(super) const TICK_GAP: f32 = 96.0;
pub(super) const FIELD_W: f32 = 72.0;
pub(super) const TRAY_ROWS: usize = 7;
pub(super) const WINDOW: crate::frame::window::Separate = crate::frame::window::Separate {
    title: "Keyframe Editor",
    file: "window-keyframes.json",
    size: [900.0, 420.0],
};
pub(super) const SELECT_ONE: &str = "Select a clip or a subtitle.";
pub(super) const GROUPS: [Group; 7] = [
    Group::Generator,
    Group::Transform,
    Group::Crop,
    Group::Composite,
    Group::LensCorrection,
    Group::Speed,
    Group::Audio,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Group {
    Generator,
    Transform,
    Crop,
    Composite,
    LensCorrection,
    Effect(usize),
    Speed,
    Audio,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Mark {
    pub(super) param: KeyParam,
    pub(super) frame: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Axis {
    None,
    X,
    Y,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Lock {
    Time,
    Value,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Keys,
    Group,
    Handle,
    Line,
    Shape,
    SpeedSection,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HandleEdit {
    pub(super) mark: Mark,
    pub(super) out: bool,
    pub(super) handle: Handle,
}

#[derive(Clone, Debug)]
pub(super) struct Shift {
    pub(super) marks: Vec<Mark>,
    pub(super) dt: i64,
    pub(super) dv: f64,
    pub(super) axis: Axis,
    pub(super) handles: Vec<HandleEdit>,
    pub(super) snap: Option<i64>,
    pub(super) scaled: Option<Scaled>,
    pub(super) speed_drag: Option<(usize, i64, f64)>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Scaled {
    pub(super) param: KeyParam,
    pub(super) frames: Vec<i64>,
    pub(super) time: Option<(f64, f64)>,
    pub(super) value: Option<(f64, f64)>,
    pub(super) skew: Option<KeySkew>,
    pub(super) t: (f64, f64),
    pub(super) v: (f64, f64),
    pub(super) placed: Vec<(i64, Keyframe)>,
}

#[derive(Clone, Debug)]
pub(super) struct ShapeFix {
    pub(super) param: KeyParam,
    pub(super) side: (i8, i8),
    pub(super) t: (f64, f64),
    pub(super) v: (f64, f64),
    pub(super) frames: Vec<i64>,
}

#[derive(Clone)]
pub(super) struct ShapeBox {
    pub(super) clip: KeyHolder,
    pub(super) param: KeyParam,
    pub(super) t: (f64, f64),
    pub(super) v: (f64, f64),
    pub(super) keys: Vec<(i64, f64)>,
}

#[derive(Clone, Debug)]
pub(super) struct Drag {
    pub(super) clip: KeyHolder,
    pub(super) kind: Kind,
    pub(super) origin: Pos2,
    pub(super) ppf: f32,
    pub(super) v_span: f64,
    pub(super) v_height: f32,
    pub(super) marks: Vec<Mark>,
    pub(super) axis: Axis,
    pub(super) fix: Option<HandleFix>,
    pub(super) shape: Option<ShapeFix>,
    pub(super) frozen: Option<(KeyParam, f64, f64)>,
    pub(super) apart: bool,
    pub(super) lock: Option<Lock>,
    pub(super) snap: Option<i64>,
    pub(super) speed_section: Option<(usize, i64, f64)>,
}

impl Drag {
    pub(super) fn new(
        clip: &Holder,
        kind: Kind,
        origin: Pos2,
        map: TimeMap,
        marks: Vec<Mark>,
    ) -> Self {
        Self {
            clip: clip.id,
            kind,
            origin,
            ppf: map.ppf(),
            v_span: 0.0,
            v_height: 1.0,
            marks,
            axis: Axis::None,
            fix: None,
            shape: None,
            frozen: None,
            apart: false,
            lock: None,
            snap: None,
            speed_section: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HandleFix {
    pub(super) mark: Mark,
    pub(super) out: bool,
    pub(super) frames: f64,
    pub(super) value: f64,
    pub(super) key_value: f64,
    pub(super) neighbor: i64,
    pub(super) across: Option<(Handle, f64)>,
}

#[derive(Clone, Debug)]
pub(super) struct Pending {
    pub(super) clip: KeyHolder,
    pub(super) rev: u64,
    pub(super) since: Instant,
    pub(super) shift: Shift,
}

#[derive(Clone, Debug)]
pub(super) struct Lane {
    pub(super) param: KeyParam,
    pub(super) keys: Vec<Keyframe>,
    pub(super) extra: Vec<f64>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Shown {
    pub(super) from: i64,
    pub(super) key: Keyframe,
    pub(super) y: f64,
    pub(super) paired: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Plot {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) label: f32,
    pub(super) width: f32,
    pub(super) play: i64,
    pub(super) snap: Option<i64>,
    pub(super) tray: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TimeMap {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) left: f32,
    pub(super) width: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ValueMap {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) top: f32,
    pub(super) height: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Held {
    pub(super) mark: Mark,
    pub(super) y: bool,
    pub(super) value: f64,
    pub(super) from: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RowAct {
    Curve,
    Link(bool),
    Step(i64),
    Toggle,
    Reset,
}

#[derive(Clone, Debug)]
pub(super) struct Boxing {
    pub(super) clip: KeyHolder,
    pub(super) origin: Pos2,
    pub(super) tray: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Nudge {
    Left,
    Right,
    Up,
    Down,
}

impl Nudge {
    pub(crate) const ALL: [Nudge; 4] = [Nudge::Left, Nudge::Right, Nudge::Up, Nudge::Down];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Nudge::Left => "Move Selected Keyframes Left",
            Nudge::Right => "Move Selected Keyframes Right",
            Nudge::Up => "Move Selected Keyframes Up",
            Nudge::Down => "Move Selected Keyframes Down",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KeyCmd {
    Add,
    Delete,
    DeleteAll,
}

impl KeyCmd {
    pub(crate) const ALL: [KeyCmd; 3] = [KeyCmd::Add, KeyCmd::Delete, KeyCmd::DeleteAll];

    pub(crate) fn label(self) -> &'static str {
        match self {
            KeyCmd::Add => "Add Keyframe",
            KeyCmd::Delete => "Delete Keyframe",
            KeyCmd::DeleteAll => "Delete All Keyframes",
        }
    }

    pub(crate) fn action(self) -> Option<vidcut_settings::shortcuts::Action> {
        match self {
            KeyCmd::Add => Some(vidcut_settings::shortcuts::Action::AddKeyframe),
            KeyCmd::Delete => Some(vidcut_settings::shortcuts::Action::DeleteKeyframe),
            KeyCmd::DeleteAll => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Deleting {
    pub(super) clips: Vec<KeyHolder>,
    pub(super) params: Vec<KeyParam>,
    pub(super) question: String,
    pub(super) fresh: bool,
}

pub(crate) fn takes_speed(p: Option<&Project>, c: &Clip) -> bool {
    c.takes_speed() && !p.and_then(|p| p.clip_media(c)).is_some_and(Media::is_still)
}

pub(super) fn is_cue(c: &Holder) -> bool {
    matches!(c.id, KeyHolder::Cue(_))
}

pub(super) fn speed_keys(c: &Clip) -> Vec<Keyframe> {
    c.speed.as_ref().map(Speed::keyframes).unwrap_or_default()
}

pub(super) fn speed_key_upto(c: Timed<&Clip>, play: i64) -> Option<i64> {
    let u = c.content_at(play);
    speed_keys(&c)
        .into_iter()
        .map(|k| k.frame)
        .filter(|&f| f <= u)
        .max()
}

pub(super) fn speed_key_at(c: Timed<&Clip>, play: i64) -> bool {
    let u = c.content_at(play);
    speed_keys(&c).iter().any(|k| k.frame == u)
}

pub(super) fn speed_key_count(c: &Clip) -> usize {
    speed_keys(c).len()
}

pub(crate) fn add_speed_key_why(clips: &[Timed<&Clip>], play: i64) -> Option<&'static str> {
    let under: Vec<&Timed<&Clip>> = clips
        .iter()
        .filter(|c| (c.start..c.end()).contains(&play))
        .collect();
    if under.is_empty() {
        return Some("Move the playhead over the clip");
    }
    if under.iter().all(|c| c.start == play) {
        return Some("Move the playhead past the clip's first frame");
    }
    if under
        .iter()
        .all(|c| c.start == play || speed_key_at(**c, play))
    {
        return Some("Already a speed keyframe here. Move the playhead.");
    }
    None
}

pub(super) fn adds_speed_key(p: Option<&Project>, c: Timed<&Clip>, play: i64) -> bool {
    takes_speed(p, &c) && c.start < play && play < c.end() && !speed_key_at(c, play)
}

pub(super) fn fixed(param: KeyParam) -> bool {
    param.is_speed()
}

pub(super) fn key_eases(clip: &Holder, lane: &Lane, i: usize) -> (Option<Ease>, Vec<Ease>) {
    if !fixed(lane.param) {
        return (ease_of(&lane.keys, i), eases(&lane.keys, i));
    }
    match clip
        .clip()
        .and_then(|c| lookup::speed::key_ease(c, lane.keys[i].frame))
    {
        Some(now) => (Some(now), vec![Ease::Linear, Ease::EaseInOut]),
        None => (None, Vec::new()),
    }
}

#[derive(Clone)]
pub(super) struct Holder {
    pub(super) id: KeyHolder,
    project: Arc<Project>,
    sheet: SheetId,
    place: Place,
}

#[derive(Clone, Copy)]
enum Place {
    Clip(usize, usize),
    Cue(usize, usize),
}

#[cfg(test)]
impl From<Timed> for Holder {
    fn from(clip: Timed) -> Self {
        let id = KeyHolder::Clip(clip.id);
        let mut p = Project::new(Default::default());
        let sheet_id = &p.open_sheet();
        let main = p
            .tracks(sheet_id)
            .index_of_slot(vidcut_project::model::TrackSlot::MAIN)
            .expect("a new project has V1");
        p.tracks_mut(sheet_id).track_mut(main).clips().push(clip);
        Self::of(sheet_id, &Arc::new(p), &id).expect("the clip was just put on V1")
    }
}

impl Holder {
    pub(super) fn of(sheet_id: &SheetId, p: &Arc<Project>, id: &KeyHolder) -> Option<Self> {
        let place = match id {
            KeyHolder::Clip(clip) => {
                let (ti, ci) = p.find_clip(sheet_id, *clip)?;
                Place::Clip(ti, ci)
            }
            KeyHolder::Cue(cue) => {
                let (ti, qi) = p.find_cue(sheet_id, *cue)?;
                Place::Cue(ti, qi)
            }
        };
        Some(Self {
            id: *id,
            project: Arc::clone(p),
            sheet: *sheet_id,
            place,
        })
    }

    pub(super) fn owner(&self) -> KeyOwner<'_> {
        match self.place {
            Place::Clip(ti, ci) => {
                KeyOwner::Clip(self.project.tracks(&self.sheet).at(ti).clips.at(ci))
            }
            Place::Cue(ti, qi) => KeyOwner::Cue(&self.project.subtitles(&self.sheet)[ti].cues[qi]),
        }
    }

    pub(super) fn clip(&self) -> Option<&Clip> {
        self.owner().clip()
    }

    pub(super) fn picture(&self) -> Option<&Picture> {
        self.owner().picture()
    }

    pub(super) fn title(&self) -> Option<&Title> {
        self.owner().title()
    }

    pub(super) fn start(&self) -> i64 {
        self.owner().start()
    }

    pub(super) fn end(&self) -> i64 {
        self.owner().end()
    }

    pub(super) fn content_at(&self, t: i64) -> i64 {
        self.owner().content_at(t)
    }

    pub(super) fn key_at(&self, t: f64) -> f64 {
        self.owner().key_at(t)
    }

    pub(super) fn time_of(&self, frame: f64) -> f64 {
        self.owner().time_of(frame)
    }

    pub(super) fn key_time(&self, frame: i64) -> f64 {
        self.owner().key_time(frame)
    }

    pub(super) fn audio(&self) -> Option<&vidcut_project::model::ClipAudio> {
        self.owner().audio()
    }

    pub(super) fn generator(&self) -> Option<&vidcut_project::model::Generator> {
        self.owner().generator()
    }

    pub(super) fn speed(&self) -> Option<&Speed> {
        self.clip()?.speed.as_ref()
    }

    pub(super) fn speed_keys(&self) -> Vec<Keyframe> {
        self.speed().map(Speed::keyframes).unwrap_or_default()
    }

    pub(super) fn pace(&self) -> vidcut_project::pace::Pace {
        self.clip().map(Clip::pace).unwrap_or_default()
    }

    pub(super) fn has_picture(&self) -> bool {
        self.clip().is_none_or(lookup::picture::has_picture)
    }

    pub(super) fn shape(&self, p: &Project) -> Frame {
        match self.clip() {
            Some(c) => crate::panels::inspector::shape(p, c),
            None => crate::panels::inspector::plain_shape(p),
        }
    }

    pub(super) fn name(&self, p: &Project) -> String {
        match self.owner() {
            KeyOwner::Clip(c) => p.clip_name(&c).unwrap_or_default(),
            KeyOwner::Cue(q) => vidcut_project::cue_text::plain(&q.text).replace('\n', " "),
        }
    }
}

pub(super) struct Target {
    pub(super) clip: Holder,
    pub(super) marks: Vec<Mark>,
    pub(super) rows: Vec<KeyParam>,
    pub(super) lanes: Vec<Lane>,
    pub(super) play: i64,
}

impl Target {
    pub(super) fn takes(&self, param: KeyParam) -> bool {
        match param {
            KeyParam::Volume | KeyParam::Pan => self.clip.clip().is_some_and(|c| c.audio.is_some()),
            KeyParam::Speed | KeyParam::RetimeFrame => {
                self.clip.start() < self.play && self.play < self.clip.end()
            }
            _ => true,
        }
    }

    pub(super) fn keyed_here(&self, param: KeyParam) -> bool {
        self.lane(param).is_some_and(|l| {
            l.keys
                .iter()
                .any(|k| self.clip.key_time(k.frame).round() as i64 == self.play)
        })
    }

    pub(super) fn count(&self, param: KeyParam) -> usize {
        self.lane(param).map_or(0, |l| l.keys.len())
    }

    pub(super) fn lane(&self, param: KeyParam) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.param == param)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum GraphScale {
    Off,
    On,
    #[default]
    Normalized,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tool {
    #[default]
    Pointer,
    Shape,
    Hand,
    Add,
}

pub(crate) struct Editor {
    pub(super) clip: Option<KeyHolder>,
    pub(super) selected: Vec<Mark>,
    pub(super) anchor: Option<Mark>,
    pub(super) tool: Tool,
    pub(super) shape_box: Option<ShapeBox>,
    pub(super) shaping: Option<(Pos2, bool)>,
    pub(super) handles_all: bool,
    pub(super) tips_off: bool,
    pub(super) strength: Option<(Mark, bool, f64)>,
    pub(super) rows: Vec<KeyParam>,
    pub(super) deleting: Option<Deleting>,
    pub(super) boxing: Option<Boxing>,
    pub(super) seen: Vec<(Pos2, KeyHolder, Mark)>,
    pub(super) tray: bool,
    pub(super) laid: Option<Rc<Tray>>,
    pub(super) drag: Option<Drag>,
    pub(super) pending: Option<Pending>,
    pub(super) menu: Option<Mark>,
    pub(super) menu_curve: bool,
    pub(super) menu_tray: bool,
    pub(super) tab_filter: KeyframeFilter,
    pub(super) tray_filter: KeyframeFilter,
    pub(super) picked_params: Vec<KeyParam>,
    pub(super) ruler: TimeRulerUnit,
    pub(super) snap_off: bool,
    pub(super) flat_off: bool,
    pub(super) legacy_speed_mode: bool,
    pub(super) closed: Vec<Group>,
    pub(super) curves: Vec<KeyParam>,
    pub(super) names_off: bool,
    pub(super) graph: bool,
    pub(super) tray_graph: bool,
    pub(super) graph_off: Vec<KeyParam>,
    pub(super) graph_active: Option<KeyParam>,
    pub(super) graph_scale: GraphScale,
    pub(super) graph_zoom: f64,
    pub(super) graph_pan: Option<f64>,
    pub(super) view: Option<(f64, f64)>,
    pub(super) held: Option<Held>,
    pub(super) fresh: Option<(KeyParam, i64, Instant)>,
    pub(super) grab: Option<(f64, (f64, f64))>,
    pub(super) tray_area: Option<Rect>,
    pub(super) panel_area: Option<Rect>,
    pub(super) focused: bool,
    pub(super) window: crate::frame::window::Tool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            clip: None,
            selected: Vec::new(),
            anchor: None,
            tool: Tool::Pointer,
            shape_box: None,
            shaping: None,
            handles_all: false,
            tips_off: false,
            strength: None,
            rows: Vec::new(),
            deleting: None,
            boxing: None,
            seen: Vec::new(),
            tray: false,
            laid: None,
            drag: None,
            pending: None,
            menu: None,
            menu_curve: false,
            menu_tray: false,
            tab_filter: KeyframeFilter::All,
            tray_filter: KeyframeFilter::Keyed,
            picked_params: Vec::new(),
            ruler: TimeRulerUnit::Seconds,
            snap_off: false,
            flat_off: false,
            legacy_speed_mode: false,
            closed: Vec::new(),
            curves: Vec::new(),
            names_off: false,
            graph: false,
            tray_graph: false,
            graph_off: Vec::new(),
            graph_active: None,
            graph_scale: GraphScale::Normalized,
            graph_zoom: 0.0,
            graph_pan: None,
            view: None,
            held: None,
            fresh: None,
            grab: None,
            tray_area: None,
            panel_area: None,
            focused: false,
            window: crate::frame::window::Tool::default(),
        }
    }
}

impl Editor {
    pub(crate) fn leave(&mut self) {
        self.drag = None;
        self.boxing = None;
    }

    pub(crate) fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub(crate) fn asking(&self) -> bool {
        self.deleting.is_some()
    }

    pub(super) fn reset_ui(&mut self) {
        self.tab_filter = KeyframeFilter::All;
        self.tray_filter = KeyframeFilter::Keyed;
        self.picked_params.clear();
        self.ruler = TimeRulerUnit::Seconds;
        self.closed.clear();
        self.curves.clear();
        self.names_off = false;
        self.graph = false;
        self.tray_graph = false;
        self.graph_off.clear();
        self.graph_active = None;
        self.graph_scale = GraphScale::Normalized;
        self.graph_zoom = 0.0;
        self.graph_pan = None;
        self.view = None;
        self.tool = Tool::Pointer;
        self.shape_box = None;
        self.shaping = None;
        self.handles_all = false;
        self.tips_off = false;
        self.snap_off = false;
        self.flat_off = false;
        self.legacy_speed_mode = false;
    }
}

pub(super) fn group_of(param: KeyParam) -> Group {
    match param {
        KeyParam::Position
        | KeyParam::Zoom
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::Rotation
        | KeyParam::Anchor
        | KeyParam::Pitch
        | KeyParam::Yaw => Group::Transform,
        KeyParam::Volume | KeyParam::Pan => Group::Audio,
        KeyParam::CropLeft
        | KeyParam::CropRight
        | KeyParam::CropTop
        | KeyParam::CropBottom
        | KeyParam::CropSoftness => Group::Crop,
        KeyParam::Distortion => Group::LensCorrection,
        KeyParam::Opacity => Group::Composite,
        KeyParam::Speed | KeyParam::RetimeFrame => Group::Speed,
        KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::TextPosition
        | KeyParam::TextZoom
        | KeyParam::TextRotation
        | KeyParam::UpperPosition
        | KeyParam::UpperZoom
        | KeyParam::UpperRotation
        | KeyParam::LowerPosition
        | KeyParam::LowerZoom
        | KeyParam::LowerRotation
        | KeyParam::ShadowOffset
        | KeyParam::ShadowBlur
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::BackgroundCenter
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::TextOutlineSize => Group::Generator,
        KeyParam::Effect(q) => Group::Effect(q.effect),
    }
}

pub(super) fn groups_of(clip: &Holder) -> Vec<Group> {
    let effects = clip.picture().map_or(0, |p| p.effects.len());
    let mut out = GROUPS.to_vec();
    let at = out
        .iter()
        .position(|g| *g == Group::Speed)
        .unwrap_or(out.len());
    out.splice(at..at, (0..effects).map(Group::Effect));
    out
}

pub(super) fn group_name(group: Group, clip: &Holder) -> String {
    match group {
        Group::Generator => "Generator".to_string(),
        Group::Transform => "Transform".to_string(),
        Group::Crop => "Cropping".to_string(),
        Group::LensCorrection => "Lens Correction".to_string(),
        Group::Composite => "Composite".to_string(),
        Group::Effect(n) => effect_name(clip, n),
        Group::Speed => "Speed".to_string(),
        Group::Audio => "Audio".to_string(),
    }
}

pub(super) fn effect_name(clip: &Holder, n: usize) -> String {
    let effects = clip.picture().map_or(&[][..], |p| &p.effects);
    let Some(e) = effects.get(n) else {
        return String::new();
    };
    let same = effects.iter().filter(|x| x.kind() == e.kind()).count();
    if same > 1 {
        format!("{} {}", e.kind().name(), n + 1)
    } else {
        e.kind().name().to_string()
    }
}

pub(super) fn effect_value_name(value: EffectValue) -> String {
    if value == EffectValue::HvRatio {
        return "H vs V Ratio".to_string();
    }
    value
        .name()
        .split('_')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<String>>()
        .join(" ")
}

pub(super) fn lane_name(param: KeyParam) -> String {
    if let KeyParam::Effect(q) = param {
        return effect_value_name(q.value);
    }
    plain_lane_name(param).to_string()
}

pub(super) fn plain_lane_name(param: KeyParam) -> &'static str {
    match param {
        KeyParam::Effect(_) => "",
        KeyParam::Volume => "Volume",
        KeyParam::Pan => "Pan",
        KeyParam::Position => "Position",
        KeyParam::Zoom => "Zoom",
        KeyParam::PositionX => "Position X",
        KeyParam::PositionY => "Position Y",
        KeyParam::ZoomX => "Zoom X",
        KeyParam::ZoomY => "Zoom Y",
        KeyParam::Rotation => "Rotation Angle",
        KeyParam::TextPosition => "Text Position",
        KeyParam::TextZoom => "Text Zoom",
        KeyParam::TextRotation => "Text Rotation",
        KeyParam::UpperPosition => "Upper Position",
        KeyParam::UpperZoom => "Upper Zoom",
        KeyParam::UpperRotation => "Upper Rotation",
        KeyParam::LowerPosition => "Lower Position",
        KeyParam::LowerZoom => "Lower Zoom",
        KeyParam::LowerRotation => "Lower Rotation",
        KeyParam::Anchor => "Anchor Point",
        KeyParam::Pitch => "Pitch",
        KeyParam::Yaw => "Yaw",
        KeyParam::CropLeft => "Crop Left",
        KeyParam::CropRight => "Crop Right",
        KeyParam::CropTop => "Crop Top",
        KeyParam::CropBottom => "Crop Bottom",
        KeyParam::CropSoftness => "Softness",
        KeyParam::Distortion => "Distortion",
        KeyParam::Opacity => "Opacity",
        KeyParam::Speed => "Retime Speed",
        KeyParam::RetimeFrame => "Retime Frame",
        KeyParam::CenterX => "Center X",
        KeyParam::CenterY => "Center Y",
        KeyParam::ShadowOffset => "Shadow Offset",
        KeyParam::ShadowBlur => "Shadow Blur",
        KeyParam::ShadowOpacity => "Shadow Opacity",
        KeyParam::BackgroundOutlineWidth => "Background Outline Width",
        KeyParam::BackgroundWidth => "Background Width",
        KeyParam::BackgroundHeight => "Background Height",
        KeyParam::BackgroundCornerRadius => "Background Corner Radius",
        KeyParam::BackgroundCenter => "Background Center",
        KeyParam::BackgroundOpacity => "Background Opacity",
        KeyParam::TextSize => "Text Size",
        KeyParam::TextTracking => "Tracking",
        KeyParam::TextLineSpacing => "Line Spacing",
        KeyParam::TextOutlineSize => "Outline Size",
    }
}

pub(super) fn limits(param: KeyParam) -> (f64, f64) {
    match param {
        KeyParam::Volume => (*GAIN.start(), *GAIN.end()),
        KeyParam::Pan => (*PAN.start(), *PAN.end()),
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Anchor => (0.5 - Picture::REACH, 0.5 + Picture::REACH),
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom => Picture::ZOOM,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation => (-Picture::TURNS, Picture::TURNS),
        KeyParam::Pitch | KeyParam::Yaw => (-Picture::LEAN, Picture::LEAN),
        KeyParam::CropLeft | KeyParam::CropRight | KeyParam::CropTop | KeyParam::CropBottom => {
            (0.0, 1.0)
        }
        KeyParam::CropSoftness => (-Picture::SOFT, Picture::SOFT),
        KeyParam::Distortion => (-Picture::DISTORTION, Picture::DISTORTION),
        KeyParam::Opacity => (0.0, 1.0),
        KeyParam::Speed => (*Speed::RANGE.start(), *Speed::RANGE.end()),
        KeyParam::RetimeFrame => (f64::MIN, f64::MAX),
        KeyParam::CenterX | KeyParam::CenterY => (*CENTER.start(), *CENTER.end()),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => (-Picture::REACH, Picture::REACH),
        KeyParam::ShadowBlur => TitleShadow::BLURS,
        KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::BackgroundCornerRadius => (0.0, 1.0),
        KeyParam::BackgroundOutlineWidth => (0.0, f64::from(Title::BOX_MOST_OUTLINE)),
        KeyParam::BackgroundWidth | KeyParam::BackgroundHeight => (0.0, Title::BOX_MOST),
        KeyParam::TextSize => Title::SIZES,
        KeyParam::TextTracking | KeyParam::TextLineSpacing => {
            (-Title::MOST_SPACING, Title::MOST_SPACING)
        }
        KeyParam::TextOutlineSize => (0.0, TextStroke::MOST),
        KeyParam::Effect(_) => (f64::MIN, f64::MAX),
    }
}

pub(super) fn quantize(param: KeyParam, d: f64) -> f64 {
    let places = match param {
        KeyParam::Volume | KeyParam::Pan => 1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity => 2,
        KeyParam::ShadowBlur | KeyParam::BackgroundOutlineWidth => 0,
        _ => 6,
    };
    let k = 10f64.powi(places);
    (d * k).round() / k
}

pub(super) fn least_span(param: KeyParam) -> f64 {
    match param {
        KeyParam::Volume => 6.0,
        KeyParam::Pan => 20.0,
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom => 0.1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness => 10.0,
        KeyParam::Pitch | KeyParam::Yaw | KeyParam::Distortion => 0.1,
        KeyParam::Speed => 0.5,
        KeyParam::RetimeFrame => 10.0,
        KeyParam::TextSize => 0.01,
        KeyParam::TextTracking | KeyParam::TextLineSpacing | KeyParam::TextOutlineSize => 1.0,
        _ => 0.05,
    }
}

pub(super) fn value_affine(param: KeyParam, y: bool, f: &Frame) -> (f64, f64) {
    let ([w, h], [cw, ch]) = (f.frame, f.crop);
    match param {
        KeyParam::Position
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
            if y =>
        {
            (0.5, -h)
        }
        KeyParam::PositionY => (0.5, -h),
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition => (0.5, w),
        KeyParam::Anchor if y => (0.5, -ch),
        KeyParam::Anchor => (0.5, cw),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter if y => (0.0, -h),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => (0.0, w),
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity
        | KeyParam::Speed
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize => (0.0, 100.0),
        KeyParam::CropLeft | KeyParam::CropRight => (0.0, cw),
        KeyParam::CropTop | KeyParam::CropBottom => (0.0, ch),
        KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::CropSoftness
        | KeyParam::Distortion
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::ShadowBlur
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::TextOutlineSize
        | KeyParam::RetimeFrame
        | KeyParam::Effect(_) => (0.0, 1.0),
    }
}

pub(super) fn shown_value(param: KeyParam, v: f64, y: bool, f: &Frame) -> f64 {
    let (off, scale) = value_affine(param, y, f);
    (v - off) * scale + 0.0
}

pub(super) fn stored_value(param: KeyParam, v: f64, y: bool, f: &Frame) -> f64 {
    let (off, scale) = value_affine(param, y, f);
    v / scale + off + 0.0
}

pub(super) fn unit(param: KeyParam) -> &'static str {
    match param {
        KeyParam::Volume => " dB",
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity
        | KeyParam::Speed
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize => "%",
        KeyParam::Rotation | KeyParam::UpperRotation | KeyParam::LowerRotation => "°",
        _ => "",
    }
}

pub(super) fn places(param: KeyParam) -> usize {
    match param {
        KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity => 1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness
        | KeyParam::Speed
        | KeyParam::TextSize => 2,
        KeyParam::TextTracking | KeyParam::TextLineSpacing | KeyParam::TextOutlineSize => 1,
        KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::Distortion
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::Effect(_) => 3,
        _ => 0,
    }
}

pub(super) fn value_text(param: KeyParam, v: f64, f: &Frame) -> String {
    let n = places(param);
    format!("{:.n$}{}", shown_value(param, v, false, f), unit(param))
}

pub(super) fn tick_step(ppf: f32, fps: f64) -> i64 {
    let need = f64::from(TICK_GAP / ppf.max(1e-3));
    let fps = fps.max(1.0);
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .chain(
            [1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0, 3600.0]
                .into_iter()
                .map(|s| (s * fps).round()),
        )
        .find(|&s| s >= need)
        .unwrap_or(3600.0 * fps) as i64
}

pub(super) fn tick_step_frames(ppf: f32) -> i64 {
    let need = f64::from(TICK_GAP / ppf.max(1e-3));
    let mut base = 1.0;
    loop {
        for m in [1.0, 2.0, 5.0] {
            let s = base * m;
            if s >= need {
                return s as i64;
            }
        }
        base *= 10.0;
        if base >= 1e9 {
            return 1_000_000_000;
        }
    }
}

pub(super) fn tick_step_for(ppf: f32, fps: f64, unit: TimeRulerUnit) -> i64 {
    match unit {
        TimeRulerUnit::Seconds => tick_step(ppf, fps),
        TimeRulerUnit::Frames => tick_step_frames(ppf),
    }
}

pub(super) fn ruler_label(p: &Project, t: i64, unit: TimeRulerUnit) -> String {
    match unit {
        TimeRulerUnit::Seconds => p.timecode(t),
        TimeRulerUnit::Frames => t.to_string(),
    }
}

pub(super) fn holder_ref(id: KeyHolder) -> HolderRef {
    match id {
        KeyHolder::Clip(id) => HolderRef::Clip(ClipRef::Id(id)),
        KeyHolder::Cue(id) => HolderRef::Cue(CueRef::Id(id)),
    }
}

pub(super) fn zoom_link_request(clip: &Holder, play: i64, on: bool) -> Option<Request> {
    let KeyHolder::Clip(id) = clip.id else {
        return None;
    };
    let picture = clip.picture().cloned().unwrap_or_default();
    let [zx, zy] = picture.sampled(clip.content_at(play) as f64).scale();
    Some(Request::Picture(PictureCommand::PictureSet {
        clips: OneOrMany::One(ClipRef::Id(id)),
        at: Some(TimeSpec::Frames(play)),
        change: Box::new(PictureChange {
            zoom_link: Some(on),
            zoom: (on && zx != zy).then(|| OneOrMany::Many(vec![zx, zx])),
            ..PictureChange::default()
        }),
    }))
}

pub(super) fn dedup_params(params: Vec<KeyParam>) -> Vec<KeyParam> {
    let mut out = Vec::new();
    for p in params {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

pub(super) fn active_tray_clip<'a>(
    order: &'a Picked<KeyHolder>,
    current: Option<&'a KeyHolder>,
) -> impl Iterator<Item = &'a KeyHolder> {
    current
        .filter(|id| order.contains(id))
        .into_iter()
        .chain(order.iter())
}

pub(super) fn paired(param: KeyParam) -> bool {
    match param {
        KeyParam::Effect(q) => q.value.pair(),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => true,
        _ => matches!(
            param,
            KeyParam::Position
                | KeyParam::TextPosition
                | KeyParam::UpperPosition
                | KeyParam::LowerPosition
                | KeyParam::Zoom
                | KeyParam::TextZoom
                | KeyParam::UpperZoom
                | KeyParam::LowerZoom
                | KeyParam::Anchor
        ),
    }
}

pub(super) fn linear(param: KeyParam) -> bool {
    matches!(
        param,
        KeyParam::Anchor
            | KeyParam::TextPosition
            | KeyParam::UpperPosition
            | KeyParam::LowerPosition
    )
}

pub(super) fn limits_of(clip: &Holder, param: KeyParam, axis: Axis) -> (f64, f64) {
    match param {
        KeyParam::TextZoom | KeyParam::UpperZoom | KeyParam::LowerZoom => (0.25, 4.0),
        KeyParam::TextPosition | KeyParam::UpperPosition | KeyParam::LowerPosition
            if axis == Axis::Y =>
        {
            Title::DOWN
        }
        KeyParam::TextPosition | KeyParam::UpperPosition | KeyParam::LowerPosition => Title::ACROSS,
        KeyParam::Effect(q) => clip
            .picture()
            .and_then(|p| p.effects.get(q.effect))
            .and_then(|e| e.range_of(q.value))
            .unwrap_or_else(|| limits(param)),
        _ => param
            .style_value()
            .and_then(|v| clip.title()?.range_of(v))
            .unwrap_or_else(|| limits(param)),
    }
}

pub(super) fn nudge_step(param: KeyParam, sign: f64, y: bool) -> f64 {
    let step = match param {
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::CropSoftness => 0.2,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation => 0.02,
        KeyParam::Opacity => 0.002,
        KeyParam::Speed | KeyParam::ShadowOpacity | KeyParam::BackgroundOpacity => 0.01,
        KeyParam::ShadowBlur
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::RetimeFrame => 1.0,
        KeyParam::TextOutlineSize => 0.1,
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Anchor
        | KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::Distortion
        | KeyParam::CropLeft
        | KeyParam::CropRight
        | KeyParam::CropTop
        | KeyParam::CropBottom
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::ShadowOffset
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::BackgroundCenter
        | KeyParam::TextSize
        | KeyParam::Effect(_) => 0.001,
    };
    let down = matches!(
        param,
        KeyParam::Position
            | KeyParam::TextPosition
            | KeyParam::UpperPosition
            | KeyParam::LowerPosition
            | KeyParam::Anchor
            | KeyParam::ShadowOffset
            | KeyParam::BackgroundCenter
    ) && y
        || param == KeyParam::PositionY;
    if down { -step * sign } else { step * sign }
}

pub(super) fn choose(selected: &[Mark], hit: Mark, toggle: bool) -> Vec<Mark> {
    if !toggle {
        return vec![hit];
    }
    let mut out = selected.to_vec();
    match out.iter().position(|m| *m == hit) {
        Some(i) => {
            out.remove(i);
        }
        None => out.push(hit),
    }
    out
}

pub(super) fn dragged(selected: &[Mark], hit: Mark) -> Vec<Mark> {
    if selected.contains(&hit) {
        selected
            .iter()
            .copied()
            .filter(|m| m.param == hit.param)
            .collect()
    } else {
        vec![hit]
    }
}

pub(super) fn frames_moved(dx: f32, ppf: f32) -> i64 {
    if ppf <= f32::EPSILON {
        0
    } else {
        (f64::from(dx) / f64::from(ppf)).round() as i64
    }
}

pub(super) fn fits(keys: &[Keyframe], moving: &[i64], dt: i64) -> bool {
    let shifted = |f: i64| f + dt;
    let still: Vec<i64> = keys
        .iter()
        .map(|k| k.frame)
        .filter(|f| !moving.contains(f))
        .collect();
    let mut new: Vec<i64> = moving.iter().copied().map(shifted).collect();
    let ordered = moving.iter().zip(&new).all(|(&f, &n)| {
        let lo = still.iter().copied().filter(|&s| s < f).max();
        let hi = still.iter().copied().filter(|&s| s > f).min();
        lo.is_none_or(|l| l < n) && hi.is_none_or(|h| n < h)
    });
    new.sort_unstable();
    ordered && new.windows(2).all(|w| w[0] < w[1])
}

pub(super) fn marks_fit(lanes: &[Lane], marks: &[Mark], dt: i64) -> bool {
    unique_params(marks).into_iter().all(|param| {
        let Some(lane) = lanes.iter().find(|l| l.param == param) else {
            return false;
        };
        let moving: Vec<i64> = marks
            .iter()
            .filter(|m| m.param == param)
            .map(|m| m.frame)
            .collect();
        fits(&lane.keys, &moving, dt)
    })
}

pub(super) fn fitted(lanes: &[Lane], marks: &[Mark], by: i64) -> i64 {
    if by == 0 || marks_fit(lanes, marks, by) {
        return by;
    }
    let sign = by.signum();
    let (mut lo, mut hi) = (0, by.abs());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if marks_fit(lanes, marks, mid * sign) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo * sign
}

pub(super) fn handle_of(
    frame: i64,
    value: f64,
    neighbor: i64,
    out: bool,
    source: f64,
    curve: f64,
) -> Handle {
    let len = (neighbor - frame).abs() as f64;
    let raw = source - frame as f64;
    let frames = if out {
        raw.clamp(0.0, len)
    } else {
        raw.clamp(-len, 0.0)
    };
    Handle {
        frames: (frames * 100.0).round() / 100.0,
        value: ((curve - value) * 1e6).round() / 1e6,
    }
}

pub(super) fn group_at(items: &[(KeyParam, i64, i64)], at: i64) -> Vec<Mark> {
    items
        .iter()
        .filter(|(_, _, t)| *t == at)
        .map(|(param, frame, _)| Mark {
            param: *param,
            frame: *frame,
        })
        .collect()
}

pub(super) fn canonical_param(param: KeyParam) -> KeyParam {
    if param.is_speed() {
        KeyParam::Speed
    } else {
        param
    }
}

pub(super) fn dedup_speed_params(params: impl IntoIterator<Item = KeyParam>) -> Vec<KeyParam> {
    let mut out = Vec::new();
    for param in params {
        let param = canonical_param(param);
        if !out.contains(&param) {
            out.push(param);
        }
    }
    out
}

pub(super) fn mark_groups(marks: &[Mark]) -> Vec<(KeyParam, Vec<i64>)> {
    let mut out: Vec<(KeyParam, Vec<i64>)> = Vec::new();
    for m in marks {
        let param = canonical_param(m.param);
        match out.iter_mut().find(|(p, _)| *p == param) {
            Some((_, frames)) => {
                if !frames.contains(&m.frame) {
                    frames.push(m.frame);
                }
            }
            None => out.push((param, vec![m.frame])),
        }
    }
    out
}

pub(super) fn unique_params(marks: &[Mark]) -> Vec<KeyParam> {
    let mut out = Vec::new();
    for m in marks {
        if !out.contains(&m.param) {
            out.push(m.param);
        }
    }
    out
}

pub(super) fn frames_of(marks: &[Mark], param: KeyParam) -> Vec<i64> {
    marks
        .iter()
        .filter(|m| m.param == param)
        .map(|m| m.frame)
        .collect()
}

pub(super) fn by_value(param: KeyParam, axis: Axis, d: f64) -> KeyValue {
    match param {
        KeyParam::Position
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Zoom
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Anchor => match axis {
            Axis::Y => KeyValue::Pair([0.0, d]),
            _ => KeyValue::Pair([d, 0.0]),
        },
        _ => KeyValue::Scalar(d),
    }
}

pub(super) fn by_request(id: &KeyHolder, param: KeyParam, frames: &[i64], by: KeyValue) -> Request {
    let mut cmd = KeyframesSet::new(KeyframesPick {
        clips: OneOrMany::One(holder_ref(*id)),
        param,
        frames: Some(OneOrMany::Many(frames.to_vec())),
        at: None,
    });
    cmd.by = Some(by);
    Request::Picture(PictureCommand::KeyframesSet(cmd))
}

pub(super) fn move_request(id: &KeyHolder, param: KeyParam, frames: &[i64], by: i64) -> Request {
    Request::Picture(PictureCommand::KeyframesMove {
        target: KeyframesPick {
            clips: OneOrMany::One(holder_ref(*id)),
            param,
            frames: Some(OneOrMany::Many(frames.to_vec())),
            at: None,
        },
        by: Some(by),
        to: None,
    })
}

pub(super) fn ease_request(id: &KeyHolder, param: KeyParam, frames: &[i64], ease: Ease) -> Request {
    let mut cmd = KeyframesSet::new(KeyframesPick {
        clips: OneOrMany::One(holder_ref(*id)),
        param,
        frames: Some(OneOrMany::Many(frames.to_vec())),
        at: None,
    });
    cmd.ease = Some(ease);
    Request::Picture(PictureCommand::KeyframesSet(cmd))
}

pub(super) fn takes_ease(clip: &Holder, lane: &Lane, i: usize, ease: Ease) -> bool {
    !fixed(lane.param) || key_eases(clip, lane, i).1.contains(&ease)
}

pub(super) fn eased_keys<'a>(lanes: &'a [Lane], marks: &[Mark]) -> Vec<(&'a Lane, usize)> {
    marks
        .iter()
        .filter(|m| !linear(m.param))
        .filter_map(|m| {
            let lane = lanes.iter().find(|l| l.param == m.param)?;
            Some((lane, lane.keys.iter().position(|k| k.frame == m.frame)?))
        })
        .collect()
}

pub(super) fn marks_eases(
    clip: &Holder,
    lanes: &[Lane],
    marks: &[Mark],
) -> (Option<Ease>, Vec<Ease>) {
    let keys = eased_keys(lanes, marks);
    if let [(lane, i)] = keys[..] {
        return key_eases(clip, lane, i);
    }
    let mut nows = keys.iter().map(|(lane, i)| key_eases(clip, lane, *i).0);
    let first = nows.next().flatten();
    let now = first.filter(|_| nows.all(|e| e == first));
    let options = Ease::ALL
        .into_iter()
        .filter(|&e| keys.iter().any(|(lane, i)| takes_ease(clip, lane, *i, e)))
        .collect();
    (now, options)
}

pub(super) fn shaped_picks(marks: &[Mark]) -> Vec<KeyPicks> {
    unique_params(marks)
        .into_iter()
        .filter(|&param| takes_shape(param))
        .map(|param| KeyPicks {
            param,
            frames: Some(OneOrMany::Many(frames_of(marks, param))),
        })
        .collect()
}

pub(super) fn shaped_lanes<'a>(lanes: &'a [Lane], marks: &[Mark]) -> Vec<(&'a Lane, Vec<i64>)> {
    unique_params(marks)
        .into_iter()
        .filter(|&param| takes_shape(param))
        .filter_map(|param| {
            let lane = lanes.iter().find(|l| l.param == param)?;
            Some((lane, frames_of(marks, param)))
        })
        .collect()
}

pub(super) fn picked_steps(lanes: &[Lane], marks: &[Mark]) -> Vec<Option<KeyStep>> {
    shaped_lanes(lanes, marks)
        .into_iter()
        .flat_map(|(lane, frames)| {
            lane.keys
                .windows(2)
                .filter(|w| frames.contains(&w[0].frame) && frames.contains(&w[1].frame))
                .map(|w| w[0].step)
                .collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn picked_loop(lanes: &[Lane], marks: &[Mark]) -> Option<LoopType> {
    let mut kinds = shaped_lanes(lanes, marks)
        .into_iter()
        .filter_map(|(lane, frames)| {
            let first = lane.keys.iter().find(|k| frames.contains(&k.frame))?;
            Some(match first.repeat {
                Some(KeyRepeat::Loop) => LoopType::Loop,
                Some(KeyRepeat::PingPong) => LoopType::PingPong,
                Some(KeyRepeat::Relative) => LoopType::Relative,
                _ => LoopType::None,
            })
        });
    let first = kinds.next()?;
    kinds.all(|k| k == first).then_some(first)
}

pub(super) fn ease_parts(
    clip: &Holder,
    lanes: &[Lane],
    marks: &[Mark],
    ease: Ease,
) -> Vec<Request> {
    let keys = eased_keys(lanes, marks);
    let mut out: Vec<(KeyParam, Vec<i64>)> = Vec::new();
    for (lane, i) in keys {
        if !takes_ease(clip, lane, i, ease) {
            continue;
        }
        let param = canonical_param(lane.param);
        let frame = lane.keys[i].frame;
        match out.iter_mut().find(|(p, _)| *p == param) {
            Some((_, frames)) => {
                if !frames.contains(&frame) {
                    frames.push(frame);
                }
            }
            None => out.push((param, vec![frame])),
        }
    }
    out.into_iter()
        .map(|(param, frames)| ease_request(&clip.id, param, &frames, ease))
        .collect()
}

pub(super) fn locked(now: Option<Lock>, shift: bool, moved: Vec2) -> Option<Lock> {
    if !shift {
        return None;
    }
    now.or(
        (moved != Vec2::ZERO).then_some(if moved.x.abs() >= moved.y.abs() {
            Lock::Time
        } else {
            Lock::Value
        }),
    )
}

pub(super) fn snapped(
    clip: &Holder,
    marks: &[Mark],
    by: i64,
    play: i64,
    ppf: f32,
) -> Option<(i64, i64)> {
    let reach = f64::from(SNAP_PX / ppf.max(1e-3));
    marks
        .iter()
        .map(|m| (play as f64 - clip.key_time(m.frame)).round() as i64)
        .filter(|wanted| ((wanted - by).abs() as f64) <= reach)
        .min_by_key(|wanted| (wanted - by).abs())
        .map(|wanted| (wanted, play))
}

pub(super) fn handle_request(id: &KeyHolder, mark: Mark, out: bool, handle: Handle) -> Request {
    let mut cmd = KeyframesSet::new(KeyframesPick {
        clips: OneOrMany::One(holder_ref(*id)),
        param: mark.param,
        frames: Some(OneOrMany::One(mark.frame)),
        at: None,
    });
    match out {
        true => cmd.out_handle = Some(Some(handle)),
        false => cmd.in_handle = Some(Some(handle)),
    }
    Request::Picture(PictureCommand::KeyframesSet(cmd))
}

pub(super) fn d_value(span: f64, height: f32, dy: f32) -> f64 {
    if height <= 1.0 {
        0.0
    } else {
        -f64::from(dy) / f64::from(height) * span
    }
}

pub(super) fn clamped_delta(
    clip: &Holder,
    lane: &Lane,
    marks: &[Mark],
    axis: Axis,
    raw: f64,
) -> f64 {
    if axis == Axis::None {
        return 0.0;
    }
    let (lo, hi) = limits_of(clip, lane.param, axis);
    let mut d = raw;
    for m in marks.iter().filter(|m| m.param == lane.param) {
        let Some(i) = lane.keys.iter().position(|k| k.frame == m.frame) else {
            continue;
        };
        let start = match axis {
            Axis::Y => lane.extra.get(i).copied().unwrap_or(0.0),
            _ => lane.keys[i].value,
        };
        d = d.clamp(lo - start, hi - start);
    }
    let d = quantize(lane.param, d);
    let mut out = d;
    for m in marks.iter().filter(|m| m.param == lane.param) {
        let Some(i) = lane.keys.iter().position(|k| k.frame == m.frame) else {
            continue;
        };
        let start = match axis {
            Axis::Y => lane.extra.get(i).copied().unwrap_or(0.0),
            _ => lane.keys[i].value,
        };
        out = out.clamp(lo - start, hi - start);
    }
    if out.abs() < 1e-9 { 0.0 } else { out }
}

pub(super) fn moved_handle(
    clip: &Holder,
    fix: HandleFix,
    dx: f32,
    dy: f32,
    ppf: f32,
    span: f64,
    height: f32,
) -> Handle {
    let origin_t = clip.time_of(fix.mark.frame as f64 + fix.frames);
    let new_t = origin_t + f64::from(dx) / f64::from(ppf.max(0.001));
    let source = clip.key_at(new_t);
    let curve = fix.key_value + fix.value + d_value(span, height, dy);
    handle_of(
        fix.mark.frame,
        fix.key_value,
        fix.neighbor,
        fix.out,
        source,
        curve,
    )
}

pub(super) fn retarget(marks: &mut [Mark], moved: &[Mark], dt: i64) {
    if dt == 0 {
        return;
    }
    for m in marks {
        if moved.contains(m) {
            m.frame += dt;
        }
    }
}

impl TimeMap {
    pub(super) fn of(lo: f64, hi: f64, rect: Rect) -> Self {
        Self {
            lo,
            hi: hi.max(lo + 1.0),
            left: rect.left(),
            width: rect.width().max(1.0),
        }
    }

    pub(super) fn x(&self, t: f64) -> f32 {
        let u = ((t - self.lo) / (self.hi - self.lo)) as f32;
        self.left + u * self.width
    }

    pub(super) fn time(&self, x: f32) -> f64 {
        self.lo + f64::from((x - self.left) / self.width) * (self.hi - self.lo)
    }

    pub(super) fn ppf(&self) -> f32 {
        self.width / (self.hi - self.lo) as f32
    }
}

impl ValueMap {
    pub(super) fn of(lo: f64, hi: f64, least: f64, rect: Rect) -> Self {
        let mid = (lo + hi) / 2.0;
        let half = ((hi - lo).max(least) / 2.0) * 1.15;
        let (lo, hi) = (mid - half, mid + half);
        Self {
            lo,
            hi,
            top: rect.top(),
            height: rect.height().max(1.0),
        }
    }

    pub(super) fn y(&self, v: f64) -> f32 {
        let u = ((self.hi - v) / (self.hi - self.lo)) as f32;
        self.top + u.clamp(0.0, 1.0) * self.height
    }

    pub(super) fn span(&self) -> f64 {
        self.hi - self.lo
    }

    pub(super) fn value(&self, y: f32) -> f64 {
        self.hi - f64::from((y - self.top) / self.height) * self.span()
    }
}
