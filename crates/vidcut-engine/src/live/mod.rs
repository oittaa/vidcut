mod clipboard;
mod dispatch;
pub(crate) mod draw;
mod drops;
mod export;
mod handle;
mod helpers;
mod jobs;
mod missing;
mod playback;
mod player;
mod project;
mod render_cache;
mod stats;
#[cfg(test)]
mod tests;
mod timeline;
mod types;
mod viewer;
mod window;
mod workers;
use dispatch::CalcStep;
use handle::{
    DUCK_KEPT, JOBS_KEPT, MASK_FAILS_KEPT, MASKS_FIRST, NOTICE_CAP, POSITIONS_KEPT, Preview, Shown,
    SourceContent, Until, WAIT_LIMIT, Wait, chosen_name, chosen_theme, make_thumbs, media_version,
    nested_timeline_marks, start_previews, timeline_marks,
};
pub use handle::{Handle, start};
pub(crate) use helpers::render_cache;
use helpers::*;
use notify::Watcher;
use player::Player;
pub(crate) use player::speakers;
use project::OpenProject;
pub use types::*;
use vidcut_bridge::*;
use vidcut_commands::{
    Client, ClientKind, Envelope, ExportCommand, Request, Response, TimecodeDisplay, ViewerFrame,
    ViewerMode,
};
use vidcut_project::model::{MediaId, SheetId, SheetKey, TimelineId};
use vidcut_system::threads::Work;
pub use window::for_window;
use workers::Workers;

use crate::env::AvEnv;
use crate::ipc;
use crate::ipc::Instance;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use vidcut_base::lru::Lru;
use vidcut_base::{Error, Result};
use vidcut_plan::render::TapeEntry;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::lookup::ClipSpans;
use vidcut_project::model::{ClipId, Title};
use vidcut_system::disk_cache;

const OMARCHY_SETTLES: Duration = Duration::from_millis(150);

const HEARS: [&str; 5] = ["subtitles", "words", "transcript", "word_times", "retime"];
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
const HEARING_VIDEO: usize = 1 << 30;

struct Live {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    _preferences: Option<notify::RecommendedWatcher>,
    _themes: Option<notify::RecommendedWatcher>,
    omarchy: Option<(notify::RecommendedWatcher, Option<PathBuf>)>,
    omarchy_due: Option<Instant>,
    theme: Arc<vidcut_settings::themes::Theme>,
    theme_error: Option<String>,
    published_ready: (bool, bool),
    notify: Arc<dyn Fn() + Send + Sync>,
    renderer: Arc<dyn Renderer>,
    instance: Option<Instance>,
    project: Option<OpenProject>,
    project_snap: Option<ProjectSnap>,
    viewer: ViewerMode,
    viewer_frame: ViewerFrame,
    last_source: ViewerMode,
    source_media: Option<MediaId>,
    source_generator: Option<vidcut_bridge::SourceGenerator>,
    source_compound: Option<TimelineId>,
    source_loaded_timeline: Option<TimelineId>,
    timeline_open_seq: u64,
    source_timeline: Option<vidcut_bridge::TimelineSource>,
    generator_position: i64,
    source_grid: Arc<vidcut_project::lookup::multicam::SourceGrid>,
    multi_marks: vidcut_project::model::Marks,
    multi_alone: bool,
    multicam: bool,
    angle_tracks: vidcut_project::model::AngleTracks,
    multicam_grid: vidcut_project::model::MulticamGrid,
    multicam_page: u32,
    multicam_held: Option<TimelineId>,
    multi_bin: Option<String>,
    multi_position: i64,
    multi_media: Option<MediaId>,
    source_content: Option<SourceContent>,
    source_positions: Lru<Shown, i64, POSITIONS_KEPT>,
    tape_position: i64,
    tape: Arc<Vec<TapeEntry>>,
    tape_media: Option<MediaId>,
    player: Player,
    skipping: Option<Vec<ClipSpans>>,
    free_title: Option<FreeTitle>,
    free_pictures: Vec<(ClipId, vidcut_project::model::Picture)>,
    title_preview: Option<(ClipId, Title)>,
    selection: Selection,
    pool: PoolView,
    clipboard: clipboard::Clipboard,
    copies: u64,
    notices: Arc<VecDeque<Notice>>,
    notice_seq: u64,
    thumbs: Arc<HashSet<MediaId>>,
    missing: Arc<HashSet<MediaId>>,
    transcribed: Arc<HashSet<MediaId>>,
    fillers: Arc<std::collections::BTreeMap<String, Vec<String>>>,
    lost_proxies: Arc<HashMap<MediaId, PathBuf>>,
    proxy_dir: Arc<Path>,
    still_dir: Arc<Path>,
    powergrades: Arc<vidcut_project::model::PowerGrades>,
    powergrades_dir: Arc<Path>,
    powergrades_stamp: Option<PgStamp>,
    missing_watch: missing::MissingWatch,
    thumbs_wanted: HashMap<MediaId, String>,
    thumbs_on: bool,
    waveforms: Arc<HashMap<MediaId, Arc<vidcut_project::waveform::Waveform>>>,
    waveforms_wanted: HashMap<MediaId, String>,
    workers: Workers,
    jobs: Arc<Vec<JobInfo>>,
    job_controls: HashMap<String, jobs::JobControl>,
    turns: jobs::Turns,
    gates: HashMap<String, Sender<()>>,
    job_replies: HashMap<String, (Job, bool)>,
    next_job: u64,
    hearing: usize,
    audio_scrubbing: bool,
    playback_post_roll: bool,
    shuttle_audio: vidcut_settings::preferences::ShuttleAudio,
    shuttle_ramp: bool,
    shuttle_step: f64,
    loudness_absolute: bool,
    looping: bool,
    fast_review: bool,
    review_speed: Option<f64>,
    video_only: bool,
    audio_only: bool,
    edit_only_rev: u64,
    source_controls: vidcut_commands::SourceControls,
    source_controls_rev: u64,
    layout_locked: bool,
    active_layout: String,
    layout_prefs_rev: u64,
    layout_work: Option<Sender<Box<dyn FnOnce() + Send>>>,
    stats: bool,
    timecode_display: TimecodeDisplay,
    timer1_origin: Timer1Origin,
    guides: vidcut_settings::preferences::Guides,
    scopes: vidcut_settings::preferences::Scopes,
    favorite_effects: Arc<Vec<String>>,
    lut_folders: Arc<Vec<PathBuf>>,
    luts: Arc<vidcut_project::luts::LutList>,
    luts_read: u64,
    show_upscale: bool,
    decompose_on_edit: bool,
    create_tracks_on_edit: bool,
    automation_glide_ms: u32,
    fast_nudge_frames: u32,
    pre_roll_secs: f64,
    post_roll_secs: f64,
    show_playhead_shadow: bool,
    pre_playhead_shadow_frames: u32,
    post_playhead_shadow_frames: u32,
    trim_editor_single_viewer: bool,
    prioritize_in_out_paste: bool,
    switching_clips: vidcut_settings::preferences::SwitchingClips,
    show_thumbnails: bool,
    disable_thumbnail_refresh: bool,
    bindings: Arc<vidcut_settings::shortcuts::Bindings>,
    index_layout: Option<String>,
    index_layouts:
        Arc<std::collections::BTreeMap<String, vidcut_settings::preferences::IndexColumnLayout>>,
    masks_making: bool,
    after_tracks: Vec<(String, Envelope, Job)>,
    masks_failed: Lru<String, (), MASK_FAILS_KEPT>,
    audio_noticed: Option<String>,
    playing: bool,
    waits: Vec<Wait>,
    next_capture: u64,
    timeline_due: bool,
    seq: u64,
    dirty: bool,
    answers: Vec<Answering>,
    preview_error: Option<String>,
    history_preview: Option<Arc<HistoryPreview>>,
    preview_wanted: Option<(PreviewAt, u64)>,
    previews: Option<Sender<Preview>>,
    past: vidcut_core::past::Past,
    flash: Option<Arc<Flash>>,
    flash_seq: u64,
    duck_measuring: HashSet<Unmeasured>,
    duck_failed: HashSet<Unmeasured>,
    duck_kept: timeline::DuckKept,
    coloring: Option<Arc<Project>>,
    uncolored: Option<Arc<Project>>,
    playheads: vidcut_base::lru::Lru<SheetKey, i64, PLAYHEADS_KEPT>,
    open_timeline: Option<(PathBuf, SheetKey)>,
    open_epoch: u64,
    heard: Option<Arc<timeline::Heard>>,
    source_cache: Option<SourceCache>,
    registers: Arc<RegistersSnapshot>,
    registers_dir: Arc<Path>,
    render: render_cache::Background,
    drops: drops::Drops,
}

struct SourceCache {
    project: Arc<Project>,
    pool: PoolView,
    multi_tape: bool,
}

type PgStamp = Option<(Option<std::time::SystemTime>, u64)>;

const PLAYHEADS_KEPT: usize = 64;
const SOURCE: PlayerId = PlayerId::Source;
const TIMELINE: PlayerId = PlayerId::Timeline;

impl Live {
    fn sheet(&self) -> SheetId {
        (self.project.as_ref()).map_or(SheetId::Draft, |o| o.project().open_sheet())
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

    pub(super) fn shutdown(&mut self) {
        self.render.stop();
        self.layout_work = None;
        for c in self.job_controls.values() {
            c.cancel();
        }
        self.gates.clear();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.job_controls.is_empty() {
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Msg::JobDone {
                    id,
                    result,
                    rendered_clips,
                }) => self.job_done(id, result, rendered_clips),
                Ok(Msg::Measured {
                    job,
                    encode: Some(id),
                    ..
                }) => {
                    self.job_controls.remove(&id);
                    reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
                }
                Ok(Msg::NeedDone { inflight, .. }) => {
                    if let Some(id) = inflight.encode_id {
                        self.job_controls.remove(&id);
                    }
                    if let Some(job) = inflight.job {
                        reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
                    }
                }
                Ok(Msg::JobPlanned { id, plan }) => {
                    if let Some(j) = Arc::make_mut(&mut self.jobs)
                        .iter_mut()
                        .find(|j| j.id == id)
                    {
                        j.planned(plan);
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
        for (_, (job, _)) in std::mem::take(&mut self.job_replies) {
            reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
        }
        for (_, _, job) in std::mem::take(&mut self.after_tracks) {
            reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
        }
        self.close_project();
        for a in self.answers.drain(..) {
            reply(Some(a.reply), a.result);
        }
        if let Some(i) = &self.instance {
            ipc::registry::unregister(i);
        }
    }

    fn preview(&mut self, preview: vidcut_bridge::Preview) -> bool {
        use vidcut_bridge::Preview;
        if let Preview::Subtitles(view) = preview {
            self.player.set_subtitles(view);
            return false;
        }
        self.render.touch();
        match preview {
            Preview::Audition(a) => return self.audition(a),
            Preview::Skip(parts) => return self.set_skipping(parts),
            Preview::History(at) => return self.preview_step(at),
            Preview::Title(title) if self.title_preview != title => {
                self.title_preview = title;
                self.schedule_preview();
                (self.notify)();
            }
            Preview::Pictures(pictures) if self.free_pictures != pictures => {
                self.player.preview_pictures(pictures.clone());
                self.free_pictures = pictures;
                self.schedule_preview();
                (self.notify)();
            }
            Preview::Grade(grade) => {
                self.player.preview_grade(grade);
                (self.notify)();
            }
            Preview::FreeTitle(title) if self.free_title != title => {
                self.free_title = title;
                self.schedule_preview();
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
            } => self.request(envelope, origin, project, reply),
            Msg::Preview(p) => changed = self.preview(p),
            Msg::RenderCache(e) => {
                if self.render.event(e) {
                    self.recount_render_cache();
                }
            }
            Msg::Picture => {
                self.player.picture_landed();
                self.present_due();
                changed = self.ready_changed();
            }
            Msg::Presented { motion, frame } => {
                self.player.presented(motion, frame);
                changed = false;
            }
            Msg::Captured { id, result } => self.captured(id, result),
            Msg::TaskDone { job, result } => self.answered(job, *result),
            Msg::Made { job, result } => {
                let result = result.and_then(|(path, warnings)| {
                    self.open_project(&path, None)?;
                    let (mut state, track_names) = self.state_answer();
                    state.warnings = Some(warnings);
                    Ok(Response {
                        rev: self.open_rev(),
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                vidcut_commands::ProjectOpenAnswer::State(Box::new(state)),
                            )),
                        ),
                        track_names,
                        ..Response::default()
                    })
                });
                self.finish(job, result);
            }
            Msg::Measured {
                job,
                envelope,
                result,
                encode,
                project,
                playhead,
            } => {
                let job = *job;
                let open = self.open_tag();
                let measured = result.and_then(|h| still_open(project, open).map(|()| h));
                let (job, result) = match measured {
                    Err(e) => (job, Err(e)),
                    Ok(handed) => {
                        let rev = self.project.as_ref().map(|p| p.project().rev);
                        let job = Job { rev, ..job };
                        let at = playhead.unwrap_or_else(|| self.player.position(TIMELINE));
                        let inflight = InFlight {
                            origin: job.origin,
                            job: Some(job),
                            envelope,
                            now_ms: vidcut_system::time::now_ms(),
                            project: self.open_tag(),
                            playhead: Some(at),
                            known: vidcut_core::editor::KnownValues::default(),
                            fetched_steps: std::collections::HashSet::new(),
                            encode_id: encode.clone(),
                            handed: Some(handed),
                            heard_only: true,
                        };
                        match self.calc_outcome(inflight) {
                            CalcStep::Done(job, res) => {
                                let after = (encode.as_ref())
                                    .and_then(|id| {
                                        self.after_tracks.iter().position(|a| a.0 == *id)
                                    })
                                    .map(|i| self.after_tracks.remove(i));
                                let tracked = match &*res {
                                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                                    Err(e) => Err(e.clone()),
                                };
                                if let Some(id) = &encode {
                                    self.job_ended(id, &res, Vec::new());
                                }
                                if let Some(job) = job {
                                    self.finish(*job, *res);
                                }
                                if let Some((_, then, mut job)) = after {
                                    match tracked {
                                        Ok(note) => {
                                            job.notes.extend(note);
                                            self.start_after(then, job);
                                        }
                                        Err(e) => self.finish(job, Err(e)),
                                    }
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                let after = (encode.as_ref())
                                    .and_then(|id| {
                                        self.after_tracks.iter().position(|a| a.0 == *id)
                                    })
                                    .map(|i| self.after_tracks.remove(i));
                                if let Some(id) = &encode {
                                    self.job_ended(id, &Ok(Response::default()), Vec::new());
                                }
                                if let Some(job) = next.job.take() {
                                    let next_id = self.start_need(job, *need, *next);
                                    if let Some(mut entry) = after
                                        && let Some(id) = next_id
                                    {
                                        entry.0 = id;
                                        self.after_tracks.push(entry);
                                    }
                                } else if let Some((_, _, job)) = after {
                                    self.finish(
                                        job,
                                        Err(Error::internal("mask tracking lost its job")),
                                    );
                                }
                            }
                        }
                        return true;
                    }
                };
                let ended = encode.is_some();
                if let Some(id) = &encode {
                    self.job_ended(id, &result, Vec::new());
                }
                let after = (encode.as_ref())
                    .and_then(|id| self.after_tracks.iter().position(|a| a.0 == *id))
                    .map(|i| self.after_tracks.remove(i));
                let tracked = match &result {
                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                    Err(e) => Err(e.clone()),
                };
                self.finish(job, result);
                self.refresh_transcribed(ended);
                if let Some((_, then, mut job)) = after {
                    match tracked {
                        Ok(note) => {
                            job.notes.extend(note);
                            self.start_after(then, job);
                        }
                        Err(e) => self.finish(job, Err(e)),
                    }
                }
            }
            Msg::NeedDone { inflight, result } => {
                let mut inflight = *inflight;
                let encode_id = inflight.encode_id.take();
                let open = self.open_tag();
                let value =
                    result.and_then(|v| still_open(inflight.project.clone(), open).map(|()| v));
                match value {
                    Err(e) => {
                        let after = (encode_id.as_ref())
                            .and_then(|id| self.after_tracks.iter().position(|a| a.0 == *id))
                            .map(|i| self.after_tracks.remove(i));
                        let err_clone = e.clone();
                        let res = Err(e);
                        if let Some(id) = &encode_id {
                            self.job_ended(id, &res, Vec::new());
                        }
                        if let Some(job) = inflight.job {
                            let rev = self.project.as_ref().map(|p| p.project().rev);
                            self.finish(Job { rev, ..job }, res);
                        }
                        self.refresh_transcribed(encode_id.is_some());
                        if let Some((_, _, job)) = after {
                            self.finish(job, Err(err_clone));
                        }
                    }
                    Ok(v) => {
                        v.insert_into(&mut inflight.known);
                        match self.calc_outcome(inflight) {
                            CalcStep::Done(job, res) => {
                                let after = (encode_id.as_ref())
                                    .and_then(|id| {
                                        self.after_tracks.iter().position(|a| a.0 == *id)
                                    })
                                    .map(|i| self.after_tracks.remove(i));
                                let tracked = match &*res {
                                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                                    Err(e) => Err(e.clone()),
                                };
                                if let Some(id) = &encode_id {
                                    self.job_ended(id, &res, Vec::new());
                                }
                                if let Some(job) = job {
                                    let rev = self.project.as_ref().map(|p| p.project().rev);
                                    self.finish(Job { rev, ..*job }, *res);
                                }
                                self.refresh_transcribed(encode_id.is_some());
                                if let Some((_, then, mut job)) = after {
                                    match tracked {
                                        Ok(note) => {
                                            job.notes.extend(note);
                                            self.start_after(then, job);
                                        }
                                        Err(e) => self.finish(job, Err(e)),
                                    }
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                let after = (encode_id.as_ref())
                                    .and_then(|id| {
                                        self.after_tracks.iter().position(|a| a.0 == *id)
                                    })
                                    .map(|i| self.after_tracks.remove(i));
                                if let Some(id) = &encode_id {
                                    self.job_ended(id, &Ok(Response::default()), Vec::new());
                                }
                                let job = next.job.take();
                                if let Some(job) = job {
                                    let next_id = self.start_need(job, *need, *next);
                                    if let Some(mut entry) = after
                                        && let Some(id) = next_id
                                    {
                                        entry.0 = id;
                                        self.after_tracks.push(entry);
                                    }
                                } else if let Some((_, _, job)) = after {
                                    self.finish(
                                        job,
                                        Err(Error::internal("mask tracking lost its job")),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            Msg::MasksMade { failed, error } => {
                self.masks_making = false;
                for name in failed {
                    self.masks_failed.insert(name, ());
                }
                if let Some(e) = error {
                    self.notice(format!("The Magic Mask isn't made: {e}"), true);
                }
                self.schedule_timeline();
            }
            Msg::Colors(of, colors) => self.colored(&of, colors),
            Msg::SoundFailed(e) => self.notice(format!("timeline preview: {e}"), true),
            Msg::DuckWanted(missing) => self.measure_ducking(missing),
            Msg::DuckHeard {
                measured,
                kept,
                failed,
                failed_ids,
            } => {
                let heard = apply_duck_heard(
                    &mut self.duck_measuring,
                    &mut self.duck_failed,
                    &mut self
                        .duck_kept
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner),
                    measured,
                    kept,
                    failed,
                    failed_ids,
                );
                if let Some(e) = heard.notice {
                    self.notice(format!("Ducking isn't heard: {e}"), true);
                }
                if heard.refresh {
                    self.schedule_timeline();
                }
            }
            Msg::LayoutUpdated { locked, active } => {
                if let Some(b) = locked
                    && self.layout_locked != b
                {
                    self.layout_locked = b;
                    changed = true;
                }
                if let Some(a) = active
                    && self.active_layout != a
                {
                    self.active_layout = a;
                    changed = true;
                }
            }
            Msg::PreferencesChanged => {
                disk_cache::set_policy(crate::preferences::cache_policy());
                let (prefs, own_layout) =
                    crate::preferences::load_with_own_layout_check().unwrap_or_default();
                changed = self
                    .player
                    .follow_decoding(crate::preferences::gpu_decoding());
                let audio_device = (!prefs.player.audio_device.is_empty())
                    .then(|| prefs.player.audio_device.clone());
                changed |= self.player.follow_audio(audio_device);
                changed |= self.player.follow_shuttle_audio(prefs.player.shuttle_audio);
                if self.shuttle_audio != prefs.player.shuttle_audio {
                    self.shuttle_audio = prefs.player.shuttle_audio;
                    changed = true;
                }
                if self.shuttle_ramp != prefs.player.shuttle_ramp {
                    self.shuttle_ramp = prefs.player.shuttle_ramp;
                    changed = true;
                }
                if self.shuttle_step != prefs.player.shuttle_step {
                    self.shuttle_step = prefs.player.shuttle_step;
                    changed = true;
                }
                if *self.fillers != prefs.transcripts.fillers {
                    self.fillers = Arc::new(prefs.transcripts.fillers.clone());
                    changed = true;
                }
                if self.guides != prefs.viewer.guides {
                    self.guides = prefs.viewer.guides;
                    changed = true;
                }
                if self.scopes != prefs.viewer.scopes {
                    self.scopes = prefs.viewer.scopes;
                    changed = true;
                }
                if *self.favorite_effects != prefs.favorite_effects {
                    self.favorite_effects = Arc::new(prefs.favorite_effects.clone());
                    changed = true;
                }
                if *self.lut_folders != prefs.luts.folders {
                    self.lut_folders = Arc::new(prefs.luts.folders.clone());
                    changed = true;
                }
                if self.show_upscale != prefs.viewer.upscale {
                    self.show_upscale = prefs.viewer.upscale;
                    self.schedule_timeline();
                    self.refresh_source();
                    changed = true;
                }
                if self.decompose_on_edit != prefs.editing.decompose_on_edit {
                    self.decompose_on_edit = prefs.editing.decompose_on_edit;
                    changed = true;
                }
                if self.create_tracks_on_edit != prefs.editing.create_tracks_on_edit {
                    self.create_tracks_on_edit = prefs.editing.create_tracks_on_edit;
                    changed = true;
                }
                if self.automation_glide_ms != prefs.editing.automation_glide_ms {
                    self.automation_glide_ms = prefs.editing.automation_glide_ms;
                    changed = true;
                }
                if self.fast_nudge_frames != prefs.editing.fast_nudge_frames {
                    self.fast_nudge_frames = prefs.editing.fast_nudge_frames;
                    changed = true;
                }
                if self.pre_roll_secs != prefs.editing.pre_roll_secs {
                    self.pre_roll_secs = prefs.editing.pre_roll_secs;
                    changed = true;
                }
                if self.post_roll_secs != prefs.editing.post_roll_secs {
                    self.post_roll_secs = prefs.editing.post_roll_secs;
                    if self.playback_post_roll {
                        self.schedule_timeline();
                    }
                    changed = true;
                }
                if self.show_playhead_shadow != prefs.editing.show_playhead_shadow {
                    self.show_playhead_shadow = prefs.editing.show_playhead_shadow;
                    changed = true;
                }
                if self.pre_playhead_shadow_frames != prefs.editing.pre_playhead_shadow_frames {
                    self.pre_playhead_shadow_frames = prefs.editing.pre_playhead_shadow_frames;
                    changed = true;
                }
                if self.post_playhead_shadow_frames != prefs.editing.post_playhead_shadow_frames {
                    self.post_playhead_shadow_frames = prefs.editing.post_playhead_shadow_frames;
                    changed = true;
                }
                if self.trim_editor_single_viewer != prefs.editing.trim_editor_single_viewer {
                    self.trim_editor_single_viewer = prefs.editing.trim_editor_single_viewer;
                    changed = true;
                }
                if self.prioritize_in_out_paste != prefs.editing.prioritize_in_out_paste {
                    self.prioritize_in_out_paste = prefs.editing.prioritize_in_out_paste;
                    changed = true;
                }
                if self.switching_clips != prefs.color.switching_clips {
                    self.switching_clips = prefs.color.switching_clips;
                    changed = true;
                }
                if self.show_thumbnails != prefs.color.show_thumbnails {
                    self.show_thumbnails = prefs.color.show_thumbnails;
                    changed = true;
                }
                if self.disable_thumbnail_refresh != prefs.color.disable_thumbnail_refresh {
                    self.disable_thumbnail_refresh = prefs.color.disable_thumbnail_refresh;
                    changed = true;
                }
                if !self.masks_failed.is_empty() {
                    self.masks_failed.clear();
                    self.schedule_timeline();
                }
                let bindings = crate::preferences::bindings();
                if *self.bindings != bindings {
                    self.bindings = Arc::new(bindings);
                    changed = true;
                }
                if self.index_layout != prefs.index_layout {
                    self.index_layout = prefs.index_layout.clone();
                    changed = true;
                }
                if !own_layout {
                    let mut layout_pref_changed = false;
                    if self.layout_locked != prefs.appearance.layout_locked {
                        self.layout_locked = prefs.appearance.layout_locked;
                        layout_pref_changed = true;
                        changed = true;
                    }
                    if self.active_layout != prefs.appearance.active_layout {
                        self.active_layout = prefs.appearance.active_layout.clone();
                        layout_pref_changed = true;
                        changed = true;
                    }
                    if layout_pref_changed {
                        self.layout_prefs_rev += 1;
                    }
                }
                if *self.index_layouts != prefs.index_layouts {
                    self.index_layouts = Arc::new(prefs.index_layouts.clone());
                    changed = true;
                }
                if self.thumbs_on != prefs.thumbnails.disk_cache {
                    self.thumbs_on = prefs.thumbnails.disk_cache;
                    self.thumbs = Arc::new(HashSet::new());
                    self.thumbs_wanted.clear();
                    self.check_media();
                    changed = true;
                }
                self.follow_budget();
                self.follow_theme(&prefs.appearance.theme);
                if self.render.follow(&prefs) {
                    self.recount_render_cache();
                }
                if self.project.is_some() && self.proxy_folder() != *self.proxy_dir {
                    self.project_changed(None);
                }
            }
            Msg::OmarchyChanged => {
                changed = false;
                self.omarchy_due = Some(Instant::now() + OMARCHY_SETTLES);
            }
            Msg::Previewed { at, rev, result } => changed = self.previewed(at, rev, result),
            Msg::FileChanged => changed = self.reload(),
            Msg::Saved => {
                let saved = self.project.as_mut().map(OpenProject::saved);
                let told = self.saved(saved.unwrap_or_default());
                changed = self.reload() || told;
            }
            Msg::Thumbs { media, wanted, .. }
                if self.thumbs_wanted.get(&media) != Some(&wanted) =>
            {
                changed = false;
            }
            Msg::Thumbs { media, result, .. } => match result {
                Ok(true) => {
                    Arc::make_mut(&mut self.thumbs).insert(media);
                }
                Ok(false) => changed = false,
                Err(e) => self.notice(format!("thumbnails for {media}: {e}"), true),
            },
            Msg::Waveform { media, wanted, .. }
                if self.waveforms_wanted.get(&media) != Some(&wanted) =>
            {
                changed = false;
            }
            Msg::Waveform { media, result, .. } => match result {
                Ok(w) => {
                    let mut map = (*self.waveforms).clone();
                    map.insert(media, Arc::new(w));
                    self.waveforms = Arc::new(map);
                }
                Err(e) => self.notice(format!("waveform of {media}: {e}"), true),
            },
            Msg::Missing { media, proxies } => {
                let font_changed = self.project.as_ref().is_some_and(|o| {
                    o.project().pool_media().any(|m| {
                        m.is_font() && self.missing.contains(&m.id) != media.contains(&m.id)
                    })
                });
                let lost: Vec<MediaId> = proxies
                    .iter()
                    .filter(|(id, path)| self.lost_proxies.get(*id) != Some(*path))
                    .map(|(id, _)| *id)
                    .collect();
                let changed = *self.lost_proxies != proxies;
                self.missing = Arc::new(media);
                self.lost_proxies = Arc::new(proxies);
                if font_changed
                    && let Some(open) = &self.project
                    && let Some(snap) = &mut self.project_snap
                {
                    snap.fonts = crate::present_fonts(open.project()).into();
                    self.schedule_timeline();
                    self.refresh_source();
                } else if changed
                    && self
                        .project
                        .as_ref()
                        .is_some_and(|o| o.project().settings.use_proxies)
                {
                    self.schedule_timeline();
                    self.refresh_source();
                }
                if !lost.is_empty() {
                    self.make_proxies(Some(&lost));
                }
            }
            Msg::JobPlanned { id, plan } => self.job_planned(id, plan),
            Msg::JobProgress {
                id,
                output,
                progress,
            } => {
                if let Some(j) = Arc::make_mut(&mut self.jobs)
                    .iter_mut()
                    .find(|j| j.id == id)
                {
                    j.progressed(output, progress);
                }
            }
            Msg::JobNote { id, note } => {
                if let vidcut_project::export::notes::Note::NotRewound { why } = &note {
                    self.notice(format!("export {id} isn't rewound: {why}"), true);
                }
                if let Some(j) = Arc::make_mut(&mut self.jobs)
                    .iter_mut()
                    .find(|j| j.id == id)
                {
                    j.details.note(note);
                    self.dirty = true;
                }
            }
            Msg::JobDone {
                id,
                result,
                rendered_clips,
            } => self.job_done(id, result, rendered_clips),
            Msg::Shutdown => return false,
        }
        self.dirty |= changed;
        true
    }

    pub(super) fn watch_drops(&mut self, now: Instant) {
        let settings = self.project.as_ref().map(|o| &o.project().settings);
        let smart =
            settings.is_some_and(|s| s.render_cache == vidcut_project::model::RenderCache::Smart);
        let fps = settings.map_or(0.0, |s| s.fps.as_f64());
        let timeline = PlayerId::of(self.viewer) == TIMELINE;
        let counts = self
            .player
            .drop_counts(TIMELINE)
            .filter(|_| smart && timeline);
        let quiet =
            self.job_controls.is_empty() && !self.render.rendering() && self.renderer.shown();
        let (speed, position, counts) = counts.unwrap_or_default();
        let sample = drops::Sample {
            counting: speed == 1.0 && quiet,
            motion: self.player.motion,
            position,
            fps,
            counts,
        };
        let Some(stretch) = self.drops.watch(now, &sample) else {
            return;
        };
        let Some(open) = self.project.as_ref() else {
            return;
        };
        if self.render.mark(open.project(), stretch) {
            self.recount_render_cache();
        }
    }

    pub(super) fn present_due(&mut self) {
        let Some(motion) = self.player.present_due(Instant::now()) else {
            return;
        };
        vidcut_log::debug!("{:?}: present motion {motion}", PlayerId::of(self.viewer));
        let tx = self.tx.clone();
        let done: Presented = Box::new(move |frame| {
            let _ = tx.send(Msg::Presented { motion, frame });
        });
        match self.player.viewer() {
            Some(viewer) => viewer.present(done),
            None => done(None),
        }
    }

    pub(super) fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut soonest = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if self.timeline_due {
            self.refresh_timeline(None);
        }
        if let Some(due) = self.omarchy_due {
            if now >= due {
                self.omarchy_due = None;
                let name = chosen_name();
                self.follow_theme(&name);
            } else {
                soonest(due);
            }
        }
        self.present_due();
        self.player.bounce();
        let p = &self.player;
        if p.shown < p.motion {
            soonest(now + Duration::from_millis(5));
        }
        let playing = p.playing();
        if playing != self.playing {
            self.playing = playing;
            self.dirty = true;
        }
        if let Some(d) = p.next_change(now) {
            self.dirty = true;
            soonest(now + d.max(Duration::from_millis(2)));
        } else if playing {
            soonest(now + Duration::from_millis(10));
        }
        let audio = self.player.audio_notice();
        if audio != self.audio_noticed {
            if let Some(n) = &audio {
                self.notice(n.clone(), true);
            }
            self.audio_noticed = audio;
        }
        self.sync_tape_selection();
        self.sync_camera();
        self.sync_loop();
        self.follow_review();
        let mark = render_cache::Mark {
            rev: self.project.as_ref().map(|o| o.project().rev),
            at: self.player.position(TIMELINE),
            playing,
            busy: !self.job_controls.is_empty(),
        };
        let project = self.project.as_ref().map(OpenProject::project);
        if let Some(due) = self.render.tick(now, mark, project) {
            soonest(due);
        }
        self.watch_drops(now);
        let mut i = 0;
        while i < self.waits.len() {
            if matches!(self.waits[i].until, Until::Settled { .. }) && self.settled() {
                let id = self.capture_viewer();
                if let Until::Settled { out } = &mut self.waits[i].until {
                    let out = std::mem::take(out);
                    self.waits[i].until = Until::Capture {
                        id,
                        out,
                        player: Some(PlayerId::of(self.viewer)),
                    };
                }
            }
            let w = &self.waits[i];
            let outcome = match w.until {
                Until::Shown { motion, at, wrap } => {
                    let p = &self.player;
                    let overtaken = p.target != at;
                    if overtaken && matches!(w.job.origin, Origin::Gui { .. }) {
                        Some(Ok(self.state_response_as(wrap)))
                    } else if overtaken {
                        Some(Err(Error::conflict(format!(
                            "another seek moved the viewer to frame {} before frame {at} \
                             showed",
                            p.target
                        ))))
                    } else if let Some(e) = p.failure() {
                        Some(Err(Error::media(format!("preview: {e}"))))
                    } else if p.shown >= p.motion && p.shown >= motion {
                        Some(match p.error() {
                            Some(e) => Err(Error::media(format!("preview: {e}"))),
                            None => Ok(self.state_response_as(wrap)),
                        })
                    } else {
                        None
                    }
                }
                Until::Capture { .. } | Until::Settled { .. } => None,
                Until::Job { ref id } => self
                    .jobs
                    .iter()
                    .find(|j| &j.id == id)
                    .filter(|j| !j.unfinished())
                    .map(job_answer),
            };
            let expired = w.deadline.is_some_and(|d| now >= d);
            let outcome = match outcome {
                Some(r) => Some(r),
                None if expired => Some(match &w.until {
                    Until::Shown { .. } => {
                        Err(Error::internal("timed out waiting for the frame to show"))
                    }
                    Until::Capture { .. } => Err(Error::internal(
                        "timed out waiting for the picture (target=window needs a visible \
                         window; target=viewer works while it is hidden)",
                    )),
                    Until::Settled { .. } => Err(Error::internal(
                        "timed out waiting for the viewer to settle",
                    )),
                    Until::Job { id } => self.job_report(id).map(|r| Response {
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
        self.published_ready
            != (
                self.player.snap(SOURCE).ready,
                self.player.snap(TIMELINE).ready,
            )
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            seq: self.seq,
            pid: std::process::id(),
            socket: self.instance.as_ref().map(|i| i.socket.clone()),
            project: self.project_snap.clone(),
            viewer: self.viewer,
            viewer_frame: self.viewer_frame,
            last_source: self.last_source,
            source: self.player.snap(SOURCE),
            timeline: self.player.snap(TIMELINE),
            source_media: self.source_media,
            source_generator: self.source_generator.clone(),
            source_compound: self.source_compound,
            source_loaded_timeline: self.source_loaded_timeline,
            timeline_open_seq: self.timeline_open_seq,
            source_timeline: self.source_timeline.clone(),
            playheads: Arc::new(
                self.playheads
                    .iter()
                    .map(|(k, &v)| (k.clone(), v))
                    .collect(),
            ),
            source_grid: self.source_grid.clone(),
            multi_marks: self.multi_marks.clone(),
            multi_alone: self.multi_alone,
            multicam: self.multicam,
            angle_tracks: self.angle_tracks,
            multicam_grid: self.multicam_grid,
            multicam_page: self.shown_page(),
            tape: self.tape.clone(),
            selection: self.selection.clone(),
            pool: self.pool.clone(),
            clipboard: self.clipboard.clips(),
            copied_clip: self.clipboard.shown(),
            key_clipboard: self.clipboard.keys(),
            automation_clipboard: (self.clipboard.automation())
                .map(|(t, c)| (*t, c.param, c.params())),
            node_clipboard: self.clipboard.node.is_some(),
            grade_clipboard: self.clipboard.grade.is_some(),
            window_clipboard: (self.clipboard.window.as_ref()).map(|w| w.shape.kind()),
            notices: self.notices.clone(),
            thumbs: self.thumbs.clone(),
            missing: self.missing.clone(),
            transcribed: self.transcribed.clone(),
            fillers: self.fillers.clone(),
            lost_proxies: self.lost_proxies.clone(),
            render_cache: self.render.line(),
            proxy_dir: self.proxy_dir.clone(),
            still_dir: self.still_dir.clone(),
            powergrades: self.powergrades.clone(),
            powergrades_dir: self.powergrades_dir.clone(),
            waveforms: self.waveforms.clone(),
            jobs: self.jobs.clone(),
            audio_scrubbing: self.audio_scrubbing,
            playback_post_roll: self.playback_post_roll,
            shuttle_audio: self.shuttle_audio,
            shuttle_ramp: self.shuttle_ramp,
            shuttle_step: self.shuttle_step,
            loudness: self.player.loudness().clone(),
            loudness_absolute: self.loudness_absolute,
            looping: self.looping,
            fast_review: self.fast_review,
            video_only: self.video_only,
            audio_only: self.audio_only,
            edit_only_rev: self.edit_only_rev,
            source_controls: self.source_controls.clone(),
            source_controls_rev: self.source_controls_rev,
            stats: self.stats,
            timecode_display: self.timecode_display,
            timer1_origin: self.timer1_origin,
            guides: self.guides,
            scopes: self.scopes,
            favorite_effects: self.favorite_effects.clone(),
            lut_folders: self.lut_folders.clone(),
            luts: self.luts.clone(),
            luts_read: self.luts_read,
            show_upscale: self.show_upscale,
            decompose_on_edit: self.decompose_on_edit,
            create_tracks_on_edit: self.create_tracks_on_edit,
            automation_glide_ms: self.automation_glide_ms,
            fast_nudge_frames: self.fast_nudge_frames,
            pre_roll_secs: self.pre_roll_secs,
            post_roll_secs: self.post_roll_secs,
            show_playhead_shadow: self.show_playhead_shadow,
            pre_playhead_shadow_frames: self.pre_playhead_shadow_frames,
            post_playhead_shadow_frames: self.post_playhead_shadow_frames,
            trim_editor_single_viewer: self.trim_editor_single_viewer,
            prioritize_in_out_paste: self.prioritize_in_out_paste,
            switching_clips: self.switching_clips,
            show_thumbnails: self.show_thumbnails,
            disable_thumbnail_refresh: self.disable_thumbnail_refresh,
            bindings: self.bindings.clone(),
            index_layout: self.index_layout.clone(),
            index_layouts: self.index_layouts.clone(),
            preview_error: self.preview_error.clone(),
            theme: self.theme.clone(),
            layout_locked: self.layout_locked,
            active_layout: self.active_layout.clone(),
            layout_prefs_rev: self.layout_prefs_rev,
            history_preview: self.history_preview.clone(),
            flash: self.flash.clone(),
            registers: self.registers.clone(),
        }
    }

    fn reload(&mut self) -> bool {
        let refreshed = match self.project.as_mut().map(OpenProject::refresh) {
            Some(Ok(changed)) => changed,
            Some(Err(e)) => {
                self.notice(format!("reloading the project: {}", e.message), true);
                false
            }
            None => false,
        };
        if refreshed {
            self.refresh_registers();
            self.project_changed(None);
        }
        refreshed
    }

    pub(super) fn close_project(&mut self) {
        let saved = self.project.as_mut().map(OpenProject::close);
        self.open_epoch = self.open_epoch.wrapping_add(1);
        self.saved(saved.unwrap_or_default());
    }

    fn saved(&mut self, saved: Vec<vidcut_core::live_file::Saved>) -> bool {
        let mut told = false;
        for vidcut_core::live_file::Saved { no, result } in saved {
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
            if let (Ok(true), Some(open)) = (result, &self.project) {
                open.compact();
            }
        }
        told
    }

    pub(super) fn refresh_registers(&mut self) {
        let store = (self.project.as_ref()).map(OpenProject::store_between_saves);
        let (project, global) = crate::registers::load_summaries(store, &self.registers_dir);
        let next = RegistersSnapshot { project, global };
        if *self.registers != next {
            self.registers = Arc::new(next);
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

    pub(super) fn follow_theme(&mut self, name: &str) {
        let (theme, error) = chosen_theme(name);
        if *self.theme != theme {
            self.theme = Arc::new(theme);
            self.dirty = true;
        }
        if error != self.theme_error {
            self.theme_error = error.clone();
            if let Some(e) = error {
                self.notice(e, true);
            }
        }
        self.watch_omarchy(name);
    }

    pub(super) fn watch_omarchy(&mut self, name: &str) {
        let wanted = vidcut_settings::themes::colors_from(name, &crate::look::current());
        if wanted != Some(vidcut_settings::themes::ColorsFrom::Omarchy) {
            self.omarchy = None;
            return;
        }
        if self.omarchy.is_none() {
            self.omarchy = project::watcher(
                vidcut_settings::themes::omarchy::relevant,
                self.tx.clone(),
                || Msg::OmarchyChanged,
            )
            .map(|w| (w, None));
        }
        let Some((watcher, armed)) = &mut self.omarchy else {
            return;
        };
        if let Some(dir) = armed.take() {
            let _ = watcher.unwatch(&dir);
        }
        let (dir, whole) = vidcut_settings::themes::omarchy::watched();
        let mode = match whole {
            true => notify::RecursiveMode::Recursive,
            false => notify::RecursiveMode::NonRecursive,
        };
        if watcher.watch(&dir, mode).is_ok() {
            *armed = Some(dir);
        }
    }

    pub(super) fn notice(&mut self, text: String, error: bool) {
        if error {
            vidcut_log::error!("{text}");
        }
        self.notice_seq += 1;
        let notices = Arc::make_mut(&mut self.notices);
        notices.push_back(Notice {
            seq: self.notice_seq,
            text,
            error,
        });
        while notices.len() > NOTICE_CAP {
            notices.pop_front();
        }
        self.dirty = true;
    }

    pub(super) fn register(&self) {
        if let Some(i) = &self.instance {
            let mut i = i.clone();
            i.project = self.open_path();
            if let Err(e) = ipc::registry::register(&i) {
                vidcut_log::warn!("can't register this instance: {e}");
            }
        }
    }

    pub(super) fn run_layout_task(
        &mut self,
        task: impl FnOnce() -> Result<Response> + Send + 'static,
    ) -> Step {
        let worker = self.layout_work.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
            let _ = vidcut_system::threads::spawn("vidcut-layout", Work::Interactive, move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
            tx
        });
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        if worker
            .send(Box::new(move || {
                let _ = reply_tx.send(task());
            }))
            .is_err()
        {
            self.layout_work = None;
            return Step::Now(Err(Error::internal("layout worker stopped")));
        }
        Step::Task(
            Work::Interactive,
            Box::new(move |_| {
                reply_rx
                    .recv()
                    .unwrap_or_else(|_| Err(Error::internal("layout worker stopped")))
            }),
        )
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
            let kind = match origin {
                Origin::Ipc => ClientKind::Ipc,
                Origin::Gui { .. } | Origin::Session => ClientKind::Gui,
            };
            envelope.client = Some(Client::new(kind, None));
        }
        if let Err(e) = envelope.request.check_and_normalize() {
            let method = envelope.request.method();
            return self.rejected(started, &method, origin, reply, e);
        }
        let before = self.project.as_ref().map(|o| o.project());
        let said = envelope
            .request
            .is_mutation()
            .then(|| vidcut_core::describe::describe(sheet_id, &envelope.request, before));
        let job = Job {
            started,
            request: envelope.request.clone(),
            origin,
            reply,
            rev: before.map(|p| p.rev),
            dry_run: envelope.dry_run,
            said,
            notes: Vec::new(),
        };
        if let Some(expected) = expected {
            let open = self.project.as_ref().map(|p| p.store.path());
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
        if let Some(open) = &self.project
            && let Err(e) = envelope.check_rev(open.project().rev)
        {
            return self.finish(job, Err(e));
        }
        if let Some(first) = self.masks_first(&envelope) {
            return self.track_first(first, envelope, job);
        }
        if let Request::Export(ExportCommand::ExportStart(params)) = &envelope.request
            && !vidcut_project::export::is_otio(&params.output)
        {
            return self.start_export(envelope, job);
        }
        if let Request::Export(ExportCommand::RenderStart { .. }) = &envelope.request {
            return self.start_queue(envelope, job);
        }
        if let Some(busy) = self.rendering(&envelope.request) {
            return self.finish(
                job,
                Err(Error::invalid(format!("{busy} renders now; stop it first"))),
            );
        }
        if let Request::Export(
            ExportCommand::RenderAdd(params) | ExportCommand::RenderUpdate { export: params, .. },
        ) = &envelope.request
            && let Some(open) = &self.project
        {
            let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
            let updated = crate::queue::updated(&envelope.request);
            let files = match crate::queue::existing(open.project(), updated, params, &proxies) {
                Ok(f) => f,
                Err(e) => return self.finish(job, Err(e)),
            };
            if envelope.dry_run {
                let res = match &envelope.request {
                    Request::Export(ExportCommand::RenderAdd(_)) => {
                        vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::RenderAdd(
                            vidcut_commands::RenderAddAnswer::Existing { existing: files },
                        ))
                    }
                    _ => vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::RenderUpdate(
                            vidcut_commands::RenderUpdateAnswer::Existing { existing: files },
                        ),
                    ),
                };
                return self.finish(
                    job,
                    Ok(Response {
                        result: res,
                        dry_run: true,
                        ..Response::default()
                    }),
                );
            }
            if let Err(e) = crate::queue::refuse_existing(&files) {
                return self.finish(job, Err(e));
            }
        }
        let limit = match &envelope.request {
            Request::Export(ExportCommand::JobsWait { timeout, .. }) => {
                match timeout.map(|t| Duration::try_from_secs_f64(t.max(0.0))) {
                    None => None,
                    Some(Ok(d)) => Some(d),
                    Some(Err(_)) => {
                        return self.finish(job, Err(Error::usage("timeout: invalid seconds")));
                    }
                }
            }
            _ => Some(WAIT_LIMIT),
        };
        let result = self.dispatch(envelope, &job);
        match result {
            Step::Now(r) => self.finish(job, r),
            Step::Wait(until) => self.waits.push(Wait {
                job: Job { rev: None, ..job },
                until,
                deadline: limit.map(|l| Instant::now() + l),
            }),
            Step::Task(work, task) => self.spawn_task(Job { rev: None, ..job }, work, task),
            Step::Make(make) => {
                let tx = self.tx.clone();
                let job = Job { rev: None, ..job };
                let _ =
                    vidcut_system::threads::spawn("vidcut-make", Work::Interactive, move || {
                        let _ = tx.send(Msg::Made {
                            job,
                            result: make(),
                        });
                    });
            }
            Step::Measure(measure, then, playhead) => {
                let tx = self.tx.clone();
                let project = self.open_tag();
                let cancel = job
                    .reply
                    .as_ref()
                    .map(|r| r.cancel.clone())
                    .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
                let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Job, move || {
                    let _guard = vidcut_media::cancel::Guard::set(cancel);
                    let result = measure();
                    let _ = tx.send(Msg::Measured {
                        job: Box::new(job),
                        envelope: *then,
                        result,
                        encode: None,
                        project,
                        playhead,
                    });
                });
            }
            Step::Encode(encode, then, title, kind) => {
                self.start_encode(job, encode, *then, title, kind);
            }
            Step::Need(need, inflight) => {
                self.start_need(job, *need, *inflight);
            }
        }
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
        });
        handle.shutdown();
        thread.join().unwrap();
        assert!(temp.path().exists());
        file.write_all(b"ok").unwrap();
        drop(file);
        assert_eq!(std::fs::read(temp.path()).unwrap(), b"ok");
    }
}
