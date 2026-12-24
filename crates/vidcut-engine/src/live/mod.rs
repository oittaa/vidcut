pub(crate) mod areas;
mod dispatch;
pub(crate) mod draw;
mod export;
mod handle;
pub(crate) mod helpers;
mod owners;
mod playback;
mod render_work;
mod stats;
#[cfg(test)]
mod tests;
mod timeline;
mod types;
mod viewer;
mod window;
use dispatch::CalcStep;
use handle::{
    CLIENT_POLL, DUCK_KEPT, JOBS_KEPT, MASK_FAILS_KEPT, POSITIONS_KEPT, Shown, SourceContent,
    Until, WAIT_LIMIT, Wait, make_thumbs, media_version, nested_timeline_marks, timeline_marks,
};
pub use handle::{Handle, start};
pub(crate) use helpers::render_cache;
use helpers::*;
pub(crate) use owners::jobs::spawn as job_spawn;
use owners::playback::player;
pub(crate) use owners::playback::speakers;
use owners::project;
pub use types::*;
use vidcut_bridge::*;
use vidcut_commands::{Client, ClientKind, Envelope, Response};
use vidcut_project::model::{MediaId, SheetId, TimelineId};
pub use window::for_window;

use crate::link::{self, Instance};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_project::Project;

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
const HEARING_VIDEO: usize = 1 << 30;

struct Live {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    messages: owners::messages::MessagesOwner,
    settings: owners::settings::SettingsOwner,
    jobs: owners::jobs::JobsOwner,
    media_facts: owners::media_facts::MediaFactsOwner,
    workspace: owners::workspace::WorkspaceOwner,
    playback: owners::playback::PlaybackOwner,
    project: owners::project::ProjectOwner,
    published_ready: (bool, bool),
    notify: Arc<dyn Fn() + Send + Sync>,
    renderer: Arc<dyn Renderer>,
    instance: Option<Instance>,
    waits: Vec<Wait>,
    next_capture: u64,
    seq: u64,
    dirty: bool,
    answers: Vec<Answering>,
    headless: bool,
}

struct HeadlessRenderer;

impl Renderer for HeadlessRenderer {
    fn capture_window(&self, _: Capture) {}
    fn window(&self, _: WindowChange) {}
    fn quit(&self) {}
}

pub fn playback_files_from_disk() -> Result<vidcut_settings::preferences::PlaybackFiles> {
    owners::settings::SettingsOwner::playback_files_from_disk()
}

pub fn run_headless(
    project: Option<&std::path::Path>,
    envelope: Envelope,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(&ProgressReport),
) -> Result<Response> {
    let mut live = Live::new_headless(project.map(std::path::Path::to_path_buf));
    live.run_one(envelope, cancel, progress)
}

const SOURCE: PlayerId = PlayerId::Source;
const TIMELINE: PlayerId = PlayerId::Timeline;

pub(in crate::live) fn set_player_budget(budget: vidcut_play::player::Budget) {
    vidcut_play::player::set_budget(budget);
}

pub(in crate::live) fn apply_process_settings(
    prefs: &vidcut_settings::preferences::Preferences,
    cache_policy: vidcut_storage::cache::Policy,
    player_budget: vidcut_play::player::Budget,
) {
    vidcut_media::gpus::choose(&prefs.gpu.device);
    vidcut_media::decode::braw::set_sdk_path(&prefs.camera_raw.braw_sdk);
    vidcut_storage::cache::set_policy(cache_policy);
    set_player_budget(player_budget);
}

impl Live {
    fn new_headless(project: Option<PathBuf>) -> Self {
        crate::cache_store::ready();
        let settings = owners::settings::SettingsOwner::headless();
        apply_process_settings(
            settings.prefs(),
            settings.cache_policy(),
            vidcut_play::player::Budget::both(0),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            tx,
            rx,
            messages: owners::messages::MessagesOwner::new(),
            settings,
            jobs: owners::jobs::JobsOwner::new(),
            media_facts: owners::media_facts::MediaFactsOwner::headless(),
            workspace: owners::workspace::WorkspaceOwner::new(),
            playback: owners::playback::PlaybackOwner::headless(),
            project: owners::project::ProjectOwner::headless(project),
            published_ready: (false, false),
            notify: Arc::new(|| {}),
            renderer: Arc::new(HeadlessRenderer),
            instance: None,
            waits: Vec::new(),
            next_capture: 1,
            seq: 0,
            dirty: false,
            answers: Vec::new(),
            headless: true,
        }
    }

    fn run_one(
        &mut self,
        envelope: Envelope,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(&ProgressReport),
    ) -> Result<Response> {
        let (tx, reply_rx) = std::sync::mpsc::channel();
        let mut cancelled = cancel.load(std::sync::atomic::Ordering::Relaxed);
        self.request(
            envelope,
            Origin::Headless,
            None,
            Some(Reply {
                tx,
                cancel: cancel.clone(),
                notice: false,
                wake: None,
            }),
        );
        let outcome = 'wait: loop {
            for a in self.answers.extract_if(.., |a| a.save.is_none()) {
                reply(Some(a.reply), a.result);
            }
            loop {
                match reply_rx.try_recv() {
                    Ok(ReplyEvent::Progress(r)) => progress(&r),
                    Ok(ReplyEvent::Done(r)) => break 'wait *r,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break 'wait Err(Error::internal(
                            "headless engine closed without replying",
                        ));
                    }
                }
            }
            if !cancelled && cancel.load(std::sync::atomic::Ordering::Relaxed) {
                cancelled = true;
                self.jobs.cancel_all_but(None);
            }
            match self.rx.recv_timeout(CLIENT_POLL) {
                Ok(msg) => {
                    if !self.handle(msg) {
                        break 'wait Err(Error::internal("headless engine stopped"));
                    }
                    while let Ok(msg) = self.rx.try_recv() {
                        if !self.handle(msg) {
                            break 'wait Err(Error::internal("headless engine stopped"));
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    break 'wait Err(Error::internal("headless engine stopped"));
                }
            }
        };
        self.shutdown();
        outcome
    }

    fn sheet(&self) -> SheetId {
        self.project.open_sheet()
    }

    pub(super) fn run(&mut self, shared: &Mutex<Arc<Snapshot>>) {
        loop {
            let wake = self.tick(Instant::now());
            self.publish(shared);
            for a in self.answers.extract_if(.., |a| a.save.is_none()) {
                reply(Some(a.reply), a.result);
            }
            let msg = match wake {
                Some(at) => {
                    match self
                        .rx
                        .recv_timeout(at.saturating_duration_since(Instant::now()))
                    {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match self.rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };
            if let Some(msg) = msg
                && !self.handle(msg)
            {
                break;
            }
            while let Ok(msg) = self.rx.try_recv() {
                if !self.handle(msg) {
                    self.shutdown();
                    return;
                }
            }
        }
        self.shutdown();
    }

    pub(super) fn flush_render_actions(&mut self) {
        let (actions, start_cache) = self.playback.render_take_actions();
        for action in actions {
            match action {
                render_work::RenderAction::Cancel(id) => self.jobs.cancel_unlisted(id),
                render_work::RenderAction::StartIndex { dir } => {
                    self.jobs.start_background(
                        JobKind::RenderIndex,
                        "playback",
                        owners::jobs::JobWork::RenderIndex { dir },
                        &self.tx,
                    );
                }
                render_work::RenderAction::StartPlan(work) => {
                    self.jobs.start_background(
                        JobKind::RenderPlan,
                        "playback",
                        owners::jobs::JobWork::RenderPlan(work),
                        &self.tx,
                    );
                }
            }
        }
        if let Some(work) = start_cache {
            let id = self.jobs.start_background(
                JobKind::RenderCache,
                "playback",
                owners::jobs::JobWork::RenderCache(work),
                &self.tx,
            );
            self.playback.render_set_job(id);
        }
    }

    pub(super) fn start_color_work(&mut self) {
        if let Some(project) = self.project.take_color_work() {
            self.jobs.start_background(
                JobKind::Colors,
                "project",
                owners::jobs::JobWork::Colors(project),
                &self.tx,
            );
        }
    }

    pub(super) fn shutdown(&mut self) {
        let recording = self.playback.stop_voiceover();
        if let Some(id) = self.playback.render_stop() {
            self.jobs.cancel_unlisted(id);
        }
        self.jobs.cancel_all_but(recording);
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.jobs.has_active() {
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Msg::JobFinished {
                    id,
                    outcome,
                    pieces,
                }) => {
                    self.jobs.log_ended(id, &outcome, &pieces);
                    match *outcome {
                        owners::jobs::JobOutcome::Export {
                            result,
                            rendered_clips,
                        } => self.job_done(id, result, rendered_clips, pieces),
                        owners::jobs::JobOutcome::Failed { error, .. } => {
                            if self.jobs.is_listed(id) {
                                self.job_ended(id, &Err(error), Vec::new());
                            } else {
                                self.jobs.finish_unlisted(id, &self.tx);
                            }
                            if let Some(job) = self.jobs.take_waiting_job(id) {
                                reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
                            }
                            if let Some((_, _, job)) = self.jobs.take_after_tracks(Some(id)) {
                                reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
                            }
                        }
                        outcome => {
                            self.jobs.finish_unlisted(id, &self.tx);
                            if let Some(job) = self.jobs.take_waiting_job(id) {
                                let closed = Error::no_instance("the vidcut GUI closed");
                                let closed = match outcome {
                                    owners::jobs::JobOutcome::Need(Ok(v)) => v.kept(closed),
                                    _ => closed,
                                };
                                reply(job.reply, Err(closed));
                            }
                        }
                    }
                }
                Ok(Msg::JobUpdate { id, update }) => {
                    if let JobUpdate::Planned(plan) = *update {
                        self.jobs.mark_planned(id, plan);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        for w in std::mem::take(&mut self.waits) {
            reply(
                w.job.reply,
                Err(Error::no_instance("the vidcut GUI closed")),
            );
        }
        for job in self.jobs.drain_shutdown() {
            reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
        }
        self.close_project();
        for a in self.answers.drain(..) {
            reply(Some(a.reply), a.result);
        }
        if let Some(i) = &self.instance {
            link::unregister(i);
        }
    }

    fn preview(&mut self, preview: vidcut_bridge::Preview) -> bool {
        use vidcut_bridge::Preview;
        if let Preview::Subtitles(view) = preview {
            self.playback.set_subtitles(view);
            return false;
        }
        self.playback.render_touch();
        match preview {
            Preview::Audition(a) => return self.audition(a),
            Preview::Skip(parts) => return self.set_skipping(parts),
            Preview::History(at) => return self.preview_step(at),
            Preview::Title(title) => {
                if self.playback.set_title_preview(title) {
                    self.schedule_preview();
                    (self.notify)();
                }
            }
            Preview::Pictures(pictures) => {
                if self.playback.set_free_pictures(pictures) {
                    self.schedule_preview();
                    (self.notify)();
                }
            }
            Preview::Grade(grade) => {
                self.playback.preview_grade(grade);
                (self.notify)();
            }
            Preview::FreeTitle(title) => {
                if self.playback.set_free_title(title) {
                    self.schedule_preview();
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn handle(&mut self, msg: Msg) -> bool {
        let mut changed = true;
        match msg {
            Msg::Request {
                envelope,
                origin,
                project,
                reply,
            } => self.request(*envelope, origin, project, reply),
            Msg::Preview(p) => changed = self.preview(*p),
            Msg::Picture => {
                self.playback.picture_landed();
                self.present_due();
                changed = self.ready_changed();
            }
            Msg::Presented { motion, frame } => {
                self.playback.presented(motion, frame);
                changed = false;
            }
            Msg::Captured { id, result } => self.captured(id, result),
            Msg::SoundFailed(e) => self.notice(format!("timeline preview: {e}"), true),
            Msg::DuckWanted(missing) => self.measure_ducking(missing),
            Msg::WipeWanted(req) => {
                self.jobs.start_background(
                    JobKind::Wipe,
                    "playback",
                    owners::jobs::JobWork::Wipe {
                        req,
                        gpu_decoding: self.settings.gpu_decoding(),
                    },
                    &self.tx,
                );
                changed = false;
            }
            Msg::PreferencesChanged => {
                let reloaded = self.settings.reload_preferences(&self.tx);
                changed = self.apply_preferences(reloaded);
            }
            Msg::OmarchyChanged => {
                changed = false;
                self.settings.schedule_omarchy(Instant::now());
            }
            Msg::Saved => {
                let saved = self.project.saved();
                changed = self.saved(saved);
            }
            Msg::Missing { media, proxies } => {
                let fonts: Vec<MediaId> = self
                    .project
                    .project()
                    .map(|p| {
                        p.pool_media()
                            .filter(|m| m.is_font())
                            .map(|m| m.id)
                            .collect()
                    })
                    .unwrap_or_default();
                let update = self.media_facts.apply_missing(media, proxies, &fonts);
                if (update.font_changed && self.project.update_snap_fonts())
                    || (update.proxies_changed
                        && self
                            .project
                            .project()
                            .is_some_and(|p| p.settings.use_proxies))
                {
                    self.schedule_timeline();
                    self.refresh_source();
                }
                if !update.lost.is_empty() {
                    self.make_proxies(Some(&update.lost));
                }
            }
            Msg::JobUpdate { id, update } => match *update {
                JobUpdate::Planned(plan) => self.job_planned(id, plan),
                JobUpdate::Progress { output, progress } => {
                    self.jobs.record_progress(id, output, progress)
                }
                JobUpdate::Note(note) => {
                    if let vidcut_project::export::notes::Note::NotRewound { why } = &note {
                        self.notice(format!("export {id} isn't rewound: {why}"), true);
                    }
                    if self.jobs.record_note(id, note) {
                        self.dirty = true;
                    }
                }
                JobUpdate::Voiceover(cue) => {
                    if self.playback.voiceover_waits(id) {
                        self.set_viewer(vidcut_commands::ViewerMode::Timeline);
                        if self.playback.timeline_due() {
                            self.refresh_timeline(None);
                        }
                        match cue {
                            crate::voiceover::Cue::Heard => self.playback.ready_voiceover(),
                            crate::voiceover::Cue::Starts(_) => self.playback.start_voiceover(),
                        }
                    }
                }
                JobUpdate::RenderCache { dir, step } => {
                    let recount = self.playback.render_progress(id, &dir, step);
                    self.flush_render_actions();
                    if recount {
                        self.recount_render_cache();
                    } else {
                        changed = false;
                    }
                }
            },
            Msg::JobFinished {
                id,
                outcome,
                pieces,
            } => changed = self.job_finished(id, *outcome, pieces),
            Msg::WindowTask(work) => {
                self.jobs.start_background(
                    JobKind::Command,
                    "window",
                    owners::jobs::JobWork::WindowWork(work),
                    &self.tx,
                );
                changed = false;
            }
            Msg::DropSyncSound(sound) => {
                owners::jobs::spawn::drop_sync_sound(sound);
                changed = false;
            }
            Msg::Shutdown => return false,
        }
        self.dirty |= changed;
        true
    }

    pub(super) fn watch_drops(&mut self, now: Instant) {
        let project = self.project.project();
        let settings = project.map(|p| &p.settings);
        let smart =
            settings.is_some_and(|s| s.render_cache == vidcut_project::model::RenderCache::Smart);
        let fps = settings.map_or(0.0, |s| s.fps.as_f64());
        let timeline = PlayerId::of(self.workspace.viewer()) == TIMELINE;
        if self.playback.watch_drops(
            now,
            owners::playback::DropCheck {
                smart,
                timeline,
                jobs_idle: !self.jobs.has_listed_active(),
                renderer_shown: self.renderer.shown(),
                fps,
            },
            project,
        ) {
            self.recount_render_cache();
        }
    }

    pub(super) fn present_due(&mut self) {
        if let Some(motion) = self.playback.present_due(Instant::now(), &self.tx) {
            vidcut_log::debug!(
                "{:?}: present motion {motion}",
                PlayerId::of(self.workspace.viewer())
            );
        }
    }

    pub(super) fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut soonest = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if self.playback.timeline_due() {
            self.refresh_timeline(None);
        }
        let (omarchy_due, theme) = self.settings.tick_omarchy(now, &self.tx);
        if let Some(due) = omarchy_due {
            soonest(due);
        }
        if let Some(theme) = theme {
            if theme.changed {
                self.dirty = true;
            }
            if let Some(e) = theme.notice {
                self.notice(e, true);
            }
        }
        self.present_due();
        self.playback.bounce();
        if self.playback.shown() < self.playback.motion() {
            soonest(now + Duration::from_millis(5));
        }
        let (playing, playing_changed) = self.playback.sync_playing();
        if playing_changed {
            self.dirty = true;
        }
        if let Some(d) = self.playback.next_change(now) {
            self.dirty = true;
            soonest(now + d.max(Duration::from_millis(2)));
        } else if playing {
            soonest(now + Duration::from_millis(10));
        }
        let (waits, phase_changed) = self.playback.sync_voiceover();
        if phase_changed {
            self.dirty = true;
        }
        if waits {
            soonest(now + Duration::from_millis(10));
        }
        let audio = self.playback.audio_notice();
        if self.messages.sync_audio_notice(audio) {
            self.dirty = true;
        }
        self.sync_tape_selection();
        self.sync_camera();
        self.sync_loop();
        self.follow_review();
        let (preview_due, preview_work) = self.project.take_due_preview(now);
        if let Some(due) = preview_due {
            soonest(due);
        }
        if let Some(work) = preview_work {
            self.jobs.start_background(
                JobKind::HistoryPreview,
                "project",
                owners::jobs::JobWork::HistoryPreview(Box::new(work)),
                &self.tx,
            );
        }
        let rev = self.project.rev();
        let project = self.project.project();
        if let Some(due) =
            self.playback
                .render_tick(now, rev, self.jobs.has_listed_active(), project)
        {
            soonest(due);
        }
        self.flush_render_actions();
        self.watch_drops(now);
        self.flush_render_actions();
        let mut i = 0;
        while i < self.waits.len() {
            if matches!(self.waits[i].until, Until::Settled { .. }) && self.settled() {
                let id = self.capture_viewer();
                if let Until::Settled { out } = &mut self.waits[i].until {
                    let out = std::mem::take(out);
                    self.waits[i].until = Until::Capture {
                        id,
                        out,
                        player: Some(PlayerId::of(self.workspace.viewer())),
                    };
                }
            }
            let w = &self.waits[i];
            let outcome = match w.until {
                Until::Shown { motion, at, wrap } => {
                    let target = self.playback.target();
                    let overtaken = target != at;
                    if overtaken && matches!(w.job.origin, Origin::Gui { .. }) {
                        Some(Ok(self.state_response_as(wrap)))
                    } else if overtaken {
                        Some(Err(Error::conflict(format!(
                            "another seek moved the viewer to frame {target} before frame {at} \
                             showed"
                        ))))
                    } else if let Some(e) = self.playback.failure() {
                        Some(Err(Error::media(format!("preview: {e}"))))
                    } else if self.playback.shown() >= self.playback.motion()
                        && self.playback.shown() >= motion
                    {
                        Some(match self.playback.error() {
                            Some(e) => Err(Error::media(format!("preview: {e}"))),
                            None => Ok(self.state_response_as(wrap)),
                        })
                    } else {
                        None
                    }
                }
                Until::Capture { .. } | Until::Settled { .. } => None,
                Until::Job { ref id } => self.jobs.finished_answer(*id),
            };
            let expired = w.deadline.is_some_and(|d| now >= d);
            let outcome = match outcome {
                Some(r) => Some(r),
                None if expired => Some(match &w.until {
                    Until::Shown { .. } => {
                        Err(Error::internal("timed out waiting for the frame to show"))
                    }
                    Until::Capture { .. } => {
                        Err(Error::internal("timed out waiting for the picture"))
                    }
                    Until::Settled { .. } => Err(Error::internal(
                        "timed out waiting for the viewer to settle",
                    )),
                    Until::Job { id } => self.job_report(*id).map(|r| Response {
                        result: vidcut_commands::Answer::Export(
                            vidcut_commands::ExportAnswer::JobsWait(Box::new(r)),
                        ),
                        ..Response::default()
                    }),
                }),
                None => None,
            };
            match outcome {
                Some(result) => {
                    let w = self.waits.swap_remove(i);
                    self.finish(w.job, result);
                }
                None => {
                    if let Some(d) = w.deadline {
                        soonest(d);
                    }
                    i += 1;
                }
            }
        }
        next
    }

    pub(super) fn ready_changed(&self) -> bool {
        self.published_ready != self.playback.ready_pair()
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        let messages = self.messages.snapshot_part();
        let settings = self.settings.snapshot_part();
        let jobs = self.jobs.snapshot_part();
        let media_facts = self.media_facts.snapshot_part();
        let workspace = self.workspace.snapshot_part();
        let playback = self.playback.snapshot_part();
        let project = self.project.snapshot_part();
        Snapshot {
            seq: self.seq,
            pid: std::process::id(),
            socket: self.instance.as_ref().map(|i| i.socket.clone()),
            project: project.project,
            viewer: workspace.viewer,
            viewer_frame: workspace.viewer_frame,
            last_source: workspace.last_source,
            source: playback.source,
            timeline: playback.timeline,
            source_media: workspace.source_media,
            source_generator: workspace.source_generator,
            source_compound: workspace.source_compound,
            source_loaded_timeline: workspace.source_loaded_timeline,
            timeline_open_seq: workspace.timeline_open_seq,
            source_timeline: workspace.source_timeline,
            playheads: workspace.playheads,
            source_grid: workspace.source_grid,
            multi_marks: workspace.multi_marks,
            multi_alone: workspace.multi_alone,
            multicam: workspace.multicam,
            angle_tracks: workspace.angle_tracks,
            multicam_grid: workspace.multicam_grid,
            multicam_page: self.shown_page(),
            tape: workspace.tape,
            selection: workspace.selection,
            pool: workspace.pool,
            clipboard: workspace.clipboard,
            copied_clip: workspace.copied_clip,
            key_clipboard: workspace.key_clipboard,
            automation_clipboard: workspace.automation_clipboard,
            node_clipboard: workspace.node_clipboard,
            grade_clipboard: workspace.grade_clipboard,
            window_clipboard: workspace.window_clipboard,
            notices: messages.notices,
            thumbs: media_facts.thumbs,
            missing: media_facts.missing,
            transcribed: media_facts.transcribed,
            fillers: settings.fillers,
            lost_proxies: media_facts.lost_proxies,
            render_cache: playback.render_cache,
            proxy_dir: media_facts.proxy_dir,
            still_dir: media_facts.still_dir,
            powergrades: project.powergrades,
            powergrades_dir: project.powergrades_dir,
            waveforms: media_facts.waveforms,
            jobs: jobs.jobs,
            audio_scrubbing: playback.audio_scrubbing,
            playback_post_roll: playback.playback_post_roll,
            shuttle_audio: settings.shuttle_audio,
            shuttle_ramp: settings.shuttle_ramp,
            shuttle_step: settings.shuttle_step,
            loudness: playback.loudness,
            loudness_changes: playback.loudness_changes,
            loudness_absolute: settings.loudness_absolute,
            loudness_history: settings.loudness_history,
            looping: playback.looping,
            voiceover: playback.voiceover,
            fast_review: playback.fast_review,
            video_only: workspace.video_only,
            audio_only: workspace.audio_only,
            edit_only_rev: workspace.edit_only_rev,
            source_controls: workspace.source_controls,
            source_controls_rev: workspace.source_controls_rev,
            stats: settings.stats,
            timecode_display: settings.timecode_display,
            timer1_origin: settings.timer1_origin,
            guides: settings.guides,
            scopes: settings.scopes,
            favorite_effects: settings.favorite_effects,
            lut_folders: settings.lut_folders,
            luts: settings.luts,
            luts_read: settings.luts_read,
            show_upscale: settings.show_upscale,
            decompose_on_edit: settings.decompose_on_edit,
            create_tracks_on_edit: settings.create_tracks_on_edit,
            automation_glide_ms: settings.automation_glide_ms,
            fast_nudge_frames: settings.fast_nudge_frames,
            pre_roll_secs: settings.pre_roll_secs,
            post_roll_secs: settings.post_roll_secs,
            show_playhead_shadow: settings.show_playhead_shadow,
            pre_playhead_shadow_frames: settings.pre_playhead_shadow_frames,
            post_playhead_shadow_frames: settings.post_playhead_shadow_frames,
            trim_editor_single_viewer: settings.trim_editor_single_viewer,
            prioritize_in_out_paste: settings.prioritize_in_out_paste,
            switching_clips: settings.switching_clips,
            show_thumbnails: settings.show_thumbnails,
            disable_thumbnail_refresh: settings.disable_thumbnail_refresh,
            bindings: settings.bindings,
            index_layout: settings.index_layout,
            index_layouts: settings.index_layouts,
            preview_error: playback.preview_error,
            theme: settings.theme,
            layout_locked: settings.layout_locked,
            active_layout: settings.active_layout,
            layout_prefs_rev: settings.layout_prefs_rev,
            history_preview: project.history_preview,
            flash: messages.flash,
            registers: project.registers,
        }
    }

    pub(super) fn close_project(&mut self) {
        self.playback.leave_voiceover(None);
        let saved = self.project.close();
        self.saved(saved);
    }

    fn saved(&mut self, saved: Vec<vidcut_storage::live_file::Saved>) -> bool {
        let mut told = false;
        for vidcut_storage::live_file::Saved { no, result } in saved {
            let waiting = |a: &&mut Answering| a.save.is_some_and(|save| save <= no);
            let warning = result.as_ref().err().map(project::unsaved_warning);
            for a in self.answers.iter_mut().filter(waiting) {
                a.save = None;
                if let (Some(warning), Ok(r)) = (&warning, &mut a.result) {
                    r.saved = Some(false);
                    r.warnings.push(warning.clone());
                }
                told = true;
            }
            if let Some(warning) = warning {
                self.notice(warning, true);
                told = true;
            }
            if Ok(true) == result
                && let Some(store) = self.project.compact_store()
            {
                self.jobs.start_background(
                    JobKind::HistoryCompact,
                    "project",
                    owners::jobs::JobWork::HistoryCompact(store),
                    &self.tx,
                );
            }
        }
        told
    }

    pub(super) fn refresh_powergrades(&mut self) {
        match self.project.refresh_powergrades() {
            Ok(changed) => self.dirty |= changed,
            Err(e) => self.notice(e.message, true),
        }
    }

    pub(super) fn refresh_registers(&mut self) {
        if self.project.refresh_registers() {
            self.dirty = true;
        }
    }

    pub(super) fn publish(&mut self, shared: &Mutex<Arc<Snapshot>>) {
        if !self.dirty {
            return;
        }
        self.follow_page();
        self.dirty = false;
        self.seq += 1;
        let snap = self.snapshot();
        self.published_ready = (snap.source.ready, snap.timeline.ready);
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        (self.notify)();
    }

    pub(super) fn notice(&mut self, text: String, error: bool) {
        self.messages.notice(text, error);
        self.dirty = true;
    }

    pub(super) fn register(&self) {
        if let Some(i) = &self.instance {
            let mut i = i.clone();
            i.project = self.open_path();
            if let Err(e) = link::register(&i) {
                vidcut_log::warn!("can't register this instance: {e}");
            }
        }
    }

    pub(super) fn request(
        &mut self,
        envelope: Envelope,
        origin: Origin,
        expected: Option<PathBuf>,
        reply: Option<Reply>,
    ) {
        let started = std::time::Instant::now();
        let sheet_id = &self.sheet();
        let mut envelope = envelope.normalized();
        if envelope.client.is_none() {
            match origin {
                Origin::Ipc => envelope.client = Some(Client::new(ClientKind::Ipc, None)),
                Origin::Gui { .. } | Origin::Session => {
                    envelope.client = Some(Client::new(ClientKind::Gui, None));
                }
                Origin::Headless => {}
            }
        }
        if let Err(e) = envelope.request.check_and_normalize() {
            let method = envelope.request.method();
            return self.rejected(started, &method, origin, reply, e);
        }
        if self.headless && envelope.request.is_live() {
            let method = envelope.request.method();
            return self.rejected(
                started,
                &method,
                origin,
                reply,
                Error::no_instance(format!(
                    "{method} controls a running vidcut GUI, and none is reachable; start one \
                     with `vidcut -p FILE` (the CLI forwards to it automatically)"
                )),
            );
        }
        let before = self.project.project();
        let said = envelope
            .request
            .is_mutation()
            .then(|| vidcut_edit::describe::describe(sheet_id, &envelope.request, before));
        let job = Job {
            started,
            request: envelope.request.clone(),
            origin,
            reply,
            progress: None,
            rev: before.map(|p| p.rev),
            dry_run: envelope.dry_run,
            said,
            notes: Vec::new(),
            pieces: Pieces::default(),
        };
        if let Some(expected) = expected {
            let open = self.project.open_path_ref();
            let want = vidcut_system::dirs::canonical(&expected).unwrap_or(expected.clone());
            if open != Some(want.as_path()) {
                return self.finish(
                    job,
                    Err(Error::conflict(format!(
                        "this vidcut GUI has {} open, not {}",
                        open.map_or("no project".into(), |p| p.display().to_string()),
                        expected.display()
                    ))),
                );
            }
        }
        if let Some(rev) = self.project.rev()
            && let Err(e) = envelope.check_rev(rev)
        {
            return self.finish(job, Err(e));
        }
        let (envelope, job, limit) = match areas::pre_check(self, envelope, job) {
            areas::PreCheck::Handled => return,
            areas::PreCheck::Proceed(envelope, job, limit) => (*envelope, *job, limit),
        };
        let result = self.dispatch(envelope, &job);
        match result {
            Step::Now(r) => self.finish(job, r),
            Step::Wait(until) => self.waits.push(Wait {
                job: Job { rev: None, ..job },
                until,
                deadline: limit.map(|l| Instant::now() + l),
            }),
            Step::Job(kind, work) => self.start_command_job(job, kind, *work),
            Step::GuiChange(rx, reply) => self.start_gui_change(job, rx, reply),
            Step::Measure {
                work,
                then,
                playhead,
            } => self.start_measure(job, *work, *then, playhead),
            Step::Need(need, inflight) => {
                self.start_need(job, *need, *inflight);
            }
        }
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::live) fn effective_player_budget(&self) -> vidcut_play::player::Budget {
        if self.headless {
            return vidcut_play::player::Budget::both(0);
        }
        self.settings.player_budget()
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(in crate::live) fn effective_player_budget(&self) -> vidcut_play::player::Budget {
        if self.headless {
            return vidcut_play::player::Budget::both(0);
        }
        let mut budget = self.settings.player_budget();
        if self.jobs.is_hearing() {
            budget.video = Some(budget.video.map_or(HEARING_VIDEO, |v| v.min(HEARING_VIDEO)));
        }
        budget
    }

    pub(in crate::live) fn apply_preferences(
        &mut self,
        reloaded: owners::settings::PrefsReloaded,
    ) -> bool {
        apply_process_settings(
            &reloaded.prefs,
            reloaded.cache_policy,
            self.effective_player_budget(),
        );
        let gpu_decoding = crate::system::GpuDecoding::of(&reloaded.prefs.gpu);
        self.playback.set_viewer_settings(
            gpu_decoding.clone(),
            reloaded.audio_device.clone(),
            reloaded.audio_plugins.clone(),
        );
        let mut changed = self.playback.follow_decoding(gpu_decoding);
        changed |= self.playback.follow_audio(reloaded.audio_device);
        changed |= self.playback.follow_audio_plugins(reloaded.audio_plugins);
        changed |= self
            .playback
            .follow_shuttle_audio(reloaded.prefs.player.shuttle_audio);
        changed |= reloaded.changed;
        if reloaded.upscale_changed {
            self.schedule_timeline();
            self.refresh_source();
        }
        if reloaded.post_roll_changed && self.playback.playback_post_roll() {
            self.schedule_timeline();
        }
        if self.media_facts.clear_masks_failed() {
            self.schedule_timeline();
        }
        if reloaded.thumbs_toggled {
            self.media_facts.clear_thumbs();
            self.check_media();
        }
        if let Some(e) = reloaded.theme_notice {
            self.notice(e, true);
        }
        if self.playback.render_follow(&reloaded.prefs) {
            self.recount_render_cache();
        }
        self.flush_render_actions();
        if self.project.is_open() && self.proxy_folder() != *self.media_facts.proxy_dir_path() {
            self.project_changed(project::ProjectChange::ProxyDirChanged);
        }
        changed
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;
    use std::io::Write;

    struct NoRenderer;

    impl Renderer for NoRenderer {
        fn capture_window(&self, _: Capture) {}
        fn window(&self, _: WindowChange) {}
        fn quit(&self) {}
    }

    #[test]
    fn clean_shutdown_keeps_unrelated_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, mut file) = vidcut_system::temp::file(&dir.path().join("probe.vidcut")).unwrap();
        let (handle, thread) = start(Config {
            project: None,
            create: false,
            viewer: None,
            preview_error: None,
            renderer: Arc::new(NoRenderer),
            notify: Arc::new(|| {}),
            socket: None,
            registers_dir: None,
            bridge_prefs: None,
            caches: None,
            live_plugins: None,
        });
        handle.shutdown();
        thread.join().unwrap();
        assert!(temp.path().exists());
        file.write_all(b"ok").unwrap();
        drop(file);
        assert_eq!(std::fs::read(temp.path()).unwrap(), b"ok");
    }
}
