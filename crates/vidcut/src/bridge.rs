mod models;
mod place;
mod plugins;
mod system;
mod titles;

use std::path::Path;
use vidcut_project::generators::Pattern;

use serde_json::Value;

use vidcut_commands::{
    ColorCommand, FrameRange, GeneratorSettings, GradeAdd, IndexFilter, LayoutPreset, Request,
};
use vidcut_core::editor;
use vidcut_edit::{layouts, multicam, ops};
use vidcut_project::looks::{Look, LookKind};
use vidcut_project::lookup::index::IndexRow;
use vidcut_project::lookup::multicam::{SyncOpen, SyncRow};
use vidcut_project::lookup::transition::Shape;
use vidcut_project::masks::Size;
use vidcut_project::model::{
    Clip, Compound, Ease, Effect, Generator, GeneratorKind, Grade, Media, Project, Retime, Title,
    TrackClip, Upscaler,
};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Asked, Speech};
use vidcut_project::{Error, Result};

use crate::env::AvEnv;
pub use crate::live::Handle as Bridge;
pub use crate::live::draw::*;
pub use models::*;
pub use place::*;
pub use plugins::*;
pub use system::*;
pub use titles::*;

pub type Models = (Vec<Retime>, Vec<Upscaler>);

pub fn preview(p: &mut Project, commands: &[Request]) -> Result<()> {
    editor::preview(p, commands, &AvEnv::new())
}

pub fn outcome(p: &Project, command: &Request) -> Result<Project> {
    editor::outcome(p, command, &AvEnv::new())
}

pub fn label(method: &str, params: &Value, p: &Project) -> String {
    vidcut_core::describe::describe(method, params, Some(p))
}

pub fn models_used(p: &Project) -> Models {
    editor::models_used(p)
}

pub fn models_after(p: &Project, command: &Request) -> Result<Models> {
    editor::models_after(p, command, &AvEnv::new(), None)
}

pub fn mask_size(p: &Project, command: &Request, at: i64) -> Option<Size> {
    if let Request::Color(ColorCommand::GradeMaskTrack { .. }) = command {
        let tracks = editor::mask_track_looks(p, command, Some(at));
        return tracks.first().map(|l| l.size);
    }
    let looks = editor::mask_looks(p, command, Some(at));
    looks.first().map(|l| l.size)
}

pub fn close_up_finds_face(p: &Project, command: &Request, at: i64) -> bool {
    !editor::close_up_looks(p, command, Some(at)).is_empty()
}

pub fn transcript(m: &Media, stream: u32) -> Option<std::sync::Arc<Speech>> {
    let chosen = vidcut_core::transcripts::read(&AvEnv::new(), m, stream);
    chosen.ok().flatten().map(|c| c.speech)
}

pub fn transcribed(m: &Media, stream: u32, asked: &Asked) -> bool {
    let made = vidcut_core::transcripts::made(&AvEnv::new(), m, stream, asked);
    made.is_ok_and(|s| s.is_some())
}

pub struct OtioFile {
    pub fps: Rational,
    pub ours: bool,
}

pub fn otio_file(path: &Path) -> Result<OtioFile> {
    use vidcut_core::Env;
    let file = AvEnv::new().open_timeline(path, None, false)?;
    let name = path.file_name().unwrap_or_default().display();
    let doc: Value = serde_json::from_str(&file.text)
        .map_err(|e| Error::invalid(format!("{name} isn't an OTIO file: {e}")))?;
    Ok(OtioFile {
        fps: vidcut_core::otio::import(&doc, None)?.fps,
        ours: vidcut_core::otio::holds_project(&doc),
    })
}

pub fn compound_kind(p: &Project, k: &Compound) -> String {
    vidcut_core::otio::compound_kind(p, k)
}

pub fn saved_layouts() -> Vec<String> {
    layouts::list()
}

pub fn layout(name: &str) -> Result<LayoutPreset> {
    layouts::load(name)
}

pub fn looks(kind: LookKind) -> Vec<Look> {
    ops::looks::all(&AvEnv::new(), kind).looks
}

pub fn sync_rows(p: &Project, bin: &str, at: i64) -> Result<Vec<SyncRow>> {
    multicam::sync_rows(p, bin, at)
}

pub fn sync_clips_files<'a>(
    p: &'a Project,
    bin: &str,
    selected: &[String],
) -> Result<SyncOpen<'a>> {
    multicam::sync_clips_files(p, bin, selected)
}

pub fn copied_range(p: &Project, range: (i64, i64)) -> Result<Vec<TrackClip>> {
    ops::copy_range_on(p, range.0, range.1, true)
}

pub fn copied_ranges(
    p: &Project,
    ranges: &[FrameRange],
    auto_select: bool,
) -> Result<Vec<TrackClip>> {
    ops::copy_ranges_on(p, ranges, auto_select)
}

pub fn index_rows(
    p: &Project,
    filter: &IndexFilter,
    tracks: &[String],
    present: &dyn Fn(&Media) -> bool,
) -> Vec<IndexRow> {
    ops::index::rows(p, filter, tracks, present)
}

pub fn slide_room(p: &Project, clips: &[String], alone: bool) -> Option<(i64, i64)> {
    ops::slide_room(p, clips, alone)
}

pub fn roll_reach(p: &Project, outgoing: &str, alone: bool) -> (i64, i64) {
    ops::filmstrip::roll_reach(p, outgoing, alone)
}

pub fn dissolve_room(p: &Project, track: &str, at: i64) -> Option<(i64, i64)> {
    ops::dissolve_room(p, track, at)
}

pub fn dissolve_sides(p: &Project, track: &str, at: i64, shape: Shape) -> Option<(i64, i64)> {
    ops::dissolve_sides(p, track, at, shape)
}

pub fn sound_paired(p: &Project, from: Option<&str>, to: Option<&str>) -> bool {
    ops::sound_paired(p, from, to)
}

pub fn timecode_target(p: &Project, selected: &[String], at: i64) -> Option<String> {
    ops::linked::timecode_target(p, selected, at).ok()
}

pub fn section_eases(c: &Clip, at: i64) -> Option<(Ease, Vec<Ease>)> {
    ops::speed::section_eases(c, at)
}

pub fn generator_pattern(kind: GeneratorKind, set: &GeneratorSettings) -> Option<Pattern> {
    let g = generator(kind, set).ok()?;
    vidcut_plan::render::Generated::of(&g, 0)?.at(0)
}

pub fn generator(kind: GeneratorKind, settings: &GeneratorSettings) -> Result<Generator> {
    ops::generators::made(kind, settings)
}

pub fn title_checked(title: &Title) -> Result<Title> {
    ops::titles::checked(title)
}

pub fn effect_checked(effect: &Effect) -> Result<Effect> {
    ops::picture::effect_checked(effect)
}

pub fn grade_checked(grade: &Grade) -> Result<()> {
    ops::grade::checked(grade)
}

pub fn node_added(grade: &Grade, add: GradeAdd, node: Option<u32>, frame: [f64; 2]) -> Option<u32> {
    ops::grade::added_number(grade, add, node, frame)
}

pub fn node_removed(grade: &mut Grade, node: u32) -> Result<Vec<u32>> {
    ops::grade::taken_out(grade, node)
}

#[cfg(test)]
pub fn given(p: &mut Project, commands: Value) {
    let commands: Vec<Request> = serde_json::from_value(commands).unwrap();
    preview(p, &commands).unwrap();
}
