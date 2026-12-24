use std::sync::Arc;
use std::time::{Duration, Instant};

use vidcut_plan::render::{RenderPlan, VideoPiece};
use vidcut_play::player::{self as engine, AudioOutput, PacedOutput, Played, PlaysOn};
use vidcut_render::screen::Decoder;

use crate::live::draw::ViewerHandle;
use vidcut_bridge::{PlayerId, PlayerSnap};
use vidcut_project::model::ClipId;

pub(crate) fn speakers(audio_device: Option<String>) -> Box<dyn AudioOutput> {
    Box::new(engine::CpalOutput::on(audio_device))
}

const PRESENT_AGAIN: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrap {
    Stop,
    Loop,
    PingPong,
}

#[derive(Debug, Clone, Copy)]
struct Presenting {
    motion: u64,
    at: Instant,
    position: i64,
    answered: bool,
}

#[derive(Default)]
struct Content {
    plan: Option<Played>,
    faders: std::collections::BTreeMap<vidcut_project::model::TrackId, f64>,
    bus_faders: std::collections::BTreeMap<vidcut_project::model::BusId, f64>,
    frames: i64,
    position: i64,
    decoder: Option<Decoder>,
    error: Option<String>,
}

pub(crate) struct Player {
    viewer: Option<ViewerHandle>,
    on_picture: Arc<dyn Fn() + Send + Sync>,
    engine: Option<Arc<engine::Player>>,
    plays: Option<PlayerId>,
    format: (u32, u16),
    active: PlayerId,
    contents: [Content; 2],
    target: i64,
    motion: u64,
    shown: u64,
    presenting: Option<Presenting>,
    landed: bool,
    auditioning: bool,
    recording: bool,
    take_muted: bool,
    skips: Option<Vec<(i64, i64)>>,
    looping: (bool, Option<(i64, i64)>),
    bounds: Option<((i64, i64), Wrap)>,
    bouncing: Option<f64>,
    muted: bool,
    scrubbing: bool,
    decoding: crate::system::GpuDecoding,
    audio_device: Option<String>,
    audio_plugins: vidcut_plugins::ScanConfig,
    caches: vidcut_render::Caches,
    live_plugins: Option<vidcut_render::audio::LivePlugins>,
    shuttle_audio: vidcut_settings::preferences::ShuttleAudio,
    plays_on: PlaysOn,
    audio_error: Option<String>,
    subtitles: [Option<vidcut_project::playback::SubtitleView>; 2],
    loudness: vidcut_project::playback::LoudnessMeters,
}

impl Player {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        viewer: Option<ViewerHandle>,
        on_picture: Arc<dyn Fn() + Send + Sync>,
        decoding: crate::system::GpuDecoding,
        audio_device: Option<String>,
        audio_plugins: vidcut_plugins::ScanConfig,
        shuttle_audio: vidcut_settings::preferences::ShuttleAudio,
        caches: vidcut_render::Caches,
        live_plugins: Option<vidcut_render::audio::LivePlugins>,
    ) -> Self {
        vidcut_log::debug!("the player starts with {decoding}");
        Self {
            viewer,
            on_picture,
            engine: None,
            plays: None,
            format: (0, 0),
            active: PlayerId::Timeline,
            contents: Default::default(),
            target: 0,
            motion: 0,
            shown: 0,
            presenting: None,
            landed: false,
            auditioning: false,
            recording: false,
            take_muted: false,
            skips: None,
            looping: (false, None),
            bounds: None,
            bouncing: None,
            muted: false,
            scrubbing: true,
            decoding,
            audio_device,
            audio_plugins,
            caches,
            live_plugins,
            shuttle_audio,
            plays_on: PlaysOn::Default,
            audio_error: None,
            subtitles: [None, None],
            loudness: Default::default(),
        }
    }

    pub(super) fn set_viewer_settings(
        &self,
        decoding: crate::system::GpuDecoding,
        audio_device: Option<String>,
        audio_plugins: vidcut_plugins::ScanConfig,
    ) {
        if let Some(viewer) = &self.viewer {
            viewer.set_settings(decoding, audio_device, audio_plugins);
        }
    }

    pub(super) fn target(&self) -> i64 {
        self.target
    }

    pub(super) fn motion(&self) -> u64 {
        self.motion
    }

    pub(super) fn shown(&self) -> u64 {
        self.shown
    }

    pub(super) fn audio_error(&self) -> Option<String> {
        self.audio_error.clone()
    }

    pub(crate) fn viewer(&self) -> Option<&ViewerHandle> {
        self.viewer.as_ref()
    }

    fn attach(&self, engine: Option<Arc<engine::Player>>) {
        if let Some(viewer) = &self.viewer {
            viewer.attach(engine);
        }
    }

    pub(crate) fn loudness(&self) -> &vidcut_project::playback::LoudnessMeters {
        &self.loudness
    }

    fn measure_shown(&self) {
        if let Some(e) = &self.engine {
            let timeline = self.plays == Some(PlayerId::Timeline);
            e.measure(timeline.then(|| self.loudness.clone()));
        }
    }

    pub(crate) fn is_loaded(&self, id: PlayerId) -> bool {
        self.contents[id.index()].plan.is_some()
    }

    pub(crate) fn preview_pictures(&self, pictures: Vec<(ClipId, vidcut_project::model::Picture)>) {
        if let Some(e) = &self.engine {
            e.preview_pictures(pictures);
        }
    }

    pub(crate) fn preview_grade(&self, grade: Option<vidcut_project::model::Grade>) {
        if let Some(e) = &self.engine {
            e.preview_grade(grade);
        }
    }

    pub(crate) fn set_subtitles(&mut self, view: Option<vidcut_project::playback::SubtitleView>) {
        self.subtitles[PlayerId::Timeline.index()] = view;
        self.show_subtitles();
    }

    pub(crate) fn set_source_subtitles(
        &mut self,
        view: Option<vidcut_project::playback::SubtitleView>,
    ) {
        self.subtitles[PlayerId::Source.index()] = view;
        self.show_subtitles();
    }

    fn show_subtitles(&self) {
        if let Some(e) = &self.engine {
            let view = self.plays.and_then(|id| self.subtitles[id.index()].clone());
            e.set_subtitles(view);
        }
    }

    fn shown_engine(&self) -> Option<&Arc<engine::Player>> {
        self.engine
            .as_ref()
            .filter(|_| self.plays == Some(self.active))
    }

    fn engine_of(&self, id: PlayerId) -> Option<&Arc<engine::Player>> {
        self.shown_engine().filter(|_| id == self.active)
    }

    fn status(&self) -> Option<engine::Status> {
        self.shown_engine().map(|e| e.status())
    }

    pub(crate) fn position(&self, id: PlayerId) -> i64 {
        let c = &self.contents[id.index()];
        if let (Some(skips), Some(e)) = (&self.skips, self.engine_of(id)) {
            return unskipped(skips, e.status().position).clamp(0, c.frames.max(0));
        }
        match self.engine_of(id).filter(|_| !self.auditioning) {
            Some(e) => e.status().position.clamp(0, c.frames.max(0)),
            None => c.position,
        }
    }

    pub(crate) fn stats(&self) -> Option<vidcut_bridge::PlayerStats> {
        let viewer = self.viewer.as_ref().map(ViewerHandle::stats);
        self.shown_engine()
            .map(|e| crate::live::stats::player(e, viewer))
    }

    pub(crate) fn playing(&self) -> bool {
        self.status().is_some_and(|s| s.playing)
    }

    fn instant(&mut self) -> u64 {
        self.motion += 1;
        self.shown = self.motion;
        self.motion
    }

    pub(crate) fn load(
        &mut self,
        id: PlayerId,
        mut plan: RenderPlan,
        timeline: Option<Arc<dyn engine::Timeline>>,
        at: Option<i64>,
    ) -> Option<u64> {
        if timeline.is_none() {
            with_end(&mut plan);
        }
        let frames = plan.frames - 1;
        let i = id.index();
        if self.viewer.is_none() {
            let c = &mut self.contents[i];
            c.frames = frames;
            if let Some(f) = at {
                c.position = f.clamp(0, frames);
            }
            return None;
        }
        let plan = Played {
            plan: plan.into(),
            timeline,
        };
        let auditioning = self.auditioning && id == PlayerId::Timeline;
        if !auditioning && self.contents[i].plan.as_ref() == Some(&plan) {
            self.contents[i].frames = frames;
            let to = at?.clamp(0, frames);
            if to == self.position(id) && (id != self.active || to == self.target) {
                return None;
            }
            return self.seek(id, to, false);
        }
        let c = &mut self.contents[i];
        c.plan = Some(plan);
        c.frames = frames;
        c.faders.clear();
        c.bus_faders.clear();
        c.error = None;
        if auditioning || id != self.active {
            c.position = at.unwrap_or(c.position).clamp(0, frames);
            if !auditioning {
                self.prepare_other();
            }
            return None;
        }
        self.play_shown(at)
    }

    fn play_shown(&mut self, at: Option<i64>) -> Option<u64> {
        let id = self.active;
        let c = &self.contents[id.index()];
        let plan = c.plan.clone()?;
        let (frames, position) = (c.frames, c.position.clamp(0, c.frames));
        let at = at.map(|f| f.clamp(0, frames));
        let format = (plan.plan.sample_rate, plan.plan.channels);
        let engine = self.engine.clone().filter(|_| self.format == format);
        let target = match engine {
            Some(e) => {
                let result = match (self.plays == Some(id), at) {
                    (true, None) => e.set_plan(plan),
                    (true, Some(f)) => e.set_plan_at(plan, f),
                    (false, _) => e.set_plan_at(plan, at.unwrap_or(position)),
                };
                if let Err(err) = result {
                    self.contents[id.index()].error = Some(err.to_string());
                    return None;
                }
                match (self.plays == Some(id), at) {
                    (true, None) => self.target.clamp(0, frames),
                    (_, Some(f)) => f,
                    (false, None) => position,
                }
            }
            None => {
                let from = at.unwrap_or(position);
                let Some(engine) = self.open(plan.clone()) else {
                    self.contents[id.index()].plan = None;
                    return None;
                };
                engine.seek_quietly(from);
                engine.set_audio_scrubbing(self.scrubbing);
                engine.set_muted(self.muted);
                self.engine = Some(engine);
                self.format = format;
                from
            }
        };
        self.target = target;
        if self.plays != Some(id) {
            self.plays = Some(id);
            self.attach(self.engine.clone());
        }
        self.measure_shown();
        self.show_subtitles();
        if let Some(e) = &self.engine {
            for (&track, &db) in &self.contents[id.index()].faders {
                e.set_track_fader(track, db);
            }
            for (&bus, &db) in &self.contents[id.index()].bus_faders {
                e.set_bus_fader(bus, db);
            }
        }
        self.prepare_other();
        self.motion += 1;
        Some(self.motion)
    }

    fn open(&mut self, plan: Played) -> Option<Arc<engine::Player>> {
        let gpu_pictures = self.viewer.as_ref()?.gpu_pictures();
        if self.engine.take().is_some() {
            self.plays = None;
            self.attach(None);
        }
        let config = || engine::Config {
            part: 1,
            audio_scrubbing: false,
            on_picture: Some(self.on_picture.clone()),
            hardware: self.decoding.on,
            gpu_pictures: gpu_pictures.clone(),
            shuttle_audio: self.shuttle_audio,
            audio_plugins: self.audio_plugins.clone(),
            caches: self.caches.clone(),
            live_plugins: (self.active == PlayerId::Timeline)
                .then(|| self.live_plugins.clone())
                .flatten(),
        };
        self.audio_error = None;
        match engine::Player::new(plan.clone(), config(), speakers(self.audio_device.clone())) {
            Ok(e) => {
                self.plays_on = e.plays_on();
                if let PlaysOn::Missing(id) = &self.plays_on {
                    self.audio_error = Some(format!(
                        "the audio device {id} isn't connected: the system's default plays"
                    ));
                }
                return Some(Arc::new(e));
            }
            Err(e) => self.audio_error = Some(e.to_string()),
        }
        self.plays_on = PlaysOn::Default;
        let silent = Box::new(PacedOutput::new(Duration::from_millis(10), Duration::ZERO));
        match engine::Player::new(plan, config(), silent) {
            Ok(e) => Some(Arc::new(e)),
            Err(e) => {
                self.contents[self.active.index()].error = Some(e.to_string());
                None
            }
        }
    }

    pub(crate) fn reread_luts(&mut self) {
        let i = self.active.index();
        if let Some(e) = self.shown_engine().filter(|_| !self.auditioning).cloned()
            && let Some(plan) = self.contents[i].plan.clone()
        {
            match e.set_plan(plan) {
                Ok(()) => self.motion += 1,
                Err(err) => self.contents[i].error = Some(err.to_string()),
            }
        }
        self.prepare_other();
    }

    fn prepare_other(&self) {
        let Some(engine) = &self.engine else { return };
        let other = &self.contents[self.active.other().index()];
        engine.prepare(other.plan.clone().map(|p| (p, other.position)));
    }

    pub(crate) fn audition(
        &mut self,
        mut plan: RenderPlan,
        at: i64,
        speed: f64,
        skips: Option<Vec<(i64, i64)>>,
    ) -> Option<u64> {
        if self.active != PlayerId::Timeline || (plan.sample_rate, plan.channels) != self.format {
            return None;
        }
        let engine = self.shown_engine().cloned()?;
        if !self.auditioning {
            let c = &mut self.contents[PlayerId::Timeline.index()];
            c.position = self.target.clamp(0, c.frames.max(0));
            self.auditioning = true;
        }
        with_end(&mut plan);
        let at = at.clamp(0, plan.frames - 1);
        self.skips = skips;
        if engine.set_plan_at(plan, at).is_err() {
            return self.end_audition();
        }
        self.end_recording();
        self.apply_loop();
        engine.play(speed);
        self.motion += 1;
        Some(self.motion)
    }

    pub(crate) fn skipping(&self) -> bool {
        self.skips.is_some()
    }

    pub(crate) fn end_audition(&mut self) -> Option<u64> {
        if !std::mem::take(&mut self.auditioning) {
            return None;
        }
        if let Some(e) = self.shown_engine() {
            e.pause();
        }
        if let Some(skips) = self.skips.take()
            && let Some(at) = self.shown_engine().map(|e| e.status().position)
        {
            let c = &mut self.contents[PlayerId::Timeline.index()];
            c.position = unskipped(&skips, at).clamp(0, c.frames.max(0));
        }
        let at = self.contents[PlayerId::Timeline.index()].position;
        let shown = self.play_shown(Some(at));
        self.apply_loop();
        shown
    }

    pub(crate) fn show(&mut self, id: PlayerId) -> Option<u64> {
        self.end_audition();
        if id == self.active {
            return None;
        }
        let left = self.active;
        if let Some(e) = self.shown_engine().cloned() {
            e.pause();
            let status = e.status();
            let c = &mut self.contents[left.index()];
            c.position = status.position.clamp(0, c.frames.max(0));
            c.decoder = status.decoder;
        }
        self.end_recording();
        self.active = id;
        if self.is_loaded(id) {
            return self.play_shown(None);
        }
        self.plays = None;
        self.attach(None);
        self.measure_shown();
        self.prepare_other();
        self.target = self.contents[id.index()].position;
        Some(self.instant())
    }

    pub(crate) fn unload(&mut self, id: PlayerId) {
        if id == PlayerId::Timeline {
            self.auditioning = false;
            self.end_recording();
            self.skips = None;
        }
        self.contents[id.index()] = Content::default();
        if !self.is_loaded(id.other()) {
            if self.engine.take().is_some() {
                self.attach(None);
            }
            self.plays = None;
        } else if id == self.active {
            if let Some(e) = self.shown_engine() {
                e.pause();
            }
            self.plays = None;
            self.attach(None);
            self.measure_shown();
        } else {
            self.prepare_other();
            return;
        }
        self.target = 0;
        self.instant();
    }

    pub(crate) fn seek(&mut self, id: PlayerId, frame: i64, sound: bool) -> Option<u64> {
        self.end_audition();
        self.bouncing = None;
        if id != self.active {
            let c = &mut self.contents[id.index()];
            c.position = match c.plan {
                Some(_) => frame.clamp(0, c.frames.max(0)),
                None => frame.max(0),
            };
            self.prepare_other();
            return None;
        }
        let Some(engine) = self.shown_engine().cloned() else {
            let c = &mut self.contents[id.index()];
            c.position = frame.max(0);
            self.target = c.position;
            return Some(self.instant());
        };
        let frame = frame.clamp(0, self.contents[id.index()].frames.max(0));
        self.target = frame;
        if sound {
            engine.seek(frame);
        } else {
            engine.seek_quietly(frame);
        }
        self.end_recording();
        self.motion += 1;
        Some(self.motion)
    }

    pub(crate) fn step(&mut self, frames: i64) -> u64 {
        self.end_audition();
        self.bouncing = None;
        let Some(engine) = self.shown_engine().cloned() else {
            let c = &self.contents[self.active.index()];
            let to = c.position.saturating_add(frames).max(0);
            return self.seek(self.active, to, false).unwrap_or(self.motion);
        };
        engine.step(frames);
        self.end_recording();
        self.target = engine.status().position;
        self.motion += 1;
        self.motion
    }

    pub(crate) fn play_with(&mut self, speed: f64, smooth: bool) {
        self.end_audition();
        let smooth = smooth && !self.recording;
        self.end_recording();
        self.bouncing = self.bounced().map(|_| speed);
        if let Some(e) = self.shown_engine() {
            e.play_at(speed, smooth);
        }
    }

    pub(crate) fn smooth_play(&mut self, speed: f64) {
        self.bouncing = self.bounced().map(|_| speed);
        if let Some(e) = self.shown_engine() {
            e.play_at(speed, true);
        }
    }

    fn bounced(&self) -> Option<(i64, i64)> {
        if self.held() {
            return None;
        }
        match self.bounds {
            Some((range, Wrap::PingPong)) if self.active == PlayerId::Timeline => Some(range),
            _ => None,
        }
    }

    pub(crate) fn bounce(&mut self) {
        let (Some(speed), Some((a, b))) = (self.bouncing, self.bounced()) else {
            return;
        };
        let Some(e) = self.shown_engine().cloned() else {
            return;
        };
        let s = e.status();
        if s.playing {
            return;
        }
        let edge = if speed > 0.0 {
            s.position >= b - 1
        } else {
            s.position <= a
        };
        self.bouncing = edge.then_some(-speed);
        if edge {
            e.play(-speed);
        }
    }

    pub(crate) fn pause(&mut self) {
        self.end_audition();
        self.bouncing = None;
        if let Some(e) = self.shown_engine() {
            e.pause();
        }
        self.end_recording();
    }

    pub(crate) fn record_from(&mut self, at: i64, mute: bool) -> Option<engine::PlayClock> {
        self.pause();
        self.seek(PlayerId::Timeline, at, false);
        if at + 1 >= self.contents[PlayerId::Timeline.index()].frames {
            return None;
        }
        let muted = self.muted || mute;
        let engine = self.engine_of(PlayerId::Timeline)?;
        engine.set_muted(muted);
        let clock = engine.record_from(at);
        self.recording = true;
        self.take_muted = mute;
        Some(clock)
    }

    pub(crate) fn pause_at(&mut self, at: i64) {
        self.pause();
        self.seek(PlayerId::Timeline, at, false);
    }

    pub(crate) fn recording(&self) -> bool {
        self.recording
    }

    pub(crate) fn held(&self) -> bool {
        self.auditioning || self.recording
    }

    fn end_recording(&mut self) {
        if std::mem::take(&mut self.recording) {
            self.take_muted = false;
            self.set_muted(self.muted);
            self.apply_loop();
        }
    }

    pub(crate) fn set_loop(&mut self, on: bool, marks: Option<(i64, i64)>) {
        self.looping = (on, marks);
        self.apply_loop();
    }

    pub(crate) fn bounds(&self) -> Option<((i64, i64), Wrap)> {
        self.bounds
    }

    pub(crate) fn set_bounds(&mut self, bounds: Option<((i64, i64), Wrap)>) {
        self.bounds = bounds;
        let speed = self.status().filter(|s| s.playing).map(|s| s.speed);
        self.bouncing = self.bounced().and(speed);
        self.apply_loop();
    }

    fn apply_loop(&self) {
        let Some(e) = self.shown_engine() else {
            return;
        };
        if self.held() {
            e.set_bounds(None);
            e.set_loop(None);
            return;
        }
        match self.bounds.filter(|_| self.active == PlayerId::Timeline) {
            Some((range, wrap)) => {
                e.set_bounds(Some(range));
                e.set_loop((wrap == Wrap::Loop).then_some(range));
            }
            None => {
                let (on, marks) = self.looping;
                let frames = self.contents[self.active.index()].frames;
                e.set_bounds(None);
                e.set_loop(on.then(|| marks.unwrap_or((0, frames))));
            }
        }
    }

    pub(crate) fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if let Some(e) = &self.engine {
            e.set_muted(muted || self.take_muted);
        }
    }

    pub(crate) fn muted(&self) -> bool {
        self.muted
    }

    pub(crate) fn set_scrubbing(&mut self, on: bool) {
        self.scrubbing = on;
        if let Some(e) = &self.engine {
            e.set_audio_scrubbing(on);
        }
    }

    pub(crate) fn follow_decoding(&mut self, decoding: crate::system::GpuDecoding) -> bool {
        if self.decoding == decoding {
            return false;
        }
        let other_gpu = self.decoding.gpu != decoding.gpu;
        vidcut_log::debug!(
            "the preferences changed: {decoding}; the player {}",
            if other_gpu {
                "opens anew on the GPU in use"
            } else {
                "decodes its pictures anew"
            }
        );
        self.decoding = decoding;
        if other_gpu {
            self.reopen();
        } else if let Some(e) = &self.engine {
            e.set_hardware(self.decoding.on);
        }
        true
    }

    pub(crate) fn audio_device(&self) -> Option<&str> {
        match &self.plays_on {
            PlaysOn::Chosen(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn audio_notice(&self) -> Option<String> {
        let e = self.audio_error.as_ref()?;
        Some(match self.plays_on {
            PlaysOn::Missing(_) => e.clone(),
            _ => format!("no sound: {e}"),
        })
    }

    pub(crate) fn follow_audio(&mut self, device: Option<String>) -> bool {
        if self.audio_device == device {
            return false;
        }
        self.audio_device = device;
        self.reopen();
        true
    }

    pub(crate) fn follow_shuttle_audio(
        &mut self,
        mode: vidcut_settings::preferences::ShuttleAudio,
    ) -> bool {
        if self.shuttle_audio == mode {
            return false;
        }
        self.shuttle_audio = mode;
        if let Some(e) = &self.engine {
            e.set_shuttle_audio(mode);
        }
        true
    }

    pub(crate) fn follow_audio_plugins(&mut self, plugins: vidcut_plugins::ScanConfig) -> bool {
        if self.audio_plugins == plugins {
            return false;
        }
        self.audio_plugins = plugins.clone();
        if let Some(e) = &self.engine {
            e.set_audio_plugins(plugins);
        }
        true
    }

    fn reopen(&mut self) {
        if let Some(e) = self.engine.take() {
            if let Some(id) = self.plays {
                let c = &mut self.contents[id.index()];
                c.position = e.status().position.clamp(0, c.frames.max(0));
            }
            self.plays = None;
            self.attach(None);
            drop(e);
            self.play_shown(None);
        }
    }

    pub(crate) fn timeline_playing(&self) -> bool {
        self.engine_of(PlayerId::Timeline).is_some()
    }

    pub(crate) fn preview_fader(
        &mut self,
        track: vidcut_project::model::TrackId,
        volume_db: f64,
    ) -> Option<bool> {
        let c = &mut self.contents[PlayerId::Timeline.index()];
        let sound = c.plan.as_ref().map(Played::sound);
        let found = sound.is_some_and(|s| s.lanes.iter().any(|l| l.track == track));
        if found {
            c.faders.insert(track, volume_db);
        }
        let engine = self.engine_of(PlayerId::Timeline)?;
        if found {
            engine.set_track_fader(track, volume_db);
        }
        Some(found)
    }

    fn has_bus(&self, bus: vidcut_project::model::BusId) -> bool {
        let plan = &self.contents[PlayerId::Timeline.index()].plan;
        let sound = plan.as_ref().map(Played::sound);
        sound.is_some_and(|s| s.plan.buses.iter().any(|b| b.id.bus() == Some(bus)))
    }

    pub(crate) fn preview_bus(
        &mut self,
        bus: vidcut_project::model::BusId,
        volume_db: f64,
    ) -> Option<bool> {
        let found = self.has_bus(bus);
        if found {
            let c = &mut self.contents[PlayerId::Timeline.index()];
            c.bus_faders.insert(bus, volume_db);
        }
        let engine = self.engine_of(PlayerId::Timeline)?;
        if found {
            engine.set_bus_fader(bus, volume_db);
        }
        Some(found)
    }

    pub(crate) fn clear_bus_preview(&mut self, bus: vidcut_project::model::BusId) -> Option<bool> {
        let found = self.has_bus(bus);
        self.contents[PlayerId::Timeline.index()]
            .bus_faders
            .remove(&bus);
        self.engine_of(PlayerId::Timeline)?.clear_bus_fader(bus);
        Some(found)
    }

    pub(crate) fn clear_previews(&mut self) {
        let c = &mut self.contents[PlayerId::Timeline.index()];
        c.faders.clear();
        c.bus_faders.clear();
        if self.plays == Some(PlayerId::Timeline)
            && let Some(engine) = &self.engine
        {
            engine.clear_previews();
        }
    }

    pub(crate) fn present_due(&mut self, now: Instant) -> Option<u64> {
        if self.shown >= self.motion {
            return None;
        }
        let asked = self.presenting.filter(|p| p.motion == self.motion);
        if asked.is_some_and(|p| !p.answered && now.duration_since(p.at) < PRESENT_AGAIN) {
            return None;
        }
        let status = self.status()?;
        if !status.ready && !status.playing {
            return None;
        }
        if asked.is_some_and(|p| p.answered && p.position == status.position) && !self.landed {
            return None;
        }
        self.landed = false;
        self.presenting = Some(Presenting {
            motion: self.motion,
            at: now,
            position: status.position,
            answered: false,
        });
        Some(self.motion)
    }

    pub(crate) fn picture_landed(&mut self) {
        self.landed = true;
    }

    pub(crate) fn presented(&mut self, motion: u64, frame: Option<i64>) {
        if let Some(p) = self.presenting.as_mut()
            && p.motion == motion
        {
            p.answered = true;
        }
        let Some(frame) = frame else { return };
        if motion != self.motion {
            return;
        }
        if self.playing() || frame == self.target {
            self.shown = self.shown.max(motion);
        }
    }

    pub(crate) fn failure(&self) -> Option<String> {
        let s = self.status()?;
        (s.failed.is_some() && !s.ready && !s.playing).then(|| s.error.unwrap_or_default())
    }

    pub(crate) fn error(&self) -> Option<&String> {
        self.contents[self.active.index()].error.as_ref()
    }

    pub(super) fn drop_counts(&self, id: PlayerId) -> Option<(f64, i64, super::drops::Counts)> {
        if self.skips.is_some() || self.auditioning {
            return None;
        }
        let s = self.engine_of(id)?.status();
        let counts = super::drops::Counts {
            late: s.late,
            skipped: s.skipped,
            frames: s.frames,
            making: s.making,
        };
        Some((if s.playing { s.speed } else { 0.0 }, s.position, counts))
    }

    pub(crate) fn misses(&self) -> (u64, u64) {
        self.engine.as_ref().map_or((0, 0), |e| {
            let s = e.status();
            (s.late, s.skipped)
        })
    }

    pub(crate) fn next_change(&self, now: Instant) -> Option<Duration> {
        self.shown_engine()?.next_change(now)
    }

    pub(crate) fn snap(&self, id: PlayerId) -> PlayerSnap {
        let c = &self.contents[id.index()];
        let status = self.engine_of(id).map(|e| e.status());
        let ready = match &status {
            Some(s) => s.ready,
            None if id != self.active => {
                c.plan.is_some() && self.engine.as_ref().is_some_and(|e| e.status().prepared)
            }
            None => false,
        };
        let (position, glide) = match (&status, &self.skips) {
            (Some(s), Some(skips)) => (
                unskipped(skips, s.position).clamp(0, c.frames.max(0)),
                s.glide,
            ),
            (Some(s), None) if !self.auditioning => (s.position.clamp(0, c.frames.max(0)), s.glide),
            _ => (c.position, None),
        };
        PlayerSnap {
            loaded: c.plan.is_some(),
            muted: self.muted,
            frames: c.frames,
            position,
            ready,
            playing: status.as_ref().is_some_and(|s| s.playing),
            speed: status.as_ref().map_or(0.0, |s| s.speed),
            hwdec: hwdec(status.as_ref().map_or(c.decoder, |s| s.decoder)).into(),
            error: c.error.clone().or_else(|| status.and_then(|s| s.error)),
            glide: glide.map(|g| vidcut_bridge::Glide {
                fraction: g.fraction,
                rate: g.rate,
                at: g.at,
            }),
        }
    }
}

fn hwdec(decoder: Option<Decoder>) -> &'static str {
    match decoder {
        Some(Decoder::Cpu) => "no",
        Some(gpu) => gpu.name(),
        None => "",
    }
}

fn with_end(plan: &mut RenderPlan) {
    crate::live::timeline::lengthen(plan, 1);
    plan.video.push(VideoPiece::black(1));
}

pub(crate) fn skipped_to(skips: &[(i64, i64)], frame: i64) -> i64 {
    let mut out = frame;
    for &(a, b) in skips {
        if b <= frame {
            out -= b - a;
        } else if a <= frame {
            out -= frame - a;
        }
    }
    out
}

fn unskipped(skips: &[(i64, i64)], frame: i64) -> i64 {
    let mut out = frame;
    for &(a, b) in skips {
        if a > out {
            break;
        }
        out += b - a;
    }
    out
}
