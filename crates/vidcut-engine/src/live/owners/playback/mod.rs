pub(in crate::live) mod drops;
pub(in crate::live) mod player;
pub(in crate::live) mod render_cache;

pub(crate) use player::speakers;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use vidcut_base::Result;
use vidcut_bridge::{Capture, PlayerId, PlayerSnap};
use vidcut_plan::render::RenderPlan;
use vidcut_project::Project;
use vidcut_project::lookup::ClipSpans;
use vidcut_project::model::{BusId, ClipId, Grade, Picture, SheetId, Title, TrackId};
use vidcut_project::playback::{LoudnessMeter, SubtitleView};
use vidcut_project::render_cache::Part;
use vidcut_settings::preferences::{PlaybackFiles, Preferences, ShuttleAudio};

use crate::live::timeline::Heard;
use crate::live::{FreeTitle, Msg, Presented, SOURCE, TIMELINE};
use crate::preferences::GpuDecoding;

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
    pub(in crate::live) loudness: LoudnessMeter,
    pub(in crate::live) looping: bool,
    pub(in crate::live) fast_review: bool,
    pub(in crate::live) preview_error: Option<String>,
}

pub(in crate::live) struct PlaybackOwner {
    player: player::Player,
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
    render: render_cache::Background,
    drops: drops::Drops,
}

impl PlaybackOwner {
    pub(in crate::live) fn new(
        player: player::Player,
        preview_error: Option<String>,
        tx: Sender<Msg>,
        prefs: &Preferences,
    ) -> Self {
        Self {
            player,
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
            render: render_cache::Background::new(tx, prefs),
            drops: drops::Drops::default(),
        }
    }

    pub(in crate::live) fn reset_for_project(&mut self) {
        self.player.unload(SOURCE);
        self.player.unload(TIMELINE);
        self.skipping = None;
        self.player.end_audition();
        self.free_title = None;
        self.free_pictures.clear();
        self.title_preview = None;
        self.heard = None;
    }

    pub(in crate::live) fn set_subtitles(&mut self, view: Option<SubtitleView>) {
        self.player.set_subtitles(view);
    }

    pub(in crate::live) fn set_source_subtitles(&mut self, view: Option<SubtitleView>) {
        self.player.set_source_subtitles(view);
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
        self.player.preview_pictures(pictures.clone());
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
        self.player.preview_grade(grade);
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
        self.player.skipping()
    }

    pub(in crate::live) fn set_skipping(&mut self, parts: Option<Vec<ClipSpans>>) {
        self.skipping = parts;
    }

    pub(in crate::live) fn auditioning(&self) -> bool {
        self.player.auditioning()
    }

    pub(in crate::live) fn audition(
        &mut self,
        plan: RenderPlan,
        at: i64,
        speed: f64,
        skips: Option<Vec<(i64, i64)>>,
    ) -> Option<u64> {
        self.player.audition(plan, at, speed, skips)
    }

    pub(in crate::live) fn end_audition(&mut self) -> Option<u64> {
        self.player.end_audition()
    }

    pub(in crate::live) fn picture_landed(&mut self) {
        self.player.picture_landed();
    }

    pub(in crate::live) fn presented(&mut self, motion: u64, frame: Option<i64>) {
        self.player.presented(motion, frame);
    }

    pub(in crate::live) fn present_due(&mut self, now: Instant, tx: &Sender<Msg>) -> Option<u64> {
        let motion = self.player.present_due(now)?;
        let tx = tx.clone();
        let done: Presented = Box::new(move |frame| {
            let _ = tx.send(Msg::Presented { motion, frame });
        });
        match self.player.viewer() {
            Some(viewer) => viewer.present(done),
            None => done(None),
        }
        Some(motion)
    }

    pub(in crate::live) fn capture(&self, done: Capture) {
        match self.player.viewer() {
            Some(viewer) => viewer.capture(done),
            None => done(Err(vidcut_base::Error::internal("there is no viewer"))),
        }
    }

    pub(in crate::live) fn bounce(&mut self) {
        self.player.bounce();
    }

    pub(in crate::live) fn next_change(&self, now: Instant) -> Option<Duration> {
        self.player.next_change(now)
    }

    pub(in crate::live) fn position(&self, id: PlayerId) -> i64 {
        self.player.position(id)
    }

    pub(in crate::live) fn target(&self) -> i64 {
        self.player.target()
    }

    pub(in crate::live) fn motion(&self) -> u64 {
        self.player.motion()
    }

    pub(in crate::live) fn shown(&self) -> u64 {
        self.player.shown()
    }

    pub(in crate::live) fn failure(&self) -> Option<String> {
        self.player.failure()
    }

    pub(in crate::live) fn error(&self) -> Option<&str> {
        self.player.error().map(String::as_str)
    }

    pub(in crate::live) fn stats(&self) -> Option<vidcut_bridge::PlayerStats> {
        self.player.stats()
    }

    pub(in crate::live) fn playing(&self) -> bool {
        self.player.playing()
    }

    pub(in crate::live) fn sync_playing(&mut self) -> (bool, bool) {
        let playing = self.player.playing();
        let changed = playing != self.playing;
        self.playing = playing;
        (playing, changed)
    }

    pub(in crate::live) fn ready_pair(&self) -> (bool, bool) {
        (
            self.player.snap(SOURCE).ready,
            self.player.snap(TIMELINE).ready,
        )
    }

    pub(in crate::live) fn snap(&self, id: PlayerId) -> PlayerSnap {
        self.player.snap(id)
    }

    pub(in crate::live) fn misses(&self) -> (u64, u64) {
        self.player.misses()
    }

    pub(in crate::live) fn is_loaded(&self, id: PlayerId) -> bool {
        self.player.is_loaded(id)
    }

    pub(in crate::live) fn load(
        &mut self,
        id: PlayerId,
        plan: RenderPlan,
        timeline: Option<Arc<dyn vidcut_play::player::Timeline>>,
        at: Option<i64>,
    ) -> Option<u64> {
        self.player.load(id, plan, timeline, at)
    }

    pub(in crate::live) fn unload(&mut self, id: PlayerId) {
        self.player.unload(id);
    }

    pub(in crate::live) fn show(&mut self, id: PlayerId) -> Option<u64> {
        self.player.show(id)
    }

    pub(in crate::live) fn seek(&mut self, id: PlayerId, frame: i64, sound: bool) -> Option<u64> {
        self.player.seek(id, frame, sound)
    }

    pub(in crate::live) fn step(&mut self, frames: i64) -> u64 {
        self.player.step(frames)
    }

    pub(in crate::live) fn play_with(&mut self, speed: f64, smooth: bool) {
        self.player.play_with(speed, smooth);
    }

    pub(in crate::live) fn smooth_play(&mut self, speed: f64) {
        self.player.smooth_play(speed);
    }

    pub(in crate::live) fn pause(&mut self) {
        self.player.pause();
    }

    pub(in crate::live) fn bounds(&self) -> Option<((i64, i64), player::Wrap)> {
        self.player.bounds()
    }

    pub(in crate::live) fn set_bounds(&mut self, bounds: Option<((i64, i64), player::Wrap)>) {
        self.player.set_bounds(bounds);
    }

    pub(in crate::live) fn set_loop(&mut self, on: bool, marks: Option<(i64, i64)>) {
        self.player.set_loop(on, marks);
    }

    pub(in crate::live) fn muted(&self) -> bool {
        self.player.muted()
    }

    pub(in crate::live) fn set_muted(&mut self, muted: bool) {
        self.player.set_muted(muted);
    }

    pub(in crate::live) fn audio_device(&self) -> Option<&str> {
        self.player.audio_device()
    }

    pub(in crate::live) fn audio_error(&self) -> Option<String> {
        self.player.audio_error()
    }

    pub(in crate::live) fn audio_notice(&self) -> Option<String> {
        self.player.audio_notice()
    }

    pub(in crate::live) fn follow_decoding(&mut self, decoding: GpuDecoding) -> bool {
        self.player.follow_decoding(decoding)
    }

    pub(in crate::live) fn follow_audio(&mut self, device: Option<String>) -> bool {
        self.player.follow_audio(device)
    }

    pub(in crate::live) fn follow_shuttle_audio(&mut self, mode: ShuttleAudio) -> bool {
        self.player.follow_shuttle_audio(mode)
    }

    pub(in crate::live) fn reread_luts(&mut self) {
        self.player.reread_luts();
    }

    pub(in crate::live) fn timeline_playing(&self) -> bool {
        self.player.timeline_playing()
    }

    pub(in crate::live) fn preview_fader(&mut self, track: TrackId, db: f64) -> Option<bool> {
        self.player.preview_fader(track, db)
    }

    pub(in crate::live) fn preview_bus(&mut self, bus: BusId, db: f64) -> Option<bool> {
        self.player.preview_bus(bus, db)
    }

    pub(in crate::live) fn clear_bus_preview(&mut self, bus: BusId) -> Option<bool> {
        self.player.clear_bus_preview(bus)
    }

    pub(in crate::live) fn clear_previews(&mut self) {
        self.player.clear_previews();
    }

    pub(in crate::live) fn set_loudness_running(&self, on: bool) {
        let mut meter = self
            .player
            .loudness()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if on {
            meter.start();
        } else {
            meter.pause();
        }
    }

    pub(in crate::live) fn reset_loudness(&self) {
        self.player
            .loudness()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reset();
    }

    pub(in crate::live) fn loudness_reading(&self) -> vidcut_project::loudness::Reading {
        self.player
            .loudness()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reading()
    }

    pub(in crate::live) fn toggle_audio_scrubbing(&mut self, on: Option<bool>) {
        self.audio_scrubbing = on.unwrap_or(!self.audio_scrubbing);
        self.player.set_scrubbing(self.audio_scrubbing);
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

    pub(in crate::live) fn render_stop(&mut self) {
        self.render.stop();
    }

    pub(in crate::live) fn render_touch(&mut self) {
        self.render.touch();
    }

    pub(in crate::live) fn render_event(&mut self, event: render_cache::Event) -> bool {
        self.render.event(event)
    }

    pub(in crate::live) fn render_open(&mut self, project_file: &Path) {
        self.render.open(project_file);
    }

    pub(in crate::live) fn render_files(&self) -> &PlaybackFiles {
        self.render.files()
    }

    pub(in crate::live) fn render_follow(&mut self, prefs: &Preferences) -> bool {
        self.render.follow(prefs)
    }

    pub(in crate::live) fn render_plan(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        upscale: bool,
    ) -> bool {
        self.render.plan(project, sheet_id, upscale)
    }

    pub(in crate::live) fn render_recount(&mut self) {
        if let Some(heard) = &self.heard {
            self.render.recount(&heard.project);
        }
        self.timeline_due = true;
    }

    pub(in crate::live) fn render_kept(&mut self, project: &Project) -> Option<render_cache::Kept> {
        self.render.kept(project)
    }

    pub(in crate::live) fn render_status(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> vidcut_commands::CacheStatusAnswer {
        self.render.status(project, sheet_id, dry_run)
    }

    pub(in crate::live) fn render_now(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        at: i64,
    ) -> vidcut_commands::CacheStatusAnswer {
        self.render.render_now(project, sheet_id, at)
    }

    pub(in crate::live) fn render_delete_all(&mut self, dry_run: bool) -> usize {
        self.render.delete_all(dry_run)
    }

    pub(in crate::live) fn render_delete_unused(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> usize {
        self.render.delete_unused(project, sheet_id, dry_run)
    }

    pub(in crate::live) fn render_delete_frames(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        ranges: &[(i64, i64, Option<Vec<vidcut_project::model::MediaId>>)],
        dry_run: bool,
    ) -> usize {
        self.render
            .delete_frames(project, sheet_id, ranges, dry_run)
    }

    pub(in crate::live) fn render_clear(
        &mut self,
        projects: &[PathBuf],
        has_project: bool,
        dry_run: bool,
    ) -> Result<vidcut_commands::CacheClearAnswer> {
        let open = has_project.then(|| self.render.folder());
        let render = &mut self.render;
        crate::render_caches::clear(projects, dry_run, |dir| {
            (open.as_deref() == Some(dir)).then(|| render.delete_all(false))
        })
    }

    pub(in crate::live) fn render_line(&self) -> Arc<Vec<Part>> {
        self.render.line()
    }

    pub(in crate::live) fn render_tick(
        &mut self,
        now: Instant,
        rev: Option<u64>,
        busy: bool,
        project: Option<&Project>,
    ) -> Option<Instant> {
        let mark = render_cache::Mark {
            rev,
            at: self.player.position(TIMELINE),
            playing: self.playing,
            busy,
        };
        self.render.tick(now, mark, project)
    }

    pub(in crate::live) fn watch_drops(
        &mut self,
        now: Instant,
        check: DropCheck,
        project: Option<&Project>,
    ) -> bool {
        let counts = self
            .player
            .drop_counts(TIMELINE)
            .filter(|_| check.smart && check.timeline);
        let quiet = check.jobs_idle && !self.render.rendering() && check.renderer_shown;
        let (speed, position, counts) = counts.unwrap_or_default();
        let sample = drops::Sample {
            counting: speed == 1.0 && quiet,
            motion: self.player.motion(),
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
        self.render.mark(p, stretch)
    }

    pub(in crate::live) fn snapshot_part(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            source: self.player.snap(SOURCE),
            timeline: self.player.snap(TIMELINE),
            render_cache: self.render.line(),
            audio_scrubbing: self.audio_scrubbing,
            playback_post_roll: self.playback_post_roll,
            loudness: self.player.loudness().clone(),
            looping: self.looping,
            fast_review: self.fast_review,
            preview_error: self.preview_error.clone(),
        }
    }
}
