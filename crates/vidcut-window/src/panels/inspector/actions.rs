use crate::bridge::Picks;
use crate::controls::kept::landing;
use crate::controls::number::Number;
use crate::controls::picture::picture_change;
use crate::controls::speed::SpeedDialog;
use crate::controls::strokes;
use eframe::egui;
use eframe::egui::vec2;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EffectChange, EffectsPick, GeneratorSettings, HolderRef,
    KeyframesAdd, KeyframesPick, KeyframesSet, OneOrMany, PictureChange, PictureCommand, Request,
    SpeedSet,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::generators::Axis;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Clip, ClipId, ClipRetime, Ease, Effect, EffectValue, KeyParam, Keyer, Picture, PictureTool,
    Project, QualifierPickOp, Retime, Speed, Timed, TrackKind, cleared,
};
use vidcut_project::model::{CueId, SheetId};
use vidcut_project::time::TimeSpec;

use super::controls::{
    Act, Chosen, Gained, Held, Inspector, Landing, Lists, Look, Paced, Retimed, Sound, Tab, drag,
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
        .filter(|c| crate::controls::keyframe::takes_speed(Some(p), c))
}

pub(crate) struct ActionsEnv<'a> {
    pub(crate) project: Option<&'a std::sync::Arc<Project>>,
    pub(crate) page: vidcut_commands::Page,
    pub(crate) timeline_pos: i64,
    pub(crate) selection: &'a Picks,
    pub(crate) wanted: &'a [(ClipId, Picture)],
    pub(crate) dropped: i64,
    pub(crate) zoom_tool: bool,
}

#[derive(Default)]
pub(crate) struct ActionsOut {
    pub(crate) send: Vec<Request>,
    pub(crate) send_asking: Vec<Request>,
    pub(crate) ask: Vec<(Vec<Request>, crate::bridge::Model)>,
    pub(crate) seek: Option<i64>,
    pub(crate) end_picture_wheel: bool,
    pub(crate) cancel_viewer_landing: bool,
    pub(crate) close_forms: bool,
    pub(crate) close_cue_form: bool,
    pub(crate) close_track_form: bool,
    pub(crate) close_title_form: bool,
    pub(crate) inspect_title: Option<ClipId>,
    pub(crate) inspect_cue: Option<CueId>,
    pub(crate) set_retime: Option<(Vec<ClipId>, vidcut_project::model::ClipRetime)>,
    pub(crate) show_tool: Option<crate::controls::picture::Overlay>,
    pub(crate) close_dynamic_zoom: bool,
    pub(crate) open_normalize: Option<Vec<ClipId>>,
    pub(crate) open_compressor: Option<Vec<ClipId>>,
    pub(crate) open_noise: Option<Vec<ClipId>>,
    pub(crate) open_reverb: Option<Vec<ClipId>>,
    pub(crate) open_clip_plugin: Option<(ClipId, usize)>,
    pub(crate) show_panel_inspector: bool,
}

impl ActionsOut {
    pub(super) fn push_batch(&mut self, commands: impl IntoIterator<Item = Request>) {
        let mut iter = commands.into_iter();
        let Some(first) = iter.next() else {
            return;
        };
        let mut commands = vec![first];
        commands.extend(iter);
        if commands.len() == 1 {
            self.send.push(commands.remove(0));
        } else {
            self.send
                .push(Request::Project(vidcut_commands::ProjectCommand::Apply {
                    commands,
                    label: None,
                }));
        }
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.send.extend(other.send);
        self.send_asking.extend(other.send_asking);
        self.ask.extend(other.ask);
        if other.seek.is_some() {
            self.seek = other.seek;
        }
        self.end_picture_wheel |= other.end_picture_wheel;
        self.cancel_viewer_landing |= other.cancel_viewer_landing;
        self.close_forms |= other.close_forms;
        self.close_cue_form |= other.close_cue_form;
        self.close_track_form |= other.close_track_form;
        self.close_title_form |= other.close_title_form;
        if other.inspect_title.is_some() {
            self.inspect_title = other.inspect_title;
        }
        if other.inspect_cue.is_some() {
            self.inspect_cue = other.inspect_cue;
        }
        if other.set_retime.is_some() {
            self.set_retime = other.set_retime;
        }
        if other.show_tool.is_some() {
            self.show_tool = other.show_tool;
        }
        self.close_dynamic_zoom |= other.close_dynamic_zoom;
        if other.open_normalize.is_some() {
            self.open_normalize = other.open_normalize;
        }
        if other.open_compressor.is_some() {
            self.open_compressor = other.open_compressor;
        }
        if other.open_noise.is_some() {
            self.open_noise = other.open_noise;
        }
        if other.open_reverb.is_some() {
            self.open_reverb = other.open_reverb;
        }
        if other.open_clip_plugin.is_some() {
            self.open_clip_plugin = other.open_clip_plugin;
        }
        self.show_panel_inspector |= other.show_panel_inspector;
    }
}

impl Inspector {
    pub(crate) fn inspector_selection(&self, sheet_id: &SheetId, env: &ActionsEnv<'_>) -> Picks {
        if let Some(id) = self.pinned
            && env.project.is_some_and(|p| p.clip(sheet_id, id).is_some())
        {
            return Picks::of_clips([id]);
        }
        env.selection.clone()
    }

    pub(crate) fn chosen(&self, sheet_id: &SheetId, env: &ActionsEnv<'_>) -> Vec<Chosen> {
        self.first_chosen(
            sheet_id,
            self.inspector_selection(sheet_id, env).clips().iter(),
            usize::MAX,
            env,
        )
    }

    pub(crate) fn chosen_of(
        &self,
        sheet_id: &SheetId,
        ids: &[ClipId],
        env: &ActionsEnv<'_>,
    ) -> Vec<Chosen> {
        self.first_chosen(sheet_id, ids.iter().copied(), usize::MAX, env)
    }

    fn first_chosen(
        &self,
        sheet_id: &SheetId,
        ids: impl Iterator<Item = ClipId>,
        most: usize,
        env: &ActionsEnv<'_>,
    ) -> Vec<Chosen> {
        let Some(p) = env.project.cloned() else {
            return Vec::new();
        };
        let wanted = env.wanted;
        ids.filter_map(|id| {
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
                    frame: c.content_at(env.timeline_pos),
                    effect_keys: effect_marks(c, env.timeline_pos),
                }
            })
        })
        .take(most)
        .collect()
    }

    pub(crate) fn inspector_landed(
        &self,
        sheet_id: &SheetId,
        env: &ActionsEnv<'_>,
    ) -> Vec<(ClipId, Picture)> {
        let (Some(l), Some(p)) = (&self.landing, env.project.map(std::sync::Arc::as_ref)) else {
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

    pub(crate) fn sounds(&self, sheet_id: &SheetId, env: &ActionsEnv<'_>) -> Vec<Sound> {
        let Some(p) = env.project.map(std::sync::Arc::as_ref) else {
            return Vec::new();
        };
        self.sounds_among(
            sheet_id,
            &lookup::linked::sounds(
                p,
                sheet_id,
                self.inspector_selection(sheet_id, env).clips().iter(),
            ),
            env,
        )
    }

    fn sounds_among(&self, sheet_id: &SheetId, ids: &[ClipId], env: &ActionsEnv<'_>) -> Vec<Sound> {
        let Some(p) = env.project.map(std::sync::Arc::as_ref) else {
            return Vec::new();
        };
        let gained = self.gained.as_ref();
        let at = env.timeline_pos as f64;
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

    pub(crate) fn paced(&self, sheet_id: &SheetId, env: &ActionsEnv<'_>) -> Vec<Paced> {
        self.paced_of(
            sheet_id,
            self.inspector_selection(sheet_id, env).clips().iter(),
            env,
        )
    }

    pub(crate) fn paced_of(
        &self,
        sheet_id: &SheetId,
        ids: impl Iterator<Item = ClipId>,
        env: &ActionsEnv<'_>,
    ) -> Vec<Paced> {
        let Some(p) = env.project.map(std::sync::Arc::as_ref) else {
            return Vec::new();
        };
        let retimed = self.retimed.as_ref();
        let position = env.timeline_pos;
        ids.filter_map(|id| {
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

    pub(crate) fn ripple(&self, env: &ActionsEnv<'_>) -> bool {
        self.ripple.unwrap_or_else(|| {
            env.page != vidcut_commands::Page::Edit
                && env
                    .project
                    .map(std::sync::Arc::as_ref)
                    .is_some_and(|p| p.settings.ripple_on)
        })
    }

    pub(crate) fn send_speeds(
        &mut self,
        env: &ActionsEnv<'_>,
        (paced, whole): (&[Paced], bool),
        length: Option<i64>,
        change: impl Fn(&mut SpeedDialog, &Paced),
    ) -> ActionsOut {
        let mut out = ActionsOut::default();
        let ripple = self.ripple(env);
        let across = env.page == vidcut_commands::Page::Edit;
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
            0 => return out,
            1 => out.send_asking.push(commands.remove(0)),
            _ => out.send_asking.push(vidcut_commands::Request::Project(
                vidcut_commands::ProjectCommand::Apply {
                    commands,
                    label: None,
                },
            )),
        }
        self.retimed = Some(Retimed {
            since: Instant::now(),
            clips,
        });
        out
    }

    pub(crate) fn ease_sections(&self, paced: &[Paced], ease: Ease) -> Vec<Request> {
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
        commands
    }

    pub(crate) fn send_freeze(&self, paced: &[Paced], speed: f64, env: &ActionsEnv<'_>) -> Request {
        let clips = OneOrMany::Many(paced.iter().map(|c| ClipRef::Id(c.id)).collect());
        let at = env.timeline_pos;
        let ripple = self.ripple(env);
        let across = env.page == vidcut_commands::Page::Edit;
        let mut cmd = SpeedSet::new(clips, speed);
        cmd.at = Some(TimeSpec::Frames(at));
        cmd.ripple = Some(ripple);
        cmd.across = across;
        Request::Edit(EditCommand::SpeedSet(cmd))
    }

    pub(crate) fn transform_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
        env: &ActionsEnv<'_>,
    ) -> (Vec<Chosen>, Vec<Act>) {
        let ids: Vec<ClipId> = clip.into_iter().collect();
        let chosen = self.chosen_of(sheet_id, &ids, env);
        let first = chosen.first();
        let found = first.is_some();
        if !found {
            self.leave_transform_tools();
        }
        let fallback_pic = Picture::default();
        let fallback_shape = {
            let frame = env
                .project
                .map(std::sync::Arc::as_ref)
                .map_or([1920.0, 1080.0], |p| {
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
                        self,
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
        let acts = if found { acts } else { Vec::new() };
        (chosen, acts)
    }

    pub(crate) fn speed_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
        env: &ActionsEnv<'_>,
    ) -> (Vec<Paced>, Vec<Act>, Option<f64>, ActionsOut) {
        let mut out = ActionsOut::default();
        let Some(p) = env.project.cloned() else {
            return (Vec::new(), Vec::new(), None, out);
        };
        let ids: Vec<ClipId> = clip.into_iter().collect();
        let paced = self.paced_of(sheet_id, ids.iter().copied(), env);
        let at = env.timeline_pos;
        let first = paced.first();
        let found = first.is_some();
        let (speed, length) = first.map_or((1.0, 0), |c| c.shown);
        let ramped = first.is_some_and(|c| c.ramped);
        let c = first.and_then(|c| p.clip(sheet_id, c.id));
        let mut acts = Vec::new();
        let why = c.map_or(Some(""), |c| {
            crate::controls::keyframe::add_speed_key_why(&[c], at)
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
            out.send
                .push(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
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
            out.merge(self.send_factor(&paced, factor, env));
        }
        ui.label("Duration");
        let span = length as f64 * speed.abs();
        let (fast, slow) = (most, *SpeedDialog::PERCENT.start() / 100.0);
        let lengths = (span / fast).ceil().max(1.0)..=(span / slow).floor().max(1.0);
        let ripple = self.ripple(env);
        let off = !found || speed == 0.0 || !ripple || ramped;
        let why = if ramped {
            Some("Off on a clip with speed keyframes")
        } else {
            (found && speed != 0.0 && !ripple).then_some("Needs Ripple Timeline")
        };
        let key = ui.scope_id().with("speed-tool-length");
        let mut to = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(length as f64);
        let (now, dropped) = (p.length_timecode(length), env.dropped);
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
        (paced, acts, length_to, out)
    }

    pub(crate) fn send_factor(
        &mut self,
        paced: &[Paced],
        factor: f64,
        env: &ActionsEnv<'_>,
    ) -> ActionsOut {
        if Speed::freezes(factor.abs()) {
            let mut out = ActionsOut::default();
            if !paced.iter().any(|c| c.ramped) {
                out.send.push(self.send_freeze(paced, 0.0, env));
            }
            return out;
        }
        let to = match factor < 0.0 {
            true => Direction::Reverse,
            false => Direction::Forward,
        };
        self.send_speeds(env, (paced, false), None, |d, c| {
            if !c.ramped {
                to.turn(d);
            }
            d.set_percent(factor.abs() * 100.0);
        })
    }

    pub(crate) fn send_percent(
        &mut self,
        env: &ActionsEnv<'_>,
        paced: &[Paced],
        length: Option<i64>,
        percent: impl Fn(&Paced) -> f64,
    ) -> ActionsOut {
        self.send_speeds(env, (paced, false), length, |d, c| {
            if !d.freeze {
                d.set_percent(percent(c));
            }
        })
    }

    pub(crate) fn inspector_wanted(
        &self,
        sheet_id: &SheetId,
        env: &ActionsEnv<'_>,
    ) -> Vec<(ClipId, Picture)> {
        match self.held.as_ref().filter(|h| h.dragging) {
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
            _ => self.inspector_landed(sheet_id, env),
        }
    }

    pub(crate) fn send_knob(
        &mut self,
        chosen: &[Chosen],
        (n, v, axis): (usize, EffectValue, usize),
        value: f64,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let c = chosen.first()?;
        let to = knob_picture(c, (n, v, axis), value).filter(|p| *p != c.shown)?;
        let at_frame = c.shown.effects[n].adopted(c.frame as f64);
        let change = effect_change(&effect_put(&at_frame, (v, axis), value), v);
        let at = c
            .stored
            .effects
            .get(n)
            .is_some_and(Effect::has_keys)
            .then_some(TimeSpec::Frames(env.timeline_pos));
        self.landing = Some(Landing {
            since: Instant::now(),
            pictures: vec![(c.id, c.stored.clone(), to)],
        });
        Some(Request::Picture(PictureCommand::EffectsSet {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            change: Box::new(change),
        }))
    }

    pub(crate) fn watch_inspector(&mut self, sheet_id: &SheetId, env: &ActionsEnv<'_>) {
        profiling::function_scope!();
        let Some(p) = env.project.cloned() else {
            return;
        };
        let selection = env.selection;
        let same = self.watched.as_ref().is_some_and(|(at, seen)| {
            std::ptr::eq(at.as_ptr(), std::sync::Arc::as_ptr(&p))
                && seen.clips() == selection.clips()
        });
        if same {
            return;
        }
        self.watched = Some((std::sync::Arc::downgrade(&p), selection.clone()));
        let shown = self.inspector_selection(sheet_id, env);
        let clips = shown.clips();
        let chosen = self.first_chosen(sheet_id, clips.iter(), 2, env);
        let sound = (clips
            .iter()
            .flat_map(|id| lookup::linked::sounds_of(&p, sheet_id, id)))
        .find(|&id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()));
        let sounds = self.sounds_among(sheet_id, sound.as_slice(), env);
        self.settle_tabs(&chosen, &sounds);
    }

    pub(crate) fn send_effect_set(
        &self,
        chosen: &[Chosen],
        n: usize,
        change: EffectChange,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let c = chosen.first()?;
        let at = c
            .stored
            .effects
            .get(n)
            .is_some_and(Effect::has_keys)
            .then_some(TimeSpec::Frames(env.timeline_pos));
        Some(Request::Picture(PictureCommand::EffectsSet {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            change: Box::new(change),
        }))
    }

    pub(crate) fn step_effect(
        &self,
        sheet_id: &SheetId,
        n: usize,
        dir: i64,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Option<i64> {
        let at = env.timeline_pos;
        let p = env.project?;
        let c = chosen.first().and_then(|c| p.clip(sheet_id, c.id))?;
        next_key(effect_key_times(c, n).into_iter(), at, dir)
    }

    pub(crate) fn step_group(
        &self,
        sheet_id: &SheetId,
        tool: PictureTool,
        dir: i64,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Option<i64> {
        let at = env.timeline_pos;
        let p = env.project?;
        let c = chosen.first().and_then(|c| p.clip(sheet_id, c.id))?;
        let times = group_values(tool).iter().flat_map(|v| value_times(c, *v));
        next_key(times, at, dir)
    }

    pub(crate) fn key_group(
        &self,
        sheet_id: &SheetId,
        tool: PictureTool,
        ease: Option<Ease>,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Vec<Request> {
        let at = env.timeline_pos;
        let Some(p) = env.project else {
            return Vec::new();
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id)) else {
            return Vec::new();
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
            Some(ease) => keyed
                .into_iter()
                .filter(|v| *v != PictureValue::Anchor)
                .map(|v| {
                    let mut cmd = KeyframesSet::new(pick(v));
                    cmd.ease = Some(ease);
                    Request::Picture(PictureCommand::KeyframesSet(cmd))
                })
                .collect(),
            None if keyed.is_empty() => add_cmds(values),
            None => keyed
                .into_iter()
                .map(|v| Request::Picture(PictureCommand::KeyframesRemove { target: pick(v) }))
                .collect(),
        }
    }

    pub(crate) fn step_audio_group(
        &self,
        sheet_id: &SheetId,
        dir: i64,
        sounds: &[Sound],
        env: &ActionsEnv<'_>,
    ) -> Option<i64> {
        let at = env.timeline_pos;
        let p = env.project?;
        let c = sounds.first().and_then(|s| p.clip(sheet_id, s.id))?;
        let times = key_times(c, Key::Volume)
            .into_iter()
            .chain(key_times(c, Key::Pan));
        next_key(times, at, dir)
    }

    pub(crate) fn key_audio_group(
        &self,
        sheet_id: &SheetId,
        ease: Option<Ease>,
        sounds: &[Sound],
        env: &ActionsEnv<'_>,
    ) -> Vec<Request> {
        let at = env.timeline_pos;
        let Some(p) = env.project else {
            return Vec::new();
        };
        let Some(c) = sounds.first().and_then(|s| p.clip(sheet_id, s.id)) else {
            return Vec::new();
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
            Some(ease) => keyed
                .into_iter()
                .filter_map(pick)
                .map(|target| {
                    let mut cmd = KeyframesSet::new(target);
                    cmd.ease = Some(ease);
                    Request::Picture(PictureCommand::KeyframesSet(cmd))
                })
                .collect(),
            None if keyed.is_empty() => keys
                .into_iter()
                .filter_map(param_key)
                .map(|param| {
                    let mut cmd =
                        KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
                    cmd.param = param;
                    cmd.at = Some(TimeSpec::Frames(at));
                    Request::Picture(PictureCommand::KeyframesAdd(cmd))
                })
                .collect(),
            None => keyed
                .into_iter()
                .filter_map(pick)
                .map(|target| Request::Picture(PictureCommand::KeyframesRemove { target }))
                .collect(),
        }
    }

    pub(crate) fn reset_audio_group(&self, sounds: &[Sound]) -> Vec<Request> {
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
        commands
    }

    pub(crate) fn key_effect(
        &self,
        n: usize,
        ease: Option<Ease>,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let c = chosen.first()?;
        let at = TimeSpec::Frames(env.timeline_pos);
        Some(Request::Picture(PictureCommand::EffectsKey {
            clip: ClipRef::Id(c.id),
            effect: n,
            at,
            ease,
        }))
    }

    pub(crate) fn settle_inspector(&mut self, sheet_id: &SheetId, env: &ActionsEnv<'_>) {
        if self.landing.is_some() && self.inspector_landed(sheet_id, env).is_empty() {
            self.landing = None;
        }
    }

    pub(crate) fn leave_inspector(&mut self) {
        self.held.take_if(|h| !h.from_tools);
        self.seen = None;
    }

    pub(crate) fn send_pictures(
        &mut self,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
        to: impl Fn(&Chosen) -> Option<Picture>,
    ) -> ActionsOut {
        let mut out = ActionsOut::default();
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
        let at = env.timeline_pos;
        let changes: Vec<(ClipId, PictureChange)> = list
            .iter()
            .filter_map(|(id, from, to)| picture_change(from, to).map(|c| (*id, c)))
            .collect();
        if changes.is_empty() {
            return out;
        }
        out.end_picture_wheel = true;
        out.push_batch(merged_picture(at, changes));
        self.landing = Some(Landing {
            since: Instant::now(),
            pictures: list,
        });
        out
    }

    pub(crate) fn clear_pictures(&mut self, chosen: &[Chosen], tool: PictureTool) -> ActionsOut {
        let mut out = ActionsOut::default();
        let used: Vec<&Chosen> = chosen.iter().filter(|c| uses(&c.shown, tool)).collect();
        if used.is_empty() {
            return out;
        }
        let ids: Vec<ClipRef> = used.iter().map(|c| ClipRef::Id(c.id)).collect();
        out.end_picture_wheel = true;
        out.cancel_viewer_landing = true;
        out.send
            .push(Request::Picture(PictureCommand::PictureClear {
                clips: OneOrMany::Many(ids),
                tool: Some(tool),
            }));
        self.landing = Some(Landing {
            since: Instant::now(),
            pictures: used
                .iter()
                .map(|c| (c.id, c.stored.clone(), cleared(&c.shown, tool)))
                .collect(),
        });
        out
    }

    pub(crate) fn send_volume(
        &mut self,
        sounds: &[Sound],
        to: f64,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let to = to.clamp(*GAIN.start(), *GAIN.end());
        let from: Vec<(ClipId, f64)> = sounds
            .iter()
            .filter(|s| s.gain != to)
            .map(|s| (s.id, s.stored))
            .collect();
        if from.is_empty() {
            return None;
        }
        let clips = OneOrMany::Many(from.iter().map(|(id, _)| ClipRef::Id(*id)).collect());
        let at = env.timeline_pos;
        let mut cmd = ClipSet::new(clips);
        cmd.gain_db = Some(to);
        cmd.at = Some(TimeSpec::Frames(at));
        self.gained = Some(Gained {
            since: Instant::now(),
            from,
            to,
        });
        Some(Request::Edit(EditCommand::ClipSet(cmd)))
    }

    pub(crate) fn send_pan(
        &self,
        sounds: &[Sound],
        to: f64,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let to = to.clamp(*PAN.start(), *PAN.end());
        let ids: Vec<ClipRef> = sounds
            .iter()
            .filter(|s| s.pan != to)
            .map(|s| ClipRef::Id(s.id))
            .collect();
        (!ids.is_empty()).then(|| {
            let at = env.timeline_pos;
            let mut cmd = ClipSet::new(OneOrMany::Many(ids));
            cmd.pan = Some(to);
            cmd.at = Some(TimeSpec::Frames(at));
            Request::Edit(EditCommand::ClipSet(cmd))
        })
    }

    pub(crate) fn step_key(
        &self,
        sheet_id: &SheetId,
        key: Key,
        dir: i64,
        lists: Lists<'_>,
        env: &ActionsEnv<'_>,
    ) -> Option<i64> {
        let at = env.timeline_pos;
        let p = env.project?;
        let c = key_clips(key, lists)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))?;
        let times = key_times(c, key)
            .into_iter()
            .filter(|t| key != Key::Speed || (c.start..c.end()).contains(t));
        next_key(times, at, dir)
    }

    pub(crate) fn toggle_key(
        &self,
        sheet_id: &SheetId,
        key: Key,
        lists: Lists<'_>,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let param = param_key(key)?;
        let at = env.timeline_pos;
        let p = env.project?;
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
            Some(Request::Picture(PictureCommand::KeyframesRemove {
                target: KeyframesPick {
                    clips: OneOrMany::Many(keyed),
                    param,
                    frames: None,
                    at: Some(OneOrMany::One(TimeSpec::Frames(at))),
                },
            }))
        } else if !ids.is_empty() {
            let clips = OneOrMany::Many(
                ids.into_iter()
                    .map(|id| HolderRef::Clip(ClipRef::Id(id)))
                    .collect(),
            );
            let mut cmd = KeyframesAdd::new(clips);
            cmd.param = param;
            cmd.at = Some(TimeSpec::Frames(at));
            Some(Request::Picture(PictureCommand::KeyframesAdd(cmd)))
        } else {
            None
        }
    }

    pub(crate) fn ease_key(
        &self,
        sheet_id: &SheetId,
        key: Key,
        ease: Ease,
        chosen: &[Chosen],
        sounds: &[Sound],
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let param = param_key(key)?;
        let at = env.timeline_pos;
        let p = env.project?;
        let ids: Vec<ClipId> = match key {
            Key::Volume | Key::Pan => sounds.iter().map(|s| s.id).collect(),
            Key::Picture(_) => chosen.iter().map(|c| c.id).collect(),
            Key::Center(_) => chosen.iter().take(1).map(|c| c.id).collect(),
            _ => return None,
        };
        let clips: Vec<HolderRef> = ids
            .into_iter()
            .filter(|&id| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| key_times(c, key).contains(&at))
            })
            .map(|id| HolderRef::Clip(ClipRef::Id(id)))
            .collect();
        (!clips.is_empty()).then(|| {
            let mut cmd = KeyframesSet::new(KeyframesPick {
                clips: OneOrMany::Many(clips),
                param,
                frames: None,
                at: Some(OneOrMany::One(TimeSpec::Frames(at))),
            });
            cmd.ease = Some(ease);
            Request::Picture(PictureCommand::KeyframesSet(cmd))
        })
    }

    pub(crate) fn reset_channel(
        &self,
        field: Field,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Vec<Request> {
        let Some(v) = field.channel() else {
            return Vec::new();
        };
        let keyed: Vec<HolderRef> = chosen
            .iter()
            .filter(|c| c.stored.has_keys(v))
            .map(|c| HolderRef::Clip(ClipRef::Id(c.id)))
            .collect();
        let at = env.timeline_pos;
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
        commands
    }

    pub(crate) fn put(
        &mut self,
        key: Key,
        value: f64,
        (chosen, sounds, paced): Lists<'_>,
        env: &ActionsEnv<'_>,
    ) -> ActionsOut {
        match key {
            Key::Picture(f) => self.send_pictures(chosen, env, |c| {
                Some(f.put_at(&c.shown, &c.shape, value, Some(c.frame)))
            }),
            Key::Effect(n, v, axis) => ActionsOut {
                send: self
                    .send_knob(chosen, (n, v, axis), value, env)
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
            Key::Node(..) | Key::Part(..) => ActionsOut::default(),
            Key::Center(axis) => ActionsOut {
                send: self
                    .send_center(axis, value, chosen, env)
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
            Key::Volume => ActionsOut {
                send: self.send_volume(sounds, value, env).into_iter().collect(),
                ..Default::default()
            },
            Key::Pan => ActionsOut {
                send: self.send_pan(sounds, value, env).into_iter().collect(),
                ..Default::default()
            },
            Key::Speed if Speed::freezes(value / 100.0) && !paced.iter().any(|c| c.ramped) => {
                ActionsOut {
                    send: vec![self.send_freeze(paced, value / 100.0, env)],
                    ..Default::default()
                }
            }
            Key::Speed => self.send_percent(env, paced, None, |_| value),
            Key::Rate => self.send_percent(env, paced, None, |c| value / c.rate * 100.0),
            Key::Length => {
                let frames = value.round().max(1.0);
                self.send_percent(env, paced, Some(frames as i64), |c| {
                    c.shown.1 as f64 * c.shown.0.abs() / frames * 100.0
                })
            }
        }
    }

    pub(crate) fn send_center(
        &self,
        axis: Axis,
        value: f64,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let c = chosen.first()?;
        let mut settings = GeneratorSettings::default();
        match axis {
            Axis::X => settings.center_x = Some(value),
            Axis::Y => settings.center_y = Some(value),
        }
        let at = env.timeline_pos;
        Some(Request::Picture(PictureCommand::GeneratorsSet {
            clip: ClipRef::Id(c.id),
            settings,
            at: Some(TimeSpec::Frames(at)),
        }))
    }

    pub(crate) fn reset_center(
        &self,
        sheet_id: &SheetId,
        axis: Axis,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
    ) -> Vec<Request> {
        let key = Key::Center(axis);
        let (Some(c), Some(param)) = (chosen.first(), param_key(key)) else {
            return Vec::new();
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
        let keyed = env.project.cloned().and_then(|p| {
            p.clip(sheet_id, c.id)
                .map(|clip| !key_times(clip, key).is_empty())
        });
        if keyed == Some(true) {
            let mut target = KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
            target.param = param;
            vec![
                Request::Picture(PictureCommand::KeyframesRemove { target }),
                plain,
            ]
        } else {
            vec![plain]
        }
    }

    pub(crate) fn valid_pinned_clip(
        &self,
        sheet_id: &SheetId,
        env: &ActionsEnv<'_>,
    ) -> Option<ClipId> {
        let id = self.pinned?;
        env.project
            .map(std::sync::Arc::as_ref)?
            .clip(sheet_id, id)
            .map(|_| id)
    }

    pub(crate) fn prune_pinned(&mut self, sheet_id: &SheetId, env: &ActionsEnv<'_>) {
        if self.pinned.is_some() && self.valid_pinned_clip(sheet_id, env).is_none() {
            self.pinned = None;
            self.seen = None;
        }
    }

    pub(crate) fn pin_inspector(
        &mut self,
        sheet_id: &SheetId,
        clip: Option<ClipId>,
        env: &ActionsEnv<'_>,
    ) -> ActionsOut {
        let mut out = ActionsOut::default();
        self.pinned = clip.filter(|&id| {
            env.project
                .map(std::sync::Arc::as_ref)
                .is_some_and(|p| p.clip(sheet_id, id).is_some())
        });
        self.seen = None;
        if let Some(pinned) = self.pinned {
            self.audio_track = None;
            out.close_cue_form = true;
            out.close_track_form = true;
            if self
                .title_dialog
                .as_ref()
                .is_some_and(|d| d.clip() != pinned)
            {
                out.close_title_form = true;
            }
        }
        out
    }
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn audio_track(&self) -> Option<vidcut_project::model::TrackId> {
        self.audio_track
    }
}

fn effect_moved(was: &[Effect], now: &[Effect], (k, n): (usize, usize)) -> Option<usize> {
    let e = was.get(n)?;
    match now.len().cmp(&was.len()) {
        std::cmp::Ordering::Greater if n >= k => Some(n + now.len() - was.len()),
        std::cmp::Ordering::Less if n == k => None,
        std::cmp::Ordering::Less if n > k => Some(n - 1),
        std::cmp::Ordering::Equal if *e != now[n] && shuffled(was, now) => {
            now.iter().position(|x| x == e)
        }
        _ => Some(n),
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

    pub(super) fn keyer_op(
        &self,
        (clip, n): (Option<ClipId>, usize),
        k: &Keyer,
    ) -> Option<QualifierPickOp> {
        match self.keyer_pick {
            Some((id, at, op)) if Some(id) == clip && at == n => Some(op),
            _ => k.strokes.is_empty().then_some(QualifierPickOp::Pick),
        }
    }

    pub(crate) fn keyer_picks(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
        (clip, n, k): (ClipId, usize, &Keyer),
    ) -> (bool, Option<Request>) {
        let Some(op) = self.keyer_op((Some(clip), n), k) else {
            self.keyer_drag = None;
            return (false, None);
        };
        strokes::paint_strokes(ui, picture, &k.strokes);
        let drawn = strokes::stroke_drawn(ui, resp, picture, &mut self.keyer_drag, op);
        let send = drawn.map(|(places, used)| {
            if op == QualifierPickOp::Pick {
                self.keyer_pick = None;
            }
            Request::Picture(PictureCommand::EffectsPick(EffectsPick {
                clip: ClipRef::Id(clip),
                effect: n,
                at: None,
                place: None,
                places,
                op: used,
            }))
        });
        (true, send)
    }

    pub(super) fn settle_effects(&mut self, chosen: &[Chosen]) {
        let seen = self.effects_seen.take();
        let [c] = chosen else {
            self.effect_picked = None;
            self.keyer_pick = None;
            return;
        };
        self.keyer_pick.take_if(|(id, ..)| *id != c.id);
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
        self.keyer_pick = (self.keyer_pick)
            .and_then(|(id, n, op)| Some((id, effect_moved(&was, now, (k, n))?, op)));
        let picked = self.effect_picked.filter(|&p| p < was.len());
        match now.len().cmp(&was.len()) {
            std::cmp::Ordering::Greater => {
                self.tab = Tab::Effects;
                self.effect_picked = Some(k);
                self.effect_shut = false;
            }
            std::cmp::Ordering::Less if picked == Some(k) => {
                self.effect_picked = first;
                self.effect_shut = false;
            }
            _ => {
                if let Some(p) = picked {
                    self.effect_picked = effect_moved(&was, now, (k, p));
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
