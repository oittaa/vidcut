use vidcut_project::model::SheetId;
mod exports;
mod models;
mod place;
mod plugins;
mod saved_state;
mod system;
mod titles;

use std::path::Path;
use vidcut_project::folder::Folder;
use vidcut_project::generators::Pattern;

use serde_json::Value;

use vidcut_base::{Error, Result};
use vidcut_commands::{
    FrameRange, GeneratorSettings, GradeAdd, IndexFilter, LayoutPreset, Request,
};
use vidcut_edit::editor;
use vidcut_edit::{multicam, ops};
use vidcut_project::lookup::index::IndexRow;
use vidcut_project::lookup::multicam::{SyncOpen, SyncRow};
use vidcut_project::lookup::transition::Shape;
use vidcut_project::masks::Size;
use vidcut_project::model::{
    Clip, ClipId, Ease, Effect, GeneratorKind, Grade, ImageSequence, Media, Played, Project, Timed,
    Title, TrackClip, TrackId,
};
use vidcut_project::transcript::{Asked, Speech};
use vidcut_settings::looks::{Look, LookKind};
use vidcut_storage::settings::layouts;

use vidcut_bridge::{Edits, Models, OtioFile};

use crate::env::AvEnv;

pub(crate) struct Answers {
    prefs: crate::system::SharedPrefs,
    caches: std::sync::Arc<crate::caches::EngineCaches>,
    live_plugins: vidcut_render::audio::LivePlugins,
    laid: std::sync::Mutex<titles::Laid>,
}

impl vidcut_bridge::Ask for Answers {}

pub fn ready() {
    ready_with(
        crate::system::SharedPrefs::default(),
        std::sync::Arc::default(),
        vidcut_render::audio::LivePlugins::default(),
    );
}

pub(crate) fn ready_with(
    prefs: crate::system::SharedPrefs,
    caches: std::sync::Arc<crate::caches::EngineCaches>,
    live_plugins: vidcut_render::audio::LivePlugins,
) {
    crate::cache_store::ready();
    let answers = Box::leak(Box::new(Answers {
        prefs,
        caches,
        live_plugins,
        laid: std::sync::Mutex::new(vidcut_base::lru::Lru::new()),
    }));
    vidcut_bridge::answer_with(answers);
}

impl Edits for Answers {
    fn preview(&self, p: &mut Project, commands: &[Request]) -> Result<()> {
        let env = AvEnv::with_prefs(self.prefs.current(), self.caches.clone());
        let settings = env.settings_for_all(commands);
        crate::env::preview_sync(p, commands, &settings, &env)
    }

    fn outcome(&self, p: &Project, command: &Request) -> Result<Project> {
        let env = AvEnv::with_prefs(self.prefs.current(), self.caches.clone());
        let settings = env.settings_for(command);
        crate::env::outcome_sync(p, command, &settings, &env)
    }

    fn label(&self, request: &Request, p: &Project, sheet_id: &SheetId) -> String {
        vidcut_edit::describe::describe(sheet_id, request, Some(p))
    }

    fn models_used(&self, p: &Project, sheet_id: &SheetId) -> Models {
        editor::models_used(p, sheet_id)
    }

    fn models_after(&self, p: &Project, sheet_id: &SheetId, command: &Request) -> Result<Models> {
        let env = AvEnv::with_prefs(self.prefs.current(), self.caches.clone());
        let settings = env.settings_for(command);
        let pg = env.load_powergrades().unwrap_or_default();
        editor::models_after(
            p,
            sheet_id,
            command,
            &settings,
            &pg,
            vidcut_system::time::now_ms(),
            None,
        )
    }

    fn mask_size(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        command: &Request,
        at: i64,
    ) -> Option<Size> {
        if command.is_mask_track() {
            let tracks = editor::mask_track_looks(
                p,
                sheet_id,
                command,
                Some(at),
                &vidcut_render::has_stored_mask,
            );
            return tracks.first().map(|l| l.size);
        }
        let looks = editor::mask_looks(
            p,
            sheet_id,
            command,
            Some(at),
            &vidcut_render::has_stored_mask,
            &vidcut_render::get_stored_mask,
        );
        looks.first().map(|l| l.size)
    }

    fn close_up_finds_face(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        command: &Request,
        at: i64,
    ) -> bool {
        !editor::close_up_looks(p, sheet_id, command, Some(at)).is_empty()
    }

    fn transcript(&self, m: &Media, stream: u32) -> Option<std::sync::Arc<Speech>> {
        let kept = AvEnv::with_prefs(self.prefs.current(), self.caches.clone())
            .transcripts(m, stream)
            .ok()?;
        let chosen = vidcut_edit::transcripts::read_from(&kept, m, stream)?;
        Some(chosen.speech)
    }

    fn transcribed(&self, m: &Media, stream: u32, asked: &Asked) -> bool {
        let Ok(kept) =
            AvEnv::with_prefs(self.prefs.current(), self.caches.clone()).transcripts(m, stream)
        else {
            return false;
        };
        vidcut_edit::transcripts::made_from(&kept, m, stream, asked).is_some()
    }

    fn otio_file(&self, path: &Path) -> Result<OtioFile> {
        let file = AvEnv::with_prefs(self.prefs.current(), self.caches.clone())
            .open_timeline(path, None, false)?;
        let name = path.file_name().unwrap_or_default().display();
        let doc: Value = serde_json::from_str(&file.text)
            .map_err(|e| Error::invalid(format!("{name} isn't an OTIO file: {e}")))?;
        Ok(OtioFile {
            fps: vidcut_interop::otio::import(&doc, None)?.fps,
            ours: vidcut_interop::otio::holds_project(&doc),
        })
    }

    fn subtitle_file(&self, path: &Path) -> Result<vidcut_project::subtitles::Read> {
        let bytes = std::fs::read(path).map_err(|e| Error::invalid(e.to_string()))?;
        let (read, ..) = vidcut_interop::subtitles::parse(&bytes, path)?;
        Ok(read)
    }

    fn read_folder(&self, dir: &Path) -> Result<Folder> {
        vidcut_media::files::read_folder(dir)
    }

    fn find_sequence(&self, path: &Path) -> Result<ImageSequence> {
        vidcut_media::files::find_sequence(path)
    }

    fn lut_stamp(&self, path: &Path) -> String {
        vidcut_media::files::lut_stamp(path)
    }

    fn compound_kind(&self, k: Played<'_>) -> String {
        vidcut_interop::otio::compound_kind(k)
    }

    fn saved_layouts(&self) -> Vec<String> {
        layouts::list()
    }

    fn layout(&self, name: &str) -> Result<LayoutPreset> {
        layouts::load(name)
    }

    fn looks(&self, kind: LookKind) -> Vec<Look> {
        ops::looks::all(
            AvEnv::with_prefs(self.prefs.current(), self.caches.clone()).looks_listing(kind),
            kind,
        )
        .looks
    }

    fn sync_rows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        bin: &str,
        at: i64,
    ) -> Result<Vec<SyncRow>> {
        multicam::sync_rows(p, sheet_id, bin, at)
    }

    fn sync_clips_files<'a>(
        &self,
        p: &'a Project,
        bin: &str,
        selected: &[vidcut_project::model::MediaId],
    ) -> Result<SyncOpen<'a>> {
        multicam::sync_clips_files(p, bin, selected)
    }

    fn copied_range(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        range: (i64, i64),
    ) -> Result<Vec<TrackClip>> {
        ops::copy_range_on(p, sheet_id, range.0, range.1, true)
    }

    fn copied_ranges(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        ranges: &[FrameRange],
        auto_select: bool,
    ) -> Result<Vec<TrackClip>> {
        ops::copy_ranges_on(p, sheet_id, ranges, auto_select)
    }

    fn index_rows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        filter: &IndexFilter,
        tracks: &[TrackId],
        present: &dyn Fn(&Media) -> bool,
    ) -> Vec<IndexRow> {
        ops::index::rows(p, sheet_id, filter, tracks, present)
    }

    fn slide_room(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
        alone: bool,
    ) -> Option<(i64, i64)> {
        ops::slide_room(p, sheet_id, clips, alone)
    }

    fn roll_reach(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        outgoing: ClipId,
        alone: bool,
    ) -> (i64, i64) {
        ops::filmstrip::roll_reach(p, sheet_id, outgoing, alone)
    }

    fn dissolve_room(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
    ) -> Option<(i64, i64)> {
        ops::dissolve_room(p, sheet_id, track, at)
    }

    fn dissolve_sides(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        shape: Shape,
    ) -> Option<(i64, i64)> {
        ops::dissolve_sides(p, sheet_id, track, at, shape)
    }

    fn sound_paired(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        from: Option<ClipId>,
        to: Option<ClipId>,
    ) -> bool {
        ops::sound_paired(p, sheet_id, from, to)
    }

    fn timecode_target(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        selected: &[ClipId],
        at: i64,
    ) -> Option<ClipId> {
        ops::linked::timecode_target(p, sheet_id, selected, at).ok()
    }

    fn section_eases(&self, c: Timed<&Clip>, at: i64) -> Option<(Ease, Vec<Ease>)> {
        ops::speed::section_eases(c, at)
    }

    fn generator_pattern(&self, kind: GeneratorKind, set: &GeneratorSettings) -> Option<Pattern> {
        let g = ops::generators::made(kind, set).ok()?;
        vidcut_plan::render::Generated::of(&g, 0)?.at(0)
    }

    fn title_checked(&self, title: &Title) -> Result<Title> {
        vidcut_project::lookup::titles::checked(title)
    }

    fn effect_checked(&self, effect: &Effect) -> Result<Effect> {
        vidcut_project::lookup::picture::effect_checked(effect)
    }

    fn grade_checked(&self, grade: &Grade) -> Result<()> {
        vidcut_project::lookup::grade::checked(grade)
    }

    fn node_added(
        &self,
        grade: &Grade,
        add: GradeAdd,
        node: Option<u32>,
        frame: [f64; 2],
    ) -> Option<u32> {
        ops::grade::added_number(grade, add, node, frame)
    }

    fn node_removed(&self, grade: &mut Grade, node: u32) -> Result<Vec<u32>> {
        ops::grade::taken_out(grade, node)
    }
}
