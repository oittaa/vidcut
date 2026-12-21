use crate::bridge::{Picked, PlayerId};
use crate::controls::number::Number;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::SpeedDialog;
use crate::panels::timeline::tools::landing;
use crate::panels::viewer::placing::picture_change;
use eframe::egui;
use eframe::egui::vec2;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EffectChange, GeneratorSettings, HolderRef, KeyframesAdd,
    KeyframesPick, KeyframesSet, OneOrMany, PictureChange, PictureCommand, Request, SpeedSet,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::generators::Axis;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Clip, ClipId, ClipRetime, Ease, Effect, EffectValue, KeyParam, Picture, PictureTool, Project,
    Retime, Speed, Timed, TrackKind, cleared,
};
use vidcut_project::model::{CueId, SheetId};
use vidcut_project::time::TimeSpec;

use super::controls::{
    Act, Chosen, Gained, Held, Landing, Lists, Look, Paced, Retimed, Sound, Tab, drag,
    effect_marks, frames, group_values, key_clips, key_times, link_button, merged_picture,
    next_key, param_key, picture_key, rate, shape, speed_mark, uses, value_times,
};
use super::effects::{section_speed, shuffled, speed_keys, tab_has};
use super::fields::{
    Direction, FIELD_WIDTH, Field, Key, SAME, Shape, TOOL_FIELD_WIDTH, effect_change,
    effect_key_times, effect_put, knob_picture,
};
use vidcut_project::lookup;
use vidcut_project::lookup::picture::has_picture;

pub(super) fn paced_clip<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    id: ClipId,
) -> Option<Timed<&'a Clip>> {
    p.clip(sheet_id, id)
        .filter(|c| crate::panels::keyframe_editor::takes_speed(Some(p), c))
}

impl Workspace {
    pub(super) fn inspector_clip_ids(&self, sheet_id: &SheetId) -> Picked<ClipId> {
        if let Some(id) = self.inspector.pinned
            && self
                .project()
                .is_some_and(|p| p.clip(sheet_id, id).is_some())
        {
            return vec![id].into();
        }
        self.snap.selection.clips.clone()
    }

    pub(super) fn inspector_selection(
        &self,
        sheet_id: &SheetId,
    ) -> (Picked<ClipId>, Picked<CueId>) {
        if let Some(id) = self.inspector.pinned
            && self
                .project()
                .is_some_and(|p| p.clip(sheet_id, id).is_some())
        {
            return (vec![id].into(), Picked::default());
        }
        (
            self.snap.selection.clips.clone(),
            self.snap.selection.cues.clone(),
        )
    }

    pub(super) fn chosen(&self, sheet_id: &SheetId) -> Vec<Chosen> {
        self.chosen_of(sheet_id, &self.inspector_clip_ids(sheet_id))
    }

    pub(super) fn chosen_of(&self, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<Chosen> {
        self.first_chosen(sheet_id, ids, usize::MAX)
    }

    fn first_chosen(&self, sheet_id: &SheetId, ids: &[ClipId], most: usize) -> Vec<Chosen> {
        let Some(p) = self.project_shared() else {
            return Vec::new();
        };
        let wanted = self.picture_wanted(sheet_id);
        ids.iter()
            .filter_map(|&id| {
                let (ti, ci) = p.find_clip(sheet_id, id)?;
                let c = p.tracks(sheet_id).at(ti).clips.at(ci);
                (p.tracks(sheet_id).at(ti).kind == TrackKind::Video && has_picture(&c)).then(|| {
                    let stored = c.picture.as_deref().cloned().unwrap_or_default();
                    let shown = wanted
                        .iter()
                        .find(|(w, _)| *w == c.id)
                        .map_or_else(|| stored.clone(), |(_, x)| x.clone());
                    Chosen {
                        id: c.id,
                        stored,
                        shown,
                        shape: shape(&p, &c),
                        frame: c.content_at(self.snap.timeline.position),
                        effect_keys: effect_marks(c, self.snap.timeline.position),
                    }
                })
            })
            .take(most)
            .collect()
    }

    pub(super) fn inspector_landed(&self, sheet_id: &SheetId) -> Vec<(ClipId, Picture)> {
        let (Some(l), Some(p)) = (&self.inspector.landing, self.project()) else {
            return Vec::new();
        };
        l.pictures
            .iter()
            .filter_map(|(id, from, to)| {
                let stored = p.clip(sheet_id, *id)?.picture.clone().unwrap_or_default();
                landing(to, l.since.elapsed(), from, &stored).map(|t| (*id, t.clone()))
            })
            .collect()
    }

    pub(super) fn sounds(&self, sheet_id: &SheetId) -> Vec<Sound> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        self.sounds_among(
            sheet_id,
            &lookup::linked::sounds(p, sheet_id, &self.inspector_clip_ids(sheet_id)),
        )
    }

    fn sounds_among(&self, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<Sound> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let gained = self.inspector.gained.as_ref();
        let at = self.snap.timeline.position as f64;
        ids.iter()
            .filter_map(|&id| {
                let c = p.clip(sheet_id, id)?;
                let a = c.audio.as_ref()?;
                let stored = c.gain_at(at)?;
                let gain = gained
                    .and_then(|g| {
                        let (_, from) = g.from.iter().find(|(f, _)| *f == id)?;
                        landing(g.to, g.since.elapsed(), *from, stored)
                    })
                    .unwrap_or(stored);
                Some(Sound {
                    id: c.id,
                    stored,
                    gain,
                    muted: a.muted,
                    keyed: a.is_keyed(),
                    pan: c.pan_at(at).unwrap_or(a.pan),
                    pan_on: a.pan_on,
                    pan_keyed: a.is_pan_keyed(),
                })
            })
            .collect()
    }

    pub(super) fn paced(&self, sheet_id: &SheetId) -> Vec<Paced> {
        self.paced_of(sheet_id, &self.inspector_clip_ids(sheet_id))
    }

    pub(super) fn paced_of(&self, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<Paced> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let retimed = self.inspector.retimed.as_ref();
        let position = self.snap.timeline.position;
        ids.iter()
            .filter_map(|&id| {
                let c = paced_clip(p, sheet_id, id)?;
                let at = position.clamp(c.start, c.end() - 1);
                let stored = (c.speed_at(at), c.duration);
                let shown = retimed
                    .and_then(|r| {
                        let (_, from, to) = r.clips.iter().find(|(f, _, _)| *f == id)?;
                        landing(*to, r.since.elapsed(), *from, stored)
                    })
                    .unwrap_or(stored);
                Some(Paced {
                    id: c.id,
                    stored,
                    shown,
                    rate: rate(p, &c),
                    retime: c.retime,
                    project: p.clip_media(&c).map_or(Retime::Nearest, |m| {
                        vidcut_project::pace::retime_at(
                            ClipRetime::Project,
                            c.speed_at(at),
                            m,
                            &p.settings,
                        )
                    }),
                    at,
                    ramped: c.speed.as_ref().is_some_and(|s| s.sections.len() > 1),
                })
            })
            .collect()
    }

    pub(super) fn ripple(&self) -> bool {
        self.inspector.ripple.unwrap_or_else(|| {
            self.desk.page != vidcut_commands::Page::Edit
                && self.project().is_some_and(|p| p.settings.ripple_on)
        })
    }

    pub(super) fn send_speeds(
        &mut self,
        sheet_id: &SheetId,
        (paced, whole): (&[Paced], bool),
        length: Option<i64>,
        change: impl Fn(&mut SpeedDialog, &Paced),
    ) {
        let ripple = self.ripple();
        let across = self.desk.page == vidcut_commands::Page::Edit;
        let mut groups: Vec<(SpeedDialog, Vec<ClipId>)> = Vec::new();
        let mut sections = Vec::new();
        let mut clips = Vec::new();
        for c in paced {
            let mut d = SpeedDialog::of(c.shown.0, ripple);
            change(&mut d, c);
            let to = d.speed();
            let section = c.ramped && !whole;
            if (to - c.shown.0).abs() < SAME && (section || !c.ramped) {
                continue;
            }
            let (from, frames) = c.shown;
            let length = length.unwrap_or(if ripple && to != 0.0 && from != 0.0 && !c.ramped {
                ((frames as f64 * from.abs() / to.abs()) + vidcut_project::pace::TIME_EPS)
                    .floor()
                    .max(1.0) as i64
            } else {
                frames
            });
            if section {
                let Some(command) = section_speed(c, to, ripple, across) else {
                    continue;
                };
                sections.push(command);
            } else {
                match groups.iter_mut().find(|(g, _)| g.speed() == to) {
                    Some((_, ids)) => ids.push(c.id),
                    None => groups.push((d, vec![c.id])),
                }
            }
            clips.push((c.id, c.stored, (to, length)));
        }
        let mut commands: Vec<vidcut_commands::Request> = groups
            .iter()
            .map(|(d, ids)| {
                vidcut_commands::Request::Edit(vidcut_commands::EditCommand::EditChangeSpeed(
                    d.params(ids, across),
                ))
            })
            .chain(sections)
            .collect();
        match commands.len() {
            0 => return,
            1 => self.send_asking_request(sheet_id, commands.remove(0)),
            _ => self.send_asking_request(
                sheet_id,
                vidcut_commands::Request::Project(vidcut_commands::ProjectCommand::Apply {
                    commands,
                    label: None,
                }),
            ),
        }
        self.inspector.retimed = Some(Retimed {
            since: Instant::now(),
            clips,
        });
    }

    pub(super) fn ease_sections(&mut self, paced: &[Paced], ease: Ease) {
        let commands: Vec<Request> = paced
            .iter()
            .filter(|c| c.ramped)
            .map(|c| {
                Request::Edit(EditCommand::SpeedEase {
                    clips: OneOrMany::One(ClipRef::Id(c.id)),
                    at: Some(TimeSpec::Frames(c.at)),
                    ease,
                })
            })
            .collect();
        self.send_requests(commands, None);
    }

    pub(super) fn send_freeze(&mut self, paced: &[Paced], speed: f64) {
        let clips = OneOrMany::Many(paced.iter().map(|c| ClipRef::Id(c.id)).collect());
        let at = self.snap.timeline.position;
        let ripple = self.ripple();
        let across = self.desk.page == vidcut_commands::Page::Edit;
        let mut cmd = SpeedSet::new(clips, speed);
        cmd.at = Some(TimeSpec::Frames(at));
        cmd.ripple = Some(ripple);
        cmd.across = across;
        self.send_request(Request::Edit(EditCommand::SpeedSet(cmd)));
    }

    pub(crate) fn transform_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
    ) {
        let ids: Vec<ClipId> = clip.into_iter().collect();
        let chosen = self.chosen_of(sheet_id, &ids);
        let first = chosen.first();
        let found = first.is_some();
        if !found {
            self.inspector.leave_transform_tools();
        }
        let fallback_pic = Picture::default();
        let fallback_shape = {
            let frame = self.project().map_or([1920.0, 1080.0], |p| {
                [f64::from(p.width().max(1)), f64::from(p.height().max(1))]
            });
            Shape {
                frame,
                mapped: frame,
                crop: frame,
            }
        };
        let (pic, sh, frame) = match first {
            Some(c) => (&c.shown, &c.shape, Some(c.frame)),
            None => (&fallback_pic, &fallback_shape, None),
        };
        let linked = pic.zoom_link != Some(false);
        let zoom = match linked {
            true => [Field::Zoom, Field::LinkedZoomY],
            false => [Field::ZoomX, Field::ZoomY],
        };
        let look = Look {
            width: Some(TOOL_FIELD_WIDTH),
            ..Look::default()
        };
        let mut acts = Vec::new();
        ui.push_id("tools-transform", |ui| {
            ui.add_enabled_ui(found, |ui| {
                let box_of = |ui: &mut egui::Ui, f: Field, acts: &mut Vec<Act>| {
                    let shown = f.read(pic, sh, frame);
                    let range = f.range(sh);
                    drag(
                        sheet_id,
                        ui,
                        Key::Picture(f),
                        &self.inspector,
                        (shown, range),
                        &look,
                        acts,
                    );
                };
                ui.label("Zoom");
                box_of(ui, zoom[0], &mut acts);
                link_button(ui, linked, &mut acts);
                box_of(ui, zoom[1], &mut acts);
                ui.label("Position");
                box_of(ui, Field::X, &mut acts);
                box_of(ui, Field::Y, &mut acts);
                ui.label("Rotation");
                box_of(ui, Field::Rotation, &mut acts);
                ui.label("Pitch");
                box_of(ui, Field::Pitch, &mut acts);
                ui.label("Yaw");
                box_of(ui, Field::Yaw, &mut acts);
            });
        });
        if found {
            for act in acts {
                self.end_picture_wheel(sheet_id);
                self.inspect_from(sheet_id, act, (&chosen, &[], &[]), true);
            }
        }
    }

    pub(crate) fn speed_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
    ) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids: Vec<ClipId> = clip.into_iter().collect();
        let paced = self.paced_of(sheet_id, &ids);
        let at = self.snap.timeline.position;
        let first = paced.first();
        let found = first.is_some();
        let (speed, length) = first.map_or((1.0, 0), |c| c.shown);
        let ramped = first.is_some_and(|c| c.ramped);
        let c = first.and_then(|c| p.clip(sheet_id, c.id));
        let mut acts = Vec::new();
        let why = c.map_or(Some(""), |c| {
            crate::panels::keyframe_editor::add_speed_key_why(&[c], at)
        });
        let add = ui.add_enabled(why.is_none(), egui::Button::new("Add Speed Point"));
        let add = match why.filter(|w| !w.is_empty()) {
            Some(w) => add.on_disabled_hover_text(w),
            None => add,
        };
        if add.clicked()
            && let Some(c) = c
        {
            let mut cmd = KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
            cmd.param = KeyParam::Speed;
            cmd.at = Some(TimeSpec::Frames(at));
            self.send_request(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
        }
        if let Some(c) = c {
            let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
            let inside = c.start < at && at < c.end();
            acts.extend(speed_keys(ui, (speed_mark(c, &keys, at), inside)));
        }
        ui.label("Speed");
        let most = *SpeedDialog::PERCENT.end() / 100.0;
        let least = match ramped {
            true => *SpeedDialog::PERCENT.start() / 100.0,
            false => -most,
        };
        let key = ui.scope_id().with("speed-tool-factor");
        let mut factor = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(speed);
        let moving = found && !(ramped && speed <= 0.0);
        let r = ui.add_enabled(
            moving,
            Number::new(&mut factor)
                .update_while_editing(false)
                .range(least..=most)
                .speed(0.01)
                .min_decimals(2)
                .max_decimals(4)
                .suffix("x"),
        );
        let r = match ramped && speed <= 0.0 {
            true => r.on_disabled_hover_text("Only a forward section takes a speed"),
            false => r,
        };
        let dragged = r.dragged();
        ui.data_mut(|d| {
            if dragged {
                d.insert_temp(key, factor);
            } else {
                d.remove::<f64>(key);
            }
        });
        if (r.drag_stopped() || (r.changed() && !r.dragged())) && factor != speed {
            self.send_factor(sheet_id, &paced, factor);
        }
        ui.label("Duration");
        let span = length as f64 * speed.abs();
        let (fast, slow) = (most, *SpeedDialog::PERCENT.start() / 100.0);
        let lengths = (span / fast).ceil().max(1.0)..=(span / slow).floor().max(1.0);
        let ripple = self.ripple();
        let off = !found || speed == 0.0 || !ripple || ramped;
        let why = if ramped {
            Some("Off on a clip with speed keyframes")
        } else {
            (found && speed != 0.0 && !ripple).then_some("Needs Ripple Timeline")
        };
        let key = ui.scope_id().with("speed-tool-length");
        let mut to = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(length as f64);
        let (now, dropped) = (p.length_timecode(length), self.dropped());
        let r = ui.add_enabled(
            !off,
            Number::new(&mut to)
                .update_while_editing(false)
                .range(lengths)
                .speed(Key::Length.speed())
                .custom_formatter(|n, _| p.length_timecode(n.round() as i64))
                .custom_parser(|t| frames(&p, sheet_id, t, &now, dropped))
                .min_size(vec2(FIELD_WIDTH, ui.spacing().interact_size.y)),
        );
        let r = match why {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        let dragged = r.dragged();
        ui.data_mut(|d| {
            if dragged {
                d.insert_temp(key, to);
            } else {
                d.remove::<f64>(key);
            }
        });
        let done = r.drag_stopped() || (r.changed() && !r.dragged());
        let length_to = (done && to.round() as i64 != length).then_some(to);
        let set = speed != 1.0 || ramped;
        if ui
            .add_enabled(found && set, egui::Button::new("Reset"))
            .clicked()
        {
            acts.push(Act::FullSpeed);
        }
        if let Some(to) = length_to {
            self.put(sheet_id, Key::Length, to, (&[], &[], &paced));
        }
        for act in acts {
            self.inspect(sheet_id, act, (&[], &[], &paced));
        }
    }

    pub(super) fn send_factor(&mut self, sheet_id: &SheetId, paced: &[Paced], factor: f64) {
        if Speed::freezes(factor.abs()) {
            if !paced.iter().any(|c| c.ramped) {
                self.send_freeze(paced, 0.0);
            }
            return;
        }
        let to = match factor < 0.0 {
            true => Direction::Reverse,
            false => Direction::Forward,
        };
        self.send_speeds(sheet_id, (paced, false), None, |d, c| {
            if !c.ramped {
                to.turn(d);
            }
            d.set_percent(factor.abs() * 100.0);
        });
    }

    pub(super) fn send_percent(
        &mut self,
        sheet_id: &SheetId,
        paced: &[Paced],
        length: Option<i64>,
        percent: impl Fn(&Paced) -> f64,
    ) {
        self.send_speeds(sheet_id, (paced, false), length, |d, c| {
            if !d.freeze {
                d.set_percent(percent(c));
            }
        });
    }

    pub(crate) fn inspector_wanted(&self, sheet_id: &SheetId) -> Vec<(ClipId, Picture)> {
        match self.inspector.held.as_ref().filter(|h| h.dragging) {
            Some(Held {
                field: Key::Picture(f),
                value,
                start,
                ..
            }) => start
                .iter()
                .map(|c| (c.id, f.put_at(&c.shown, &c.shape, *value, Some(c.frame))))
                .collect(),
            Some(Held {
                field: Key::Effect(n, v, axis),
                value,
                start,
                ..
            }) => start
                .first()
                .and_then(|c| Some((c.id, knob_picture(c, (*n, *v, *axis), *value)?)))
                .into_iter()
                .collect(),
            _ => self.inspector_landed(sheet_id),
        }
    }

    pub(super) fn send_knob(
        &mut self,
        chosen: &[Chosen],
        (n, v, axis): (usize, EffectValue, usize),
        value: f64,
    ) {
        let Some(c) = chosen.first() else {
            return;
        };
        let Some(to) = knob_picture(c, (n, v, axis), value).filter(|p| *p != c.shown) else {
            return;
        };
        let at_frame = c.shown.effects[n].adopted(c.frame as f64);
        let change = effect_change(&effect_put(&at_frame, (v, axis), value), v);
        let at = c
            .stored
            .effects
            .get(n)
            .is_some_and(Effect::has_keys)
            .then_some(TimeSpec::Frames(self.snap.timeline.position));
        self.send_request(Request::Picture(PictureCommand::EffectsSet {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            change: Box::new(change),
        }));
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: vec![(c.id, c.stored.clone(), to)],
        });
    }

    pub(crate) fn watch_inspector(&mut self, sheet_id: &SheetId) {
        profiling::function_scope!();
        let Some(p) = self.project_shared() else {
            return;
        };
        let clips = &self.snap.selection.clips;
        let same = self.inspector.watched.as_ref().is_some_and(|(at, seen)| {
            std::ptr::eq(at.as_ptr(), std::sync::Arc::as_ptr(&p)) && seen == clips
        });
        if same {
            return;
        }
        self.inspector.watched = Some((std::sync::Arc::downgrade(&p), clips.clone()));
        let clips = self.inspector_clip_ids(sheet_id);
        let chosen = self.first_chosen(sheet_id, &clips, 2);
        let sound = (clips
            .iter()
            .flat_map(|&id| lookup::linked::sounds_of(&p, sheet_id, id)))
        .find(|&id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()));
        let sounds = self.sounds_among(sheet_id, sound.as_slice());
        self.inspector.settle_tabs(&chosen, &sounds);
    }

    pub(super) fn send_effect_set(&mut self, chosen: &[Chosen], n: usize, change: EffectChange) {
        let Some(c) = chosen.first() else {
            return;
        };
        let at = c
            .stored
            .effects
            .get(n)
            .is_some_and(Effect::has_keys)
            .then_some(TimeSpec::Frames(self.snap.timeline.position));
        self.send_request(Request::Picture(PictureCommand::EffectsSet {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            change: Box::new(change),
        }));
    }

    pub(super) fn step_effect(
        &mut self,
        sheet_id: &SheetId,
        n: usize,
        dir: i64,
        chosen: &[Chosen],
    ) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id)) else {
            return;
        };
        if let Some(t) = next_key(effect_key_times(c, n).into_iter(), at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    pub(super) fn step_group(
        &mut self,
        sheet_id: &SheetId,
        tool: PictureTool,
        dir: i64,
        chosen: &[Chosen],
    ) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id)) else {
            return;
        };
        let times = group_values(tool).iter().flat_map(|v| value_times(c, *v));
        if let Some(t) = next_key(times, at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    pub(super) fn key_group(
        &mut self,
        sheet_id: &SheetId,
        tool: PictureTool,
        ease: Option<Ease>,
        chosen: &[Chosen],
    ) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id)) else {
            return;
        };
        let values = group_values(tool);
        let keyed: Vec<PictureValue> = values
            .iter()
            .copied()
            .filter(|v| value_times(c, *v).contains(&at))
            .collect();
        let add_cmds = |vs: &[PictureValue]| -> Vec<Request> {
            vs.iter()
                .map(|v| {
                    let mut cmd =
                        KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
                    cmd.param = picture_key(*v);
                    cmd.at = Some(TimeSpec::Frames(at));
                    Request::Picture(PictureCommand::KeyframesAdd(cmd))
                })
                .collect()
        };
        let pick = |v: PictureValue| KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))),
            param: picture_key(v),
            frames: None,
            at: Some(OneOrMany::One(TimeSpec::Frames(at))),
        };
        match ease {
            Some(ease) => {
                let cmds = keyed
                    .into_iter()
                    .filter(|v| *v != PictureValue::Anchor)
                    .map(|v| {
                        let mut cmd = KeyframesSet::new(pick(v));
                        cmd.ease = Some(ease);
                        Request::Picture(PictureCommand::KeyframesSet(cmd))
                    })
                    .collect();
                self.send_requests(cmds, None);
            }
            None if keyed.is_empty() => self.send_requests(add_cmds(values), None),
            None => {
                let cmds = keyed
                    .into_iter()
                    .map(|v| Request::Picture(PictureCommand::KeyframesRemove { target: pick(v) }))
                    .collect();
                self.send_requests(cmds, None);
            }
        }
    }

    pub(super) fn step_audio_group(&mut self, sheet_id: &SheetId, dir: i64, sounds: &[Sound]) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = sounds.first().and_then(|s| p.clip(sheet_id, s.id)) else {
            return;
        };
        let times = key_times(c, Key::Volume)
            .into_iter()
            .chain(key_times(c, Key::Pan));
        if let Some(t) = next_key(times, at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    pub(super) fn key_audio_group(
        &mut self,
        sheet_id: &SheetId,
        ease: Option<Ease>,
        sounds: &[Sound],
    ) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = sounds.first().and_then(|s| p.clip(sheet_id, s.id)) else {
            return;
        };
        let keys = [Key::Volume, Key::Pan];
        let keyed: Vec<Key> = keys
            .iter()
            .copied()
            .filter(|k| key_times(c, *k).contains(&at))
            .collect();
        let pick = |k: Key| {
            param_key(k).map(|param| KeyframesPick {
                clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))),
                param,
                frames: None,
                at: Some(OneOrMany::One(TimeSpec::Frames(at))),
            })
        };
        match ease {
            Some(ease) => {
                let cmds = keyed
                    .into_iter()
                    .filter_map(pick)
                    .map(|target| {
                        let mut cmd = KeyframesSet::new(target);
                        cmd.ease = Some(ease);
                        Request::Picture(PictureCommand::KeyframesSet(cmd))
                    })
                    .collect();
                self.send_requests(cmds, None);
            }
            None if keyed.is_empty() => {
                let cmds = keys
                    .into_iter()
                    .filter_map(param_key)
                    .map(|param| {
                        let mut cmd =
                            KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
                        cmd.param = param;
                        cmd.at = Some(TimeSpec::Frames(at));
                        Request::Picture(PictureCommand::KeyframesAdd(cmd))
                    })
                    .collect();
                self.send_requests(cmds, None);
            }
            None => {
                let cmds = keyed
                    .into_iter()
                    .filter_map(pick)
                    .map(|target| Request::Picture(PictureCommand::KeyframesRemove { target }))
                    .collect();
                self.send_requests(cmds, None);
            }
        }
    }

    pub(super) fn reset_audio_group(&mut self, sounds: &[Sound]) {
        let gain_keyed: Vec<ClipId> = sounds.iter().filter(|s| s.keyed).map(|s| s.id).collect();
        let pan_keyed: Vec<ClipId> = sounds
            .iter()
            .filter(|s| s.pan_keyed)
            .map(|s| s.id)
            .collect();
        let gain_reset: Vec<ClipId> = sounds
            .iter()
            .filter(|s| s.keyed || s.gain != Key::Volume.usual())
            .map(|s| s.id)
            .collect();
        let pan_reset: Vec<ClipId> = sounds
            .iter()
            .filter(|s| s.pan_keyed || s.pan != Key::Pan.usual())
            .map(|s| s.id)
            .collect();
        let mut commands = Vec::new();
        let holder_refs = |ids: Vec<ClipId>| {
            OneOrMany::Many(
                ids.into_iter()
                    .map(|id| HolderRef::Clip(ClipRef::Id(id)))
                    .collect(),
            )
        };
        let clip_refs =
            |ids: Vec<ClipId>| OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect());
        if !gain_keyed.is_empty() {
            let mut target = KeyframesPick::new(holder_refs(gain_keyed));
            target.param = KeyParam::Volume;
            commands.push(Request::Picture(PictureCommand::KeyframesRemove { target }));
        }
        if !pan_keyed.is_empty() {
            let mut target = KeyframesPick::new(holder_refs(pan_keyed));
            target.param = KeyParam::Pan;
            commands.push(Request::Picture(PictureCommand::KeyframesRemove { target }));
        }
        if !gain_reset.is_empty() {
            let mut cmd = ClipSet::new(clip_refs(gain_reset));
            cmd.gain_db = Some(Key::Volume.usual());
            commands.push(Request::Edit(EditCommand::ClipSet(cmd)));
        }
        if !pan_reset.is_empty() {
            let mut cmd = ClipSet::new(clip_refs(pan_reset));
            cmd.pan = Some(Key::Pan.usual());
            commands.push(Request::Edit(EditCommand::ClipSet(cmd)));
        }
        self.send_requests(commands, None);
    }

    pub(super) fn key_effect(&mut self, n: usize, ease: Option<Ease>, chosen: &[Chosen]) {
        let Some(c) = chosen.first() else {
            return;
        };
        let at = TimeSpec::Frames(self.snap.timeline.position);
        self.send_request(Request::Picture(PictureCommand::EffectsKey {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            ease,
        }));
    }

    pub(crate) fn settle_inspector(&mut self, sheet_id: &SheetId) {
        if self.inspector.landing.is_some() && self.inspector_landed(sheet_id).is_empty() {
            self.inspector.landing = None;
        }
    }

    pub(crate) fn leave_inspector(&mut self, sheet_id: &SheetId) {
        self.inspector.held.take_if(|h| !h.from_tools);
        self.inspector.seen = None;
        self.close_forms(sheet_id);
    }

    pub(crate) fn close_forms(&mut self, sheet_id: &SheetId) {
        self.close_title_form(sheet_id);
        self.close_cue_form(sheet_id);
        self.close_track_form();
    }

    pub(super) fn send_pictures(
        &mut self,
        sheet_id: &SheetId,
        chosen: &[Chosen],
        to: impl Fn(&Chosen) -> Option<Picture>,
    ) {
        let list: Vec<(ClipId, Picture, Picture)> = chosen
            .iter()
            .filter_map(|c| {
                let frame = c.frame as f64;
                let now = Chosen {
                    stored: c.stored.sampled(frame),
                    shown: c.shown.sampled(frame),
                    ..c.clone()
                };
                let p = to(&now).filter(|p| *p != now.shown)?;
                Some((now.id, now.stored, p))
            })
            .collect();
        let at = self.snap.timeline.position;
        let changes: Vec<(ClipId, PictureChange)> = list
            .iter()
            .filter_map(|(id, from, to)| picture_change(from, to).map(|c| (*id, c)))
            .collect();
        if changes.is_empty() {
            return;
        }
        self.end_picture_wheel(sheet_id);
        self.send_requests(merged_picture(at, changes), None);
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: list,
        });
    }

    pub(super) fn clear_pictures(
        &mut self,
        sheet_id: &SheetId,
        chosen: &[Chosen],
        tool: PictureTool,
    ) {
        let used: Vec<&Chosen> = chosen.iter().filter(|c| uses(&c.shown, tool)).collect();
        if used.is_empty() {
            return;
        }
        let ids: Vec<ClipRef> = used.iter().map(|c| ClipRef::Id(c.id)).collect();
        self.end_picture_wheel(sheet_id);
        self.viewer.cancel_landing();
        self.send_request(Request::Picture(PictureCommand::PictureClear {
            clips: OneOrMany::Many(ids),
            tool: Some(tool),
        }));
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: used
                .iter()
                .map(|c| (c.id, c.stored.clone(), cleared(&c.shown, tool)))
                .collect(),
        });
    }

    pub(super) fn send_volume(&mut self, sounds: &[Sound], to: f64) {
        let to = to.clamp(*GAIN.start(), *GAIN.end());
        let from: Vec<(ClipId, f64)> = sounds
            .iter()
            .filter(|s| s.gain != to)
            .map(|s| (s.id, s.stored))
            .collect();
        if from.is_empty() {
            return;
        }
        let clips = OneOrMany::Many(from.iter().map(|(id, _)| ClipRef::Id(*id)).collect());
        let at = self.snap.timeline.position;
        let mut cmd = ClipSet::new(clips);
        cmd.gain_db = Some(to);
        cmd.at = Some(TimeSpec::Frames(at));
        self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
        self.inspector.gained = Some(Gained {
            since: Instant::now(),
            from,
            to,
        });
    }

    pub(super) fn send_pan(&mut self, sounds: &[Sound], to: f64) {
        let to = to.clamp(*PAN.start(), *PAN.end());
        let ids: Vec<ClipRef> = sounds
            .iter()
            .filter(|s| s.pan != to)
            .map(|s| ClipRef::Id(s.id))
            .collect();
        if !ids.is_empty() {
            let at = self.snap.timeline.position;
            let mut cmd = ClipSet::new(OneOrMany::Many(ids));
            cmd.pan = Some(to);
            cmd.at = Some(TimeSpec::Frames(at));
            self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
        }
    }

    pub(super) fn step_key(&mut self, sheet_id: &SheetId, key: Key, dir: i64, lists: Lists<'_>) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = key_clips(key, lists)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
        else {
            return;
        };
        let times = key_times(c, key)
            .into_iter()
            .filter(|t| key != Key::Speed || (c.start..c.end()).contains(t));
        if let Some(t) = next_key(times, at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    pub(super) fn toggle_key(&mut self, sheet_id: &SheetId, key: Key, lists: Lists<'_>) {
        let Some(param) = param_key(key) else {
            return;
        };
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids = key_clips(key, lists);
        let times: Vec<(ClipId, Vec<i64>)> = ids
            .iter()
            .filter_map(|&id| Some((id, key_times(p.clip(sheet_id, id)?, key))))
            .collect();
        if times.iter().any(|(_, t)| t.contains(&at)) {
            let keyed: Vec<HolderRef> = times
                .iter()
                .filter(|(_, t)| !t.is_empty())
                .map(|(id, _)| HolderRef::Clip(ClipRef::Id(*id)))
                .collect();
            self.send_request(Request::Picture(PictureCommand::KeyframesRemove {
                target: KeyframesPick {
                    clips: OneOrMany::Many(keyed),
                    param,
                    frames: None,
                    at: Some(OneOrMany::One(TimeSpec::Frames(at))),
                },
            }));
        } else if !ids.is_empty() {
            let clips = OneOrMany::Many(
                ids.into_iter()
                    .map(|id| HolderRef::Clip(ClipRef::Id(id)))
                    .collect(),
            );
            let mut cmd = KeyframesAdd::new(clips);
            cmd.param = param;
            cmd.at = Some(TimeSpec::Frames(at));
            self.send_request(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
        }
    }

    pub(super) fn ease_key(
        &mut self,
        sheet_id: &SheetId,
        key: Key,
        ease: Ease,
        chosen: &[Chosen],
        sounds: &[Sound],
    ) {
        let Some(param) = param_key(key) else {
            return;
        };
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids: Vec<ClipId> = match key {
            Key::Volume | Key::Pan => sounds.iter().map(|s| s.id).collect(),
            Key::Picture(_) => chosen.iter().map(|c| c.id).collect(),
            Key::Center(_) => chosen.iter().take(1).map(|c| c.id).collect(),
            _ => return,
        };
        let clips: Vec<HolderRef> = ids
            .into_iter()
            .filter(|&id| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| key_times(c, key).contains(&at))
            })
            .map(|id| HolderRef::Clip(ClipRef::Id(id)))
            .collect();
        if !clips.is_empty() {
            let mut cmd = KeyframesSet::new(KeyframesPick {
                clips: OneOrMany::Many(clips),
                param,
                frames: None,
                at: Some(OneOrMany::One(TimeSpec::Frames(at))),
            });
            cmd.ease = Some(ease);
            self.send_request(Request::Picture(PictureCommand::KeyframesSet(cmd)));
        }
    }

    pub(super) fn reset_channel(&mut self, field: Field, chosen: &[Chosen]) {
        let Some(v) = field.channel() else {
            return;
        };
        let keyed: Vec<HolderRef> = chosen
            .iter()
            .filter(|c| c.stored.has_keys(v))
            .map(|c| HolderRef::Clip(ClipRef::Id(c.id)))
            .collect();
        let at = self.snap.timeline.position;
        let sets: Vec<(ClipId, PictureChange)> = chosen
            .iter()
            .filter_map(|c| {
                let mut plain = c.stored.clone();
                plain.clear_channel(v);
                let mut base = plain.clone();
                let now = c.stored.channel_at(v, c.frame as f64);
                vidcut_project::keyframes::write_channel(&mut base, v, now);
                let mut to = field.axes().iter().fold(base, |b, f| {
                    f.put_at(&b, &c.shape, f.usual(), Some(c.frame))
                });
                if v == PictureValue::Zoom {
                    to.zoom_link = None;
                }
                picture_change(&plain, &to).map(|change| (c.id, change))
            })
            .collect();
        let mut commands = Vec::new();
        if !keyed.is_empty() {
            let mut target = KeyframesPick::new(OneOrMany::Many(keyed));
            target.param = picture_key(v);
            commands.push(Request::Picture(PictureCommand::KeyframesRemove { target }));
        }
        for (id, change) in sets {
            commands.push(Request::Picture(PictureCommand::PictureSet {
                clips: OneOrMany::One(ClipRef::Id(id)),
                at: Some(TimeSpec::Frames(at)),
                change: Box::new(change),
            }));
        }
        self.send_requests(commands, None);
    }

    pub(super) fn put(
        &mut self,
        sheet_id: &SheetId,
        key: Key,
        value: f64,
        (chosen, sounds, paced): Lists<'_>,
    ) {
        match key {
            Key::Picture(f) => {
                self.send_pictures(sheet_id, chosen, |c| {
                    Some(f.put_at(&c.shown, &c.shape, value, Some(c.frame)))
                });
            }
            Key::Effect(n, v, axis) => self.send_knob(chosen, (n, v, axis), value),
            Key::Node(..) | Key::Part(..) => {}
            Key::Center(axis) => self.send_center(axis, value, chosen),
            Key::Volume => self.send_volume(sounds, value),
            Key::Pan => self.send_pan(sounds, value),
            Key::Speed if Speed::freezes(value / 100.0) && !paced.iter().any(|c| c.ramped) => {
                self.send_freeze(paced, value / 100.0);
            }
            Key::Speed => self.send_percent(sheet_id, paced, None, |_| value),
            Key::Rate => self.send_percent(sheet_id, paced, None, |c| value / c.rate * 100.0),
            Key::Length => {
                let frames = value.round().max(1.0);
                self.send_percent(sheet_id, paced, Some(frames as i64), |c| {
                    c.shown.1 as f64 * c.shown.0.abs() / frames * 100.0
                });
            }
        }
    }

    pub(super) fn send_center(&mut self, axis: Axis, value: f64, chosen: &[Chosen]) {
        let Some(c) = chosen.first() else {
            return;
        };
        let mut settings = GeneratorSettings::default();
        match axis {
            Axis::X => settings.center_x = Some(value),
            Axis::Y => settings.center_y = Some(value),
        }
        let at = self.snap.timeline.position;
        self.send_request(Request::Picture(PictureCommand::GeneratorsSet {
            clip: ClipRef::Id(c.id),
            settings,
            at: Some(TimeSpec::Frames(at)),
        }));
    }

    pub(super) fn reset_center(&mut self, sheet_id: &SheetId, axis: Axis, chosen: &[Chosen]) {
        let key = Key::Center(axis);
        let (Some(c), Some(param)) = (chosen.first(), param_key(key)) else {
            return;
        };
        let mut settings = GeneratorSettings::default();
        match axis {
            Axis::X => settings.center_x = Some(key.usual()),
            Axis::Y => settings.center_y = Some(key.usual()),
        }
        let plain = Request::Picture(PictureCommand::GeneratorsSet {
            clip: ClipRef::Id(c.id),
            settings,
            at: None,
        });
        let keyed = self.project_shared().and_then(|p| {
            p.clip(sheet_id, c.id)
                .map(|clip| !key_times(clip, key).is_empty())
        });
        if keyed == Some(true) {
            let mut target = KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
            target.param = param;
            self.send_requests(
                vec![
                    Request::Picture(PictureCommand::KeyframesRemove { target }),
                    plain,
                ],
                None,
            );
        } else {
            self.send_request(plain);
        }
    }

    pub(crate) fn valid_pinned_clip(&self, sheet_id: &SheetId) -> Option<ClipId> {
        let id = self.inspector.pinned?;
        self.project()?.clip(sheet_id, id).map(|_| id)
    }

    pub(crate) fn prune_pinned(&mut self, sheet_id: &SheetId) {
        if self.inspector.pinned.is_some() && self.valid_pinned_clip(sheet_id).is_none() {
            self.inspector.pinned = None;
            self.inspector.seen = None;
        }
    }
}

impl Workspace {
    pub(crate) fn pin_inspector(&mut self, sheet_id: &SheetId, clip: Option<ClipId>) {
        self.inspector.pinned = clip.filter(|&id| {
            self.project()
                .is_some_and(|p| p.clip(sheet_id, id).is_some())
        });
        self.inspector.seen = None;
        if let Some(pinned) = self.inspector.pinned {
            self.inspector.audio_track = None;
            self.close_cue_form(sheet_id);
            self.close_track_form();
            if self
                .inspector
                .title_dialog
                .as_ref()
                .is_some_and(|d| d.clip() != pinned)
            {
                self.close_title_form(sheet_id);
            }
        }
    }
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn audio_track(&self) -> Option<vidcut_project::model::TrackId> {
        self.audio_track
    }
}

impl crate::panels::inspector::Inspector {
    pub(super) fn settle_tabs(&mut self, chosen: &[Chosen], sounds: &[Sound]) {
        self.settle_effects(chosen);
        if tab_has(self.tab, chosen, sounds) {
            return;
        }
        let next = [Tab::Video, Tab::Audio]
            .into_iter()
            .find(|t| tab_has(*t, chosen, sounds));
        if let Some(tab) = next {
            self.tab = tab;
        }
    }

    pub(crate) fn effect_in_view(&self, clip: ClipId, count: usize) -> Option<usize> {
        let i = &self;
        match &i.effects_seen {
            Some((id, _)) if *id == clip => i.effect_picked,
            _ => (count > 0).then_some(0),
        }
    }

    pub(super) fn settle_effects(&mut self, chosen: &[Chosen]) {
        let seen = self.effects_seen.take();
        let [c] = chosen else {
            self.effect_picked = None;
            return;
        };
        let now = &c.stored.effects;
        let first = (!now.is_empty()).then_some(0);
        let was = match seen {
            Some((id, was)) if id == c.id => was,
            _ => {
                self.effect_picked = first;
                self.effect_shut = false;
                self.effects_seen = Some((c.id, now.clone()));
                return;
            }
        };
        let changed = (0..was.len().max(now.len())).find(|&k| was.get(k) != now.get(k));
        let Some(k) = changed else {
            self.effects_seen = Some((c.id, was));
            return;
        };
        let picked = self.effect_picked.filter(|&p| p < was.len());
        match now.len().cmp(&was.len()) {
            std::cmp::Ordering::Greater => {
                self.tab = Tab::Effects;
                self.effect_picked = Some(k);
                self.effect_shut = false;
            }
            std::cmp::Ordering::Less => match picked {
                Some(p) if p == k => {
                    self.effect_picked = first;
                    self.effect_shut = false;
                }
                Some(p) if p > k => self.effect_picked = Some(p - 1),
                _ => {}
            },
            std::cmp::Ordering::Equal => {
                if let Some(p) = picked
                    && was[p] != now[p]
                    && shuffled(&was, now)
                {
                    self.effect_picked = now.iter().position(|e| *e == was[p]);
                }
            }
        }
        if self.effect_picked.is_some_and(|p| p >= now.len()) {
            self.effect_picked = first;
        }
        self.effects_seen = Some((c.id, now.clone()));
    }

    pub(crate) fn leave_transform_tools(&mut self) {
        self.held.take_if(|h| h.from_tools);
    }
}
