pub(in crate::live) mod drops;
pub(in crate::live) mod player;
pub(in crate::live) mod render_cache;

pub(crate) use player::speakers;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use vidcut_base::Result;
use vidcut_bridge::{Capture, JobId, PlayerId, PlayerSnap, VoiceoverPhase};
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::Index;
use vidcut_project::Project;
use vidcut_project::lookup::ClipSpans;
use vidcut_project::loudness::LoudnessPoint;
use vidcut_project::loudness_curves::CurvePoint;
use vidcut_project::model::{
    BusId, BusOrTrack, ClipId, Grade, Picture, SheetId, TimelineId, Title, TrackId,
};
use vidcut_project::playback::{LoudnessMeters, SubtitleView};
use vidcut_project::render_cache::Part;
use vidcut_settings::preferences::{PlaybackFiles, Preferences, ShuttleAudio};

use crate::live::render_work::{RenderAction, RenderCacheWork, RenderProgress, RenderWhole};
use crate::live::timeline::Heard;
use crate::live::{FreeTitle, Msg, Presented, SOURCE, TIMELINE, WipeKey};
use crate::system::GpuDecoding;
use crate::voiceover::{Control, Start};

const POINTS_AT_ONCE: usize = 1024;

pub(in crate::live) struct DropCheck {
    pub(in crate::live) smart: bool,
    pub(in crate::live) timeline: bool,
    pub(in crate::live) jobs_idle: bool,
    pub(in crate::live) renderer_shown: bool,
    pub(in crate::live) fps: f64,
}

pub(in crate::live) struct PlaybackSnapshot {
    pub(in crate::live) source: PlayerSnap,
    pub(in crate::live) timeline: PlayerSnap,
    pub(in crate::live) render_cache: Arc<Vec<Part>>,
    pub(in crate::live) audio_scrubbing: bool,
    pub(in crate::live) playback_post_roll: bool,
    pub(in crate::live) loudness: LoudnessMeters,
    pub(in crate::live) loudness_changes: u64,
    pub(in crate::live) looping: bool,
    pub(in crate::live) voiceover: Option<VoiceoverPhase>,
    pub(in crate::live) fast_review: bool,
    pub(in crate::live) preview_error: Option<String>,
}

pub(in crate::live) struct PlaybackOwner {
    player: Option<player::Player>,
    playing: bool,
    timeline_due: bool,
    audio_scrubbing: bool,
    playback_post_roll: bool,
    looping: bool,
    fast_review: bool,
    review_speed: Option<f64>,
    skipping: Option<Vec<ClipSpans>>,
    free_title: Option<FreeTitle>,
    free_pictures: Vec<(ClipId, Picture)>,
    title_preview: Option<(ClipId, Title)>,
    heard: Option<Arc<Heard>>,
    preview_error: Option<String>,
    render: Option<render_cache::Background>,
    drops: drops::Drops,
    voiceover: Option<Voiceover>,
    loudness_changes: u64,
    voiceover_phase: Option<VoiceoverPhase>,
}

struct Voiceover {
    job: Option<JobId>,
    sheet: SheetId,
    at: i64,
    mute: bool,
    control: Arc<Control>,
}

impl PlaybackOwner {
    pub(in crate::live) fn new(
        player: player::Player,
        preview_error: Option<String>,
        prefs: &Preferences,
        caches: vidcut_render::Caches,
    ) -> Self {
        Self {
            player: Some(player),
            playing: false,
            timeline_due: false,
            audio_scrubbing: true,
            playback_post_roll: false,
            looping: false,
            fast_review: false,
            review_speed: None,
            skipping: None,
            free_title: None,
            free_pictures: Vec::new(),
            title_preview: None,
            heard: None,
            preview_error,
            render: Some(render_cache::Background::new(prefs, caches)),
            drops: drops::Drops::default(),
            voiceover: None,
            loudness_changes: 0,
            voiceover_phase: None,
        }
    }

    pub(in crate::live) fn headless() -> Self {
        Self {
            player: None,
            playing: false,
            timeline_due: false,
            audio_scrubbing: true,
            playback_post_roll: false,
            looping: false,
            fast_review: false,
            review_speed: None,
            skipping: None,
            free_title: None,
            free_pictures: Vec::new(),
            title_preview: None,
            heard: None,
            preview_error: None,
            render: None,
            drops: drops::Drops::default(),
            voiceover: None,
            loudness_changes: 0,
            voiceover_phase: None,
        }
    }

    pub(in crate::live) fn reset_for_project(&mut self) {
        if let Some(player) = &mut self.player {
            player.unload(SOURCE);
            player.unload(TIMELINE);
            player.end_audition();
            player.loudness().reset(true);
        }
        self.skipping = None;
        self.free_title = None;
        self.free_pictures.clear();
        self.title_preview = None;
        self.heard = None;
    }

    pub(in crate::live) fn set_subtitles(&mut self, view: Option<SubtitleView>) {
        if let Some(player) = &mut self.player {
            player.set_subtitles(view);
        }
    }

    pub(in crate::live) fn set_source_subtitles(&mut self, view: Option<SubtitleView>) {
        if let Some(player) = &mut self.player {
            player.set_source_subtitles(view);
        }
    }

    pub(in crate::live) fn set_title_preview(&mut self, title: Option<(ClipId, Title)>) -> bool {
        if self.title_preview == title {
            return false;
        }
        self.title_preview = title;
        true
    }

    pub(in crate::live) fn set_free_pictures(&mut self, pictures: Vec<(ClipId, Picture)>) -> bool {
        if self.free_pictures == pictures {
            return false;
        }
        if let Some(player) = &mut self.player {
            player.preview_pictures(pictures.clone());
        }
        self.free_pictures = pictures;
        true
    }

    pub(in crate::live) fn set_free_title(&mut self, title: Option<FreeTitle>) -> bool {
        if self.free_title == title {
            return false;
        }
        self.free_title = title;
        true
    }

    pub(in crate::live) fn preview_grade(&self, grade: Option<Grade>) {
        if let Some(player) = &self.player {
            player.preview_grade(grade);
        }
    }

    pub(in crate::live) fn free_pictures(&self) -> &[(ClipId, Picture)] {
        &self.free_pictures
    }

    pub(in crate::live) fn title_preview(&self) -> Option<&(ClipId, Title)> {
        self.title_preview.as_ref()
    }

    pub(in crate::live) fn free_title(&self) -> Option<&FreeTitle> {
        self.free_title.as_ref()
    }

    pub(in crate::live) fn skipping(&self) -> Option<&[ClipSpans]> {
        self.skipping.as_deref()
    }

    pub(in crate::live) fn player_skipping(&self) -> bool {
        self.player.as_ref().is_some_and(player::Player::skipping)
    }

    pub(in crate::live) fn set_skipping(&mut self, parts: Option<Vec<ClipSpans>>) {
        self.skipping = parts;
    }

    pub(in crate::live) fn recording(&self) -> bool {
        self.player.as_ref().is_some_and(player::Player::recording)
    }

    pub(in crate::live) fn held(&self) -> bool {
        self.player.as_ref().is_some_and(player::Player::held)
    }

    pub(in crate::live) fn audition(
        &mut self,
        plan: RenderPlan,
        at: i64,
        speed: f64,
        skips: Option<Vec<(i64, i64)>>,
    ) -> Option<u64> {
        self.player.as_mut()?.audition(plan, at, speed, skips)
    }

    pub(in crate::live) fn end_audition(&mut self) -> Option<u64> {
        self.player.as_mut()?.end_audition()
    }

    pub(in crate::live) fn picture_landed(&mut self) {
        if let Some(player) = &mut self.player {
            player.picture_landed();
        }
    }

    pub(in crate::live) fn presented(&mut self, motion: u64, frame: Option<i64>) {
        if let Some(player) = &mut self.player {
            player.presented(motion, frame);
        }
    }

    pub(in crate::live) fn present_due(&mut self, now: Instant, tx: &Sender<Msg>) -> Option<u64> {
        let player = self.player.as_mut()?;
        let motion = player.present_due(now)?;
        let tx = tx.clone();
        let done: Presented = Box::new(move |frame| {
            let _ = tx.send(Msg::Presented { motion, frame });
        });
        match player.viewer() {
            Some(viewer) => viewer.present(done),
            None => done(None),
        }
        Some(motion)
    }

    pub(in crate::live) fn capture(&self, done: Capture) {
        match self.player.as_ref().and_then(player::Player::viewer) {
            Some(viewer) => viewer.capture(done),
            None => done(Err(vidcut_base::Error::internal("there is no viewer"))),
        }
    }

    pub(in crate::live) fn bounce(&mut self) {
        if let Some(player) = &mut self.player {
            player.bounce();
        }
    }

    pub(in crate::live) fn next_change(&self, now: Instant) -> Option<Duration> {
        self.player.as_ref()?.next_change(now)
    }

    pub(in crate::live) fn position(&self, id: PlayerId) -> i64 {
        self.player.as_ref().map_or(0, |p| p.position(id))
    }

    pub(in crate::live) fn target(&self) -> i64 {
        self.player.as_ref().map_or(0, player::Player::target)
    }

    pub(in crate::live) fn motion(&self) -> u64 {
        self.player.as_ref().map_or(0, player::Player::motion)
    }

    pub(in crate::live) fn shown(&self) -> u64 {
        self.player.as_ref().map_or(0, player::Player::shown)
    }

    pub(in crate::live) fn failure(&self) -> Option<String> {
        self.player.as_ref()?.failure()
    }

    pub(in crate::live) fn error(&self) -> Option<&str> {
        self.player.as_ref()?.error().map(String::as_str)
    }

    pub(in crate::live) fn stats(&self) -> Option<vidcut_bridge::PlayerStats> {
        self.player.as_ref()?.stats()
    }

    pub(in crate::live) fn playing(&self) -> bool {
        self.player.as_ref().is_some_and(player::Player::playing)
    }

    pub(in crate::live) fn sync_playing(&mut self) -> (bool, bool) {
        let playing = self.playing();
        let changed = playing != self.playing;
        self.playing = playing;
        (playing, changed)
    }

    pub(in crate::live) fn ready_pair(&self) -> (bool, bool) {
        match &self.player {
            Some(player) => (player.snap(SOURCE).ready, player.snap(TIMELINE).ready),
            None => (false, false),
        }
    }

    pub(in crate::live) fn snap(&self, id: PlayerId) -> PlayerSnap {
        self.player
            .as_ref()
            .map_or_else(PlayerSnap::default, |p| p.snap(id))
    }

    pub(in crate::live) fn misses(&self) -> (u64, u64) {
        self.player.as_ref().map_or((0, 0), player::Player::misses)
    }

    pub(in crate::live) fn is_loaded(&self, id: PlayerId) -> bool {
        self.player.as_ref().is_some_and(|p| p.is_loaded(id))
    }

    pub(in crate::live) fn load(
        &mut self,
        id: PlayerId,
        plan: RenderPlan,
        timeline: Option<Arc<dyn vidcut_play::player::Timeline>>,
        at: Option<i64>,
    ) -> Option<u64> {
        self.player.as_mut()?.load(id, plan, timeline, at)
    }

    pub(in crate::live) fn unload(&mut self, id: PlayerId) {
        if let Some(player) = &mut self.player {
            player.unload(id);
        }
    }

    pub(in crate::live) fn show(&mut self, id: PlayerId) -> Option<u64> {
        self.player.as_mut()?.show(id)
    }

    pub(in crate::live) fn seek(&mut self, id: PlayerId, frame: i64, sound: bool) -> Option<u64> {
        self.player.as_mut()?.seek(id, frame, sound)
    }

    pub(in crate::live) fn step(&mut self, frames: i64) -> u64 {
        self.player.as_mut().map_or(0, |p| p.step(frames))
    }

    pub(in crate::live) fn play_with(&mut self, speed: f64, smooth: bool) {
        if let Some(player) = &mut self.player {
            player.play_with(speed, smooth);
        }
    }

    pub(in crate::live) fn smooth_play(&mut self, speed: f64) {
        if let Some(player) = &mut self.player {
            player.smooth_play(speed);
        }
    }

    pub(in crate::live) fn pause(&mut self) {
        if let Some(player) = &mut self.player {
            player.pause();
        }
    }

    pub(in crate::live) fn voiceover(
        &mut self,
        sheet: SheetId,
        at: i64,
        mute: bool,
    ) -> Option<Arc<Control>> {
        if self.voiceover.is_some() {
            return None;
        }
        let control = Arc::new(Control::default());
        self.voiceover = Some(Voiceover {
            job: None,
            sheet,
            at,
            mute,
            control: control.clone(),
        });
        Some(control)
    }

    pub(in crate::live) fn voiceover_job(&mut self, id: JobId) {
        if let Some(v) = &mut self.voiceover {
            v.job.get_or_insert(id);
        }
    }

    pub(in crate::live) fn voiceover_waits(&self, id: JobId) -> bool {
        (self.voiceover.as_ref()).is_some_and(|v| v.job == Some(id) && v.control.waits())
    }

    pub(in crate::live) fn sync_voiceover(&mut self) -> (bool, bool) {
        let phase = self.voiceover.as_ref().map(|v| v.control.phase());
        let changed = phase != self.voiceover_phase;
        self.voiceover_phase = phase;
        let waits = phase.is_some_and(|p| p != VoiceoverPhase::Records);
        (waits, changed)
    }

    pub(in crate::live) fn ready_voiceover(&mut self) {
        if let (Some(v), Some(player)) = (&self.voiceover, &mut self.player) {
            player.pause_at(v.at);
        }
    }

    pub(in crate::live) fn start_voiceover(&mut self) {
        let Some(v) = &self.voiceover else {
            return;
        };
        self.review_speed = None;
        let clock = (self.player.as_mut()).and_then(|player| player.record_from(v.at, v.mute));
        v.control.start(match clock {
            Some(clock) => Start::Played(clock),
            None => Start::At(Instant::now()),
        });
    }

    pub(in crate::live) fn stop_voiceover(&self) -> Option<JobId> {
        let v = self.voiceover.as_ref()?;
        v.control.stop();
        v.job
    }

    pub(in crate::live) fn leave_voiceover(&mut self, open: Option<SheetId>) {
        let left = self.voiceover.take_if(|v| Some(v.sheet) != open);
        if let Some(v) = left {
            v.control.stop();
            if let Some(player) = &mut self.player
                && player.recording()
            {
                player.pause();
            }
        }
    }

    pub(in crate::live) fn voiceover_ended(&mut self, id: JobId) {
        if let Some(v) = self.voiceover.take_if(|v| v.job == Some(id))
            && let Some(player) = &mut self.player
        {
            if v.control.phase() == VoiceoverPhase::Records {
                player.pause_at(v.at);
            } else if player.recording() {
                player.pause();
            }
        }
    }

    pub(in crate::live) fn bounds(&self) -> Option<((i64, i64), player::Wrap)> {
        self.player.as_ref()?.bounds()
    }

    pub(in crate::live) fn set_bounds(&mut self, bounds: Option<((i64, i64), player::Wrap)>) {
        if let Some(player) = &mut self.player {
            player.set_bounds(bounds);
        }
    }

    pub(in crate::live) fn set_loop(&mut self, on: bool, marks: Option<(i64, i64)>) {
        if let Some(player) = &mut self.player {
            player.set_loop(on, marks);
        }
    }

    pub(in crate::live) fn muted(&self) -> bool {
        self.player.as_ref().is_some_and(player::Player::muted)
    }

    pub(in crate::live) fn set_muted(&mut self, muted: bool) {
        if let Some(player) = &mut self.player {
            player.set_muted(muted);
        }
    }

    pub(in crate::live) fn audio_device(&self) -> Option<&str> {
        self.player.as_ref()?.audio_device()
    }

    pub(in crate::live) fn audio_error(&self) -> Option<String> {
        self.player.as_ref()?.audio_error()
    }

    pub(in crate::live) fn audio_notice(&self) -> Option<String> {
        self.player.as_ref()?.audio_notice()
    }

    pub(in crate::live) fn follow_decoding(&mut self, decoding: GpuDecoding) -> bool {
        self.player
            .as_mut()
            .is_some_and(|p| p.follow_decoding(decoding))
    }

    pub(in crate::live) fn follow_audio(&mut self, device: Option<String>) -> bool {
        self.player.as_mut().is_some_and(|p| p.follow_audio(device))
    }

    pub(in crate::live) fn follow_shuttle_audio(&mut self, mode: ShuttleAudio) -> bool {
        self.player
            .as_mut()
            .is_some_and(|p| p.follow_shuttle_audio(mode))
    }

    pub(in crate::live) fn follow_audio_plugins(
        &mut self,
        plugins: vidcut_plugins::ScanConfig,
    ) -> bool {
        self.player
            .as_mut()
            .is_some_and(|p| p.follow_audio_plugins(plugins))
    }

    pub(in crate::live) fn reread_luts(&mut self) {
        if let Some(player) = &mut self.player {
            player.reread_luts();
        }
    }

    pub(in crate::live) fn timeline_playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(player::Player::timeline_playing)
    }

    pub(in crate::live) fn preview_fader(&mut self, track: TrackId, db: f64) -> Option<bool> {
        self.player.as_mut()?.preview_fader(track, db)
    }

    pub(in crate::live) fn preview_bus(&mut self, bus: BusId, db: f64) -> Option<bool> {
        self.player.as_mut()?.preview_bus(bus, db)
    }

    pub(in crate::live) fn clear_bus_preview(&mut self, bus: BusId) -> Option<bool> {
        self.player.as_mut()?.clear_bus_preview(bus)
    }

    pub(in crate::live) fn clear_previews(&mut self) {
        if let Some(player) = &mut self.player {
            player.clear_previews();
        }
    }

    pub(in crate::live) fn set_loudness_running(&self, on: bool) {
        if let Some(player) = &self.player {
            player.loudness().set_running(on);
        }
    }

    pub(in crate::live) fn reset_loudness(&mut self) {
        self.loudness_changes += 1;
        if let Some(player) = &self.player {
            player.loudness().reset(false);
        }
    }

    pub(in crate::live) fn write_loudness_curves(
        &mut self,
        timeline: TimelineId,
        bus: BusOrTrack,
        from: usize,
        points: &[LoudnessPoint],
    ) {
        self.loudness_changes += 1;
        let Some(player) = &self.player else { return };
        for (k, part) in points.chunks(POINTS_AT_ONCE).enumerate() {
            let readings = player.loudness().meters().lock();
            let mut readings = readings.unwrap_or_else(|e| e.into_inner());
            let before = k * POINTS_AT_ONCE;
            let part = (before + 1..).zip(part);
            let part = part.map(|(steps, point)| CurvePoint::after(*point, steps, from == 0));
            (readings.curves).write(timeline, bus, from + before, part);
        }
    }

    pub(in crate::live) fn loudness_readings(
        &self,
    ) -> (bool, Vec<vidcut_project::loudness::BusReading>) {
        self.player.as_ref().map_or_else(
            || (true, Vec::new()),
            |p| {
                let meters = p.loudness().meters().lock();
                let meters = meters.unwrap_or_else(|e| e.into_inner());
                (meters.running, meters.buses.clone())
            },
        )
    }

    pub(in crate::live) fn toggle_audio_scrubbing(&mut self, on: Option<bool>) {
        self.audio_scrubbing = on.unwrap_or(!self.audio_scrubbing);
        if let Some(player) = &mut self.player {
            player.set_scrubbing(self.audio_scrubbing);
        }
    }

    pub(in crate::live) fn audio_scrubbing(&self) -> bool {
        self.audio_scrubbing
    }

    pub(in crate::live) fn playback_post_roll(&self) -> bool {
        self.playback_post_roll
    }

    pub(in crate::live) fn set_playback_post_roll(&mut self, on: Option<bool>) -> bool {
        let next = on.unwrap_or(!self.playback_post_roll);
        if next == self.playback_post_roll {
            return false;
        }
        self.playback_post_roll = next;
        true
    }

    pub(in crate::live) fn looping(&self) -> bool {
        self.looping
    }

    pub(in crate::live) fn toggle_looping(&mut self, on: Option<bool>) {
        self.looping = on.unwrap_or(!self.looping);
    }

    pub(in crate::live) fn fast_review(&self) -> bool {
        self.fast_review
    }

    pub(in crate::live) fn toggle_fast_review(&mut self, on: Option<bool>) {
        self.fast_review = on.unwrap_or(!self.fast_review);
    }

    pub(in crate::live) fn review_speed(&self) -> Option<f64> {
        self.review_speed
    }

    pub(in crate::live) fn set_review_speed(&mut self, rate: Option<f64>) {
        self.review_speed = rate;
    }

    pub(in crate::live) fn take_review_speed(&mut self) -> Option<f64> {
        self.review_speed.take()
    }

    pub(in crate::live) fn timeline_due(&self) -> bool {
        self.timeline_due
    }

    pub(in crate::live) fn set_timeline_due(&mut self, due: bool) {
        self.timeline_due = due;
    }

    pub(in crate::live) fn schedule_timeline(&mut self) {
        self.heard = None;
        self.timeline_due = true;
    }

    pub(in crate::live) fn schedule_preview(&mut self) {
        self.timeline_due = true;
    }

    pub(in crate::live) fn heard(&self) -> Option<Arc<Heard>> {
        self.heard.clone()
    }

    pub(in crate::live) fn set_heard(&mut self, heard: Arc<Heard>) {
        self.heard = Some(heard);
    }

    pub(in crate::live) fn preview_error(&self) -> Option<&str> {
        self.preview_error.as_deref()
    }

    pub(in crate::live) fn wipe_loaded(&self, key: WipeKey, loaded: Option<(u32, u32, Vec<f32>)>) {
        if let Some(viewer) = self.player.as_ref().and_then(player::Player::viewer) {
            viewer.wipe_loaded(key, loaded);
        }
    }

    pub(in crate::live) fn render_stop(&mut self) -> Option<JobId> {
        self.render
            .as_mut()
            .and_then(render_cache::Background::stop_now)
    }

    pub(in crate::live) fn render_touch(&mut self) {
        if let Some(render) = &mut self.render {
            render.touch();
        }
    }

    pub(in crate::live) fn render_take_actions(
        &mut self,
    ) -> (Vec<RenderAction>, Option<Box<RenderCacheWork>>) {
        self.render.as_mut().map_or_else(
            || (Vec::new(), None),
            render_cache::Background::take_actions,
        )
    }

    pub(in crate::live) fn render_set_job(&mut self, id: JobId) {
        if let Some(render) = &mut self.render {
            render.set_running(id);
        }
    }

    pub(in crate::live) fn render_scanned(&mut self, index: Index) -> bool {
        self.render.as_mut().is_some_and(|r| r.on_scanned(index))
    }

    pub(in crate::live) fn render_planned(
        &mut self,
        edits: u64,
        whole: Option<RenderWhole>,
        cache: vidcut_plan::render_cache::Cache,
    ) -> bool {
        self.render
            .as_mut()
            .is_some_and(|r| r.on_planned(edits, whole, cache))
    }

    pub(in crate::live) fn render_progress(
        &mut self,
        id: JobId,
        dir: &Path,
        step: RenderProgress,
    ) -> bool {
        self.render
            .as_mut()
            .is_some_and(|r| r.on_progress(id, dir, step))
    }

    pub(in crate::live) fn render_ended(
        &mut self,
        id: JobId,
        done: bool,
        error: Option<String>,
    ) -> bool {
        self.render
            .as_mut()
            .is_some_and(|r| r.on_ended(id, done, error))
    }

    pub(in crate::live) fn render_plan_failed(&mut self) {
        if let Some(render) = &mut self.render {
            render.on_plan_failed();
        }
    }

    pub(in crate::live) fn render_index_failed(&mut self) {
        if let Some(render) = &mut self.render {
            render.on_index_failed();
        }
    }

    pub(in crate::live) fn render_open(&mut self, project_file: &Path) {
        if let Some(render) = &mut self.render {
            render.open(project_file);
        }
    }

    pub(in crate::live) fn render_files(&self) -> Option<&PlaybackFiles> {
        self.render.as_ref().map(render_cache::Background::files)
    }

    pub(in crate::live) fn render_follow(&mut self, prefs: &Preferences) -> bool {
        self.render.as_mut().is_some_and(|r| r.follow(prefs))
    }

    pub(in crate::live) fn render_plan(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        upscale: bool,
    ) -> bool {
        self.render
            .as_mut()
            .is_some_and(|r| r.plan(project, sheet_id, upscale))
    }

    pub(in crate::live) fn render_recount(&mut self) {
        if let (Some(render), Some(heard)) = (&mut self.render, &self.heard) {
            render.recount(&heard.project);
        }
        self.timeline_due = true;
    }

    pub(in crate::live) fn render_kept(&mut self, project: &Project) -> Option<render_cache::Kept> {
        self.render.as_mut()?.kept(project)
    }

    pub(in crate::live) fn render_status(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> Option<vidcut_commands::CacheStatusAnswer> {
        Some(self.render.as_mut()?.status(project, sheet_id, dry_run))
    }

    pub(in crate::live) fn render_now(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        at: i64,
    ) -> Option<vidcut_commands::CacheStatusAnswer> {
        Some(self.render.as_mut()?.render_now(project, sheet_id, at))
    }

    pub(in crate::live) fn render_delete_all(&mut self, dry_run: bool) -> usize {
        self.render.as_mut().map_or(0, |r| r.delete_all(dry_run))
    }

    pub(in crate::live) fn render_delete_unused(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> usize {
        self.render
            .as_mut()
            .map_or(0, |r| r.delete_unused(project, sheet_id, dry_run))
    }

    pub(in crate::live) fn render_delete_frames(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        ranges: &[(i64, i64, Option<Vec<vidcut_project::model::MediaId>>)],
        dry_run: bool,
    ) -> usize {
        self.render
            .as_mut()
            .map_or(0, |r| r.delete_frames(project, sheet_id, ranges, dry_run))
    }

    pub(in crate::live) fn set_viewer_settings(
        &self,
        decoding: GpuDecoding,
        audio_device: Option<String>,
        audio_plugins: vidcut_plugins::ScanConfig,
    ) {
        if let Some(player) = &self.player {
            player.set_viewer_settings(decoding, audio_device, audio_plugins);
        }
    }

    pub(in crate::live) fn render_clear(
        &mut self,
        projects: &[PathBuf],
        files: &PlaybackFiles,
        has_project: bool,
        dry_run: bool,
    ) -> Result<vidcut_commands::CacheClearAnswer> {
        let Some(render) = &mut self.render else {
            return crate::render_caches::clear(projects, files, dry_run, |_| None);
        };
        let open = has_project.then(|| render.folder());
        crate::render_caches::clear(projects, files, dry_run, |dir| {
            (open.as_deref() == Some(dir)).then(|| render.delete_all(false))
        })
    }

    pub(in crate::live) fn render_line(&self) -> Arc<Vec<Part>> {
        self.render
            .as_ref()
            .map_or_else(Arc::default, render_cache::Background::line)
    }

    pub(in crate::live) fn render_tick(
        &mut self,
        now: Instant,
        rev: Option<u64>,
        busy: bool,
        project: Option<&Project>,
    ) -> Option<Instant> {
        let render = self.render.as_mut()?;
        let mark = render_cache::Mark {
            rev,
            at: self.player.as_ref().map_or(0, |p| p.position(TIMELINE)),
            playing: self.playing,
            busy,
        };
        render.tick(now, mark, project)
    }

    pub(in crate::live) fn watch_drops(
        &mut self,
        now: Instant,
        check: DropCheck,
        project: Option<&Project>,
    ) -> bool {
        let (Some(player), Some(render)) = (&self.player, &mut self.render) else {
            return false;
        };
        let counts = player
            .drop_counts(TIMELINE)
            .filter(|_| check.smart && check.timeline);
        let quiet = check.jobs_idle && !render.rendering() && check.renderer_shown;
        let (speed, position, counts) = counts.unwrap_or_default();
        let sample = drops::Sample {
            counting: speed == 1.0 && quiet,
            motion: player.motion(),
            position,
            fps: check.fps,
            counts,
        };
        let Some(stretch) = self.drops.watch(now, &sample) else {
            return false;
        };
        let Some(p) = project else {
            return false;
        };
        render.mark(p, stretch)
    }

    pub(in crate::live) fn snapshot_part(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            source: self.snap(SOURCE),
            timeline: self.snap(TIMELINE),
            render_cache: self.render_line(),
            audio_scrubbing: self.audio_scrubbing,
            playback_post_roll: self.playback_post_roll,
            loudness: (self.player.as_ref())
                .map_or_else(Default::default, |p| p.loudness().meters().clone()),
            loudness_changes: self.loudness_changes,
            looping: self.looping,
            voiceover: self.voiceover_phase,
            fast_review: self.fast_review,
            preview_error: self.preview_error.clone(),
        }
    }
}
