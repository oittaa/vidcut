use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::{CueId, MediaId, SheetId};
use vidcut_project::when::{LocalTime, local_time};

use eframe::egui::{self, Key, RichText};
use vidcut_commands::{
    CacheDelete, ClipRef, ClipSet, CueRef, EditCommand, EditDeleteRange, Envelope, GuiPage,
    MarkersAdd, MediaCommand, MediaMarksSet, OneOrMany, Page, PlayerStep, ProjectCommand,
    ProjectOpen, ProjectSet, Request, SelectionSet, SourceParams, TimelineCommand, TimelineRef,
    TimelineSet, ViewerMode, ViewerSet, WindowCommand,
};
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    ClipId, Edge, FindModel, MarkPart, Marker, PictureTool, Project, RenderCache, RenderRange,
    Subject, TrackId, TrackSlot,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::{RangeEnd, RangeSpec, Rational, TimeSpec, format_timecode};
use vidcut_settings::preferences::{EditingPatch, PreferencesPatch, ViewerPrefsPatch};
use vidcut_settings::shortcuts::{Action, Panel};

use crate::bridge;
use crate::bridge::{PlayerId, Snapshot};
use crate::controls::labels::LeftTab;
use crate::controls::theme::{self, Deco};
use crate::frame::shortcuts::Fired;
use crate::panels::library::effect_browser::EffectsTab;
use crate::panels::timeline::EditSource;
use crate::panels::timeline::TimelineView;
use crate::panels::timeline::clipboard::Clipping;
use crate::panels::viewer::shuttle::Jkl;
use vidcut_project::lookup;
use vidcut_project::lookup::beside::{Toward, clip_beside};
use vidcut_project::lookup::implied::Implied;

const PANELS: [vidcut_commands::GuiPanel; 57] = {
    use vidcut_commands::GuiPanel;
    [
        GuiPanel::QuickExport,
        GuiPanel::Jobs,
        GuiPanel::Mixer,
        GuiPanel::BusFormat,
        GuiPanel::BusAssign,
        GuiPanel::VcaAssign,
        GuiPanel::KeyframeTray,
        GuiPanel::Preferences,
        GuiPanel::KeyboardCustomization,
        GuiPanel::Help,
        GuiPanel::CommandPalette,
        GuiPanel::History,
        GuiPanel::Transcription,
        GuiPanel::Voices,
        GuiPanel::Media,
        GuiPanel::SyncBin,
        GuiPanel::SyncClips,
        GuiPanel::Transitions,
        GuiPanel::AudioTransitions,
        GuiPanel::Titles,
        GuiPanel::Effects,
        GuiPanel::Generators,
        GuiPanel::Inspector,
        GuiPanel::Keyframes,
        GuiPanel::KeyframeWindow,
        GuiPanel::Metadata,
        GuiPanel::ClipInfo,
        GuiPanel::ManageRenderCache,
        GuiPanel::MediaStorage,
        GuiPanel::Transform,
        GuiPanel::Crop,
        GuiPanel::DynamicZoom,
        GuiPanel::SpeedTool,
        GuiPanel::ColorTool,
        GuiPanel::SmartReframe,
        GuiPanel::EffectsOverlay,
        GuiPanel::Tools,
        GuiPanel::TitleText,
        GuiPanel::TextPlusText,
        GuiPanel::SelectTool,
        GuiPanel::EffectsSearch,
        GuiPanel::Equalizer,
        GuiPanel::Dynamics,
        GuiPanel::PathSettings,
        GuiPanel::BusSends,
        GuiPanel::Pan,
        GuiPanel::DialogueLeveler,
        GuiPanel::Insert,
        GuiPanel::Plugin,
        GuiPanel::Meters,
        GuiPanel::SourceViewer,
        GuiPanel::AudioTrack,
        GuiPanel::Offline,
        GuiPanel::EffectsLibrary,
        GuiPanel::EditIndex,
        GuiPanel::TrackIndex,
        GuiPanel::MarkerIndex,
    ]
};

pub(crate) struct Workspace {
    pub(crate) live: bridge::Bridge,
    pub(crate) snap: Arc<Snapshot>,
    pub(crate) desk: crate::frame::desk::Desk,
    pub(crate) timeline: TimelineView,
    pub(crate) viewer: crate::panels::viewer::ViewerUi,
    pub(crate) pool: crate::panels::pool::PoolUi,
    pub(crate) library: crate::panels::library::LibraryUi,
    pub(crate) inspector: crate::panels::inspector::Inspector,
    pub(crate) text: crate::panels::text::TextUi,
    pub(crate) color: crate::pages::effects_page::EffectsPage,
    pub(crate) keys: crate::panels::keyframe_editor::Editor,
    pub(crate) sound: crate::panels::sound::SoundUi,
    pub(crate) export: crate::panels::export::ExportUi,
    pub(crate) pages: crate::pages::PagesUi,
    pub(crate) dialogs: crate::frame::dialogs::DialogsUi,
}

const LEVELS: [(&str, Action, f64); 4] = [
    ("Increase Audio Level 1dB", Action::LouderBy1, 1.0),
    ("Decrease Audio Level 1dB", Action::QuieterBy1, -1.0),
    ("Increase Audio Level 3dB", Action::LouderBy3, 3.0),
    ("Decrease Audio Level 3dB", Action::QuieterBy3, -3.0),
];

pub(crate) use crate::controls::command::alone;

fn layered(request: &mut Request) {
    match request {
        Request::Edit(EditCommand::EditTrim(vidcut_commands::EditTrim { layered, .. })) => {
            *layered = true
        }
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            commands.iter_mut().for_each(layered);
        }
        _ => {}
    }
}

fn edited_text(edited: &LocalTime, today: &LocalTime) -> String {
    if (edited.year, edited.month, edited.day) == (today.year, today.month, today.day) {
        format!("edited {:02}:{:02}", edited.hour, edited.minute)
    } else {
        format!("edited {}", edited.minutes())
    }
}

pub(crate) use crate::controls::video::wake;

fn decoding(hwdec: &str) -> Option<String> {
    Some(match hwdec {
        "" => return None,
        "no" => "decoding on the CPU".into(),
        other => format!(
            "decoding on the GPU ({})",
            bridge::ask().decoder_label(other).unwrap_or(other)
        ),
    })
}

impl Workspace {
    fn cues_env<'a>(
        &'a self,
        project: Option<&'a Project>,
        subtitle_looks: &'a dyn Fn() -> Vec<vidcut_settings::looks::Look>,
    ) -> crate::panels::timeline::cues::CuesEnv<'a> {
        crate::panels::timeline::cues::CuesEnv {
            project,
            snap: &self.snap,
            drawn_playhead: self.drawn_playhead(),
            subtitle_looks,
        }
    }

    pub(crate) fn delete_selected(&self, sheet_id: &SheetId, lift: bool, across: bool) {
        let env = self.cues_env(self.project(), &Vec::new);
        let out = crate::panels::timeline::TimelineView::delete_selected_out(
            &env, sheet_id, lift, across,
        );
        for (reqs, label) in out.send {
            self.send_requests(reqs, label);
        }
    }

    pub(crate) fn add_subtitle(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        track: Option<vidcut_project::model::SubtitleTrackId>,
    ) {
        let at = self.snap.timeline.position;
        let Some(batch) = self
            .project()
            .map(|p| crate::controls::new_cue::new_cue(p, sheet_id, track, at))
        else {
            return;
        };
        self.text.add_after(crate::controls::ask::Ask::send_request(
            &self.live, ctx, batch,
        ));
    }

    pub(crate) fn split_at_playhead(&self, sheet_id: &SheetId) {
        let env = self.cues_env(self.project(), &Vec::new);
        let out = crate::panels::timeline::TimelineView::split_at_playhead_out(&env, sheet_id);
        for (reqs, label) in out.send {
            self.send_requests(reqs, label);
        }
    }

    fn tools_env<'a>(
        &'a self,
        project: Option<&'a Project>,
        shown: Option<Arc<Project>>,
    ) -> crate::panels::timeline::tools::ToolsEnv<'a> {
        crate::panels::timeline::tools::ToolsEnv {
            project,
            shown,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            fps: self.fps(),
            linked: self.linked_selection(),
            ripple: self.trim_ripple(),
            drawn_playhead: self.drawn_playhead(),
        }
    }

    fn apply_tools_out(&mut self, out: crate::panels::timeline::tools::ToolsOut) {
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        for (to, fast) in out.seek {
            self.seek(PlayerId::Timeline, to, fast);
        }
        if out.show_timeline {
            self.show_timeline();
        }
    }

    fn menus_env<'a>(
        &'a self,
        project: Option<&'a Project>,
        bin_drag_label: Option<&'a str>,
    ) -> crate::panels::timeline::menus::MenusEnv<'a> {
        let player = self.snap.player(PlayerId::Timeline);
        crate::panels::timeline::menus::MenusEnv {
            project,
            snap: &self.snap,
            page: self.desk.page,
            fps: project.map_or(
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                |p| p.fps(),
            ),
            bin_drag_label,
            multicam: crate::panels::timeline::multicam::MulticamEnv {
                project,
                has_project: self.snap.project.is_some(),
                selected_clips: &self.snap.selection.clips,
                timeline_pos: player.position,
                timeline_playing: player.playing,
                timeline_speed: player.speed,
                angle_tracks: self.snap.angle_tracks,
                multicam: self.snap.multicam,
                viewer_mode: self.snap.viewer,
                two_viewers: self.two_viewers(),
                multicam_grid: self.snap.multicam_grid,
                multicam_page: self.snap.multicam_page,
                pool_syncing: self.pool.syncing(),
                bindings: &self.snap.bindings,
            },
        }
    }

    fn apply_menus_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: Option<&egui::Context>,
        out: crate::panels::timeline::menus::MenusOut,
    ) {
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        for msg in out.say {
            self.say(msg);
        }
        if let (Some(how), Some(ctx)) = (out.clip_selection, ctx) {
            self.clip_selection(sheet_id, ctx, how);
        }
        if let Some(id) = out.open_title {
            self.open_title(sheet_id, id);
        }
        if let Some(media) = out.open_edit_subclip {
            self.open_edit_subclip(media);
        }
        if out.open_speed_dialog {
            self.open_speed_dialog(sheet_id);
        }
        if let Some(clips) = out.open_paste_attributes {
            self.open_paste_attributes(clips);
        }
        if let Some(clips) = out.ask_compound {
            let (fps, drop) = self.new_compound_rate();
            self.pool
                .ask_compound(crate::controls::new_compound::NewCompound::new(
                    clips, fps, drop,
                ));
        }
        if let Some(tool) = out.show_tool {
            self.viewer.show_tool(tool);
        }
    }

    pub(crate) fn delete_edit(&mut self, sheet_id: &SheetId, lift: bool, clears: bool) -> bool {
        let project = self.project_shared();
        let mut timeline = std::mem::take(&mut self.timeline);
        let env = self.menus_env(project.as_deref(), None);
        let (done, out) = timeline.delete_edit(&env, sheet_id, lift, clears);
        self.timeline = timeline;
        self.apply_menus_out(sheet_id, None, out);
        done
    }

    pub(crate) fn delete_gap(&self, sheet_id: &SheetId, lift: bool) -> bool {
        let project = self.project_shared();
        let env = self.menus_env(project.as_deref(), None);
        let (done, out) = self.timeline.delete_gap(&env, sheet_id, lift);
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        done
    }

    pub(crate) fn start_subtitle_drag(
        &mut self,
        media: vidcut_project::model::MediaId,
        press: egui::Pos2,
    ) {
        let project = self.project_shared();
        let mut timeline = std::mem::take(&mut self.timeline);
        let env = self.menus_env(project.as_deref(), None);
        let out = timeline.start_subtitle_drag(&env, media, press);
        self.timeline = timeline;
        for msg in out.say {
            self.say(msg);
        }
    }

    pub(crate) fn media_drag_overlay(&self, ctx: &egui::Context) {
        let project = self.project_shared();
        let bin = self.bin_drag_label();
        let env = self.menus_env(project.as_deref(), bin.as_deref());
        let page = self.desk.page;
        self.timeline.media_drag_overlay(&env, ctx, |pos, o| {
            self.viewer.overlay_item(page, pos, o).is_some()
        });
    }

    fn apply_dialogs_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::timeline::dialogs::DialogsOut,
    ) {
        for req in out.send {
            self.send_request(req);
        }
        for req in out.send_asking {
            self.send_asking_request(sheet_id, req);
        }
        for (to, fast) in out.seek {
            self.seek(PlayerId::Timeline, to, fast);
        }
        if out.show_timeline {
            self.show_timeline();
        }
        if out.toggle_dynamic {
            self.toggle_dynamic(sheet_id);
        }
        for dir in out.step_keys {
            self.step_keys(sheet_id, dir);
        }
        for (change, auto_select, label) in out.set_tracks {
            if auto_select {
                self.set_tracks(&change, |s, on| s.auto_select = Some(on), label);
            } else {
                self.set_tracks(&change, |s, on| s.locked = Some(on), label);
            }
        }
        if let Some(keys) = out.silence_keys {
            let out = self.call_tools(|tl, env| tl.silence_keys(env, keys));
            self.apply_tools_out(out);
        }
        if let Some(cmp) = out.compare_offline {
            self.viewer.compare_offline(cmp);
        }
        if let Some(bg) = out.viewer_background {
            self.viewer.set_background(bg);
        }
    }

    fn call_dialogs<R>(
        &mut self,
        project: Option<&Project>,
        shown: Option<&Project>,
        f: impl FnOnce(
            &mut crate::panels::timeline::TimelineView,
            &crate::panels::timeline::dialogs::DialogsEnv<'_>,
        ) -> R,
    ) -> R {
        let linked = self.linked_selection();
        let layering = self.layering();
        let dropped = project.map_or(0, |p| {
            if p.counts_drop_frame() {
                p.fps().dropped_per_minute()
            } else {
                0
            }
        });
        let frame_digits = project
            .map_or(
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                |p| p.fps(),
            )
            .frame_digits();
        let has_source_timeline = self.snap.loaded_source_timeline().is_some();
        let offline_compare = self.viewer.offline_compare();
        let linked_request = |mut r: Request| {
            if !linked {
                crate::controls::command::alone(&mut r);
            }
            if layering {
                layered(&mut r);
            }
            r
        };
        let env = crate::panels::timeline::dialogs::DialogsEnv {
            project,
            shown,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            dropped,
            frame_digits,
            asked: self.desk.asked,
            has_source_timeline,
            offline_compare,
            linked_request: &linked_request,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let res = f(&mut timeline, &env);
        self.timeline = timeline;
        res
    }

    pub(crate) fn timeline_keys(
        &mut self,
        sheet_id: &SheetId,
        fired: &crate::frame::shortcuts::Fired,
    ) {
        let mut auto_select = Vec::new();
        for (i, a) in Action::AUTO_SELECT_VIDEO.into_iter().enumerate() {
            if fired.pressed(a) {
                auto_select.push((vidcut_project::model::TrackKind::Video, Some(i + 1)));
            }
        }
        if fired.pressed(Action::AutoSelectAllVideo) {
            auto_select.push((vidcut_project::model::TrackKind::Video, None));
        }
        for (i, a) in Action::AUTO_SELECT_AUDIO.into_iter().enumerate() {
            if fired.pressed(a) {
                auto_select.push((vidcut_project::model::TrackKind::Audio, Some(i + 1)));
            }
        }
        if fired.pressed(Action::AutoSelectAllAudio) {
            auto_select.push((vidcut_project::model::TrackKind::Audio, None));
        }
        let mut lock_tracks = Vec::new();
        for (i, a) in Action::LOCK_VIDEO.into_iter().enumerate() {
            if fired.pressed(a) {
                lock_tracks.push((vidcut_project::model::TrackKind::Video, Some(i + 1)));
            }
        }
        if fired.pressed(Action::LockAllVideo) {
            lock_tracks.push((vidcut_project::model::TrackKind::Video, None));
        }
        for (i, a) in Action::LOCK_AUDIO.into_iter().enumerate() {
            if fired.pressed(a) {
                lock_tracks.push((vidcut_project::model::TrackKind::Audio, Some(i + 1)));
            }
        }
        if fired.pressed(Action::LockAllAudio) {
            lock_tracks.push((vidcut_project::model::TrackKind::Audio, None));
        }
        let keys = crate::panels::timeline::dialogs::TimelineKeys {
            snapping: fired.pressed(Action::Snapping),
            linked_selection: fired.pressed(Action::LinkedSelection),
            link_clips: fired.pressed(Action::LinkClips),
            nearest_cut: fired.pressed(Action::NearestCut),
            cut_side: fired.pressed(Action::CutSide),
            select_nothing: fired.pressed(Action::SelectNothing),
            trim_left: fired.pressed(Action::TrimLeft),
            trim_right: fired.pressed(Action::TrimRight),
            trim_multi_left: fired.pressed(Action::TrimMultiLeft),
            trim_multi_right: fired.pressed(Action::TrimMultiRight),
            extend_edit: fired.pressed(Action::ExtendEdit),
            trim_start: fired.pressed(Action::TrimStart),
            trim_end: fired.pressed(Action::TrimEnd),
            ripple_start: fired.pressed(Action::RippleStart),
            ripple_end: fired.pressed(Action::RippleEnd),
            change_duration: fired.pressed(Action::ChangeDuration),
            dynamic_trim: fired.pressed(Action::DynamicTrim),
            prev_key: fired.pressed(Action::PreviousKeyframe),
            next_key: fired.pressed(Action::NextKeyframe),
            auto_select,
            lock_tracks,
            silence: crate::panels::timeline::tools::SilenceKeys {
                mark_clip: fired.pressed(Action::MarkClip),
                prev_key: fired.pressed(Action::PreviousKeyframe),
                next_key: fired.pressed(Action::NextKeyframe),
            },
        };
        let project = self.project_shared();
        let shown = self.shown_project();
        let out = self.call_dialogs(project.as_deref(), shown.as_deref(), |tl, env| {
            tl.timeline_keys(env, sheet_id, &keys)
        });
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn trim_start_end(&self, edge: vidcut_project::model::Edge, ripple: Option<bool>) {
        let noop = |r: Request| r;
        let env = crate::panels::timeline::dialogs::DialogsEnv {
            project: self.project(),
            shown: None,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            dropped: 0,
            frame_digits: 2,
            asked: self.desk.asked,
            has_source_timeline: false,
            offline_compare: vidcut_commands::OfflineCompare::Off,
            linked_request: &noop,
        };
        let mut out = crate::panels::timeline::dialogs::DialogsOut::default();
        self.timeline.trim_start_end(&env, edge, ripple, &mut out);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn nudge_edit(
        &mut self,
        sheet_id: &SheetId,
        side: crate::panels::timeline::Side,
        by: i64,
    ) {
        let project = self.project_shared();
        let shown = self.shown_project();
        let out = self.call_dialogs(project.as_deref(), shown.as_deref(), |tl, env| {
            tl.nudge_edit(env, sheet_id, side, by)
        });
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn marker_window(&mut self, ctx: &egui::Context) {
        let out = self.timeline.marker_window(ctx);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn duration_window(&mut self, ctx: &egui::Context) {
        let project = self.project_shared();
        let out = self.call_dialogs(project.as_deref(), None, |tl, env| {
            tl.duration_window(env, ctx)
        });
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn open_speed_dialog(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        self.call_dialogs(project.as_deref(), None, |tl, env| {
            tl.open_speed_dialog(env, sheet_id)
        });
    }

    pub(crate) fn section_list(&mut self, sheet_id: &SheetId, ui: &egui::Ui) {
        let out = self.call_dialogs(None, None, |tl, env| tl.section_list(env, ui));
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn retime_fit(&self, params: &mut vidcut_commands::SpeedSet) {
        self.timeline.retime_fit(self.desk.page, params);
    }

    pub(crate) fn section_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let out = self.call_dialogs(None, None, |tl, env| tl.section_window(env, ctx));
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn speed_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let out = self.call_dialogs(project.as_deref(), None, |tl, env| {
            tl.speed_window(env, sheet_id, ctx)
        });
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn trim_transition(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        e: crate::panels::timeline::EditSel,
    ) -> Option<vidcut_project::model::Transition> {
        self.timeline.trim_transition(p, sheet_id, e)
    }

    pub(crate) fn drawn_playhead(&self) -> i64 {
        self.timeline.drawn_playhead(self.snap.timeline.position)
    }

    pub(crate) fn glided_playhead(&self, at: i64) -> f64 {
        crate::panels::timeline::TimelineView::glided_playhead(&self.snap, at)
    }

    pub(crate) fn landed_playhead(&mut self) -> i64 {
        self.timeline.landed_playhead(self.snap.timeline.position)
    }

    pub(crate) fn trim_editor_edit(&self) -> Option<crate::panels::timeline::EditSel> {
        let noop = |r: Request| r;
        let env = crate::panels::timeline::dialogs::DialogsEnv {
            project: self.project(),
            shown: None,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            dropped: 0,
            frame_digits: 2,
            asked: self.desk.asked,
            has_source_timeline: false,
            offline_compare: vidcut_commands::OfflineCompare::Off,
            linked_request: &noop,
        };
        let shown_sheet = self.shown_sheet();
        self.timeline.trim_editor_edit(&env, &shown_sheet)
    }

    pub(crate) fn trim_editor_request(&mut self, sheet_id: &SheetId, r: crate::bridge::TrimEditor) {
        let project = self.project_shared();
        let shown = self.shown_project();
        let out = self.call_dialogs(project.as_deref(), shown.as_deref(), |tl, env| {
            tl.trim_editor_request(env, sheet_id, r)
        });
        self.apply_dialogs_out(sheet_id, out);
    }

    pub(crate) fn select_edit(
        &mut self,
        near: i64,
        track: vidcut_project::model::TrackId,
        side: crate::panels::timeline::Side,
        add: bool,
    ) -> Result<(), String> {
        let shown = self.shown_project();
        self.call_dialogs(None, shown.as_deref(), |tl, env| {
            tl.select_edit(env, near, track, side, add)
        })
    }

    pub(crate) fn set_edit_side(
        &mut self,
        side: crate::panels::timeline::Side,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let shown = self.shown_project();
        self.call_dialogs(project.as_deref(), shown.as_deref(), |tl, env| {
            tl.set_edit_side(env, side)
        })
    }

    pub(crate) fn set_timeline_options(
        &mut self,
        sheet_id: &SheetId,
        set: &vidcut_commands::TimelineOptions,
        track_heights: &std::collections::BTreeMap<vidcut_project::model::TrackId, f32>,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let shown = self.shown_project();
        let out = self.call_dialogs(project.as_deref(), shown.as_deref(), |tl, env| {
            tl.set_timeline_options(env, sheet_id, set, track_heights)
        })?;
        self.apply_dialogs_out(sheet_id, out);
        Ok(())
    }

    pub(crate) fn timeline_state(&self, sheet_id: &SheetId) -> crate::bridge::TimelineState {
        let noop = |r: Request| r;
        let env = crate::panels::timeline::dialogs::DialogsEnv {
            project: self.project(),
            shown: None,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            dropped: 0,
            frame_digits: 2,
            asked: self.desk.asked,
            has_source_timeline: false,
            offline_compare: self.viewer.offline_compare(),
            linked_request: &noop,
        };
        self.timeline.timeline_state(&env, sheet_id)
    }

    fn headers_env<'a>(
        &'a self,
        project: Option<&'a Project>,
    ) -> crate::panels::timeline::headers::HeadersEnv<'a> {
        crate::panels::timeline::headers::HeadersEnv {
            project,
            snap: &self.snap,
            page: self.desk.page,
            clips_hidden: self.export.clips_hidden(),
            bus_assign_open: self.sound.bus_assign_open(),
            key_tray: self.pages.key_tray(),
            open_bin: (self.desk.left == crate::controls::labels::LeftTab::Pool)
                .then_some(self.snap.pool.bin.as_str()),
            selected_strip_clips: &Vec::new,
            current_strip_clip: &|| None,
            meter_width: self.viewer_meter_width(),
            subtitle_looks: &Vec::new,
        }
    }

    fn apply_headers_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: Option<&egui::Context>,
        out: crate::panels::timeline::headers::HeadersOut,
    ) {
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        if out.open_speech {
            self.open_speech();
        }
        if let Some((ti, s)) = out.open_track_dialog {
            self.open_track_dialog(sheet_id, ti, &s);
        }
        if out.toggle_bus_assign {
            if self.sound.bus_assign_open() {
                self.sound.close_bus_assign();
            } else {
                let _ = self.open_bus_assign();
            }
        }
        if out.toggle_automation {
            self.toggle_automation();
        }
        if out.toggle_dynamic {
            self.toggle_dynamic(sheet_id);
        }
        if out.split_at_playhead {
            self.split_at_playhead(sheet_id);
        }
        if let Some(edge) = out.trim_start_end {
            self.trim_start_end(edge, None);
        }
        if out.add_title
            && let Some(ctx) = ctx
        {
            self.add_title(ctx);
        }
        if let (Some(track), Some(ctx)) = (out.add_subtitle, ctx) {
            self.add_subtitle(sheet_id, ctx, track);
        }
        if let (Some(track), Some(ctx)) = (out.export_subtitle, ctx) {
            self.export_subtitle(sheet_id, ctx, Some(track));
        }
        if let Some(track) = out.time_words {
            self.time_words(sheet_id, track);
        }
        if out.open_speed_dialog {
            self.open_speed_dialog(sheet_id);
        }
        if let Some(method) = out.edit_function {
            self.edit_function(sheet_id, method);
        }
        if out.replace_clip {
            self.replace_clip(sheet_id);
        }
        if let Some(hide) = out.hide_clips {
            self.export.hide_clips(hide);
        }
        if let Some(on) = out.set_key_tray {
            self.pages
                .set_open(self.desk.page, vidcut_commands::GuiPanel::KeyframeTray, on);
        }
        if let Some(bg) = out.viewer_background {
            self.viewer.set_background(bg);
        }
    }

    pub(crate) fn timeline_toolbar(&mut self, ui: &mut egui::Ui, p: &Project, sheet_id: &SheetId) {
        let project = self.project_shared();
        let key = self
            .project()
            .and_then(crate::panels::timeline::view::shown_key);
        let bg = self.viewer.background();
        let offline_project = self.project_shared();
        let shown_project = self.shown_project();
        let snap = &self.snap;
        let selected_strip_clips = || {
            crate::panels::export::thumbnail_timeline::selected_strip_clips(
                p,
                sheet_id,
                snap.timeline.position,
                &snap.selection.thumbnails,
            )
        };
        let current_strip_clip = || {
            crate::panels::export::thumbnail_timeline::current_strip_clip(
                p,
                sheet_id,
                snap.timeline.position,
            )
        };
        let env = crate::panels::timeline::headers::HeadersEnv {
            project: Some(p),
            snap,
            page: self.desk.page,
            clips_hidden: self.export.clips_hidden(),
            bus_assign_open: self.sound.bus_assign_open(),
            key_tray: self.pages.key_tray(),
            open_bin: (self.desk.left == crate::controls::labels::LeftTab::Pool)
                .then_some(self.snap.pool.bin.as_str()),
            selected_strip_clips: &selected_strip_clips,
            current_strip_clip: &current_strip_clip,
            meter_width: self.viewer_meter_width(),
            subtitle_looks: &Vec::new,
        };
        let project_folder = self.project_folder();
        let export_env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder,
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let mut offline_out = None;
        let mut export_out = crate::panels::export::ExportOut::default();
        let mut monitor_send = Vec::new();
        let mut rec_send = Vec::new();
        let out = {
            let mut offline_menu = |ui: &mut egui::Ui| {
                offline_out = Some(self.viewer.offline_ref_menu(ui, offline_project.as_deref()));
            };
            let mut render_range_menu = |ui: &mut egui::Ui| {
                self.export
                    .render_range_menu(ui, &export_env, &mut export_out)
            };
            let mut monitor_menu = |ui: &mut egui::Ui| {
                let (r, req) = crate::panels::sound::bus_format::monitor_menu(ui, p, sheet_id);
                if let Some(req) = req {
                    monitor_send.push(req);
                }
                r
            };
            let mut recording_menu = |ui: &mut egui::Ui| {
                let (r, req) = crate::panels::sound::recording::recording_menu(ui, p);
                if let Some(req) = req {
                    rec_send.push(req);
                }
                r
            };
            let mut slots = crate::panels::timeline::headers::ToolbarUi {
                offline_menu: &mut offline_menu,
                viewer_background: bg,
                shown_project: shown_project.as_deref(),
                shown_key: key,
                render_range_menu: &mut render_range_menu,
                monitor_menu: &mut monitor_menu,
                recording_menu: &mut recording_menu,
            };
            timeline.timeline_toolbar(&env, ui, p, sheet_id, &mut slots)
        };
        self.timeline = timeline;
        if let Some(out) = offline_out {
            self.apply_offline_out(out);
        }
        self.apply_export_out(export_out);
        for req in monitor_send.into_iter().chain(rec_send) {
            self.send_request(req);
        }
        self.apply_headers_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn timeline_boxes(
        &mut self,
        ui: &mut egui::Ui,
        upper: egui::Rect,
        lower: egui::Rect,
        rows: &crate::panels::timeline::geometry::Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let mut timeline = std::mem::take(&mut self.timeline);
        let env = self.headers_env(Some(p));
        let out = timeline.timeline_boxes(&env, ui, upper, lower, rows, p, sheet_id);
        self.timeline = timeline;
        self.apply_headers_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn take_edit_only(&mut self, ui: &egui::Ui) {
        self.timeline.take_edit_only(&self.snap, ui);
    }

    pub(crate) fn edit_only_toggles(&mut self, ui: &mut egui::Ui, size: f32) {
        let out = self.timeline.edit_only_toggles(ui, size);
        for (reqs, label) in out.send {
            self.send_requests(reqs, label);
        }
    }

    pub(crate) fn speech_item(&mut self, ui: &mut egui::Ui) {
        if crate::panels::timeline::TimelineView::speech_item(ui) {
            self.open_speech();
        }
    }

    pub(crate) fn timeline_actions_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        speech: bool,
    ) {
        let mut timeline = std::mem::take(&mut self.timeline);
        let env = self.headers_env(Some(p));
        let out = timeline.timeline_actions_menu(&env, ui, p, sheet_id, speech);
        self.timeline = timeline;
        self.apply_headers_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn set_tracks(
        &mut self,
        change: &[(vidcut_project::model::TrackId, bool)],
        field: fn(&mut vidcut_commands::TrackSet, bool),
        label: String,
    ) {
        let commands = change
            .iter()
            .map(|&(id, on)| {
                let mut set =
                    vidcut_commands::TrackSet::new(vidcut_commands::AnyTrackRef::from(id));
                field(&mut set, on);
                Request::Timeline(TimelineCommand::TrackSet(set))
            })
            .collect();
        self.send_requests(commands, Some(label));
    }

    pub(crate) fn track_headers(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: egui::Rect,
        rows: &crate::panels::timeline::geometry::Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let mut timeline = std::mem::take(&mut self.timeline);
        let meter_width = self.viewer_meter_width();
        let inspector = std::cell::RefCell::new(&mut self.inspector);
        let subtitle_looks = || {
            inspector
                .borrow_mut()
                .looks(vidcut_settings::looks::LookKind::Subtitles)
                .to_vec()
        };
        let env = crate::panels::timeline::headers::HeadersEnv {
            project: Some(p),
            snap: &self.snap,
            page: self.desk.page,
            clips_hidden: self.export.clips_hidden(),
            bus_assign_open: self.sound.bus_assign_open(),
            key_tray: self.pages.key_tray(),
            open_bin: (self.desk.left == crate::controls::labels::LeftTab::Pool)
                .then_some(self.snap.pool.bin.as_str()),
            selected_strip_clips: &Vec::new,
            current_strip_clip: &|| None,
            meter_width,
            subtitle_looks: &subtitle_looks,
        };
        let mut send_reqs = Vec::new();
        let mut solo_clicked =
            |r: &egui::Response, t: vidcut_project::model::TrackView<'_>, excl: bool| {
                if let Some(req) = crate::panels::sound::mixer::solo_clicked_request(r, t, excl) {
                    send_reqs.push(req);
                }
            };
        let out =
            timeline.track_headers(&env, ui, lower_rect, rows, p, sheet_id, &mut solo_clicked);
        self.timeline = timeline;
        for req in send_reqs {
            self.send_request(req);
        }
        self.apply_headers_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn audio_headers(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: egui::Rect,
        rows: &crate::panels::timeline::geometry::Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let meters = self.timeline_levels(sheet_id);
        let env = crate::panels::timeline::headers::HeadersEnv {
            project: Some(p),
            snap: &self.snap,
            page: self.desk.page,
            clips_hidden: self.export.clips_hidden(),
            bus_assign_open: self.sound.bus_assign_open(),
            key_tray: self.pages.key_tray(),
            open_bin: (self.desk.left == crate::controls::labels::LeftTab::Pool)
                .then_some(self.snap.pool.bin.as_str()),
            selected_strip_clips: &Vec::new,
            current_strip_clip: &|| None,
            meter_width: self.sound.viewer_meter_width(Some(p)),
            subtitle_looks: &Vec::new,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let mut solo_reqs = Vec::new();
        let mut send_reqs = Vec::new();
        let mut solo_clicked =
            |r: &egui::Response, t: vidcut_project::model::TrackView<'_>, excl: bool| {
                if let Some(req) = crate::panels::sound::mixer::solo_clicked_request(r, t, excl) {
                    solo_reqs.push(req);
                }
            };
        let playing = self.snap.timeline.playing;
        let sound = &mut self.sound;
        let mut audio_ui = |slot: crate::panels::timeline::headers::AudioSlot<'_>| match slot {
            crate::panels::timeline::headers::AudioSlot::BusMenu(ui, t) => {
                if let Some(req) = sound.audio_header_bus_menu(ui, p, t) {
                    send_reqs.push(req);
                }
            }
            crate::panels::timeline::headers::AudioSlot::Outputs(ui, at, t) => {
                if let Some(req) = sound.audio_header_outputs(ui, at, p, t) {
                    send_reqs.push(req);
                }
            }
            crate::panels::timeline::headers::AudioSlot::AutomatedFader(ui, at, db, above) => {
                sound.automated_fader(ui, at, db, above);
            }
            crate::panels::timeline::headers::AudioSlot::FaderField(ui, at, t, above) => {
                if let Some(req) = sound.fader_field(ui, at, t, above).1 {
                    send_reqs.push(req);
                }
            }
            crate::panels::timeline::headers::AudioSlot::Meter(painter, rect, name, id) => {
                sound.track_meter(painter, rect, name, &meters.of(id));
            }
            crate::panels::timeline::headers::AudioSlot::KeepLive(ctx) => {
                sound.keep_meters_live(ctx, &meters.mix, playing);
            }
        };
        let out = timeline.audio_headers(
            &env,
            ui,
            lower_rect,
            rows,
            p,
            sheet_id,
            &mut solo_clicked,
            &mut audio_ui,
        );
        self.timeline = timeline;
        for req in solo_reqs.into_iter().chain(send_reqs) {
            self.send_request(req);
        }
        self.apply_headers_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn delete_track_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if !self.timeline.has_delete_track() {
            return;
        }
        let project = self.project_shared();
        let mut timeline = std::mem::take(&mut self.timeline);
        let env = self.headers_env(project.as_deref());
        let out = timeline.delete_track_window(&env, sheet_id, ctx);
        self.timeline = timeline;
        self.apply_headers_out(sheet_id, Some(ctx), out);
    }

    fn apply_drag_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: Option<&egui::Context>,
        out: crate::panels::timeline::drag::DragOut,
    ) {
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        for r in out.send_drag {
            self.send_request_drag(r);
        }
        for r in out.send_asking {
            self.send_asking_request(sheet_id, r);
        }
        for (f, fast) in out.seek {
            self.seek(PlayerId::Timeline, f, fast);
        }
        if out.show_timeline {
            self.show_timeline();
        }
        if out.open_inspector {
            self.open_inspector();
        }
        if let Some(id) = out.open_title {
            self.open_title(sheet_id, id);
        }
        if let Some(media) = out.open_edit_subclip {
            self.open_edit_subclip(media);
        }
        if out.open_speed_dialog {
            self.open_speed_dialog(sheet_id);
        }
        if let Some(clips) = out.open_paste_attributes {
            self.open_paste_attributes(clips);
        }
        if let Some(clips) = out.ask_compound {
            let (fps, drop) = self.new_compound_rate();
            self.pool
                .ask_compound(crate::controls::new_compound::NewCompound::new(
                    clips, fps, drop,
                ));
        }
        if out.ask_compound_marks {
            let (fps, drop) = self.new_compound_rate();
            self.pool
                .ask_compound(crate::controls::new_compound::NewCompound::of_marks(
                    fps, drop,
                ));
        }
        if out.ask_compound_pool {
            let (fps, drop) = self.new_compound_rate();
            self.pool
                .ask_compound(crate::controls::new_compound::NewCompound::in_pool(
                    fps, drop,
                ));
        }
        if let Some((media, range)) = out.ask_subclip {
            self.pool
                .ask_subclip(crate::controls::subclip::NewSubclip::new(media, range));
        }
        if let Some(tool) = out.show_tool {
            self.viewer.show_tool(tool);
        }
        if let (Some(how), Some(ctx)) = (out.clip_selection, ctx) {
            self.clip_selection(sheet_id, ctx, how);
        }
        for msg in out.say {
            self.say(msg);
        }
        if let Some((item, drag)) = out.overlay_drop {
            self.overlay_drop(sheet_id, item, drag);
        }
        if out.split_at_playhead {
            self.split_at_playhead(sheet_id);
        }
        if out.delete_key {
            self.delete_key(sheet_id, false, false);
        }
        if let Some(id) = out.open_cue {
            self.open_cue(sheet_id, id);
        }
        if let Some(tid) = out.add_subtitle
            && let Some(ctx) = ctx
        {
            self.add_subtitle(sheet_id, ctx, tid);
        }
        if let Some(tid) = out.export_subtitle
            && let Some(ctx) = ctx
        {
            self.export_subtitle(sheet_id, ctx, tid);
        }
        if let Some(tid) = out.time_words {
            self.time_words(sheet_id, tid);
        }
        if let Some((ti, sid)) = out.open_track_dialog
            && let Some(p) = self.project_shared()
            && let Some(s) = p.subtitle_by_id(sheet_id, sid)
        {
            self.open_track_dialog(sheet_id, ti, s);
        }
        if let Some(s_out) = out.cross_pane_drop
            && let Some(ctx) = ctx
        {
            self.apply_stacked_out(sheet_id, ctx, s_out);
        }
    }

    fn drag_keys_from(&self, ui: &egui::Ui) -> crate::panels::timeline::drag::DragKeys {
        let bindings = &self.snap.bindings;
        ui.input(|i| {
            let fired = crate::frame::shortcuts::Fired::of(bindings, i);
            crate::panels::timeline::drag::DragKeys {
                snapping: fired.struck(Action::Snapping),
                flip_ripple: fired.struck(Action::TrimTool),
            }
        })
    }

    fn call_drag<R>(
        &mut self,
        project: Option<&Project>,
        shown: Option<&Project>,
        keys: crate::panels::timeline::drag::DragKeys,
        grade_key_times: Option<&[i64]>,
        f: impl FnOnce(
            &mut crate::panels::timeline::TimelineView,
            &crate::panels::timeline::drag::DragEnv<'_>,
        ) -> R,
    ) -> R {
        let linked = self.linked_selection();
        let layering = self.layering();
        let linked_request = |mut r: Request| {
            if !linked {
                crate::controls::command::alone(&mut r);
            }
            if layering {
                layered(&mut r);
            }
            r
        };
        let stacked_active = self.stacked_active();
        let preview_mark = self
            .project()
            .and_then(|p| self.preview_mark(p, &p.open_sheet()));
        let env = crate::panels::timeline::drag::DragEnv {
            project,
            shown,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            layout_locked: self.pages.locked(),
            keys,
            subtitle_looks: &Vec::new,
            grade_key_times,
            has_source_timeline: self.snap.loaded_source_timeline().is_some(),
            stacked_active,
            playheads: &self.snap.playheads,
            preview_mark,
            linked_request: &linked_request,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let res = f(&mut timeline, &env);
        self.timeline = timeline;
        res
    }

    pub(crate) fn start_drag(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &crate::panels::timeline::Layout,
    ) {
        let out = self.call_drag(Some(p), None, Default::default(), None, |tl, env| {
            tl.start_drag(env, ui, p, sheet_id, upper, layout)
        });
        self.apply_drag_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn show_elastic(&mut self, clip: Option<ClipId>) -> Result<(), String> {
        let project = self.project_shared();
        self.timeline.show_elastic(project.as_deref(), clip)
    }

    pub(crate) fn clear_timing_dialog(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.timeline.clear_timing_dialog(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn run_empty_pane_drag(&mut self, ui: &egui::Ui) {
        let keys = self.drag_keys_from(ui);
        let noop_linked = |r: Request| r;
        let page = self.desk.page;
        let two_viewers = self.two_viewers();
        let player = self.snap.player(PlayerId::Timeline);
        let multicam_env = crate::panels::timeline::multicam::MulticamEnv {
            project: self.snap.project(),
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers,
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool.syncing(),
            bindings: &self.snap.bindings,
        };
        let mut isolation = |_ui: &mut egui::Ui,
                             _on: crate::controls::isolation::Isolate,
                             _a: Option<f64>,
                             _l: &str| { (false, Vec::new()) };
        let mut alpha_mode = |_ui: &mut egui::Ui, _m: &[vidcut_project::model::MediaId]| Vec::new();
        let mut clip_menu_ui = crate::panels::timeline::menus::ClipMenuUi {
            isolation: &mut isolation,
            alpha_mode: &mut alpha_mode,
        };
        let mut mark_split_menu = |_ui: &mut egui::Ui, _f: i64| {};
        let pool = &self.pool;
        let viewer = &self.viewer;
        let hit_bin_rename = |path: &str, pos: egui::Pos2| pool.bin_rename_to(path, pos);
        let hit_bin_target = |pos: egui::Pos2| pool.bin_target_at(pos);
        let hit_over_bins = |pos: egui::Pos2| pool.over_bins(pos);
        let hit_over_source = |pos: egui::Pos2| viewer.over_source(pos);
        let hit_overlay_item =
            |pos: egui::Pos2, drag: crate::controls::edit_source::OverlayDrag| {
                viewer.overlay_item(page, pos, drag)
            };
        let slots = crate::panels::timeline::drag::DragUi {
            hit_bin_rename: &hit_bin_rename,
            hit_bin_target: &hit_bin_target,
            hit_over_bins: &hit_over_bins,
            hit_over_source: &hit_over_source,
            hit_overlay_item: &hit_overlay_item,
            mark_split_menu: &mut mark_split_menu,
            clip_menu_ui: &mut clip_menu_ui,
            multicam_env: &multicam_env,
        };
        let env = crate::panels::timeline::drag::DragEnv {
            project: self.snap.project(),
            shown: None,
            snap: &self.snap,
            live: &self.live,
            page,
            layout_locked: self.pages.locked(),
            keys,
            subtitle_looks: &Vec::new,
            grade_key_times: None,
            has_source_timeline: self.snap.loaded_source_timeline().is_some(),
            stacked_active: self.stacked_active(),
            playheads: &self.snap.playheads,
            preview_mark: None,
            linked_request: &noop_linked,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let out = timeline.run_empty_pane_drag(&env, ui, &slots);
        self.timeline = timeline;
        let sheet_id = self.shown_sheet();
        self.apply_drag_out(&sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn run_drag(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        p: &Arc<Project>,
        layout: &crate::panels::timeline::Layout,
        now: std::time::Instant,
    ) {
        let keys = self.drag_keys_from(ui);
        let linked = self.linked_selection();
        let layering = self.layering();
        let page = self.desk.page;
        let two_viewers = self.two_viewers();
        let player = self.snap.player(PlayerId::Timeline);
        let multicam_env = crate::panels::timeline::multicam::MulticamEnv {
            project: Some(p.as_ref()),
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers,
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool.syncing(),
            bindings: &self.snap.bindings,
        };
        let mut isolation = |_ui: &mut egui::Ui,
                             _on: crate::controls::isolation::Isolate,
                             _a: Option<f64>,
                             _l: &str| { (false, Vec::new()) };
        let mut alpha_mode = |_ui: &mut egui::Ui, _m: &[vidcut_project::model::MediaId]| Vec::new();
        let mut clip_menu_ui = crate::panels::timeline::menus::ClipMenuUi {
            isolation: &mut isolation,
            alpha_mode: &mut alpha_mode,
        };
        let mut mark_split_menu = |_ui: &mut egui::Ui, _f: i64| {};
        let pool = &self.pool;
        let viewer = &self.viewer;
        let hit_bin_rename = |path: &str, pos: egui::Pos2| pool.bin_rename_to(path, pos);
        let hit_bin_target = |pos: egui::Pos2| pool.bin_target_at(pos);
        let hit_over_bins = |pos: egui::Pos2| pool.over_bins(pos);
        let hit_over_source = |pos: egui::Pos2| viewer.over_source(pos);
        let hit_overlay_item =
            |pos: egui::Pos2, drag: crate::controls::edit_source::OverlayDrag| {
                viewer.overlay_item(page, pos, drag)
            };
        let slots = crate::panels::timeline::drag::DragUi {
            hit_bin_rename: &hit_bin_rename,
            hit_bin_target: &hit_bin_target,
            hit_over_bins: &hit_over_bins,
            hit_over_source: &hit_over_source,
            hit_overlay_item: &hit_overlay_item,
            mark_split_menu: &mut mark_split_menu,
            clip_menu_ui: &mut clip_menu_ui,
            multicam_env: &multicam_env,
        };
        let linked_request = |mut r: Request| {
            if !linked {
                crate::controls::command::alone(&mut r);
            }
            if layering {
                layered(&mut r);
            }
            r
        };
        let stacked_active = self.stacked_active();
        let preview_mark = self.preview_mark(p, sheet_id);
        let env = crate::panels::timeline::drag::DragEnv {
            project: Some(p.as_ref()),
            shown: Some(p.as_ref()),
            snap: &self.snap,
            live: &self.live,
            page,
            layout_locked: self.pages.locked(),
            keys,
            subtitle_looks: &Vec::new,
            grade_key_times: None,
            has_source_timeline: self.snap.loaded_source_timeline().is_some(),
            stacked_active,
            playheads: &self.snap.playheads,
            preview_mark,
            linked_request: &linked_request,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let out = timeline.run_drag(&env, sheet_id, ui, p, layout, now, &slots);
        self.timeline = timeline;
        self.apply_drag_out(sheet_id, Some(ui.ctx()), out);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn wheel(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &crate::panels::timeline::Layout,
        now: std::time::Instant,
    ) {
        let seek = self.call_drag(Some(p), None, Default::default(), None, |tl, env| {
            tl.wheel(env, ui, resp, p, sheet_id, upper, layout, now)
        });
        if let Some((f, fast)) = seek {
            self.seek(PlayerId::Timeline, f, fast);
        }
    }

    pub(crate) fn end_swipe(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        if let Some((f, fast)) = self.timeline.end_swipe(ctx, now) {
            self.seek(PlayerId::Timeline, f, fast);
        }
    }

    pub(crate) fn clicks(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &crate::panels::timeline::Layout,
    ) {
        let project = self.project_shared();
        let linked = self.linked_selection();
        let layering = self.layering();
        let page = self.desk.page;
        let two_viewers = self.two_viewers();
        let player = self.snap.player(PlayerId::Timeline);
        let multicam_env = crate::panels::timeline::multicam::MulticamEnv {
            project: Some(p),
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers,
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool.syncing(),
            bindings: &self.snap.bindings,
        };
        let splits_marks = self.splits_marks();
        let stacked_active = self.stacked_active();
        let preview_mark = self
            .project()
            .and_then(|p| self.preview_mark(p, &p.open_sheet()));
        let inspector = std::cell::RefCell::new(&mut self.inspector);
        let subtitle_looks = || {
            inspector
                .borrow_mut()
                .looks(vidcut_settings::looks::LookKind::Subtitles)
                .to_vec()
        };
        let mut isolation = |ui: &mut egui::Ui,
                             on: crate::controls::isolation::Isolate,
                             amount: Option<f64>,
                             label: &str| {
            inspector.borrow_mut().isolation_mut().controls(
                project.as_deref(),
                sheet_id,
                ui,
                on,
                amount,
                label,
            )
        };
        let mut alpha_mode = |ui: &mut egui::Ui, media: &[vidcut_project::model::MediaId]| {
            self.pool.alpha_mode_menu(project.as_deref(), ui, media)
        };
        let mut clip_menu_ui = crate::panels::timeline::menus::ClipMenuUi {
            isolation: &mut isolation,
            alpha_mode: &mut alpha_mode,
        };
        let mut mark_split_choice = None;
        let snap_ref = &self.snap;
        let mut mark_split_menu = |ui: &mut egui::Ui, frame: i64| {
            if let Some((part, is_in)) = Self::mark_split_submenu(ui, snap_ref, splits_marks) {
                mark_split_choice = Some((part, is_in, frame));
            }
        };
        let viewer = &self.viewer;
        let hit_bin_rename = |_path: &str, _pos: egui::Pos2| None;
        let hit_bin_target = |_pos: egui::Pos2| None;
        let hit_over_bins = |_pos: egui::Pos2| false;
        let hit_over_source = |pos: egui::Pos2| viewer.over_source(pos);
        let hit_overlay_item =
            |pos: egui::Pos2, drag: crate::controls::edit_source::OverlayDrag| {
                viewer.overlay_item(page, pos, drag)
            };
        let mut slots = crate::panels::timeline::drag::DragUi {
            hit_bin_rename: &hit_bin_rename,
            hit_bin_target: &hit_bin_target,
            hit_over_bins: &hit_over_bins,
            hit_over_source: &hit_over_source,
            hit_overlay_item: &hit_overlay_item,
            mark_split_menu: &mut mark_split_menu,
            clip_menu_ui: &mut clip_menu_ui,
            multicam_env: &multicam_env,
        };
        let linked_request = |mut r: Request| {
            if !linked {
                crate::controls::command::alone(&mut r);
            }
            if layering {
                layered(&mut r);
            }
            r
        };
        let env = crate::panels::timeline::drag::DragEnv {
            project: Some(p),
            shown: Some(p),
            snap: &self.snap,
            live: &self.live,
            page,
            layout_locked: self.pages.locked(),
            keys: Default::default(),
            subtitle_looks: &subtitle_looks,
            grade_key_times: None,
            has_source_timeline: self.snap.loaded_source_timeline().is_some(),
            stacked_active,
            playheads: &self.snap.playheads,
            preview_mark,
            linked_request: &linked_request,
        };
        let mut timeline = std::mem::take(&mut self.timeline);
        let out = timeline.clicks(&env, ui, resp, p, sheet_id, upper, layout, &mut slots);
        self.timeline = timeline;
        if let Some((part, is_in, frame)) = mark_split_choice {
            self.mark_split_at(part, is_in, None, frame);
        }
        self.apply_drag_out(sheet_id, Some(ui.ctx()), out);
    }

    pub(crate) fn copy_line_keys(&mut self, sheet_id: &SheetId, cut: bool) -> bool {
        let project = self.project_shared();
        let (done, out) = self.call_drag(
            project.as_deref(),
            None,
            Default::default(),
            None,
            |tl, env| tl.copy_line_keys(env, sheet_id, cut),
        );
        self.apply_drag_out(sheet_id, None, out);
        done
    }

    pub(crate) fn paste_line_keys(&mut self, sheet_id: &SheetId) -> bool {
        let project = self.project_shared();
        let (done, out) = self.call_drag(
            project.as_deref(),
            None,
            Default::default(),
            None,
            |tl, env| tl.paste_line_keys(env, sheet_id),
        );
        self.apply_drag_out(sheet_id, None, out);
        done
    }

    pub(crate) fn delete_keys(&mut self, sheet_id: &SheetId) -> bool {
        let project = self.project_shared();
        let (done, out) = self.call_drag(
            project.as_deref(),
            None,
            Default::default(),
            None,
            |tl, env| tl.delete_keys(env, sheet_id),
        );
        self.apply_drag_out(sheet_id, None, out);
        done
    }

    pub(crate) fn step_keys(&mut self, sheet_id: &SheetId, dir: i64) {
        let shown = self.shown_project();
        let times = self.grade_key_times(sheet_id);
        let seek = self.call_drag(
            None,
            shown.as_deref(),
            Default::default(),
            times.as_deref(),
            |tl, env| tl.step_keys(env, sheet_id, dir),
        );
        if let Some((to, fast)) = seek {
            self.show_timeline();
            self.seek(PlayerId::Timeline, to, fast);
        }
    }

    pub(crate) fn fast_nudge(&self) -> i64 {
        crate::panels::timeline::TimelineView::fast_nudge(&self.snap)
    }

    pub(crate) fn linked_selection(&self) -> bool {
        self.timeline.linked_selection(self.desk.page)
    }

    pub(crate) fn layering(&self) -> bool {
        self.timeline.layering(self.desk.page)
    }

    pub(crate) fn look(&self) -> crate::panels::timeline::paint::Look {
        self.timeline.look(self.desk.page)
    }

    pub(crate) fn shown_project(&mut self) -> Option<Arc<Project>> {
        let project = self.project_shared();
        self.timeline.shown_project(project)
    }

    pub(crate) fn trim_ripple(&self) -> crate::panels::timeline::edits::Ripple {
        self.timeline.trim_ripple_on(self.desk.page)
    }

    pub(crate) fn timeline_least(
        &mut self,
        sheet_id: &SheetId,
        spacing: &egui::style::Spacing,
    ) -> Option<f32> {
        let project = self.project_shared();
        let tray = self.tray_height(sheet_id, spacing);
        self.timeline
            .timeline_least(self.desk.page, project, sheet_id, tray)
    }

    pub(crate) fn timeline_wanted(&mut self) -> Option<f32> {
        let project = self.project_shared();
        self.timeline.timeline_wanted(self.desk.page, project)
    }

    pub(crate) fn timeline_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let Some(p) = self.shown_project() else {
            return;
        };
        self.take_edit_only(ui);
        self.history_update(ui.ctx());
        self.timeline.prune_elastic(&p);
        self.clear_timing_dialog(ui.ctx());
        self.kept(ui, "timeline-toolbar", Arc::as_ptr(&p), |ws, ui| {
            ws.timeline_toolbar(ui, &p, sheet_id)
        });
        let full = ui.available_rect_before_wrap();
        if self.stacked_active() {
            self.stacked_timeline_body(sheet_id, ui, &p, full);
        } else {
            self.sync_stacked(&p);
            self.timeline_pane_body(sheet_id, ui, &p, full);
        }
        self.marker_window(ui.ctx());
        self.subclip_windows_tick(ui.ctx());
        self.compound_window_tick(ui.ctx());
        self.multicam_window_tick(ui.ctx());
        self.smart_switch_window_tick(ui.ctx());
        self.compound_tc_window_tick(ui.ctx());
        self.duration_window(ui.ctx());
        self.delete_track_window(sheet_id, ui.ctx());
        self.clear_automation_window(ui.ctx());
        self.fade_window(sheet_id, ui.ctx());
        self.speed_window(sheet_id, ui.ctx());
        self.section_list(sheet_id, ui);
        self.section_window(sheet_id, ui.ctx());
        self.silence_window(sheet_id, ui.ctx());
        self.normalize_window(ui.ctx());
        self.bus_format_window(sheet_id, ui.ctx());
        self.batch_fades_window(ui.ctx());
        self.compressor_window(ui.ctx());
        self.noise_window(sheet_id, ui.ctx());
        self.reverb_window(sheet_id, ui.ctx());
        self.plugin_window(sheet_id, ui.ctx());
        self.timeline.boring_window(ui.ctx());
        self.subtitle_windows(sheet_id, ui.ctx());
        self.title_tick(sheet_id);
        self.dynamic_tick(sheet_id, ui.ctx());
    }

    pub(crate) fn timeline_pane_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        full: egui::Rect,
    ) {
        profiling::function_scope!();
        let trimmed = self.trim_drawn(p, sheet_id);
        let history_shown = match trimmed {
            None => self.history_shown(),
            Some(_) => None,
        };
        let tray_height = self.tray_height(sheet_id, ui.spacing());
        let history_swallowed = self
            .dialogs
            .history_swallows(ui, full, history_shown.is_some());
        let history_marks = self.history_marks(ui.ctx());
        let hovered_media = match self.pool.hovered() {
            (_, Some(id)) | (Some(crate::controls::pool_types::PoolHover::Media(id, _)), None) => {
                Some(*id)
            }
            _ => None,
        };
        let dynamic_stopped = self.dynamic_stopped(sheet_id).is_some();
        let two_viewers = self.two_viewers();
        let pool_syncing = self.pool.syncing();
        let typing: Vec<(vidcut_project::model::CueId, String)> = self
            .text
            .typed_cues()
            .map(|(id, s)| (id, s.to_owned()))
            .collect();
        let typing_refs: Vec<(vidcut_project::model::CueId, &str)> =
            typing.iter().map(|(id, s)| (*id, s.as_str())).collect();
        let tiles = self.desk.tiles.take();
        let preview_mark = self.preview_mark(p, sheet_id);
        let mut timeline = std::mem::take(&mut self.timeline);
        let frame = {
            let recorded = |strip: vidcut_project::lookup::automation::Strip<'_>,
                            param: vidcut_project::automation::Param| {
                self.recording_points(p, strip, param)
            };
            let env = crate::panels::timeline::pane::PaneEnv {
                snap: &self.snap,
                live: &self.live,
                page: self.desk.page,
                trimmed,
                history_shown,
                history_swallowed,
                marks_focus: history_marks
                    .as_ref()
                    .filter(|m| m.focus)
                    .and_then(|m| m.lit.range),
                tray_height,
                tiles: tiles.as_deref(),
                hovered_media,
                typing: &typing_refs,
                dynamic_stopped,
                two_viewers,
                pool_syncing,
                preview_mark,
                recorded: &recorded,
            };
            let mut draw_marks = |painter: &egui::Painter,
                                  rows: &crate::panels::timeline::geometry::Rows,
                                  scale: &crate::panels::timeline::geometry::Scale,
                                  drawn: &Project,
                                  drawn_sheet: &SheetId| {
                if let Some(m) = &history_marks {
                    crate::panels::timeline::paint::marks(
                        painter,
                        rows,
                        scale,
                        drawn,
                        drawn_sheet,
                        m,
                    );
                }
            };
            timeline.pane_paint(&env, sheet_id, ui, p, full, &mut draw_marks)
        };
        self.timeline = timeline;
        self.desk.tiles = tiles;
        if let Some(to) = frame.scrollbar_seek {
            self.seek(PlayerId::Timeline, to, true);
        }
        let audio_page = self.desk.page == Page::Audio;
        let mut headers = ui.new_child(egui::UiBuilder::new().max_rect(frame.lower_rect));
        headers.set_clip_rect(frame.rows_clip.intersect(ui.clip_rect()));
        match audio_page {
            true => self.audio_headers(
                &mut headers,
                frame.lower_rect,
                &frame.layout.lower,
                &frame.p,
                sheet_id,
            ),
            false => {
                let shown = (Arc::as_ptr(&frame.p), frame.layout.lower.places());
                self.kept(&mut headers, "track-headers", shown, |ws, ui| {
                    ws.track_headers(
                        ui,
                        frame.lower_rect,
                        &frame.layout.lower,
                        &frame.p,
                        sheet_id,
                    )
                });
                let header = egui::Rect::from_min_max(
                    frame.lower_rect.min,
                    egui::pos2(frame.content.left() - 1.0, frame.lower_rect.bottom()),
                );
                self.track_dividers(&headers, header, &frame.layout.lower, &frame.p, sheet_id);
            }
        }
        self.timeline.row_scrollbar(ui, &frame.layout.lower);
        let upper_box = egui::Rect::from_min_max(
            frame.full.min,
            egui::pos2(frame.upper_rect.left() - 1.0, frame.upper_rect.bottom()),
        );
        let lower_box = egui::Rect::from_min_max(
            frame.lower_rect.min,
            egui::pos2(
                frame.content.left() - 1.0,
                frame.layout.lower_ruler.bottom(),
            ),
        );
        let mut boxes = ui.new_child(egui::UiBuilder::new().max_rect(frame.lower_rect));
        let shown = (Arc::as_ptr(&frame.p), frame.layout.upper.places());
        self.kept(&mut boxes, "timeline-boxes", shown, |ws, ui| {
            ws.timeline_boxes(
                ui,
                upper_box,
                lower_box,
                &frame.layout.upper,
                &frame.p,
                sheet_id,
            )
        });
        {
            let env = crate::panels::timeline::pane::PaneEnv {
                snap: &self.snap,
                live: &self.live,
                page: self.desk.page,
                trimmed: None,
                history_shown: None,
                history_swallowed,
                marks_focus: None,
                tray_height,
                tiles: None,
                hovered_media,
                typing: &[],
                dynamic_stopped,
                two_viewers,
                pool_syncing,
                preview_mark: self.preview_mark(&frame.p, sheet_id),
                recorded: &|_, _| None,
            };
            self.timeline.pane_hover(&env, &frame, sheet_id, ui);
        }
        let now = self.timeline.pane_now(ui);
        self.take_panel(ui, &frame.p, sheet_id, &frame.layout);
        let swallowed = frame.swallowed || self.timeline.has_takes();
        for (resp, is_upper) in [(&frame.upper_resp, true), (&frame.lower_resp, false)] {
            if swallowed {
                continue;
            }
            let striped = !is_upper
                && self.timeline.stripe_press(
                    ui,
                    resp,
                    &frame.p,
                    sheet_id,
                    &frame.layout.lower,
                    &frame.layout.lower_scale,
                );
            let automated = !is_upper
                && audio_page
                && self.automation_pointer(ui, resp, &frame.p, sheet_id, &frame.layout);
            let viewed =
                !is_upper && self.view_drag(ui, resp, &frame.p, sheet_id, &frame.layout, now);
            if resp.drag_started() && !striped && !automated && !viewed {
                self.start_drag(ui, &frame.p, sheet_id, is_upper, &frame.layout);
            }
            self.wheel(ui, resp, &frame.p, sheet_id, is_upper, &frame.layout, now);
            if !striped && !automated && !viewed {
                self.clicks(ui, resp, &frame.p, sheet_id, is_upper, &frame.layout);
            }
        }
        self.pointer_playhead(ui, &frame.p, sheet_id, &frame.layout);
        self.timeline
            .scroll_rows(ui, frame.rows_clip, &frame.layout.lower);
        self.end_swipe(ui.ctx(), now);
        self.run_drag(sheet_id, ui, &frame.p, &frame.layout, now);
        self.timeline
            .stripe_drag(ui, &frame.p, sheet_id, &frame.layout.lower_scale);
        {
            let env = crate::panels::timeline::pane::PaneEnv {
                snap: &self.snap,
                live: &self.live,
                page: self.desk.page,
                trimmed: None,
                history_shown: None,
                history_swallowed,
                marks_focus: None,
                tray_height,
                tiles: None,
                hovered_media,
                typing: &[],
                dynamic_stopped,
                two_viewers,
                pool_syncing,
                preview_mark: None,
                recorded: &|_, _| None,
            };
            self.timeline.pane_preview(&env, &frame, sheet_id, ui);
        }
        if let Some(rect) = frame.tray {
            let scale = frame.layout.lower_scale;
            let span = (
                scale.frame(frame.content.left()),
                scale.frame(frame.content.right()),
            );
            self.keyframe_tray(sheet_id, ui, rect, crate::panels::timeline::HEADER, span);
        }
        if let Some(rect) = frame.path_bar
            && let Some(req) = self.timeline.compound_path_bar(ui, rect, &frame.p)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn silence_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let env = crate::panels::timeline::tools::ToolsEnv {
            project: project.as_deref(),
            shown: None,
            snap: &self.snap,
            live: &self.live,
            page: self.desk.page,
            fps: project.as_ref().map_or(
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                |p| p.fps(),
            ),
            linked: true,
            ripple: crate::panels::timeline::edits::Ripple::default(),
            drawn_playhead: 0,
        };
        let out = self.timeline.silence_window(&env, sheet_id, ctx);
        self.apply_tools_out(out);
    }

    pub(crate) fn dynamic_way(
        &self,
    ) -> (
        crate::panels::timeline::tools::DynamicMode,
        bool,
        crate::panels::timeline::edits::Ripple,
    ) {
        let env = self.tools_env(None, None);
        self.timeline.dynamic_way(&env)
    }

    pub(crate) fn dynamic_target(
        &self,
        sheet_id: &SheetId,
    ) -> Option<crate::panels::timeline::tools::DynamicTarget> {
        let env = self.tools_env(self.project(), None);
        self.timeline.dynamic_target(&env, sheet_id)
    }

    fn call_tools<R>(
        &mut self,
        f: impl FnOnce(
            &mut crate::panels::timeline::TimelineView,
            &crate::panels::timeline::tools::ToolsEnv<'_>,
        ) -> R,
    ) -> R {
        let shown = self.shown_project();
        let project = self.project_shared();
        let fps = self.fps();
        let linked = self.linked_selection();
        let ripple = self.trim_ripple();
        let drawn_playhead = self.drawn_playhead();
        let mut timeline = std::mem::take(&mut self.timeline);
        let r = {
            let env = crate::panels::timeline::tools::ToolsEnv {
                project: project.as_deref(),
                shown,
                snap: &self.snap,
                live: &self.live,
                page: self.desk.page,
                fps,
                linked,
                ripple,
                drawn_playhead,
            };
            f(&mut timeline, &env)
        };
        self.timeline = timeline;
        r
    }

    pub(crate) fn toggle_dynamic(&mut self, sheet_id: &SheetId) {
        let out = self.call_tools(|tl, env| {
            let mut out = crate::panels::timeline::tools::ToolsOut::default();
            tl.toggle_dynamic(env, sheet_id, &mut out);
            out
        });
        self.apply_tools_out(out);
    }

    pub(crate) fn dynamic_trim_request(
        &mut self,
        sheet_id: &SheetId,
        r: crate::bridge::DynamicTrim,
        now: f64,
    ) {
        let out = self.call_tools(|tl, env| tl.dynamic_trim_request(env, sheet_id, r, now));
        self.apply_tools_out(out);
    }

    pub(crate) fn trim_drawn(&self, p: &Project, sheet_id: &SheetId) -> Option<(Project, i64)> {
        let env = self.tools_env(Some(p), None);
        self.timeline.trim_drawn(&env, p, sheet_id)
    }

    pub(crate) fn strip_drawn(&self, p: &Project, sheet_id: &SheetId) -> Option<(Project, i64)> {
        let env = self.tools_env(Some(p), None);
        self.timeline.strip_drawn(&env, p, sheet_id)
    }

    pub(crate) fn dynamic_stopped(&self, sheet_id: &SheetId) -> Option<&str> {
        let env = self.tools_env(self.project(), None);
        self.timeline.dynamic_stopped(&env, sheet_id)
    }

    pub(crate) fn dynamic_commit(&mut self, sheet_id: &SheetId) {
        let out = self.call_tools(|tl, env| {
            let mut out = crate::panels::timeline::tools::ToolsOut::default();
            tl.dynamic_commit(env, sheet_id, &mut out);
            out
        });
        self.apply_tools_out(out);
    }

    pub(crate) fn dynamic_jkl(
        &mut self,
        sheet_id: &SheetId,
        jkl: crate::controls::jkl::Jkl,
        now: f64,
    ) {
        let out = self.call_tools(|tl, env| tl.dynamic_jkl(env, sheet_id, jkl, now));
        self.apply_tools_out(out);
    }

    pub(crate) fn dynamic_keys(
        &mut self,
        sheet_id: &SheetId,
        fired: &crate::frame::shortcuts::Fired,
    ) {
        let keys = crate::panels::timeline::tools::DynamicKeys {
            stop: fired.struck(Action::Stop),
            play_or_stop: fired.pressed(Action::PlayOrStop),
        };
        let out = self.call_tools(|tl, env| tl.dynamic_keys(env, sheet_id, keys));
        self.apply_tools_out(out);
    }

    pub(crate) fn dynamic_tick(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let out = self.call_tools(|tl, env| tl.dynamic_tick(env, sheet_id, ctx));
        self.apply_tools_out(out);
    }

    pub(crate) fn trim_ripple_across(&self) -> bool {
        matches!(
            self.trim_ripple(),
            crate::panels::timeline::edits::Ripple::Across
        )
    }

    pub(crate) fn dynamic_running(&self) -> bool {
        self.timeline
            .dynamic()
            .is_some_and(crate::panels::timeline::tools::Dynamic::running)
    }

    pub(crate) fn dynamic_view_data(
        &mut self,
        sheet_id: &SheetId,
    ) -> Option<(
        Project,
        i64,
        crate::panels::viewer::trim_views::MultiviewView,
    )> {
        use crate::controls::edit_sel::first_clip;
        use crate::panels::timeline::tools::{DynamicTarget, dynamic_preview};
        use crate::panels::viewer::trim_views::{MultiviewView, four, two};
        let (target, p) = (self.dynamic_target(sheet_id)?, self.shown_project()?);
        let mut p = Project::clone(&p);
        let pending = self.timeline.dynamic().map_or(0, |d| d.pending);
        let mode = self.dynamic_way();
        let shown = *sheet_id;
        let at = dynamic_preview(&mut p, &shown, &target, mode, pending).ok()?;
        let view = match (&target, target.lead()) {
            (_, Some(e)) => MultiviewView::Cells(e.track, two(at)),
            (DynamicTarget::Edits(_), None) => MultiviewView::Whole(at),
            (DynamicTarget::Clips(ids), None) => {
                let c = first_clip(&p, &shown, ids)?;
                let track = vidcut_project::lookup::tracks::track_of_clip(&p, &shown, c.id)?;
                MultiviewView::Cells(track, four(c))
            }
        };
        Some((p, pending, view))
    }

    pub(crate) fn overlay_drop(
        &mut self,
        sheet_id: &SheetId,
        item: usize,
        drag: crate::controls::edit_source::OverlayDrag,
    ) {
        if let Some((method, items)) = crate::panels::viewer::edit_viewers::overlay_drop_action(
            item,
            drag,
            self.snap.source_at(),
            |m| self.backtimed(m),
            self.project(),
        ) {
            self.edit_from(sheet_id, method, items);
        }
    }

    pub(crate) fn edit_overlay(&self, ctx: &eframe::egui::Context) {
        let drag = self.timeline_overlay_drag();
        self.viewer.edit_overlay(ctx, self.desk.page, drag);
    }

    pub(crate) fn edit_viewers(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.viewer.clear_edit_areas();
        if !self.two_viewers()
            || (self.snap.trim_editor_single_viewer && self.trim_editor_edit().is_some())
        {
            self.viewer_panel(sheet_id, ui);
            return;
        }
        let all = ui.available_rect_before_wrap();
        let (active, other, idle) = crate::panels::viewer::ViewerUi::split_edit_viewers(
            all,
            self.snap.viewer,
            self.snap.last_source,
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(active).id_salt("active"));
        self.viewer_panel(sheet_id, &mut child);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(other).id_salt("idle"));
        match self.multicam_in_source() {
            true => self.multicam_source(sheet_id, &mut child),
            false => self.idle_viewer(sheet_id, &mut child, idle, other),
        }
        ui.allocate_rect(all, eframe::egui::Sense::hover());
    }

    pub(crate) fn idle_viewer(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        mode: ViewerMode,
        rect: eframe::egui::Rect,
    ) {
        profiling::function_scope!();
        let real = self.snap.clone();
        let typing = self.viewer.take_typing();
        self.snap = Arc::new(crate::bridge::Snapshot {
            viewer: mode,
            ..(*real).clone()
        });
        self.viewer_body(sheet_id, ui, true);
        self.snap = real;
        self.viewer.restore_typing(typing);
        let hit = ui.interact(
            rect,
            ui.scope_id().with("wake"),
            eframe::egui::Sense::click_and_drag(),
        );
        if hit.hovered() && ui.input(|i| i.pointer.any_pressed()) {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(mode),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn multiview(
        &mut self,
        shift: bool,
    ) -> Option<crate::panels::viewer::trim_views::Multiview> {
        use crate::controls::edit_sel::first_clip;
        use crate::panels::timeline::edits;
        use crate::panels::timeline::gesture::Gesture;
        use crate::panels::viewer::trim_views::{
            Multiview, MultiviewView, at_edit, four, picture_track,
        };
        if self.desk.page != Page::Edit || !self.timeline.options().multiview || shift {
            return None;
        }
        let p = self.shown_project()?;
        let d = self.timeline.drag()?;
        if !matches!(
            d.drag.gesture,
            Gesture::Edits { .. }
                | Gesture::Trim { .. }
                | Gesture::Roll { .. }
                | Gesture::Slip { .. }
                | Gesture::Slide { .. }
        ) {
            return None;
        }
        let q = match (&d.drag.gesture, &d.preview.request) {
            (Gesture::Edits { .. }, _) => d
                .preview
                .moved(&p, &p.open_sheet())
                .unwrap_or_else(|| Project::clone(&p)),
            (_, Some(r)) => {
                let mut q = Project::clone(&p);
                bridge::ask()
                    .preview(&mut q, std::slice::from_ref(r))
                    .ok()?;
                q
            }
            (_, None) => Project::clone(&p),
        };
        let view = match &d.drag.gesture {
            Gesture::Trim {
                clip,
                edge,
                ripple: edits::Ripple::Across,
                ..
            } => {
                let c = q.clip(&q.open_sheet(), *clip)?;
                let at = match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end(),
                };
                at_edit(picture_track(&q, &q.open_sheet(), *clip), at)
            }
            Gesture::Trim { clip, edge, .. } => {
                let c = q.clip(&q.open_sheet(), *clip)?;
                MultiviewView::Whole(match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end() - 1,
                })
            }
            Gesture::Roll { outgoing, .. } => at_edit(
                picture_track(&q, &q.open_sheet(), *outgoing),
                q.clip(&q.open_sheet(), *outgoing)?.end(),
            ),
            Gesture::Edits { lead, .. } => {
                let at = edits::moved(&d.preview.trims, &q, &q.open_sheet())
                    .into_iter()
                    .find(|(was, _)| was == lead)
                    .map_or(lead.at, |(_, now)| now.at);
                let picture = q
                    .tracks(&q.open_sheet())
                    .by_id(lead.track)
                    .filter(|t| t.kind == vidcut_project::model::TrackKind::Video)
                    .map(|t| t.id);
                at_edit(picture, at)
            }
            Gesture::Slip { clips } => {
                let c = first_clip(&q, &q.open_sheet(), clips)?;
                MultiviewView::Cells(picture_track(&q, &q.open_sheet(), c.id)?, four(c))
            }
            Gesture::Slide { clip, .. } => MultiviewView::Cells(
                picture_track(&q, &q.open_sheet(), *clip)?,
                four(q.clip(&q.open_sheet(), *clip)?),
            ),
            _ => return None,
        };
        Some(Multiview { project: q, view })
    }

    pub(crate) fn multiview_view(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: eframe::egui::Rect,
        m: &crate::panels::viewer::trim_views::Multiview,
    ) {
        use crate::panels::viewer::TwoUpMode;
        use crate::panels::viewer::trim_views::MultiviewView;
        match &m.view {
            MultiviewView::Cells(track, cells) => {
                self.draw_two_up(
                    ui,
                    area,
                    &m.project,
                    sheet_id,
                    *track,
                    TwoUpMode::Multiview,
                    cells,
                );
            }
            MultiviewView::Whole(at) => self.draw_whole(ui, area, &m.project, sheet_id, *at),
        }
        ui.add_space(4.0);
        self.clip_edge_hint(sheet_id, ui);
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }

    pub(crate) fn edit_trim_editor(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: eframe::egui::Rect,
        e: crate::controls::edit_sel::EditSel,
    ) {
        use crate::controls::edit_sel::ends;
        use crate::panels::viewer::TwoUpMode;
        use crate::panels::viewer::trim_views::{IN, OUT};
        let Some(p) = self.shown_project() else {
            return;
        };
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.timeline.set_edit(None);
            return;
        }
        let dragged = self.strip_drawn(&p, sheet_id);
        let (out, inc) = ends(&p, sheet_id, e);
        let anchored = self.anchored(e.track, (out, inc));
        let fast = self.fast_nudge();
        let pictures = crate::panels::viewer::ViewerUi::trim_editor_pictures(area);
        let (drawn, at) = match &dragged {
            Some((q, at)) => (q, *at),
            None => (&*p, e.at),
        };
        self.draw_two_up(
            ui,
            pictures,
            drawn,
            sheet_id,
            e.track,
            TwoUpMode::TrimEditor,
            &[(at - 1, OUT), (at, IN)],
        );
        let handles =
            crate::panels::viewer::ViewerUi::trim_editor_handles(ui, pictures, &p, sheet_id, e);
        let held = self.trim_held(ui, &p, sheet_id, e, &handles);
        let res = crate::panels::viewer::ViewerUi::trim_editor_bar(
            ui, pictures, &p, sheet_id, e, anchored, fast, held,
        );
        if res.close {
            self.timeline.set_edit(None);
            return;
        }
        if let Some((side, by)) = res.nudge {
            self.nudge_edit(sheet_id, side, by);
        }
        if res.add_transition {
            self.send_request(Request::Edit(vidcut_commands::EditCommand::EditDissolve(
                self.dissolve_target(),
            )));
        }
        self.trim_dropped(sheet_id, e, res.held);
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }

    pub(crate) fn stored_title(
        &self,
        sheet_id: &SheetId,
        clip: ClipId,
    ) -> Option<vidcut_project::model::Title> {
        crate::panels::viewer::ViewerUi::stored_title(self.project(), sheet_id, clip)
    }

    pub(crate) fn title_landing(
        &mut self,
        sheet_id: &SheetId,
        clip: ClipId,
        to: &vidcut_project::model::Title,
    ) {
        let p = self.project_shared();
        self.viewer.title_landing(p.as_deref(), sheet_id, clip, to);
    }

    pub(crate) fn sync_title_preview(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let fonts_arc = self.fonts();
        let fonts = || fonts_arc.clone();
        let env = crate::panels::viewer::onscreen::TitleEnv {
            project: project.as_ref(),
            at: self.snap.player(PlayerId::Timeline).position,
            viewer: self.snap.viewer,
            selected_clips: &self.snap.selection.clips,
            fonts: &fonts,
            title_dialog_preview: self.inspector.title_dialog().and_then(|d| d.previewing()),
            title_dialog_text: self
                .inspector
                .title_dialog()
                .map(|d| (d.clip(), d.text().to_string())),
        };
        if let Some(wanted) = self.viewer.sync_title_preview(&env, sheet_id) {
            self.live.preview(crate::bridge::Preview::Title(wanted));
        }
    }

    pub(crate) fn title_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: eframe::egui::Rect,
    ) {
        let project = self.project_shared();
        let fonts_arc = self.fonts();
        let fonts = || fonts_arc.clone();
        let at = self.snap.player(PlayerId::Timeline).position;
        let viewer_mode = self.snap.viewer;
        let begin = {
            let env = crate::panels::viewer::onscreen::TitleEnv {
                project: project.as_ref(),
                at,
                viewer: viewer_mode,
                selected_clips: &self.snap.selection.clips,
                fonts: &fonts,
                title_dialog_preview: self.inspector.title_dialog().and_then(|d| d.previewing()),
                title_dialog_text: self
                    .inspector
                    .title_dialog()
                    .map(|d| (d.clip(), d.text().to_string())),
            };
            self.viewer
                .title_controls_begin(&env, sheet_id, ui, resp, picture)
        };
        for r in begin.send.iter().cloned() {
            self.send_request(r);
        }
        if let Some((clip, title)) = &begin.title_placed {
            self.inspector.title_placed(*clip, title);
        }
        if let Some((id, focus)) = begin.show_title {
            self.show_title(sheet_id, id, focus);
        }
        let typed = {
            let env = crate::panels::viewer::onscreen::TitleEnv {
                project: project.as_ref(),
                at,
                viewer: viewer_mode,
                selected_clips: &self.snap.selection.clips,
                fonts: &fonts,
                title_dialog_preview: self.inspector.title_dialog().and_then(|d| d.previewing()),
                title_dialog_text: self
                    .inspector
                    .title_dialog()
                    .map(|d| (d.clip(), d.text().to_string())),
            };
            self.viewer.title_controls_type(&env, ui, &begin, picture)
        };
        if let Some(t) = typed.retype_title {
            self.retype_title(sheet_id, t);
        }
        if let Some(passed) = typed.commit_title_form {
            self.commit_title_form(sheet_id, passed);
        }
        let preview = {
            let env = crate::panels::viewer::onscreen::TitleEnv {
                project: project.as_ref(),
                at,
                viewer: viewer_mode,
                selected_clips: &self.snap.selection.clips,
                fonts: &fonts,
                title_dialog_preview: self.inspector.title_dialog().and_then(|d| d.previewing()),
                title_dialog_text: self
                    .inspector
                    .title_dialog()
                    .map(|d| (d.clip(), d.text().to_string())),
            };
            self.viewer.title_controls_finish(
                &env,
                sheet_id,
                ui,
                resp,
                picture,
                begin,
                typed.pending,
            )
        };
        if let Some(wanted) = preview {
            self.live.preview(crate::bridge::Preview::Title(wanted));
        }
    }

    pub(crate) fn type_title_text(&mut self, sheet_id: &SheetId) -> Result<(), String> {
        let project = self.project_shared();
        let fonts_arc = self.fonts();
        let fonts = || fonts_arc.clone();
        let id = {
            let env = crate::panels::viewer::onscreen::TitleEnv {
                project: project.as_ref(),
                at: self.snap.player(PlayerId::Timeline).position,
                viewer: self.snap.viewer,
                selected_clips: &self.snap.selection.clips,
                fonts: &fonts,
                title_dialog_preview: None,
                title_dialog_text: None,
            };
            self.viewer.type_title_text(&env, sheet_id)?
        };
        self.show_title(sheet_id, id, false);
        Ok(())
    }

    pub(crate) fn stop_title_text(&mut self, sheet_id: &SheetId) {
        if let Some(passed) = self.viewer.stop_title_text() {
            self.commit_title_form(sheet_id, passed);
        }
    }

    fn apply_placing_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::viewer::placing::PlacingOut,
    ) {
        for (reqs, label) in out.send {
            if reqs.len() == 1 && label.is_none() {
                if let Some(r) = reqs.into_iter().next() {
                    self.send_request(r);
                }
            } else {
                self.send_requests(reqs, label);
            }
        }
        if out.leave_transform_tools {
            self.inspector.leave_transform_tools();
        }
        if out.open_speed_dialog {
            self.open_speed_dialog(sheet_id);
        }
        if out.show_reframe_tool {
            self.show_reframe_tool(sheet_id);
        }
        if out.settle_inspector {
            self.settle_inspector(sheet_id);
        }
        if let Some(shown) = out.preview_pictures {
            self.live.preview(crate::bridge::Preview::Pictures(shown));
        }
        if let Some(grade) = out.preview_grade {
            self.live.preview(crate::bridge::Preview::Grade(grade));
        }
    }

    fn with_placing_env<R>(
        &mut self,
        f: impl FnOnce(
            &mut crate::panels::viewer::ViewerUi,
            &crate::panels::viewer::placing::PlacingEnv<'_>,
        ) -> R,
    ) -> R {
        let project = self.project_shared();
        let dropped = self.dropped();
        let zoom_tool = self.viewer.zoom_tool();
        let graded_wanted = self.graded_wanted();
        let timeline_grade_wanted = self.timeline_grade_wanted();
        let Workspace {
            viewer,
            inspector,
            snap,
            desk,
            ..
        } = self;
        let inspector_wanted = |sid: &SheetId| {
            let env = crate::panels::inspector::actions::ActionsEnv {
                project: project.as_ref(),
                page: desk.page,
                timeline_pos: snap.timeline.position,
                selected_clips: &snap.selection.clips,
                selected_cues: &snap.selection.cues,
                wanted: &[],
                dropped,
                zoom_tool,
            };
            inspector.inspector_wanted(sid, &env)
        };
        let with_group =
            |sid: &SheetId, (id, mut picture): (ClipId, vidcut_project::model::Picture)| {
                if let Some((p, g)) = project.as_deref().and_then(|p| {
                    Some((p, vidcut_project::grade::acting(p, p.clip(sid, id)?.clip)?))
                }) {
                    let own = picture.grade.take();
                    let side = |side| vidcut_project::grade::side_shown(p, g, side, p.fps());
                    let post = side(vidcut_project::grade::GroupGrade::Post);
                    picture.grade = vidcut_project::grade::around(
                        None,
                        own.as_ref(),
                        post.as_deref(),
                        p.frame_size(),
                    );
                    picture.pre_clip_grade = side(vidcut_project::grade::GroupGrade::Pre)
                        .map(std::borrow::Cow::into_owned);
                }
                (id, picture)
            };
        let grade_frame = |sid: &SheetId, of: &vidcut_project::lookup::grade::GradeOf| {
            let at = snap.timeline.position;
            match of.clip() {
                Some(id) => project
                    .as_deref()
                    .and_then(|p| p.clip(sid, id))
                    .map_or(at, |c| c.content_at(at)),
                None => at,
            }
        };
        let env = crate::panels::viewer::placing::PlacingEnv {
            project: project.as_ref(),
            at: snap.timeline.position,
            selected_clips: &snap.selection.clips,
            page: desk.page,
            bindings: &snap.bindings,
            inspector_wanted: &inspector_wanted,
            graded_wanted,
            timeline_grade_wanted,
            with_group: &with_group,
            grade_frame: &grade_frame,
        };
        f(viewer, &env)
    }

    pub(crate) fn picture_wanted(
        &self,
        sheet_id: &SheetId,
    ) -> Vec<(ClipId, vidcut_project::model::Picture)> {
        let project = self.project_shared();
        let inspector_wanted = |sid: &SheetId| self.inspector_wanted(sid);
        let with_group = |sid: &SheetId, w| self.with_group(sid, w);
        let grade_frame =
            |sid: &SheetId, of: &vidcut_project::lookup::grade::GradeOf| self.grade_frame(sid, of);
        let env = crate::panels::viewer::placing::PlacingEnv {
            project: project.as_ref(),
            at: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            page: self.desk.page,
            bindings: &self.snap.bindings,
            inspector_wanted: &inspector_wanted,
            graded_wanted: self.graded_wanted(),
            timeline_grade_wanted: self.timeline_grade_wanted(),
            with_group: &with_group,
            grade_frame: &grade_frame,
        };
        self.viewer.picture_wanted(&env, sheet_id)
    }

    pub(crate) fn sync_picture_preview(&mut self, sheet_id: &SheetId) {
        let out = self.with_placing_env(|viewer, env| viewer.sync_picture_preview(env, sheet_id));
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn sync_grade_preview(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let grade = self.timeline_grade_wanted();
        let inspector_wanted = |_sid: &SheetId| Vec::new();
        let with_group = |_sid: &SheetId, w| w;
        let grade_frame = |_sid: &SheetId, _of: &vidcut_project::lookup::grade::GradeOf| 0;
        let env = crate::panels::viewer::placing::PlacingEnv {
            project: project.as_ref(),
            at: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            page: self.desk.page,
            bindings: &self.snap.bindings,
            inspector_wanted: &inspector_wanted,
            graded_wanted: None,
            timeline_grade_wanted: grade,
            with_group: &with_group,
            grade_frame: &grade_frame,
        };
        if let Some(gr) = self.viewer.sync_grade_preview(&env, sheet_id) {
            self.live.preview(crate::bridge::Preview::Grade(gr));
        }
    }

    pub(crate) fn path_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let p = self.project_shared();
        let (shown, req) = self.viewer.path_menu(p.as_deref(), sheet_id, ui);
        if let Some(r) = req {
            self.send_request(r);
        }
        shown
    }

    pub(crate) fn end_picture_wheel(&mut self, sheet_id: &SheetId) {
        let p = self.project_shared();
        let out =
            self.viewer
                .end_picture_wheel(p.as_deref(), self.snap.timeline.position, sheet_id);
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn settle_picture_wheel(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let out =
            self.with_placing_env(|viewer, env| viewer.settle_picture_wheel(env, sheet_id, ctx));
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn picture_tool(&mut self, sheet_id: &SheetId, tool: PictureTool) {
        let req = self.with_placing_env(|viewer, env| viewer.picture_tool(env, sheet_id, tool));
        if let Some(r) = req {
            self.send_request(r);
        }
    }

    pub(crate) fn show_picture_tool(&mut self, sheet_id: &SheetId, tool: PictureTool) {
        let req =
            self.with_placing_env(|viewer, env| viewer.show_picture_tool(env, sheet_id, tool));
        if let Some(r) = req {
            self.send_request(r);
        }
    }

    pub(crate) fn show_speed_tool(&mut self, sheet_id: &SheetId) {
        let req = self.with_placing_env(|viewer, env| viewer.show_speed_tool(env, sheet_id));
        if let Some(r) = req {
            self.send_request(r);
        }
    }

    pub(crate) fn show_color_tool(&mut self, sheet_id: &SheetId) {
        let req = self.with_placing_env(|viewer, env| viewer.show_color_tool(env, sheet_id));
        if let Some(r) = req {
            self.send_request(r);
        }
    }

    pub(crate) fn viewer_overlay(&mut self, sheet_id: &SheetId, on: Option<bool>) {
        let out = self.with_placing_env(|viewer, env| viewer.viewer_overlay(env, sheet_id, on));
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn viewer_overlay_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let out =
            self.with_placing_env(|viewer, env| viewer.viewer_overlay_menu(env, sheet_id, ui));
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn select_shown(&mut self, sheet_id: &SheetId) {
        let req = self.with_placing_env(|viewer, env| viewer.select_shown(env, sheet_id));
        if let Some(r) = req {
            self.send_request(r);
        }
    }

    pub(crate) fn picture_tools_row(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let (out, rest) =
            self.with_placing_env(|viewer, env| viewer.picture_tools_row_begin(env, sheet_id, ui));
        self.apply_placing_out(sheet_id, out);
        let Some(crate::panels::viewer::placing::ToolsRowRest {
            clip_id,
            pic,
            found,
            tool,
        }) = rest
        else {
            return;
        };
        let Some(tool) = tool else {
            self.speed_tools(sheet_id, ui, clip_id);
            return;
        };
        if tool == PictureTool::Transform {
            self.transform_tools(sheet_id, ui, clip_id);
        }
        let p = self.project_shared();
        let out = self.viewer.picture_tools_row_end(
            p.as_deref(),
            self.snap.timeline.position,
            sheet_id,
            ui,
            clip_id,
            &pic,
            found,
            tool,
        );
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn window_framing(
        &self,
        sheet_id: &SheetId,
        of: &vidcut_project::lookup::grade::GradeOf,
        picture: eframe::egui::Rect,
    ) -> Option<crate::controls::framing::Framing> {
        crate::panels::viewer::ViewerUi::window_framing(
            self.project(),
            self.snap.timeline.position,
            sheet_id,
            of,
            picture,
        )
    }

    pub(crate) fn picture_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: eframe::egui::Rect,
    ) -> bool {
        let (busy, out) = self.with_placing_env(|viewer, env| {
            viewer.picture_controls(env, sheet_id, ui, resp, picture)
        });
        self.apply_placing_out(sheet_id, out);
        busy
    }

    pub(crate) fn trigger_change_speed(&mut self, sheet_id: &SheetId) {
        let out = self.with_placing_env(|viewer, env| viewer.trigger_change_speed(env, sheet_id));
        self.apply_placing_out(sheet_id, out);
    }

    pub(crate) fn timeline_overlay_drag(
        &self,
    ) -> Option<crate::controls::edit_source::OverlayDrag> {
        let d = self.timeline.drag()?;
        crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture)
    }

    pub(crate) fn fit_row<T: Copy + PartialEq>(
        &mut self,
        ui: &mut egui::Ui,
        row: crate::controls::row::Row<T>,
        draw: impl FnMut(&mut Self, &mut egui::Ui, T) -> egui::Response,
    ) {
        crate::controls::row::fit_row(self, ui, row, draw);
    }

    pub(crate) fn kept(
        &mut self,
        ui: &mut egui::Ui,
        name: &'static str,
        own: impl std::hash::Hash,
        draw: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        crate::controls::kept::kept_in(
            self,
            |ws| &mut ws.desk.kept,
            |ws| (&mut ws.desk.kept, ws.desk.tiles.as_deref()),
            ui,
            name,
            own,
            draw,
        );
    }

    pub(crate) fn luts_frame(&mut self) {
        if self.library.luts_frame(&self.snap, &self.live)
            && let (Some(tiles), Some(p)) = (&mut self.desk.tiles, self.snap.project())
        {
            tiles.check_luts(p);
        }
    }

    pub(crate) fn update_luts(&mut self) {
        self.library.update_luts(&self.live);
    }

    pub(crate) fn monitor_luts(&self) -> [Option<PathBuf>; 2] {
        crate::panels::library::LibraryUi::monitor_luts(&self.snap, self.desk.page)
    }

    pub(crate) fn open_lut_folder(&mut self) {
        if let Some(err) = crate::panels::library::LibraryUi::open_lut_folder(&self.live) {
            self.say(err);
        }
    }

    pub(crate) fn new(live: bridge::Bridge) -> Self {
        let options = crate::panels::timeline::load_options();
        let offline_compare = options.offline_compare;
        let prefs = crate::bridge::ask().preferences().unwrap_or_default();
        let tiles = bridge::ask().strips(&prefs.thumbnails);
        let snap = live.snapshot();
        let (pages, preset) = crate::pages::PagesUi::new(&prefs.appearance, snap.layout_prefs_rev);
        let mut ws = Self {
            snap,
            live,
            desk: crate::frame::desk::Desk::new(tiles),
            timeline: TimelineView::new(options),
            viewer: crate::panels::viewer::ViewerUi::new(offline_compare),
            pool: crate::panels::pool::PoolUi::load(),
            library: Default::default(),
            inspector: Default::default(),
            text: Default::default(),
            color: Default::default(),
            keys: Default::default(),
            sound: crate::panels::sound::SoundUi::load(),
            export: Default::default(),
            pages,
            dialogs: crate::frame::dialogs::DialogsUi::load(),
        };
        if let Some(preset) = preset {
            let sheet_id = ws.shown_sheet();
            ws.apply_layout(&sheet_id, &preset, false);
        }
        ws
    }

    pub(crate) fn project_folder(&self) -> Option<PathBuf> {
        self.snap
            .project
            .as_ref()
            .and_then(|p| p.path.parent().map(Path::to_path_buf))
            .filter(|d| !d.as_os_str().is_empty())
    }

    pub(crate) fn show_panel(
        &mut self,
        sheet_id: &SheetId,
        panel: vidcut_commands::GuiPanel,
        ctx: &egui::Context,
    ) {
        use vidcut_commands::GuiPanel;
        if self.project().is_none()
            && matches!(
                panel,
                GuiPanel::QuickExport
                    | GuiPanel::Mixer
                    | GuiPanel::SelectTool
                    | GuiPanel::EffectsSearch
            )
        {
            return;
        }
        if self.pages.set_open(self.desk.page, panel, true) || self.dialogs.open(panel) {
            return;
        }
        match panel {
            GuiPanel::QuickExport => self.open_quick_export(ctx),
            GuiPanel::Jobs => self.export.open_jobs(),
            GuiPanel::BusFormat => self.open_bus_format(),
            GuiPanel::BusAssign => {
                let _ = self.open_bus_assign();
            }
            GuiPanel::VcaAssign => {
                let _ = self.open_vca_assign();
            }
            GuiPanel::Preferences => self.open_preferences(ctx),
            GuiPanel::CommandPalette => self.open_palette(ctx),
            GuiPanel::Transcription => self.text.open_transcription(),
            GuiPanel::Voices => self.text.open_voices(&self.live, ctx),
            GuiPanel::Media => self.desk.left = LeftTab::Pool,
            GuiPanel::SyncBin => {
                self.desk.left = LeftTab::SyncBin;
                self.show_timeline();
            }
            GuiPanel::SyncClips => self.open_sync_clips(ctx),
            GuiPanel::Transitions => self.desk.left = LeftTab::Transitions,
            GuiPanel::Titles => self.desk.left = LeftTab::Titles,
            GuiPanel::Effects => {
                self.desk.left = LeftTab::Effects;
                self.library.show_effects(EffectsTab::Video);
            }
            GuiPanel::Generators => {
                self.desk.left = LeftTab::Effects;
                self.library.show_effects(EffectsTab::Generators);
            }
            GuiPanel::Inspector => self.desk.left = LeftTab::Inspector,
            GuiPanel::Keyframes => self.desk.left = LeftTab::Keyframes,
            GuiPanel::Metadata => self.pool.show_metadata_strip(true),
            GuiPanel::ClipInfo => self.pool.open_clip_info(None),
            GuiPanel::ManageRenderCache => self.open_cache_manager(ctx),
            GuiPanel::MediaStorage => self.export.open_media_storage(self.export_folder(), None),
            GuiPanel::Transform => self.show_picture_tool(sheet_id, PictureTool::Transform),
            GuiPanel::Crop => self.show_picture_tool(sheet_id, PictureTool::Crop),
            GuiPanel::DynamicZoom => self.show_picture_tool(sheet_id, PictureTool::DynamicZoom),
            GuiPanel::SpeedTool => self.show_speed_tool(sheet_id),
            GuiPanel::ColorTool => self.show_color_tool(sheet_id),
            GuiPanel::SmartReframe => self.show_reframe_tool(sheet_id),
            GuiPanel::EffectsOverlay => self.viewer.show_effects_overlay(),
            GuiPanel::Tools => self.viewer.show_tools(),
            GuiPanel::TitleText => {
                if let Err(e) = self.type_title_text(sheet_id) {
                    self.say(format!("Title Text: {e}"));
                }
            }
            GuiPanel::TextPlusText => {
                if let Err(e) = self.type_text_plus_text(sheet_id) {
                    self.say(format!("Text+: {e}"));
                }
            }
            GuiPanel::SelectTool => self.open_select_tool(sheet_id),
            GuiPanel::EffectsSearch => self.open_effects_search(),
            _ => {}
        }
    }

    pub(crate) fn gui_change(
        &mut self,
        sheet_id: &SheetId,
        changes: Vec<bridge::GuiChange>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        use vidcut_commands::GuiPanel;
        for change in changes {
            let left = (self.color.change(change))
                .and_then(|c| self.export.change(c))
                .and_then(|c| self.sound.change(c))
                .and_then(|c| self.timeline.change(c))
                .and_then(|c| self.pages.change(c));
            let Some(change) = left else {
                continue;
            };
            match change {
                bridge::GuiChange::Target(t) => {
                    if let Some(p) = self.project_shared()
                        && let Some(tr) = p.tracks(sheet_id).by_id(t)
                    {
                        self.timeline.set_target(sheet_id, tr);
                    }
                }
                bridge::GuiChange::SelectEdit {
                    near,
                    track,
                    side,
                    add,
                } => self.select_edit(near, track, side.into(), add)?,
                bridge::GuiChange::EditSide(side) => self.set_edit_side(side.into())?,
                bridge::GuiChange::Timeline(o, heights) => {
                    self.set_timeline_options(sheet_id, &o, &heights)?
                }
                bridge::GuiChange::Show(GuiPanel::QuickExport | GuiPanel::Mixer)
                    if self.project().is_none() =>
                {
                    return Err("Open a project first".into());
                }
                bridge::GuiChange::Show(GuiPanel::Meters)
                | bridge::GuiChange::Close(GuiPanel::Meters)
                    if self.desk.page != Page::Audio =>
                {
                    return Err("The meters are on the Audio page".into());
                }
                bridge::GuiChange::Show(
                    GuiPanel::SourceViewer | GuiPanel::AudioTrack | GuiPanel::Offline,
                )
                | bridge::GuiChange::Close(
                    GuiPanel::SourceViewer | GuiPanel::AudioTrack | GuiPanel::Offline,
                ) if self.desk.page != Page::Edit => {
                    return Err("The Source Viewer is on the Edit page".into());
                }
                bridge::GuiChange::Show(GuiPanel::AudioTrack) if !self.two_viewers() => {
                    return Err("The Audio Track mode needs the Source Viewer".into());
                }
                bridge::GuiChange::Show(GuiPanel::Offline) if !self.two_viewers() => {
                    return Err("The Offline mode needs the Source Viewer".into());
                }
                bridge::GuiChange::Show(GuiPanel::KeyframeWindow)
                | bridge::GuiChange::Close(GuiPanel::KeyframeWindow)
                    if self.desk.page != Page::Edit =>
                {
                    return Err("The Keyframe Editor window is on the Edit page".into());
                }
                bridge::GuiChange::Show(
                    GuiPanel::AudioTransitions
                    | GuiPanel::EffectsLibrary
                    | GuiPanel::EditIndex
                    | GuiPanel::TrackIndex
                    | GuiPanel::MarkerIndex,
                )
                | bridge::GuiChange::Close(
                    GuiPanel::AudioTransitions
                    | GuiPanel::EffectsLibrary
                    | GuiPanel::EditIndex
                    | GuiPanel::TrackIndex
                    | GuiPanel::MarkerIndex,
                ) if self.desk.page != Page::Edit => {
                    return Err("The Effects Library and the Index are on the Edit page".into());
                }
                bridge::GuiChange::AudioZoom(seconds) => self.viewer.set_audio_zoom(seconds)?,
                bridge::GuiChange::Workspace(s) => self.set_screens(s, ctx)?,
                bridge::GuiChange::Show(GuiPanel::TitleText) => self.type_title_text(sheet_id)?,
                bridge::GuiChange::Show(GuiPanel::TextPlusText) => {
                    self.type_text_plus_text(sheet_id)?
                }
                bridge::GuiChange::Show(GuiPanel::BusAssign) => self.open_bus_assign()?,
                bridge::GuiChange::Show(GuiPanel::VcaAssign) => self.open_vca_assign()?,
                bridge::GuiChange::Show(panel) => self.show_panel(sheet_id, panel, ctx),
                bridge::GuiChange::InspectTrack(track) => {
                    self.inspect_audio_track(sheet_id, track, ctx)?
                }
                bridge::GuiChange::Equalizer(track) => self.open_track_equalizer(track)?,
                bridge::GuiChange::Dynamics(track) => self.open_track_dynamics(track)?,
                bridge::GuiChange::PathSettings(track) => self.open_path_settings(track)?,
                bridge::GuiChange::BusSends(track) => self.open_bus_sends(track)?,
                bridge::GuiChange::Pan(track) => self.open_track_pan(track)?,
                bridge::GuiChange::Leveler(track) => self.open_track_leveler(track)?,
                bridge::GuiChange::Insert(track, n, native) => {
                    self.open_insert(track, n, native)?
                }
                bridge::GuiChange::Plugin(clip, index, native) => {
                    self.open_clip_plugin(clip, index, native)?
                }
                bridge::GuiChange::Close(panel) => self.close_panel(sheet_id, panel),
                bridge::GuiChange::ViewerOverlay(on) => self.viewer_overlay(sheet_id, on),
                bridge::GuiChange::Automation(tracks, pencil) => {
                    self.set_automation(tracks, pencil)?
                }
                bridge::GuiChange::ElasticView(clip) => self.show_elastic(clip)?,
                bridge::GuiChange::Page(
                    Page::Edit | Page::Effects | Page::Color | Page::Export | Page::Audio,
                ) if self.project().is_none() => {
                    return Err("Open a project first".into());
                }
                bridge::GuiChange::Page(page) => self.set_page(sheet_id, page),
                bridge::GuiChange::Grade(level) => self.set_grading(sheet_id, level),
                bridge::GuiChange::Layer(layer) => self.set_layer(layer)?,
                bridge::GuiChange::QueueJobs(jobs) => self.select_queue_jobs(jobs)?,
                bridge::GuiChange::ApproveReview(job) => self.export.approve_review(job)?,
                bridge::GuiChange::RevealJob(job) => self.reveal_queue_job(job)?,
                bridge::GuiChange::EditJob(job) => self.set_edit_job(job)?,
                bridge::GuiChange::Nodes(nodes, active) => self.pick_nodes(nodes, active)?,
                bridge::GuiChange::Path(k) => self.pick_path(k)?,
                bridge::GuiChange::GradeNodes(nodes, current) => {
                    self.pick_grade_nodes(sheet_id, nodes, current)?
                }
                bridge::GuiChange::NodeView { zoom, list, wide } => {
                    self.set_node_view(zoom, list, wide)
                }
                bridge::GuiChange::Viewers { left, right, shown } => {
                    self.set_viewers(sheet_id, [left, right], shown)?
                }
                bridge::GuiChange::Gallery {
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                } => self.set_gallery(
                    sheet_id,
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                )?,
                bridge::GuiChange::Wipe {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                } => self.set_wipe(crate::panels::gallery::WipeSet {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                })?,
                bridge::GuiChange::SplitScreen { on, mode, outline } => {
                    self.color.set_split_screen(on, mode, outline);
                }
                bridge::GuiChange::ColorGroup(group) => self.set_color_group(group)?,
                bridge::GuiChange::PageTime(t) => self.page_time(sheet_id, t)?,
                bridge::GuiChange::Keyframes {
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    legacy_speed_mode,
                    reset,
                } => self.keys.set_keyframes(
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    legacy_speed_mode,
                    reset,
                ),
                bridge::GuiChange::StackedTimelines(c) => {
                    self.apply_stacked_action(sheet_id, c, ctx)?
                }
                bridge::GuiChange::OfflineRef {
                    compare,
                    position,
                    invert,
                } => self.set_offline_ref(compare, position, invert),
                bridge::GuiChange::LayoutLoad { name, preset } => {
                    self.load_layout(sheet_id, name, &preset)
                }
                bridge::GuiChange::LayoutReset => {
                    self.reset_layout(sheet_id);
                }
                bridge::GuiChange::InspectorPin(clip) => self.pin_inspector(sheet_id, clip),
                bridge::GuiChange::Palette(_)
                | bridge::GuiChange::Primaries(_)
                | bridge::GuiChange::Curve(_)
                | bridge::GuiChange::CurveMode(_)
                | bridge::GuiChange::CurveSplines(_)
                | bridge::GuiChange::CurveHistogram(_)
                | bridge::GuiChange::CurveExpanded(_)
                | bridge::GuiChange::SoftClip(_)
                | bridge::GuiChange::Window(_)
                | bridge::GuiChange::TrackerFinds(_)
                | bridge::GuiChange::TrackerFrame(_)
                | bridge::GuiChange::TrackerHeight(_)
                | bridge::GuiChange::TrackerZoom(_)
                | bridge::GuiChange::MaskSettings(_)
                | bridge::GuiChange::MaskOverlay(_)
                | bridge::GuiChange::ShowStrokes(_)
                | bridge::GuiChange::Element(_)
                | bridge::GuiChange::PathTool(_)
                | bridge::GuiChange::JobDetails(_)
                | bridge::GuiChange::ShowAllProjects(_)
                | bridge::GuiChange::ReviewBeforeUpload(_)
                | bridge::GuiChange::RefreshQueue
                | bridge::GuiChange::Clips(_)
                | bridge::GuiChange::ClipLabel(_)
                | bridge::GuiChange::MixerVca(_)
                | bridge::GuiChange::Deselect
                | bridge::GuiChange::EditTool(_)
                | bridge::GuiChange::LayoutLock(_)
                | bridge::GuiChange::LayoutSaved { .. }
                | bridge::GuiChange::LayoutDeleted(_) => {}
            }
        }
        Ok(())
    }

    pub(crate) fn sync_snapshot(&mut self) {
        profiling::function_scope!();
        self.snap = self.live.snapshot();
        if !self
            .timeline
            .shows(self.snap.project.as_ref().map(|p| &p.path))
        {
            let path = self.snap.project.as_ref().map(|p| p.path.clone());
            self.inspector.switch_project();
            self.sound.switch_project();
            self.text.switch_project();
            self.viewer.switch_project();
            self.timeline.switch_project(path);
            self.color.switch_project();
            self.export.switch_project();
        }
        self.prune_pinned(&self.shown_sheet());
    }

    pub(crate) fn register_and_pin_keys(&mut self, sheet_id: &SheetId, fired: &Fired) {
        if self.snap.project.is_none() {
            return;
        }
        let not_export = self.desk.page != Page::Export;
        if fired.pressed(Action::PasteAttributes)
            && not_export
            && !self.snap.selection.clips.is_empty()
        {
            self.open_paste_attributes(self.snap.selection.clips.to_vec());
        }
        if fired.pressed(Action::SaveToRegister)
            && not_export
            && (!self.snap.selection.clips.is_empty() || self.valid_pinned_clip(sheet_id).is_some())
        {
            self.open_registers(crate::panels::color::registers::RegisterMode::Save);
        }
        if fired.pressed(Action::PasteFromRegister)
            && not_export
            && !self.snap.selection.clips.is_empty()
        {
            self.open_registers(crate::panels::color::registers::RegisterMode::Paste);
        }
        if fired.pressed(Action::PinInspector)
            && (self.valid_pinned_clip(sheet_id).is_some() || !self.snap.selection.clips.is_empty())
        {
            self.send_request(Request::Window(WindowCommand::GuiInspectorPin {
                clip: None,
                pinned: None,
            }));
        }
    }

    fn close_panel(&mut self, sheet_id: &SheetId, panel: vidcut_commands::GuiPanel) {
        use vidcut_commands::GuiPanel;
        self.viewer.forget_hidden(panel);
        if self.pages.set_open(self.desk.page, panel, false)
            || self.export.close(panel)
            || self.sound.close(panel)
            || self.text.close(panel)
            || self.dialogs.close(panel)
            || self.viewer.close(panel)
            || self.pool.close(panel, &self.live)
        {
            return;
        }
        match panel {
            GuiPanel::CommandPalette => self.pages.close_palette(),
            GuiPanel::TitleText => self.stop_title_text(sheet_id),
            GuiPanel::TextPlusText => self.stop_text_plus_text(sheet_id),
            GuiPanel::SelectTool => self.color.close_select_tool(),
            GuiPanel::EffectsSearch => self.library.close_effects_search(),
            GuiPanel::PathSettings => self.inspector.close_path_settings(),
            GuiPanel::Insert => self.close_insert(),
            _ if !self.left_open(panel) => {}
            GuiPanel::Generators if self.library.effects_shown() => {}
            GuiPanel::Media => self.desk.left = LeftTab::Hidden,
            _ => self.desk.left = LeftTab::Pool,
        }
    }

    fn left_open(&self, panel: vidcut_commands::GuiPanel) -> bool {
        use vidcut_commands::GuiPanel;
        let tab = match panel {
            GuiPanel::Media => LeftTab::Pool,
            GuiPanel::SyncBin => LeftTab::SyncBin,
            GuiPanel::Transitions => LeftTab::Transitions,
            GuiPanel::Titles => LeftTab::Titles,
            GuiPanel::Effects | GuiPanel::Generators => LeftTab::Effects,
            GuiPanel::Inspector => LeftTab::Inspector,
            GuiPanel::Keyframes => LeftTab::Keyframes,
            _ => return false,
        };
        self.desk.left == tab
    }

    fn panel_open(&self, panel: vidcut_commands::GuiPanel) -> bool {
        use vidcut_commands::GuiPanel;
        let known = (self.pages.opened(self.desk.page, panel))
            .or_else(|| self.export.opened(panel))
            .or_else(|| self.sound.opened(panel))
            .or_else(|| self.text.opened(panel))
            .or_else(|| self.dialogs.opened(panel))
            .or_else(|| self.pool.opened(panel))
            .or_else(|| self.viewer.opened(panel));
        match panel {
            GuiPanel::AudioTrack | GuiPanel::Offline => known == Some(true) && self.two_viewers(),
            _ if known.is_some() => known == Some(true),
            GuiPanel::SmartReframe => self.viewer.reframe_shown(),
            GuiPanel::EffectsOverlay => self.viewer.effects_overlay_shown(),
            GuiPanel::TitleText => self.viewer.typing_title_text(),
            GuiPanel::TextPlusText => self.inspector.typing_text_plus_text(),
            GuiPanel::SelectTool => self.color.select_tool_open(),
            GuiPanel::EffectsSearch => self.library.effects_search_open(),
            GuiPanel::PathSettings => self.inspector.path_settings_open(),
            GuiPanel::Insert => self.insert_open(),
            GuiPanel::Effects => self.left_open(panel) && self.library.effects_shown(),
            GuiPanel::Generators => self.left_open(panel) && !self.library.effects_shown(),
            _ => self.left_open(panel),
        }
    }

    pub(crate) fn gui_state(&self, sheet_id: &SheetId) -> bridge::GuiState {
        profiling::function_scope!();
        use vidcut_commands::GuiPanel;
        let page = self.desk.page;
        let (edit, edits) = self.timeline.selected_edit_points(self.project(), sheet_id);
        let mut s = bridge::GuiState {
            page,
            grade: self.shown_level(sheet_id),
            layer: self.shown_layer(),
            clip: match (page, self.shown_level(sheet_id)) {
                (Page::Effects, _) => self.effects_clip(),
                (Page::Color, GradeLevel::Timeline)
                | (Page::Cut | Page::Edit | Page::Export | Page::Audio, _) => None,
                (Page::Color, _) => self.color_clip(),
            },
            path: self.picked_path(),
            node_zoom: self.node_zoom(),
            album: self.shown_album(),
            wipe_still: self.active_wipe_still_id(),
            color_group: self.current_color_group(),
            viewers: self.viewer_state(sheet_id),
            time: self.page_clock(sheet_id),
            edit,
            edits,
            timeline: crate::bridge::TimelineViewState {
                base: self.timeline_state(sheet_id),
                viewer_background: self.viewer.background(),
            },
            audio_zoom: self.viewer.audio_zoom(),
            windows: (PANELS.into_iter())
                .filter(|&panel| self.panel_open(panel))
                .collect(),
            hidden_overlay: self.viewer.hidden_tool(),
            automation_rows: self
                .project()
                .map(|p| self.timeline.automation_rows_state(p, sheet_id))
                .unwrap_or_default(),
            elastic_view: (self.project()).and_then(|p| self.timeline.elastic_clip(p)),
            inspected_track: (self.inspector.audio_track())
                .filter(|_| self.panel_open(GuiPanel::Inspector))
                .and_then(|id| {
                    self.project()?
                        .tracks(sheet_id)
                        .by_id(id)
                        .filter(|t| t.has_sound())
                        .map(|t| t.place())
                }),
            keyframes: self.keys.keyframes_state(),
            stacked_timelines: self.stacked_state(),
            offline_ref: self.viewer.offline_ref_state(),
            layout_modified: self.layout_modified(),
            pinned_clip: self.valid_pinned_clip(sheet_id),
            layout_snapshot: self.capture_layout(),
            ..Default::default()
        };
        self.color.state(page, &mut s);
        self.export.state(&mut s);
        self.sound.state(&mut s);
        self.timeline.state(self.project(), sheet_id, &mut s);
        self.pages.state(&mut s);
        s
    }

    pub(crate) fn linked_request(&self, mut request: Request) -> Request {
        if !self.linked_selection() {
            alone(&mut request);
        }
        if self.layering() {
            layered(&mut request);
        }
        request
    }

    pub(crate) fn send_request(&self, request: Request) {
        self.live.send(Envelope::new(self.linked_request(request)));
    }

    pub(crate) fn send_request_drag(&self, request: Request) {
        self.live
            .send_drag(Envelope::new(self.linked_request(request)));
    }

    pub(crate) fn send_request_answered(&self, request: Request) -> bridge::Answer {
        self.live
            .send_answered(Envelope::new(self.linked_request(request)))
    }

    pub(crate) fn send_requests(&self, commands: Vec<Request>, label: Option<String>) {
        let mut iter = commands.into_iter();
        let Some(first) = iter.next() else {
            return;
        };
        if iter.len() == 0 {
            self.send_request(first);
        } else {
            let commands = std::iter::once(first).chain(iter).collect();
            self.send_request(Request::Project(ProjectCommand::Apply { commands, label }));
        }
    }

    pub(crate) fn show_timeline(&self) {
        if self.snap.viewer != ViewerMode::Timeline {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(ViewerMode::Timeline),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn project(&self) -> Option<&Project> {
        self.snap.project()
    }

    pub(crate) fn shown_sheet(&self) -> SheetId {
        self.project().map_or(SheetId::Draft, Project::open_sheet)
    }

    fn audio_level_menu(&mut self, ui: &mut egui::Ui) {
        let bindings = self.snap.bindings.clone();
        let clips = self.snap.selection.clips.clone();
        ui.add_enabled_ui(!clips.is_empty(), |ui| {
            ui.menu_button("Audio", |ui| {
                for (label, action, by) in LEVELS {
                    let item = egui::Button::new(label)
                        .shortcut_text(bindings.first(action).unwrap_or_default());
                    if ui.add(item).clicked() {
                        self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                            gain_by: Some(by),
                            ..ClipSet::new(OneOrMany::Many(
                                clips.iter().copied().map(ClipRef::Id).collect(),
                            ))
                        })));
                        ui.close();
                    }
                }
            });
        });
    }

    pub(crate) fn project_shared(&self) -> Option<Arc<Project>> {
        self.snap.project.as_ref().map(|s| s.project.clone())
    }

    pub(crate) fn fonts(&self) -> bridge::Fonts {
        (self.snap.project.as_ref()).map_or_else(Arc::default, |s| s.fonts.clone())
    }

    pub(crate) fn timeline_colors(&self) -> vidcut_project::model::TimelineSpace {
        self.snap
            .project
            .as_ref()
            .map_or(vidcut_project::model::TimelineSpace::Sdr, |s| s.colors)
    }

    pub(crate) fn fps(&self) -> Rational {
        self.project()
            .map_or(Rational::new(30, 1).expect("valid"), |p| p.fps())
    }

    pub(crate) fn dropped(&self) -> i64 {
        match self.project() {
            Some(p) if p.counts_drop_frame() => p.fps().dropped_per_minute(),
            _ => 0,
        }
    }

    pub(crate) fn tc(&self, frame: i64) -> String {
        match self.project() {
            Some(p) => p.timecode(frame),
            None => format_timecode(frame, self.fps(), 0, false),
        }
    }

    pub(crate) fn src_tc(&self, frame: i64) -> String {
        match self.project() {
            Some(p) => p.length_timecode(frame),
            None => format_timecode(frame, self.fps(), 0, false),
        }
    }

    pub(crate) fn clip_frames(&self, media: MediaId) -> i64 {
        self.project()
            .and_then(|p| p.media(media).map(|m| p.clip_frames(m)))
            .unwrap_or(0)
    }

    pub(crate) fn tape_order(&self) -> Vec<MediaId> {
        self.snap.tape.iter().map(|e| e.media).collect()
    }

    pub(crate) fn crossing_span(&self) -> Option<(i64, i64)> {
        let p = self.project()?;
        if p.tape_marks.order != self.tape_order() {
            return None;
        }
        vidcut_project::tape::crossing_span(
            &self.snap.tape,
            p.tape_marks.mark_in,
            p.tape_marks.mark_out,
        )
    }

    pub(crate) fn multi_on(&self) -> bool {
        self.snap.viewer == ViewerMode::MultiSource && !self.snap.multi_alone
    }

    pub(crate) fn viewer_span(&self) -> Option<(i64, i64)> {
        self.snap.viewer_marks().map(|marks| {
            (
                marks.mark_in.unwrap_or(0),
                marks.mark_out.unwrap_or(self.snap.source.frames),
            )
        })
    }

    fn implied_media<'a>(&self, p: &'a Project) -> Option<&'a vidcut_project::model::Media> {
        let s = &self.snap;
        let mode = match s.viewer.is_source() {
            true => s.viewer,
            false => s.last_source,
        };
        let media = s.source_media?;
        let opened = s
            .source_timeline
            .as_ref()
            .is_some_and(|t| t.media == Some(media));
        if self.desk.page != Page::Edit || mode != ViewerMode::SourceClip || opened {
            return None;
        }
        p.media(media)
    }

    pub(crate) fn implied_mark(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(MediaId, Implied)> {
        let m = self.implied_media(p)?;
        let implied = lookup::implied::implied(p, sheet_id, m, &m.marks)?;
        Some((m.id, implied))
    }

    fn multi_part(&self) -> Option<lookup::multicam::GridPart> {
        self.snap
            .source_grid
            .part(self.snap.source_media?, &self.snap.multi_marks)
    }

    pub(crate) fn edit_sources(&self) -> Vec<EditSource> {
        if self.sync_grid_on() {
            return Vec::new();
        }
        if self.snap.viewer == ViewerMode::SourceTape && self.crossing_span().is_some() {
            return vec![EditSource::from(SourceParams {
                tape: true,
                ..Default::default()
            })];
        }
        if let Some(g) = self.snap.open_generator() {
            return vec![EditSource::from(g.source())];
        }
        if let Some(k) = self.snap.open_compound() {
            return vec![EditSource::from(SourceParams {
                compound: Some(TimelineRef::Id(k.id)),
                ..Default::default()
            })];
        }
        if let Some(t) = self.snap.open_source_timeline() {
            return vec![EditSource::from(SourceParams {
                timeline: Some(TimelineRef::Id(t.id)),
                ..Default::default()
            })];
        }
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let edit = self.desk.page == Page::Edit;
        let frames = |a: i64, b: i64| RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::At(TimeSpec::Frames(b)),
        };
        let range = |media: MediaId| -> Option<EditSource> {
            let m = p.media(media)?;
            let own = self
                .snap
                .open_timeline_clip()
                .is_none_or(|t| t.media != Some(media));
            if own && m.marks.audio.is_some() {
                return Some(EditSource::from(SourceParams {
                    media: Some(media),
                    ..Default::default()
                }));
            }
            let (a, b) = self.marked_range(media);
            (b > a).then(|| {
                EditSource::from(SourceParams {
                    media: Some(media),
                    range: Some(frames(a, b)),
                    backtime: edit && self.backtimed(media),
                    ..Default::default()
                })
            })
        };
        if self.multi_on() {
            return self
                .multi_part()
                .map(|part| {
                    let (a, b) = match p.media(part.media) {
                        Some(m) => p.clip_span(m, part.range),
                        None => part.range,
                    };
                    EditSource::from(SourceParams {
                        media: Some(part.media),
                        range: Some(frames(a, b)),
                        lead: Some(part.lead),
                        ..Default::default()
                    })
                })
                .into_iter()
                .collect();
        }
        match self.snap.source_at() {
            Some((media, _)) => range(media).into_iter().collect(),
            None => self
                .snap
                .selection
                .media
                .iter()
                .filter_map(|&m| range(m))
                .collect(),
        }
    }

    pub(crate) fn forget_view_state(&mut self) -> ViewState {
        ViewState {
            folders: self.desk.folders.forget(),
            options: self.timeline.swap_options(Default::default()),
            viewer_background: self.viewer.swap_background(Default::default()),
            recent: self.dialogs.swap_recent(Vec::new()),
        }
    }

    pub(crate) fn restore_view_state(&mut self, old: ViewState) {
        self.desk.folders.restore(old.folders);
        self.timeline.swap_options(old.options);
        self.viewer.swap_background(old.viewer_background);
        self.dialogs.swap_recent(old.recent);
    }

    pub(crate) fn after_reset(&mut self) {
        self.desk.folders = crate::controls::folders::Folders::load();
        self.timeline
            .swap_options(crate::panels::timeline::load_options());
        self.viewer
            .swap_background(crate::panels::viewer::load_viewer_background());
        self.dialogs
            .swap_recent(crate::frame::dialogs::recent_projects());
    }

    pub(crate) fn say(&mut self, text: impl Into<String>) {
        self.desk.flash = Some((text.into(), std::time::Instant::now()));
    }

    fn multi_refusal(&self, method: &str) -> Option<&'static str> {
        if self.snap.multi_marks.is_empty() && matches!(method, "edit.append" | "edit.smart_insert")
        {
            return Some("Set an In or Out First");
        }
        self.multi_part()
            .is_none()
            .then_some("This Camera Has No Frames Between the Marks")
    }

    pub(crate) fn close_up(&mut self, sheet_id: &SheetId) {
        let at = self.snap.timeline.position;
        let request = Request::Edit(EditCommand::EditCloseUp {
            at: Some(TimeSpec::Frames(at)),
            zoom: None,
            download: false,
        });
        let faces = self
            .project()
            .is_some_and(|p| bridge::ask().close_up_finds_face(p, sheet_id, &request, at));
        match faces {
            true => {
                let wanted = bridge::Model::Finder(Subject::Face, FindModel::Fast);
                self.ask_request(vec![request], wanted);
            }
            false => self.send_request(request),
        }
    }

    pub(crate) fn edit_function(&mut self, sheet_id: &SheetId, method: &str) {
        if self.multi_on()
            && let Some(refusal) = self.multi_refusal(method)
        {
            if method == "edit.smart_insert"
                && self.snap.multi_marks.is_empty()
                && let Some(p) = self.project()
            {
                let at = lookup::nearest_edit(p, sheet_id, self.snap.timeline.position);
                self.seek(PlayerId::Timeline, at, false);
            }
            self.say(refusal);
            return;
        }
        self.edit_from(sheet_id, method, self.edit_sources());
    }

    pub(crate) fn replace_clip(&mut self, sheet_id: &SheetId) {
        let Some((media, frame)) = self.snap.source_at() else {
            self.say("Open a clip in the Source Viewer first");
            return;
        };
        let source = EditSource {
            source: SourceParams {
                media: Some(media),
                ..Default::default()
            },
            keep_marks: false,
            source_at: Some(TimeSpec::Frames(frame)),
        };
        self.edit_from(sheet_id, "edit.replace_clip", vec![source]);
    }

    pub(crate) fn seek(&self, player: PlayerId, frame: i64, fast: bool) {
        let viewer = match player {
            PlayerId::Timeline => ViewerMode::Timeline,
            PlayerId::Source => self.snap.last_source,
        };
        self.send_request(Request::Window(WindowCommand::PlayerSeek {
            at: TimeSpec::Frames(frame.max(0)),
            viewer: Some(viewer),
            fast,
        }));
    }

    fn notices(&mut self, ui: &mut egui::Ui) {
        if let Some((text, at)) = &self.desk.flash {
            if at.elapsed().as_secs() < 6 {
                ui.label(RichText::new(text).color(theme::colors().accent));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
                return;
            }
            self.desk.flash = None;
        }
        let Some(n) = self
            .snap
            .notices
            .back()
            .filter(|n| n.seq > self.desk.notices_done)
        else {
            return;
        };
        let now = ui.input(|i| i.time);
        let shown = match self.desk.notice_shown {
            Some((seq, at)) if seq == n.seq => at,
            _ => now,
        };
        let hold = if n.error { 20.0 } else { 6.0 };
        let age = now - shown;
        if age >= hold + NOTICE_FADE {
            self.desk.notices_done = n.seq;
            return;
        }
        let opacity = (1.0 - (age - hold) / NOTICE_FADE).clamp(0.0, 1.0) as f32;
        let color = if n.error {
            theme::colors().error
        } else {
            theme::colors().text_dim
        };
        let text = ui
            .scope(|ui| {
                ui.set_max_width((ui.available_width() - 30.0).max(0.0));
                ui.add(
                    egui::Label::new(RichText::new(&n.text).color(color.gamma_multiply(opacity)))
                        .truncate(),
                )
            })
            .inner;
        let close = ui.add(
            egui::Button::new(
                RichText::new(egui_phosphor::regular::X)
                    .color(theme::colors().text_dim.gamma_multiply(opacity)),
            )
            .frame(false)
            .small(),
        );
        close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Dismiss"));
        if close.clicked() {
            self.desk.notices_done = n.seq;
            return;
        }
        let shown = if text.hovered() || close.hovered() {
            now - age.min(hold)
        } else {
            shown
        };
        self.desk.notice_shown = Some((n.seq, shown));
        let wait = if age < hold { hold - age } else { 1.0 / 30.0 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }

    fn top_bar(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        ui.horizontal(|ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New Project…").clicked() {
                    self.dialogs.open_new_project();
                }
                if ui.button("Open Project…").clicked() {
                    self.pick_project(ui.ctx(), None);
                }
                ui.menu_button("Open Recent", |ui| {
                    for p in self.dialogs.recent().to_vec() {
                        if ui.button(p.display().to_string()).clicked() {
                            self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                                ProjectOpen::new(p),
                            )));
                        }
                    }
                });
                ui.separator();
                let open = self.project().is_some();
                if !open {
                    crate::controls::dialog::why(ui, "open a project for these");
                }
                if ui
                    .add_enabled(open, egui::Button::new("Project Settings…"))
                    .clicked()
                {
                    self.open_project_settings(sheet_id);
                }
                ui.separator();
                if ui
                    .add_enabled(open, egui::Button::new("Import Media…"))
                    .clicked()
                {
                    self.import_media();
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Media Folder…"))
                    .clicked()
                {
                    self.import_folder();
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Subtitle…"))
                    .clicked()
                {
                    self.import_subtitle(ui.ctx());
                }
                if ui.add_enabled(open, egui::Button::new("New Bin")).clicked() {
                    self.new_bin();
                }
                let shortcut = self.snap.bindings.first(Action::NewTimeline);
                let new_timeline =
                    egui::Button::new("New Timeline…").shortcut_text(shortcut.unwrap_or_default());
                if ui.add_enabled(open, new_timeline).clicked() {
                    self.open_new_timeline(sheet_id);
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Timeline (OTIO)…"))
                    .clicked()
                {
                    self.import_timeline(ui.ctx(), false);
                }
                if ui
                    .add_enabled(
                        open,
                        egui::Button::new("Import Timeline, Decomposing Compound Clips…"),
                    )
                    .clicked()
                {
                    self.import_timeline(ui.ctx(), true);
                }
                if ui
                    .add_enabled(open, egui::Button::new("Export Timeline (OTIO)…"))
                    .clicked()
                {
                    self.export_timeline(ui.ctx(), false);
                }
                if ui
                    .add_enabled(
                        open,
                        egui::Button::new("Export Timeline with Media (OTIOZ)…"),
                    )
                    .clicked()
                {
                    self.export_timeline(ui.ctx(), true);
                }
                let subtitles = self
                    .project()
                    .is_some_and(|p| !p.subtitles(sheet_id).is_empty());
                if ui
                    .add_enabled(subtitles, egui::Button::new("Export Subtitle…"))
                    .clicked()
                {
                    self.export_subtitle(sheet_id, ui.ctx(), None);
                }
                if open && !subtitles {
                    crate::controls::dialog::why(ui, "no subtitle track yet");
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new("Preferences…").shortcut_text(
                            self.snap
                                .bindings
                                .first(Action::Preferences)
                                .unwrap_or_default(),
                        ),
                    )
                    .clicked()
                {
                    self.open_preferences(ui.ctx());
                }
                if ui.button("Keyboard Customization…").clicked() {
                    self.dialogs
                        .open(vidcut_commands::GuiPanel::KeyboardCustomization);
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let (undo, redo) = self
                    .snap
                    .project
                    .as_ref()
                    .map(|p| {
                        let (undo, redo) = (p.history.undo(), p.history.redo());
                        (undo.map(|s| s.label.clone()), redo.map(|s| s.label.clone()))
                    })
                    .unwrap_or_default();
                let (undo, redo) = match self.timeline.stripe_steps() {
                    Some((u, r)) => (
                        u.then(|| "Stripe Change".to_string()),
                        r.then(|| "Stripe Change".to_string()),
                    ),
                    None => (undo, redo),
                };
                for (verb, label, action, request) in [
                    (
                        "Undo",
                        undo,
                        Action::Undo,
                        Request::Project(ProjectCommand::HistoryUndo(Default::default())),
                    ),
                    (
                        "Redo",
                        redo,
                        Action::Redo,
                        Request::Project(ProjectCommand::HistoryRedo(Default::default())),
                    ),
                ] {
                    let text = match &label {
                        Some(l) => format!("{verb} {l}"),
                        None => verb.to_string(),
                    };
                    let button = egui::Button::new(text)
                        .shortcut_text(self.snap.bindings.first(action).unwrap_or_default());
                    if ui.add_enabled(label.is_some(), button).clicked()
                        && !self.timeline.step_stripes(action == Action::Redo)
                    {
                        self.send_request(request);
                    }
                }
                ui.add_enabled_ui(self.snap.project.is_some(), |ui| {
                    ui.menu_button("History", |ui| self.history_menu(ui));
                });
                ui.separator();
                self.clipboard_menu(sheet_id, ui);
                ui.separator();
                let export = self.desk.page == Page::Export;
                let clips = self.snap.selection.clips.clone();
                let pasted = !clips.is_empty() && self.snap.copied_clip.is_some();
                let paste = egui::Button::new("Paste Attributes…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::PasteAttributes)
                        .unwrap_or_default(),
                );
                if ui.add_enabled(pasted && !export, paste).clicked() {
                    self.open_paste_attributes(clips.to_vec());
                }
                let save_reg = egui::Button::new("Save to Register…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::SaveToRegister)
                        .unwrap_or_default(),
                );
                if ui
                    .add_enabled(
                        (!clips.is_empty() || self.valid_pinned_clip(sheet_id).is_some())
                            && !export
                            && self.snap.project.is_some(),
                        save_reg,
                    )
                    .clicked()
                {
                    self.open_registers(crate::panels::color::registers::RegisterMode::Save);
                }
                let paste_reg = egui::Button::new("Paste from Register…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::PasteFromRegister)
                        .unwrap_or_default(),
                );
                if ui
                    .add_enabled(!clips.is_empty() && !export, paste_reg)
                    .clicked()
                {
                    self.open_registers(crate::panels::color::registers::RegisterMode::Paste);
                }
                let remove = egui::Button::new("Remove Attributes…");
                if ui
                    .add_enabled(!clips.is_empty() && !export, remove)
                    .clicked()
                {
                    self.timeline.open_remove_attributes(clips.to_vec());
                }
                let edit = self.desk.page == Page::Edit;
                if ui
                    .add_enabled(
                        edit && self.snap.project.is_some() && !self.active_tab_empty(),
                        egui::Button::new("Delete Gaps"),
                    )
                    .clicked()
                {
                    self.send_request(Request::Edit(EditCommand::EditDeleteGaps {}));
                }
                self.edit_multicam_menu(sheet_id, ui);
                ui.menu_button("Edit Options", |ui| {
                    let mut on = self.snap.decompose_on_edit;
                    if ui
                        .checkbox(&mut on, "Decompose Compound Clips On Edit")
                        .clicked()
                    {
                        self.send_request(Request::Project(ProjectCommand::PreferencesSet(
                            PreferencesPatch {
                                editing: Some(EditingPatch {
                                    decompose_on_edit: Some(on),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                        )));
                    }
                    let mut on = self.snap.create_tracks_on_edit;
                    if ui
                        .checkbox(&mut on, "Automatically Create Tracks on Edit")
                        .clicked()
                    {
                        self.send_request(Request::Project(ProjectCommand::PreferencesSet(
                            PreferencesPatch {
                                editing: Some(EditingPatch {
                                    create_tracks_on_edit: Some(on),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                        )));
                    }
                });
            });
            ui.menu_button("Timeline", |ui| {
                if ui.button("Keyframes").clicked() {
                    self.open_keyframes();
                    ui.close();
                }
                let swap_key = self
                    .snap
                    .bindings
                    .first(Action::SwapTimelineSource)
                    .unwrap_or_default();
                let can_swap = self.snap.loaded_source_timeline().is_some();
                let swap =
                    egui::Button::new("Swap Timeline and Source Viewer").shortcut_text(swap_key);
                if ui.add_enabled(can_swap, swap).clicked() {
                    self.send_request(Request::Window(WindowCommand::ViewerSwap {}));
                    ui.close();
                }
                let mut on = self.snap.audio_scrubbing;
                if ui.checkbox(&mut on, "Audio Scrubbing").clicked() {
                    self.send_request(Request::Window(WindowCommand::PlayerAudioScrubbing {
                        on: Some(on),
                    }));
                }
                let mut post_roll = self.snap.playback_post_roll;
                if ui.checkbox(&mut post_roll, "Playback Post-Roll").clicked() {
                    self.send_request(Request::Window(WindowCommand::PlayerPostRoll {
                        on: Some(post_roll),
                    }));
                }
                if self.desk.page == Page::Edit {
                    self.timeline.follow_playhead_item(ui);
                }
                if matches!(self.desk.page, Page::Edit | Page::Audio) {
                    let layers = (self.project())
                        .is_some_and(|p| p.tracks(sheet_id).iter().any(|t| !t.layers.is_empty()));
                    self.timeline
                        .option_item(ui, "Layered Audio Editing", |o| &mut o.layered);
                    let flatten = egui::Button::new("Flatten Audio Track Layers");
                    if ui
                        .add_enabled(layers && !self.active_tab_empty(), flatten)
                        .clicked()
                    {
                        self.send_request(Request::Edit(EditCommand::EditFlattenLayers {}));
                        ui.close();
                    }
                }
                match self.project_shared() {
                    Some(p) => {
                        ui.menu_button("AI Tools", |ui| self.speech_item(ui));
                        ui.menu_button("Select Clips By Flag Color", |ui| {
                            self.select_by_flag_menu(ui, &p, sheet_id);
                        });
                        ui.separator();
                        self.timeline_actions_menu(ui, &p, sheet_id, false);
                    }
                    None => crate::controls::dialog::why(ui, "open a project for the rest"),
                }
            });
            ui.add_enabled_ui(self.snap.project.is_some(), |ui| {
                ui.menu_button("Trim", |ui| {
                    ui.menu_button("Roll", |ui| self.roll_menu(ui));
                });
            });
            ui.menu_button("Clip", |ui| {
                self.audio_level_menu(ui);
                ui.separator();
                self.multicam_clip_menu(sheet_id, ui);
                ui.separator();
                self.take_clip_menu(sheet_id, ui);
                if self.desk.page == Page::Edit {
                    ui.separator();
                    let open = self.snap.project.is_some();
                    let item = egui::Button::new("Match Frame to Source Clip");
                    if ui.add_enabled(open, item).clicked() {
                        self.send_request(Request::Window(WindowCommand::ViewerMatchFrame {
                            clip: None,
                            viewer: None,
                            inner: true,
                        }));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Mark", |ui| {
                let shared = self.key_menu_why(sheet_id);
                for cmd in crate::panels::keyframe_editor::KeyCmd::ALL {
                    let why = self.key_cmd_why(sheet_id, cmd);
                    let mut button = egui::Button::new(cmd.label());
                    if let Some(key) = cmd.action().and_then(|a| self.snap.bindings.first(a)) {
                        button = button.shortcut_text(key);
                    }
                    let r = ui.add_enabled(why.is_none(), button);
                    let r = match why.filter(|_| shared.is_none()) {
                        Some(why) => r.on_disabled_hover_text(why),
                        None => r,
                    };
                    if r.clicked() {
                        self.key_cmd(sheet_id, cmd);
                        ui.close();
                    }
                }
                self.static_key_item(sheet_id, ui);
                self.audio_key_item(ui);
                if let Some(why) = shared {
                    crate::controls::dialog::why(ui, why);
                }
                ui.separator();
                let on = self.keys.has_selection();
                for step in crate::panels::keyframe_editor::Nudge::ALL {
                    if ui
                        .add_enabled(on, egui::Button::new(step.label()))
                        .clicked()
                    {
                        self.nudge_keys(sheet_id, step);
                        ui.close();
                    }
                }
                ui.separator();
                let mark_clip = egui::Button::new("Mark Clip").shortcut_text(
                    self.snap
                        .bindings
                        .first(Action::MarkClip)
                        .unwrap_or_default(),
                );
                let has_project = self.snap.project.is_some()
                    && self.desk.page != Page::Export
                    && !self.active_tab_empty();
                if ui.add_enabled(has_project, mark_clip).clicked() {
                    self.mark_clip(sheet_id);
                    ui.close();
                }
                self.create_subclip_button(ui);
                ui.separator();
                ui.menu_button("Add Flag", |ui| self.add_flag_menu(sheet_id, ui));
            });
            ui.menu_button("View", |ui| {
                if self.desk.page == Page::Edit {
                    ui.menu_button("Zoom Audio Waveform", |ui| {
                        self.timeline.zoom_waveform_menu(ui)
                    });
                }
                ui.menu_button("Viewer Overlay", |ui| {
                    self.viewer_overlay_menu(sheet_id, ui)
                });
                ui.menu_button("Safe Area", |ui| self.safe_area_menu(ui));
                ui.menu_button("Scopes", |ui| self.scopes_menu(ui));
                ui.menu_button("Show Flags", |ui| self.timeline.show_flags_menu(ui));
                let mut on = self.snap.show_upscale;
                if ui.checkbox(&mut on, "Show Upscale").clicked() {
                    self.send_request(Request::Project(ProjectCommand::PreferencesSet(
                        PreferencesPatch {
                            viewer: Some(ViewerPrefsPatch {
                                upscale: Some(on),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )));
                    ui.close();
                }
                let audio = matches!(self.desk.page, Page::Edit | Page::Audio);
                self.timeline
                    .option_item(ui, "Show Preview Marks", |o| &mut o.preview_marks);
                self.timeline
                    .option_item(ui, "Enable Multiview Edit Preview", |o| &mut o.multiview);
                if audio {
                    self.timeline
                        .option_item(ui, "Show Audio Track Layers", |o| &mut o.layers);
                }
            });
            ui.menu_button("Playback", |ui| self.playback_menu(sheet_id, ui));
            ui.menu_button("Color", |ui| self.color_menu(sheet_id, ui));
            ui.menu_button("Audio", |ui| self.audio_menu(sheet_id, ui));
            ui.menu_button("Workspace", |ui| self.workspace_menu(ui));
            ui.separator();
            self.bar_buttons(ui);
        });
    }

    fn roll_menu(&mut self, ui: &mut egui::Ui) {
        let clips = &self.snap.selection.clips;
        let alone = self.desk.page == Page::Cut && !clips.is_empty();
        for (label, edge) in [
            ("Start to Playhead", Edge::Head),
            ("End to Playhead", Edge::Tail),
        ] {
            if ui.button(label).clicked() {
                self.send_request(Request::Edit(EditCommand::EditRollToPlayhead {
                    edge,
                    at: TimeSpec::Frames(self.snap.timeline.position),
                    clips: clips.iter().copied().map(ClipRef::Id).collect(),
                    alone,
                }));
                ui.close();
            }
        }
    }

    fn playback_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if self.desk.page == Page::Edit {
            for (name, forward) in [("Next", true), ("Previous", false)] {
                ui.menu_button(name, |ui| {
                    if ui.button("Timeline Page").clicked() {
                        self.page_step(sheet_id, forward);
                        ui.close();
                    }
                });
            }
            ui.separator();
        }
        let mode = self.project().map(|p| p.settings.render_cache);
        ui.add_enabled_ui(mode.is_some(), |ui| self.render_cache_menus(ui, mode));
        if ui.button("Manage Render Cache…").clicked() {
            let ctx = ui.ctx().clone();
            self.open_cache_manager(&ctx);
            ui.close();
        }
    }

    fn render_cache_menus(&mut self, ui: &mut egui::Ui, mode: Option<RenderCache>) {
        ui.menu_button("Render Cache", |ui| {
            for m in [RenderCache::Off, RenderCache::Smart, RenderCache::User] {
                if ui.selectable_label(mode == Some(m), m.title()).clicked() {
                    if mode != Some(m) {
                        self.send_request(Request::Project(ProjectCommand::ProjectSet(
                            ProjectSet {
                                render_cache: Some(m),
                                ..Default::default()
                            },
                        )));
                    }
                    ui.close();
                }
            }
        });
        ui.menu_button("Delete Render Cache", |ui| {
            for (label, what) in [("All", CacheDelete::All), ("Unused", CacheDelete::Unused)] {
                if ui.button(label).clicked() {
                    self.send_request(Request::Project(ProjectCommand::CacheDelete {
                        what,
                        clips: None,
                    }));
                    ui.close();
                }
            }
            let clips = self.snap.selection.clips.clone();
            if ui
                .add_enabled(!clips.is_empty(), egui::Button::new("Selected Clips"))
                .clicked()
            {
                self.send_request(Request::Project(ProjectCommand::CacheDelete {
                    what: CacheDelete::Clips,
                    clips: Some(OneOrMany::Many(
                        clips.iter().copied().map(ClipRef::Id).collect(),
                    )),
                }));
                ui.close();
            }
        });
    }

    fn status_bar(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        use Status as S;
        let decoding = decoding(&self.snap.active().hwdec);
        let open = self.project().is_some();
        let left: Vec<Status> = match open {
            true => vec![S::Pages, S::Modes],
            false => Vec::new(),
        };
        let right: Vec<Status> = [
            open.then_some(S::Format),
            open.then_some(S::Edited),
            decoding.is_some().then_some(S::Decoding),
            self.snap.socket.is_some().then_some(S::Pid),
            Some(S::Version),
        ]
        .into_iter()
        .flatten()
        .collect();
        let row = crate::controls::row::Row {
            left: &left,
            fill: Some((S::Notices, egui::Align::Min)),
            right: &right,
            leaving: &[
                S::Pid,
                S::Decoding,
                S::Format,
                S::Edited,
                S::Modes,
                S::Version,
            ],
            group: |s| s as u8,
        };
        let dim = |text: String| RichText::new(text).color(theme::colors().text_dim);
        ui.horizontal(|ui| {
            self.fit_row(ui, row, |ws, ui, s| match s {
                S::Pages => {
                    ui.horizontal(|ui| {
                        for (page, text) in [
                            (Page::Cut, "Cut"),
                            (Page::Edit, "Edit"),
                            (Page::Effects, "Effects"),
                            (Page::Color, "Color"),
                            (Page::Audio, "Audio"),
                            (Page::Export, "Export"),
                        ] {
                            let on = ws.desk.page == page;
                            if ui.selectable_label(on, text).clicked() && !on {
                                ws.send_request(Request::Window(WindowCommand::GuiPage(
                                    GuiPage::new(page),
                                )));
                            }
                        }
                    })
                    .response
                }
                S::Modes => ws.status_modes(sheet_id, ui),
                S::Notices => ui.scope(|ui| ws.notices(ui)).response,
                S::Format => {
                    let p = ws.project().expect("open");
                    ui.label(dim(format!(
                        "{}×{}, {} fps",
                        p.width(),
                        p.height(),
                        p.fps().decimal()
                    )))
                }
                S::Edited => {
                    let p = ws.project().expect("open");
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    match (p.edited.and_then(local_time), local_time(now)) {
                        (Some(edited), Some(today)) => ui.label(dim(edited_text(&edited, &today))),
                        _ => ui.label(dim(format!("revision {}", p.rev))),
                    }
                }
                S::Decoding => ui.label(dim(decoding.clone().expect("decoding"))),
                S::Pid => ui.label(dim(format!("pid {}", ws.snap.pid))),
                S::Version => ui.label(dim(ws.version())),
            });
        });
    }

    fn version(&self) -> String {
        format!(
            "vidcut {} · FFmpeg {}",
            bridge::ask().build(),
            bridge::ask().ffmpeg_release()
        )
    }

    pub(crate) fn asking(&self) -> bool {
        self.pool.asking()
            || self.export.asking(&self.snap.jobs)
            || self.keys.asking()
            || self.dialogs.asking()
            || self.color.select_tool_open()
            || self.library.effects_search_open()
            || self.pages.asking()
            || self.color.asking()
            || self.sound.asking()
    }

    fn keys(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        profiling::function_scope!();
        crate::frame::window::take_forwarded_keys(ctx);
        self.key_focus(ctx);
        if vidcut_log::enabled!(vidcut_log::Level::DEBUG) {
            ctx.input(|i| {
                for e in &i.events {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        modifiers,
                        ..
                    } = e
                    {
                        vidcut_log::debug!("key {key:?} (physical {physical_key:?}) {modifiers:?}");
                    }
                }
            });
        }
        if !ctx.input(|i| i.focused) {
            self.cancel_shuttle_ramp();
        }
        if self.capture_key(ctx) {
            self.cancel_shuttle_ramp();
            return;
        }
        let bindings = self.snap.bindings.clone();
        let allow_plain = !ctx.egui_wants_keyboard_input();
        if self.pages.palette_open()
            && ctx.input_mut(|i| {
                crate::frame::shortcuts::take_struck(
                    &bindings,
                    i,
                    Action::CommandPalette,
                    allow_plain,
                )
            })
        {
            self.pages.close_palette();
            return;
        }
        self.take_timecode_paste(ctx);
        if !ctx.input(|i| i.focused) {
            self.timeline.release_tool_holds();
        }
        if ctx.egui_wants_keyboard_input() {
            self.cancel_shuttle_ramp();
            self.timeline.release_tool_holds();
            return;
        }
        if let Some((picking, timeline)) = self.text.transcription_key_state() {
            let keys = take_transcription_keys(ctx, &bindings, picking, timeline);
            self.text.push_transcription_keys(keys);
        }
        self.sync_clips_keys(ctx);
        self.color.registers_keys(ctx);
        if self.asking() {
            self.cancel_shuttle_ramp();
            self.timeline.release_tool_holds();
            if !self.pages.palette_open() {
                ctx.input_mut(|i| {
                    i.events.retain(|e| match e {
                        egui::Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            modifiers,
                            ..
                        } => !modifiers.any(),
                        egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_) => false,
                        _ => true,
                    });
                });
            }
            return;
        }
        if ctx.input_mut(|i| {
            crate::frame::shortcuts::take_struck(&bindings, i, Action::CommandPalette, true)
        }) {
            self.open_palette(ctx);
            return;
        }
        if self.dialogs.help_open()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.dialogs.show_help(false);
        }
        self.history_keys(ctx);
        self.sync_numbers(sheet_id, ctx);
        self.multi_numbers(ctx);
        self.color_keys(sheet_id, ctx);
        self.keyframe_keys(sheet_id, ctx);
        let input = ctx.input(|i| i.clone());
        let fired = Fired::of(&bindings, &input);
        for combo in crate::frame::shortcuts::conflicted(&bindings, Panel::App, &input) {
            let on: Vec<&str> = bindings
                .owners(Panel::App, combo)
                .iter()
                .map(|a| a.title())
                .collect();
            self.say(format!("{} is on {}", combo.shown(), on.join(" and ")));
        }
        self.dispatch_fired(sheet_id, ctx, &fired, &input);
    }

    pub(crate) fn execute_action(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        action: Action,
    ) {
        let input = ctx.input(|i| i.clone());
        match action {
            Action::CommandPalette => {
                self.pages.close_palette();
                return;
            }
            Action::Help => {
                self.dialogs.show_help(!self.dialogs.help_open());
                return;
            }
            Action::Preferences => {
                self.open_preferences(ctx);
                return;
            }
            _ => {}
        }
        if self.project().is_none() {
            return;
        }
        match action {
            Action::FullScreen => {
                self.send_frame(vidcut_commands::viewer_frame_after(
                    self.snap.viewer_frame,
                    vidcut_commands::ViewerFrameKey::FullScreen,
                ));
                return;
            }
            Action::EnhancedViewer => {
                self.send_frame(vidcut_commands::viewer_frame_after(
                    self.snap.viewer_frame,
                    vidcut_commands::ViewerFrameKey::Enhanced,
                ));
                return;
            }
            Action::LeaveFullScreen => {
                self.send_frame(vidcut_commands::ViewerFrame::Page);
                return;
            }
            _ => {}
        }
        match action.panel() {
            Panel::Color => {
                if self.desk.page == Page::Color {
                    self.grade_keys_struck(sheet_id, &[action]);
                }
            }
            Panel::Keyframes => self.keyframe_actions(sheet_id, &[action]),
            Panel::Effects => {
                if self.desk.page == Page::Effects {
                    let empty = Fired::empty();
                    let one = Fired::single(action);
                    self.effects_fired(sheet_id, ctx, &empty, &one, &input);
                }
            }
            Panel::Transcription => {
                self.text.select_sentence();
            }
            Panel::App => {
                let single = Fired::single(action);
                if self.desk.page == Page::Effects {
                    let empty = Fired::empty();
                    self.effects_fired(sheet_id, ctx, &single, &empty, &input);
                    self.undo_keys(&single);
                } else {
                    self.dispatch_fired(sheet_id, ctx, &single, &input);
                }
            }
        }
    }

    fn dispatch_fired(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        fired: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        if fired.pressed(Action::Help) {
            self.dialogs.show_help(!self.dialogs.help_open());
        }
        if fired.pressed(Action::Preferences) {
            self.open_preferences(ctx);
        }
        if self.snap.project.is_none() {
            return;
        }
        if self.desk.page == Page::Effects {
            self.effects_keys(sheet_id, ctx, fired, input);
            self.undo_keys(fired);
            return;
        }
        if fired.struck(Action::EffectsSearch) {
            self.open_effects_search();
        }
        let viewer = self.snap.viewer;
        let id = PlayerId::of(viewer);
        let player = self.snap.player(id).clone();
        let fps = self.snap.viewer_fps().as_f64().round().max(1.0) as i64;
        self.timeline_keys(sheet_id, fired);
        if fired.struck(Action::AddKeyframe) {
            self.key_cmd(sheet_id, crate::panels::keyframe_editor::KeyCmd::Add);
        }
        if fired.struck(Action::DeleteKeyframe) {
            self.key_cmd(sheet_id, crate::panels::keyframe_editor::KeyCmd::Delete);
        }

        for (action, how) in [(Action::Copy, Clipping::Copy), (Action::Cut, Clipping::Cut)] {
            let cut = how == Clipping::Cut;
            if !fired.pressed(action)
                || self.copy_line_keys(sheet_id, cut)
                || self.copy_automation(cut)
            {
                continue;
            }
            self.clip_selection(sheet_id, ctx, how);
        }
        if fired.pressed(Action::Paste)
            && !self.paste_line_keys(sheet_id)
            && self.snap.key_clipboard == 0
            && !self.paste_automation(sheet_id)
        {
            self.paste_clips(false);
        }
        if self.desk.page == Page::Edit {
            if fired.pressed(Action::RippleCut) {
                self.clip_selection(sheet_id, ctx, Clipping::RippleCut);
            }
            if fired.pressed(Action::PasteInsert) {
                self.paste_clips(true);
            }
            if fired.pressed(Action::MatchFrame) {
                self.send_request(Request::Window(WindowCommand::ViewerMatchFrame {
                    clip: None,
                    viewer: None,
                    inner: false,
                }));
            }
            if fired.pressed(Action::SwapTimelineSource)
                && self.snap.loaded_source_timeline().is_some()
            {
                self.send_request(Request::Window(WindowCommand::ViewerSwap {}));
            }
        }
        self.multicam_keys(sheet_id, fired);
        self.register_and_pin_keys(sheet_id, fired);

        let dynamic = self.timeline.dynamic().is_some();
        let trimming = dynamic && self.dynamic_target(sheet_id).is_some();
        if dynamic {
            self.dynamic_keys(sheet_id, fired);
        }
        if fired.pressed(Action::PlayOrStop) && !dynamic {
            self.send_request(Request::Window(WindowCommand::PlayerToggle {
                viewer: None,
            }));
        }
        if fired.pressed(Action::AudioScrubbing) {
            self.send_request(Request::Window(WindowCommand::PlayerAudioScrubbing {
                on: None,
            }));
        }
        if fired.pressed(Action::Loop) {
            self.send_request(Request::Window(WindowCommand::PlayerLoop { on: None }));
        }
        if fired.struck(Action::Stop) && !trimming {
            self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
        }
        let shuttle_ramp = !trimming && self.snap.shuttle_ramp;
        let shuttle_speed = if trimming {
            self.timeline
                .dynamic()
                .map_or(0.0, crate::panels::timeline::tools::Dynamic::speed)
        } else {
            player.speed
        };
        let shuttle_step = self.snap.shuttle_step;
        let pace = (shuttle_speed, shuttle_step);
        let shuttle_keys = crate::frame::shortcuts::shuttle_keys(fired, &bindings, input);
        for jkl in (self.viewer).jkl(shuttle_keys, shuttle_ramp, pace) {
            if trimming {
                self.dynamic_jkl(sheet_id, jkl, input.time);
                continue;
            }
            match jkl {
                Jkl::Play(dir) => {
                    let speed =
                        crate::panels::timeline::tools::faster(player.speed, dir, shuttle_step);
                    self.send_request(Request::Window(WindowCommand::PlayerPlay {
                        speed: Some(speed),
                        viewer: None,
                        smooth: false,
                    }));
                }
                Jkl::Ramp(speed) => {
                    self.send_request(Request::Window(WindowCommand::PlayerPlay {
                        speed: Some(speed),
                        viewer: None,
                        smooth: true,
                    }));
                }
                Jkl::Step(dir) => {
                    self.send_request(Request::Window(WindowCommand::PlayerStep(PlayerStep {
                        frames: dir as i64,
                        viewer: None,
                    })))
                }
                Jkl::Slow(speed) => {
                    self.send_request(Request::Window(WindowCommand::PlayerPlay {
                        speed: Some(speed),
                        viewer: None,
                        smooth: false,
                    }));
                }
                Jkl::Stop => {
                    self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
                }
            }
        }
        self.viewer.repaint_for_jkl(ctx, input.time);
        for (action, frames) in [
            (Action::FrameBack, -1),
            (Action::FrameForward, 1),
            (Action::SecondBack, -fps),
            (Action::SecondForward, fps),
        ] {
            if fired.pressed(action) {
                self.send_request(Request::Window(WindowCommand::PlayerStep(PlayerStep {
                    frames,
                    viewer: None,
                })));
            }
        }
        if fired.pressed(Action::TimelineStart) {
            self.seek(id, 0, false);
        }
        if fired.pressed(Action::TimelineEnd) {
            self.seek(id, player.frames, false);
        }
        let hop = [
            (Action::PreviousCut, true, false),
            (Action::NextCut, false, false),
            (Action::PreviousMarker, true, true),
            (Action::NextMarker, false, true),
        ]
        .into_iter()
        .find(|(action, ..)| fired.pressed(*action));
        if let Some((_, up, markers)) = hop {
            let dynamic_track = self
                .timeline
                .lead_edit()
                .filter(|_| dynamic)
                .map(|e| e.track);
            let (id, player) = match dynamic_track {
                Some(_) => (
                    PlayerId::Timeline,
                    self.snap.player(PlayerId::Timeline).clone(),
                ),
                None => (id, player.clone()),
            };
            let points = match (markers, dynamic_track) {
                (true, _) => self.marker_points(sheet_id, id),
                (false, Some(t)) => self.track_edit_points(sheet_id, t),
                (false, None) => self.edit_points(sheet_id, id),
            };
            let at = match id {
                PlayerId::Timeline => self.drawn_playhead(),
                PlayerId::Source => player.position,
            };
            let target = if up {
                points.iter().rev().find(|&&f| f < at)
            } else {
                points.iter().find(|&&f| f > at)
            };
            if let Some(&f) = target {
                self.seek(id, f, false);
                if dynamic && !markers {
                    self.dynamic_commit(sheet_id);
                    let lead = self
                        .timeline
                        .lead_edit()
                        .map(|e| (e.side, e.track))
                        .or_else(|| {
                            let main = self
                                .project()
                                .and_then(|p| p.tracks(sheet_id).id_of_slot(TrackSlot::MAIN))?;
                            Some((crate::panels::timeline::Side::Both, main))
                        });
                    if let Some((side, track)) = lead {
                        let at = if side == crate::panels::timeline::Side::Audio {
                            self.project()
                                .and_then(|p| {
                                    let t = p.tracks(sheet_id).by_id(track)?;
                                    Some(crate::panels::timeline::audio_at_cut(p, sheet_id, t, f))
                                })
                                .unwrap_or(f)
                        } else {
                            f
                        };
                        self.timeline
                            .set_edit(Some(crate::panels::timeline::EditSel { at, side, track }));
                    }
                } else if !markers
                    && id == PlayerId::Timeline
                    && self.desk.page == Page::Edit
                    && self.timeline.lead_edit().is_some()
                    && let Some(e) = self
                        .shown_project()
                        .and_then(|p| crate::panels::timeline::edit_at_on(&p, sheet_id, f, true))
                {
                    self.timeline.set_edit(Some(e));
                }
            }
        }
        let gap_hop = [(Action::PreviousGap, true), (Action::NextGap, false)]
            .into_iter()
            .find(|(action, _)| fired.pressed(*action));
        if let Some((_, prev)) = gap_hop
            && id == PlayerId::Timeline
            && self.desk.page != Page::Export
            && !self.active_tab_empty()
            && let Some(p) = self.shown_project()
        {
            let auto_select = self.desk.page == Page::Edit;
            let gaps = lookup::gaps_on(&p, sheet_id, auto_select);
            let at = self.drawn_playhead();
            let target = if prev {
                gaps.iter().rev().find(|&&(a, _)| a < at)
            } else {
                gaps.iter().find(|&&(a, _)| a > at)
            };
            if let Some(&(a, _)) = target {
                self.seek(PlayerId::Timeline, a, false);
            }
        }
        if fired.pressed(Action::TimelineOrSource)
            && !matches!(self.desk.page, Page::Export | Page::Audio)
        {
            let mode = if viewer == ViewerMode::Timeline {
                self.snap.last_source
            } else {
                ViewerMode::Timeline
            };
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(mode),
                ..Default::default()
            })));
        }
        if fired.pressed(Action::SourceTimeline) && self.desk.page == Page::Edit {
            self.toggle_source_timeline_view();
        }

        for (is_in, mark, go) in [
            (true, Action::MarkIn, Action::GoToIn),
            (false, Action::MarkOut, Action::GoToOut),
        ] {
            if fired.pressed(mark) {
                self.mark(is_in);
            }
            if fired.pressed(go) {
                self.go_to_mark(sheet_id, is_in);
            }
        }
        if self.timeline.stripe_steps().is_none() && fired.pressed(Action::MarkClip) {
            self.mark_clip(sheet_id);
        }
        if fired.pressed(Action::ClearMarks) {
            self.clear_marks(sheet_id);
        }
        for (part, is_in, action) in [
            (MarkPart::Video, true, Action::MarkVideoIn),
            (MarkPart::Video, false, Action::MarkVideoOut),
            (MarkPart::Audio, true, Action::MarkAudioIn),
            (MarkPart::Audio, false, Action::MarkAudioOut),
        ] {
            if fired.pressed(action) {
                self.mark_split(part, is_in);
            }
        }
        for (part, action) in [
            (MarkPart::Video, Action::ClearVideoMarks),
            (MarkPart::Audio, Action::ClearAudioMarks),
        ] {
            if fired.pressed(action) {
                self.clear_split(part);
            }
        }

        let edit_page = self.desk.page == Page::Edit;
        if edit_page && fired.pressed(Action::FitToFill) {
            self.edit_function(sheet_id, "edit.fit_to_fill");
        }
        if edit_page && fired.pressed(Action::ReplaceClip) {
            self.replace_clip(sheet_id);
        }
        for (action, method) in [
            (
                Action::SmartInsert,
                match edit_page {
                    true => "edit.insert",
                    false => "edit.smart_insert",
                },
            ),
            (Action::Overwrite, "edit.overwrite"),
            (Action::RippleOverwrite, "edit.ripple_overwrite"),
            (Action::PlaceOnTop, "edit.place_on_top"),
            (Action::Append, "edit.append"),
        ] {
            if fired.pressed(action) {
                self.edit_function(sheet_id, method);
            }
        }
        if fired.pressed(Action::CloseUp) && !self.active_tab_empty() {
            self.close_up(sheet_id);
        }
        if fired.pressed(Action::Dissolve) && !self.active_tab_empty() {
            self.send_request(Request::Edit(EditCommand::EditDissolve(
                self.dissolve_target(),
            )));
        }
        self.tool_keys(sheet_id, fired, input);
        let transform =
            (self.desk.page != Page::Cut).then_some((Action::Transform, PictureTool::Transform));
        for (action, tool) in transform.into_iter().chain([
            (Action::Crop, PictureTool::Crop),
            (Action::DynamicZoom, PictureTool::DynamicZoom),
        ]) {
            if fired.pressed(action) {
                self.picture_tool(sheet_id, tool);
            }
        }
        if fired.pressed(Action::ViewerOverlay) {
            self.viewer_overlay(sheet_id, None);
        }
        if fired.pressed(Action::Automation) {
            self.toggle_automation();
        }
        if fired.pressed(Action::Split) && !self.active_tab_empty() {
            self.split_at_playhead(sheet_id);
        }
        if fired.pressed(Action::CreateSubclip) {
            self.open_new_subclip();
        }
        if fired.pressed(Action::EditSubtitle)
            && let [cue] = self.snap.selection.cues[..]
        {
            self.open_cue(sheet_id, cue);
        }
        let lift = fired.pressed(Action::Lift);
        let gap = fired.pressed(Action::DeleteSelected);
        if fired.pressed(Action::Delete) || gap || lift {
            if self.pool_takes_keys() {
                let selected = self.snap.selection.media.clone();
                self.pool.ask_remove(selected);
            } else if self.source_timeline_focused() || self.active_tab_empty() {
            } else if !self.delete_automation_points(sheet_id, !gap && !lift)
                && !self.delete_keys(sheet_id)
            {
                self.delete_key(sheet_id, lift, gap);
            }
        }
        self.undo_keys(fired);
        if fired.pressed(Action::Import) {
            self.import_media();
        }
        if fired.pressed(Action::NewBin) {
            self.new_bin();
        }
        if fired.pressed(Action::NewTimeline) {
            self.open_new_timeline(sheet_id);
        }
        let delete_marker = fired.pressed(Action::DeleteMarker);
        if (delete_marker || fired.pressed(Action::AddMarker))
            && let Some((markers, at, media)) = self.viewer_markers()
            && (media.is_some() || !self.active_tab_empty())
        {
            let existing = markers.iter().find(|k| k.at == at).map(|k| k.id);
            match (delete_marker, existing, self.project_shared()) {
                (true, Some(marker), _) => {
                    self.send_request(Request::Timeline(TimelineCommand::MarkersRemove { marker }));
                }
                (true, None, _) => {}
                (false, Some(id), Some(p)) => self.timeline.open_marker(id, &p, sheet_id),
                (false, _, _) => {
                    self.send_request(Request::Timeline(TimelineCommand::MarkersAdd(MarkersAdd {
                        media,
                        ..MarkersAdd::new(TimeSpec::Frames(at))
                    })));
                }
            }
        }
        self.flag_keys(sheet_id, fired);
        if fired.pressed(Action::Ducking)
            && let Some(track) = self.project().and_then(|p| {
                let id = *self.snap.selection.clips.first()?;
                p.find_clip(sheet_id, id)
                    .map(|(t, _)| p.tracks(sheet_id).at(t).id)
            })
        {
            self.toggle_duck(sheet_id, track);
        }
        if fired.pressed(Action::BusAssign) {
            let _ = self.open_bus_assign();
        }
        if fired.pressed(Action::PictureOff) && !self.snap.selection.clips.is_empty() {
            let enabled = self
                .project()
                .and_then(|p| p.clip(sheet_id, self.snap.selection.clips[0]))
                .is_none_or(|c| c.enabled);
            self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                enabled: Some(!enabled),
                ..ClipSet::new(OneOrMany::Many(
                    self.snap
                        .selection
                        .clips
                        .iter()
                        .copied()
                        .map(ClipRef::Id)
                        .collect(),
                ))
            })));
        }
        for (action, fade) in [
            (Action::FadeInToPlayhead, FadeEnd::In),
            (Action::FadeOutToPlayhead, FadeEnd::Out),
        ] {
            if fired.pressed(action) && !self.snap.selection.clips.is_empty() {
                self.send_request(Request::Edit(EditCommand::ClipFadeToPlayhead {
                    clips: OneOrMany::Many(
                        self.snap
                            .selection
                            .clips
                            .iter()
                            .copied()
                            .map(ClipRef::Id)
                            .collect(),
                    ),
                    fade,
                    at: None,
                }));
            }
        }
        for (_, action, by) in LEVELS {
            if fired.pressed(action) && !self.snap.selection.clips.is_empty() {
                self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                    gain_by: Some(by),
                    ..ClipSet::new(OneOrMany::Many(
                        self.snap
                            .selection
                            .clips
                            .iter()
                            .copied()
                            .map(ClipRef::Id)
                            .collect(),
                    ))
                })));
            }
        }
        if fired.pressed(Action::VoiceIsolation) {
            let clips = self.snap.selection.clips.clone();
            let current = self.project().and_then(|p| {
                clips
                    .iter()
                    .find_map(|&id| crate::controls::isolation::heard(p, sheet_id, id))
            });
            if let Some(current) = current {
                self.isolate(
                    sheet_id,
                    crate::controls::isolation::Isolate::Clips(clips.to_vec()),
                    crate::controls::isolation::Change::Switch(current.is_none()),
                );
            }
        }
        let all = fired.pressed(Action::SelectAll);
        let nothing = fired.pressed(Action::SelectNothing);
        let taken = (all || nothing)
            && (self.select_editor_keys(sheet_id, all)
                || (!self.pool_takes_keys() && self.select_automation(sheet_id, all)));
        let (all, nothing) = match taken {
            true => (false, false),
            false => (all, nothing),
        };
        if (all || nothing) && self.pool_takes_keys() {
            let media: Vec<MediaId> = match self.project() {
                Some(p) if all => {
                    crate::panels::pool::shown_media(p, &self.snap.pool, self.pool.search())
                        .iter()
                        .map(|m| m.id)
                        .collect()
                }
                _ => Vec::new(),
            };
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    media: Some(OneOrMany::Many(media)),
                    ..Default::default()
                },
            )));
        } else if all || nothing {
            let (clips, cues): (Vec<ClipId>, Vec<CueId>) = match self.project() {
                Some(p) if all => (
                    p.tracks(sheet_id).low_clips().map(|c| c.id).collect(),
                    p.subtitles(sheet_id)
                        .iter()
                        .flat_map(|t| &t.cues)
                        .map(|c| c.id)
                        .collect(),
                ),
                _ => (Vec::new(), Vec::new()),
            };
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(
                        clips.into_iter().map(ClipRef::Id).collect(),
                    )),
                    cues: Some(OneOrMany::Many(cues.into_iter().map(CueRef::Id).collect())),
                    ranges: Some(Vec::new()),
                    ..Default::default()
                },
            )));
        }
        if fired.pressed(Action::SelectAtPlayhead) {
            let at = self.snap.timeline.position;
            let clips: Vec<ClipId> = self
                .project()
                .map(|p| {
                    p.tracks(sheet_id)
                        .iter()
                        .filter_map(|t| t.clip_at(at).map(|i| t.clips[i].id))
                        .collect()
                })
                .unwrap_or_default();
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(
                        clips.into_iter().map(ClipRef::Id).collect(),
                    )),
                    ..Default::default()
                },
            )));
        }
        if fired.pressed(Action::SelectClipAtPlayhead) {
            let at = self.snap.timeline.position;
            let clip = self.project().and_then(|p| {
                p.tracks(sheet_id)
                    .iter()
                    .find_map(|t| t.clip_at(at).map(|i| t.clips[i].id))
            });
            let clips: Vec<ClipId> = clip.into_iter().collect();
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(
                        clips.into_iter().map(ClipRef::Id).collect(),
                    )),
                    ..Default::default()
                },
            )));
        }
        let steps = [
            (Action::SelectPrevious, Toward::Previous),
            (Action::SelectNext, Toward::Next),
            (Action::SelectAbove, Toward::Above),
            (Action::SelectBelow, Toward::Below),
        ];
        for (action, toward) in steps {
            if !fired.pressed(action) {
                continue;
            }
            let at = self.snap.timeline.position;
            let picked = &self.snap.selection.clips;
            let linked = self.linked_selection();
            let across = self.desk.page != Page::Cut;
            let clip = self.project().and_then(|p| {
                let chosen = match linked {
                    true => lookup::linked::with_ties(p, sheet_id, picked),
                    false => picked.to_vec(),
                };
                clip_beside(p, sheet_id, &chosen, at, toward, across, linked)
            });
            if let Some(clip) = clip {
                self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        clips: Some(OneOrMany::One(ClipRef::Id(clip))),
                        cues: Some(OneOrMany::Many(Vec::new())),
                        ..Default::default()
                    },
                )));
            }
        }

        let typed = [
            (Action::GoToTimecode, None),
            (Action::JumpForward, Some(1)),
            (Action::JumpBack, Some(-1)),
        ]
        .into_iter()
        .find(|(action, _)| fired.pressed(*action));
        if let Some((_, sign)) = typed {
            self.viewer.type_timecode(sign);
        }
    }

    fn track_edit_points(&mut self, sheet_id: &SheetId, track: TrackId) -> Vec<i64> {
        self.shown_project()
            .and_then(|p| {
                p.tracks(sheet_id).by_id(track).map(|t| {
                    let mut v = t.edit_points();
                    v.push(t.end());
                    v.dedup();
                    v
                })
            })
            .unwrap_or_default()
    }

    fn edit_points(&mut self, sheet_id: &SheetId, id: PlayerId) -> Vec<i64> {
        let auto_select = self.desk.page == Page::Edit;
        match id {
            PlayerId::Timeline => self
                .shown_project()
                .map(|p| crate::panels::timeline::edit_points_on(&p, sheet_id, auto_select))
                .unwrap_or_default(),
            PlayerId::Source => match self.snap.viewer {
                ViewerMode::SourceTape => {
                    let mut v: Vec<i64> = self.snap.tape.iter().map(|e| e.start).collect();
                    if let Some((a, b)) = self.crossing_span() {
                        v.extend([a, b]);
                    }
                    v.sort_unstable();
                    v.dedup();
                    v
                }
                ViewerMode::MultiSource => {
                    let mut v = vec![0, self.snap.source.frames];
                    v.extend(self.snap.multi_marks.mark_in);
                    v.extend(self.snap.multi_marks.mark_out);
                    v.sort_unstable();
                    v
                }
                _ => {
                    let mut v = vec![0, self.snap.source.frames];
                    if let Some(marks) = self.snap.viewer_marks() {
                        v.extend(marks.mark_in);
                        v.extend(marks.mark_out);
                    } else if let Some((m, _)) = self.snap.source_at()
                        && let Some(media) = self.project().and_then(|p| p.media(m))
                    {
                        v.extend(media.marks.mark_in);
                        v.extend(media.marks.mark_out);
                    }
                    v.sort_unstable();
                    v
                }
            },
        }
    }

    fn viewer_markers(&self) -> Option<(&[Marker], i64, Option<MediaId>)> {
        let p = self.project()?;
        if self.snap.viewer == ViewerMode::SourceClip
            && let Some((media, at)) = self.snap.source_at()
        {
            let m = p.media(media)?;
            return Some((&m.markers, at, Some(m.id)));
        }
        Some((
            p.markers(&p.open_sheet()),
            self.snap.timeline.position,
            None,
        ))
    }

    fn marker_points(&self, sheet_id: &SheetId, player: PlayerId) -> Vec<i64> {
        let markers = match player {
            PlayerId::Source => self.viewer_markers().map(|v| v.0),
            PlayerId::Timeline => self.project().map(|p| p.markers(sheet_id).as_slice()),
        };
        markers.into_iter().flatten().map(|k| k.at).collect()
    }

    pub(crate) fn timeline_frames(&self, id: vidcut_project::model::TimelineId) -> i64 {
        self.project()
            .and_then(|p| {
                p.timeline_contents()
                    .find(|(t, _)| t.id == id)
                    .map(|(_, s)| s.end())
            })
            .unwrap_or(0)
    }

    fn splits_marks(&self) -> bool {
        self.desk.page == Page::Edit
            && self.snap.viewer != ViewerMode::SourceTape
            && self.snap.viewer_marks().is_none()
            && self.snap.open_timeline_clip().is_none()
    }

    pub(crate) fn mark_split(&self, part: MarkPart, is_in: bool) {
        let (media, frame) = self.mark_target();
        self.mark_split_at(part, is_in, media, frame);
    }

    fn mark_split_submenu(
        ui: &mut egui::Ui,
        snap: &Snapshot,
        splits_marks: bool,
    ) -> Option<(MarkPart, bool)> {
        if !splits_marks {
            return None;
        }
        let mut picked = None;
        ui.menu_button("Mark Split", |ui| {
            for (part, is_in, action, label) in [
                (MarkPart::Video, true, Action::MarkVideoIn, "Mark Video In"),
                (
                    MarkPart::Video,
                    false,
                    Action::MarkVideoOut,
                    "Mark Video Out",
                ),
                (MarkPart::Audio, true, Action::MarkAudioIn, "Mark Audio In"),
                (
                    MarkPart::Audio,
                    false,
                    Action::MarkAudioOut,
                    "Mark Audio Out",
                ),
            ] {
                let key = snap.bindings.first(action).unwrap_or_default();
                if ui
                    .add(egui::Button::new(label).shortcut_text(key))
                    .clicked()
                {
                    picked = Some((part, is_in));
                    ui.close();
                }
            }
        });
        picked
    }

    pub(crate) fn mark_split_menu(&self, ui: &mut egui::Ui, media: Option<MediaId>, frame: i64) {
        if let Some((part, is_in)) = Self::mark_split_submenu(ui, &self.snap, self.splits_marks()) {
            self.mark_split_at(part, is_in, media, frame);
        }
    }

    fn mark_split_at(&self, part: MarkPart, is_in: bool, media: Option<MediaId>, frame: i64) {
        if !self.splits_marks() {
            return;
        }
        let value = if is_in { frame } else { frame + 1 };
        match media {
            Some(m) => {
                let frames = self.clip_frames(m);
                let spec = Some(TimeSpec::Frames(value.clamp(0, frames)));
                let (mark_in, out) = if is_in { (spec, None) } else { (None, spec) };
                self.send_request(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                    media: Some(m),
                    part: Some(part),
                    mark_in,
                    out,
                    ..Default::default()
                })));
            }
            None if self.active_tab_empty() => {}
            None => {
                let spec = Some(TimeSpec::Frames(value));
                let (mark_in, out) = if is_in { (spec, None) } else { (None, spec) };
                let set = Request::Timeline(TimelineCommand::MarksSet {
                    part: Some(part),
                    mark_in,
                    out,
                    duration: None,
                });
                if self.render_mode() == RenderRange::InOut {
                    self.send_request(set);
                } else {
                    let render = Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                        render: Some(RenderRange::InOut),
                        ..Default::default()
                    }));
                    self.send_requests(vec![set, render], None);
                }
            }
        }
    }

    pub(crate) fn clear_split(&self, part: MarkPart) {
        if !self.splits_marks() {
            return;
        }
        match self.mark_target().0 {
            Some(media) => {
                self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                    media: Some(media),
                    compound: None,
                    timeline: None,
                    part: Some(part),
                }));
            }
            None if self.active_tab_empty() => {}
            None => self.send_request(Request::Timeline(TimelineCommand::MarksClear {
                part: Some(part),
            })),
        }
    }

    fn implied_frame(&self, is_in: bool, on_timeline: bool) -> Option<i64> {
        let p = self.project()?;
        let m = self.implied_media(p)?;
        let i = lookup::implied::reached(p, &p.open_sheet(), m, &m.marks)?;
        (i.is_in() == is_in && i.on_timeline() == on_timeline).then_some(i.frame())
    }

    fn go_to_mark(&self, sheet_id: &SheetId, is_in: bool) {
        if self.snap.viewer == ViewerMode::SourceTape
            && let Some((a, b)) = self.crossing_span()
        {
            self.seek(PlayerId::Source, if is_in { a } else { b - 1 }, false);
            return;
        }
        if let Some(marks) = self.snap.viewer_marks() {
            let mark = if is_in {
                marks.mark_in
            } else {
                marks.mark_out.map(|o| o - 1)
            };
            if let Some(f) = mark {
                self.seek(PlayerId::Source, f, false);
            }
            return;
        }
        match self.snap.source_at() {
            Some((media, _)) => {
                let Some(m) = self.project().and_then(|p| p.media(media)) else {
                    return;
                };
                let base = match self.snap.viewer {
                    ViewerMode::SourceTape | ViewerMode::MultiSource => self
                        .snap
                        .tape
                        .iter()
                        .find(|e| e.media == media)
                        .map_or(0, |e| e.start),
                    _ => 0,
                };
                let mark = if is_in {
                    m.marks.mark_in.or_else(|| self.implied_frame(true, false))
                } else {
                    (m.marks.mark_out.map(|o| o - 1)).or_else(|| self.implied_frame(false, false))
                };
                let tape = matches!(
                    self.snap.viewer,
                    ViewerMode::SourceTape | ViewerMode::MultiSource
                );
                if let (Some(f), Some(p)) = (mark, self.project()) {
                    let f = if tape { p.tape_frame(m, f) } else { f };
                    self.seek(PlayerId::Source, base + f, false);
                }
            }
            None => {
                let marks = self
                    .project()
                    .map(|p| p.marks(sheet_id).clone())
                    .unwrap_or_default();
                let mark = if is_in {
                    marks.mark_in.or_else(|| self.implied_frame(true, true))
                } else {
                    (marks.mark_out.map(|o| o - 1)).or_else(|| self.implied_frame(false, true))
                };
                if let Some(f) = mark {
                    self.seek(PlayerId::Timeline, f, false);
                }
            }
        }
    }

    pub(crate) fn delete_key(&mut self, sheet_id: &SheetId, lift: bool, gap: bool) {
        if self.delete_transition(sheet_id) {
            return;
        }
        let edit = self.desk.page == Page::Edit;
        if !self.snap.selection.ranges.is_empty() {
            let ranges = self
                .snap
                .selection
                .ranges
                .iter()
                .map(|r| RangeSpec {
                    start: TimeSpec::Frames(r.start),
                    end: RangeEnd::At(TimeSpec::Frames(r.end)),
                })
                .collect();
            self.send_request(Request::Edit(EditCommand::EditDeleteRanges {
                ranges,
                lift: lift || (gap && edit),
                across: edit,
                auto_select: edit,
            }));
            return;
        }
        let leaves = lift || (gap && edit);
        if self.delete_edit(sheet_id, lift, edit) || self.delete_gap(sheet_id, lift) {
            return;
        }
        let lift = leaves;
        let Some(p) = self.project() else { return };
        if let (Some(a), Some(b)) = (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out)
            && a < p.end(sheet_id)
        {
            self.send_request(Request::Edit(EditCommand::EditDeleteRange(
                EditDeleteRange {
                    range: RangeSpec {
                        start: TimeSpec::Frames(a),
                        end: RangeEnd::At(TimeSpec::Frames(b)),
                    },
                    lift,
                    across: edit,
                    auto_select: edit,
                    track: None,
                },
            )));
        } else {
            self.delete_selected(sheet_id, lift, edit);
        }
    }

    pub(crate) fn flush(&mut self) {
        self.timeline.flush_zoom();
        self.desk.flush_windows();
    }

    pub(crate) fn dress(&mut self, ctx: &egui::Context) {
        let theme = &self.snap.theme;
        if (self.desk.theme.as_ref()).is_none_or(|t| !Arc::ptr_eq(t, theme)) {
            theme::apply(ctx, theme);
            self.desk.theme = Some(theme.clone());
        }
    }

    pub(crate) fn ui(&mut self, ui: &mut egui::Ui) {
        self.sync_snapshot();
        let sheet_id = &self.shown_sheet();
        self.desk.kept.begin(ui.ctx(), &self.snap);
        self.draw(sheet_id, ui);
        self.desk.kept.end(ui.ctx());
    }

    fn draw(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let ctx = ui.ctx().clone();
        self.desk.close_unused_second();
        crate::panels::text::subtitles::show_fonts(&ctx, self.fonts());
        self.color.want_nothing();
        self.viewer.want_one();
        if let Some(t) = &mut self.desk.tiles {
            t.set_proxies(self.snap.proxy_dir.clone());
        }
        self.dress(&ctx);
        self.follow_project(sheet_id);
        self.sync_layout_prefs(sheet_id);
        self.follow_pass(sheet_id);
        self.sync_selection_follow(sheet_id);
        let title = match &self.snap.project {
            Some(p) => format!(
                "{} — vidcut",
                p.path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            None => "vidcut".to_string(),
        };
        if title != self.desk.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.desk.title = title;
        }
        if let Some(tiles) = &mut self.desk.tiles
            && let Some(drawer) = &self.desk.drawer
        {
            let (p, thumbs) = (self.snap.project(), &self.snap.thumbs);
            (self.timeline).begin_tiles((&mut **tiles, &drawer.render), p, thumbs);
        }
        self.desk.asked = self.asking();
        self.keys(sheet_id, &ctx);
        self.export_windows(sheet_id, &ctx);
        self.preferences_window(&ctx);
        self.keys_window(&ctx);
        self.help_window(&ctx);
        self.history_frame(&ctx);
        self.luts_frame();
        self.sound.plugins_frame(&self.live, &ctx);
        self.project_windows(sheet_id, &ctx);
        self.timeline_windows(&ctx);
        self.import_window(&ctx);
        self.clip_image_picks_tick();
        self.gallery_import_tick();
        self.relink_window(&ctx);
        self.remove_media_window(&ctx);
        self.delete_all_window(&ctx);
        self.stop_tracks_window(&ctx);
        self.speech_window(sheet_id, &ctx);
        self.isolation_prompt(&ctx);
        self.models_prompt(&ctx);
        self.motion_prompt(&ctx);
        self.ducking_windows(sheet_id, &ctx);
        self.track_dynamics_window(sheet_id, &ctx);
        self.grade_keys_dynamics_window(sheet_id, &ctx);
        self.gallery_windows(&ctx);
        self.path_settings_window(sheet_id, &ctx);
        self.bus_assign_window(sheet_id, &ctx);
        self.vca_assign_window(sheet_id, &ctx);
        self.bus_sends_window(sheet_id, &ctx);
        self.track_equalizer_window(sheet_id, &ctx);
        self.track_pan_window(sheet_id, &ctx);
        self.track_leveler_window(sheet_id, &ctx);
        self.transcription_window(sheet_id, &ctx);
        self.filler_words_window(&ctx);
        self.voices_window(&ctx);
        self.clip_info_window(&ctx);
        self.cache_manager_window(&ctx);
        self.sync_clips_window(&ctx);
        self.effects_search_window(sheet_id, &ctx);
        self.attributes_window(sheet_id, &ctx);
        self.registers_window(sheet_id, &ctx);
        self.layout_save_window(&ctx);
        self.palette_window(sheet_id, &ctx);
        let panel = theme::colors().panel;
        egui::Panel::top("top").frame(theme::bar()).show(ui, |ui| {
            theme::decorated(ui, Deco::Bar, |ui| {
                self.kept(ui, "top-bar", (), |s, ui| s.top_bar(sheet_id, ui))
            })
        });
        egui::Panel::bottom("status")
            .frame(theme::bar())
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Status, |ui| {
                    let dragging = self.timeline.drag().is_some();
                    self.kept(ui, "status-bar", dragging, |s, ui| {
                        s.status_bar(sheet_id, ui)
                    })
                })
            });
        self.history_own_window(&ctx);
        self.key_own_window(sheet_id, &ctx);
        if self.snap.project.is_none() {
            if !self.pages.has_preset() {
                self.set_page(sheet_id, Page::Cut);
            }
            egui::CentralPanel::default().show(ui, |ui| self.start_screen(ui));
            return;
        }
        self.sync_pool_once();
        if self.desk.page == Page::Effects {
            self.effects_page_ui(sheet_id, ui);
            if let Some(tiles) = &mut self.desk.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.desk.page == Page::Export {
            self.export_page_ui(sheet_id, ui);
            if let Some(tiles) = &mut self.desk.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.desk.page == Page::Audio {
            self.audio_page_ui(sheet_id, ui);
            if let Some(tiles) = &mut self.desk.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.desk.page == Page::Edit {
            self.edit_page_ui(sheet_id, ui);
            if let Some(tiles) = &mut self.desk.tiles {
                tiles.end_frame();
            }
            return;
        }
        let frame = theme::card(panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self
            .timeline_least(sheet_id, &spacing)
            .map_or(140.0, |h| h + chrome);
        let color = self.desk.page == Page::Color;
        if color {
            self.keep_color_group(sheet_id);
            self.color_group_windows(&ctx);
            self.version_name_window(&ctx);
        }
        let pool = match self.desk.left {
            LeftTab::Hidden => 0.0,
            _ => self.pool.least_height() + frame.total_margin().sum().y,
        };
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room - pool);
        let mut palette = 0.0;
        if color {
            let cap = (bottom - least).max(chrome);
            let inner = cap - frame.total_margin().sum().y;
            let p = self
                .pages
                .panel_prep(ui, egui::Panel::bottom("primaries"), "primaries", true, cap)
                .max_size(cap)
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| {
                        self.primaries_panel(sheet_id, ui, inner)
                    })
                })
                .response
                .rect;
            palette = rect.height();
            self.pages.panel_note(ui, "primaries", true, rect);
            self.expanded_curves_window(sheet_id, &ctx);
        }
        let size = match color {
            true => least,
            false => wanted.min(bottom).max(least),
        };
        let most = match color {
            true => (bottom - palette).max(least),
            false => f32::INFINITY,
        };
        let tl_id = if color { "color-timeline" } else { "timeline" };
        let tl_panel = self
            .pages
            .panel_prep(ui, egui::Panel::bottom(tl_id), tl_id, true, size)
            .min_size(least)
            .max_size(most)
            .frame(frame);
        let tl_rect = tl_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, tl_id, true, tl_rect);
        if color && !self.export.clips_hidden() {
            egui::Panel::bottom("color-clips")
                .resizable(false)
                .exact_size(crate::panels::export::thumbnail_timeline::CLIPS_HEIGHT)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.thumbnail_timeline(sheet_id, ui))
                });
        }
        if self
            .pages
            .opened(Page::Cut, vidcut_commands::GuiPanel::Mixer)
            == Some(true)
        {
            let mixer_panel = self
                .pages
                .panel_prep(ui, egui::Panel::right("mixer"), "mixer", false, 320.0)
                .frame(theme::card(panel));
            let rect = mixer_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.mixer_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "mixer", false, rect);
        }
        if color && !self.color.nodes_wide() {
            let nodes_panel = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::right("color-nodes"),
                    "color-nodes",
                    false,
                    380.0,
                )
                .min_size(220.0)
                .frame(theme::card(panel));
            let rect = nodes_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.grade_nodes_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "color-nodes", false, rect);
        }
        let left = (self.desk.left != LeftTab::Hidden).then(|| {
            let pool_panel = self
                .pages
                .panel_prep(ui, egui::Panel::left("pool"), "pool", false, 430.0)
                .min_size(260.0)
                .frame(theme::card(panel));
            let rect = pool_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| {
                        self.left_tick(sheet_id, ui);
                        let moves = !matches!(
                            self.desk.left,
                            LeftTab::Pool
                                | LeftTab::Transitions
                                | LeftTab::Titles
                                | LeftTab::Effects
                        );
                        let at = moves.then(|| self.positions());
                        self.kept(ui, "left-content", at, |s, ui| s.left_content(sheet_id, ui));
                    })
                })
                .response
                .rect;
            self.pages.panel_note(ui, "pool", false, rect);
            rect
        });
        if color {
            let gallery_panel = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::left("color-gallery"),
                    "color-gallery",
                    false,
                    260.0,
                )
                .min_size(140.0)
                .frame(theme::card(panel));
            let rect = gallery_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.gallery_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "color-gallery", false, rect);
        }
        if left.is_none() {
            egui::Panel::top("left-tabs")
                .resizable(false)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| {
                        self.left_tick(sheet_id, ui);
                        self.pool.pool_gone(ui.ctx());
                    })
                });
        }
        let viewer = egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.viewer_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.settle_picture_wheel(sheet_id, &ctx);
        if let Some(tiles) = &mut self.desk.tiles {
            tiles.end_frame();
        }
        self.media_drag_overlay(&ctx);
        self.drop_hint(&ctx, left.unwrap_or(viewer));
    }

    pub(crate) fn positions(&self) -> [i64; 2] {
        PlayerId::ALL.map(|id| self.snap.player(id).position)
    }

    fn left_tick(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.kept(ui, "left-tabs", (), Self::left_tabs);
        if self.desk.left != LeftTab::Pool {
            self.pool.pool_gone(ui.ctx());
        }
        if self.desk.left != LeftTab::Titles {
            self.end_title_hover();
        }
        if self.desk.left != LeftTab::Inspector {
            self.leave_inspector(sheet_id);
            self.watch_inspector(sheet_id);
            self.settle_transition_drafts(sheet_id, None, ui.ctx());
        }
        if self.desk.left != LeftTab::Keyframes && !self.pages.key_tray() {
            self.keys.leave();
        }
        self.sync_tick();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Pages,
    Modes,
    Notices,
    Format,
    Edited,
    Decoding,
    Pid,
    Version,
}

const NOTICE_FADE: f64 = 1.0;

impl Workspace {
    pub(crate) fn scopes_menu(&self, ui: &mut egui::Ui) {
        crate::panels::scopes::scopes_menu(self.snap.scopes, &self.live, ui);
    }

    pub(crate) fn scope_column(
        &mut self,
        area: egui::Rect,
        shows: bool,
        ppp: f32,
    ) -> (
        egui::Rect,
        Vec<(vidcut_settings::preferences::Scope, egui::Rect)>,
    ) {
        let layout = crate::panels::scopes::scope_column(self.snap.scopes, area, shows, ppp);
        *self.color.scope_want_mut() = layout.want;
        (layout.picture, layout.plots)
    }

    pub(crate) fn paint_scopes(
        &self,
        ui: &egui::Ui,
        plots: &[(vidcut_settings::preferences::Scope, egui::Rect)],
    ) {
        crate::panels::scopes::paint_scopes(
            self.snap.scopes,
            self.color.scope_pictures(),
            &self.live,
            ui,
            plots,
        );
    }

    pub(crate) fn current_color_group(&self) -> Option<vidcut_project::model::ColorGroupId> {
        self.color.groups().current(self.project())
    }

    pub(crate) fn keep_color_group(&mut self, sheet_id: &SheetId) {
        let clip = self.color_clip();
        let group = self.color_group(sheet_id);
        self.color.groups_mut().keep(clip, group);
    }

    pub(crate) fn set_color_group(
        &mut self,
        id: vidcut_project::model::ColorGroupId,
    ) -> Result<(), String> {
        self.color.groups_mut().set(self.snap.project(), id)
    }

    pub(crate) fn group_act(
        &mut self,
        sheet_id: &SheetId,
        act: crate::panels::color_groups::GroupAct,
        clips: Vec<ClipId>,
    ) {
        match self
            .color
            .groups_mut()
            .act(self.snap.project(), sheet_id, act, clips)
        {
            crate::panels::color_groups::GroupReply::None => {}
            crate::panels::color_groups::GroupReply::Send(req) => self.send_request(*req),
            crate::panels::color_groups::GroupReply::NameVersion(group, n) => {
                self.name_group_version(group, n)
            }
        }
    }

    pub(crate) fn color_group_windows(&mut self, ctx: &egui::Context) {
        let reqs = self.color.groups_mut().windows(self.snap.project(), ctx);
        for req in reqs {
            self.send_request(req);
        }
    }

    fn apply_library_actions(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        actions: Vec<crate::panels::library::LibraryAction>,
    ) {
        use crate::panels::library::{LibraryAction, LibraryDrag};
        for act in actions {
            match act {
                LibraryAction::Send(req) => self.send_request(*req),
                LibraryAction::SendAsking(req) => self.send_asking_request(sheet_id, *req),
                LibraryAction::ToggleFavorite(key) => self.toggle_favorite_effect(&key),
                LibraryAction::AddTitle(template) => self.add_title_template(ctx, &template),
                LibraryAction::TitlePreview(shown) => self
                    .live
                    .preview(crate::bridge::Preview::FreeTitle(shown.map(|t| *t))),
                LibraryAction::ShowBins(on) => self.pages.show_bins(on),
                LibraryAction::SetBin(bin) => self.pages.set_bin(bin),
                LibraryAction::StartDrag(drag) => match drag {
                    LibraryDrag::Adjustment(len, press) => {
                        self.timeline.start_adjustment_drag(len, press)
                    }
                    LibraryDrag::Effect(card, press) => {
                        self.timeline.start_effect_drag(card, press)
                    }
                    LibraryDrag::AudioPlugin(format, id, label, press) => self
                        .timeline
                        .start_audio_plugin_drag(format, id, label, press),
                    LibraryDrag::Generator(card, len, press) => {
                        self.timeline.start_generator_drag(card, len, press)
                    }
                    LibraryDrag::Transition(card, press) => {
                        self.timeline.start_transition_drag(card, press)
                    }
                    LibraryDrag::AudioTransition(card, press) => {
                        self.timeline.start_audio_transition_drag(card, press)
                    }
                    LibraryDrag::Title(t, press) => {
                        if let Some(p) = self.project_shared() {
                            self.timeline.start_title_drag(&p, *t, press);
                        }
                    }
                    LibraryDrag::Look(name, press) => self.timeline.start_look_drag(name, press),
                },
            }
        }
    }

    fn with_library(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        run: impl FnOnce(
            &mut crate::panels::library::LibraryUi,
            &crate::panels::library::LibraryEnv<'_>,
        ) -> Vec<crate::panels::library::LibraryAction>,
    ) {
        let plugins = self.sound.plugins_by_category();
        let scanning_plugins = self.sound.scanning_plugins();
        let title_looks = self
            .inspector
            .looks(vidcut_settings::looks::LookKind::Titles)
            .to_vec();
        let subtitle_looks = self
            .inspector
            .looks(vidcut_settings::looks::LookKind::Subtitles)
            .to_vec();
        let timeline_dragging = self.timeline.drag().is_some();
        let mut library = std::mem::take(&mut self.library);
        let transition_params =
            |k: &vidcut_project::model::PictureTransition| self.selected_transition_params(k);
        let audio_transition_params =
            |k: vidcut_project::model::AudioTransition| self.selected_audio_transition_params(k);
        let env = crate::panels::library::LibraryEnv {
            project: self.snap.project(),
            sheet_id,
            page: self.desk.page,
            position: self.snap.timeline.position,
            selection: &self.snap.selection.clips,
            favorites: &self.snap.favorite_effects,
            audio_plugins: &plugins,
            scanning_plugins,
            title_looks: &title_looks,
            subtitle_looks: &subtitle_looks,
            timeline_dragging,
            transition_params: &transition_params,
            audio_transition_params: &audio_transition_params,
        };
        let actions = run(&mut library, &env);
        self.library = library;
        self.apply_library_actions(sheet_id, ctx, actions);
    }

    pub(crate) fn is_favorite_effect(&self, key: &str) -> bool {
        self.snap.favorite_effects.iter().any(|k| k == key)
    }

    pub(crate) fn toggle_favorite_effect(&self, key: &str) {
        self.send_request(Request::Picture(
            vidcut_commands::PictureCommand::EffectsFavorites {
                add: None,
                remove: None,
                toggle: Some(key.to_string()),
            },
        ));
    }

    pub(crate) fn library_titles_shown(&self) -> bool {
        use crate::panels::library::Bin;
        let e = self.pages.edit();
        self.desk.page == Page::Edit
            && e.visible(crate::pages::edit_page::EditLeft::Effects)
            && (e.bin.parts().contains(&Bin::Titles) || e.bin == Bin::Favorites)
    }

    pub(crate) fn library_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.pool.unfocus();
        let bins = self.pages.edit().bins;
        let bin = self.pages.edit().bin;
        let ctx = ui.ctx().clone();
        self.with_library(sheet_id, &ctx, |lib, env| lib.panel(ui, env, bins, bin));
    }

    pub(crate) fn effects_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.with_library(sheet_id, &ctx, |lib, env| lib.effects_panel(ui, env));
    }

    pub(crate) fn transitions_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.with_library(sheet_id, &ctx, |lib, env| lib.transitions_panel(ui, env));
    }

    pub(crate) fn titles_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.with_library(sheet_id, &ctx, |lib, env| lib.titles_panel(ui, env));
    }

    pub(crate) fn open_effects_search(&mut self) {
        self.library.open_effects_search(self.desk.page);
    }

    pub(crate) fn effects_search_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if !self.library.effects_search_open() {
            return;
        }
        let color_target = if self.desk.page == Page::Color {
            self.grade_shown(sheet_id).and_then(|(of, _, stored)| {
                let n = self.color.current_grade_node(&stored).or(Some(1))?;
                let d = stored.node(n)?;
                (!d.locked && matches!(d.tool, vidcut_project::model::GradeTool::Corrector(_)))
                    .then_some((of, n))
            })
        } else {
            None
        };
        let color_clip = self.color_clip();
        let enabled_plugins = self.sound.enabled_plugins();
        let audio_only_edit = self
            .timeline
            .edit()
            .is_some_and(|e| e.side == crate::panels::timeline::Side::Audio);
        let mut library = std::mem::take(&mut self.library);
        let transition_params =
            |k: &vidcut_project::model::PictureTransition| self.selected_transition_params(k);
        let audio_transition_params =
            |k: vidcut_project::model::AudioTransition| self.selected_audio_transition_params(k);
        let env = crate::panels::library::SearchEnv {
            project: self.snap.project(),
            sheet_id,
            page: self.desk.page,
            position: self.snap.timeline.position,
            selection: &self.snap.selection.clips,
            color_clip,
            color_target,
            favorites: &self.snap.favorite_effects,
            enabled_plugins: &enabled_plugins,
            audio_only_edit,
            transition_params: &transition_params,
            audio_transition_params: &audio_transition_params,
        };
        let actions = library.effects_search_window(ctx, &env);
        self.library = library;
        self.apply_library_actions(sheet_id, ctx, actions);
    }

    pub(crate) fn left_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (LeftTab::Pool, "Media"),
                (LeftTab::SyncBin, "Sync Bin"),
                (LeftTab::Transitions, "Transitions"),
                (LeftTab::Titles, "Titles"),
                (LeftTab::Effects, "Effects"),
                (LeftTab::Inspector, "Inspector"),
                (LeftTab::Keyframes, "Keyframes"),
            ] {
                if ui.selectable_label(self.desk.left == tab, label).clicked() {
                    self.desk.left =
                        crate::panels::library::title_browser::tab_after_click(self.desk.left, tab);
                    ui.ctx().request_repaint();
                    if tab == LeftTab::SyncBin {
                        self.show_timeline();
                    }
                }
            }
        });
    }

    pub(crate) fn add_title_template(
        &mut self,
        ctx: &egui::Context,
        template: &crate::controls::title::Template,
    ) {
        let mut add = template.titles_add();
        add.at = Some(vidcut_project::time::TimeSpec::Frames(
            self.snap.timeline.position,
        ));
        if self.desk.page == Page::Edit {
            add.gap = true;
        }
        self.inspector
            .add_title_after(crate::controls::ask::Ask::send_request(
                &self.live,
                ctx,
                Request::Picture(vidcut_commands::PictureCommand::TitlesAdd(add)),
            ));
    }

    pub(crate) fn end_title_hover(&mut self) {
        if self.library.end_title_hover() {
            self.live.preview(crate::bridge::Preview::FreeTitle(None));
        }
    }

    pub(crate) fn voices_window(&mut self, ctx: &egui::Context) {
        let reply = self
            .text
            .voices_window(&self.live, ctx, self.snap.project.is_some());
        for req in reply.send {
            self.send_request(req);
        }
        if reply.open_jobs {
            self.export.open_jobs();
        }
    }

    fn apply_speech_reply(&mut self, reply: crate::panels::text::speech::SpeechReply) {
        for req in reply.send {
            self.send_request(req);
        }
        if reply.open_jobs {
            self.export.open_jobs();
        }
    }

    pub(crate) fn open_speech(&mut self) {
        if self.text.open_speech(self.snap.project.is_some()) {
            self.inspector.reread_looks();
        }
    }

    pub(crate) fn open_transcribe(&mut self, media: Vec<MediaId>) {
        if self
            .text
            .open_transcribe(self.snap.project.is_some(), media)
        {
            self.inspector.reread_looks();
        }
    }

    pub(crate) fn time_words(
        &mut self,
        sheet_id: &SheetId,
        track: vidcut_project::model::SubtitleTrackId,
    ) {
        let reply = self.text.time_words(self.snap.project(), sheet_id, track);
        self.apply_speech_reply(reply);
    }

    pub(crate) fn update_word_timings(
        &mut self,
        sheet_id: &SheetId,
        track: vidcut_project::model::SubtitleTrackId,
        cue: CueId,
    ) {
        let reply = self
            .text
            .update_word_timings(self.snap.project(), sheet_id, track, cue);
        self.apply_speech_reply(reply);
    }

    pub(crate) fn speech_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let looks = match self.text.speech_open() && self.snap.project.is_some() {
            true => self
                .inspector
                .looks(vidcut_settings::looks::LookKind::Subtitles),
            false => &[],
        };
        let reply = self.text.speech_window(
            self.snap.project(),
            sheet_id,
            &self.snap.transcribed,
            looks,
            ctx,
        );
        self.apply_speech_reply(reply);
    }

    pub(crate) fn open_registers(&mut self, mode: crate::panels::color::registers::RegisterMode) {
        if self.desk.page == Page::Export {
            return;
        }
        self.send_request(Request::Project(ProjectCommand::RegistersList {
            scope: None,
        }));
        *self.color.registers_mut() =
            Some(crate::panels::color::registers::RegistersDialog::new(mode));
    }

    pub(crate) fn registers_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.color.registers_mut().take() else {
            return;
        };
        let slots = match d.scope {
            vidcut_commands::RegisterScope::Project => &self.snap.registers.project,
            vidcut_commands::RegisterScope::Global => &self.snap.registers.global,
        };
        let source_clip = self
            .snap
            .selection
            .clips
            .iter()
            .find(|&&id| {
                self.project()
                    .is_some_and(|p| p.clip(sheet_id, id).is_some_and(|c| c.video))
            })
            .or(self.snap.selection.clips.first())
            .copied()
            .or_else(|| self.valid_pinned_clip(sheet_id));
        let env = crate::panels::color::registers::RegistersEnv {
            slots,
            source_clip,
            targets: &self.snap.selection.clips,
            project_open: self.snap.project.is_some(),
            can_apply: self.snap.project.is_some() && self.desk.page != Page::Export,
        };
        let (keep, send) = d.show(ctx, &env);
        for req in send {
            self.send_request(req);
        }
        if keep {
            *self.color.registers_mut() = Some(d);
        }
    }

    fn window_tracks_running(&self) -> Vec<vidcut_commands::JobId> {
        self.snap
            .jobs
            .iter()
            .filter(|j| j.unfinished() && j.kind == vidcut_commands::JobKind::WindowTrack)
            .map(|j| j.id)
            .collect()
    }

    pub(crate) fn tracker_state(
        &self,
        grade: &vidcut_project::model::Grade,
        (of, n, frame): (&vidcut_project::lookup::grade::GradeOf, u32, i64),
    ) -> (bool, bool, bool) {
        let height = self.project().map_or(1.0, |p| p.frame_size()[1]);
        self.color
            .tracker()
            .state(height, grade, *self.color.window(), (of, n, frame))
    }

    pub(crate) fn tracker_option_act(
        &mut self,
        (of, grade): (
            &vidcut_project::lookup::grade::GradeOf,
            &vidcut_project::model::Grade,
        ),
        n: u32,
        act: crate::panels::color::tracker_graph::TrackerOption,
    ) {
        *self.color.graded_mut() = None;
        let height = self.snap.project().map_or(1.0, |p| p.frame_size()[1]);
        let win = *self.color.window();
        let req = self.color.tracker_mut().option_act(
            height,
            win,
            self.snap.timeline.position,
            (of, grade),
            n,
            act,
        );
        if let Some(req) = req {
            self.send_request(req);
        }
    }

    pub(crate) fn tracker_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        grade: &vidcut_project::model::Grade,
        (of, n, frame): (&vidcut_project::lookup::grade::GradeOf, u32, i64),
    ) {
        let running = !self.window_tracks_running().is_empty();
        let win = *self.color.window();
        let out = self.color.tracker_mut().body(
            ui,
            self.snap.project(),
            sheet_id,
            grade,
            win,
            running,
            (of, n, frame),
        );
        if let Some(req) = out.seek {
            self.send_request(req);
        }
        if let Some(g) = out.go {
            self.window_track_go(sheet_id, g);
        }
    }

    pub(crate) fn tracker_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if let Some(go) =
            crate::panels::color::window_tracker::TrackerPalette::menu(ui, &self.snap.bindings)
        {
            self.window_track_go(sheet_id, go);
        }
    }

    pub(crate) fn window_track_go(
        &mut self,
        sheet_id: &SheetId,
        go: crate::panels::color::window_tracker::TrackGo,
    ) {
        let running = self.window_tracks_running();
        if go == crate::panels::color::window_tracker::TrackGo::Stop {
            let empty = vidcut_project::model::Grade::default();
            for req in self
                .color
                .tracker_mut()
                .track_go_requests(
                    go,
                    &running,
                    None,
                    self.snap.timeline.position,
                    (
                        &vidcut_project::lookup::grade::GradeOf::Timeline,
                        0,
                        0,
                        &empty,
                    ),
                )
                .unwrap_or_default()
            {
                self.send_request(req);
            }
            return;
        }
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            return;
        };
        let Some(n) = self.color.current_grade_node(&stored) else {
            return;
        };
        let clip_span = of.clip().and_then(|id| {
            self.snap
                .project()
                .and_then(|p| p.clip(sheet_id, id))
                .map(|c| (c.start, c.end() - 1))
        });
        let win = *self.color.window();
        match self.color.tracker_mut().track_go_requests(
            go,
            &running,
            clip_span,
            self.snap.timeline.position,
            (&of, n, win, &stored),
        ) {
            Ok(reqs) => {
                for req in reqs {
                    self.send_request(req);
                }
            }
            Err(Some(msg)) => self.say(msg),
            Err(None) => {}
        }
    }

    pub(crate) fn version_act(
        &mut self,
        sheet_id: &SheetId,
        act: crate::panels::color::versions::VersionAct,
        clips: (ClipId, Vec<ClipId>),
    ) {
        let req = self
            .color
            .versions_mut()
            .act(self.snap.project(), sheet_id, act, clips);
        if let Some(req) = req {
            self.send_request(req);
        }
    }

    pub(crate) fn name_group_version(
        &mut self,
        group: vidcut_project::model::ColorGroupId,
        version: Option<usize>,
    ) {
        self.color
            .versions_mut()
            .name_group(self.snap.project(), group, version);
    }

    pub(crate) fn version_name_window(&mut self, ctx: &egui::Context) {
        let req = self
            .color
            .versions_mut()
            .name_window(self.snap.project(), ctx);
        if let Some(req) = req {
            self.send_request(req);
        }
    }

    pub(crate) fn grade_version_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if let Some(action) =
            crate::panels::color::versions::Versions::menu(ui, &self.snap.bindings)
        {
            self.grade_version_key(sheet_id, action);
        }
    }

    pub(crate) fn grade_version_key(
        &mut self,
        sheet_id: &SheetId,
        action: vidcut_settings::shortcuts::Action,
    ) {
        let group = self
            .shown_level(sheet_id)
            .group()
            .and_then(|_| self.color_group(sheet_id));
        let clips = if group.is_some() {
            Vec::new()
        } else {
            self.strip_targets()
        };
        if let Some(req) =
            crate::panels::color::versions::Versions::key_request(group, clips, action)
        {
            self.send_request(req);
        }
    }

    fn grade_keys_view<'a>(
        &'a self,
        sheet_id: &'a SheetId,
        shown: Option<(
            vidcut_project::lookup::grade::GradeOf,
            vidcut_project::model::Grade,
        )>,
        play_tc: &'a str,
        mode: crate::panels::color::grade_keys::KeyMode,
    ) -> crate::panels::color::grade_keys::GradeKeysView<'a> {
        let current_node = shown
            .as_ref()
            .and_then(|(_, g)| self.color.current_grade_node(g));
        let key_node = shown
            .as_ref()
            .map_or(Err("Move the playhead over a clip"), |(of, g)| {
                self.color.grade_key_node(of, g, mode)
            });
        crate::panels::color::grade_keys::GradeKeysView {
            project: self.snap.project(),
            sheet_id,
            page: self.desk.page,
            shown,
            level: self.shown_level(sheet_id),
            current_node,
            key_node,
            play: self.snap.timeline.position,
            fps: self.fps().as_f64(),
            play_tc,
        }
    }

    fn apply_grade_keys_reply(&mut self, reply: crate::panels::color::grade_keys::GradeKeysReply) {
        if let Some((at, fast)) = reply.seek {
            self.seek(crate::bridge::PlayerId::Timeline, at, fast);
        }
        for (send, label) in reply.batches {
            self.send_requests(send, label);
        }
    }

    pub(crate) fn grade_key_cmd_why(
        &self,
        sheet_id: &SheetId,
        cmd: crate::controls::keyframe::KeyCmd,
    ) -> Option<&'static str> {
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        let mode = self.color.grade_keys().mode;
        let view = self.grade_keys_view(sheet_id, shown, "", mode);
        crate::panels::color::grade_keys::grade_key_cmd_why(&view, cmd)
    }

    pub(crate) fn grade_key_times(&self, sheet_id: &SheetId) -> Option<Vec<i64>> {
        if self.desk.page != Page::Color {
            return None;
        }
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        let mode = self.color.grade_keys().mode;
        let view = self.grade_keys_view(sheet_id, shown, "", mode);
        crate::panels::color::grade_keys::grade_key_times(&view)
    }

    pub(crate) fn grade_key_cmd(
        &mut self,
        sheet_id: &SheetId,
        cmd: crate::controls::keyframe::KeyCmd,
    ) {
        if cmd == crate::controls::keyframe::KeyCmd::Add {
            self.add_grade_key(sheet_id, vidcut_project::model::GradeKeyKind::Dynamic);
            return;
        }
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        let mut keys = std::mem::take(self.color.grade_keys_mut());
        let reply = {
            let view = self.grade_keys_view(sheet_id, shown, "", keys.mode);
            keys.cmd(&view, cmd)
        };
        *self.color.grade_keys_mut() = keys;
        self.apply_grade_keys_reply(reply);
    }

    pub(crate) fn add_grade_key(
        &mut self,
        sheet_id: &SheetId,
        kind: vidcut_project::model::GradeKeyKind,
    ) {
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        if matches!(of, vidcut_project::lookup::grade::GradeOf::Group(..)) {
            return;
        }
        self.settle_grade(sheet_id, &of, &g);
        let mut keys = std::mem::take(self.color.grade_keys_mut());
        let reply = {
            let view = self.grade_keys_view(sheet_id, Some((of, g)), "", keys.mode);
            keys.add_key(&view, kind)
        };
        *self.color.grade_keys_mut() = keys;
        self.apply_grade_keys_reply(reply);
    }

    pub(crate) fn static_key_item(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if self.desk.page != Page::Color {
            return;
        }
        let shortcut = self
            .snap
            .bindings
            .first(vidcut_settings::shortcuts::Action::AddStaticKeyframe);
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        let clicked = {
            let mode = self.color.grade_keys().mode;
            let view = self.grade_keys_view(sheet_id, shown, "", mode);
            crate::panels::color::grade_keys::static_key_item(ui, &view, shortcut)
        };
        if clicked {
            self.add_grade_key(sheet_id, vidcut_project::model::GradeKeyKind::Static);
        }
    }

    fn grade_keys_dynamics_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some((mut start, mut end)) = self.color.grade_keys().dynamics_prompt() else {
            return;
        };
        let mut open = true;
        let (mut ok, mut cancel) = (false, false);
        crate::controls::dialog::window(ctx, "Dynamic Attributes", &mut open, |ui| {
            crate::controls::dialog::form(ui, "dynamics-form", |ui| {
                crate::controls::dialog::row(ui, "Start", |ui| {
                    ui.add(crate::controls::number::slider(
                        &mut start,
                        0..=vidcut_project::grade_keys::LAST_PROFILE,
                    ));
                });
                crate::controls::dialog::row(ui, "End", |ui| {
                    ui.add(crate::controls::number::slider(
                        &mut end,
                        0..=vidcut_project::grade_keys::LAST_PROFILE,
                    ));
                });
            });
            crate::panels::color::grade_keys::dynamics_curve(ui, start, end);
            crate::controls::dialog::footer(ui, |ui| {
                ok = crate::controls::dialog::main_button(ui, "OK", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if ok {
            let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
            let play_tc = self.tc(self.snap.timeline.position);
            let mut keys = std::mem::take(self.color.grade_keys_mut());
            let reply = {
                let view = self.grade_keys_view(sheet_id, shown, &play_tc, keys.mode);
                keys.apply_dynamics(&view, start, end)
            };
            *self.color.grade_keys_mut() = keys;
            self.apply_grade_keys_reply(reply);
        } else if open && !cancel {
            self.color.grade_keys_mut().set_dynamics(start, end);
        } else {
            self.color.grade_keys_mut().cancel_dynamics();
        }
    }

    fn gallery_windows(&mut self, ctx: &egui::Context) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if let Some(name) = self
            .color
            .gallery_mut()
            .remove_album_prompt(&p, &self.snap.powergrades)
        {
            let (mut open, mut delete, mut cancel) = (true, false, false);
            crate::controls::dialog::window(ctx, "Remove Album", &mut open, |ui| {
                ui.label(format!("Delete {name} and its stills?"));
                crate::controls::dialog::footer(ui, |ui| {
                    delete = crate::controls::dialog::main_button(ui, "Delete", true);
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if delete {
                if let Some(req) = self.color.gallery_mut().answer_remove_album(true) {
                    self.send_request(req);
                }
            } else if !open || cancel {
                self.color.gallery_mut().answer_remove_album(false);
            }
        }
        let mut use_labels = p.settings.use_labels_on_still_export;
        let has_lut = p.settings.viewer_lut_file().is_some();
        let (mut open, mut export, mut cancel, mut labels_changed) = (true, false, false, false);
        let mut drawn = false;
        if let Some(dlg) = self.color.gallery_mut().export_stills_mut() {
            drawn = true;
            let title = match dlg.with_display_lut {
                true => "Export With Display LUT",
                false => "Export Stills",
            };
            crate::controls::dialog::window(ctx, title, &mut open, |ui| {
                crate::controls::dialog::form(ui, "export-stills-form", |ui| {
                    crate::controls::dialog::row(ui, "Folder", |ui| {
                        ui.add(egui::TextEdit::singleline(&mut dlg.folder).desired_width(210.0));
                        if let Some(picked) = &dlg.picking_folder
                            && let Some(got) = picked.take()
                        {
                            dlg.picking_folder = None;
                            if let Some(dir) = got {
                                dlg.folder = dir.to_string_lossy().into_owned();
                            }
                        }
                        if ui.button("Browse").clicked() {
                            dlg.picking_folder = Some(crate::controls::ask::Picked::folder(
                                ui.ctx(),
                                "Export Folder",
                            ));
                        }
                    });
                    crate::controls::dialog::row(ui, "Format", |ui| {
                        crate::controls::dialog::pick(
                            ui,
                            "still-export-format",
                            &mut dlg.format,
                            vidcut_project::model::StillFormat::ALL,
                            |fmt| fmt.label(),
                        );
                    });
                    crate::controls::dialog::row(ui, "Prefix", |ui| {
                        ui.add(egui::TextEdit::singleline(&mut dlg.prefix).desired_width(210.0));
                    });
                    crate::controls::dialog::row(ui, "Labels", |ui| {
                        labels_changed = ui
                            .checkbox(&mut use_labels, "Use Labels on Still Export")
                            .clicked();
                    });
                });
                if dlg.with_display_lut && !has_lut {
                    crate::controls::dialog::note(ui, "No Display LUT Selected");
                }
                let ready = !dlg.folder.trim().is_empty();
                crate::controls::dialog::footer(ui, |ui| {
                    export = crate::controls::dialog::main_button(ui, "Export", ready);
                    cancel = ui.button("Cancel").clicked();
                });
            });
        }
        if drawn {
            if labels_changed {
                self.send_request(Request::Project(ProjectCommand::ProjectSet(
                    vidcut_commands::ProjectSet {
                        use_labels_on_still_export: Some(use_labels),
                        ..Default::default()
                    },
                )));
            }
            if export {
                if let Some(req) = self.color.gallery_mut().finish_export_stills(true) {
                    self.send_request(req);
                }
            } else if !open || cancel {
                self.color.gallery_mut().finish_export_stills(false);
            }
        }
    }

    fn filler_words_window(&mut self, ctx: &egui::Context) {
        if self.text.filler_words_tick() {
            self.reread_preferences(ctx);
        }
        let Some(p) = self.project_shared() else {
            return;
        };
        let preferred = self.snap.fillers.clone();
        let mut open = true;
        let mut change = None;
        let mut shown = false;
        if let (Some(e), error, saving) = self.text.filler_words_parts() {
            shown = true;
            let error = error.map(str::to_owned);
            crate::controls::dialog::window(ctx, "Filler Words", &mut open, |ui| {
                change = crate::panels::text::fillers::editor(
                    ui,
                    e,
                    Some(&p.settings.fillers),
                    &preferred,
                    saving,
                );
                if let Some(error) = error {
                    crate::controls::dialog::warn(ui, error);
                }
            });
        }
        if shown && !open {
            self.text.close_filler_words();
        }
        if let Some(change) = change {
            self.text.save_filler_words(&self.live, ctx, change);
        }
    }

    pub(crate) fn grade_keys_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        if let Some((of, g)) = &shown {
            self.settle_grade(sheet_id, of, g);
        }
        let play_tc = self.tc(self.snap.timeline.position);
        let mut keys = std::mem::take(self.color.grade_keys_mut());
        let reply = {
            let view = self.grade_keys_view(sheet_id, shown, &play_tc, keys.mode);
            keys.panel(ui, &view)
        };
        *self.color.grade_keys_mut() = keys;
        self.apply_grade_keys_reply(reply);
    }

    pub(crate) fn pick_path(&mut self, k: u32) -> Result<(), String> {
        if k == 0 {
            self.color.set_path_pick(None);
            return Ok(());
        }
        let p = self.project_shared().ok_or("Open a project first")?;
        let clip = (self.effects_clip())
            .and_then(|id| p.clip(&p.open_sheet(), id))
            .ok_or("There is no clip at the playhead")?;
        let node = (self.color.picked())
            .ok_or("Select a tracker first")?
            .to_string();
        let comp = crate::pages::effects_page::stored_composition(&clip);
        let t = (comp.node(&node).and_then(|n| n.tool.tracker()))
            .ok_or_else(|| format!("{node} is not a tracker"))?;
        let pattern = (k as usize).checked_sub(1).and_then(|i| t.patterns.get(i));
        if pattern.is_none_or(|x| x.path.is_none()) {
            return Err(format!("pattern {k} of {node} has no motion path"));
        }
        self.color
            .set_path_pick(Some(crate::panels::color::tracker_paths::PathPick {
                clip: clip.id,
                node,
                pattern: k as usize - 1,
            }));
        Ok(())
    }

    pub(crate) fn picked_path(&self) -> Option<u32> {
        let pick = self.color.path_pick().as_ref()?;
        let shown = self.effects_clip().is_some_and(|c| c == pick.clip);
        let active = self.color.picked() == Some(pick.node.as_str());
        (shown && active).then(|| pick.pattern as u32 + 1)
    }

    pub(crate) fn tracker_paths(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
        pair: (
            &vidcut_project::model::Clip,
            &vidcut_project::model::Composition,
        ),
    ) {
        let rev = self.snap.project().map_or(0, |p| p.rev);
        if let Some(req) = self
            .color
            .path_state()
            .tracker_paths(ui, resp, picture, rev, pair)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn delete_path_points(&mut self, sheet_id: &SheetId) -> bool {
        let picked_active = self.picked_path().is_some();
        let clip_comp = self
            .color
            .path_pick_mut()
            .as_ref()
            .and_then(|pick| {
                self.snap
                    .project()
                    .and_then(|p| p.clip(sheet_id, pick.clip))
            })
            .map(|clip| {
                let comp = crate::pages::effects_page::stored_composition(&clip);
                (clip, comp)
            });
        let pair = clip_comp.as_ref().map(|(c, comp)| (&**c, comp));
        let (used, req) = self.color.path_state().delete_points(picked_active, pair);
        if let Some(req) = req {
            self.send_request(req);
        }
        used
    }

    pub(crate) fn path_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: &vidcut_project::model::Clip,
    ) {
        let picked_active = self.picked_path().is_some();
        if self
            .color
            .path_state()
            .path_tools(ui, clip.id, picked_active)
        {
            self.delete_path_points(sheet_id);
        }
    }

    pub(crate) fn thumbnail_timeline(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let group = self.current_color_group();
        let clip_mode = self.shown_level(sheet_id).group().is_none();
        let mut grouping = None;
        let mut versioning = None;
        let mut version_menu = |ui: &mut egui::Ui, p: &Project, clip: ClipId| {
            let mut act = None;
            crate::panels::color::versions::version_items(
                ui,
                p,
                sheet_id,
                (clip, clip_mode),
                &mut act,
            );
            versioning = act.map(|a| (a, clip));
        };
        let mut group_menu = |ui: &mut egui::Ui, p: &Project, clip: ClipId| {
            let mut act = None;
            crate::panels::color_groups::group_items(ui, p, sheet_id, (clip, group), &mut act);
            grouping = act.map(|a| (a, clip));
        };
        let mut env = crate::panels::export::thumbnail_timeline::StripEnv {
            project: self.project_shared(),
            sheet_id,
            export_page: self.desk.page == Page::Export,
            grading: self.desk.page == Page::Color,
            position: self.snap.timeline.position,
            selected: &self.snap.selection.thumbnails,
            group,
            tiles: self.desk.tiles.as_deref(),
            version_label: &crate::panels::color::versions::version_label,
            version_menu: &mut version_menu,
            group_menu: &mut group_menu,
        };
        let out = self.export.thumbnail_timeline(ui, &mut env);
        for req in out.send {
            self.send_request(req);
        }
        if let Some((act, _)) = grouping {
            self.group_act(sheet_id, act, out.takers.clone());
        }
        if let Some((act, clip)) = versioning {
            let clips = match out.takers.contains(&clip) {
                true => out.takers,
                false => vec![clip],
            };
            self.version_act(sheet_id, act, (clip, clips));
        }
        if let Some(frame) = out.seek {
            self.seek(crate::bridge::PlayerId::Timeline, frame, false);
        }
        if let Some((is_in, frame)) = out.mark {
            self.mark_in_out_frame(is_in, frame);
        }
        if let Some((a, b)) = out.render_clip {
            self.set_marks_request(TimelineCommand::MarksSet {
                part: None,
                mark_in: Some(vidcut_project::time::TimeSpec::Frames(a)),
                out: Some(vidcut_project::time::TimeSpec::Frames(b)),
                duration: None,
            });
        }
    }

    fn mask_ask(&mut self, sheet_id: &SheetId, asks: Vec<Request>) {
        let gpu = bridge::ask().masks_on_gpu();
        let size = self.project().filter(|_| gpu).and_then(|p| {
            let request = asks.first()?;
            bridge::ask().mask_size(p, sheet_id, request, self.snap.timeline.position)
        });
        match size {
            Some(size) => self.ask_request(asks, crate::bridge::Model::Mask(size)),
            None => {
                for request in asks {
                    self.send_request(request);
                }
            }
        }
    }

    fn mask_tracks_running(&self) -> Vec<vidcut_commands::JobId> {
        let jobs = self.snap.jobs.iter();
        let tracks =
            jobs.filter(|j| j.unfinished() && j.kind == vidcut_commands::JobKind::MaskTrack);
        tracks.map(|j| j.id).collect()
    }

    fn apply_mask_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::color::magic_mask::MaskOut,
    ) {
        for asks in out.mask_asks {
            self.mask_ask(sheet_id, asks);
        }
        for req in out.send {
            self.send_request(req);
        }
        if out.stop_tracks {
            for id in self.mask_tracks_running() {
                self.send_request(Request::Export(
                    vidcut_commands::ExportCommand::JobsCancel { job: id },
                ));
            }
        }
    }

    pub(crate) fn magic_mask_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        grade: &vidcut_project::model::Grade,
        (of, n, frame): (&vidcut_project::lookup::grade::GradeOf, u32, i64),
    ) {
        let running = !self.mask_tracks_running().is_empty();
        let project = self.project_shared();
        let env = crate::panels::color::magic_mask::MaskBodyEnv {
            project: project.as_deref(),
            sheet_id,
            grade,
            of,
            n,
            frame,
            running,
        };
        let out = self.color.mask_mut().magic_mask_body(ui, &env);
        self.apply_mask_out(sheet_id, out);
    }

    pub(crate) fn mask_menu_act(
        &mut self,
        sheet_id: &SheetId,
        (of, grade): (
            &vidcut_project::lookup::grade::GradeOf,
            &vidcut_project::model::Grade,
        ),
        n: u32,
        act: crate::panels::color::magic_mask::MaskMenu,
    ) {
        let frame = self.grade_frame(sheet_id, of);
        let project = self.project_shared();
        let env = crate::panels::color::magic_mask::MaskMenuEnv {
            project: project.as_deref(),
            sheet_id,
            of,
            grade,
            n,
            frame,
        };
        let out = self.color.mask_mut().mask_menu_act(&env, act);
        self.apply_mask_out(sheet_id, out);
    }

    pub(crate) fn mask_overlay(&self, sheet_id: &SheetId) -> Option<(ClipId, u32)> {
        let open = self.desk.page == Page::Color
            && *self.color.palette() == vidcut_commands::GradePalette::MagicMask;
        if !open || !self.color.mask().overlay {
            return None;
        }
        let (of, _, stored) = self.grade_shown(sheet_id)?;
        let n = self.color.current_grade_node(&stored)?;
        let vidcut_project::lookup::grade::GradeOf::Clip(id, layer) = &of else {
            return None;
        };
        let picture = self.project()?.clip(sheet_id, *id)?.picture.clone()?;
        let whole = picture.grade.as_ref()?;
        Some((*id, whole.stacked_node(*layer, n)))
    }

    pub(crate) fn mask_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
    ) -> bool {
        let open = self.desk.page == Page::Color
            && *self.color.palette() == vidcut_commands::GradePalette::MagicMask;
        let shown = if open {
            self.grade_shown(sheet_id).and_then(|(of, _, stored)| {
                let n = self.color.current_grade_node(&stored)?;
                let grade = self.color.held_grade(&of, n).cloned().unwrap_or(stored);
                Some((of, grade, n))
            })
        } else {
            None
        };
        let (frame, framing) = match &shown {
            Some((of, _, _)) => (
                self.grade_frame(sheet_id, of),
                self.window_framing(sheet_id, of, picture),
            ),
            None => (0, None),
        };
        let screen = |p: [f64; 2]| framing.as_ref().expect("framing").screen(p);
        let window = |p: egui::Pos2| framing.as_ref().expect("framing").window(p);
        let env = crate::panels::color::magic_mask::MaskControlsEnv {
            open,
            shown: shown.clone(),
            framing: framing
                .as_ref()
                .map(|f| crate::panels::color::magic_mask::MaskFraming {
                    frame: f.frame,
                    screen: &screen,
                    window: &window,
                }),
            frame,
        };
        let (handled, out) = self.color.mask_mut().mask_controls(ui, resp, &env);
        self.apply_mask_out(sheet_id, out);
        handled
    }

    pub(crate) fn delete_mask_click(&mut self, sheet_id: &SheetId) -> bool {
        let open = *self.color.palette() == vidcut_commands::GradePalette::MagicMask;
        let shown = if open {
            self.grade_shown(sheet_id).and_then(|(of, _, stored)| {
                let n = self.color.current_grade_node(&stored)?;
                let grade = self.color.held_grade(&of, n).cloned().unwrap_or(stored);
                Some((of, grade, n))
            })
        } else {
            None
        };
        let (handled, out) = self
            .color
            .mask_mut()
            .delete_mask_click(open, shown.as_ref().map(|(of, g, n)| (of, g, *n)));
        self.apply_mask_out(sheet_id, out);
        handled
    }

    pub(crate) fn window_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
    ) -> bool {
        let open = self.desk.page == Page::Color
            && crate::panels::color::window_overlay::on_window_palette(*self.color.palette_mut());
        let shown = if open {
            self.grade_shown(sheet_id).and_then(|(of, _, stored)| {
                let n = self.color.current_grade_node(&stored)?;
                let grade = self.color.held_grade(&of, n).cloned().unwrap_or(stored);
                Some((of, grade, n))
            })
        } else {
            None
        };
        let (keyed, base) = match &shown {
            Some((of, _, _)) => (
                self.grade_frame(sheet_id, of),
                self.window_framing(sheet_id, of, picture),
            ),
            None => (0, None),
        };
        let project = self.project_shared();
        let env = crate::panels::color::window_overlay::OverlayEnv {
            open,
            sheet_id,
            project: project.as_deref(),
            playhead: self.snap.timeline.position,
            shown,
            keyed,
            base,
            unsent: self.color.grade_unsent(),
        };
        let mut state = self.color.window_overlay_state();
        let out = crate::panels::color::window_overlay::window_controls(&mut state, &env, ui, resp);
        for (of, n, grade) in out.holds {
            self.hold_grade(sheet_id, &of, n, grade);
        }
        if out.sync_preview {
            self.sync_picture_preview(sheet_id);
        }
        out.handled
    }

    pub(crate) fn delete_window_points(&mut self, sheet_id: &SheetId) -> bool {
        let open =
            crate::panels::color::window_overlay::on_window_palette(*self.color.palette_mut());
        let shown = if open {
            self.grade_shown(sheet_id).and_then(|(of, _, stored)| {
                let n = self.color.current_grade_node(&stored)?;
                let grade = self.color.held_grade(&of, n).cloned().unwrap_or(stored);
                Some((of, grade, n))
            })
        } else {
            None
        };
        let keyed = match &shown {
            Some((of, _, _)) => self.grade_frame(sheet_id, of),
            None => 0,
        };
        let (handled, hold) = crate::panels::color::window_overlay::delete_window_points(
            self.color.window_points_mut(),
            open,
            shown.as_ref().map(|(of, g, n)| (of, g, *n)),
            keyed,
        );
        if let Some((of, n, grade)) = hold {
            self.hold_grade(sheet_id, &of, n, grade);
        }
        handled
    }

    pub(crate) fn strip_targets(&self) -> Vec<ClipId> {
        self.export.strip_targets(
            self.color_clip(),
            self.snap.timeline.position,
            &self.snap.selection.thumbnails,
        )
    }

    pub(crate) fn strip_grades(&self) -> Option<(ClipId, Vec<ClipId>)> {
        self.export
            .strip_grades(self.snap.timeline.position, &self.snap.selection.thumbnails)
    }

    fn gallery_snap<'a>(
        &'a self,
        project: Option<&'a Project>,
    ) -> crate::panels::gallery::GallerySnap<'a> {
        crate::panels::gallery::GallerySnap {
            project,
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        }
    }

    pub(crate) fn shown_album(&self) -> Option<vidcut_project::model::AlbumId> {
        self.color
            .gallery()
            .shown_album(self.project(), &self.snap.powergrades)
    }

    pub(crate) fn active_wipe_still_id(&self) -> Option<vidcut_project::model::StillId> {
        let snap = self.gallery_snap(self.project());
        self.color.gallery().active_wipe_still_id(&snap)
    }

    pub(crate) fn wipe_target(&self) -> Option<(PathBuf, vidcut_project::model::WipeParams)> {
        let snap = self.gallery_snap(self.project());
        self.color
            .gallery()
            .wipe_target(self.desk.page == Page::Color, &snap)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_gallery(
        &mut self,
        sheet_id: &SheetId,
        album: Option<vidcut_project::model::AlbumId>,
        albums: Option<bool>,
        memories: Option<bool>,
        album_sort: Option<vidcut_project::model::AlbumSort>,
        album_sort_order: Option<vidcut_project::model::SortOrder>,
        preview_memory: Option<bool>,
    ) -> Result<(), String> {
        self.color.gallery_mut().set_gallery(
            self.snap.project(),
            &self.snap.powergrades,
            album,
            albums,
            memories,
            album_sort,
            album_sort_order,
        )?;
        if let Some(on) = preview_memory {
            self.set_preview_memory(sheet_id, on);
        }
        Ok(())
    }

    pub(crate) fn set_wipe(&mut self, set: crate::panels::gallery::WipeSet) -> Result<(), String> {
        let snap = crate::panels::gallery::GallerySnap {
            project: self.snap.project(),
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        };
        self.color.gallery_mut().set_wipe(&snap, set)
    }

    pub(crate) fn toggle_wipe(&mut self) {
        let snap = crate::panels::gallery::GallerySnap {
            project: self.snap.project(),
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        };
        self.color.gallery_mut().toggle_wipe(&snap);
    }

    pub(crate) fn step_wipe_still(&mut self, delta: isize) {
        let snap = crate::panels::gallery::GallerySnap {
            project: self.snap.project(),
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        };
        self.color.gallery_mut().step_wipe_still(&snap, delta);
    }

    pub(crate) fn toggle_preview_memory(&mut self, sheet_id: &SheetId) {
        let on = self.color.gallery_mut().preview_memory.is_none();
        self.set_preview_memory(sheet_id, on);
    }

    pub(crate) fn set_preview_memory(&mut self, sheet_id: &SheetId, on: bool) {
        let level = self.shown_level(sheet_id);
        let color_clip = self.color_clip();
        if let Some(req) = self.color.gallery_mut().set_preview_memory(
            self.snap.project(),
            sheet_id,
            level,
            color_clip,
            on,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn gallery_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let level = self.shown_level(sheet_id);
        let layer = self.shown_layer();
        let color_clip = self.color_clip();
        let env = crate::panels::gallery::GalleryPanelEnv {
            snap: crate::panels::gallery::GallerySnap {
                project: project.as_deref(),
                powergrades: &self.snap.powergrades,
                still_dir: &self.snap.still_dir,
                powergrades_dir: &self.snap.powergrades_dir,
                selected_stills: &self.snap.selection.stills,
                selected_clips: &self.snap.selection.clips,
                position: self.snap.timeline.position,
            },
            project: project.clone(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            level,
            layer,
            color_clip,
            live: &self.live,
        };
        let out = self.color.gallery_mut().gallery_panel(ui, &env);
        for req in out.send {
            self.send_request(req);
        }
        if let Some(id) = out.append_still {
            self.append_still_at(sheet_id, id, None, false);
        }
        if let Some(req) = out.ask_album {
            let answer = self.send_request_answered(req);
            self.color.gallery_mut().set_pending_album(answer);
        }
        if let Some(req) = out.ask_move {
            let answer = self.send_request_answered(req);
            self.color.gallery_mut().set_pending_move(answer);
        }
        if let Some((album, with_output_lut)) = out.pick_import {
            let filters: [(&str, &[&str]); 1] = [(
                "Gallery Stills",
                &[
                    "drx", "dpx", "cin", "tif", "tiff", "jpg", "jpeg", "png", "ppm", "bmp", "xpm",
                    "exr",
                ],
            )];
            let fut = self
                .desk
                .pickers
                .pick_files("Import Stills", Path::new(""), &filters);
            self.color.gallery_mut().queue_import(
                album,
                with_output_lut,
                crate::controls::ask::PickedFiles::ask(ui.ctx(), fut),
            );
        }
        if out.preview_memory {
            self.toggle_preview_memory(sheet_id);
        }
    }

    pub(crate) fn gallery_import_tick(&mut self) {
        for req in self.color.gallery_mut().gallery_import_tick() {
            self.send_request(req);
        }
    }

    pub(crate) fn save_memory(&self, sheet_id: &SheetId, slot: char) {
        let req = crate::panels::gallery::Gallery::save_memory(
            self.snap.timeline.position,
            self.shown_level(sheet_id),
            slot,
        );
        self.send_request(req);
    }

    pub(crate) fn apply_still(&self, sheet_id: &SheetId, id: vidcut_project::model::StillId) {
        self.send_request(crate::panels::gallery::Gallery::apply_still(
            self.shown_level(sheet_id),
            id,
        ));
    }

    pub(crate) fn apply_still_keys(
        &self,
        sheet_id: &SheetId,
        id: vidcut_project::model::StillId,
        keys: vidcut_project::model::ApplyKeys,
    ) {
        self.send_request(crate::panels::gallery::Gallery::apply_still_keys(
            self.snap.timeline.position,
            self.shown_level(sheet_id),
            id,
            keys,
        ));
    }

    pub(crate) fn load_memory(&self, sheet_id: &SheetId, slot: char) {
        if let Some(req) = crate::panels::gallery::Gallery::load_memory(
            self.project(),
            self.shown_level(sheet_id),
            self.shown_layer(),
            slot,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn append_still_at(
        &self,
        sheet_id: &SheetId,
        id: vidcut_project::model::StillId,
        target: Option<(u32, usize)>,
        compound: bool,
    ) {
        let grade_target = self.grade_shown(sheet_id).map(|(of, _, _)| of);
        self.send_request(crate::panels::gallery::Gallery::append_still_at(
            self.shown_level(sheet_id),
            grade_target.as_ref(),
            id,
            target,
            compound,
        ));
    }

    pub(crate) fn grab_still(&self, sheet_id: &SheetId) {
        let snap = self.gallery_snap(self.project());
        self.send_request(
            self.color
                .gallery()
                .grab_still(&snap, self.shown_level(sheet_id)),
        );
    }

    pub(crate) fn wipe_controls(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
    ) -> bool {
        let snap = crate::panels::gallery::GallerySnap {
            project: self.snap.project(),
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        };
        self.color.gallery_mut().wipe_controls(
            self.desk.page == Page::Color,
            &snap,
            ui,
            resp,
            picture,
        )
    }

    pub(crate) fn split_screen_view(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: egui::Rect,
    ) {
        let project = self.shown_project();
        let level = self.shown_level(sheet_id);
        let active_clip = self.color_clip();
        let active_node = self.color.grade_nodes_mut().last().copied().unwrap_or(1);
        let colors = self.timeline_colors();
        let split_key = self
            .snap
            .bindings
            .first(vidcut_settings::shortcuts::Action::SplitScreen)
            .unwrap_or_default();
        let mut env = crate::panels::gallery::SplitEnv {
            snap: crate::panels::gallery::GallerySnap {
                project: self.snap.project(),
                powergrades: &self.snap.powergrades,
                still_dir: &self.snap.still_dir,
                powergrades_dir: &self.snap.powergrades_dir,
                selected_stills: &self.snap.selection.stills,
                selected_clips: &self.snap.selection.clips,
                position: self.snap.timeline.position,
            },
            project,
            sheet_id,
            level,
            active_clip,
            active_node,
            colors,
            split_key,
            live: &self.live,
            cells: &mut self.desk.cells,
            drawer: self.desk.drawer.as_ref(),
        };
        let out = self
            .color
            .gallery_mut()
            .split_screen_view(ui, area, &mut env);
        for req in out.send {
            self.send_request(req);
        }
        if out.draw_footer {
            self.clip_edge_hint(sheet_id, ui);
            self.transport(sheet_id, ui, crate::bridge::PlayerId::Timeline, None);
        }
    }

    pub(crate) fn wipe_header_menu(&mut self, ui: &mut egui::Ui) {
        let snap = crate::panels::gallery::GallerySnap {
            project: self.snap.project(),
            powergrades: &self.snap.powergrades,
            still_dir: &self.snap.still_dir,
            powergrades_dir: &self.snap.powergrades_dir,
            selected_stills: &self.snap.selection.stills,
            selected_clips: &self.snap.selection.clips,
            position: self.snap.timeline.position,
        };
        self.color.gallery_mut().wipe_header_menu(ui, &snap);
    }

    pub(crate) fn split_screen_menu(&mut self, ui: &mut egui::Ui) {
        let key = self
            .snap
            .bindings
            .first(vidcut_settings::shortcuts::Action::SplitScreen)
            .unwrap_or_default();
        self.color.gallery_mut().split_screen_menu(ui, &key);
    }

    pub(crate) fn tray_height(
        &mut self,
        sheet_id: &SheetId,
        spacing: &egui::style::Spacing,
    ) -> f32 {
        let open = self.pages.key_tray();
        let project = self.snap.project.as_ref().map(|s| &s.project);
        self.keys
            .tray_height(open, project, &self.snap.selection.order, sheet_id, spacing)
    }

    fn mark_env<'a>(
        &'a self,
        sheet_id: &'a SheetId,
        tape_order: &'a [vidcut_project::model::MediaId],
    ) -> crate::panels::pool::marks::MarkEnv<'a> {
        let hover = self.pool.hover();
        let timeline_id = match hover {
            Some(crate::panels::pool::PoolHover::Timeline(id, _)) => Some(*id),
            _ => None,
        };
        let media = match (hover, self.snap.source_at()) {
            (Some(crate::panels::pool::PoolHover::Media(m, _)), _) => Some(*m),
            (Some(crate::panels::pool::PoolHover::Timeline(_, _)), _) => None,
            (None, Some((m, _))) => Some(m),
            (None, None) => None,
        };
        let ripple_across = matches!(
            self.trim_ripple(),
            crate::panels::timeline::edits::Ripple::Across
        );
        crate::panels::pool::marks::MarkEnv {
            page: self.desk.page,
            hover,
            viewer: self.snap.viewer,
            source_position: self.snap.source.position,
            source_frames: self.snap.source.frames,
            source_at: self.snap.source_at(),
            timeline_position: self.snap.timeline.position,
            open_timeline_clip: self.snap.open_timeline_clip().is_some(),
            open_source_timeline: self.snap.open_source_timeline().map(|t| t.id),
            viewer_marks: self.snap.viewer_marks().is_some(),
            linked_selection: self.linked_selection(),
            ripple_across,
            active_tab_empty: self.active_tab_empty(),
            render_mode: self.render_mode(),
            project: self.project(),
            sheet_id,
            clip_frames: media.map_or(0, |m| self.clip_frames(m)),
            timeline_frames: timeline_id.map_or(0, |id| self.timeline_frames(id)),
            tape_order,
        }
    }

    fn apply_mark_out(&self, sheet_id: &SheetId, out: crate::panels::pool::marks::MarkOut) {
        match out {
            crate::panels::pool::marks::MarkOut::None => {}
            crate::panels::pool::marks::MarkOut::Send(req) => self.send_request(*req),
            crate::panels::pool::marks::MarkOut::Batch(reqs) => self.send_requests(reqs, None),
            crate::panels::pool::marks::MarkOut::ExportMark(is_in) => self.export_mark(is_in),
            crate::panels::pool::marks::MarkOut::ExportClear => self.export_clear_marks(sheet_id),
        }
    }

    pub(crate) fn mark_clip(&self, sheet_id: &SheetId) {
        let env = self.mark_env(sheet_id, &[]);
        let out = crate::panels::pool::marks::mark_clip(&env);
        self.apply_mark_out(sheet_id, out);
    }

    pub(crate) fn mark(&self, is_in: bool) {
        let sheet_id = self.shown_sheet();
        let tape_order = if self.pool.hover().is_none()
            && self.snap.viewer == vidcut_commands::ViewerMode::SourceTape
        {
            self.tape_order()
        } else {
            Vec::new()
        };
        let env = self.mark_env(&sheet_id, &tape_order);
        let out = crate::panels::pool::marks::mark(&env, is_in);
        self.apply_mark_out(&sheet_id, out);
    }

    pub(crate) fn mark_target(&self) -> (Option<vidcut_project::model::MediaId>, i64) {
        let sheet_id = self.shown_sheet();
        let env = self.mark_env(&sheet_id, &[]);
        crate::panels::pool::marks::mark_target(&env)
    }

    pub(crate) fn clear_marks(&self, sheet_id: &SheetId) {
        let env = self.mark_env(sheet_id, &[]);
        let out = crate::panels::pool::marks::clear_marks(&env);
        self.apply_mark_out(sheet_id, out);
    }

    pub(crate) fn relink_missing(&mut self, ctx: &egui::Context) {
        let project_folder = self.project_folder();
        self.pool.relink_missing(
            ctx,
            self.desk.pickers.as_ref(),
            &self.desk.folders,
            project_folder,
        );
    }

    pub(crate) fn relink_one(
        &mut self,
        ctx: &egui::Context,
        media: vidcut_project::model::MediaId,
    ) {
        let project_folder = self.project_folder();
        self.pool.relink_one(
            ctx,
            self.desk.pickers.as_ref(),
            &self.desk.folders,
            project_folder,
            media,
        );
    }

    pub(crate) fn relink_window(&mut self, ctx: &egui::Context) {
        let project_folder = self.project_folder();
        let project = self.project_shared();
        let mut env = crate::panels::pool::relink::RelinkEnv {
            pickers: self.desk.pickers.as_ref(),
            folders: &mut self.desk.folders,
            project_folder,
            project: project.as_deref(),
            live: &self.live,
            has_missing: !self.snap.missing.is_empty(),
        };
        let out = self.pool.relink_window(ctx, &mut env);
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    fn source_clip(&self) -> Option<vidcut_project::model::MediaId> {
        if self.snap.viewer != vidcut_commands::ViewerMode::SourceClip {
            return None;
        }
        self.snap.source_at().map(|(media, _)| media)
    }

    fn source_marks(&self, media: vidcut_project::model::MediaId) -> vidcut_project::model::Marks {
        match self.snap.open_timeline_clip() {
            Some(t) if t.media == Some(media) => t.marks.clone(),
            _ => self
                .project()
                .and_then(|p| p.media(media).map(|m| m.marks.clone()))
                .unwrap_or_default(),
        }
    }

    pub(crate) fn backtimed(&self, media: vidcut_project::model::MediaId) -> bool {
        let marks = self.source_marks(media);
        marks.mark_in.is_none() && marks.mark_out.is_some()
    }

    pub(crate) fn marked_range(&self, media: vidcut_project::model::MediaId) -> (i64, i64) {
        let marks = self.source_marks(media);
        (
            marks.mark_in.unwrap_or(0),
            marks.mark_out.unwrap_or(self.clip_frames(media)),
        )
    }

    pub(crate) fn open_new_subclip(&mut self) {
        if let Some(media) = self.source_clip() {
            let range = self.marked_range(media);
            self.pool.set_new_subclip(media, range);
        }
    }

    pub(crate) fn create_subclip_button(&mut self, ui: &mut egui::Ui) {
        let key = self
            .snap
            .bindings
            .first(vidcut_settings::shortcuts::Action::CreateSubclip)
            .unwrap_or_default();
        let button = egui::Button::new("Create Subclip").shortcut_text(key);
        if ui
            .add_enabled(self.source_clip().is_some(), button)
            .clicked()
        {
            self.open_new_subclip();
            ui.close();
        }
    }

    pub(crate) fn subclip_windows_tick(&mut self, ctx: &egui::Context) {
        for req in self.pool.subclip_windows_tick(ctx, &self.snap.pool.bin) {
            self.send_request(req);
        }
    }

    pub(crate) fn open_edit_subclip(&mut self, media: vidcut_project::model::MediaId) {
        if let Some(edit) = self
            .project()
            .and_then(|p| crate::panels::pool::subclip::new_edit_subclip(p, media))
        {
            self.pool.set_edit_subclip(edit);
        }
    }

    pub(crate) fn open_compressor(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let project = self.project_shared();
        self.sound
            .open_compressor(project.as_deref(), sheet_id, clips);
    }

    pub(crate) fn compressor_window(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.sound.compressor_window(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn pass_frame(&self) -> Option<i64> {
        let t = &self.snap.timeline;
        crate::panels::sound::recording::pass_frame(t.playing, t.speed, t.position)
    }

    pub(crate) fn follow_pass(&mut self, sheet_id: &SheetId) {
        let owner = self.snap.project.as_ref().map(|s| {
            let p = &s.project;
            let timeline = p.timeline().map(|t| t.id);
            (s.path.as_path(), timeline, p.compound_path.as_slice())
        });
        let env = crate::panels::sound::recording::PassEnv {
            project: self.snap.project(),
            owner,
            sheet_id,
            playing: self.snap.timeline.playing,
            speed: self.snap.timeline.speed,
            position: self.snap.timeline.position,
            glide_ms: self.snap.automation_glide_ms,
        };
        for req in self.sound.follow_pass(&env) {
            self.send_request(req);
        }
    }

    pub(crate) fn recorded<'a>(
        &self,
        p: &Project,
        strip: impl Into<vidcut_project::lookup::automation::Strip<'a>>,
        param: vidcut_project::automation::Param,
    ) -> Option<crate::panels::sound::recording::Recorded> {
        self.sound.recorded(
            p,
            (self.snap.automation_glide_ms, self.snap.timeline.position),
            strip,
            param,
        )
    }

    pub(crate) fn recording_points(
        &self,
        p: &Project,
        strip: vidcut_project::lookup::automation::Strip<'_>,
        param: vidcut_project::automation::Param,
    ) -> Option<Vec<vidcut_project::automation::Point>> {
        let t = &self.snap.timeline;
        self.sound.recording_points(
            p,
            (
                t.playing,
                t.speed,
                t.position,
                self.snap.automation_glide_ms,
            ),
            strip,
            param,
        )
    }

    pub(crate) fn open_track_equalizer(
        &mut self,
        id: vidcut_project::model::TrackId,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_track_equalizer(project.as_deref(), id)
    }

    pub(crate) fn track_equalizer_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if let Some(req) = self
            .sound
            .track_equalizer_window(self.snap.project(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn open_bus_sends(
        &mut self,
        id: vidcut_project::model::BusOrTrack,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_bus_sends(project.as_deref(), id)
    }

    pub(crate) fn bus_sends_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .bus_sends_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn open_track_pan(
        &mut self,
        id: vidcut_project::model::BusOrTrack,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_track_pan(project.as_deref(), id)
    }

    pub(crate) fn track_pan_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .track_pan_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn open_vca_assign(&mut self) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_vca_assign(project.as_deref())
    }

    pub(crate) fn vca_assign_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .vca_assign_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn open_bus_assign(&mut self) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_bus_assign(project.as_deref())
    }

    pub(crate) fn bus_assign_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .bus_assign_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn audio_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let can = self.project().is_some_and(|p| p.compound_path.is_empty());
        if ui
            .add_enabled(can, egui::Button::new("Bus Format…"))
            .clicked()
        {
            self.open_bus_format();
            ui.close();
        }
        if ui
            .add_enabled(can, egui::Button::new("Bus Assign…"))
            .clicked()
        {
            let _ = self.open_bus_assign();
            ui.close();
        }
        if ui
            .add_enabled(can, egui::Button::new("VCA Assign…"))
            .clicked()
        {
            let _ = self.open_vca_assign();
            ui.close();
        }
        ui.menu_button("Automation", |ui| self.automation_edit_menu(sheet_id, ui));
    }

    pub(crate) fn open_bus_format(&mut self) {
        let project = self.project_shared();
        self.sound.open_bus_format(project.as_deref());
    }

    pub(crate) fn bus_format_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .bus_format_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn toggle_duck(&mut self, sheet_id: &SheetId, track: TrackId) {
        let project = self.project_shared();
        if let Some(req) = self.sound.toggle_duck(project.as_deref(), sheet_id, track) {
            self.send_request(req);
        }
    }

    pub(crate) fn ducking_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let playhead = self.drawn_playhead();
        let at = self.glided_playhead(playhead);
        for req in self.sound.ducking_windows(
            self.snap.project(),
            &self.live,
            (playhead, at),
            sheet_id,
            ctx,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn open_track_dynamics(
        &mut self,
        id: vidcut_project::model::BusOrTrack,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_track_dynamics(project.as_deref(), id)
    }

    pub(crate) fn track_dynamics_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let out = self.sound.track_dynamics_window(
            self.snap.project(),
            &self.live,
            self.snap.timeline.playing,
            sheet_id,
            ctx,
        );
        if let Some(req) = out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn open_clip_plugin(
        &mut self,
        clip: ClipId,
        index: usize,
        native: Option<bool>,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.sound
            .open_clip_plugin(project.as_deref(), clip, index, native)
    }

    pub(crate) fn plugin_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let commits = self.sound.plugin_window(self.snap.project(), sheet_id, ctx);
        let answers: Vec<_> = commits
            .into_iter()
            .map(|req| self.send_request_answered(req))
            .collect();
        self.sound.plugin_record_sent(answers);
    }

    pub(crate) fn cancel_shuttle_ramp(&mut self) {
        if let Some(req) = self.viewer.cancel_shuttle_ramp() {
            self.send_request(req);
        }
    }

    pub(crate) fn clip_info_window(&mut self, ctx: &egui::Context) {
        if !self.pool.clip_info_open() {
            return;
        }
        let chosen = self.chosen_media();
        if let Some(req) = self.pool.clip_info_window(
            self.snap.project(),
            chosen,
            &self.snap.transcribed,
            &self.live,
            ctx,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn new_compound_rate(&self) -> (vidcut_project::time::Rational, bool) {
        crate::panels::pool::compound::new_compound_rate(self.project())
    }

    pub(crate) fn compound_window_tick(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.pool.compound_window_tick(&self.snap.pool.bin, ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn multicam_window_tick(&mut self, ctx: &egui::Context) {
        let out = self
            .pool
            .multicam_window_tick(&self.snap.pool.bin, &self.live, ctx);
        if let Some(msg) = out.say {
            self.say(msg);
        }
        if let Some(req) = out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn compound_tc_window_tick(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.pool.compound_tc_window_tick(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn import_from(&self) -> (Option<String>, PathBuf) {
        let bin = Some(self.snap.pool.bin.clone()).filter(|b| !b.is_empty());
        let folder = self
            .desk
            .folders
            .get(crate::controls::folders::Kind::Media)
            .or_else(|| self.project_folder())
            .unwrap_or_default();
        (bin, folder)
    }

    pub(crate) fn import_folder(&mut self) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import_ctx() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let fut = self
            .desk
            .pickers
            .pick_folder("Import Media Folder", &folder);
        self.pool
            .push_folder_pick(bin, crate::controls::ask::Picked::ask(&ctx, fut));
    }

    pub(crate) fn import_media(&mut self) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import_ctx() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let filters = crate::panels::pool::import::media_filters();
        let filters: Vec<(&str, &[&str])> = filters
            .iter()
            .map(|(name, types)| (*name, types.as_slice()))
            .collect();
        let fut = self
            .desk
            .pickers
            .pick_files("Import Media", &folder, &filters);
        self.pool
            .push_files_pick(bin, None, crate::controls::ask::PickedFiles::ask(&ctx, fut));
    }

    pub(crate) fn import_matte(&mut self, of: Option<vidcut_project::model::MediaId>) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import_ctx() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let (title, bin) = match of {
            Some(_) => ("Add Clip Matte", None),
            None => ("Add Timeline Matte", bin),
        };
        let types = crate::panels::pool::import::matte_types();
        let filters: [(&str, &[&str]); 1] = [("video and images", &types)];
        let fut = self.desk.pickers.pick_files(title, &folder, &filters);
        self.pool.push_files_pick(
            bin,
            Some(vidcut_project::model::Matte { of }),
            crate::controls::ask::PickedFiles::ask(&ctx, fut),
        );
    }

    pub(crate) fn take_dropped(&mut self, ctx: &egui::Context) {
        self.pool.take_dropped(
            self.snap.project.is_some(),
            &self.snap.pool.bin,
            &self.live,
            ctx,
        );
    }

    pub(crate) fn drop_hint(&self, ctx: &egui::Context, pool: egui::Rect) {
        self.pool.drop_hint(self.project().is_some(), ctx, pool);
    }

    pub(crate) fn import_window(&mut self, ctx: &egui::Context) {
        let has_project = self.snap.project.is_some();
        let fps = self.fps();
        let env = crate::panels::pool::import::ImportEnv {
            has_project,
            fps,
            folders: &mut self.desk.folders,
            live: &self.live,
        };
        for req in self.pool.import_window(&self.snap.pool.bin, env, ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn isolate(
        &mut self,
        sheet_id: &SheetId,
        on: crate::controls::isolation::Isolate,
        change: crate::controls::isolation::Change,
    ) {
        if let Some(req) =
            self.inspector
                .isolation_mut()
                .isolate(self.snap.project(), sheet_id, on, change)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn isolation_prompt(&mut self, ctx: &egui::Context) {
        if let Some(req) = self
            .inspector
            .isolation_mut()
            .prompt(self.snap.project(), ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn send_asking_request(&mut self, sheet_id: &SheetId, request: Request) {
        if let Some(req) =
            self.inspector
                .send_asking_request(self.snap.project(), sheet_id, request)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn models_prompt(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.inspector.models_prompt(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn batch_fades_window(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.timeline.batch_fades_window(&self.live, ctx) {
            self.say(text);
        }
    }

    pub(crate) fn normalize_window(&mut self, ctx: &egui::Context) {
        if let Some(text) = self
            .timeline
            .normalize_window(self.desk.asked, &self.live, ctx)
        {
            self.say(text);
        }
    }

    pub(crate) fn set_retime(
        &mut self,
        sheet_id: &SheetId,
        clips: &[ClipId],
        retime: vidcut_project::model::ClipRetime,
    ) {
        self.send_asking_request(
            sheet_id,
            crate::panels::timeline::retime_process::retime_request(clips, retime),
        );
    }

    fn in_out_range(&self) -> Option<(i64, i64)> {
        crate::panels::timeline::clipboard::in_out_range(
            self.snap.prioritize_in_out_paste,
            self.desk.page,
            self.project(),
        )
    }

    pub(crate) fn clip_selection(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        how: crate::panels::timeline::clipboard::Clipping,
    ) {
        let env = crate::panels::timeline::clipboard::ClipboardEnv {
            project: self.project(),
            sheet_id,
            page: self.desk.page,
            prioritize_in_out: self.snap.prioritize_in_out_paste,
            source_focused: self.source_timeline_focused(),
            empty_tab: self.active_tab_empty(),
            ranges: &self.snap.selection.ranges,
            clips: &self.snap.selection.clips,
            cues: &self.snap.selection.cues,
        };
        let (send, copy_source) =
            crate::panels::timeline::clipboard::clip_selection(&env, ctx, how);
        if copy_source {
            let _ = self.copy_source_timeline_selection(ctx);
        }
        if let Some(req) = send {
            self.send_request(req);
        }
    }

    pub(crate) fn paste_clips(&mut self, insert: bool) {
        let req = crate::panels::timeline::clipboard::paste_request(
            self.active_tab_empty(),
            self.snap.clipboard,
            self.desk.page,
            insert,
            self.layering(),
            self.in_out_range(),
        );
        if let Some(req) = req {
            self.send_request(req);
        }
    }

    pub(crate) fn clipboard_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let env = crate::panels::timeline::clipboard::ClipboardMenuEnv {
            has_project: self.snap.project.is_some(),
            page: self.desk.page,
            source_focused: self.source_timeline_focused(),
            empty_tab: self.active_tab_empty(),
            has_selection: !self.snap.selection.clips.is_empty()
                || !self.snap.selection.cues.is_empty()
                || !self.snap.selection.ranges.is_empty(),
            has_source_selection: self.timeline.stacked().has_source_selection(),
            in_out: self.in_out_range().is_some(),
            clipboard: self.snap.clipboard,
            bindings: &self.snap.bindings,
        };
        match crate::panels::timeline::clipboard::clipboard_menu(&env, ui) {
            Some(crate::panels::timeline::clipboard::ClipboardMenuAct::Clip(how)) => {
                self.clip_selection(sheet_id, ui.ctx(), how);
            }
            Some(crate::panels::timeline::clipboard::ClipboardMenuAct::Paste(insert)) => {
                self.paste_clips(insert);
            }
            None => {}
        }
    }

    fn flag_env<'a>(
        &'a self,
        sheet_id: &'a SheetId,
    ) -> crate::panels::timeline::flags::FlagEnv<'a> {
        crate::panels::timeline::flags::FlagEnv {
            project: self.project(),
            sheet_id,
            viewer: self.snap.viewer,
            source_media: self.snap.source_media,
            selected_clips: &self.snap.selection.clips,
        }
    }

    pub(crate) fn flag_keys(&self, sheet_id: &SheetId, fired: &crate::frame::shortcuts::Fired) {
        let env = self.flag_env(sheet_id);
        let pressed = fired.actions();
        for req in self.timeline.flag_keys(&env, &pressed) {
            self.send_request(req);
        }
    }

    pub(crate) fn add_flag_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let env = self.flag_env(sheet_id);
        if let Some(req) = self.timeline.add_flag_menu(&env, &self.snap.bindings, ui) {
            self.send_request(req);
        }
    }

    pub(crate) fn select_by_flag_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        if let Some(req) = crate::panels::timeline::flags::select_by_flag_menu(ui, p, sheet_id) {
            self.send_request(req);
        }
    }

    pub(crate) fn open_paste_attributes(&mut self, clips: Vec<ClipId>) {
        if let Some(req) = self
            .timeline
            .open_paste_attributes(self.snap.copied_clip.as_deref(), clips)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn attributes_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if let Some(req) = self.timeline.attributes_window(
            self.snap.project(),
            self.snap.copied_clip.as_deref(),
            sheet_id,
            ctx,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn take_clip_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if let Some(req) = self.timeline.take_clip_menu(
            self.desk.page,
            self.snap.project(),
            &self.snap.selection.clips,
            sheet_id,
            ui,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn take_panel(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &crate::panels::timeline::Layout,
    ) {
        for req in self.timeline.take_panel(ui, p, sheet_id, layout) {
            self.send_request(req);
        }
    }

    pub(crate) fn anchored(
        &mut self,
        track: TrackId,
        ends: crate::panels::timeline::trim_strips::Ends,
    ) -> (i64, i64) {
        self.timeline.anchored(track, ends)
    }

    pub(crate) fn trim_held(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        e: crate::panels::timeline::EditSel,
        handles: &[(crate::panels::timeline::Side, Option<egui::Response>)],
    ) -> crate::panels::timeline::trim_strips::Held {
        let alone = !self.linked_selection();
        let ripple = self.trim_ripple();
        let ripple_fn = |id| ripple.rippling(p, sheet_id, id);
        self.timeline
            .trim_held(ui, p, sheet_id, e, handles, alone, &ripple_fn)
    }

    pub(crate) fn trim_dropped(
        &mut self,
        sheet_id: &SheetId,
        e: crate::panels::timeline::EditSel,
        held: crate::panels::timeline::trim_strips::Held,
    ) {
        if let Some((side, by)) = self.timeline.trim_dropped(e, held) {
            self.nudge_edit(sheet_id, side, by);
        }
    }

    pub(crate) fn trim_strips(
        &mut self,
        ui: &mut egui::Ui,
        band: egui::Rect,
        p: &Project,
        sheet_id: &SheetId,
        e: crate::panels::timeline::EditSel,
    ) {
        let alone = !self.linked_selection();
        let ripple = self.trim_ripple();
        let ripple_fn = |id| ripple.rippling(p, sheet_id, id);
        let env = crate::panels::timeline::trim_strips::TrimStripsEnv {
            alone,
            ripple: &ripple_fn,
            fade: self.trim_transition(p, sheet_id, e),
            tiles: self.desk.tiles.as_deref(),
        };
        let out = self.timeline.trim_strips(ui, band, p, sheet_id, e, env);
        if let Some(req) = out.send {
            self.send_request(req);
        }
        if let Some((side, by)) = out.nudge {
            self.nudge_edit(sheet_id, side, by);
        }
    }

    pub(crate) fn open_insert(
        &mut self,
        track: vidcut_project::model::BusOrTrack,
        n: usize,
        native: Option<bool>,
    ) -> Result<(), String> {
        use vidcut_project::model::{BusOrTrack, Insert};
        let p = self.project_shared().ok_or("Open a project first")?;
        let sheet = p.open_sheet();
        let (list, channels): (Vec<Insert>, usize) = match track {
            BusOrTrack::Bus(id) => {
                let b = p.bus(id).ok_or_else(|| format!("no track or bus {id}"))?;
                (b.inserts, b.format.channels())
            }
            BusOrTrack::Track(id) => {
                let t = p
                    .tracks(&sheet)
                    .by_id(id)
                    .ok_or_else(|| format!("no track or bus {id}"))?;
                (t.inserts.clone(), t.format.channels())
            }
        };
        let i = n
            .checked_sub(1)
            .and_then(|k| list.get(k))
            .ok_or_else(|| format!("{} has no insert {n}", track.place(p.tracks(&sheet))))?
            .clone();
        let applies = crate::controls::inserts::Applies::Insert {
            track,
            n,
            was: list,
        };
        let rate = p.flat_settings().sample_rate.max(8_000);
        let ch = (channels as u16).max(1);
        match &i {
            Insert::NoiseReduction(settings) => self.inspector.open_noise_with(applies, *settings),
            Insert::Reverb(settings) => self.inspector.open_reverb_with(applies, *settings),
            Insert::Plugin(plug) => {
                self.sound
                    .open_insert_plugin(track, n, plug.clone(), rate, ch, native)
            }
        }
        Ok(())
    }

    pub(crate) fn close_insert(&mut self) {
        self.inspector.close_inserts();
        self.sound.close_insert_plugin();
    }

    pub(crate) fn insert_open(&self) -> bool {
        self.inspector.insert_open() || self.sound.insert_plugin_open()
    }

    pub(crate) fn open_track_leveler(&mut self, id: TrackId) -> Result<(), String> {
        let project = self.project_shared();
        self.sound.open_track_leveler(project.as_deref(), id)
    }

    pub(crate) fn audio_track_inspector(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        t: vidcut_project::model::TrackView<'_>,
    ) {
        use vidcut_project::automation::Param;
        let now = self.snap.player(PlayerId::Timeline).position as f64;
        let auto_at = |param: Param| {
            (!p.followed(t).points(param).is_empty())
                .then(|| vidcut_project::lookup::automation::Strip::from(t).value_at(param, now))
        };
        let auto = crate::panels::sound::track_leveler::TrackAuto {
            fader: auto_at(Param::Fader),
            mute: auto_at(Param::Mute),
            pan: auto_at(Param::Pan),
            pass: self.pass_frame(),
            rec_fader: self.recorded(p, t, Param::Fader),
            rec_mute: self.recorded(p, t, Param::Mute),
            rec_pan: self.recorded(p, t, Param::Pan),
        };
        let exclusive_solo = self.timeline.options().exclusive_solo;
        for req in self.sound.audio_track_inspector(
            ui,
            p,
            sheet_id,
            t,
            &auto,
            exclusive_solo,
            self.inspector.isolation_mut(),
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn track_leveler_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .sound
            .track_leveler_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn timeline_levels(
        &self,
        sheet_id: &SheetId,
    ) -> crate::panels::sound::mixer::TimelineMeters {
        self.sound.timeline_levels(&self.snap, sheet_id)
    }

    pub(crate) fn viewer_meter_width(&self) -> f32 {
        self.sound.viewer_meter_width(self.project())
    }

    pub(crate) fn meter_row(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if let Some(req) = self.sound.meter_row(&self.snap, sheet_id, ui) {
            self.send_request(req);
        }
    }

    pub(crate) fn mixer_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let env = crate::panels::sound::mixer::MixerEnv {
            snap: &self.snap,
            exclusive_solo: self.timeline.options().exclusive_solo,
            meters_open: self
                .pages
                .opened(Page::Audio, vidcut_commands::GuiPanel::Meters)
                == Some(true),
            page: self.desk.page,
        };
        let out = self
            .sound
            .mixer_panel(sheet_id, ui, env, self.inspector.isolation_mut());
        if out.toggle_exclusive_solo {
            self.timeline
                .change_options(|o| o.exclusive_solo = !o.exclusive_solo);
        }
        if let Some(id) = out.inspect {
            let _ = self.inspect_audio_track(sheet_id, Some(id), ui.ctx());
        }
        if let Some(id) = out.open_path {
            let _ = self.open_path_settings(id);
        }
        if let Some((track, n)) = out.open_insert {
            let _ = self.open_insert(track, n, None);
        }
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn viewer_meter(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, rect: egui::Rect) {
        if let Some(req) = self.sound.viewer_meter(&self.snap, sheet_id, ui, rect) {
            self.send_request(req);
        }
    }

    pub(crate) fn open_noise(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let project = self.project_shared();
        self.inspector
            .open_noise(project.as_deref(), sheet_id, clips);
    }

    pub(crate) fn noise_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let pasted = match self.sound.copied_effect() {
            Some(crate::controls::inserts::CopiedEffect::NoiseReduction(s)) => Some(*s),
            _ => None,
        };
        let (copy, send) = self
            .inspector
            .noise_window(project.as_deref(), sheet_id, ctx, pasted);
        if let Some(s) = copy {
            self.sound
                .copy_effect(crate::controls::inserts::CopiedEffect::NoiseReduction(s));
        }
        if let Some(req) = send {
            self.send_request(req);
        }
    }

    pub(crate) fn open_reverb(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let project = self.project_shared();
        self.inspector
            .open_reverb(project.as_deref(), sheet_id, clips);
    }

    pub(crate) fn reverb_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let pasted = match self.sound.copied_effect() {
            Some(crate::controls::inserts::CopiedEffect::Reverb(s)) => Some(*s),
            _ => None,
        };
        let (copy, send) = self
            .inspector
            .reverb_window(project.as_deref(), sheet_id, ctx, pasted);
        if let Some(s) = copy {
            self.sound
                .copy_effect(crate::controls::inserts::CopiedEffect::Reverb(s));
        }
        if let Some(req) = send {
            self.send_request(req);
        }
    }

    pub(crate) fn open_path_settings(&mut self, id: TrackId) -> Result<(), String> {
        let project = self.project_shared();
        self.inspector.open_path_settings(project.as_deref(), id)
    }

    pub(crate) fn path_settings_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self
            .inspector
            .path_settings_window(project.as_deref(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text_plus_typing(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: egui::Rect,
        (clip, comp): (
            vidcut_project::model::Timed<&vidcut_project::model::Clip>,
            &vidcut_project::model::Composition,
        ),
        size: (u32, u32),
    ) {
        let project = self.project_shared();
        let env = crate::panels::inspector::text_plus_text::TextPlusEnv {
            project: project.as_deref(),
            at: self.page_at(sheet_id),
            fonts: self.fonts(),
            nodes: self.color.nodes(),
        };
        for req in
            self.inspector
                .text_plus_typing(env, sheet_id, ui, resp, picture, (clip, comp), size)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn type_text_plus_text(&mut self, sheet_id: &SheetId) -> Result<(), String> {
        let project = self.project_shared();
        let at = self.page_at(sheet_id);
        let page_clip = self.page_clip(sheet_id);
        let nodes = self.color.nodes().to_vec();
        let send = self.inspector.type_text_plus_text(
            project.as_deref(),
            sheet_id,
            at,
            page_clip,
            &nodes,
        )?;
        for req in send {
            self.send_request(req);
        }
        Ok(())
    }

    pub(crate) fn stop_text_plus_text(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let at = self.page_at(sheet_id);
        for req in self
            .inspector
            .stop_text_plus_text(project.as_deref(), sheet_id, at)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn show_reframe_tool(&mut self, sheet_id: &SheetId) {
        self.viewer.show_reframe_tool_overlay();
        self.select_shown(sheet_id);
    }

    pub(crate) fn retime_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if let Some(req) =
            self.timeline
                .retime_window(&self.live, self.snap.project(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn delete_transition(&self, sheet_id: &SheetId) -> bool {
        if let Some(req) = self.timeline.delete_transition(self.project(), sheet_id) {
            self.send_request(req);
            return true;
        }
        false
    }

    pub(crate) fn settle_transition_drafts(
        &mut self,
        sheet_id: &SheetId,
        showing: Option<(TrackId, i64)>,
        ctx: &egui::Context,
    ) {
        let out =
            self.timeline
                .settle_transition_drafts(self.snap.project(), sheet_id, showing, ctx);
        self.apply_transition_out(sheet_id, out);
    }

    pub(crate) fn transition_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let (shown, out) = self.timeline.transition_form(
            self.snap.project(),
            sheet_id,
            self.snap.timeline.position,
            ui,
        );
        self.apply_transition_out(sheet_id, out);
        shown
    }

    pub(crate) fn fade_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if let Some(req) = self
            .timeline
            .fade_window(self.snap.project(), sheet_id, ctx)
        {
            self.send_request(req);
        }
    }

    fn apply_transition_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::timeline::fades::TransitionOut,
    ) {
        for req in out.send {
            self.send_request(req);
        }
        for req in out.ask {
            self.send_asking_request(sheet_id, req);
        }
        if let Some(f) = out.seek {
            self.seek(PlayerId::Timeline, f, false);
        }
    }

    pub(crate) fn set_automation(
        &mut self,
        tracks: std::collections::BTreeMap<
            vidcut_project::model::TrackOrVca,
            vidcut_commands::AutomationRow,
        >,
        pencil: Option<bool>,
    ) -> Result<(), String> {
        let project = self.project_shared();
        self.timeline
            .set_automation(project.as_deref(), tracks, pencil)
    }

    pub(crate) fn toggle_automation(&mut self) {
        let project = self.project_shared();
        let playhead = self.landed_playhead();
        if let Some(req) =
            self.timeline
                .toggle_automation(project.as_deref(), self.desk.page, playhead)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn clear_automation_window(&mut self, ctx: &egui::Context) {
        let project = self.project_shared();
        let playhead = self.landed_playhead();
        if let Some(req) = self
            .timeline
            .clear_automation_window(project.as_deref(), playhead, ctx)
        {
            self.send_request(req);
        }
    }

    pub(crate) fn automation_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &crate::panels::timeline::Layout,
    ) -> bool {
        let (hit, send) =
            self.timeline
                .automation_pointer(self.desk.page, ui, resp, p, sheet_id, layout);
        if let Some(req) = send {
            self.send_request(req);
        }
        hit
    }

    pub(crate) fn select_automation(&mut self, sheet_id: &SheetId, all: bool) -> bool {
        let project = self.project_shared();
        self.timeline
            .select_automation(project.as_deref(), self.desk.page, sheet_id, all)
    }

    pub(crate) fn copy_automation(&mut self, cut: bool) -> bool {
        let project = self.project_shared();
        let (hit, send) = self
            .timeline
            .copy_automation(project.as_deref(), self.desk.page, cut);
        if let Some(req) = send {
            self.send_request(req);
        }
        hit
    }

    pub(crate) fn paste_automation(&mut self, sheet_id: &SheetId) -> bool {
        let project = self.project_shared();
        let playhead = self.landed_playhead();
        let (hit, send) = self.timeline.paste_automation(
            project.as_deref(),
            self.desk.page,
            sheet_id,
            playhead,
            self.snap.automation_clipboard.clone(),
        );
        if let Some(req) = send {
            self.send_request(req);
        }
        hit
    }

    pub(crate) fn automation_edit_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let playhead = self.landed_playhead();
        for req in self.timeline.automation_edit_menu(
            project.as_deref(),
            self.desk.page,
            sheet_id,
            playhead,
            &self.snap.bindings,
            self.snap.automation_clipboard.clone(),
            ui,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn delete_automation_points(&mut self, sheet_id: &SheetId, ripple: bool) -> bool {
        let project = self.project_shared();
        let (hit, send) = self.timeline.delete_automation_points(
            project.as_deref(),
            self.desk.page,
            sheet_id,
            ripple,
        );
        for req in send {
            self.send_request(req);
        }
        hit
    }

    pub(crate) fn vca_tracks_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let Some(p) = project.as_deref() else {
            return;
        };
        let playhead = self.landed_playhead();
        let pass = self.pass_frame();
        let rec_one = |v: &vidcut_project::model::Vca, param: vidcut_project::automation::Param| {
            let r = self.recorded(p, v, param)?;
            Some(crate::panels::timeline::vca_tracks::VcaRec {
                value: r.value,
                trim: r.trim,
                color: r.color(),
            })
        };
        let recs: Vec<_> = p
            .vcas()
            .iter()
            .map(|v| {
                (
                    rec_one(v, vidcut_project::automation::Param::Fader),
                    rec_one(v, vidcut_project::automation::Param::Mute),
                )
            })
            .collect();
        let rec_pts = |v: &vidcut_project::model::Vca, param: vidcut_project::automation::Param| {
            self.recording_points(p, v.into(), param)
        };
        let rec_points: Vec<_> = p
            .vcas()
            .iter()
            .map(|v| {
                (
                    rec_pts(v, vidcut_project::automation::Param::Fader),
                    rec_pts(v, vidcut_project::automation::Param::Mute),
                )
            })
            .collect();
        let mut fader_send = Vec::new();
        let sound = &mut self.sound;
        let mut fader = |ui: &mut egui::Ui,
                         rect: egui::Rect,
                         v: &vidcut_project::model::Vca,
                         above: f64,
                         auto: Option<f64>| {
            if let Some(own) = auto {
                sound.automated_fader(ui, rect, own, above);
            } else {
                let (_, send) = sound.vca_fader_field(ui, rect, v, above);
                if let Some(req) = send {
                    fader_send.push(req);
                }
            }
        };
        let out = {
            let mut env = crate::panels::timeline::vca_tracks::VcaEnv {
                project: Some(p),
                page: self.desk.page,
                playhead,
                pass,
                recs: &recs,
                rec_points: &rec_points,
                fader: &mut fader,
            };
            self.timeline.vca_tracks_panel(sheet_id, ui, &mut env)
        };
        for ((id, track, param), frame, value) in out.record {
            self.sound.record((id, &track, param), frame, value);
        }
        for (track, param, frame, value) in out.record_click {
            self.sound.record_click(&track, param, frame, value);
        }
        for req in fader_send.into_iter().chain(out.send) {
            self.send_request(req);
        }
        if out.open_vca_assign {
            let _ = self.open_vca_assign();
        }
    }

    pub(crate) fn sync_grid_on(&self) -> bool {
        self.pool.sync_grid_on(self.desk.left, self.snap.viewer)
    }

    pub(crate) fn sync_tick(&mut self) {
        let out = self.pool.sync_tick(
            self.desk.left,
            self.snap.timeline.position,
            self.snap.timeline.frames,
        );
        if out.show_timeline {
            self.show_timeline();
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn sync_overwrite(&mut self, ctx: &egui::Context) {
        let flags = self.timeline.only_flags();
        if let Some(msg) = self.pool.sync_overwrite(&self.live, &self.snap, flags, ctx) {
            self.say(msg);
        }
    }

    pub(crate) fn sync_keys(&mut self, ctx: &egui::Context) {
        if self.pool.sync_keys(self.desk.left, self.snap.viewer, ctx) {
            self.show_timeline();
        }
    }

    pub(crate) fn sync_numbers(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let out = self
            .pool
            .sync_numbers(self.desk.left, &self.snap, sheet_id, ctx);
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn sync_close_button(&mut self, ui: &mut egui::Ui, picture: egui::Rect) {
        if self
            .pool
            .sync_close_button(self.desk.left, self.snap.viewer, ui, picture)
        {
            self.show_timeline();
        }
    }

    pub(crate) fn sync_grid(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, area: egui::Rect) {
        let Some(p) = self.shown_project() else {
            return;
        };
        match self.pool.sync_grid_plan(&p, &self.snap, sheet_id) {
            crate::panels::pool::sync_bin::SyncGridPlan::Cells { rows, cells, speed } => {
                let picked = self.camera_grid(ui, area, &p, &cells, speed, None);
                let picked = picked.map(|i| cells[i].media);
                if let Some(row) = picked.and_then(|m| rows.iter().find(|r| r.media == m)) {
                    for req in self.pool.pick_sync_camera(self.snap.timeline.position, row) {
                        self.send_request(req);
                    }
                }
            }
            crate::panels::pool::sync_bin::SyncGridPlan::Empty(why) => {
                ui.allocate_rect(area, egui::Sense::hover());
                ui.painter_at(area).text(
                    area.center(),
                    egui::Align2::CENTER_CENTER,
                    why,
                    egui::FontId::proportional(14.0),
                    crate::controls::theme::colors().text_dim,
                );
                if let Some(cells) = &mut self.desk.cells {
                    cells.engine.keep(0);
                }
            }
        }
        ui.add_space(4.0);
        self.clip_edge_hint(sheet_id, ui);
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }

    pub(crate) fn sync_bin_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let env = crate::panels::pool::sync_bin::SyncBinEnv {
            snap: &self.snap,
            tiles: self.desk.tiles.as_deref(),
            waveform_style: self.timeline.options().waveform_style,
        };
        let out = self.pool.sync_bin_body(sheet_id, ui, &env);
        if self.snap.project().is_some() {
            let top = ui.cursor().top();
            ui.separator();
            self.edit_buttons(sheet_id, ui);
            let buttons = ui.cursor().top() - top;
            self.pool.note_buttons_height(buttons, ui.ctx());
        }
        if let Some(to) = out.seek {
            self.seek(PlayerId::Timeline, to, true);
        }
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn open_new_timeline(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        self.pool
            .open_new_timeline(project.as_deref(), &self.snap.pool.bin, sheet_id);
    }

    pub(crate) fn open_new_timeline_with(
        &mut self,
        sheet_id: &SheetId,
        clips: Vec<vidcut_commands::TimelineSource>,
    ) {
        let project = self.project_shared();
        self.pool
            .open_new_timeline_with(project.as_deref(), &self.snap.pool.bin, sheet_id, clips);
    }

    pub(crate) fn timeline_selection(&mut self, ui: &mut egui::Ui, lit: bool) -> egui::Response {
        let stacked = self.stacked_active();
        let active_tab = self.timeline.stacked().active_timeline();
        let (resp, picked) = crate::panels::pool::timelines::timeline_selection_ui(
            ui,
            self.project(),
            stacked,
            active_tab,
            lit,
        );
        if let Some(id) = picked {
            self.open_timeline_from_ui(id);
        }
        resp
    }

    pub(crate) fn timeline_windows(&mut self, ctx: &egui::Context) {
        let project = self.project_shared();
        for req in self.pool.timeline_windows(project.as_deref(), ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn open_sync_clips(&mut self, ctx: &egui::Context) {
        let out = self.pool.open_sync_clips(&self.live, &self.snap, ctx);
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn open_sync_group(&mut self, id: vidcut_project::model::SyncGroupId) {
        let project = self.project_shared();
        let out = self
            .pool
            .open_sync_group(&self.live, project.as_deref(), id);
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn sync_clips_keys(&mut self, ctx: &egui::Context) {
        if !self.pool.syncing() {
            return;
        }
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape {
            self.pool.sync_clips_keys(
                &self.snap,
                &self.live,
                self.desk.drawer.as_ref(),
                true,
                0,
                false,
            );
            return;
        }
        let bindings = &self.snap.bindings;
        let fast = i64::from(self.snap.fast_nudge_frames.max(1));
        let nudge: i64 = ctx.input(|i| {
            i.events
                .iter()
                .map(|e| {
                    match crate::frame::shortcuts::owner(
                        bindings,
                        vidcut_settings::shortcuts::Panel::App,
                        e,
                    ) {
                        Some((vidcut_settings::shortcuts::Action::TrimLeft, _)) => -1,
                        Some((vidcut_settings::shortcuts::Action::TrimRight, _)) => 1,
                        Some((vidcut_settings::shortcuts::Action::TrimMultiLeft, _)) => -fast,
                        Some((vidcut_settings::shortcuts::Action::TrimMultiRight, _)) => fast,
                        _ => 0,
                    }
                })
                .sum()
        });
        let play_or_stop = ctx.input_mut(|i| {
            crate::frame::shortcuts::take(
                bindings,
                i,
                vidcut_settings::shortcuts::Action::PlayOrStop,
            )
        });
        if let Some(msg) = self.pool.sync_clips_keys(
            &self.snap,
            &self.live,
            self.desk.drawer.as_ref(),
            false,
            nudge,
            play_or_stop,
        ) {
            self.say(msg);
        }
    }

    pub(crate) fn sync_clips_window(&mut self, ctx: &egui::Context) {
        const WINDOW: crate::frame::window::Separate = crate::frame::window::Separate {
            title: "Sync Clips",
            file: "window-sync-clips.json",
            size: [980.0, 700.0],
        };
        let sync_env = crate::panels::pool::sync_bin::SyncBinEnv {
            snap: &self.snap,
            tiles: self.desk.tiles.as_deref(),
            waveform_style: self.timeline.options().waveform_style,
        };
        let env = crate::panels::pool::sync_clips::SyncClipsEnv {
            live: &self.live,
            snap: &self.snap,
            main_window: self.desk.main_window,
            drawer: self.desk.drawer.as_ref(),
            sync_env: &sync_env,
        };
        let (is_open, mut out) = self.pool.sync_clips_prepare(ctx, &env);
        if is_open {
            let colors = self.timeline_colors();
            let snap = &self.snap;
            let drawer = self.desk.drawer.as_ref();
            let cells = &mut self.desk.cells;
            let mut camera_cells = |ui: &mut egui::Ui,
                                    pictures: &[egui::Rect],
                                    p: &Project,
                                    grid_cells: &[crate::controls::grid::GridCell],
                                    speed: f64| {
                crate::panels::viewer::camera_cells_ui(
                    ui,
                    pictures,
                    p,
                    grid_cells,
                    speed,
                    colors,
                    &snap.missing,
                    drawer,
                    cells,
                )
            };
            let mut open = true;
            let mut cancel = false;
            let owner = env.main_window;
            let mut window = std::mem::take(&mut self.desk.sync_clips_window);
            crate::frame::window::separate_window(
                ctx,
                &mut window,
                owner,
                &WINDOW,
                &mut open,
                |ui| {
                    cancel = self
                        .pool
                        .sync_clips_body(ui, &env, &mut camera_cells, &mut out);
                },
            );
            self.desk.sync_clips_window = window;
            self.pool
                .sync_clips_finish(ctx, &self.live, !open || cancel);
            if !open || cancel {
                self.desk.sync_clips_window.close();
            }
        } else {
            self.desk.sync_clips_window.close();
        }
        for req in out.send {
            self.send_request(req);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn pool_takes_keys(&self) -> bool {
        self.pool.focused()
            && match self.desk.page {
                Page::Audio => {
                    self.pages
                        .opened(Page::Audio, vidcut_commands::GuiPanel::Media)
                        == Some(true)
                }
                Page::Effects | Page::Export => false,
                Page::Edit => self
                    .pages
                    .edit()
                    .visible(crate::pages::edit_page::EditLeft::Media),
                Page::Cut | Page::Color => self.desk.left == LeftTab::Pool,
            }
    }

    pub(crate) fn pool_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let out = {
            let env = crate::panels::pool::PoolEnv {
                live: &self.live,
                snap: &self.snap,
                page: self.desk.page,
                tiles: self.desk.tiles.as_deref(),
                waveform_style: self.timeline.options().waveform_style,
                dragged_bin: self.timeline.dragged_bin(),
                dragging_media: self.timeline.dragging_media(),
                timeline_colors: self.timeline_colors(),
                timelines_env: crate::panels::pool::timelines::TimelinesEnv {
                    project: project.as_deref(),
                    pool: &self.snap.pool,
                    selected_media: &self.snap.selection.media,
                    highlighted: self.timeline.stacked().highlighted_timeline,
                    stacked: self.stacked_active(),
                    active_tab: self.timeline.stacked().active_timeline(),
                },
            };
            let mut offline_ops = Vec::new();
            let out = {
                let mut offline_menu =
                    |ui: &mut egui::Ui, id: vidcut_project::model::TimelineId| {
                        if let Some(req) = crate::panels::viewer::offline_ref::link_offline_menu_for(
                            ui,
                            project.as_deref(),
                            id,
                        ) {
                            offline_ops.push(req);
                        }
                    };
                self.pool
                    .pool_panel_body(sheet_id, ui, &env, &mut offline_menu)
            };
            let mut out = out;
            out.send.extend(offline_ops);
            out
        };
        let top = ui.cursor().top();
        ui.separator();
        self.edit_buttons(sheet_id, ui);
        let buttons = ui.cursor().top() - top;
        self.pool.note_buttons_height(buttons, ui.ctx());
        self.apply_pool_out(sheet_id, ui.ctx(), out);
    }

    fn apply_pool_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        out: crate::panels::pool::PoolOut,
    ) {
        if out.import_media {
            self.import_media();
        }
        if out.import_folder {
            self.import_folder();
        }
        if let Some(of) = out.import_matte {
            self.import_matte(of);
        }
        if out.relink_missing {
            self.relink_missing(ctx);
        }
        for id in out.relink_one {
            self.relink_one(ctx, id);
        }
        if out.open_sync_clips {
            self.open_sync_clips(ctx);
        }
        if let Some(group) = out.open_sync_group {
            self.open_sync_group(group);
        }
        if out.open_new_timeline {
            self.open_new_timeline(sheet_id);
        }
        if let Some(clips) = out.open_new_timeline_with {
            self.open_new_timeline_with(sheet_id, clips);
        }
        if out.unhighlight {
            self.timeline.unhighlight();
        }
        if let Some(id) = out.open_timeline {
            self.open_timeline_from_ui(id);
        }
        if let Some(id) = out.open_timeline_source {
            self.open_timeline_with_source_viewer(id);
        }
        if let Some((compound, name, len, press)) = out.drag_compound {
            self.timeline
                .start_compound_drag(compound, &name, len, press);
        }
        if let Some((path, press)) = out.drag_bin {
            self.timeline.start_bin_drag(&path, press);
        }
        if let Some((first, all, grab, press)) = out.drag_media {
            self.timeline.start_media_drag(first, all, grab, press);
        }
        if let Some((first, stream, press)) = out.drag_stream {
            self.timeline
                .start_media_stream_drag(first, Vec::new(), 0, stream, press);
        }
        if let Some((p, template, press)) = out.drag_title {
            self.timeline.start_title_drag(&p, template, press);
        }
        if let Some((id, press)) = out.drag_subtitle {
            self.start_subtitle_drag(id, press);
        }
        if let Some(template) = out.add_title_template {
            self.add_title_template(ctx, &template);
        }
        if let Some(id) = out.open_edit_subclip {
            self.open_edit_subclip(id);
        }
        if let Some(ids) = out.open_transcribe {
            self.open_transcribe(ids);
        }
        for req in out.send {
            self.send_request(req);
        }
        for req in out.ask {
            self.send_asking_request(sheet_id, req);
        }
        for (reqs, label) in out.batches {
            self.send_requests(reqs, label);
        }
    }

    pub(crate) fn chosen_media(&self) -> Option<vidcut_project::model::MediaId> {
        self.pool.chosen_media(&self.snap.selection.media)
    }

    pub(crate) fn bin_drag_label(&self) -> Option<String> {
        self.pool.bin_drag_label(self.timeline.dragged_bin())
    }

    pub(crate) fn new_bin(&mut self) {
        let project = self.project_shared();
        self.pool.new_bin(project.as_deref(), &self.snap.pool.bin);
    }

    pub(crate) fn remove_media_window(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.pool.remove_media_window(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn edit_buttons(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        const EDIT_ICONS: f32 = 11.0;
        const EDIT_ICON: f32 = 16.0;
        const EDIT_ICON_GAP: f32 = 4.0;
        use egui_phosphor::regular::{
            ARROW_LINE_DOWN as SMART_INSERT, ARROW_LINE_RIGHT as APPEND,
            ARROWS_LEFT_RIGHT as RIPPLE_OVERWRITE, CLOCK as SOURCE_OVERWRITE,
            INTERSECT as DISSOLVE, LINE_VERTICAL as CUT, MAGNIFYING_GLASS_PLUS as CLOSE_UP,
            STACK as PLACE_ON_TOP, WAVE_SINE as SMOOTH_CUT,
        };
        use vidcut_commands::{EditDissolve, EditRemoveTransition, ViewerMode};
        use vidcut_project::model::{Course, PictureTransition, SmoothMode, SmoothProcess};
        ui.horizontal(|ui| {
            let spare = ui.available_width() - EDIT_ICONS * (EDIT_ICON + EDIT_ICON_GAP);
            let spacing = ui.spacing_mut();
            spacing.item_spacing.x = EDIT_ICON_GAP;
            spacing.button_padding.x = spacing
                .button_padding
                .x
                .min((spare / (2.0 * EDIT_ICONS)).max(0.0));
            self.edit_only_toggles(ui, EDIT_ICON);
            let buttons = [
                (SMART_INSERT, "Smart Insert", "edit.smart_insert"),
                (APPEND, "Append", "edit.append"),
                (
                    RIPPLE_OVERWRITE,
                    "Ripple Overwrite",
                    "edit.ripple_overwrite",
                ),
            ];
            for (glyph, name, method) in buttons {
                if edit_icon_btn(ui, glyph, name, EDIT_ICON) {
                    self.edit_function(sheet_id, method);
                }
            }
            if edit_icon_btn(ui, CLOSE_UP, "Close Up", EDIT_ICON) {
                self.close_up(sheet_id);
            }
            if edit_icon_btn(ui, PLACE_ON_TOP, "Place On Top", EDIT_ICON) {
                self.edit_function(sheet_id, "edit.place_on_top");
            }
            if edit_icon_btn(ui, SOURCE_OVERWRITE, "Source Overwrite", EDIT_ICON) {
                if self.desk.left == LeftTab::SyncBin && self.snap.viewer == ViewerMode::SourceClip
                {
                    self.sync_overwrite(ui.ctx());
                } else {
                    self.edit_function(sheet_id, "edit.source_overwrite");
                }
            }
            let at = self.snap.timeline.position;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if edit_icon_btn(ui, SMOOTH_CUT, "Smooth Cut", EDIT_ICON) {
                    self.send_asking_request(
                        sheet_id,
                        Request::Edit(EditCommand::EditDissolve(EditDissolve {
                            at: Some(TimeSpec::Frames(at)),
                            transition: PictureTransition::SmoothCut {
                                mode: SmoothMode::Better,
                                process: SmoothProcess::Ai,
                                course: Course::PLAIN,
                            },
                            ..EditDissolve::default()
                        })),
                    );
                }
                if edit_icon_btn(ui, DISSOLVE, "Dissolve", EDIT_ICON) {
                    self.send_request(Request::Edit(EditCommand::EditDissolve(EditDissolve {
                        at: Some(TimeSpec::Frames(at)),
                        ..EditDissolve::default()
                    })));
                }
                if edit_icon_btn(ui, CUT, "Cut", EDIT_ICON) {
                    self.send_request(Request::Edit(EditCommand::EditRemoveTransition(
                        EditRemoveTransition {
                            at: Some(TimeSpec::Frames(at)),
                            ..EditRemoveTransition::default()
                        },
                    )));
                }
            });
        });
        let sources = self.edit_sources();
        let text = match sources.len() {
            0 if self.sync_grid_on() => "No source: select a camera".to_string(),
            0 => "No source: open a clip or select pool media".to_string(),
            1 => match self.snap.open_generator() {
                Some(g) => {
                    let (a, b) = g.range();
                    format!("Source: {} ({} long)", g.name(), self.src_tc(b - a))
                }
                None if sources[0].source.compound.is_some() => {
                    let shown = self.project().zip(self.snap.open_compound()).map(|(p, k)| {
                        let (a, b) = vidcut_project::lookup::compound::host_span(
                            p,
                            k,
                            vidcut_project::lookup::compound::marked(p, sheet_id, k),
                        );
                        (k.name.clone(), b - a)
                    });
                    let (name, len) = shown.unwrap_or_default();
                    format!(
                        "Source: {} ({} long)",
                        crate::controls::text::elide(&name, 30),
                        self.src_tc(len)
                    )
                }
                None if sources[0].source.timeline.is_some() => {
                    let shown =
                        self.project()
                            .zip(self.snap.open_source_timeline())
                            .map(|(p, t)| {
                                let len = p
                                    .played(t.id)
                                    .map(|k| {
                                        let (a, b) = vidcut_project::lookup::nested::span(k);
                                        let (a, b) = vidcut_project::lookup::compound::host_span(
                                            p,
                                            k,
                                            (a, b),
                                        );
                                        (b - a).max(0)
                                    })
                                    .unwrap_or(0);
                                (t.name.clone(), len)
                            });
                    let (name, len) = shown.unwrap_or_default();
                    format!(
                        "Source: {} ({} long)",
                        crate::controls::text::elide(&name, 30),
                        self.src_tc(len)
                    )
                }
                None => {
                    let s = &sources[0].source;
                    let name = s.media.map_or_else(String::new, |id| {
                        self.project()
                            .and_then(|p| p.media(id))
                            .map_or_else(|| id.to_string(), |m| m.name.clone())
                    });
                    format!(
                        "Source: {} ({})",
                        crate::controls::text::elide(&name, 30),
                        range_text_of(self, s)
                    )
                }
            },
            n => format!("Source: {n} selected clips"),
        };
        ui.label(dim(text).small());
    }

    pub(crate) fn left_content(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.pool.clear_bin_area();
        match self.desk.left {
            LeftTab::Pool => self.pool_panel(sheet_id, ui),
            LeftTab::SyncBin => self.sync_bin_panel(sheet_id, ui),
            LeftTab::Transitions => {
                self.pool.unfocus();
                self.transitions_panel(sheet_id, ui);
            }
            LeftTab::Titles => {
                self.pool.unfocus();
                self.titles_panel(sheet_id, ui);
            }
            LeftTab::Effects => {
                self.pool.unfocus();
                self.effects_panel(sheet_id, ui);
            }
            LeftTab::Inspector => {
                self.pool.unfocus();
                self.inspector_panel(sheet_id, ui);
            }
            LeftTab::Keyframes => {
                self.pool.unfocus();
                self.keyframe_panel(sheet_id, ui);
            }
            LeftTab::Hidden => self.pool.pool_gone(ui.ctx()),
        }
    }

    pub(crate) fn index_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let env = crate::panels::timeline::edit_index::IndexEnv {
            project: project.as_ref(),
            missing: &self.snap.missing,
            tiles: self.desk.tiles.as_deref(),
            timeline_pos: self.snap.timeline.position,
            index_tab: self.pages.edit().index,
            index_layout: self.snap.index_layout.as_deref(),
            index_layouts: &self.snap.index_layouts,
        };
        let out = self.timeline.index_panel(sheet_id, ui, &env);
        if out.unfocus_pool {
            self.pool.unfocus();
        }
        if let Some(tab) = out.set_index_tab {
            self.pages.set_index(tab);
        }
        if out.export_csv {
            let stem = self
                .snap
                .project
                .as_ref()
                .and_then(|s| s.path.file_stem())
                .map_or("timeline".into(), |s| s.to_string_lossy().into_owned());
            let file = format!("{stem} Edit Index.csv");
            let dialogs = self.desk.pickers.clone();
            let folder = self
                .desk
                .folders
                .get(crate::controls::folders::Kind::Exports)
                .or_else(|| self.project_folder())
                .unwrap_or_else(|| PathBuf::from("."));
            self.timeline
                .set_saving_csv(crate::controls::ask::Picked::ask(
                    ui.ctx(),
                    dialogs.save_file("Export Edit Index", &folder, &file, &["csv", "txt"]),
                ));
        }
        if out.export_pdf {
            let stem = self
                .snap
                .project
                .as_ref()
                .and_then(|s| s.path.file_stem())
                .map_or("timeline".into(), |s| s.to_string_lossy().into_owned());
            let file = format!("{stem} Markers Report.pdf");
            let dialogs = self.desk.pickers.clone();
            let folder = self
                .desk
                .folders
                .get(crate::controls::folders::Kind::Exports)
                .or_else(|| self.project_folder())
                .unwrap_or_else(|| PathBuf::from("."));
            self.timeline
                .set_saving_pdf(crate::controls::ask::Picked::ask(
                    ui.ctx(),
                    dialogs.save_file("Export Markers Report", &folder, &file, &["pdf"]),
                ));
        }
        for batch in out.batches {
            self.send_requests(batch, None);
        }
        if let Some(at) = out.seek {
            self.seek(PlayerId::Timeline, at, false);
        }
    }

    pub(crate) fn subtitle_row(&self) -> Option<f32> {
        self.timeline.subtitle_row(self.desk.page == Page::Edit)
    }

    pub(crate) fn page_step(&mut self, sheet_id: &SheetId, forward: bool) {
        let end = self.shown_project().map_or(0, |p| p.end(sheet_id));
        let at = self.snap.timeline.position;
        if let Some(to) = self.timeline.page_step(end, at, forward) {
            self.seek(PlayerId::Timeline, to, false);
        }
    }

    pub(crate) fn track_dividers(
        &mut self,
        ui: &egui::Ui,
        header: egui::Rect,
        rows: &crate::panels::timeline::geometry::Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let Some(all) = self.snap.project() else {
            return;
        };
        let key = crate::panels::timeline::view::shown_key(all);
        let edit_rows = self.desk.page == Page::Edit;
        let locked = self.pages.locked();
        self.timeline
            .track_dividers(ui, header, rows, p, all, key, sheet_id, edit_rows, locked);
    }

    pub(crate) fn view_drag(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &crate::panels::timeline::Layout,
        now: std::time::Instant,
    ) -> bool {
        let edit_rows = self.desk.page == Page::Edit;
        let drawn = self.drawn_playhead();
        let (used, seek) = self
            .timeline
            .view_drag(ui, resp, p, sheet_id, layout, now, edit_rows, drawn);
        if let Some(to) = seek {
            self.seek(PlayerId::Timeline, to, true);
        }
        used
    }

    pub(crate) fn pointer_playhead(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &crate::panels::timeline::Layout,
    ) {
        let edit_rows = self.desk.page == Page::Edit;
        let asking = self.asking();
        let skim_held = ui.input(|i| {
            crate::frame::shortcuts::held(
                &self.snap.bindings,
                i,
                vidcut_settings::shortcuts::Action::Skim,
            )
        });
        let to = self.timeline.pointer_playhead(
            ui,
            p,
            sheet_id,
            layout,
            edit_rows,
            asking,
            skim_held,
            self.snap.timeline.position,
        );
        if let Some(to) = to {
            self.seek(PlayerId::Timeline, to, false);
        }
    }

    fn multicam_env<'a>(
        &'a self,
        project: Option<&'a Project>,
    ) -> crate::panels::timeline::multicam::MulticamEnv<'a> {
        let player = self.snap.player(PlayerId::Timeline);
        crate::panels::timeline::multicam::MulticamEnv {
            project,
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers: self.two_viewers(),
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool.syncing(),
            bindings: &self.snap.bindings,
        }
    }

    fn apply_multicam_out(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        out: crate::panels::timeline::multicam::MulticamOut,
    ) {
        if out.want_one_viewer {
            self.viewer.want_one();
        }
        for req in out.send {
            self.send_request(req);
        }
        if let Some((reqs, model)) = out.ask {
            self.ask_request(reqs, model);
        }
        if out.draw_transport {
            self.transport(sheet_id, ui, PlayerId::Timeline, None);
        }
    }

    pub(crate) fn multicam_in_source(&self) -> bool {
        self.snap.multicam && self.snap.viewer == ViewerMode::Timeline && self.two_viewers()
    }

    pub(crate) fn multicam_view(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: egui::Rect,
    ) {
        let p = self.shown_project();
        let colors = self.timeline_colors();
        let env = {
            let player = self.snap.player(PlayerId::Timeline);
            crate::panels::timeline::multicam::MulticamEnv {
                project: p.as_deref(),
                has_project: self.snap.project.is_some(),
                selected_clips: &self.snap.selection.clips,
                timeline_pos: player.position,
                timeline_playing: player.playing,
                timeline_speed: player.speed,
                angle_tracks: self.snap.angle_tracks,
                multicam: self.snap.multicam,
                viewer_mode: self.snap.viewer,
                two_viewers: self.two_viewers(),
                multicam_grid: self.snap.multicam_grid,
                multicam_page: self.snap.multicam_page,
                pool_syncing: self.pool.syncing(),
                bindings: &self.snap.bindings,
            }
        };
        let out = {
            let missing = &self.snap.missing;
            let drawer = self.desk.drawer.as_ref();
            let desk_cells = &mut self.desk.cells;
            let mut camera_grid =
                |ui: &mut egui::Ui,
                 area: egui::Rect,
                 p: &Project,
                 cells: &[crate::controls::grid::GridCell],
                 speed: f64,
                 shape: Option<(usize, usize)>| {
                    crate::panels::viewer::camera_grid_ui(
                        ui, area, p, cells, speed, shape, colors, missing, drawer, desk_cells,
                    )
                };
            self.timeline
                .multicam_view(sheet_id, ui, area, &env, &mut camera_grid)
        };
        self.apply_multicam_out(sheet_id, ui, out);
    }

    pub(crate) fn multicam_source(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let p = self.shown_project();
        let colors = self.timeline_colors();
        let env = {
            let player = self.snap.player(PlayerId::Timeline);
            crate::panels::timeline::multicam::MulticamEnv {
                project: p.as_deref(),
                has_project: self.snap.project.is_some(),
                selected_clips: &self.snap.selection.clips,
                timeline_pos: player.position,
                timeline_playing: player.playing,
                timeline_speed: player.speed,
                angle_tracks: self.snap.angle_tracks,
                multicam: self.snap.multicam,
                viewer_mode: self.snap.viewer,
                two_viewers: self.two_viewers(),
                multicam_grid: self.snap.multicam_grid,
                multicam_page: self.snap.multicam_page,
                pool_syncing: self.pool.syncing(),
                bindings: &self.snap.bindings,
            }
        };
        let out = {
            let missing = &self.snap.missing;
            let drawer = self.desk.drawer.as_ref();
            let desk_cells = &mut self.desk.cells;
            let mut camera_grid =
                |ui: &mut egui::Ui,
                 area: egui::Rect,
                 p: &Project,
                 cells: &[crate::controls::grid::GridCell],
                 speed: f64,
                 shape: Option<(usize, usize)>| {
                    crate::panels::viewer::camera_grid_ui(
                        ui, area, p, cells, speed, shape, colors, missing, drawer, desk_cells,
                    )
                };
            self.timeline
                .multicam_source(sheet_id, ui, &env, &mut camera_grid)
        };
        self.apply_multicam_out(sheet_id, ui, out);
    }

    pub(crate) fn multicam_clip_menu(&self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let p = self.project();
        let env = self.multicam_env(p);
        let out = self.timeline.multicam_clip_menu(sheet_id, ui, &env);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn edit_multicam_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let two_viewers = self.two_viewers();
        let player = self.snap.player(PlayerId::Timeline);
        let env = crate::panels::timeline::multicam::MulticamEnv {
            project: self.snap.project(),
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers,
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool.syncing(),
            bindings: &self.snap.bindings,
        };
        let out = self.timeline.edit_multicam_menu(sheet_id, ui, &env);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn smart_switch_window_tick(&mut self, ctx: &egui::Context) {
        let out = self.timeline.smart_switch_window_tick(ctx);
        for req in out.send {
            self.send_request(req);
        }
        if let Some((reqs, model)) = out.ask {
            self.ask_request(reqs, model);
        }
    }

    pub(crate) fn multicam_keys(&self, sheet_id: &SheetId, fired: &crate::frame::shortcuts::Fired) {
        let p = self.project();
        let env = self.multicam_env(p);
        let pressed = fired.actions();
        let out = self.timeline.multicam_keys(sheet_id, &pressed, &env);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn stacked_active(&self) -> bool {
        self.timeline.stacked_active(
            self.desk.page == Page::Edit,
            self.snap.loaded_source_timeline().is_some(),
        )
    }

    pub(crate) fn source_timeline_focused(&self) -> bool {
        self.timeline.source_timeline_focused(
            self.desk.page == Page::Edit,
            self.snap.loaded_source_timeline().is_some(),
        )
    }

    pub(crate) fn active_tab_empty(&self) -> bool {
        self.timeline.active_tab_empty(
            self.desk.page == Page::Edit,
            self.snap.loaded_source_timeline().is_some(),
        )
    }

    fn apply_stacked_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        out: crate::panels::timeline::stacked::StackedOut,
    ) {
        if let Some(msg) = out.say {
            self.say(msg);
        }
        if out.show_pool {
            self.show_panel(sheet_id, vidcut_commands::GuiPanel::Media, ctx);
        }
        if out.clear_pool_search {
            self.pool.clear_search();
        }
        if let Some((id, name)) = out.rename_timeline {
            self.pool.rename_timeline(id, name);
        }
        if let Some((from, want, req)) = out.open_pending {
            let answer = self.send_request_answered(req);
            self.timeline.set_pending_open(from, want, answer);
        }
        for req in out.send {
            self.send_request(req);
        }
        if let Some(to) = out.seek_source {
            self.seek(PlayerId::Source, to, false);
        }
        if let Some(to) = out.seek_timeline {
            self.seek(PlayerId::Timeline, to, false);
        }
    }

    pub(crate) fn open_timeline_from_ui(&mut self, id: vidcut_project::model::TimelineId) {
        let stacked_active = self.stacked_active();
        let p = self.project_shared();
        let out = self
            .timeline
            .open_timeline_from_ui(id, stacked_active, p.as_deref());
        if let Some((from, want, req)) = out.open_pending {
            let answer = self.send_request_answered(req);
            self.timeline.set_pending_open(from, want, answer);
        }
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn stacked_state(&self) -> crate::bridge::StackedTimelinesState {
        let src = self.snap.loaded_source_timeline().map(|t| t.id);
        self.timeline.stacked_state(src)
    }

    pub(crate) fn sync_stacked(&mut self, p: &Project) {
        let path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let open_seq = self.snap.timeline_open_seq;
        let has_src = self.snap.loaded_source_timeline().is_some();
        self.timeline.sync_stacked(p, path, open_seq, has_src);
    }

    pub(crate) fn toggle_source_timeline_view(&mut self) {
        let has_src = self.snap.loaded_source_timeline().is_some();
        let out = self.timeline.toggle_source_timeline_view(has_src);
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn open_timeline_with_source_viewer(
        &mut self,
        id: vidcut_project::model::TimelineId,
    ) {
        let out = self.timeline.open_timeline_with_source_viewer(id);
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn copy_source_timeline_selection(&mut self, ctx: &egui::Context) -> bool {
        let focused = self.source_timeline_focused();
        let tl_id = self.snap.loaded_source_timeline().map(|t| t.id);
        let p = self.project();
        if let Some(req) = self
            .timeline
            .copy_source_timeline_selection(ctx, focused, tl_id, p)
        {
            self.send_request(req);
            true
        } else {
            false
        }
    }

    pub(crate) fn apply_stacked_action(
        &mut self,
        sheet_id: &SheetId,
        change: crate::bridge::StackedTimelinesChange,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let p = self
            .project()
            .cloned()
            .ok_or_else(|| "Open a project first".to_string())?;
        let path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let open_seq = self.snap.timeline_open_seq;
        let has_src = self.snap.loaded_source_timeline().is_some();
        let out = self
            .timeline
            .apply_stacked_action(change, &p, path, open_seq, has_src)?;
        self.apply_stacked_out(sheet_id, ctx, out);
        Ok(())
    }

    pub(crate) fn stacked_timeline_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        full: egui::Rect,
    ) {
        let look = self.look();
        let subtitle_row = self.subtitle_row();
        let linked_selection = self.linked_selection();
        let env = crate::panels::timeline::stacked::StackedEnv {
            pages_locked: self.pages.locked(),
            project_path: self.snap.project.as_ref().map(|s| s.path.as_path()),
            timeline_open_seq: self.snap.timeline_open_seq,
            source_timeline_id: self.snap.loaded_source_timeline().map(|t| t.id),
            source_pos: self.snap.source.position,
            timeline_pos: self.snap.timeline.position,
            playheads: &self.snap.playheads,
            linked_selection,
            look,
            subtitle_row,
            tiles: self.desk.tiles.as_deref(),
            waveforms: &self.snap.waveforms,
            missing: &self.snap.missing,
            transcribed: &self.snap.transcribed,
            live: &self.live,
            show_playhead_shadow: self.snap.show_playhead_shadow,
            pre_playhead_shadow_frames: self.snap.pre_playhead_shadow_frames,
            post_playhead_shadow_frames: self.snap.post_playhead_shadow_frames,
        };
        let (pass, out1) = self.timeline.stacked_begin_pass(ui, p, full, &env);
        let ctx = ui.ctx().clone();
        self.apply_stacked_out(sheet_id, &ctx, out1);
        let Some(pass) = pass else {
            return;
        };
        if let Some(slot) = &pass.active {
            if let Some(active_p) = &slot.active_project {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(slot.body)
                        .id_salt(("stacked-active", slot.pane)),
                );
                self.timeline_pane_body(&active_p.open_sheet(), &mut child, active_p, slot.body);
            } else {
                self.run_empty_pane_drag(ui);
            }
        }
        let look = self.look();
        let subtitle_row = self.subtitle_row();
        let linked_selection = self.linked_selection();
        let env2 = crate::panels::timeline::stacked::StackedEnv {
            pages_locked: self.pages.locked(),
            project_path: self.snap.project.as_ref().map(|s| s.path.as_path()),
            timeline_open_seq: self.snap.timeline_open_seq,
            source_timeline_id: self.snap.loaded_source_timeline().map(|t| t.id),
            source_pos: self.snap.source.position,
            timeline_pos: self.snap.timeline.position,
            playheads: &self.snap.playheads,
            linked_selection,
            look,
            subtitle_row,
            tiles: self.desk.tiles.as_deref(),
            waveforms: &self.snap.waveforms,
            missing: &self.snap.missing,
            transcribed: &self.snap.transcribed,
            live: &self.live,
            show_playhead_shadow: self.snap.show_playhead_shadow,
            pre_playhead_shadow_frames: self.snap.pre_playhead_shadow_frames,
            post_playhead_shadow_frames: self.snap.post_playhead_shadow_frames,
        };
        let out2 = self.timeline.stacked_finish_pass(ui, p, pass, &env2);
        self.apply_stacked_out(sheet_id, &ctx, out2);
    }

    pub(crate) fn dissolve_target(&self) -> vidcut_commands::EditDissolve {
        self.timeline.dissolve_target(
            self.project(),
            &self.shown_sheet(),
            self.snap.timeline.position,
            &self.snap.selection.clips,
        )
    }

    pub(crate) fn preview_mark(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(MediaId, vidcut_project::lookup::implied::Implied)> {
        self.implied_mark(p, sheet_id)
            .filter(|_| self.timeline.options().preview_marks)
    }

    pub(crate) fn edit_from(
        &mut self,
        sheet_id: &SheetId,
        method: &str,
        sources: Vec<crate::panels::timeline::EditSource>,
    ) {
        let active_empty = self.active_tab_empty();
        let multi = self.multi_on();
        let sync_grid = self.sync_grid_on();
        let out = self.timeline.edit_from(
            self.project(),
            sheet_id,
            method,
            sources,
            active_empty,
            self.snap.timeline.position,
            multi,
            self.desk.page,
            self.snap.decompose_on_edit,
            sync_grid,
        );
        if let Some(msg) = out.say {
            self.say(msg);
        }
        for req in out.send {
            self.send_request(req);
        }
    }

    pub(crate) fn undo_keys(&mut self, fired: &crate::frame::shortcuts::Fired) {
        let undo = fired.pressed(vidcut_settings::shortcuts::Action::Undo);
        let redo = fired.pressed(vidcut_settings::shortcuts::Action::Redo);
        for req in self.timeline.undo_keys(undo, redo) {
            self.send_request(req);
        }
    }

    pub(crate) fn sync_selection_follow(&mut self, sheet_id: &SheetId) {
        let active_empty = self.active_tab_empty();
        if let Some(req) = self.timeline.sync_selection_follow(
            self.snap.project(),
            sheet_id,
            self.desk.page == Page::Edit,
            active_empty,
            self.snap.timeline.position,
            &self.snap.selection.clips,
        ) {
            self.send_request(req);
        }
    }

    pub(crate) fn status_modes(&self, sheet_id: &SheetId, ui: &mut egui::Ui) -> egui::Response {
        let ripple = self.trim_ripple();
        let linked = self.linked_selection();
        self.timeline.status_modes(
            self.project(),
            sheet_id,
            self.desk.page,
            ripple,
            linked,
            self.snap.selection.ranges.len(),
            ui,
        )
    }

    pub(crate) fn selected_transition_params(
        &self,
        kind: &vidcut_project::model::PictureTransition,
    ) -> Option<vidcut_commands::EditDissolve> {
        self.timeline.selected_transition_params(
            self.project(),
            &self.shown_sheet(),
            self.snap.timeline.position,
            &self.snap.selection.clips,
            kind,
        )
    }

    pub(crate) fn selected_audio_transition_params(
        &self,
        kind: vidcut_project::model::AudioTransition,
    ) -> Option<vidcut_commands::EditDissolve> {
        self.timeline.selected_audio_transition_params(
            self.project(),
            &self.shown_sheet(),
            self.snap.timeline.position,
            &self.snap.selection.clips,
            kind,
        )
    }

    pub(crate) fn follow_project(&mut self, sheet_id: &SheetId) {
        if self.timeline.follow_snap(sheet_id, &self.snap)
            && let Some(p) = self.shown_project()
        {
            self.timeline.keep_existing(&p, sheet_id);
        }
    }

    pub(crate) fn tool_keys(
        &mut self,
        sheet_id: &SheetId,
        fired: &crate::frame::shortcuts::Fired,
        input: &egui::InputState,
    ) {
        let active_empty = self.active_tab_empty();
        let b = &self.snap.bindings;
        let held = |a| crate::frame::shortcuts::held_with_extras(b, input, a);
        let struck = |a| fired.struck(a).then(|| held(a));
        let keys = crate::panels::timeline::actions::ToolKeys {
            escape: input.key_pressed(egui::Key::Escape),
            selection: struck(Action::SelectionTool),
            trim: struck(Action::TrimTool),
            blade: struck(Action::BladeTool),
            held_selection: held(Action::SelectionTool),
            held_trim: held(Action::TrimTool),
            held_blade: held(Action::BladeTool),
            speed_struck: struck(Action::ChangeSpeed),
            speed_held: held(Action::ChangeSpeed),
        };
        let trigger = self.timeline.tool_keys(
            self.desk.page == Page::Edit,
            active_empty,
            !self.snap.selection.clips.is_empty(),
            &keys,
        );
        if trigger {
            self.trigger_change_speed(sheet_id);
        }
    }

    fn apply_title_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::inspector::titles::TitleOut,
    ) {
        if let Some(msg) = out.say {
            self.say(msg);
        }
        for batch in out.batches {
            self.send_requests(batch, None);
        }
        if let Some(to) = out.seek {
            self.seek(PlayerId::Timeline, to, false);
        }
        if let Some((clip, t)) = out.title_landing {
            self.title_landing(sheet_id, clip, &t);
        }
        if let Some(clip) = out.open_title {
            self.open_title(sheet_id, clip);
        }
        if out.sync_preview {
            self.sync_title_preview(sheet_id);
        }
    }

    pub(crate) fn add_title(&mut self, ctx: &egui::Context) {
        self.inspector.add_title(
            &self.live,
            ctx,
            self.snap.timeline.position,
            self.desk.page == Page::Edit,
        );
    }

    pub(crate) fn open_title(&mut self, sheet_id: &SheetId, id: ClipId) {
        self.show_title(sheet_id, id, true);
    }

    pub(crate) fn show_title(&mut self, sheet_id: &SheetId, id: ClipId, focus: bool) {
        self.open_inspector();
        self.inspect_title(sheet_id, id, focus);
    }

    pub(crate) fn retype_title(&mut self, sheet_id: &SheetId, text: String) {
        let p = self.project_shared();
        self.inspector.retype_title(p.as_deref(), sheet_id, text);
    }

    pub(crate) fn inspect_title(&mut self, sheet_id: &SheetId, id: ClipId, focus: bool) {
        if self.inspector.pinned_clip().is_some_and(|p| p != id) {
            return;
        }
        self.close_cue_form(sheet_id);
        self.close_track_form();
        self.inspector_saw_selection(sheet_id);
        if self
            .inspector
            .title_dialog()
            .as_ref()
            .is_some_and(|d| d.clip() == id)
        {
            self.inspector
                .open_title_dialog(id, None, [1.0, 1.0], focus);
            return;
        }
        self.close_title_form(sheet_id);
        let found = self.stored_title(sheet_id, id);
        let size = self.project().map_or([1.0, 1.0], |p| {
            [f64::from(p.width()), f64::from(p.height())]
        });
        self.inspector
            .open_title_dialog(id, found.as_ref(), size, focus);
    }

    pub(crate) fn close_title_form(&mut self, sheet_id: &SheetId) {
        let p = self.project_shared();
        let out = self.inspector.close_title_form(p.as_deref(), sheet_id);
        self.apply_title_out(sheet_id, out);
    }

    pub(crate) fn commit_title_form(&mut self, sheet_id: &SheetId, passed: Vec<String>) {
        let p = self.project_shared();
        let out = self
            .inspector
            .commit_title_form(p.as_deref(), sheet_id, passed);
        self.apply_title_out(sheet_id, out);
    }

    pub(crate) fn title_tick(&mut self, sheet_id: &SheetId) {
        let out = self.inspector.title_tick();
        self.apply_title_out(sheet_id, out);
    }

    pub(crate) fn title_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let p = self.snap.project();
        let pos = self.snap.timeline.position;
        let default_fps = vidcut_project::time::Rational::new(24, 1).unwrap();
        let tc = |f: i64| match p {
            Some(p) => p.timecode(f),
            None => vidcut_project::time::format_timecode(f, default_fps, 0, false),
        };
        let src_tc = |f: i64| match p {
            Some(p) => p.length_timecode(f),
            None => vidcut_project::time::format_timecode(f, default_fps, 0, false),
        };
        let (shown, out) = self
            .inspector
            .title_form(p, sheet_id, ui, &self.live, pos, &tc, &src_tc);
        self.apply_title_out(sheet_id, out);
        shown
    }

    pub(crate) fn node_inspector(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let running = self.tracks_running();
        let env = crate::panels::inspector::node_panel::NodePanelEnv {
            project: project.as_deref(),
            timeline_colors: self.timeline_colors(),
            effects_clip: self.effects_clip(),
            color_nodes: self.color.nodes(),
            color_picked: self.color.picked(),
            color_element: self.color.element(),
            page_at: self.page_at(sheet_id),
            viewed: self.viewers_now(sheet_id),
            bindings: &self.snap.bindings,
            tracks_running: &running,
        };
        let out = self.inspector.node_inspector(sheet_id, ui, &env);
        for req in out.send {
            self.send_request(req);
        }
        for (reqs, model) in out.ask {
            self.ask_request(reqs, model);
        }
        if let Some((at, fast, speed)) = out.page_ask {
            self.page_ask(at, fast, speed);
        }
        if let Some((name, side)) = out.view_on {
            self.view_on(sheet_id, &name, side);
        }
    }

    pub(crate) fn clip_image_picks_tick(&mut self) {
        for req in self.inspector.clip_image_picks_tick() {
            self.send_request(req);
        }
    }

    fn inspector_actions_env<'a>(
        &'a self,
        project: Option<&'a std::sync::Arc<Project>>,
        wanted: &'a [(ClipId, vidcut_project::model::Picture)],
    ) -> crate::panels::inspector::actions::ActionsEnv<'a> {
        crate::panels::inspector::actions::ActionsEnv {
            project,
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted,
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        }
    }

    fn apply_inspector_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::inspector::actions::ActionsOut,
    ) {
        if out.end_picture_wheel {
            self.end_picture_wheel(sheet_id);
        }
        if out.cancel_viewer_landing {
            self.viewer.cancel_landing();
        }
        for req in out.send {
            self.send_request(req);
        }
        for req in out.send_asking {
            self.send_asking_request(sheet_id, req);
        }
        for (reqs, model) in out.ask {
            self.ask_request(reqs, model);
        }
        if let Some(t) = out.seek {
            self.seek(PlayerId::Timeline, t, false);
        }
        if let Some((ids, r)) = out.set_retime {
            self.set_retime(sheet_id, &ids, r);
        }
        if out.close_dynamic_zoom {
            self.viewer.close(vidcut_commands::GuiPanel::DynamicZoom);
        }
        if let Some(tool) = out.show_tool {
            self.viewer.show_tool(tool);
        }
        if let Some(ids) = out.open_normalize {
            self.timeline.open_normalize(ids);
        }
        if let Some(ids) = out.open_compressor {
            self.open_compressor(sheet_id, ids);
        }
        if let Some(ids) = out.open_noise {
            self.open_noise(sheet_id, ids);
        }
        if let Some(ids) = out.open_reverb {
            self.open_reverb(sheet_id, ids);
        }
        if let Some((clip, idx)) = out.open_clip_plugin {
            let _ = self.open_clip_plugin(clip, idx, None);
        }
        if out.close_forms {
            self.close_forms(sheet_id);
        }
        if out.close_cue_form {
            self.close_cue_form(sheet_id);
        }
        if out.close_track_form {
            self.close_track_form();
        }
        if out.close_title_form {
            self.close_title_form(sheet_id);
        }
        if let Some(id) = out.inspect_title {
            self.inspect_title(sheet_id, id, false);
        }
        if let Some(id) = out.inspect_cue {
            self.inspect_cue(sheet_id, id, false);
        }
    }

    pub(crate) fn close_forms(&mut self, sheet_id: &SheetId) {
        self.close_title_form(sheet_id);
        self.close_cue_form(sheet_id);
        self.close_track_form();
    }

    pub(crate) fn valid_pinned_clip(&self, sheet_id: &SheetId) -> Option<ClipId> {
        let project = self.project_shared();
        let env = self.inspector_actions_env(project.as_ref(), &[]);
        self.inspector.valid_pinned_clip(sheet_id, &env)
    }

    pub(crate) fn prune_pinned(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        };
        self.inspector.prune_pinned(sheet_id, &env);
    }

    pub(crate) fn pin_inspector(&mut self, sheet_id: &SheetId, clip: Option<ClipId>) {
        let project = self.project_shared();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        };
        let out = self.inspector.pin_inspector(sheet_id, clip, &env);
        self.apply_inspector_out(sheet_id, out);
    }

    pub(crate) fn leave_inspector(&mut self, sheet_id: &SheetId) {
        self.inspector.leave_inspector();
        self.close_forms(sheet_id);
    }

    pub(crate) fn watch_inspector(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        };
        self.inspector.watch_inspector(sheet_id, &env);
    }

    pub(crate) fn inspector_wanted(
        &self,
        sheet_id: &SheetId,
    ) -> Vec<(ClipId, vidcut_project::model::Picture)> {
        let project = self.project_shared();
        let env = self.inspector_actions_env(project.as_ref(), &[]);
        self.inspector.inspector_wanted(sheet_id, &env)
    }

    pub(crate) fn settle_inspector(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        };
        self.inspector.settle_inspector(sheet_id, &env);
    }

    pub(crate) fn inspector_saw_selection(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped: self.dropped(),
            zoom_tool: self.viewer.zoom_tool(),
        };
        self.inspector.inspector_saw_selection(sheet_id, &env);
    }

    pub(crate) fn transform_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
    ) {
        let project = self.project_shared();
        let wanted = self.picture_wanted(sheet_id);
        let dropped = self.dropped();
        let zoom_tool = self.viewer.zoom_tool();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &wanted,
            dropped,
            zoom_tool,
        };
        let (chosen, acts) = self.inspector.transform_tools(sheet_id, ui, clip, &env);
        let mut out = crate::panels::inspector::actions::ActionsOut::default();
        for act in acts {
            out.end_picture_wheel = true;
            out.merge(
                self.inspector
                    .inspect_from(sheet_id, act, (&chosen, &[], &[]), true, &env),
            );
        }
        self.apply_inspector_out(sheet_id, out);
    }

    pub(crate) fn speed_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
    ) {
        let project = self.project_shared();
        let dropped = self.dropped();
        let zoom_tool = self.viewer.zoom_tool();
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &[],
            dropped,
            zoom_tool,
        };
        let (paced, acts, length_to, mut out) =
            self.inspector.speed_tools(sheet_id, ui, clip, &env);
        if let Some(to) = length_to {
            out.merge(self.inspector.put(
                crate::panels::inspector::fields::Key::Length,
                to,
                (&[], &[], &paced),
                &env,
            ));
        }
        for act in acts {
            out.merge(
                self.inspector
                    .inspect(sheet_id, act, (&[], &[], &paced), &env),
            );
        }
        self.apply_inspector_out(sheet_id, out);
    }

    pub(crate) fn tracks_running(&self) -> Vec<vidcut_commands::JobId> {
        crate::panels::inspector::Inspector::tracks_running(&self.snap.jobs)
    }

    pub(crate) fn stop_tracks(&mut self) {
        for req in crate::panels::inspector::Inspector::stop_tracks(&self.snap.jobs) {
            self.send_request(req);
        }
    }

    pub(crate) fn stop_tracks_window(&mut self, ctx: &egui::Context) {
        for req in self.inspector.stop_tracks_window(ctx, &self.snap.jobs) {
            self.send_request(req);
        }
    }

    pub(crate) fn ask_request(
        &mut self,
        asks: Vec<vidcut_commands::Request>,
        wanted: crate::bridge::Model,
    ) {
        for req in self.inspector.ask_request(asks, wanted) {
            self.send_request(req);
        }
    }

    fn apply_subtitles_out(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        out: crate::panels::text::subtitles::SubtitlesOut,
    ) {
        for req in out.send {
            self.send_request(req);
        }
        if out.open_inspector {
            self.open_inspector();
        }
        if out.close_title_form {
            self.close_title_form(sheet_id);
        }
        if out.close_forms {
            self.close_forms(sheet_id);
        }
        if out.inspector_saw_selection {
            self.inspector_saw_selection(sheet_id);
        }
        if out.reread_looks {
            self.inspector.reread_looks();
        }
        if let Some((track, cue)) = out.update_word_timings {
            self.update_word_timings(sheet_id, track, cue);
        }
        if let Some(track) = out.add_subtitle {
            self.add_subtitle(sheet_id, ctx, Some(track));
        }
        if let Some(at) = out.seek {
            self.seek(PlayerId::Timeline, at, false);
        }
        if out.retime_window {
            self.retime_window(sheet_id, ctx);
        }
        if let Some(path) = out.remember_media {
            self.desk
                .folders
                .remember(crate::controls::folders::Kind::Media, &path);
        }
        if let Some(path) = out.remember_exports {
            self.desk
                .folders
                .remember(crate::controls::folders::Kind::Exports, &path);
        }
        if let Some((name, warnings)) = out.import_warnings {
            self.export.show_import_warnings(name, warnings);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn open_cue(&mut self, sheet_id: &SheetId, id: vidcut_project::model::CueId) {
        let project = self.project_shared();
        let pinned = self.inspector.is_pinned();
        let linked = self.linked_selection();
        let layer = self.layering();
        let live = &self.live;
        let send_answered = |mut req| {
            if !linked {
                alone(&mut req);
            }
            if layer {
                layered(&mut req);
            }
            live.send_answered(Envelope::new(req))
        };
        let out = self
            .text
            .open_cue(project.as_deref(), sheet_id, id, pinned, &send_answered);
        for req in out.send {
            self.send_request(req);
        }
        if out.open_inspector {
            self.open_inspector();
        }
        if out.close_title_form {
            self.close_title_form(sheet_id);
        }
        if out.inspector_saw_selection {
            self.inspector_saw_selection(sheet_id);
        }
    }

    pub(crate) fn close_cue_form(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let linked = self.linked_selection();
        let layer = self.layering();
        let live = &self.live;
        let send_answered = |mut req| {
            if !linked {
                alone(&mut req);
            }
            if layer {
                layered(&mut req);
            }
            live.send_answered(Envelope::new(req))
        };
        self.text
            .close_cue_form(project.as_deref(), sheet_id, &send_answered);
    }

    pub(crate) fn close_track_form(&mut self) {
        let project = self.project_shared();
        if let Some(req) = self.text.close_track_form(project.as_deref()) {
            self.send_request(req);
        }
    }

    pub(crate) fn inspect_cue(
        &mut self,
        sheet_id: &SheetId,
        id: vidcut_project::model::CueId,
        focus: bool,
    ) {
        let project = self.project_shared();
        let pinned = self.inspector.is_pinned();
        let linked = self.linked_selection();
        let layer = self.layering();
        let live = &self.live;
        let send_answered = |mut req| {
            if !linked {
                alone(&mut req);
            }
            if layer {
                layered(&mut req);
            }
            live.send_answered(Envelope::new(req))
        };
        let out = self.text.inspect_cue(
            project.as_deref(),
            sheet_id,
            id,
            focus,
            pinned,
            &send_answered,
        );
        for req in out.send {
            self.send_request(req);
        }
        if out.close_title_form {
            self.close_title_form(sheet_id);
        }
        if out.inspector_saw_selection {
            self.inspector_saw_selection(sheet_id);
        }
    }

    pub(crate) fn open_track_dialog(
        &mut self,
        sheet_id: &SheetId,
        at: usize,
        t: &vidcut_project::model::SubtitleTrack,
    ) {
        if self.inspector.is_pinned() {
            return;
        }
        self.open_inspector();
        self.close_forms(sheet_id);
        self.inspector_saw_selection(sheet_id);
        self.inspector.reread_looks();
        let project = self.project_shared();
        let looks = self
            .inspector
            .looks(vidcut_settings::looks::LookKind::Subtitles)
            .to_vec();
        self.text
            .open_track_dialog(project.as_deref(), at, t, &looks);
    }

    pub(crate) fn sync_subtitles(&mut self, sheet_id: &SheetId) {
        let project = self.project_shared();
        self.text
            .sync_subtitles(project.as_deref(), sheet_id, &self.live);
    }

    pub(crate) fn subtitle_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let project_path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let project_folder = self.project_folder();
        let env = crate::panels::text::subtitles::SubtitlesEnv {
            project: project.as_ref(),
            project_path,
            project_folder,
            folders: &self.desk.folders,
            pool_bin: &self.snap.pool.bin,
            timeline_pos: self.snap.timeline.position,
            dropped: self.dropped(),
            inspector_pinned: self.inspector.is_pinned(),
            inspector_commits: self.inspector.inspector_commits(),
            pickers: self.desk.pickers.as_ref(),
        };
        let linked = self.linked_selection();
        let layer = self.layering();
        let live = &self.live;
        let send_answered = |mut req| {
            if !linked {
                alone(&mut req);
            }
            if layer {
                layered(&mut req);
            }
            live.send_answered(Envelope::new(req))
        };
        let out = self
            .text
            .subtitle_windows(sheet_id, ctx, &self.live, &env, &send_answered);
        self.apply_subtitles_out(sheet_id, ctx, out);
    }

    pub(crate) fn cue_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let project = self.project_shared();
        let project_path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let project_folder = self.project_folder();
        let env = crate::panels::text::subtitles::SubtitlesEnv {
            project: project.as_ref(),
            project_path,
            project_folder,
            folders: &self.desk.folders,
            pool_bin: &self.snap.pool.bin,
            timeline_pos: self.snap.timeline.position,
            dropped: self.dropped(),
            inspector_pinned: self.inspector.is_pinned(),
            inspector_commits: self.inspector.inspector_commits(),
            pickers: self.desk.pickers.as_ref(),
        };
        let linked = self.linked_selection();
        let layer = self.layering();
        let live = &self.live;
        let send_answered = |mut req| {
            if !linked {
                alone(&mut req);
            }
            if layer {
                layered(&mut req);
            }
            live.send_answered(Envelope::new(req))
        };
        let (shown, out) = self
            .text
            .cue_form(sheet_id, ui, &self.live, &env, &send_answered);
        self.apply_subtitles_out(sheet_id, ui.ctx(), out);
        shown
    }

    pub(crate) fn track_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let project = self.project_shared();
        let project_path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let project_folder = self.project_folder();
        let env = crate::panels::text::subtitles::SubtitlesEnv {
            project: project.as_ref(),
            project_path,
            project_folder,
            folders: &self.desk.folders,
            pool_bin: &self.snap.pool.bin,
            timeline_pos: self.snap.timeline.position,
            dropped: self.dropped(),
            inspector_pinned: self.inspector.is_pinned(),
            inspector_commits: self.inspector.inspector_commits(),
            pickers: self.desk.pickers.as_ref(),
        };
        let (shown, out) =
            self.text
                .track_form(sheet_id, ui, &self.live, self.inspector.looks_mut(), &env);
        self.apply_subtitles_out(sheet_id, ui.ctx(), out);
        shown
    }

    pub(crate) fn import_subtitle(&mut self, ctx: &egui::Context) {
        let project = self.project_shared();
        let env = crate::panels::text::subtitles::SubtitlesEnv {
            project: project.as_ref(),
            project_path: self.snap.project.as_ref().map(|s| s.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            pool_bin: &self.snap.pool.bin,
            timeline_pos: self.snap.timeline.position,
            dropped: self.dropped(),
            inspector_pinned: self.inspector.is_pinned(),
            inspector_commits: self.inspector.inspector_commits(),
            pickers: self.desk.pickers.as_ref(),
        };
        self.text.import_subtitle(ctx, &env);
    }

    pub(crate) fn export_subtitle(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        track: Option<vidcut_project::model::SubtitleTrackId>,
    ) {
        let project = self.project_shared();
        let env = crate::panels::text::subtitles::SubtitlesEnv {
            project: project.as_ref(),
            project_path: self.snap.project.as_ref().map(|s| s.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            pool_bin: &self.snap.pool.bin,
            timeline_pos: self.snap.timeline.position,
            dropped: self.dropped(),
            inspector_pinned: self.inspector.is_pinned(),
            inspector_commits: self.inspector.inspector_commits(),
            pickers: self.desk.pickers.as_ref(),
        };
        if let Some(msg) = self.text.export_subtitle(sheet_id, ctx, track, &env) {
            self.say(msg);
        }
    }

    pub(crate) fn transcription_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        const WINDOW: crate::frame::window::Separate = crate::frame::window::Separate {
            title: "Transcription",
            file: "window-transcription.json",
            size: [560.0, 620.0],
        };
        let project = self.project_shared();
        let source_position = |f: i64| self.snap.source_position(f);
        let env = crate::panels::text::transcription::TranscriptionEnv {
            project: project.as_ref(),
            viewer: self.snap.viewer,
            transcribed: &self.snap.transcribed,
            source_at: self.snap.source_at(),
            source_playing: self.snap.source.playing,
            timeline_pos: self.snap.timeline.position,
            timeline_playing: self.snap.timeline.playing,
            fillers: &self.snap.fillers,
            clipboard: self.snap.clipboard,
            page: self.desk.page,
            pool_bin: &self.snap.pool.bin,
            source_position: &source_position,
        };
        let owner = self.desk.main_window;
        let bindings = self.snap.bindings.clone();
        let mut window = std::mem::take(&mut self.desk.transcription_window);
        let mut show = |open: &mut bool, body: &mut dyn FnMut(&mut egui::Ui)| {
            crate::frame::window::separate_window(ctx, &mut window, owner, &WINDOW, open, body);
        };
        let mut closed = false;
        let mut close = || closed = true;
        let mut take_keys = |kctx: &egui::Context, picking: bool, timeline: bool| {
            take_transcription_keys(kctx, &bindings, picking, timeline)
        };
        let mut host = crate::panels::text::transcription::TranscriptionHost {
            show: &mut show,
            close: &mut close,
            take_keys: &mut take_keys,
        };
        let out = self
            .text
            .transcription_window(sheet_id, ctx, &self.live, &env, &mut host);
        drop(show);
        drop(close);
        if closed {
            window.close();
        }
        self.desk.transcription_window = window;
        for req in out.send {
            self.send_request(req);
        }
        if let Some((player, at)) = out.seek {
            self.seek(player, at, false);
        }
        if let Some(ids) = out.open_transcribe {
            self.open_transcribe(ids);
        }
        if out.open_jobs {
            self.export.open_jobs();
        }
        if out.reread_preferences {
            self.reread_preferences(ctx);
        }
        if let Some((method, sources)) = out.edit_from {
            self.edit_from(sheet_id, method, sources);
        }
    }

    fn key_env<'a>(
        &'a self,
        project: Option<&'a std::sync::Arc<Project>>,
        grade_key_cmd_why: Option<&'static str>,
    ) -> crate::panels::keyframe_editor::panel::KeyEnv<'a> {
        crate::panels::keyframe_editor::panel::KeyEnv {
            project,
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why,
        }
    }

    fn apply_key_out(
        &mut self,
        sheet_id: &SheetId,
        out: crate::panels::keyframe_editor::panel::KeyOut,
    ) {
        for req in out.send {
            self.send_request(req);
        }
        for req in out.send_drag {
            self.send_request_drag(req);
        }
        for req in out.send_asking {
            self.send_asking_request(sheet_id, req);
        }
        if let Some((t, drag)) = out.seek {
            self.seek(PlayerId::Timeline, t, drag);
        }
        if let Some(mut params) = out.retime_fit {
            self.retime_fit(&mut params);
            self.send_asking_request(
                sheet_id,
                Request::Edit(vidcut_commands::EditCommand::SpeedSet(params)),
            );
        }
        if out.forget_copied_keys {
            self.timeline.forget_copied_keys();
        }
        if let Some(open) = out.set_key_window {
            self.pages.key_window(open);
        }
        if out.unfocus_pool {
            self.pool.unfocus();
        }
        if let Some(cmd) = out.grade_key_cmd {
            self.grade_key_cmd(sheet_id, cmd);
        }
    }

    pub(crate) fn keys_in_view(&self) -> bool {
        let project = self.project_shared();
        let env = self.key_env(project.as_ref(), None);
        crate::panels::keyframe_editor::Editor::keys_in_view(&env)
    }

    pub(crate) fn keyframe_tray(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        label: f32,
        span: (f64, f64),
    ) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        let out = self
            .keys
            .keyframe_tray(sheet_id, ui, rect, label, span, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn keyframe_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        let out = self.keys.keyframe_panel(sheet_id, ui, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn keyframe_keys(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        if env.project.is_none()
            || !self.keys.focused()
            || !crate::panels::keyframe_editor::Editor::keys_in_view(&env)
        {
            return;
        }
        let bindings = &self.snap.bindings;
        let mut mine: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Some((action, repeat)) = crate::frame::shortcuts::owner(
                    bindings,
                    vidcut_settings::shortcuts::Panel::Keyframes,
                    e,
                ) else {
                    return true;
                };
                if !repeat {
                    mine.push(action);
                }
                false
            });
        });
        let out = self.keys.keyframe_actions(sheet_id, &mine, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn keyframe_actions(
        &mut self,
        sheet_id: &SheetId,
        mine: &[vidcut_settings::shortcuts::Action],
    ) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        let out = self.keys.keyframe_actions(sheet_id, mine, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn key_focus(&mut self, ctx: &egui::Context) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        self.keys.key_focus(ctx, &env);
    }

    pub(crate) fn select_editor_keys(&mut self, sheet_id: &SheetId, all: bool) -> bool {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        self.keys.select_editor_keys(sheet_id, all, &env)
    }

    pub(crate) fn nudge_keys(
        &mut self,
        sheet_id: &SheetId,
        step: crate::panels::keyframe_editor::Nudge,
    ) {
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        let out = self.keys.nudge_keys(sheet_id, step, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn key_menu_why(&self, sheet_id: &SheetId) -> Option<&'static str> {
        let project = self.project_shared();
        let env = self.key_env(project.as_ref(), None);
        self.keys.key_menu_why(sheet_id, &env)
    }

    pub(crate) fn audio_key_item(&mut self, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let env = self.key_env(project.as_ref(), None);
        if let Some(req) = crate::panels::keyframe_editor::Editor::audio_key_item(ui, &env) {
            self.send_request(req);
        }
    }

    pub(crate) fn key_cmd_why(
        &self,
        sheet_id: &SheetId,
        cmd: crate::panels::keyframe_editor::KeyCmd,
    ) -> Option<&'static str> {
        let grade = (self.desk.page == vidcut_commands::Page::Color)
            .then(|| self.grade_key_cmd_why(sheet_id, cmd))
            .flatten();
        let project = self.project_shared();
        let env = self.key_env(project.as_ref(), grade);
        self.keys.key_cmd_why(sheet_id, cmd, &env)
    }

    pub(crate) fn key_cmd(
        &mut self,
        sheet_id: &SheetId,
        cmd: crate::panels::keyframe_editor::KeyCmd,
    ) {
        let grade = (self.desk.page == vidcut_commands::Page::Color)
            .then(|| self.grade_key_cmd_why(sheet_id, cmd))
            .flatten();
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: grade,
        };
        let out = self.keys.key_cmd(sheet_id, cmd, &env);
        self.apply_key_out(sheet_id, out);
    }

    pub(crate) fn delete_all_window(&mut self, ctx: &egui::Context) {
        let reqs = self.keys.delete_all_window(ctx);
        self.send_requests(reqs, None);
    }

    pub(crate) fn key_own_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        const WINDOW: crate::frame::window::Separate = crate::frame::window::Separate {
            title: "Keyframe Editor",
            file: "window-keyframes.json",
            size: [900.0, 420.0],
        };
        let project = self.project_shared();
        let env = crate::panels::keyframe_editor::panel::KeyEnv {
            project: project.as_ref(),
            selection_order: &self.snap.selection.order,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            timeline_pos: self.snap.timeline.position,
            page: self.desk.page,
            left_tab: self.desk.left,
            edit_keyframes: self.pages.edit().keyframes,
            key_window: self.pages.edit().key_window,
            key_tray: self.pages.key_tray(),
            key_clipboard: self.snap.key_clipboard,
            owner: self.desk.main_window,
            grade_key_cmd_why: None,
        };
        let mut out = crate::panels::keyframe_editor::panel::KeyOut::default();
        if crate::panels::keyframe_editor::Editor::key_own_window_shown(&env) {
            let owner = env.owner;
            let mut window = std::mem::take(&mut self.desk.key_window);
            let mut open = true;
            crate::frame::window::separate_window(
                ctx,
                &mut window,
                owner,
                &WINDOW,
                &mut open,
                |ui| out.merge(self.keys.key_own_window_body(sheet_id, ui, &env)),
            );
            self.desk.key_window = window;
            if !open {
                out.set_key_window = Some(false);
            }
        } else {
            self.desk.key_window.close();
        }
        self.apply_key_out(sheet_id, out);
    }

    fn export_env<'a>(
        &'a self,
        project: Option<&'a vidcut_project::model::Project>,
    ) -> crate::panels::export::ExportEnv<'a> {
        crate::panels::export::ExportEnv {
            project,
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        }
    }

    fn apply_export_out(&mut self, out: crate::panels::export::ExportOut) {
        for req in out.send {
            self.send_request(req);
        }
        if let Some(ctx) = out.refresh_presets {
            self.export.refresh_presets(&ctx, &self.live);
        }
        if let Some(path) = out.remember_exports {
            self.desk
                .folders
                .remember(crate::controls::folders::Kind::Exports, &path);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
    }

    pub(crate) fn export_folder(&self) -> PathBuf {
        self.desk
            .folders
            .get(crate::controls::folders::Kind::Exports)
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub(crate) fn open_quick_export(&mut self, ctx: &egui::Context) {
        self.export.open_quick_export(ctx, &self.live);
    }

    pub(crate) fn export_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        const JOBS: crate::frame::window::Separate = crate::frame::window::Separate {
            title: "Jobs",
            file: "window-jobs.json",
            size: [460.0, 560.0],
        };
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        let mut out = self.export.export_windows(sheet_id, ctx, &self.live, &env);
        if self.export.show_jobs() {
            let mut open = true;
            let owner = env.owner;
            let mut window = std::mem::take(&mut self.desk.jobs_window);
            let mut jobs_out = crate::panels::export::ExportOut::default();
            crate::frame::window::separate_window(
                ctx,
                &mut window,
                owner,
                &JOBS,
                &mut open,
                |ui| jobs_out = self.export.jobs_body(ui, &self.live, &env),
            );
            self.desk.jobs_window = window;
            self.export.set_show_jobs(open);
            out.send.extend(jobs_out.send);
        } else {
            self.desk.jobs_window.close();
        }
        if let Some(dialog) = self.export.export_dialog_prompt(&env)
            && let Some(reply) = crate::frame::dialogs::export::show(ctx, &dialog)
        {
            let reply_out = self
                .export
                .answer_export_dialog(sheet_id, ctx, &self.live, &env, reply);
            out.send.extend(reply_out.send);
            if reply_out.say.is_some() {
                out.say = reply_out.say;
            }
            if reply_out.remember_exports.is_some() {
                out.remember_exports = reply_out.remember_exports;
            }
        }
        self.apply_export_out(out);
    }

    pub(crate) fn reveal_queue_job(
        &mut self,
        job: vidcut_project::model::RenderJobId,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        self.export.reveal_queue_job(job, &env)
    }

    pub(crate) fn watch_jobs(&mut self, now: f64) {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        self.export.watch_jobs(now, &env);
    }

    pub(crate) fn jobs_button(&mut self, ui: &mut egui::Ui) -> egui::Response {
        self.export.jobs_button(ui, &self.snap.jobs)
    }

    pub(crate) fn import_timeline(&mut self, ctx: &egui::Context, flatten: bool) {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        self.export.import_timeline(ctx, flatten, &env);
    }

    pub(crate) fn export_timeline(&mut self, ctx: &egui::Context, bundle: bool) {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        self.export.export_timeline(ctx, bundle, &env);
    }

    pub(crate) fn hold_timeline_viewer(&mut self) {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        if let Some(req) = self.export.hold_timeline_viewer(&env) {
            self.send_request(req);
        }
    }

    pub(crate) fn free_viewer(&mut self) {
        if let Some(req) = self.export.free_viewer() {
            self.send_request(req);
        }
    }

    pub(crate) fn render_mode(&self) -> vidcut_project::model::RenderRange {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        crate::panels::export::ExportUi::render_mode(&env)
    }

    pub(crate) fn export_mark(&self, is_in: bool) {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        self.send_requests(self.export.export_mark(is_in, &env), None);
    }

    pub(crate) fn mark_in_out_frame(&self, is_in: bool, value: i64) {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        self.send_requests(
            crate::panels::export::ExportUi::mark_in_out_frame(is_in, value, &env),
            None,
        );
    }

    pub(crate) fn set_marks_request(&self, marks: vidcut_commands::TimelineCommand) {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        self.send_requests(
            crate::panels::export::ExportUi::set_marks_request(&env, marks),
            None,
        );
    }

    pub(crate) fn export_clear_marks(&self, sheet_id: &SheetId) {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        if let Some(req) = crate::panels::export::ExportUi::export_clear_marks(sheet_id, &env) {
            self.send_request(req);
        }
    }

    pub(crate) fn render_range_row(&self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let env = self.export_env(project.as_deref());
        crate::panels::export::ExportUi::render_range_row(sheet_id, ui, &env);
    }

    pub(crate) fn select_queue_jobs(
        &mut self,
        jobs: Vec<vidcut_project::model::RenderJobId>,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        self.export.select_queue_jobs(jobs, &env)
    }

    pub(crate) fn set_edit_job(
        &mut self,
        job: Option<vidcut_project::model::RenderJobId>,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        let mut out = crate::panels::export::ExportOut::default();
        let res = self.export.set_edit_job(job, &env, &mut out);
        self.apply_export_out(out);
        res
    }

    pub(crate) fn export_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        use crate::controls::theme::{self, Deco};
        let ctx = ui.ctx().clone();
        let project = self.project_shared();
        let env = crate::panels::export::ExportEnv {
            project: project.as_deref(),
            project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
            project_folder: self.project_folder(),
            folders: &self.desk.folders,
            jobs: &self.snap.jobs,
            viewer: self.snap.viewer,
            timeline_pos: self.snap.timeline.position,
            pool_bin: &self.snap.pool.bin,
            owner: self.desk.main_window,
            pickers: self.desk.pickers.as_ref(),
        };
        let mut out = crate::panels::export::ExportOut::default();
        self.export
            .export_page_prepare(&ctx, &self.live, &env, &mut out);
        self.apply_export_out(out);
        let panel = theme::colors().panel;
        let rs_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::left("render-settings"),
                "render-settings",
                false,
                420.0,
            )
            .min_size(320.0)
            .frame(theme::card(panel));
        let rs_rect = rs_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| {
                    let project = self.project_shared();
                    let env = crate::panels::export::ExportEnv {
                        project: project.as_deref(),
                        project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
                        project_folder: self.project_folder(),
                        folders: &self.desk.folders,
                        jobs: &self.snap.jobs,
                        viewer: self.snap.viewer,
                        timeline_pos: self.snap.timeline.position,
                        pool_bin: &self.snap.pool.bin,
                        owner: self.desk.main_window,
                        pickers: self.desk.pickers.as_ref(),
                    };
                    let out = self
                        .export
                        .render_settings_panel(sheet_id, ui, &self.live, &env);
                    self.apply_export_out(out);
                })
            })
            .response
            .rect;
        self.pages.panel_note(ui, "render-settings", false, rs_rect);
        let frame = theme::card(panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self
            .timeline_least(sheet_id, &spacing)
            .map_or(140.0, |h| h + chrome);
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room);
        let tl_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("export-timeline"),
                "export-timeline",
                true,
                wanted.min(bottom).max(least),
            )
            .min_size(least)
            .frame(frame);
        let tl_rect = tl_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "export-timeline", true, tl_rect);
        if !self.export.clips_hidden() {
            egui::Panel::bottom("export-clips")
                .resizable(false)
                .exact_size(crate::panels::export::thumbnail_timeline::CLIPS_HEIGHT)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.thumbnail_timeline(sheet_id, ui))
                });
        }
        let rq_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::right("render-queue"),
                "render-queue",
                false,
                320.0,
            )
            .min_size(240.0)
            .frame(theme::card(panel));
        let rq_rect = rq_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| {
                    let project = self.project_shared();
                    let env = crate::panels::export::ExportEnv {
                        project: project.as_deref(),
                        project_path: self.snap.project.as_ref().map(|p| p.path.as_path()),
                        project_folder: self.project_folder(),
                        folders: &self.desk.folders,
                        jobs: &self.snap.jobs,
                        viewer: self.snap.viewer,
                        timeline_pos: self.snap.timeline.position,
                        pool_bin: &self.snap.pool.bin,
                        owner: self.desk.main_window,
                        pickers: self.desk.pickers.as_ref(),
                    };
                    let out = self
                        .export
                        .render_queue_panel(sheet_id, ui, &self.live, &env);
                    self.apply_export_out(out);
                })
            })
            .response
            .rect;
        self.pages.panel_note(ui, "render-queue", false, rq_rect);
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.viewer_panel(sheet_id, ui))
            });
        self.settle_picture_wheel(sheet_id, &ctx);
    }

    pub(crate) fn motion_prompt(&mut self, ctx: &egui::Context) {
        for req in self.inspector.motion_prompt(ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn inspect_audio_track(
        &mut self,
        sheet_id: &SheetId,
        id: Option<vidcut_project::model::TrackId>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let project = self.project_shared();
        let plugin_groups = Vec::new();
        let env = crate::panels::inspector::sections::SectionsEnv {
            actions: crate::panels::inspector::actions::ActionsEnv {
                project: project.as_ref(),
                page: self.desk.page,
                timeline_pos: self.snap.timeline.position,
                selected_clips: &self.snap.selection.clips,
                selected_cues: &self.snap.selection.cues,
                wanted: &[],
                dropped: self.dropped(),
                zoom_tool: self.viewer.zoom_tool(),
            },
            luts: &self.snap.luts,
            jobs: &self.snap.jobs,
            timeline_colors: self.timeline_colors(),
            zoom_tool: self.viewer.zoom_tool(),
            plugin_groups: &plugin_groups,
            selected_tracks: self.sound.selected_tracks(),
            picked_track: None,
            track_dialog_open: self.text.track_dialog_open(),
        };
        let out = self.inspector.inspect_audio_track(sheet_id, id, &env)?;
        self.sound.take_picked_track();
        let show = out.show_panel_inspector;
        self.apply_inspector_out(sheet_id, out);
        if show {
            self.show_panel(sheet_id, vidcut_commands::GuiPanel::Inspector, ctx);
        }
        Ok(())
    }

    pub(crate) fn inspector_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let wanted = self.picture_wanted(sheet_id);
        let picked_track = self.sound.take_picked_track();
        let timeline_colors = self.timeline_colors();
        let zoom_tool = self.viewer.zoom_tool();
        let dropped = self.dropped();
        let track_dialog_open = self.text.track_dialog_open();
        let (mut state, mut out) = {
            let env = crate::panels::inspector::sections::SectionsEnv {
                actions: crate::panels::inspector::actions::ActionsEnv {
                    project: project.as_ref(),
                    page: self.desk.page,
                    timeline_pos: self.snap.timeline.position,
                    selected_clips: &self.snap.selection.clips,
                    selected_cues: &self.snap.selection.cues,
                    wanted: &wanted,
                    dropped,
                    zoom_tool,
                },
                luts: &self.snap.luts,
                jobs: &self.snap.jobs,
                timeline_colors,
                zoom_tool,
                plugin_groups: &[],
                selected_tracks: self.sound.selected_tracks(),
                picked_track,
                track_dialog_open,
            };
            self.inspector.inspector_panel_begin(sheet_id, ui, &env)
        };
        self.apply_inspector_out(sheet_id, std::mem::take(&mut out));
        if let Some(p) = &project
            && let Some(tid) = self.inspector.audio_track_header(ui, p, sheet_id, &state)
            && let Some(track) = p.tracks(sheet_id).by_id(tid)
        {
            egui::ScrollArea::vertical()
                .id_salt("inspector-audio-track")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(
                        ui.available_width() - crate::controls::dialog::scroll_room(ui),
                    );
                    self.audio_track_inspector(ui, p, sheet_id, track);
                });
            return;
        }
        let tab =
            self.inspector
                .clip_header(ui, project.as_deref(), sheet_id, &mut state, &mut out);
        let pinned = self.inspector.is_pinned();
        let show_title = self
            .inspector
            .show_title_form_in_scroll(state.first.is_some(), tab);
        let mut reframe_asks = Vec::new();
        let mut reframe_show_tool = false;
        let mut send_extra = Vec::new();
        let mut pick_track = None;
        egui::ScrollArea::vertical()
            .id_salt(tab)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width() - crate::controls::dialog::scroll_room(ui));
                let titled = show_title && self.title_form(sheet_id, ui);
                let forms = if pinned {
                    titled
                } else {
                    titled
                        | self.cue_form(sheet_id, ui)
                        | self.track_form(sheet_id, ui)
                        | self.transition_form(sheet_id, ui)
                };
                let (Some(p), Some(first_id)) = (&project, state.first) else {
                    if project.is_some() && !forms {
                        ui.label(dim("Select a clip or audio track"));
                        if !state.audio_tracks.is_empty() {
                            ui.add_space(4.0);
                            ui.menu_button("Inspect Audio Track", |ui| {
                                for (id, label) in &state.audio_tracks {
                                    if ui.button(label).clicked() {
                                        pick_track = Some(*id);
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                    return;
                };
                let plugin_groups = match state.needs_plugin_groups(tab) {
                    true => self.sound.plugins_by_category(),
                    false => Vec::new(),
                };
                let env = crate::panels::inspector::sections::SectionsEnv {
                    actions: crate::panels::inspector::actions::ActionsEnv {
                        project: project.as_ref(),
                        page: self.desk.page,
                        timeline_pos: self.snap.timeline.position,
                        selected_clips: &self.snap.selection.clips,
                        selected_cues: &self.snap.selection.cues,
                        wanted: &wanted,
                        dropped,
                        zoom_tool,
                    },
                    luts: &self.snap.luts,
                    jobs: &self.snap.jobs,
                    timeline_colors,
                    zoom_tool,
                    plugin_groups: &plugin_groups,
                    selected_tracks: &[],
                    picked_track: None,
                    track_dialog_open,
                };
                let (inspector, viewer, sound, jobs, timeline_pos) = (
                    &mut self.inspector,
                    &mut self.viewer,
                    &mut self.sound,
                    &self.snap.jobs,
                    self.snap.timeline.position,
                );
                let mut reframe_fn = |ui: &mut egui::Ui, p: &Project, ids: &[ClipId]| {
                    let r_out = viewer.reframe_section(ui, p, sheet_id, ids, jobs, timeline_pos);
                    if r_out.show_tool {
                        reframe_show_tool = true;
                    }
                    if let Some((req, wanted)) = r_out.ask {
                        reframe_asks.push((vec![req], wanted));
                    }
                };
                let mut eq_fn = |ui: &mut egui::Ui, p: &Project, ids: &[ClipId]| {
                    if let Some(req) = sound.equalizer_section(ui, p, sheet_id, ids) {
                        send_extra.push(req);
                    }
                };
                inspector.clip_sections(
                    ui,
                    p,
                    sheet_id,
                    first_id,
                    tab,
                    &mut state,
                    &env,
                    &mut out,
                    &mut reframe_fn,
                    &mut eq_fn,
                );
            });
        if let Some(tid) = pick_track {
            self.inspector.set_audio_track(Some(tid));
        }
        out.send.extend(send_extra);
        out.ask.extend(reframe_asks);
        if reframe_show_tool {
            self.show_reframe_tool(sheet_id);
        }
        let env = crate::panels::inspector::actions::ActionsEnv {
            project: project.as_ref(),
            page: self.desk.page,
            timeline_pos: self.snap.timeline.position,
            selected_clips: &self.snap.selection.clips,
            selected_cues: &self.snap.selection.cues,
            wanted: &wanted,
            dropped,
            zoom_tool,
        };
        self.inspector
            .inspector_panel_finish(sheet_id, ui, state, &env, &mut out);
        self.apply_inspector_out(sheet_id, out);
        self.sync_picture_preview(sheet_id);
    }
}

fn edit_icon_btn(ui: &mut egui::Ui, glyph: &str, name: &str, size: f32) -> bool {
    let r = ui
        .add(egui::Button::new(egui::RichText::new(glyph).size(size)))
        .on_hover_text(name);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    r.clicked()
}

fn range_text_of(app: &Workspace, source: &vidcut_commands::SourceParams) -> String {
    use vidcut_project::time::{RangeEnd, RangeSpec};
    let (a, b) = match &source.range {
        Some(RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::At(TimeSpec::Frames(b)),
        }) => (*a, *b),
        Some(RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::Length(TimeSpec::Frames(d)),
        }) => (*a, *a + *d),
        _ => (0, 0),
    };
    let length = match app
        .project()
        .and_then(|p| Some((p, p.media(source.media?)?)))
    {
        Some((p, m)) => p.clip_timecode(m, b - a),
        None => app.src_tc(b - a),
    };
    format!("{length} long")
}

pub(crate) const BOTTOM_SHARE: f32 = 0.6;

pub(crate) use crate::controls::command::vidcut_command;

pub(crate) use crate::controls::theme::dim;

pub(crate) struct ViewState {
    folders: crate::controls::folders::Folders,
    options: crate::panels::timeline::Options,
    viewer_background: vidcut_commands::ViewerBackground,
    recent: Vec<PathBuf>,
}

pub(crate) use crate::controls::dialog::escape_cancels;

fn take_transcription_keys(
    kctx: &egui::Context,
    bindings: &vidcut_settings::shortcuts::Bindings,
    picking: bool,
    timeline: bool,
) -> Vec<crate::panels::text::transcription::Pressed> {
    use crate::panels::text::transcription::Pressed;
    use vidcut_settings::shortcuts::Panel;
    let digit = |key: egui::Key| {
        [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
        ]
        .iter()
        .position(|k| *k == key)
    };
    let mut found = Vec::new();
    kctx.input_mut(|i| {
        i.events.retain(|e| {
            let pressed = match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if picking && !modifiers.any() && digit(*key).is_some() => {
                    digit(*key).map(Pressed::Pick)
                }
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.any() => Some(Pressed::Clear),
                _ => match (
                    crate::frame::shortcuts::owner(bindings, Panel::Transcription, e),
                    crate::frame::shortcuts::owner(bindings, Panel::App, e),
                ) {
                    (Some((Action::SelectSentence, false)), _) => Some(Pressed::Sentence),
                    (_, Some((Action::Delete | Action::DeleteSelected, false))) => {
                        Some(Pressed::Delete)
                    }
                    (_, Some((Action::SelectAll, _))) => Some(Pressed::All),
                    (_, Some((Action::Copy, _))) => Some(Pressed::Copy),
                    (_, Some((Action::Cut, _))) if timeline => Some(Pressed::Cut),
                    (_, Some((Action::Paste, _))) if timeline => Some(Pressed::Paste),
                    _ => None,
                },
            };
            match pressed {
                Some(k) => {
                    if !found.contains(&k) {
                        found.push(k);
                    }
                    false
                }
                None => true,
            }
        });
    });
    found
}

#[cfg(test)]
pub(crate) use crate::panels::timeline::actions::follow_selection;

#[cfg(test)]
mod tests {
    use super::{ClipId, decoding, follow_selection, vidcut_command};
    use crate::panels::timeline::FollowKey;
    use vidcut_project::model::{NextIds, TimelineId};

    #[test]
    fn a_command_for_a_project_with_a_space_quotes_both() {
        assert_eq!(
            vidcut_command(
                Some(std::path::Path::new("my talk.vidcut")),
                "proxy.generate",
                &serde_json::json!({ "media": "m1" })
            ),
            r#"vidcut -p 'my talk.vidcut' rpc proxy.generate '{"media":"m1"}'"#
        );
    }

    #[test]
    fn the_status_bar_says_where_the_viewer_decodes() {
        assert_eq!(decoding(""), None);
        assert_eq!(decoding("no").as_deref(), Some("decoding on the CPU"));
        assert_eq!(
            decoding("nvdec").as_deref(),
            Some("decoding on the GPU (NVDEC)")
        );
        assert_eq!(
            decoding("d3d11va").as_deref(),
            Some("decoding on the GPU (Direct3D 11)")
        );
    }

    #[test]
    fn follow_selection_skips_while_trimming_and_holds_until_change() {
        let mut ids = NextIds::first();
        let tl1 = ids.alloc_timeline();
        let (c1, c2) = (ids.alloc_clip(), ids.alloc_clip());
        let key = |at, clip: Option<ClipId>| FollowKey {
            timeline: Some(tl1),
            compound_depth: 0,
            at,
            clip,
        };
        let k1 = key(10, Some(c1));
        let (held, clips) = follow_selection(None, k1.clone(), true);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key(20, Some(c2)), true);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key(20, Some(c2)), false);
        assert_eq!(clips, None);
        let (_, clips) = follow_selection(held.as_ref(), key(25, Some(c2)), false);
        assert_eq!(clips, Some(vec![c2]));
    }

    #[test]
    fn follow_selection_updates_on_timeline_switch_or_top_clip_change_at_same_frame() {
        let mut ids = NextIds::first();
        let (tl1, tl2) = (ids.alloc_timeline(), ids.alloc_timeline());
        let (c1, c2) = (ids.alloc_clip(), ids.alloc_clip());
        let key = |tl: TimelineId, at, clip: Option<ClipId>| FollowKey {
            timeline: Some(tl),
            compound_depth: 0,
            at,
            clip,
        };
        let (held, clips) = follow_selection(None, key(tl1, 10, Some(c1)), false);
        assert_eq!(clips, Some(vec![c1]));
        let (held, clips) = follow_selection(held.as_ref(), key(tl1, 10, Some(c1)), false);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key(tl1, 10, Some(c2)), false);
        assert_eq!(clips, Some(vec![c2]));
        let (_, clips) = follow_selection(held.as_ref(), key(tl2, 10, Some(c2)), false);
        assert_eq!(clips, Some(vec![c2]));
    }
}
