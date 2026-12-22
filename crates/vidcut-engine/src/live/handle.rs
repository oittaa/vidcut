use crate::link::Instance;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, ProgressReport, Response};
use vidcut_project::model::{Format, Marks, MediaId};
use vidcut_project::{Project, fingerprint};
use vidcut_system::threads::Work;

use super::helpers::*;
use super::owners;
use super::owners::playback::player::Player;
use super::*;

#[derive(Clone)]
pub struct Handle {
    pub(super) tx: Sender<Msg>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
    session: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl Handle {
    pub(super) fn attach_session(&self, session: std::thread::JoinHandle<()>) {
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(session);
    }

    fn send_from(&self, envelope: Envelope, drag: bool, reply: Option<Reply>) {
        let _ = self.tx.send(Msg::Request {
            envelope: Box::new(envelope),
            origin: Origin::Gui { drag },
            project: None,
            reply,
        });
    }
}

impl Engine for Handle {
    fn call(
        &self,
        envelope: Envelope,
        origin: Origin,
        project: Option<PathBuf>,
        progress: &mut dyn FnMut(Option<ProgressReport>) -> bool,
    ) -> Result<Response> {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        if !progress(None) {
            cancel.store(true, Ordering::Relaxed);
        }
        self.tx
            .send(Msg::Request {
                envelope: Box::new(envelope),
                origin,
                project,
                reply: Some(Reply {
                    tx,
                    cancel: cancel.clone(),
                    notice: false,
                    wake: None,
                }),
            })
            .map_err(|_| Error::no_instance("the vidcut GUI is shutting down"))?;
        loop {
            match rx.recv_timeout(CLIENT_POLL) {
                Ok(ReplyEvent::Progress(r)) => {
                    if !progress(Some(r)) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                Ok(ReplyEvent::Done(r)) => return *r,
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
            wake: None,
        };
        self.send_from(command, false, Some(reply));
        Answer(rx)
    }

    fn ask(&self, command: Envelope, wake: vidcut_bridge::Wake) -> vidcut_bridge::Asked {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let reply = Reply {
            tx,
            cancel: cancel.clone(),
            notice: false,
            wake: Some(wake),
        };
        self.send_from(command, false, Some(reply));
        vidcut_bridge::Asked::new(rx, cancel)
    }

    fn read_folder_bg(
        &self,
        path: PathBuf,
        wake: vidcut_bridge::Wake,
    ) -> vidcut_bridge::Pending<vidcut_bridge::FolderRuns> {
        let (tx, rx) = channel();
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::ReadFolder {
                path,
                tx,
                wake,
            }));
        vidcut_bridge::Pending(rx)
    }

    fn scan_dropped(
        &self,
        paths: Vec<PathBuf>,
        wake: vidcut_bridge::Wake,
    ) -> vidcut_bridge::Pending<vidcut_bridge::DroppedScan> {
        let (tx, rx) = channel();
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::ScanDropped {
                paths,
                tx,
                wake,
            }));
        vidcut_bridge::Pending(rx)
    }

    fn otio_file_bg(
        &self,
        path: PathBuf,
        wake: vidcut_bridge::Wake,
    ) -> vidcut_bridge::Pending<Result<vidcut_bridge::OtioFile>> {
        let (tx, rx) = channel();
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::OtioFile {
                path,
                tx,
                wake,
            }));
        vidcut_bridge::Pending(rx)
    }

    fn still_picture_bg(
        &self,
        path: PathBuf,
        height: u32,
        wake: vidcut_bridge::Wake,
    ) -> vidcut_bridge::Pending<Option<vidcut_project::image::Image>> {
        let (tx, rx) = channel();
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::StillPicture {
                path,
                height,
                tx,
                wake,
            }));
        vidcut_bridge::Pending(rx)
    }

    fn title_picture_bg(
        &self,
        fonts: vidcut_bridge::Fonts,
        title: vidcut_project::model::Title,
        size: (u32, u32),
        timeline: u32,
        wake: vidcut_bridge::Wake,
    ) -> vidcut_bridge::Pending<Option<vidcut_project::letters::Sprite>> {
        let (tx, rx) = channel();
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::TitlePicture {
                fonts,
                title: Box::new(title),
                size,
                timeline,
                tx,
                wake,
            }));
        vidcut_bridge::Pending(rx)
    }

    fn reveal_file(&self, path: PathBuf) {
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::RevealFile(path)));
    }

    fn open_file(&self, path: PathBuf) {
        let _ = self
            .tx
            .send(Msg::WindowTask(owners::jobs::WindowWork::OpenFile(path)));
    }

    fn release_sync_sound(&self, sound: Box<dyn vidcut_bridge::SyncSound>) {
        let _ = self.tx.send(Msg::DropSyncSound(sound));
    }

    fn quit_after(&self, patience: Duration) {
        owners::jobs::spawn::quit_after(self.clone(), patience);
    }

    fn exit_within(&self, patience: Duration) {
        vidcut_system::threads::end_within(patience);
    }

    fn finish_session(&self) {
        vidcut_system::threads::ending("the session");
        let started = Instant::now();
        self.shutdown();
        if let Some(t) = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = t.join();
        }
        vidcut_log::debug!(
            "the session ended in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        vidcut_system::threads::ending("the window and its app");
    }

    fn preview(&self, preview: vidcut_bridge::Preview) {
        let _ = self.tx.send(Msg::Preview(Box::new(preview)));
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
    crate::cache_store::ready();
    let (tx, rx) = channel();
    let pid = std::process::id();
    let (settings, theme_error) = owners::settings::SettingsOwner::new(&tx, config.bridge_prefs);
    apply_process_settings(
        settings.prefs(),
        settings.cache_policy(),
        match config.viewer {
            Some(_) => settings.player_budget(),
            None => vidcut_play::player::Budget::both(0),
        },
    );
    if config.viewer.is_some() {
        vidcut_storage::cache::start_background(vidcut_storage::cache::Disk::of);
    }
    let viewer = config.viewer;
    if let Some(v) = &viewer {
        v.attach_engine(tx.clone());
        v.set_settings(
            settings.gpu_decoding(),
            settings.audio_device(),
            settings.audio_plugin_scan_config(),
        );
    }
    let notify: Arc<dyn Fn() + Send + Sync> = {
        let (viewer, notify) = (viewer.clone(), config.notify);
        Arc::new(move || {
            notify();
            if let Some(viewer) = &viewer {
                viewer.wake();
            }
        })
    };
    let caches = config.caches.unwrap_or_default();
    let player = {
        let (tx, notify) = (tx.clone(), notify.clone());
        Player::new(
            viewer,
            Arc::new(move || {
                let _ = tx.send(Msg::Picture);
                notify();
            }),
            settings.gpu_decoding(),
            settings.audio_device(),
            settings.audio_plugin_scan_config(),
            settings.shuttle_audio(),
            caches.render.clone(),
            config.live_plugins,
        )
    };
    let instance = config.socket.clone().map(|socket| Instance {
        pid,
        socket,
        project: None,
        version: crate::system::build().into(),
    });
    let playback = owners::playback::PlaybackOwner::new(
        player,
        config.preview_error,
        settings.prefs(),
        caches.render.clone(),
    );
    let project_owner = owners::project::ProjectOwner::new(config.registers_dir.map(Arc::from));
    let mut live = Live {
        messages: owners::messages::MessagesOwner::new(),
        settings,
        jobs: owners::jobs::JobsOwner::new(),
        media_facts: owners::media_facts::MediaFactsOwner::new(tx.clone(), caches),
        workspace: owners::workspace::WorkspaceOwner::new(),
        playback,
        project: project_owner,
        tx: tx.clone(),
        rx,
        published_ready: (false, false),
        notify,
        renderer: config.renderer,
        instance,
        waits: Vec::new(),
        next_capture: 1,
        seq: 0,
        dirty: true,
        answers: Vec::new(),
        headless: false,
    };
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
    (
        Handle {
            tx,
            shared,
            session: Arc::new(Mutex::new(None)),
        },
        thread,
    )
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
        wrap: fn(Box<vidcut_commands::PlayerStateAnswer>) -> vidcut_commands::WindowAnswer,
    },
    Job {
        id: JobId,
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
    gpu_decoding: &crate::system::GpuDecoding,
    caches: &vidcut_render::Caches,
) -> std::result::Result<bool, String> {
    let origin = fingerprint::media_origin(media);
    let variant = crate::thumbcache::thumbs_variant(media, look);
    if crate::thumbcache::has_thumbs(&origin, &variant) {
        return Ok(true);
    }
    if media.sequence.as_ref().is_some_and(|s| s.count == 0) {
        return Ok(false);
    }
    let lut = lut
        .map(vidcut_render::load_lut)
        .transpose()
        .map_err(|e| e.to_string())?;
    let input = vidcut_media::decode::Input::of_media(media);
    let decoder = gpu_decoding.own_decoder();
    let decoder = decoder.as_ref();
    let (count, (w, h)) = (crate::thumbcache::THUMBS, crate::thumbcache::THUMB_SIZE);
    let look = (
        media.color_space,
        vidcut_project::fingerprint::drawn_alpha(media),
        lut.as_ref(),
    );
    let (images, times) = match media.sequence.as_ref().map(|s| s.count) {
        Some(pictures) => vidcut_render::thumbs::filmstrip_pictures_cached(
            &input,
            pictures,
            count,
            w,
            h,
            decoder,
            look,
            caches.media(),
        ),
        None => vidcut_render::thumbs::filmstrip_cached(
            &input,
            count,
            w,
            h,
            decoder,
            look,
            caches.media(),
        ),
    }
    .map_err(|e| e.to_string())?;
    Ok(!images.is_empty() && crate::thumbcache::store_thumbs(&origin, &variant, &images, &times))
}
