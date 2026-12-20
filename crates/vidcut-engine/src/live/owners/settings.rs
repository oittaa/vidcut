use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use vidcut_base::Result;
use vidcut_bridge::{PlayerId, Timer1Origin};
use vidcut_commands::{Response, TimecodeDisplay};
use vidcut_project::luts::LutList;
use vidcut_settings::preferences::{
    Guides, IndexColumnLayout, Preferences, Scopes, ShuttleAudio, SwitchingClips,
};
use vidcut_settings::shortcuts::Bindings;
use vidcut_settings::themes::{ColorsFrom, Theme};
use vidcut_storage::cache::Policy;
use vidcut_storage::settings::watch::Watcher;
use vidcut_system::threads::Work;

use crate::live::Msg;
use crate::preferences::GpuDecoding;

const OMARCHY_SETTLES: Duration = Duration::from_millis(150);

type LayoutTask = Box<dyn FnOnce() -> Result<Response> + Send>;

pub(in crate::live) struct ThemeChange {
    pub(in crate::live) changed: bool,
    pub(in crate::live) notice: Option<String>,
}

pub(in crate::live) struct PrefsReloaded {
    pub(in crate::live) changed: bool,
    pub(in crate::live) thumbs_toggled: bool,
    pub(in crate::live) upscale_changed: bool,
    pub(in crate::live) post_roll_changed: bool,
    pub(in crate::live) theme_notice: Option<String>,
    pub(in crate::live) prefs: Preferences,
    pub(in crate::live) gpu_decoding: GpuDecoding,
    pub(in crate::live) audio_device: Option<String>,
    pub(in crate::live) cache_policy: Policy,
}

pub(in crate::live) struct SettingsSnapshot {
    pub(in crate::live) fillers: Arc<BTreeMap<String, Vec<String>>>,
    pub(in crate::live) shuttle_audio: ShuttleAudio,
    pub(in crate::live) shuttle_ramp: bool,
    pub(in crate::live) shuttle_step: f64,
    pub(in crate::live) loudness_absolute: bool,
    pub(in crate::live) stats: bool,
    pub(in crate::live) timecode_display: TimecodeDisplay,
    pub(in crate::live) timer1_origin: Timer1Origin,
    pub(in crate::live) guides: Guides,
    pub(in crate::live) scopes: Scopes,
    pub(in crate::live) favorite_effects: Arc<Vec<String>>,
    pub(in crate::live) lut_folders: Arc<Vec<PathBuf>>,
    pub(in crate::live) luts: Arc<LutList>,
    pub(in crate::live) luts_read: u64,
    pub(in crate::live) show_upscale: bool,
    pub(in crate::live) decompose_on_edit: bool,
    pub(in crate::live) create_tracks_on_edit: bool,
    pub(in crate::live) automation_glide_ms: u32,
    pub(in crate::live) fast_nudge_frames: u32,
    pub(in crate::live) pre_roll_secs: f64,
    pub(in crate::live) post_roll_secs: f64,
    pub(in crate::live) show_playhead_shadow: bool,
    pub(in crate::live) pre_playhead_shadow_frames: u32,
    pub(in crate::live) post_playhead_shadow_frames: u32,
    pub(in crate::live) trim_editor_single_viewer: bool,
    pub(in crate::live) prioritize_in_out_paste: bool,
    pub(in crate::live) switching_clips: SwitchingClips,
    pub(in crate::live) show_thumbnails: bool,
    pub(in crate::live) disable_thumbnail_refresh: bool,
    pub(in crate::live) bindings: Arc<Bindings>,
    pub(in crate::live) index_layout: Option<String>,
    pub(in crate::live) index_layouts: Arc<BTreeMap<String, IndexColumnLayout>>,
    pub(in crate::live) theme: Arc<Theme>,
    pub(in crate::live) layout_locked: bool,
    pub(in crate::live) active_layout: String,
    pub(in crate::live) layout_prefs_rev: u64,
}

pub(in crate::live) struct SettingsOwner {
    _preferences: Option<Watcher>,
    _themes: Option<Watcher>,
    omarchy: Option<Watcher>,
    omarchy_due: Option<Instant>,
    theme: Arc<Theme>,
    theme_error: Option<String>,
    bindings: Arc<Bindings>,
    layout_locked: bool,
    active_layout: String,
    layout_prefs_rev: u64,
    layout_work: Option<Sender<Box<dyn FnOnce() + Send>>>,
    index_layout: Option<String>,
    index_layouts: Arc<BTreeMap<String, IndexColumnLayout>>,
    lut_folders: Arc<Vec<PathBuf>>,
    luts: Arc<LutList>,
    luts_read: u64,
    fillers: Arc<BTreeMap<String, Vec<String>>>,
    thumbs_on: bool,
    shuttle_audio: ShuttleAudio,
    shuttle_ramp: bool,
    shuttle_step: f64,
    guides: Guides,
    scopes: Scopes,
    show_upscale: bool,
    favorite_effects: Arc<Vec<String>>,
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
    switching_clips: SwitchingClips,
    show_thumbnails: bool,
    disable_thumbnail_refresh: bool,
    loudness_absolute: bool,
    stats: bool,
    timecode_display: TimecodeDisplay,
    timer1_origin: Timer1Origin,
}

impl SettingsOwner {
    pub(in crate::live) fn new(prefs: &Preferences, tx: &Sender<Msg>) -> (Self, Option<String>) {
        let (theme, theme_error) = chosen_theme(&prefs.appearance.theme);
        let preferences = vidcut_storage::settings::preferences_path();
        let themes = vidcut_storage::settings::themes::dir();
        vidcut_storage::settings::ensure_watch_dirs();
        let look_changed = tx.clone();
        crate::look::watch(Arc::new(move || {
            let _ = look_changed.send(Msg::PreferencesChanged);
        }));
        let mut owner = Self {
            _preferences: watch(&preferences, tx.clone(), || Msg::PreferencesChanged),
            _themes: watch_dir(&themes, tx.clone(), || Msg::PreferencesChanged),
            omarchy: None,
            omarchy_due: None,
            theme: Arc::new(theme),
            theme_error: theme_error.clone(),
            bindings: Arc::new(crate::preferences::bindings()),
            layout_locked: prefs.appearance.layout_locked,
            active_layout: prefs.appearance.active_layout.clone(),
            layout_prefs_rev: 0,
            layout_work: None,
            index_layout: prefs.index_layout.clone(),
            index_layouts: Arc::new(prefs.index_layouts.clone()),
            lut_folders: Arc::new(prefs.luts.folders.clone()),
            luts: Arc::default(),
            luts_read: 0,
            fillers: Arc::new(prefs.transcripts.fillers.clone()),
            thumbs_on: prefs.thumbnails.disk_cache,
            shuttle_audio: prefs.player.shuttle_audio,
            shuttle_ramp: prefs.player.shuttle_ramp,
            shuttle_step: prefs.player.shuttle_step,
            guides: prefs.viewer.guides,
            scopes: prefs.viewer.scopes,
            show_upscale: prefs.viewer.upscale,
            favorite_effects: Arc::new(prefs.favorite_effects.clone()),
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
            loudness_absolute: false,
            stats: false,
            timecode_display: TimecodeDisplay::Auto,
            timer1_origin: Timer1Origin::default(),
        };
        owner.watch_omarchy(&prefs.appearance.theme, tx);
        (owner, theme_error)
    }

    pub(in crate::live) fn headless() -> Self {
        let prefs = Preferences::default();
        Self {
            _preferences: None,
            _themes: None,
            omarchy: None,
            omarchy_due: None,
            theme: Arc::new(vidcut_settings::themes::default_theme().clone()),
            theme_error: None,
            bindings: Arc::new(Bindings::default()),
            layout_locked: prefs.appearance.layout_locked,
            active_layout: prefs.appearance.active_layout,
            layout_prefs_rev: 0,
            layout_work: None,
            index_layout: prefs.index_layout,
            index_layouts: Arc::new(prefs.index_layouts),
            lut_folders: Arc::new(prefs.luts.folders),
            luts: Arc::default(),
            luts_read: 0,
            fillers: Arc::new(prefs.transcripts.fillers),
            thumbs_on: prefs.thumbnails.disk_cache,
            shuttle_audio: prefs.player.shuttle_audio,
            shuttle_ramp: prefs.player.shuttle_ramp,
            shuttle_step: prefs.player.shuttle_step,
            guides: prefs.viewer.guides,
            scopes: prefs.viewer.scopes,
            show_upscale: prefs.viewer.upscale,
            favorite_effects: Arc::new(prefs.favorite_effects),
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
            loudness_absolute: false,
            stats: false,
            timecode_display: TimecodeDisplay::Auto,
            timer1_origin: Timer1Origin::default(),
        }
    }

    pub(in crate::live) fn reload_preferences(&mut self, tx: &Sender<Msg>) -> PrefsReloaded {
        let cache_policy = crate::preferences::cache_policy();
        let (prefs, own_layout) =
            crate::preferences::load_with_own_layout_check().unwrap_or_default();
        let gpu_decoding = crate::preferences::gpu_decoding();
        let audio_device =
            (!prefs.player.audio_device.is_empty()).then(|| prefs.player.audio_device.clone());
        let mut changed = false;
        let mut upscale_changed = false;
        let mut post_roll_changed = false;
        let mut thumbs_toggled = false;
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
            upscale_changed = true;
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
            post_roll_changed = true;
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
            thumbs_toggled = true;
            changed = true;
        }
        let theme = self.follow_theme(&prefs.appearance.theme, tx);
        changed |= theme.changed;
        PrefsReloaded {
            changed,
            thumbs_toggled,
            upscale_changed,
            post_roll_changed,
            theme_notice: theme.notice,
            prefs,
            gpu_decoding,
            audio_device,
            cache_policy,
        }
    }

    pub(in crate::live) fn follow_theme(&mut self, name: &str, tx: &Sender<Msg>) -> ThemeChange {
        let (theme, error) = chosen_theme(name);
        let mut changed = false;
        if *self.theme != theme {
            self.theme = Arc::new(theme);
            changed = true;
        }
        let mut notice = None;
        if error != self.theme_error {
            self.theme_error = error.clone();
            notice = error;
        }
        self.watch_omarchy(name, tx);
        ThemeChange { changed, notice }
    }

    fn watch_omarchy(&mut self, name: &str, tx: &Sender<Msg>) {
        let wanted = vidcut_storage::settings::themes::colors_from(name, &crate::look::current());
        if wanted != Some(ColorsFrom::Omarchy) {
            self.omarchy = None;
            return;
        }
        if self.omarchy.is_none() {
            self.omarchy = watcher(
                vidcut_storage::settings::themes::omarchy_relevant,
                tx.clone(),
                || Msg::OmarchyChanged,
            );
        }
        let Some(watcher) = &mut self.omarchy else {
            return;
        };
        let (dir, whole) = vidcut_storage::settings::themes::omarchy_watched();
        watcher.retarget(&dir, whole);
    }

    pub(in crate::live) fn schedule_omarchy(&mut self, now: Instant) {
        self.omarchy_due = Some(now + OMARCHY_SETTLES);
    }

    pub(in crate::live) fn tick_omarchy(
        &mut self,
        now: Instant,
        tx: &Sender<Msg>,
    ) -> (Option<Instant>, Option<ThemeChange>) {
        let Some(due) = self.omarchy_due else {
            return (None, None);
        };
        if now >= due {
            self.omarchy_due = None;
            let name = chosen_name();
            (None, Some(self.follow_theme(&name, tx)))
        } else {
            (Some(due), None)
        }
    }

    pub(in crate::live) fn update_layout(
        &mut self,
        locked: Option<bool>,
        active: Option<String>,
    ) -> bool {
        let mut changed = false;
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
        changed
    }

    pub(in crate::live) fn stop_layout_work(&mut self) {
        self.layout_work = None;
    }

    pub(in crate::live) fn start_layout_task(
        &mut self,
        task: LayoutTask,
    ) -> Option<Receiver<Result<Response>>> {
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
            return None;
        }
        Some(reply_rx)
    }

    pub(in crate::live) fn set_guides(&mut self, guides: Guides) {
        self.guides = guides;
    }

    pub(in crate::live) fn guides(&self) -> Guides {
        self.guides
    }

    pub(in crate::live) fn set_scopes(&mut self, scopes: Scopes) {
        self.scopes = scopes;
    }

    pub(in crate::live) fn scopes(&self) -> Scopes {
        self.scopes
    }

    pub(in crate::live) fn set_favorite_effects(&mut self, favorites: &[String]) {
        self.favorite_effects = Arc::new(favorites.to_vec());
    }

    pub(in crate::live) fn set_loudness_absolute(&mut self, absolute: bool) {
        self.loudness_absolute = absolute;
    }

    pub(in crate::live) fn loudness_absolute(&self) -> bool {
        self.loudness_absolute
    }

    pub(in crate::live) fn toggle_stats(&mut self, show: Option<bool>) {
        self.stats = show.unwrap_or(!self.stats);
    }

    pub(in crate::live) fn stats(&self) -> bool {
        self.stats
    }

    pub(in crate::live) fn layout_locked(&self) -> bool {
        self.layout_locked
    }

    pub(in crate::live) fn active_layout(&self) -> &str {
        &self.active_layout
    }

    pub(in crate::live) fn record_luts(&mut self, list: Option<&LutList>) {
        if let Some(list) = list {
            self.luts = Arc::new(list.clone());
        }
        self.luts_read += 1;
    }

    pub(in crate::live) fn thumbs_on(&self) -> bool {
        self.thumbs_on
    }

    pub(in crate::live) fn show_upscale(&self) -> bool {
        self.show_upscale
    }

    pub(in crate::live) fn post_roll_secs(&self) -> f64 {
        self.post_roll_secs
    }

    pub(in crate::live) fn timecode_display(&self) -> TimecodeDisplay {
        self.timecode_display
    }

    pub(in crate::live) fn set_timecode_display(&mut self, display: TimecodeDisplay) {
        self.timecode_display = display;
    }

    pub(in crate::live) fn timer1_origin(&self) -> Timer1Origin {
        self.timer1_origin
    }

    pub(in crate::live) fn timer1_zero(&self, id: PlayerId) -> i64 {
        self.timer1_origin.zero(id)
    }

    pub(in crate::live) fn reset_timer1(&mut self, id: PlayerId, frame: i64) {
        self.timer1_origin.reset(id, frame);
    }

    pub(in crate::live) fn snapshot_part(&self) -> SettingsSnapshot {
        SettingsSnapshot {
            fillers: self.fillers.clone(),
            shuttle_audio: self.shuttle_audio,
            shuttle_ramp: self.shuttle_ramp,
            shuttle_step: self.shuttle_step,
            loudness_absolute: self.loudness_absolute,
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
            theme: self.theme.clone(),
            layout_locked: self.layout_locked,
            active_layout: self.active_layout.clone(),
            layout_prefs_rev: self.layout_prefs_rev,
        }
    }
}

fn chosen_name() -> String {
    crate::preferences::load()
        .map(|p| p.appearance.theme)
        .unwrap_or_else(|_| vidcut_settings::themes::DEFAULT.into())
}

fn chosen_theme(name: &str) -> (Theme, Option<String>) {
    let look = crate::look::current();
    match vidcut_storage::settings::themes::load(name, &look) {
        Ok(t) => (t, None),
        Err(e) => (
            vidcut_storage::settings::themes::load(vidcut_settings::themes::DEFAULT, &look)
                .unwrap_or_else(|_| vidcut_settings::themes::default_theme().clone()),
            Some(format!(
                "The theme {name} doesn't load, so the default one shows. {}",
                e.message
            )),
        ),
    }
}

fn watcher(
    relevant: impl Fn(&Path) -> bool + Send + 'static,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<Watcher> {
    Watcher::matching(relevant, move || {
        let _ = inbox.send(changed());
    })
}

fn watch_dir(dir: &Path, inbox: Sender<Msg>, changed: fn() -> Msg) -> Option<Watcher> {
    Watcher::watch_toml_dir(dir, move || {
        let _ = inbox.send(changed());
    })
}

fn watch(path: &Path, inbox: Sender<Msg>, changed: fn() -> Msg) -> Option<Watcher> {
    Watcher::watch_file(path, move || {
        let _ = inbox.send(changed());
    })
}
