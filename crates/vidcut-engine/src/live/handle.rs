use crate::env::AvEnv;
use crate::ipc::Instance;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vidcut_base::lru::Lru;
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, Response, TimecodeDisplay, ViewerFrame, ViewerMode};
use vidcut_core::editor::Env;
use vidcut_project::model::{Format, Marks, MediaId};
use vidcut_project::sources::Sources;
use vidcut_project::{Project, fingerprint};
use vidcut_system::threads::Work;

use super::drops;
use super::helpers::*;
use super::jobs;
use super::missing;
use super::player::Player;
use super::project;
use super::render_cache;
use super::workers::Workers;
use super::*;

#[derive(Clone)]
pub struct Handle {
    pub(super) tx: Sender<Msg>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
}

impl Handle {
    fn send_from(&self, envelope: Envelope, drag: bool, reply: Option<Reply>) {
        let _ = self.tx.send(Msg::Request {
            envelope,
            origin: Origin::Gui { drag },
            project: None,
            reply,
        });
    }

    fn request_from(&self, method: &str, params: Value, drag: bool, reply: Option<Reply>) {
        match Envelope::from_json(json!({ "method": method, "params": params })) {
            Ok(e) => self.send_from(e, drag, reply),
            Err(e) => {
                let _ = self.tx.send(Msg::Rejected {
                    started: std::time::Instant::now(),
                    method: method.into(),
                    origin: Origin::Gui { drag },
                    reply,
                    error: e,
                });
            }
        }
    }
}

impl Engine for Handle {
    fn call(
        &self,
        envelope: Envelope,
        origin: Origin,
        project: Option<PathBuf>,
        progress: &mut dyn FnMut(Option<Value>) -> bool,
    ) -> Result<Response> {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        if !progress(None) {
            cancel.store(true, Ordering::Relaxed);
        }
        self.tx
            .send(Msg::Request {
                envelope,
                origin,
                project,
                reply: Some(Reply {
                    tx,
                    cancel: cancel.clone(),
                    notice: false,
                }),
            })
            .map_err(|_| Error::no_instance("the vidcut GUI is shutting down"))?;
        loop {
            match rx.recv_timeout(CLIENT_POLL) {
                Ok(ReplyEvent::Progress(v)) => {
                    if !progress(Some(v)) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                Ok(ReplyEvent::Done(r)) => return r,
                Err(RecvTimeoutError::Timeout) => {
                    if !progress(None) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::no_instance("the vidcut GUI is shutting down"));
                }
            }
        }
    }

    fn send(&self, command: Envelope) {
        self.send_from(command, false, None);
    }

    fn send_drag(&self, command: Envelope) {
        self.send_from(command, true, None);
    }

    fn send_answered(&self, command: Envelope) -> Answer {
        let (tx, rx) = channel();
        let reply = Reply {
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            notice: true,
        };
        self.send_from(command, false, Some(reply));
        Answer(rx)
    }

    fn request(&self, method: &str, params: Value) {
        self.request_from(method, params, false, None);
    }

    fn request_drag(&self, method: &str, params: Value) {
        self.request_from(method, params, true, None);
    }

    fn request_answered(&self, method: &str, params: Value) -> Answer {
        let (tx, rx) = channel();
        let reply = Reply {
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            notice: true,
        };
        self.request_from(method, params, false, Some(reply));
        Answer(rx)
    }

    fn preview(&self, preview: vidcut_bridge::Preview) {
        let _ = self.tx.send(Msg::Preview(preview));
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
    }

    fn shutdown_and_wait(&self, patience: Duration) {
        let deadline = Instant::now() + patience;
        while self.tx.send(Msg::Shutdown).is_ok() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub fn start(config: Config) -> (Handle, std::thread::JoinHandle<()>) {
    let (tx, rx) = channel();
    let pid = std::process::id();
    vidcut_play::player::set_budget(match config.viewer {
        Some(_) => crate::preferences::player_budget(),
        None => vidcut_play::player::Budget::both(0),
    });
    let viewer = config.viewer;
    let notify: Arc<dyn Fn() + Send + Sync> = {
        let (viewer, notify) = (viewer.clone(), config.notify);
        Arc::new(move || {
            notify();
            if let Some(viewer) = &viewer {
                viewer.wake();
            }
        })
    };
    let player = {
        let (tx, notify) = (tx.clone(), notify.clone());
        Player::new(
            viewer,
            Arc::new(move || {
                let _ = tx.send(Msg::Picture);
                notify();
            }),
        )
    };
    let instance = config.socket.clone().map(|socket| Instance {
        pid,
        socket,
        project: None,
        version: crate::system::build().into(),
    });
    let prefs = crate::preferences::load().unwrap_or_default();
    let (theme, theme_error) = chosen_theme(&prefs.appearance.theme);
    let theme = Arc::new(theme);
    let env = AvEnv::new();
    let powergrades = Arc::new(env.load_powergrades().unwrap_or_default());
    let powergrades_dir: Arc<Path> = Arc::from(env.powergrades_dir());
    let registers_dir: Arc<Path> = Arc::from(
        config
            .registers_dir
            .unwrap_or_else(vidcut_system::dirs::config),
    );
    let (proj_regs, glob_regs) = crate::registers::load_summaries(None, &registers_dir);
    let registers = Arc::new(RegistersSnapshot {
        project: proj_regs,
        global: glob_regs,
    });
    let preferences = vidcut_settings::preferences::path();
    if let Some(dir) = preferences.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let themes = vidcut_settings::themes::dir();
    let _ = std::fs::create_dir_all(&themes);
    let look_changed = tx.clone();
    crate::look::watch(std::sync::Arc::new(move || {
        let _ = look_changed.send(Msg::PreferencesChanged);
    }));
    let mut live = Live {
        _preferences: project::watch(&preferences, tx.clone(), || Msg::PreferencesChanged),
        _themes: project::watch_dir(&themes, tx.clone(), || Msg::PreferencesChanged),
        omarchy: None,
        omarchy_due: None,
        theme,
        theme_error: theme_error.clone(),
        tx: tx.clone(),
        rx,
        published_ready: (false, false),
        notify,
        renderer: config.renderer,
        instance,
        project: None,
        project_snap: None,
        viewer: ViewerMode::Timeline,
        viewer_frame: ViewerFrame::Page,
        last_source: ViewerMode::SourceClip,
        source_media: None,
        source_generator: None,
        source_compound: None,
        source_loaded_timeline: None,
        timeline_open_seq: 0,
        source_timeline: None,
        source_grid: Default::default(),
        multi_marks: Default::default(),
        multi_alone: false,
        multicam: false,
        angle_tracks: Default::default(),
        multicam_grid: Default::default(),
        multicam_page: 1,
        multicam_held: None,
        multi_bin: None,
        multi_position: 0,
        multi_media: None,
        generator_position: 0,
        source_content: None,
        source_positions: Lru::new(),
        tape_position: 0,
        tape: Arc::new(Vec::new()),
        tape_media: None,
        player,
        skipping: None,
        free_title: None,
        free_pictures: Vec::new(),
        title_preview: None,
        selection: Selection::default(),
        pool: PoolView::default(),
        clipboard: Default::default(),
        copies: 0,
        notices: Arc::new(VecDeque::new()),
        notice_seq: 0,
        thumbs: Arc::new(HashSet::new()),
        missing: Arc::new(HashSet::new()),
        transcribed: Arc::new(HashSet::new()),
        fillers: Arc::new(prefs.transcripts.fillers.clone()),
        lost_proxies: Arc::new(HashMap::new()),
        proxy_dir: Arc::from(Path::new("")),
        still_dir: Arc::from(Path::new("")),
        powergrades,
        powergrades_dir,
        powergrades_stamp: None,
        registers_dir,
        missing_watch: missing::MissingWatch::start(tx.clone()),
        thumbs_wanted: HashMap::new(),
        thumbs_on: prefs.thumbnails.disk_cache,
        waveforms: Arc::new(HashMap::new()),
        waveforms_wanted: HashMap::new(),
        workers: Workers::new(2),
        jobs: Arc::new(Vec::new()),
        job_controls: HashMap::new(),
        turns: jobs::Turns::default(),
        render: render_cache::Background::new(tx.clone(), &prefs),
        drops: drops::Drops::default(),
        gates: HashMap::new(),
        job_replies: HashMap::new(),
        next_job: 1,
        hearing: 0,
        audio_scrubbing: true,
        playback_post_roll: false,
        shuttle_audio: prefs.player.shuttle_audio,
        shuttle_ramp: prefs.player.shuttle_ramp,
        shuttle_step: prefs.player.shuttle_step,
        loudness_absolute: false,
        looping: false,
        fast_review: false,
        review_speed: None,
        video_only: false,
        audio_only: false,
        edit_only_rev: 0,
        source_controls: vidcut_commands::SourceControls::default(),
        source_controls_rev: 0,
        layout_locked: prefs.appearance.layout_locked,
        active_layout: prefs.appearance.active_layout.clone(),
        layout_prefs_rev: 0,
        layout_work: None,
        stats: false,
        timecode_display: TimecodeDisplay::Auto,
        timer1_origin: Timer1Origin::default(),
        guides: prefs.viewer.guides,
        scopes: prefs.viewer.scopes,
        favorite_effects: Arc::new(prefs.favorite_effects.clone()),
        lut_folders: Arc::new(prefs.luts.folders.clone()),
        luts: Arc::default(),
        luts_read: 0,
        show_upscale: prefs.viewer.upscale,
        decompose_on_edit: prefs.editing.decompose_on_edit,
        create_tracks_on_edit: prefs.editing.create_tracks_on_edit,
        automation_glide_ms: prefs.editing.automation_glide_ms,
        fast_nudge_frames: prefs.editing.fast_nudge_frames,
        pre_roll_secs: prefs.editing.pre_roll_secs,
        post_roll_secs: prefs.editing.post_roll_secs,
        show_playhead_shadow: prefs.editing.show_playhead_shadow,
        pre_playhead_shadow_frames: prefs.editing.pre_playhead_shadow_frames,
        post_playhead_shadow_frames: prefs.editing.post_playhead_shadow_frames,
        trim_editor_single_viewer: prefs.editing.trim_editor_single_viewer,
        prioritize_in_out_paste: prefs.editing.prioritize_in_out_paste,
        switching_clips: prefs.color.switching_clips,
        show_thumbnails: prefs.color.show_thumbnails,
        disable_thumbnail_refresh: prefs.color.disable_thumbnail_refresh,
        bindings: Arc::new(crate::preferences::bindings()),
        index_layout: prefs.index_layout.clone(),
        index_layouts: Arc::new(prefs.index_layouts.clone()),
        masks_making: false,
        after_tracks: Vec::new(),
        masks_failed: Lru::new(),
        audio_noticed: None,
        registers,
        playing: false,
        waits: Vec::new(),
        next_capture: 1,
        timeline_due: false,
        seq: 0,
        dirty: true,
        answers: Vec::new(),
        preview_error: config.preview_error,
        history_preview: None,
        preview_wanted: None,
        previews: None,
        past: Default::default(),
        flash: None,
        flash_seq: 0,
        duck_measuring: HashSet::new(),
        duck_failed: HashSet::new(),
        duck_kept: Default::default(),
        coloring: None,
        uncolored: None,
        playheads: vidcut_base::lru::Lru::new(),
        open_timeline: None,
        heard: None,
        source_cache: None,
    };
    live.watch_omarchy(&prefs.appearance.theme);
    let shared = Arc::new(Mutex::new(Arc::new(live.snapshot())));
    let thread_shared = shared.clone();
    let project = config.project;
    let create = config.create;
    let thread = vidcut_system::threads::spawn("vidcut-session", Work::Interactive, move || {
        if let Some(e) = theme_error {
            live.notice(e, true);
        }
        if let Some(path) = project
            && let Err(e) = to_make(&path, create, false, &Format::default())
                .and_then(|new| live.open_project(&path, new))
        {
            live.notice(
                format!("can't open {}: {}", path.display(), e.message),
                true,
            );
        }
        live.register();
        live.run(&thread_shared);
    })
    .expect("spawning the session thread");
    (Handle { tx, shared }, thread)
}

pub(super) struct Preview {
    pub(super) store: vidcut_core::Store,
    pub(super) saving: vidcut_core::live_file::Saving,
    pub(super) project: Project,
    pub(super) at: PreviewAt,
    pub(super) rev: u64,
}

pub(super) fn start_previews(
    inbox: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Option<Sender<Preview>> {
    let (tx, rx) = channel::<Preview>();
    vidcut_system::threads::spawn("vidcut-preview", Work::Interactive, move || {
        let mut past = vidcut_core::past::Past::default();
        while let Ok(mut job) = rx.recv() {
            std::thread::sleep(Duration::from_millis(30));
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            let result = match (job.saving.wait(), job.at) {
                (false, _) => Err(Error::internal("the last edit isn't saved")),
                (true, PreviewAt::Step(step)) => job.store.project_at(&mut past, job.project, step),
                (true, PreviewAt::Version(id, k)) => {
                    (job.store).version_at(&mut past, job.project, id, k)
                }
            };
            let done = Msg::Previewed {
                at: job.at,
                rev: job.rev,
                result,
            };
            if inbox.send(done).is_err() {
                return;
            }
            notify();
        }
    })
    .ok()?;
    Some(tx)
}

pub(super) fn timeline_marks(
    p: &Project,
    c: &vidcut_project::model::Clip,
    m: &vidcut_project::model::Media,
) -> Marks {
    let end = p.clip_frames(m).max(1);
    let (lo, hi) = p.clip_span(m, c.shown());
    let mark_in = lo.clamp(0, end - 1);
    Marks {
        mark_in: Some(mark_in),
        mark_out: Some(hi.clamp(mark_in + 1, end)),
        audio: None,
    }
}

pub(super) fn nested_timeline_marks(
    p: &Project,
    c: &vidcut_project::model::Clip,
    k: vidcut_project::model::Played<'_>,
) -> Marks {
    let end = k.frames(p).max(1);
    let to = |x: i64| vidcut_project::time::rescale(x, p.fps(), k.sheet().fps);
    let (lo, hi) = c.shown();
    let mark_in = to(lo).clamp(0, end - 1);
    Marks {
        mark_in: Some(mark_in),
        mark_out: Some(to(hi).clamp(mark_in + 1, end)),
        audio: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Shown {
    Media(MediaId),
    Compound(TimelineId),
    Timeline(TimelineId),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SourceContent {
    Clip(MediaId),
    TimelineClip(MediaId),
    TimelineNestedClip(TimelineId),
    Tape,
    Multi(String),
    Generator,
    Compound(TimelineId),
    Timeline(TimelineId),
}

pub(super) enum Until {
    Shown {
        motion: u64,
        at: i64,
    },
    Job {
        id: String,
    },
    Settled {
        out: PathBuf,
    },
    Capture {
        id: u64,
        out: PathBuf,
        player: Option<PlayerId>,
    },
}

pub(super) struct Wait {
    pub(super) job: Job,
    pub(super) until: Until,
    pub(super) deadline: Option<Instant>,
}

pub(super) const WAIT_LIMIT: Duration = Duration::from_secs(10);

pub(super) const CLIENT_POLL: Duration = Duration::from_millis(50);

pub(super) const MASKS_FIRST: &str = "Track Masks";

pub(super) const JOBS_KEPT: usize = 50;

pub(super) const POSITIONS_KEPT: usize = 4096;

pub(super) const MASK_FAILS_KEPT: usize = 4096;

pub(super) const DUCK_KEPT: usize = 512;

pub(super) const NOTICE_CAP: usize = 20;

pub(super) fn media_version(m: &vidcut_project::model::Media) -> String {
    format!(
        "{}|{}|{}|{}",
        m.path.display(),
        m.size,
        m.mtime_ns,
        m.sequence.as_ref().map_or(0, |s| s.count)
    )
}

pub(super) fn make_thumbs(
    media: &vidcut_project::model::Media,
    (lut, look): (Option<&Path>, &str),
) -> std::result::Result<bool, String> {
    let origin = fingerprint::media_origin(media);
    let file = crate::thumbcache::thumbs_file(media, &origin, look);
    if crate::thumbcache::has_thumbs(&file) {
        return Ok(true);
    }
    let input = vidcut_media::decode::Input::of_media(media);
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let decoder = decoder.as_ref();
    let (count, (w, h)) = (crate::thumbcache::THUMBS, crate::thumbcache::THUMB_SIZE);
    let look = (
        media.color_space,
        vidcut_project::fingerprint::drawn_alpha(media),
        lut,
    );
    let (images, times) = match media.sequence.as_ref().map(|s| s.count) {
        Some(pictures) => {
            vidcut_draw::thumbs::filmstrip_pictures(&input, pictures, count, w, h, decoder, look)
        }
        None => vidcut_draw::thumbs::filmstrip(&input, count, w, h, decoder, look),
    }
    .map_err(|e| e.to_string())?;
    Ok(!images.is_empty() && crate::thumbcache::store_thumbs(&file, &origin, &images, &times))
}

pub(super) fn chosen_name() -> String {
    crate::preferences::load()
        .map(|p| p.appearance.theme)
        .unwrap_or_else(|_| vidcut_settings::themes::DEFAULT.into())
}

pub(super) fn chosen_theme(name: &str) -> (vidcut_settings::themes::Theme, Option<String>) {
    let look = crate::look::current();
    match vidcut_settings::themes::load(name, &look) {
        Ok(t) => (t, None),
        Err(e) => (
            vidcut_settings::themes::load(vidcut_settings::themes::DEFAULT, &look)
                .unwrap_or_else(|_| vidcut_settings::themes::default_theme().clone()),
            Some(format!(
                "The theme {name} doesn't load, so the default one shows. {}",
                e.message
            )),
        ),
    }
}
