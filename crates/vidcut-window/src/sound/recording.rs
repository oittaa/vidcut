use eframe::egui::{self, Color32};
use serde_json::json;
use vidcut_project::automation::{Move, OnStop, Param, Point, RecordMode, Touch, line_at};
use vidcut_project::model::{OpenCompound, Project, TrackView, Vca};

use crate::theme;
use crate::workspace::Workspace;
use vidcut_project::lookup;
use vidcut_project::lookup::recording::Pass;

type Owner = (std::path::PathBuf, Option<String>, Vec<OpenCompound>);

#[derive(Debug, Default)]
pub(crate) struct Recorder {
    moves: Vec<Move>,
    holding: Vec<(String, Param, egui::Id)>,
    last: Option<i64>,
    heard: Vec<(String, f64)>,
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
    fn of(&self, track: &str, param: Param) -> Vec<&Move> {
        (self.moves.iter())
            .filter(|m| m.track == track && m.param == param)
            .collect()
    }

    pub(crate) fn hold(
        &mut self,
        source: egui::Id,
        track: &str,
        param: Param,
        now: i64,
        value: Option<f64>,
    ) {
        let key = (track.to_string(), param, source);
        let held_by_source = self.holding.contains(&key);
        let held_any = (self.holding.iter()).any(|(t, p, _)| t == track && *p == param);
        let last = (self.moves.iter_mut().rev()).find(|m| m.track == track && m.param == param);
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
                    track: track.to_string(),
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

    pub(crate) fn click(&mut self, track: &str, param: Param, now: i64, value: f64) {
        self.hold(egui::Id::NULL, track, param, now, Some(value));
        self.hold(egui::Id::NULL, track, param, now, None);
    }

    #[cfg(test)]
    pub(super) fn moves(&self) -> &[Move] {
        &self.moves
    }
}

impl Workspace {
    pub(crate) fn pass_frame(&self) -> Option<i64> {
        let t = &self.snap.timeline;
        (t.playing && t.speed > 0.0).then_some(t.position)
    }

    fn pass(&self, p: &Project) -> Pass {
        Pass::of(p, self.snap.automation_glide_ms)
    }

    fn pass_owner(&self) -> Option<Owner> {
        let s = self.snap.project.as_ref()?;
        let p = &s.project;
        let timeline = p.timeline().map(|t| t.id.clone());
        Some((s.path.clone(), timeline, p.compound_path.clone()))
    }

    pub(crate) fn follow_pass(&mut self) {
        let owner = self.pass_owner();
        if self.sound.recording.moves.is_empty() {
            self.sound.recording.owner = owner;
        } else if self.sound.recording.owner != owner {
            self.sound.recording = super::recording::Recorder {
                owner,
                ..Default::default()
            };
        }
        let now = self.pass_frame();
        match (now, self.sound.recording.last) {
            (Some(now), Some(last)) if now < last => self.end_pass(last),
            (None, Some(last)) => self.end_pass(self.snap.timeline.position.max(last)),
            _ => {}
        }
        self.sound.recording.last = now;
        if let Some(now) = now {
            self.hear_pass(now);
        }
    }

    fn end_pass(&mut self, stop: i64) {
        self.sound.recording.holding.clear();
        let moves = std::mem::take(&mut self.sound.recording.moves);
        let heard = std::mem::take(&mut self.sound.recording.heard);
        let Some(p) = self.project_shared() else {
            return;
        };
        let moves: Vec<Move> = (moves.into_iter())
            .filter(|m| {
                p.track(&m.track)
                    .is_some_and(|t| lookup::recording::latched(&p, t, m.param).is_ok())
                    || p.vca(&m.track)
                        .is_some_and(|v| lookup::recording::latched_vca(&p, v, m.param).is_ok())
            })
            .collect();
        if !moves.is_empty() {
            let stop = format!("{stop}f");
            self.send("automation.record", json!({ "stop": stop, "moves": moves }));
            return;
        }
        for (track, _) in heard {
            if let Some(t) = p.track(&track) {
                let level = p.fader_db(t);
                self.send(
                    "mixer.preview",
                    json!({ "strip": track, "volume_db": level }),
                );
            } else if let Some(v) = p.vca(&track) {
                let at = self.snap.timeline.position as f64;
                let own = p
                    .followed_vca(v)
                    .at(Param::Fader, at)
                    .unwrap_or(v.volume_db);
                let above = p.vca_level_at(v.vca.as_deref(), at).volume_db;
                self.send(
                    "mixer.preview",
                    json!({ "strip": track, "volume_db": own + above }),
                );
            }
        }
    }

    fn written_line(
        &self,
        p: &Project,
        t: TrackView<'_>,
        param: Param,
        now: i64,
    ) -> Option<Vec<Point>> {
        let moves = self.sound.recording.of(&t.id, param);
        if moves.is_empty() {
            return None;
        }
        let latch = lookup::recording::latched(p, t, param).ok()?;
        let pass = self.pass(p);
        let (points, _) = lookup::recording::written(t, param, &moves, &pass, latch, now).ok()?;
        Some(points)
    }

    fn written_vca_line(&self, p: &Project, v: &Vca, param: Param, now: i64) -> Option<Vec<Point>> {
        let id = v.id();
        let moves = self.sound.recording.of(&id, param);
        if moves.is_empty() {
            return None;
        }
        let latch = lookup::recording::latched_vca(p, v, param).ok()?;
        let pass = self.pass(p);
        let (points, _) =
            lookup::recording::written_vca(v, param, &moves, &pass, latch, now).ok()?;
        Some(points)
    }

    fn hear_pass(&mut self, now: i64) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let mut tracks: Vec<String> = self
            .sound
            .recording
            .moves
            .iter()
            .map(|m| m.track.clone())
            .collect();
        tracks.sort();
        tracks.dedup();
        let at = now as f64;
        let mut levels = Vec::new();
        for track in tracks {
            let silent = *vidcut_project::fader::FADER.start();
            if let Some(t) = p.track(&track) {
                let fader = p.followed(t).at(Param::Fader, at).unwrap_or(t.volume_db);
                let written = (self.written_line(&p, t, Param::Fader, now))
                    .and_then(|points| line_at(&points, Param::Fader.ramp(), at))
                    .unwrap_or(fader);
                let muted = (self.written_line(&p, t, Param::Mute, now))
                    .and_then(|points| line_at(&points, Param::Mute.ramp(), at))
                    .is_some_and(|v| v == 1.0);
                let level = match muted || vidcut_project::fader::fader_silent(written) {
                    true => silent,
                    false => written - fader + p.fader_db(t),
                };
                levels.push((track, level));
            } else if let Some(v) = p.vca(&track) {
                let fader = p
                    .followed_vca(v)
                    .at(Param::Fader, at)
                    .unwrap_or(v.volume_db);
                let written = (self.written_vca_line(&p, v, Param::Fader, now))
                    .and_then(|points| line_at(&points, Param::Fader.ramp(), at))
                    .unwrap_or(fader);
                let muted = (self.written_vca_line(&p, v, Param::Mute, now))
                    .and_then(|points| line_at(&points, Param::Mute.ramp(), at))
                    .is_some_and(|m| m == 1.0);
                let above = p.vca_level_at(v.vca.as_deref(), at).volume_db;
                let level = match muted || vidcut_project::fader::fader_silent(written) {
                    true => silent,
                    false => written + above,
                };
                levels.push((track, level));
            }
        }
        for (track, level) in levels {
            if (self.sound.recording.heard.iter()).any(|(t, l)| *t == track && *l == level) {
                continue;
            }
            self.sound.recording.heard.retain(|(t, _)| *t != track);
            self.sound.recording.heard.push((track.clone(), level));
            self.send(
                "mixer.preview",
                json!({ "strip": track, "volume_db": level }),
            );
        }
    }

    pub(super) fn recorded(&self, p: &Project, t: TrackView<'_>, param: Param) -> Option<Recorded> {
        let latch = lookup::recording::latched(p, t, param).ok()?;
        let pass = self.pass(p);
        let trim = pass.trims(param);
        let moves = self.sound.recording.of(&t.id, param);
        let now = self.snap.timeline.position;
        if moves.is_empty() {
            return Some(Recorded {
                value: trim.then_some(0.0),
                trim,
                writing: false,
            });
        }
        let line = match trim {
            true => (&[][..], 0.0),
            false => (
                t.automation.points(param),
                lookup::automation::own_value(t.head, param),
            ),
        };
        let (points, (a, z)) =
            lookup::recording::lines(&t.id, line, param, &moves, &pass, latch, now).ok()?;
        Some(Recorded {
            value: line_at(&points, param.ramp(), now as f64),
            trim,
            writing: now >= a && z.is_none_or(|z| now <= z),
        })
    }

    pub(crate) fn recording_points(
        &self,
        p: &Project,
        t: TrackView<'_>,
        param: Param,
    ) -> Option<Vec<Point>> {
        self.pass_frame()?;
        self.written_line(p, t, param, self.snap.timeline.position)
    }

    pub(crate) fn recorded_vca(&self, p: &Project, v: &Vca, param: Param) -> Option<Recorded> {
        let latch = lookup::recording::latched_vca(p, v, param).ok()?;
        let pass = self.pass(p);
        let trim = pass.trims(param);
        let id = v.id();
        let moves = self.sound.recording.of(&id, param);
        let now = self.snap.timeline.position;
        if moves.is_empty() {
            return Some(Recorded {
                value: trim.then_some(0.0),
                trim,
                writing: false,
            });
        }
        let line = match trim {
            true => (&[][..], 0.0),
            false => (
                v.automation.points(param),
                lookup::automation::vca_own_value(v, param),
            ),
        };
        let (points, (a, z)) =
            lookup::recording::lines(&id, line, param, &moves, &pass, latch, now).ok()?;
        Some(Recorded {
            value: line_at(&points, param.ramp(), now as f64),
            trim,
            writing: now >= a && z.is_none_or(|z| now <= z),
        })
    }

    pub(crate) fn recording_vca_points(
        &self,
        p: &Project,
        v: &Vca,
        param: Param,
    ) -> Option<Vec<Point>> {
        self.pass_frame()?;
        self.written_vca_line(p, v, param, self.snap.timeline.position)
    }

    pub(crate) fn recording_menu(&mut self, ui: &mut egui::Ui, p: &Project) -> egui::Response {
        let s = &p.settings;
        let mut set = None;
        let r = ui.menu_button("Recording", |ui| {
            for (m, name) in [(RecordMode::Write, "Write"), (RecordMode::Trim, "Trim")] {
                if ui.radio(s.automation_mode == m, name).clicked() {
                    set = Some(json!({ "automation_mode": m }));
                }
            }
            ui.separator();
            ui.label(crate::workspace::dim("Touch"));
            for (m, name) in [
                (Touch::Off, "Off"),
                (Touch::Latch, "Latch"),
                (Touch::Snap, "Snap"),
                (Touch::SnapLatch, "Snap Latch"),
            ] {
                if ui.radio(s.automation_touch == m, name).clicked() {
                    set = Some(json!({ "automation_touch": m }));
                }
            }
            ui.separator();
            ui.label(crate::workspace::dim("On Stop"));
            for (m, name) in [
                (OnStop::Event, "Event"),
                (OnStop::Hold, "Hold"),
                (OnStop::Return, "Return"),
            ] {
                if ui.radio(s.automation_on_stop == m, name).clicked() {
                    set = Some(json!({ "automation_on_stop": m }));
                }
            }
            ui.separator();
            ui.label(crate::workspace::dim("Enables"));
            for param in Param::ALL {
                let mut on = s.automation_enables.contains(&param);
                if ui.checkbox(&mut on, param.title()).clicked() {
                    let list: Vec<Param> = (Param::ALL.into_iter())
                        .filter(|x| match *x == param {
                            true => on,
                            false => s.automation_enables.contains(x),
                        })
                        .collect();
                    set = Some(json!({ "automation_enables": list }));
                }
            }
        });
        if let Some(v) = set {
            self.send("project.set", v);
        }
        r.response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_hold_tracks_release_per_control_source() {
        let mut rec = Recorder::default();
        let mixer = egui::Id::unique("mixer-vca");
        let header = egui::Id::unique("header-vca");
        rec.hold(mixer, "VCA1", Param::Fader, 10, Some(-3.0));
        rec.hold(header, "VCA1", Param::Fader, 10, None);
        rec.hold(mixer, "VCA1", Param::Fader, 11, Some(-6.0));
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
        rec.hold(mixer, "VCA1", Param::Fader, 12, None);
        assert_eq!(rec.moves[0].release, Some(12));
    }
}
