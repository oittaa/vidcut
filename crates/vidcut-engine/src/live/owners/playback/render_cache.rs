use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use vidcut_project::model::{MediaId, SheetId};

use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{Cache, Index, Key, Look, Setup};
use vidcut_project::model::{Project, RenderCache as Mode};
use vidcut_project::render_cache::Part;
use vidcut_settings::preferences::{Gpu, PlaybackFiles, Preferences, Proxies, RenderCachePrefs};

use crate::live::Msg;

const SECONDS_EACH: i64 = 2;
const FAIL_STREAK: u32 = 3;

pub(crate) enum Event {
    Scanned(Index),
    Planned(u64, Option<Whole>),
    Slow {
        job: Arc<AtomicBool>,
        decodes: HashMap<PathBuf, bool>,
    },
    Written,
    Problem(String),
    Ended {
        job: Arc<AtomicBool>,
        done: bool,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Mark {
    pub(super) rev: Option<u64>,
    pub(super) at: i64,
    pub(super) playing: bool,
    pub(super) busy: bool,
}

#[derive(Clone)]
pub(in crate::live) struct Kept {
    cache: Arc<Mutex<Cache>>,
    prefs: RenderCachePrefs,
    proxies: Proxies,
    decodes: Arc<HashMap<PathBuf, bool>>,
}

impl Kept {
    fn lock(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn look(&self, project: &Project) -> Look {
        Look::of(
            project,
            (self.proxies.size, self.proxies.codec),
            self.prefs.codec,
        )
    }

    fn with<T>(&self, (project, mode): (&Project, Mode), f: impl FnOnce(&Setup) -> T) -> T {
        let look = self.look(project);
        let slow = |id: MediaId| slow_media(project, &self.proxies, &self.decodes, id);
        let setup = Setup {
            mode,
            prefs: &self.prefs,
            project,
            slow: &slow,
            upscaled: &vidcut_ai::upscale::sizes::ai_size,
            lut_stamp: &vidcut_media::files::lut_stamp,
            font_present: &Path::is_file,
            look: &look,
        };
        f(&setup)
    }

    fn parts(&self, project: &Project, plan: &RenderPlan) -> Vec<Part> {
        let of = (project, project.settings.render_cache);
        let mut at = plan.range.0;
        self.with(of, |setup| {
            let parts = plan.video.iter().filter_map(|piece| {
                let start = at;
                at += piece.frames();
                self.lock().part(piece, start, plan, setup)
            });
            parts.collect()
        })
    }

    pub(in crate::live) fn apply(&self, plan: &mut RenderPlan, project: &Project) {
        let of = (project, project.settings.render_cache);
        self.with(of, |setup| self.lock().apply(plan, setup, &Path::is_file));
    }
}

type Planned = (Arc<RenderPlan>, BTreeMap<PathBuf, String>);

fn planned(project: &Project, sheet_id: &SheetId, upscale: bool) -> vidcut_base::Result<Planned> {
    let mut plan = vidcut_plan::render::flatten_video(project, sheet_id, 0, project.end(sheet_id))?;
    plan.fonts = crate::present_fonts(project);
    let plan = crate::live::shown(plan, upscale);
    let luts = vidcut_media::files::lut_stamps(plan.lut_files());
    Ok((plan.into(), luts))
}

pub(crate) struct Whole {
    changed: Option<Planned>,
    parts: Vec<Part>,
}

struct Wanted {
    project: Project,
    edited: bool,
}

#[derive(Clone, Copy)]
pub(in crate::live) struct RenderSpawners {
    pub(in crate::live) plan: fn(Box<dyn FnOnce() + Send>) -> bool,
    pub(in crate::live) index: fn(Box<dyn FnOnce() + Send>) -> bool,
    pub(in crate::live) cache: fn(Box<dyn FnOnce() + Send>) -> bool,
}

impl RenderSpawners {
    fn none() -> Self {
        Self {
            plan: |_| false,
            index: |_| false,
            cache: |_| false,
        }
    }
}

pub(super) struct Background {
    tx: Sender<Msg>,
    spawners: RenderSpawners,
    kept: Kept,
    files: PlaybackFiles,
    project_dir: Option<PathBuf>,
    gpu: Gpu,
    index: Scan,
    upscale: bool,
    base: Option<Planned>,
    planning: bool,
    edits: u64,
    next: Option<Wanted>,
    mark: Option<Mark>,
    touched: u64,
    seen: u64,
    quiet: Instant,
    running: Option<Arc<AtomicBool>>,
    done: bool,
    error: Option<String>,
    line: Arc<Vec<Part>>,
}

#[derive(PartialEq)]
enum Scan {
    None,
    Running,
    Done,
}

fn slow_media(
    project: &Project,
    proxies: &Proxies,
    decodes: &HashMap<PathBuf, bool>,
    id: MediaId,
) -> bool {
    project.media(id).is_some_and(|m| {
        decodes.get(&m.path).copied().unwrap_or(false)
            || (proxies.wants(m) && !(project.settings.use_proxies && m.fresh_proxy().is_some()))
    })
}

fn find_slow(
    project: &Project,
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    decodes: &mut HashMap<PathBuf, bool>,
) -> bool {
    let held = decodes.len();
    let paths: HashSet<&Path> = project.media.iter().map(|m| m.path.as_path()).collect();
    decodes.retain(|path, _| paths.contains(path.as_path()));
    let mut found = decodes.len() != held;
    for m in &project.media {
        let Some(v) = m.info.video.as_ref().filter(|v| !v.still) else {
            continue;
        };
        if !decodes.contains_key(&m.path) {
            let slow = vidcut_play::render_cache::slow(gpu, &m.path, &v.codec);
            decodes.insert(m.path.clone(), slow);
            found = true;
        }
    }
    found
}

impl Background {
    pub(super) fn new(tx: Sender<Msg>, prefs: &Preferences, spawners: RenderSpawners) -> Self {
        Self {
            tx,
            spawners,
            kept: Kept {
                cache: Arc::default(),
                prefs: prefs.render_cache,
                proxies: prefs.proxies.clone(),
                decodes: Arc::default(),
            },
            files: prefs.playback_files.clone(),
            project_dir: None,
            gpu: prefs.gpu.clone(),
            index: Scan::None,
            upscale: prefs.viewer.upscale,
            base: None,
            planning: false,
            edits: 0,
            next: None,
            mark: None,
            touched: 0,
            seen: 0,
            quiet: Instant::now(),
            running: None,
            done: false,
            error: None,
            line: Arc::default(),
        }
    }

    pub(super) fn files(&self) -> &PlaybackFiles {
        &self.files
    }

    fn dir(&self) -> PathBuf {
        vidcut_storage::cache::render_cache_dir(&self.files, self.project_dir.as_deref())
    }

    pub(super) fn open(&mut self, project_file: &Path) {
        self.edits += 1;
        self.next = None;
        self.take(None);
        let dir = project_file.parent().map(Path::to_path_buf);
        if self.project_dir != dir {
            self.project_dir = dir;
            self.moved();
        }
    }

    fn moved(&mut self) {
        self.index = Scan::None;
        self.done = false;
        self.error = None;
        *self.kept.lock().index_mut() = Index::default();
    }

    pub(super) fn follow(&mut self, prefs: &Preferences) -> bool {
        let gpu = self.gpu != prefs.gpu;
        let folder = self.files != prefs.playback_files;
        let changed = gpu
            || folder
            || self.kept.prefs != prefs.render_cache
            || self.kept.proxies != prefs.proxies;
        if changed {
            self.stop();
            self.kept.prefs = prefs.render_cache;
            self.kept.proxies = prefs.proxies.clone();
            self.done = false;
            self.kept.lock().unblock();
            self.error = None;
        }
        if folder {
            let before = self.dir();
            self.files = prefs.playback_files.clone();
            if self.dir() != before {
                self.moved();
            }
        }
        if gpu {
            self.gpu = prefs.gpu.clone();
            self.kept.decodes = Arc::default();
        }
        changed
    }

    pub(super) fn touch(&mut self) {
        self.touched += 1;
    }

    pub(super) fn rendering(&self) -> bool {
        self.running.is_some()
    }

    pub(super) fn mark(&mut self, project: &Project, stretch: (i64, i64)) -> bool {
        let Some((base, _)) = self.base.clone().filter(|_| !self.planning) else {
            return false;
        };
        self.indexed();
        let of = (project, project.settings.render_cache);
        let marked = (self.kept).with(of, |setup| self.kept.lock().mark(&base, setup, stretch));
        if marked {
            self.done = false;
        }
        marked
    }

    pub(super) fn stop(&mut self) {
        if let Some(cancel) = self.running.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn line(&self) -> Arc<Vec<Part>> {
        self.line.clone()
    }

    fn show(&mut self, parts: Vec<Part>) -> bool {
        let changed = *self.line != parts;
        if changed {
            self.line = Arc::new(parts);
        }
        changed
    }

    pub(super) fn plan(&mut self, project: &Project, sheet_id: &SheetId, upscale: bool) -> bool {
        self.upscale = upscale;
        self.edits += 1;
        if project.settings.render_cache == Mode::Off || project.end(sheet_id) == 0 {
            self.next = None;
            return self.take(None);
        }
        self.want(project, true);
        false
    }

    pub(super) fn recount(&mut self, project: &Project) {
        if self.planning || self.base.is_some() {
            self.want(project, false);
        }
    }

    fn want(&mut self, project: &Project, edited: bool) {
        let edited = edited || self.next.as_ref().is_some_and(|w| w.edited);
        self.next = Some(Wanted {
            project: project.clone(),
            edited,
        });
        self.plan_next();
    }

    pub(super) fn kept(&mut self, project: &Project) -> Option<Kept> {
        if project.settings.render_cache == Mode::Off {
            return None;
        }
        if self.index == Scan::None {
            self.scan();
        }
        (self.index == Scan::Done).then(|| self.kept.clone())
    }

    fn plan_next(&mut self) {
        if self.planning {
            return;
        }
        let Some(Wanted { project, edited }) = self.next.take() else {
            return;
        };
        let (tx, kept, held) = (self.tx.clone(), self.kept.clone(), self.base.clone());
        let (edits, upscale) = (self.edits, self.upscale);
        let job = move || {
            let same = held.clone().filter(|_| !edited);
            let base = same
                .map_or_else(|| planned(&project, &project.open_sheet(), upscale), Ok)
                .ok();
            let whole = base.map(|base| Whole {
                parts: kept.parts(&project, &base.0),
                changed: (held.as_ref() != Some(&base)).then_some(base),
            });
            let _ = tx.send(Msg::RenderCache(Event::Planned(edits, whole)));
        };
        self.planning = (self.spawners.plan)(Box::new(job));
    }

    fn take(&mut self, whole: Option<Whole>) -> bool {
        let (changed, parts) = match whole {
            Some(Whole {
                changed: None,
                parts,
            }) => return self.show(parts),
            Some(Whole { changed, parts }) => (changed, parts),
            None => (None, Vec::new()),
        };
        self.base = changed;
        self.done = false;
        self.stop();
        self.kept.lock().unblock();
        self.error = None;
        self.show(parts)
    }

    fn whole(&mut self, project: &Project, sheet_id: &SheetId) -> Option<Arc<RenderPlan>> {
        if self.planning || self.base.is_none() {
            let mut project = project.clone();
            vidcut_edit::editor::masks_made_only(&mut project);
            self.edits += 1;
            self.next = None;
            let base = planned(&project, sheet_id, self.upscale).ok();
            self.take(base.map(|base| Whole {
                parts: self.kept.parts(&project, &base.0),
                changed: Some(base),
            }));
        }
        self.base.as_ref().map(|(base, _)| base.clone())
    }

    fn scan(&mut self) {
        self.index = Scan::Running;
        let tx = self.tx.clone();
        let dir = self.dir();
        let _ = (self.spawners.index)(Box::new(move || {
            crate::cache_store::ready();
            let index = Index::scan(&dir);
            let _ = tx.send(Msg::RenderCache(Event::Scanned(index)));
        }));
    }

    pub(super) fn event(&mut self, e: Event) -> bool {
        match e {
            Event::Scanned(index) => {
                if self.index == Scan::Done || index.folder() != Some(&self.dir()) {
                    return false;
                }
                *self.kept.lock().index_mut() = index;
                self.index = Scan::Done;
                true
            }
            Event::Planned(edits, whole) => {
                self.planning = false;
                if edits == self.edits {
                    self.take(whole);
                }
                self.plan_next();
                false
            }
            Event::Slow { job, decodes } => {
                if !self.running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &job)) {
                    return false;
                }
                let changed = *self.kept.decodes != decodes;
                self.kept.decodes = Arc::new(decodes);
                changed
            }
            Event::Written => true,
            Event::Problem(error) => {
                self.error = Some(error);
                true
            }
            Event::Ended { job, done, error } => {
                if self.running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &job)) {
                    self.running = None;
                    match error {
                        Some(error) => {
                            self.error = Some(error);
                            self.quiet = Instant::now();
                        }
                        None if done => self.error = None,
                        None => {}
                    }
                    self.done |= done;
                }
                false
            }
        }
    }

    pub(super) fn tick(
        &mut self,
        now: Instant,
        mark: Mark,
        project: Option<&Project>,
    ) -> Option<Instant> {
        let active = mark.playing || mark.busy;
        if self.mark.as_ref() != Some(&mark) || self.seen != self.touched || active {
            self.mark = Some(mark.clone());
            self.seen = self.touched;
            self.quiet = now;
            self.stop();
        }
        let project = project?;
        let off = project.settings.render_cache == Mode::Off || !self.kept.prefs.background;
        let waits = self.done || self.planning || self.running.is_some();
        if off || active || waits || self.index != Scan::Done {
            return None;
        }
        let (base, _) = self.base.clone()?;
        let due = self.quiet + Duration::from_secs(u64::from(self.kept.prefs.after_secs));
        if now < due {
            return Some(due);
        }
        self.start(project, base, mark.at);
        None
    }

    fn work(&self, project: &Project, base: Arc<RenderPlan>, from: i64) -> Render {
        Render {
            cache: self.kept.cache.clone(),
            base,
            project: Arc::new(project.clone()),
            prefs: self.kept.prefs,
            proxies: self.kept.proxies.clone(),
            decodes: self.kept.decodes.clone(),
            look: self.kept.look(project),
            dir: self.dir(),
            from,
            cancel: Arc::new(AtomicBool::new(false)),
            tx: Some(self.tx.clone()),
        }
    }

    fn start(&mut self, project: &Project, base: Arc<RenderPlan>, from: i64) {
        let work = self.work(project, base, from);
        let cancel = work.cancel.clone();
        if (self.spawners.cache)(Box::new(move || work.run())) {
            self.running = Some(cancel);
        }
    }

    pub(super) fn render_now(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        from: i64,
    ) -> vidcut_commands::CacheStatusAnswer {
        self.stopped();
        if project.settings.render_cache != Mode::Off
            && let Some(base) = self.whole(project, sheet_id)
        {
            self.start(project, base, from);
        }
        self.status(project, sheet_id, false)
    }

    pub(super) fn status(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> vidcut_commands::CacheStatusAnswer {
        match dry_run {
            true => self.read_index(),
            false => self.indexed(),
        }
        let mode = project.settings.render_cache;
        let look = self.kept.look(project);
        let base = match mode {
            Mode::Off => None,
            _ => self.whole(project, sheet_id),
        };
        let parts = base.map_or_else(Vec::new, |base| self.kept.parts(project, &base));
        let parts = parts
            .into_iter()
            .map(|p| vidcut_commands::CachePartOwned {
                start: p.start,
                frames: p.frames,
                cached: p.cached_frames(),
                cached_ranges: p.cached,
                reasons: vidcut_bridge::reason_names(&p.reasons),
            })
            .collect();
        let cache = self.kept.lock();
        let index = cache.index();
        vidcut_commands::CacheStatusAnswer {
            mode,
            background: self.kept.prefs.background,
            after_secs: self.kept.prefs.after_secs,
            rendering: self.running.is_some(),
            size: [look.width, look.height],
            folder: self.dir(),
            parts,
            files: index.files().count(),
            frames: index.frames() as i64,
            bytes: index.bytes(),
            error: self.error.clone(),
        }
    }

    fn indexed(&mut self) {
        if self.index != Scan::Done {
            crate::cache_store::ready();
            *self.kept.lock().index_mut() = Index::scan(&self.dir());
            self.index = Scan::Done;
        }
    }

    fn read_index(&mut self) {
        if self.index != Scan::Done {
            crate::cache_store::ready();
            *self.kept.lock().index_mut() = Index::read(&self.dir());
        }
    }

    fn stopped(&mut self) {
        self.stop();
        self.done = false;
        self.kept.lock().unblock();
        self.error = None;
        self.indexed();
    }

    pub(super) fn folder(&self) -> PathBuf {
        self.dir()
    }

    pub(super) fn delete_all(&mut self, dry_run: bool) -> usize {
        let dir = self.dir();
        if dry_run {
            return crate::render_caches::videos(&dir);
        }
        self.stopped();
        let before = crate::render_caches::videos(&dir);
        self.kept.lock().index_mut().clear();
        crate::render_caches::empty(&dir);
        before.saturating_sub(crate::render_caches::videos(&dir))
    }

    fn keys_of(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        spans: Option<&[Span]>,
        dry_run: bool,
    ) -> Option<HashSet<Key>> {
        if dry_run {
            self.read_index();
        } else {
            self.stopped();
        }
        let base = self.whole(project, sheet_id)?;
        let all = [(base.range.0, base.range.1, None)];
        let spans = spans.unwrap_or(&all);
        let of = (project, Mode::Smart);
        Some((self.kept).with(of, |setup| {
            keys_in(&mut self.kept.lock(), &base, setup, spans)
        }))
    }

    pub(super) fn delete_frames(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        ranges: &[Span],
        dry_run: bool,
    ) -> usize {
        let Some(keys) = self.keys_of(project, sheet_id, Some(ranges), dry_run) else {
            return 0;
        };
        let mut cache = self.kept.lock();
        match dry_run {
            true => cache.index().holding(&keys),
            false => cache.index_mut().drop_with(&keys),
        }
    }

    pub(super) fn delete_unused(
        &mut self,
        project: &Project,
        sheet_id: &SheetId,
        dry_run: bool,
    ) -> usize {
        let Some(keys) = self.keys_of(project, sheet_id, None, dry_run) else {
            return 0;
        };
        let mut cache = self.kept.lock();
        match dry_run {
            true => cache.index().sparing(&keys),
            false => cache.index_mut().keep_only(&keys),
        }
    }
}

pub(super) type Span = (i64, i64, Option<Vec<MediaId>>);

pub(crate) fn render_all(
    (project, file): (&Project, &Path),
    show_upscale: bool,
    cancel: Arc<AtomicBool>,
    dry_run: bool,
) -> vidcut_base::Result<vidcut_commands::CacheStatusAnswer> {
    let prefs = crate::preferences::load().unwrap_or_default();
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut background = Background::new(tx, &prefs, RenderSpawners::none());
    background.open(file);
    if !dry_run {
        crate::render_caches::remember(file);
        background.indexed();
    }
    let sheet_id = &project.open_sheet();
    let end = project.end(sheet_id);
    if end > 0 && project.settings.render_cache != Mode::Off {
        let whole = planned(project, sheet_id, show_upscale)?;
        let base = whole.0.clone();
        let start = base.range.0;
        background.base = Some(whole);
        let gpu = crate::preferences::gpu_decoding().own_decoder();
        let mut decodes = HashMap::new();
        find_slow(project, gpu.as_ref(), &mut decodes);
        background.kept.decodes = Arc::new(decodes);
        if !dry_run {
            let mut work = background.work(project, base, start);
            work.cancel = cancel;
            work.tx = None;
            match work.render() {
                Ok(true) => {}
                Ok(false) => return Err(crate::live::cancelled()),
                Err(e) => {
                    return Err(vidcut_base::Error::new(vidcut_base::ErrorCode::Media, e));
                }
            }
        }
    }
    Ok(background.status(project, sheet_id, dry_run))
}

fn keys_in(cache: &mut Cache, base: &RenderPlan, setup: &Setup, spans: &[Span]) -> HashSet<Key> {
    let mut out = HashSet::new();
    let mut t = base.range.0;
    for piece in &base.video {
        let n = piece.frames();
        for (a, b, media) in spans.iter().filter(|(a, b, _)| *a < t + n && *b > t) {
            for keys in cache.names(piece, setup, base, media.as_deref()) {
                for (k, key) in keys.iter().enumerate() {
                    if (*a..*b).contains(&(t + k as i64)) {
                        out.insert(*key);
                    }
                }
            }
        }
        t += n;
    }
    out
}

struct Render {
    cache: Arc<Mutex<Cache>>,
    base: Arc<RenderPlan>,
    project: Arc<Project>,
    prefs: RenderCachePrefs,
    proxies: Proxies,
    decodes: Arc<HashMap<PathBuf, bool>>,
    look: Look,
    dir: PathBuf,
    from: i64,
    cancel: Arc<AtomicBool>,
    tx: Option<Sender<Msg>>,
}

impl Render {
    fn send(&self, e: Event) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::RenderCache(e));
        }
    }

    fn lock(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(self) {
        let ended = self.render();
        let (done, error) = match ended {
            Ok(done) => (done, None),
            Err(e) => (false, Some(e)),
        };
        self.send(Event::Ended {
            job: self.cancel.clone(),
            done,
            error,
        });
    }

    fn drop_deleted(&self) {
        let held: Vec<Arc<Path>> = self
            .lock()
            .index()
            .files()
            .map(|(file, _)| file.clone())
            .collect();
        let gone: Vec<Arc<Path>> = held.into_iter().filter(|f| !f.is_file()).collect();
        let mut cache = self.lock();
        for file in &gone {
            cache.index_mut().remove(file);
        }
    }

    fn render(&self) -> Result<bool, String> {
        self.drop_deleted();
        let gpu = crate::preferences::gpu_decoding().own_decoder();
        let mut decodes = (*self.decodes).clone();
        if find_slow(&self.project, gpu.as_ref(), &mut decodes) {
            self.send(Event::Slow {
                job: self.cancel.clone(),
                decodes: decodes.clone(),
            });
        }
        let prefs = crate::preferences::load().unwrap_or_default();
        let proxies = self
            .project
            .settings
            .use_proxies
            .then_some(self.proxies.codec);
        let encoders = crate::env::cache_encoders(
            &[(self.prefs.codec, proxies)],
            prefs.gpu.acceleration,
            prefs.gpu.acceleration && prefs.gpu.decoding,
        )
        .concat();
        let project = &*self.project;
        let slow = |id: MediaId| slow_media(project, &self.proxies, &decodes, id);
        let setup = Setup {
            mode: project.settings.render_cache,
            prefs: &self.prefs,
            project,
            slow: &slow,
            upscaled: &vidcut_ai::upscale::sizes::ai_size,
            lut_stamp: &vidcut_media::files::lut_stamp,
            font_present: &Path::is_file,
            look: &self.look,
        };
        let most = (self.base.fps.as_f64() * SECONDS_EACH as f64)
            .round()
            .max(1.0) as i64;
        let mut shown = (*self.base).clone();
        self.lock().apply_clips(&mut shown, &setup, &Path::is_file);
        let kept = vidcut_play::player::Kept::of(&self.base, &shown);
        let mut from = kept.played_from(self.from);
        let mut failed: Option<String> = None;
        let mut streak = 0u32;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let next = self.lock().next(&self.base, &setup, from, most);
            let Some(job) = next else {
                return match failed {
                    Some(e) => Err(e),
                    None => Ok(true),
                };
            };
            full(&self.dir)?;
            let written = vidcut_play::render_cache::write(
                (&job.plan, job.start, job.layer, job.alpha),
                &job.keys,
                &encoders,
                (gpu.as_ref(), Some(&kept)),
                &self.dir,
                &self.cancel,
            );
            match written {
                Ok(w) => {
                    streak = 0;
                    self.lock().index_mut().add(&w.path, &job.keys);
                    self.send(Event::Written);
                    from = match job.layer {
                        Some(_) => job.start,
                        None => job.start + job.keys.len() as i64,
                    };
                }
                Err(_) if self.cancel.load(Ordering::Relaxed) => return Ok(false),
                Err(e) => {
                    let message = e.to_string();
                    self.lock().block(&job.keys);
                    self.send(Event::Problem(message.clone()));
                    streak += 1;
                    if streak >= FAIL_STREAK {
                        return Err(message);
                    }
                    failed = Some(message);
                }
            }
        }
    }
}

fn full(dir: &Path) -> Result<(), String> {
    let keep = vidcut_storage::cache::KEEP_FREE_PERCENT;
    if vidcut_storage::cache::is_in_cache(dir) {
        return Ok(());
    }
    match vidcut_storage::cache::Disk::of(dir) {
        Some(d) if d.free < d.size / 100 * keep => Err(format!(
            "{}: the disk has less than {keep}% free; free some space, or set \
             playback_files.render_cache to another disk",
            dir.display()
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};

    use vidcut_plan::render::{RenderPlan, VideoPiece};
    use vidcut_project::time::Rational;
    use vidcut_settings::preferences::Preferences;

    use super::{Background, Event, RenderSpawners, Scan, Whole};

    fn test_spawners() -> RenderSpawners {
        RenderSpawners {
            plan: |_| false,
            index: |_| false,
            cache: |_| false,
        }
    }

    fn plan(frames: i64) -> RenderPlan {
        RenderPlan {
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            fps: Rational::new(25, 1).unwrap(),
            width: 16,
            height: 16,
            sample_rate: 48_000,
            channels: 2,
            frames,
            video: vec![VideoPiece::black(frames)],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, frames),
            lead: 0,
            name: "plan".into(),
            colors: vidcut_project::model::TimelineSpace::Sdr,
            output_colors: None,
            resize_filter: Default::default(),
        }
    }

    fn whole(plan: RenderPlan) -> Option<Whole> {
        Some(Whole {
            changed: Some((plan.into(), Default::default())),
            parts: Vec::new(),
        })
    }

    #[test]
    fn a_new_plan_ignores_the_render_of_the_old_one() {
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &Preferences::default(), test_spawners());
        bg.index = Scan::Done;
        bg.take(whole(plan(1)));
        let job = Arc::new(AtomicBool::new(false));
        bg.running = Some(job.clone());
        bg.take(whole(plan(2)));
        assert!(job.load(Ordering::Relaxed));
        assert!(bg.running.is_none());
        bg.event(Event::Ended {
            job,
            done: true,
            error: None,
        });
        assert!(!bg.done);
    }

    #[test]
    fn a_stopped_render_keeps_the_error() {
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &Preferences::default(), test_spawners());
        let job = Arc::new(AtomicBool::new(false));
        bg.running = Some(job.clone());
        assert!(bg.event(Event::Problem("the disk cache has no room".into())));
        assert_eq!(bg.error.as_deref(), Some("the disk cache has no room"));
        bg.event(Event::Ended {
            job,
            done: false,
            error: None,
        });
        assert_eq!(bg.error.as_deref(), Some("the disk cache has no room"));
        assert!(!bg.done);
    }

    #[test]
    fn a_failed_pass_is_not_finished() {
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &Preferences::default(), test_spawners());
        let job = Arc::new(AtomicBool::new(false));
        bg.running = Some(job.clone());
        bg.event(Event::Ended {
            job,
            done: false,
            error: Some("three writes failed".into()),
        });
        assert_eq!(bg.error.as_deref(), Some("three writes failed"));
        assert!(!bg.done);
        assert!(bg.running.is_none());
    }

    #[test]
    fn a_finished_pass_clears_the_error() {
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &Preferences::default(), test_spawners());
        let job = Arc::new(AtomicBool::new(false));
        bg.running = Some(job.clone());
        bg.error = Some("three writes failed".into());
        bg.event(Event::Ended {
            job,
            done: true,
            error: None,
        });
        assert!(bg.done);
        assert!(bg.error.is_none());
    }

    #[test]
    fn a_dry_run_does_not_delete_the_cache() {
        let root = tempfile::tempdir().unwrap();
        let mut prefs = Preferences::default();
        prefs.playback_files.render_cache = root.path().to_path_buf();
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &prefs, test_spawners());
        bg.open(std::path::Path::new("/projects/p.vidcut"));
        let file = root.path().join("0123456789abcdef0123456789abcdef.mkv");
        std::fs::write(&file, b"frame").unwrap();
        assert_eq!(bg.delete_all(true), 1);
        assert_eq!(std::fs::read(&file).unwrap(), b"frame");
    }

    #[test]
    fn stop_cancels_running_render_cache_job() {
        let (tx, _rx) = mpsc::channel();
        let mut bg = Background::new(tx, &Preferences::default(), test_spawners());
        let job = Arc::new(AtomicBool::new(false));
        bg.running = Some(job.clone());
        bg.stop();
        assert!(job.load(Ordering::Relaxed));
        assert!(bg.running.is_none());
    }
}
