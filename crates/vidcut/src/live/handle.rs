use crate::env::AvEnv;
use crate::ipc::Instance;
use crate::paths;
use crate::threads::Work;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::Sender;
use std::sync::mpsc::channel;
use std::time::Duration;
use std::time::Instant;
use vidcut_core::Envelope;
use vidcut_core::Error;
use vidcut_core::Project;
use vidcut_core::Response;
use vidcut_core::Result;
use vidcut_core::editor::Env;
use vidcut_core::lru::Lru;
use vidcut_core::lru::Uncapped;
use vidcut_core::model::Format;
use vidcut_core::model::Marks;
use vidcut_core::model::Title;
use vidcut_core::ops::ClipSpans;
use vidcut_core::request::TimecodeDisplay;
use vidcut_core::request::ViewerFrame;
use vidcut_core::request::ViewerMode;
use vidcut_core::sources::Sources;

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
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn send(&self, envelope: Envelope) {
        self.send_from(envelope, false, None);
    }

    fn send_from(&self, envelope: Envelope, drag: bool, reply: Option<Reply>) {
        let _ = self.tx.send(Msg::Request {
            envelope,
            origin: Origin::Gui { drag },
            project: None,
            reply,
        });
    }

    pub fn request(&self, method: &str, params: Value) {
        self.request_from(method, params, false, None);
    }

    pub fn request_answered(&self, method: &str, params: Value) -> Answer {
        let (tx, rx) = channel();
        let reply = Reply {
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            notice: true,
        };
        self.request_from(method, params, false, Some(reply));
        Answer(rx)
    }

    pub fn audition(&self, audition: Option<Audition>) {
        let _ = self.tx.send(Msg::Audition(audition));
    }

    pub fn skip(&self, parts: Option<Vec<ClipSpans>>) {
        let _ = self.tx.send(Msg::Skip(parts));
    }

    pub fn preview_title(&self, title: Option<(String, Title)>) {
        let _ = self.tx.send(Msg::PreviewTitle(title));
    }

    pub fn preview_pictures(&self, pictures: Vec<(String, vidcut_core::model::Picture)>) {
        let _ = self.tx.send(Msg::PreviewPictures(pictures));
    }

    pub fn preview_grade(&self, grade: Option<vidcut_core::model::Grade>) {
        let _ = self.tx.send(Msg::PreviewGrade(grade));
    }

    pub fn show_subtitles(&self, view: Option<vidcut_av::player::SubtitleView>) {
        let _ = self.tx.send(Msg::Subtitles(view));
    }

    pub fn preview_free_title(&self, title: Option<(Title, i64, f64, bool)>) {
        let _ = self
            .tx
            .send(Msg::FreeTitle(title.map(|(title, at, fraction, gap)| {
                FreeTitle {
                    title,
                    at,
                    fraction,
                    gap,
                }
            })));
    }

    pub fn request_drag(&self, method: &str, params: Value) {
        self.request_from(method, params, true, None);
    }

    fn request_from(&self, method: &str, params: Value, drag: bool, reply: Option<Reply>) {
        match Envelope::from_json(json!({ "method": method, "params": params })) {
            Ok(e) => self.send_from(e, drag, reply),
            Err(e) => {
                let _ = self.tx.send(Msg::TaskDone {
                    job: Job {
                        method: method.into(),
                        params,
                        origin: Origin::Gui { drag },
                        reply,
                        rev: None,
                        dry_run: false,
                        said: None,
                        notes: Vec::new(),
                    },
                    result: Err(Error::internal(e)),
                });
            }
        }
    }

    pub fn call(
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

    pub fn history_preview(&self, at: Option<PreviewAt>) {
        let _ = self.tx.send(Msg::HistoryPreview(at));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
    }

    pub fn shutdown_and_wait(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.tx.send(Msg::Shutdown).is_ok() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub fn start(config: Config) -> (Handle, std::thread::JoinHandle<()>) {
    let (tx, rx) = channel();
    let pid = std::process::id();
    let (audio, budget, gpu_pictures) = match config.player {
        Some(p) => (Some(p.audio), p.budget, p.gpu_pictures),
        None => (None, vidcut_av::player::Budget::both(0), Vec::new()),
    };
    vidcut_av::player::set_budget(budget);
    let player = {
        let (tx, notify) = (tx.clone(), config.notify.clone());
        Player::new(
            audio,
            gpu_pictures,
            config.renderer.clone(),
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
        version: crate::system::BUILD.into(),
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
            .unwrap_or_else(crate::paths::config_dir),
    );
    let (proj_regs, glob_regs) = crate::registers::load_summaries(None, &registers_dir);
    let registers = Arc::new(snapshot::RegistersSnapshot {
        project: proj_regs,
        global: glob_regs,
    });
    let preferences = crate::preferences::path();
    if let Some(dir) = preferences.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let themes = crate::themes::dir();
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
        notify: config.notify,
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
        clipboard: Vec::new(),
        copied_clip: None,
        copies: 0,
        compound_clipboard: Vec::new(),
        key_clipboard: Vec::new(),
        automation_clipboard: None,
        node_clipboard: None,
        grade_clipboard: None,
        window_clipboard: None,
        cue_clipboard: Vec::new(),
        clipboard_fps: None,
        log: VecDeque::new(),
        log_seq: 0,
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
        source_controls: vidcut_core::request::SourceControls::default(),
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
        timeline_due: None,
        timeline_loaded_at: None,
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
        duck_kept: Uncapped::new(),
        playheads: vidcut_core::lru::Lru::new(),
        open_timeline: None,
        timeline_base: None,
        source_cache: None,
    };
    live.watch_omarchy(&prefs.appearance.theme);
    let shared = Arc::new(Mutex::new(Arc::new(live.snapshot())));
    let thread_shared = shared.clone();
    let project = config.project;
    let create = config.create;
    let thread = crate::threads::spawn("vidcut-session", Work::Interactive, move || {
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
    pub(super) project: Project,
    pub(super) at: PreviewAt,
    pub(super) rev: u64,
}

pub(super) fn start_previews(
    inbox: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Option<Sender<Preview>> {
    let (tx, rx) = channel::<Preview>();
    crate::threads::spawn("vidcut-preview", Work::Interactive, move || {
        let mut past = vidcut_core::past::Past::default();
        while let Ok(mut job) = rx.recv() {
            std::thread::sleep(Duration::from_millis(30));
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            let result = match job.at {
                PreviewAt::Step(step) => job.store.project_at(&mut past, job.project, step),
                PreviewAt::Version(id, k) => job.store.version_at(&mut past, job.project, id, k),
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
    c: &vidcut_core::model::Clip,
    m: &vidcut_core::model::Media,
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
    c: &vidcut_core::model::Clip,
    k: &vidcut_core::model::Compound,
) -> Marks {
    let end = k.frames.max(1);
    let to = |x: i64| vidcut_core::time::rescale(x, p.fps(), k.fps);
    let (lo, hi) = c.shown();
    let mark_in = to(lo).clamp(0, end - 1);
    Marks {
        mark_in: Some(mark_in),
        mark_out: Some(to(hi).clamp(mark_in + 1, end)),
        audio: None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SourceContent {
    Clip(String),
    TimelineClip(String),
    TimelineNestedClip(String),
    Tape,
    Multi(String),
    Generator,
    Compound(String),
    Timeline(String),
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

pub(super) const LOG_CAP: usize = 500;
pub(super) const NOTICE_CAP: usize = 20;

pub(crate) const WAVEFORM_RATE: u32 = 100;

pub(super) fn media_version(m: &vidcut_core::model::Media) -> String {
    format!(
        "{}|{}|{}|{}",
        m.path.display(),
        m.size,
        m.mtime_ns,
        m.sequence.as_ref().map_or(0, |s| s.count)
    )
}

pub(super) fn make_thumbs(
    media: &vidcut_core::model::Media,
    (lut, look): (Option<&Path>, &str),
) -> std::result::Result<bool, String> {
    let origin = paths::media_origin(media);
    let file = crate::thumbcache::thumbs_file(media, &origin, look);
    if crate::thumbcache::has_thumbs(&file) {
        return Ok(true);
    }
    let input = vidcut_av::decode::Input::of_media(media);
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let decoder = decoder.as_ref();
    let (count, (w, h)) = (crate::thumbcache::THUMBS, crate::thumbcache::THUMB_SIZE);
    let look = (
        media.color_space,
        crate::thumbcache::drawn_alpha(media),
        lut,
    );
    let (images, times) = match media.sequence.as_ref().map(|s| s.count) {
        Some(pictures) => {
            vidcut_av::thumbs::filmstrip_pictures(&input, pictures, count, w, h, decoder, look)
        }
        None => vidcut_av::thumbs::filmstrip(&input, count, w, h, decoder, look),
    }
    .map_err(|e| e.to_string())?;
    Ok(!images.is_empty() && crate::thumbcache::store_thumbs(&file, &origin, &images, &times))
}

pub(super) fn chosen_name() -> String {
    crate::preferences::load()
        .map(|p| p.appearance.theme)
        .unwrap_or_else(|_| crate::themes::DEFAULT.into())
}

pub(super) fn chosen_theme(name: &str) -> (crate::themes::Theme, Option<String>) {
    match crate::themes::load(name) {
        Ok(t) => (t, None),
        Err(e) => (
            crate::themes::load(crate::themes::DEFAULT)
                .unwrap_or_else(|_| crate::themes::default_theme().clone()),
            Some(format!(
                "The theme {name} doesn't load, so the default one shows. {}",
                e.message
            )),
        ),
    }
}
