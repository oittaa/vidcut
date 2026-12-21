use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use vidcut_bridge::JobId;
use vidcut_project::model::{MediaId, SheetId};

use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{Cache, Index, Key, Look, Setup};
use vidcut_project::model::{Project, RenderCache as Mode};
use vidcut_project::render_cache::Part;
use vidcut_settings::preferences::{Gpu, PlaybackFiles, Preferences, Proxies, RenderCachePrefs};

use crate::live::render_work::{
    self, Planned, RenderAction, RenderCacheWork, RenderPlanWork, RenderProgress, RenderWhole,
};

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
        let slow = |id: MediaId| render_work::slow_media(project, &self.proxies, &self.decodes, id);
        let setup = Setup {
            mode,
            prefs: &self.prefs,
            project,
            slow: &slow,
            upscaled: &vidcut_render::upscale_sizes::ai_size,
            lut_stamp: &vidcut_media::files::lut_stamp,
            font_present: &Path::is_file,
            look: &look,
        };
        f(&setup)
    }

    fn parts(&self, project: &Project, plan: &RenderPlan) -> Vec<Part> {
        let mut cache = self.lock();
        render_work::parts_of(
            &mut cache,
            project,
            plan,
            &self.prefs,
            &self.proxies,
            &self.decodes,
        )
    }

    pub(in crate::live) fn apply(&self, plan: &mut RenderPlan, project: &Project) {
        let of = (project, project.settings.render_cache);
        let used = self.with(of, |setup| self.lock().apply(plan, setup, &Path::is_file));
        for file in &used {
            vidcut_export::render_cache::touch_video(file);
        }
    }
}

struct Wanted {
    project: Project,
    edited: bool,
}

pub(super) struct Background {
    kept: Kept,
    files: PlaybackFiles,
    project_dir: Option<PathBuf>,
    gpu: Gpu,
    caches: vidcut_render::Caches,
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
    running: Option<JobId>,
    starting: Option<Box<RenderCacheWork>>,
    actions: Vec<RenderAction>,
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

impl Background {
    pub(super) fn new(prefs: &Preferences, caches: vidcut_render::Caches) -> Self {
        Self {
            kept: Kept {
                cache: Arc::default(),
                prefs: prefs.render_cache,
                proxies: prefs.proxies.clone(),
                decodes: Arc::default(),
            },
            files: prefs.playback_files.clone(),
            project_dir: None,
            gpu: prefs.gpu.clone(),
            caches,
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
            starting: None,
            actions: Vec::new(),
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
        self.running.is_some() || self.starting.is_some()
    }

    pub(super) fn mark(&mut self, project: &Project, stretch: (i64, i64)) -> bool {
        let Some((base, _)) = self.base.clone().filter(|_| !self.planning) else {
            return false;
        };
        self.indexed();
        let of = (project, project.settings.render_cache);
        let marked = (self.kept).with(of, |setup| {
            let mut cache = self.kept.lock();
            let marked = cache.mark(&base, setup, stretch);
            if marked {
                vidcut_export::render_cache::flush_drops(cache.index_mut());
            }
            marked
        });
        if marked {
            self.done = false;
        }
        marked
    }

    pub(super) fn stop(&mut self) -> Option<JobId> {
        self.starting = None;
        if let Some(id) = self.running.take() {
            self.actions.push(RenderAction::Cancel(id));
            return Some(id);
        }
        None
    }

    pub(super) fn stop_now(&mut self) -> Option<JobId> {
        self.starting = None;
        self.running.take()
    }

    pub(super) fn take_actions(&mut self) -> (Vec<RenderAction>, Option<Box<RenderCacheWork>>) {
        (std::mem::take(&mut self.actions), self.starting.take())
    }

    pub(super) fn set_running(&mut self, id: JobId) {
        self.running = Some(id);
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
        let work = RenderPlanWork {
            edits: self.edits,
            project,
            edited,
            upscale: self.upscale,
            held: self.base.clone(),
            cache: self.kept.lock().snapshot_for_plan(),
            prefs: self.kept.prefs,
            proxies: self.kept.proxies.clone(),
            decodes: self.kept.decodes.clone(),
        };
        self.planning = true;
        self.actions.push(RenderAction::StartPlan(Box::new(work)));
    }

    fn take(&mut self, whole: Option<RenderWhole>) -> bool {
        let (changed, parts) = match whole {
            Some(RenderWhole {
                changed: None,
                parts,
            }) => return self.show(parts),
            Some(RenderWhole { changed, parts }) => (changed, parts),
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
            vidcut_edit::editor::masks_made_only(&mut project, &vidcut_render::has_stored_mask);
            self.edits += 1;
            self.next = None;
            let base = render_work::planned(&project, sheet_id, self.upscale).ok();
            self.take(base.map(|base| RenderWhole {
                parts: self.kept.parts(&project, &base.0),
                changed: Some(base),
            }));
        }
        self.base.as_ref().map(|(base, _)| base.clone())
    }

    fn scan(&mut self) {
        self.index = Scan::Running;
        self.actions
            .push(RenderAction::StartIndex { dir: self.dir() });
    }

    pub(super) fn on_scanned(&mut self, index: Index) -> bool {
        if self.index == Scan::Done || index.folder() != Some(&self.dir()) {
            return false;
        }
        *self.kept.lock().index_mut() = index;
        self.index = Scan::Done;
        true
    }

    pub(super) fn on_planned(
        &mut self,
        edits: u64,
        whole: Option<RenderWhole>,
        cache: Cache,
    ) -> bool {
        self.kept.lock().merge_keys(cache);
        self.planning = false;
        if edits == self.edits {
            self.take(whole);
        }
        self.plan_next();
        false
    }

    pub(super) fn on_plan_failed(&mut self) {
        self.planning = false;
        self.plan_next();
    }

    pub(super) fn on_index_failed(&mut self) {
        if self.index == Scan::Running {
            self.index = Scan::None;
        }
    }

    pub(super) fn on_progress(&mut self, id: JobId, dir: &Path, step: RenderProgress) -> bool {
        if self.running != Some(id) {
            return false;
        }
        match step {
            RenderProgress::Deleted(gone) => {
                if self.dir() == dir {
                    let mut cache = self.kept.lock();
                    for file in &gone {
                        cache.index_mut().forget(file);
                    }
                }
                false
            }
            RenderProgress::Slow(decodes) => {
                let changed = *self.kept.decodes != decodes;
                self.kept.decodes = Arc::new(decodes);
                changed
            }
            RenderProgress::Written { path, keys } => {
                if self.dir() != dir {
                    return false;
                }
                self.kept.lock().index_mut().add(&path, &keys);
                true
            }
            RenderProgress::Problem { keys, error } => {
                self.kept.lock().block(&keys);
                self.error = Some(error);
                true
            }
        }
    }

    pub(super) fn on_ended(&mut self, id: JobId, done: bool, error: Option<String>) -> bool {
        if self.running == Some(id) {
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
        let waits = self.done || self.planning || self.rendering();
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

    fn work(&self, project: &Project, base: Arc<RenderPlan>, from: i64) -> RenderCacheWork {
        RenderCacheWork {
            cache: self.kept.lock().snapshot(),
            base,
            project: Arc::new(project.clone()),
            prefs: self.kept.prefs,
            proxies: self.kept.proxies.clone(),
            decodes: self.kept.decodes.clone(),
            gpu_decoding: crate::system::GpuDecoding::of(&self.gpu),
            gpu_acceleration: self.gpu.acceleration,
            caches: self.caches.clone(),
            look: self.kept.look(project),
            dir: self.dir(),
            from,
        }
    }

    fn start(&mut self, project: &Project, base: Arc<RenderPlan>, from: i64) {
        self.starting = Some(Box::new(self.work(project, base, from)));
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
            rendering: self.rendering(),
            size: [look.width, look.height],
            folder: self.dir(),
            parts,
            files: index.files().count(),
            frames: index.frames() as i64,
            bytes: vidcut_export::render_cache::bytes(index),
            error: self.error.clone(),
        }
    }

    fn indexed(&mut self) {
        if self.index != Scan::Done {
            crate::cache_store::ready();
            *self.kept.lock().index_mut() = vidcut_export::render_cache::scan(&self.dir());
            self.index = Scan::Done;
        }
    }

    fn read_index(&mut self) {
        if self.index != Scan::Done {
            crate::cache_store::ready();
            *self.kept.lock().index_mut() = vidcut_export::render_cache::read(&self.dir());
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
        vidcut_export::render_cache::clear(self.kept.lock().index_mut());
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
            false => vidcut_export::render_cache::drop_with(cache.index_mut(), &keys),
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
            false => vidcut_export::render_cache::keep_only(cache.index_mut(), &keys),
        }
    }
}

pub(super) type Span = (i64, i64, Option<Vec<MediaId>>);

pub(crate) fn render_all(
    (project, file): (&Project, &Path),
    prefs: &Preferences,
    upscale: bool,
    cancel: Arc<AtomicBool>,
    dry_run: bool,
) -> vidcut_base::Result<vidcut_commands::CacheStatusAnswer> {
    let caches = vidcut_render::Caches::default();
    let mut background = Background::new(prefs, caches.clone());
    background.open(file);
    if !dry_run {
        crate::render_caches::remember(file);
        background.indexed();
    }
    let sheet_id = &project.open_sheet();
    let end = project.end(sheet_id);
    if end > 0 && project.settings.render_cache != Mode::Off {
        let whole = render_work::planned(project, sheet_id, upscale)?;
        let base = whole.0.clone();
        let start = base.range.0;
        background.base = Some(whole);
        let gpu = crate::system::GpuDecoding::of(&prefs.gpu).own_decoder();
        let mut decodes = HashMap::new();
        render_work::find_slow(project, gpu.as_ref(), &caches, &mut decodes);
        background.kept.decodes = Arc::new(decodes);
        if !dry_run {
            let mut work = background.work(project, base, start);
            let run = render_work::run_cache(&mut work, &cancel, &mut |_| {});
            *background.kept.lock().index_mut() = work.cache.into_index();
            match run {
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

#[cfg(test)]
mod tests {
    use vidcut_bridge::JobId;
    use vidcut_plan::render::{RenderPlan, VideoPiece};
    use vidcut_project::time::Rational;
    use vidcut_settings::preferences::Preferences;

    use super::{Background, RenderProgress, RenderWhole, Scan};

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

    fn whole(plan: RenderPlan) -> Option<RenderWhole> {
        Some(RenderWhole {
            changed: Some((plan.into(), Default::default())),
            parts: Vec::new(),
        })
    }

    #[test]
    fn a_new_plan_ignores_the_render_of_the_old_one() {
        let mut bg = Background::new(&Preferences::default(), vidcut_render::Caches::default());
        bg.index = Scan::Done;
        bg.take(whole(plan(1)));
        let job = JobId::new(1);
        bg.running = Some(job);
        bg.take(whole(plan(2)));
        assert!(matches!(
            bg.take_actions().0.as_slice(),
            [super::RenderAction::Cancel(id)] if *id == job
        ));
        assert!(bg.running.is_none());
        bg.on_ended(job, true, None);
        assert!(!bg.done);
    }

    #[test]
    fn a_stopped_render_keeps_the_error() {
        let mut bg = Background::new(&Preferences::default(), vidcut_render::Caches::default());
        let job = JobId::new(1);
        bg.running = Some(job);
        let dir = bg.dir();
        assert!(bg.on_progress(
            job,
            &dir,
            RenderProgress::Problem {
                keys: Vec::new(),
                error: "the disk cache has no room".into(),
            },
        ));
        assert_eq!(bg.error.as_deref(), Some("the disk cache has no room"));
        bg.on_ended(job, false, None);
        assert_eq!(bg.error.as_deref(), Some("the disk cache has no room"));
        assert!(!bg.done);
    }

    #[test]
    fn a_failed_pass_is_not_finished() {
        let mut bg = Background::new(&Preferences::default(), vidcut_render::Caches::default());
        let job = JobId::new(1);
        bg.running = Some(job);
        bg.on_ended(job, false, Some("three writes failed".into()));
        assert_eq!(bg.error.as_deref(), Some("three writes failed"));
        assert!(!bg.done);
        assert!(bg.running.is_none());
    }

    #[test]
    fn a_finished_pass_clears_the_error() {
        let mut bg = Background::new(&Preferences::default(), vidcut_render::Caches::default());
        let job = JobId::new(1);
        bg.running = Some(job);
        bg.error = Some("three writes failed".into());
        bg.on_ended(job, true, None);
        assert!(bg.done);
        assert!(bg.error.is_none());
    }

    #[test]
    fn a_dry_run_does_not_delete_the_cache() {
        let root = tempfile::tempdir().unwrap();
        let mut prefs = Preferences::default();
        prefs.playback_files.render_cache = root.path().to_path_buf();
        let mut bg = Background::new(&prefs, vidcut_render::Caches::default());
        bg.open(std::path::Path::new("/projects/p.vidcut"));
        let file = root.path().join("0123456789abcdef0123456789abcdef.mkv");
        std::fs::write(&file, b"frame").unwrap();
        assert_eq!(bg.delete_all(true), 1);
        assert_eq!(std::fs::read(&file).unwrap(), b"frame");
    }

    #[test]
    fn stop_cancels_running_render_cache_job() {
        let mut bg = Background::new(&Preferences::default(), vidcut_render::Caches::default());
        let job = JobId::new(1);
        bg.running = Some(job);
        assert_eq!(bg.stop(), Some(job));
        assert!(bg.running.is_none());
    }
}
