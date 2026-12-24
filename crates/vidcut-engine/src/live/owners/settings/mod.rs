mod preferences;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_bridge::{PlayerId, Timer1Origin};
use vidcut_commands::TimecodeDisplay;
use vidcut_project::loudness::HistoryView;
use vidcut_project::luts::LutList;
use vidcut_settings::preferences::{
    Guides, IndexColumnLayout, Preferences, Scopes, ShuttleAudio, SwitchingClips,
};
use vidcut_settings::shortcuts::{Action, Bindings, Combo};
use vidcut_settings::themes::{ColorsFrom, Theme};
use vidcut_storage::cache::Policy;
use vidcut_storage::settings::watch::Watcher;

use crate::live::Msg;
use crate::system::{GpuDecoding, SharedPrefs};

const OMARCHY_SETTLES: Duration = Duration::from_millis(150);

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
    pub(in crate::live) audio_device: Option<String>,
    pub(in crate::live) audio_plugins: vidcut_plugins::ScanConfig,
    pub(in crate::live) cache_policy: Policy,
}

pub(in crate::live) struct SettingsSnapshot {
    pub(in crate::live) fillers: Arc<BTreeMap<String, Vec<String>>>,
    pub(in crate::live) shuttle_audio: ShuttleAudio,
    pub(in crate::live) shuttle_ramp: bool,
    pub(in crate::live) shuttle_step: f64,
    pub(in crate::live) loudness_absolute: bool,
    pub(in crate::live) loudness_history: HistoryView,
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
    prefs: Arc<Preferences>,
    ignored: Vec<String>,
    load_error: Option<Error>,
    bridge_prefs: Option<SharedPrefs>,
    last_own_layout: Option<preferences::OwnLayoutWrite>,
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
    loudness_history: HistoryView,
    stats: bool,
    timecode_display: TimecodeDisplay,
    timer1_origin: Timer1Origin,
}

impl SettingsOwner {
    pub(in crate::live) fn new(
        tx: &Sender<Msg>,
        bridge_prefs: Option<SharedPrefs>,
    ) -> (Self, Option<String>) {
        let (prefs, ignored, load_error) = load_prefs();
        let prefs = Arc::new(prefs);
        if let Some(shared) = &bridge_prefs {
            shared.set(prefs.clone(), load_error.clone());
        }
        let (theme, theme_error) = chosen_theme(&prefs.appearance.theme);
        let preferences = vidcut_storage::settings::preferences_path();
        let themes = vidcut_storage::settings::themes::dir();
        vidcut_storage::settings::ensure_watch_dirs();
        let look_changed = tx.clone();
        crate::look::watch(Arc::new(move || {
            let _ = look_changed.send(Msg::PreferencesChanged);
        }));
        let bindings = Arc::new(preferences::bindings_of(&prefs).unwrap_or_default());
        let mut owner = Self {
            _preferences: watch(&preferences, tx.clone(), || Msg::PreferencesChanged),
            _themes: watch_dir(&themes, tx.clone(), || Msg::PreferencesChanged),
            omarchy: None,
            omarchy_due: None,
            theme: Arc::new(theme),
            theme_error: theme_error.clone(),
            bindings,
            layout_locked: prefs.appearance.layout_locked,
            active_layout: prefs.appearance.active_layout.clone(),
            layout_prefs_rev: 0,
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
            loudness_history: HistoryView::default(),
            stats: false,
            timecode_display: TimecodeDisplay::Auto,
            timer1_origin: Timer1Origin::default(),
            prefs,
            ignored,
            load_error,
            bridge_prefs,
            last_own_layout: None,
        };
        owner.watch_omarchy(&owner.prefs.appearance.theme.clone(), tx);
        (owner, theme_error)
    }

    pub(in crate::live) fn headless() -> Self {
        let (prefs, ignored, load_error) = load_prefs();
        let prefs = Arc::new(prefs);
        let bindings = Arc::new(preferences::bindings_of(&prefs).unwrap_or_default());
        Self {
            _preferences: None,
            _themes: None,
            omarchy: None,
            omarchy_due: None,
            theme: Arc::new(vidcut_settings::themes::default_theme().clone()),
            theme_error: None,
            bindings,
            layout_locked: prefs.appearance.layout_locked,
            active_layout: prefs.appearance.active_layout.clone(),
            layout_prefs_rev: 0,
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
            loudness_history: HistoryView::default(),
            stats: false,
            timecode_display: TimecodeDisplay::Auto,
            timer1_origin: Timer1Origin::default(),
            prefs,
            ignored,
            load_error,
            bridge_prefs: None,
            last_own_layout: None,
        }
    }

    pub(in crate::live) fn reload_preferences(&mut self, tx: &Sender<Msg>) -> PrefsReloaded {
        let (prefs, ignored, own_layout, load_error) =
            match preferences::load_with_own_layout_check(&mut self.last_own_layout) {
                Ok((p, ignored, own)) => (p, ignored, own, None),
                Err(e) => (Preferences::default(), Vec::new(), false, Some(e)),
            };
        self.apply_loaded(prefs, ignored, own_layout, load_error, Some(tx))
    }

    fn apply_loaded(
        &mut self,
        prefs: Preferences,
        ignored: Vec<String>,
        own_layout: bool,
        load_error: Option<Error>,
        tx: Option<&Sender<Msg>>,
    ) -> PrefsReloaded {
        let prefs_arc = Arc::new(prefs.clone());
        if let Some(shared) = &self.bridge_prefs {
            shared.set(prefs_arc.clone(), load_error.clone());
        }
        self.prefs = prefs_arc;
        self.ignored = ignored;
        self.load_error = load_error;
        let cache_policy = preferences::policy_of(&prefs);
        let audio_device = preferences::audio_device_of(&prefs);
        let audio_plugins = crate::system::audio_plugin_scan_config(&prefs);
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
        let bindings = preferences::bindings_of(&prefs).unwrap_or_default();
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
        let theme = match tx {
            Some(tx) => self.follow_theme(&prefs.appearance.theme, tx),
            None => ThemeChange {
                changed: false,
                notice: None,
            },
        };
        changed |= theme.changed;
        PrefsReloaded {
            changed,
            thumbs_toggled,
            upscale_changed,
            post_roll_changed,
            theme_notice: theme.notice,
            prefs,
            audio_device,
            audio_plugins,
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
            let name = self.prefs.appearance.theme.clone();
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
            Arc::make_mut(&mut self.prefs).appearance.layout_locked = b;
            changed = true;
        }
        if let Some(a) = active
            && self.active_layout != a
        {
            Arc::make_mut(&mut self.prefs).appearance.active_layout = a.clone();
            self.active_layout = a;
            changed = true;
        }
        if changed && let Some(shared) = &self.bridge_prefs {
            shared.set(self.prefs.clone(), self.load_error.clone());
        }
        changed
    }

    pub(in crate::live) fn prefs(&self) -> &Preferences {
        &self.prefs
    }

    pub(in crate::live) fn prefs_arc(&self) -> Arc<Preferences> {
        self.prefs.clone()
    }

    pub(in crate::live) fn load_error(&self) -> Option<&Error> {
        self.load_error.as_ref()
    }

    pub(in crate::live) fn checked_playback_files(
        &self,
    ) -> Result<&vidcut_settings::preferences::PlaybackFiles> {
        if let Some(e) = &self.load_error {
            return Err(e.clone());
        }
        Ok(&self.prefs.playback_files)
    }

    pub(in crate::live) fn set_layout(
        &mut self,
        locked: Option<bool>,
        active: Option<String>,
    ) -> Result<()> {
        preferences::set_layout(locked, active, &mut self.last_own_layout)
    }

    pub(crate) fn playback_files_from_disk() -> Result<vidcut_settings::preferences::PlaybackFiles>
    {
        preferences::read_playback_files()
    }

    pub(in crate::live) fn gpu_decoding(&self) -> GpuDecoding {
        GpuDecoding::of(&self.prefs.gpu)
    }

    pub(in crate::live) fn player_budget(&self) -> vidcut_play::player::Budget {
        preferences::player_budget_of(&self.prefs)
    }

    pub(in crate::live) fn cache_policy(&self) -> Policy {
        preferences::policy_of(&self.prefs)
    }

    pub(in crate::live) fn audio_device(&self) -> Option<String> {
        preferences::audio_device_of(&self.prefs)
    }

    pub(in crate::live) fn audio_plugin_scan_config(&self) -> vidcut_plugins::ScanConfig {
        crate::system::audio_plugin_scan_config(&self.prefs)
    }

    pub(in crate::live) fn shuttle_audio(&self) -> ShuttleAudio {
        self.shuttle_audio
    }

    pub(in crate::live) fn proxies(&self) -> &vidcut_settings::preferences::Proxies {
        &self.prefs.proxies
    }

    pub(in crate::live) fn get_preferences(&self) -> Result<vidcut_commands::PreferencesGetAnswer> {
        if let Some(e) = &self.load_error {
            return Err(e.clone());
        }
        Ok(preferences::get_of(&self.prefs, &self.ignored))
    }

    pub(in crate::live) fn describe(
        &self,
        prefs: &Preferences,
    ) -> vidcut_commands::PreferencesAnswer {
        preferences::describe(prefs)
    }

    pub(in crate::live) fn set_preferences(
        &mut self,
        patch: &vidcut_settings::preferences::PreferencesPatch,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(Preferences, Option<PrefsReloaded>)> {
        let prefs = preferences::set(patch, dry_run, &mut self.last_own_layout)?;
        let reloaded =
            (!dry_run).then(|| self.apply_loaded(prefs.clone(), Vec::new(), false, None, tx));
        Ok((prefs, reloaded))
    }

    pub(in crate::live) fn reset_preferences(
        &mut self,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(Option<PathBuf>, Preferences, Option<PrefsReloaded>)> {
        let (backup, prefs) = preferences::reset(dry_run, &mut self.last_own_layout)?;
        let reloaded =
            (!dry_run).then(|| self.apply_loaded(prefs.clone(), Vec::new(), false, None, tx));
        Ok((backup, prefs, reloaded))
    }

    pub(in crate::live) fn set_guides_cmd(
        &mut self,
        patch: &vidcut_settings::preferences::GuidesPatch,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::ViewerGuidesAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::set_guides(patch, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn set_scopes_cmd(
        &mut self,
        patch: &vidcut_settings::preferences::ScopesPatch,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::ViewerScopesAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::set_scopes(patch, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run && *patch != Default::default())
            .then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn set_favorite_effects_cmd(
        &mut self,
        add: Option<&str>,
        remove: Option<&str>,
        toggle: Option<&str>,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(Vec<String>, Option<PrefsReloaded>)> {
        let (favorites, prefs) = preferences::set_favorite_effects(
            add,
            remove,
            toggle,
            dry_run,
            &mut self.last_own_layout,
        )?;
        let reloaded = (!dry_run && favorites != *self.favorite_effects)
            .then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((favorites, reloaded))
    }

    pub(in crate::live) fn keys_list(
        &self,
        key: Option<Combo>,
    ) -> Result<vidcut_commands::KeysListAnswer> {
        if let Some(e) = &self.load_error {
            return Err(e.clone());
        }
        preferences::keys_list_of(&self.prefs, key)
    }

    pub(in crate::live) fn keys_set(
        &mut self,
        action: Action,
        keys: &[Combo],
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysChangedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) =
            preferences::keys_set(action, keys, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn keys_reset(
        &mut self,
        action: Option<Action>,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysChangedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::keys_reset(action, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn keys_sets(&self) -> Result<vidcut_commands::KeysSetsAnswer> {
        if let Some(e) = &self.load_error {
            return Err(e.clone());
        }
        preferences::keys_sets_of(&self.prefs)
    }

    pub(in crate::live) fn keys_use(
        &mut self,
        set: &str,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysChangedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::keys_use(set, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn keys_save(
        &mut self,
        name: &str,
        overwrite: bool,
        keys: Option<&vidcut_settings::shortcuts::Custom>,
        from: Option<&str>,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysSavedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::keys_save(
            name,
            overwrite,
            keys,
            from,
            dry_run,
            &mut self.last_own_layout,
        )?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn keys_delete(
        &mut self,
        name: &str,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysDeletedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) = preferences::keys_delete(name, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run && answer.was_in_force)
            .then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn keys_export(
        &self,
        set: &str,
        path: &Path,
        dry_run: bool,
    ) -> Result<vidcut_commands::KeysExportedAnswer> {
        preferences::keys_export(set, path, dry_run)
    }

    pub(in crate::live) fn keys_import(
        &mut self,
        path: &Path,
        name: Option<&str>,
        overwrite: bool,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(vidcut_commands::KeysImportedAnswer, Option<PrefsReloaded>)> {
        let (answer, prefs) =
            preferences::keys_import(path, name, overwrite, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn index_layouts_list(
        &self,
    ) -> Result<vidcut_commands::IndexLayoutsListAnswer> {
        if let Some(e) = &self.load_error {
            return Err(e.clone());
        }
        Ok(preferences::index_layouts_list_of(&self.prefs))
    }

    pub(in crate::live) fn index_layouts_save(
        &mut self,
        name: &str,
        columns: &[vidcut_settings::preferences::IndexColumn],
        widths: &[f32],
        overwrite: bool,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(
        vidcut_commands::IndexLayoutsSaveAnswer,
        Option<PrefsReloaded>,
    )> {
        let (answer, prefs) = preferences::index_layouts_save(
            name,
            columns,
            widths,
            overwrite,
            dry_run,
            &mut self.last_own_layout,
        )?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn index_layouts_use(
        &mut self,
        name: Option<&str>,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(
        vidcut_commands::IndexLayoutsUseAnswer,
        Option<PrefsReloaded>,
    )> {
        let (answer, prefs) =
            preferences::index_layouts_use(name, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn index_layouts_delete(
        &mut self,
        name: &str,
        dry_run: bool,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(
        vidcut_commands::IndexLayoutsDeleteAnswer,
        Option<PrefsReloaded>,
    )> {
        let (answer, prefs) =
            preferences::index_layouts_delete(name, dry_run, &mut self.last_own_layout)?;
        let reloaded = (!dry_run).then(|| self.apply_loaded(prefs, Vec::new(), false, None, tx));
        Ok((answer, reloaded))
    }

    pub(in crate::live) fn guides(&self) -> Guides {
        self.guides
    }

    pub(in crate::live) fn scopes(&self) -> Scopes {
        self.scopes
    }

    pub(in crate::live) fn set_loudness_absolute(&mut self, absolute: bool) {
        self.loudness_absolute = absolute;
    }

    pub(in crate::live) fn loudness_history(&self) -> HistoryView {
        self.loudness_history
    }

    pub(in crate::live) fn set_loudness_history(&mut self, view: HistoryView) {
        self.loudness_history = view;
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
            loudness_history: self.loudness_history,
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

fn load_prefs() -> (Preferences, Vec<String>, Option<Error>) {
    match preferences::read_noting() {
        Ok((p, ignored)) => (p, ignored, None),
        Err(e) => (Preferences::default(), Vec::new(), Some(e)),
    }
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
