use eframe::egui::{self, Color32};
use vidcut_commands::{ProjectCommand, ProjectSet, Request, SoundCommand, TrackOrVcaRef};
use vidcut_project::automation::{Move, OnStop, Param, Point, RecordMode, Touch, line_at};
use vidcut_project::model::SheetId;
use vidcut_project::model::{OpenCompound, Project, TimelineId, TrackOrVca};
use vidcut_project::time::TimeSpec;

use crate::controls::theme;
use vidcut_project::lookup;
use vidcut_project::lookup::automation::Strip;
use vidcut_project::lookup::recording::Pass;

type Owner = (std::path::PathBuf, Option<TimelineId>, Vec<OpenCompound>);

#[derive(Debug, Default)]
pub(crate) struct Recorder {
    moves: Vec<Move>,
    holding: Vec<(TrackOrVca, Param, egui::Id)>,
    last: Option<i64>,
    heard: Vec<(TrackOrVca, f64)>,
    owner: Option<Owner>,
}

pub(crate) struct Recorded {
    pub(crate) value: Option<f64>,
    pub(crate) trim: bool,
    pub(super) writing: bool,
}

impl Recorded {
    pub(crate) fn color(&self) -> Option<Color32> {
        match (self.writing, self.trim) {
            (true, _) => Some(theme::RECORDING),
            (false, true) => Some(theme::TRIM),
            (false, false) => None,
        }
    }
}

impl Recorder {
    fn of(&self, track: &TrackOrVca, param: Param) -> Vec<&Move> {
        (self.moves.iter())
            .filter(|m| &m.track == track && m.param == param)
            .collect()
    }

    pub(super) fn hold(
        &mut self,
        source: egui::Id,
        track: &TrackOrVca,
        param: Param,
        now: i64,
        value: Option<f64>,
    ) {
        let key = (*track, param, source);
        let held_by_source = self.holding.contains(&key);
        let held_any = (self.holding.iter()).any(|(t, p, _)| t == track && *p == param);
        let last = (self.moves.iter_mut().rev()).find(|m| &m.track == track && m.param == param);
        match (value, last) {
            (Some(v), Some(m)) if held_any || m.release.is_some_and(|r| r >= now) => {
                m.release = None;
                match m.points.last_mut() {
                    Some(k) if k.frame >= now => k.value = v,
                    _ => m.points.push(Point {
                        frame: now,
                        value: v,
                    }),
                }
                if !held_by_source {
                    self.holding.push(key);
                }
            }
            (Some(v), _) => {
                self.moves.push(Move {
                    track: *track,
                    param,
                    points: vec![Point {
                        frame: now,
                        value: v,
                    }],
                    release: None,
                });
                self.holding.push(key);
            }
            (None, Some(m)) if held_by_source => {
                self.holding.retain(|k| *k != key);
                let still = (self.holding.iter()).any(|(t, p, _)| t == track && *p == param);
                if !still {
                    let end = m.points.last().map_or(now, |k| k.frame.max(now));
                    m.release = Some(end);
                }
            }
            (None, _) => {}
        }
    }

    pub(super) fn click(&mut self, track: &TrackOrVca, param: Param, now: i64, value: f64) {
        self.hold(egui::Id::NULL, track, param, now, Some(value));
        self.hold(egui::Id::NULL, track, param, now, None);
    }

    #[cfg(test)]
    pub(super) fn moves(&self) -> &[Move] {
        &self.moves
    }
}

type OwnerRef<'a> = (&'a std::path::Path, Option<TimelineId>, &'a [OpenCompound]);

pub(crate) struct PassEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) owner: Option<OwnerRef<'a>>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) playing: bool,
    pub(crate) speed: f64,
    pub(crate) position: i64,
    pub(crate) glide_ms: u32,
}

pub(crate) fn pass_frame(playing: bool, speed: f64, position: i64) -> Option<i64> {
    (playing && speed > 0.0).then_some(position)
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn follow_pass(&mut self, env: &PassEnv<'_>) -> Vec<Request> {
        let mut out = Vec::new();
        let cur = self
            .recording
            .owner
            .as_ref()
            .map(|(path, tl, cmp)| (path.as_path(), *tl, cmp.as_slice()));
        if cur != env.owner {
            let owner = env
                .owner
                .map(|(path, tl, cmp)| (path.to_path_buf(), tl, cmp.to_vec()));
            if self.recording.moves.is_empty() {
                self.recording.owner = owner;
            } else {
                self.recording = Recorder {
                    owner,
                    ..Default::default()
                };
            }
        }
        let now = pass_frame(env.playing, env.speed, env.position);
        match (now, self.recording.last) {
            (Some(now), Some(last)) if now < last => {
                out.extend(self.end_pass(env, last));
            }
            (None, Some(last)) => {
                out.extend(self.end_pass(env, env.position.max(last)));
            }
            _ => {}
        }
        self.recording.last = now;
        if let Some(now) = now {
            out.extend(self.hear_pass(env, now));
        }
        out
    }

    fn end_pass(&mut self, env: &PassEnv<'_>, stop: i64) -> Vec<Request> {
        let mut out = Vec::new();
        self.recording.holding.clear();
        let moves = std::mem::take(&mut self.recording.moves);
        let heard = std::mem::take(&mut self.recording.heard);
        let Some(p) = env.project else {
            return out;
        };
        let moves: Vec<Move<TrackOrVcaRef>> = (moves.into_iter())
            .filter(|m| {
                Strip::of(p, env.sheet_id, m.track)
                    .is_some_and(|s| lookup::recording::latched(p, s, m.param).is_ok())
            })
            .map(|m| Move {
                track: match m.track {
                    TrackOrVca::Track(id) => id.into(),
                    TrackOrVca::Vca(id) => id.into(),
                },
                param: m.param,
                points: m.points,
                release: m.release,
            })
            .collect();
        if !moves.is_empty() {
            out.push(Request::Sound(SoundCommand::AutomationRecord {
                stop: Some(TimeSpec::Frames(stop)),
                moves,
            }));
            return out;
        }
        for (track, _) in heard {
            match track {
                TrackOrVca::Track(id) => {
                    if let Some(t) = p.tracks(env.sheet_id).by_id(id) {
                        let level = p.fader_db(t);
                        out.push(Request::Sound(SoundCommand::MixerPreview {
                            strip: id.into(),
                            volume_db: level,
                        }));
                    }
                }
                TrackOrVca::Vca(id) => {
                    if let Some(v) = p.vca(id) {
                        let at = env.position as f64;
                        let own = p
                            .followed_vca(v)
                            .at(Param::Fader, at)
                            .unwrap_or(v.volume_db);
                        let above = p.vca_level_at(v.vca, at).volume_db;
                        out.push(Request::Sound(SoundCommand::MixerPreview {
                            strip: id.into(),
                            volume_db: own + above,
                        }));
                    }
                }
            }
        }
        out
    }

    fn written_line(
        &self,
        p: &Project,
        glide_ms: u32,
        strip: Strip<'_>,
        param: Param,
        now: i64,
    ) -> Option<Vec<Point>> {
        let moves = self.recording.of(&strip.id(), param);
        if moves.is_empty() {
            return None;
        }
        let latch = lookup::recording::latched(p, strip, param).ok()?;
        let pass = Pass::of(p, glide_ms);
        let (points, _) =
            lookup::recording::written(strip, param, &moves, &pass, latch, now).ok()?;
        Some(points)
    }

    fn hear_pass(&mut self, env: &PassEnv<'_>, now: i64) -> Vec<Request> {
        let mut out = Vec::new();
        let Some(p) = env.project else {
            return out;
        };
        let mut tracks: Vec<TrackOrVca> = self.recording.moves.iter().map(|m| m.track).collect();
        tracks.sort();
        tracks.dedup();
        let at = now as f64;
        let mut levels = Vec::new();
        for track in tracks {
            let silent = *vidcut_project::fader::FADER.start();
            let Some(strip) = Strip::of(p, env.sheet_id, track) else {
                continue;
            };
            let (fader, above) = match strip {
                Strip::Track(t) => {
                    let fader = p.followed(t).at(Param::Fader, at).unwrap_or(t.volume_db);
                    (fader, p.fader_db(t) - fader)
                }
                Strip::Vca(v) => {
                    let fader = p.followed_vca(v).at(Param::Fader, at);
                    let above = p.vca_level_at(v.vca, at).volume_db;
                    (fader.unwrap_or(v.volume_db), above)
                }
            };
            let written = |param: Param| {
                let points = self.written_line(p, env.glide_ms, strip, param, now)?;
                line_at(&points, param.ramp(), at)
            };
            let line = written(Param::Fader).unwrap_or(fader);
            let muted = written(Param::Mute) == Some(1.0);
            let level = match muted || vidcut_project::fader::fader_silent(line) {
                true => silent,
                false => line + above,
            };
            levels.push((track, level));
        }
        for (track, level) in levels {
            if (self.recording.heard.iter()).any(|(t, l)| *t == track && *l == level) {
                continue;
            }
            self.recording.heard.retain(|(t, _)| *t != track);
            self.recording.heard.push((track, level));
            let strip = match track {
                TrackOrVca::Track(id) => id.into(),
                TrackOrVca::Vca(id) => id.into(),
            };
            out.push(Request::Sound(SoundCommand::MixerPreview {
                strip,
                volume_db: level,
            }));
        }
        out
    }

    pub(crate) fn recorded<'a>(
        &self,
        p: &Project,
        (glide_ms, now): (u32, i64),
        strip: impl Into<Strip<'a>>,
        param: Param,
    ) -> Option<Recorded> {
        let strip = strip.into();
        let latch = lookup::recording::latched(p, strip, param).ok()?;
        let pass = Pass::of(p, glide_ms);
        let trim = pass.trims(param);
        let id = strip.id();
        let moves = self.recording.of(&id, param);
        if moves.is_empty() {
            return Some(Recorded {
                value: trim.then_some(0.0),
                trim,
                writing: false,
            });
        }
        let line = match trim {
            true => (&[][..], 0.0),
            false => (strip.automation().points(param), strip.own(param)),
        };
        let (points, (a, z)) =
            lookup::recording::lines(&strip.label(), line, param, &moves, &pass, latch, now)
                .ok()?;
        Some(Recorded {
            value: line_at(&points, param.ramp(), now as f64),
            trim,
            writing: now >= a && z.is_none_or(|z| now <= z),
        })
    }

    pub(crate) fn recording_points(
        &self,
        p: &Project,
        (playing, speed, position, glide_ms): (bool, f64, i64, u32),
        strip: Strip<'_>,
        param: Param,
    ) -> Option<Vec<Point>> {
        pass_frame(playing, speed, position)?;
        self.written_line(p, glide_ms, strip, param, position)
    }
}

pub(crate) fn recording_menu(ui: &mut egui::Ui, p: &Project) -> (egui::Response, Option<Request>) {
    let s = &p.settings;
    let mut set: Option<ProjectSet> = None;
    let r = ui.menu_button("Recording", |ui| {
        for (m, name) in [(RecordMode::Write, "Write"), (RecordMode::Trim, "Trim")] {
            if ui.radio(s.automation_mode == m, name).clicked() {
                set = Some(ProjectSet {
                    automation_mode: Some(m),
                    ..ProjectSet::default()
                });
            }
        }
        ui.separator();
        ui.label(theme::dim("Touch"));
        for (m, name) in [
            (Touch::Off, "Off"),
            (Touch::Latch, "Latch"),
            (Touch::Snap, "Snap"),
            (Touch::SnapLatch, "Snap Latch"),
        ] {
            if ui.radio(s.automation_touch == m, name).clicked() {
                set = Some(ProjectSet {
                    automation_touch: Some(m),
                    ..ProjectSet::default()
                });
            }
        }
        ui.separator();
        ui.label(theme::dim("On Stop"));
        for (m, name) in [
            (OnStop::Event, "Event"),
            (OnStop::Hold, "Hold"),
            (OnStop::Return, "Return"),
        ] {
            if ui.radio(s.automation_on_stop == m, name).clicked() {
                set = Some(ProjectSet {
                    automation_on_stop: Some(m),
                    ..ProjectSet::default()
                });
            }
        }
        ui.separator();
        ui.label(theme::dim("Enables"));
        for param in Param::ALL {
            let mut on = s.automation_enables.contains(&param);
            if ui.checkbox(&mut on, param.title()).clicked() {
                let list: Vec<Param> = (Param::ALL.into_iter())
                    .filter(|x| match *x == param {
                        true => on,
                        false => s.automation_enables.contains(x),
                    })
                    .collect();
                set = Some(ProjectSet {
                    automation_enables: Some(list),
                    ..ProjectSet::default()
                });
            }
        }
    });
    (
        r.response,
        set.map(|v| Request::Project(ProjectCommand::ProjectSet(v))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_hold_tracks_release_per_control_source() {
        let mut rec = Recorder::default();
        let mixer = egui::Id::unique("mixer-vca");
        let header = egui::Id::unique("header-vca");
        let vca1 = TrackOrVca::Vca(vidcut_project::model::FIRST_VCA);
        rec.hold(mixer, &vca1, Param::Fader, 10, Some(-3.0));
        rec.hold(header, &vca1, Param::Fader, 10, None);
        rec.hold(mixer, &vca1, Param::Fader, 11, Some(-6.0));
        assert_eq!(rec.moves.len(), 1);
        assert_eq!(rec.moves[0].release, None);
        assert_eq!(
            rec.moves[0].points,
            vec![
                Point {
                    frame: 10,
                    value: -3.0
                },
                Point {
                    frame: 11,
                    value: -6.0
                },
            ]
        );
        rec.hold(mixer, &vca1, Param::Fader, 12, None);
        assert_eq!(rec.moves[0].release, Some(12));
    }
}
