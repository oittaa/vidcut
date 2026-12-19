use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use vidcut_commands::Envelope;
use vidcut_core::{Editor, History};
use vidcut_engine::env::AvEnv;
use vidcut_project::fingerprint;
use vidcut_project::model::{ClipId, MediaId, Project, TrackKind};

use super::{CLIPS, Dice};

pub const TITLES: usize = 900;
const COMPOUNDS: usize = 40;
const MARKERS: usize = 300;
const SUBTITLES: usize = 2000;
const CLOCK: [&str; 2] = ["edited", "grade_modified"];

struct Seen {
    id: ClipId,
    track: String,
    media: Option<MediaId>,
    start: i64,
    duration: i64,
}

struct Mix {
    editor: Editor,
    env: AvEnv,
    dice: Dice,
}

impl Mix {
    fn run(&mut self, method: &str, params: Value) -> Result<Value> {
        let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
        self.editor
            .apply(
                Envelope::new(request),
                &vidcut_core::editor::EditSettings::default(),
                &self.env,
                None,
            )
            .map(|done| done.result_public_json())
            .map_err(|e| anyhow!("{method}: {}", e.message))
    }

    fn batch(&mut self, commands: Vec<(&str, Value)>) -> Result<()> {
        let commands: Vec<Value> = (commands.into_iter())
            .map(|(method, params)| json!({ "method": method, "params": params }))
            .collect();
        self.run("apply", json!({ "commands": commands }))?;
        Ok(())
    }

    fn some(&mut self, kind: TrackKind, percent: u64) -> Vec<Seen> {
        let tracks = self
            .editor
            .project()
            .tracks(&self.editor.project().open_sheet())
            .iter();
        let clips: Vec<Seen> = tracks
            .filter(|t| t.kind == kind)
            .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
            .filter(|(_, c)| c.compound().is_none())
            .map(|(t, c)| Seen {
                id: c.id,
                track: t.place(),
                media: c.media(),
                start: c.start,
                duration: c.duration,
            })
            .collect();
        (clips.into_iter())
            .filter(|_| self.dice.below(100) < percent)
            .collect()
    }

    fn ids(&mut self, kind: TrackKind, percent: u64) -> Vec<ClipId> {
        let clips = self.some(kind, percent).into_iter();
        clips.map(|c| c.id).collect()
    }

    fn compounds(&mut self) -> Result<()> {
        for k in 0..COMPOUNDS {
            let clips = self
                .editor
                .project()
                .tracks(&self.editor.project().open_sheet())
                .at(0)
                .clips;
            let at = (k + 1) * clips.len() / (COMPOUNDS + 1);
            let held = [clips.at(at).id, clips.at(at + 1).id];
            self.run("edit.compound", json!({ "clips": held }))?;
        }
        Ok(())
    }

    fn keys(&mut self, kind: TrackKind, percent: u64, keys: &[(&str, &[Value])]) -> Result<()> {
        let mut commands = Vec::new();
        for c in self.some(kind, percent) {
            for (param, values) in keys {
                for (k, value) in (1..).zip(*values) {
                    let at = c.start + c.duration * k / (values.len() as i64 + 1);
                    commands.push((
                        "keyframes.add",
                        json!({ "clips": [c.id], "param": param, "at": at, "value": value }),
                    ));
                }
            }
        }
        self.batch(commands)
    }

    fn all(&mut self) -> Result<()> {
        use TrackKind::{Audio, Video};
        self.compounds()?;
        for speed in [1.5, 2.0, -1.0] {
            let clips = self.ids(Video, 1);
            let params = json!({ "clips": clips, "speed": speed, "ripple": false });
            self.run("edit.change_speed", params)?;
        }
        for (percent, transition) in [
            (12, json!({ "type": "dissolve" })),
            (2, json!({ "type": "dip_to_color", "color": "#000000" })),
            (2, json!({ "type": "wipe" })),
        ] {
            let clips = self.ids(Video, percent);
            let params = json!({ "clips": clips, "length": 16, "transition": transition });
            self.run("edit.dissolve", params)?;
        }
        let clips = self.ids(Audio, 25);
        let fades =
            json!({ "clips": clips, "fade_in": { "frames": 8 }, "fade_out": { "frames": 16 } });
        self.run("clip.batch_fades", fades)?;
        for (percent, gain) in [(20, -6.0), (10, 3.0)] {
            let clips = self.ids(Audio, percent);
            self.run("clip.set", json!({ "clips": clips, "gain_db": gain }))?;
        }
        let volume = [json!(-3), json!(-18), json!(-18), json!(0)];
        self.keys(Audio, 5, &[("volume", &volume)])?;
        for (percent, look) in [
            (
                15,
                json!({ "zoom": 1.2, "position": [0.55, 0.45], "scaling": "fill" }),
            ),
            (5, json!({ "opacity": 0.6 })),
            (3, json!({ "crop_left": 0.1, "crop_right": 0.1 })),
        ] {
            let clips = self.ids(Video, percent);
            let mut params = look;
            params["clips"] = json!(clips);
            self.run("picture.set", params)?;
        }
        let moves = [json!([0.5, 0.5]), json!([0.6, 0.45])];
        self.keys(
            Video,
            3,
            &[("zoom", &[json!(1.0), json!(1.3)]), ("position", &moves)],
        )?;
        for (percent, look) in [
            (30, json!({ "saturation": 60.0, "contrast": 1.1 })),
            (20, json!({ "temp": 300.0, "lift": [0.0, 0.01, 0.02, 0.0] })),
        ] {
            let clips = self.ids(Video, percent);
            let mut params = look;
            params["clips"] = json!(clips);
            self.run("grade.set", params)?;
        }
        for color in ["orange", "teal", "violet"] {
            let clips = self.ids(Video, 4);
            self.run("clip.set", json!({ "clips": clips, "color": color }))?;
        }
        let clips = self.ids(Video, 1);
        self.run("clip.set", json!({ "clips": clips, "enabled": false }))?;
        self.effects()?;
        self.shared_grades()?;
        self.layers()?;
        self.markers()?;
        self.texts()?;
        self.second_timeline()
    }

    fn effects(&mut self) -> Result<()> {
        for (percent, kind) in [(3, "vignette"), (2, "gaussian_blur")] {
            let clips = self.ids(TrackKind::Video, percent);
            self.run("effects.add", json!({ "clips": clips, "kind": kind }))?;
        }
        let clips = self.ids(TrackKind::Audio, 4);
        let bands = json!([{ "band": 2, "on": true, "gain": 4.0 }]);
        let equalizer = json!({ "on": true, "bands": bands });
        self.run(
            "clip.set",
            json!({ "clips": clips, "equalizer": equalizer }),
        )?;
        Ok(())
    }

    fn shared_grades(&mut self) -> Result<()> {
        for (name, look) in [
            ("Day", json!({ "temp": 200.0 })),
            ("Night", json!({ "contrast": 1.2 })),
            ("Studio", json!({ "saturation": 40.0 })),
        ] {
            let clips = self.ids(TrackKind::Video, 3);
            self.run("color_group.add", json!({ "clips": clips, "name": name }))?;
            let mut params = look;
            params["clips"] = json!([clips[0]]);
            params["group"] = json!("post");
            self.run("grade.set", params)?;
        }
        let clips = self.ids(TrackKind::Video, 1);
        let (first, others) = clips
            .split_first()
            .context("no clips on the video tracks")?;
        let made = self.run("grade.share", json!({ "clip": first, "node": 1 }))?;
        let copies = others.iter().map(|clip| {
            let params = json!({ "clip": clip, "node": 1, "shared": made["shared"] });
            ("grade.shared.add", params)
        });
        self.batch(copies.collect())
    }

    fn layers(&mut self) -> Result<()> {
        let clips = self.some(TrackKind::Audio, 1).into_iter();
        let sounds = clips.map(|c| {
            let params = json!({
                "media": c.media,
                "range": "100f..160f",
                "at": c.start + c.duration / 2,
                "track": c.track,
                "audio_only": true,
                "layered": true,
                "use_marks": false,
            });
            ("edit.overwrite", params)
        });
        self.batch(sounds.collect())
    }

    fn second_timeline(&mut self) -> Result<()> {
        let open = self.editor.project().timelines[0].id;
        self.run("timeline.duplicate", json!({}))?;
        self.run("timeline.open", json!({ "timeline": open }))?;
        Ok(())
    }

    fn markers(&mut self) -> Result<()> {
        let end = self
            .editor
            .project()
            .end(&self.editor.project().open_sheet());
        let mut commands = Vec::new();
        for k in 0..MARKERS {
            let at = end * k as i64 / MARKERS as i64;
            commands.push((
                "markers.add",
                json!({ "at": at, "name": format!("Scene {k}"), "color": "blue" }),
            ));
        }
        for c in self.some(TrackKind::Video, 2) {
            let at = c.start + c.duration / 2;
            commands.push((
                "markers.add",
                json!({ "clip": c.id, "at": at, "name": "Check", "color": "red" }),
            ));
        }
        self.batch(commands)
    }

    fn texts(&mut self) -> Result<()> {
        let end = self
            .editor
            .project()
            .end(&self.editor.project().open_sheet());
        let mut commands = vec![("track.add", json!({ "kind": "video", "count": 1 }))];
        let tracks = self
            .editor
            .project()
            .tracks(&self.editor.project().open_sheet())
            .iter();
        let (videos, clips) = tracks.fold((0, 0), |(v, n), t| {
            (
                v + usize::from(t.kind == TrackKind::Video),
                n + t.every_clip().count(),
            )
        });
        let titles = CLIPS.saturating_sub(clips);
        for k in 0..titles {
            let at = end * k as i64 / titles as i64;
            let track = format!("V{}", videos + 1);
            commands.push((
                "titles.add",
                json!({ "text": format!("Title {k}"), "at": at, "duration": 72, "track": track }),
            ));
        }
        for k in 0..SUBTITLES {
            let at = end * k as i64 / SUBTITLES as i64;
            commands.push((
                "subtitles.add",
                json!({ "text": format!("What someone says, line {k}"), "at": at, "duration": 60 }),
            ));
        }
        self.batch(commands)
    }
}

pub fn dressed(p: Project, path: &Path) -> Result<Project> {
    let mut mix = Mix {
        editor: Editor::new(p, History::default()),
        env: AvEnv::for_project(path),
        dice: Dice(7),
    };
    mix.all()?;
    Ok(mix.editor.project().clone())
}

pub fn checksum(p: &Project) -> Result<String> {
    fn settle(v: &mut Value) {
        match v {
            Value::Object(map) => {
                map.retain(|k, _| !CLOCK.contains(&k.as_str()));
                map.values_mut().for_each(settle);
            }
            Value::Array(all) => all.iter_mut().for_each(settle),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(p)?;
    if let Value::Object(map) = &mut v {
        map.remove("media");
    }
    settle(&mut v);
    Ok(fingerprint::short_digest(&serde_json::to_vec(&v)?))
}

pub fn parts(p: &Project) -> String {
    let clips = || {
        p.tracks(&p.open_sheet())
            .iter()
            .flat_map(|t| t.every_clip())
    };
    let transitions: usize = p
        .tracks(&p.open_sheet())
        .iter()
        .map(|t| t.transitions.len())
        .sum();
    let count =
        |of: &dyn Fn(&vidcut_project::model::Clip) -> bool| clips().filter(|c| of(c)).count();
    let sound = |of: &dyn Fn(&vidcut_project::model::ClipAudio) -> bool| {
        count(&|c| c.audio.as_ref().is_some_and(of))
    };
    format!(
        "{} clips: {transitions} transitions, {} with a changed picture, {} with effects, {} in a \
         color group, {} titles, {} with a speed, {} compound clips; {} sounds with a fade, {} \
         with volume keyframes, {} with an equalizer, {} on a layer; {} markers, {} subtitles, {} \
         timelines",
        clips().count(),
        count(&|c| c.picture.is_some()),
        count(&|c| c.picture.as_ref().is_some_and(|x| !x.effects.is_empty())),
        count(&|c| c.color_group.is_some()),
        count(&|c| c.title().is_some()),
        count(&|c| c.video && c.speed.is_some()),
        count(&|c| c.video && c.compound().is_some()),
        sound(&|a| a.fade_in.is_some() || a.fade_out.is_some()),
        sound(&|a| !a.gain_keys.is_empty()),
        sound(&|a| a.equalizer.is_some()),
        clips().count()
            - p.tracks(&p.open_sheet())
                .iter()
                .map(|t| t.clips.len())
                .sum::<usize>(),
        p.markers(&p.open_sheet()).len() + clips().map(|c| c.markers.len()).sum::<usize>(),
        p.subtitles(&p.open_sheet())
            .iter()
            .map(|t| t.cues.len())
            .sum::<usize>(),
        p.timelines.len(),
    )
}
