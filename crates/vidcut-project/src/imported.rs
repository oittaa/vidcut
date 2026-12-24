use std::collections::HashSet;
use std::path::PathBuf;

use serde::Serialize;

use crate::clip_effects::rounded;
use crate::lookup::NewMarker;
use crate::model::{
    Clip, Compound, Files, Kept, KeptCompound, Media, MediaId, NamedTrack, Picture, Project,
    SheetId, Strips, SubtitleTrack, TextModifier, Timed, TimelineId, Title, Tool, TrackView,
    Tracks, TransitionId, TransitionKind,
};
use crate::rich;
use crate::time::Rational;

pub const COMPOUNDS_KEPT: &str =
    "compound clips and nested timelines kept as blocks, playing their clips";

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineFile {
    pub text: String,
    pub base: PathBuf,
    pub bundle: Option<Unpacked>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Unpacked {
    pub folder: PathBuf,
    pub files: usize,
    pub bytes: u64,
    pub unpacked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedCompound {
    pub own: Option<Compound>,
    pub stack: Kept,
    pub kept: KeptCompound,
    pub stack_name: String,
    pub fps: Rational,
    pub frames: i64,
    pub sequence_id: String,
}

impl ImportedCompound {
    pub fn name<'a>(&'a self, c: &'a ImportedClip) -> &'a str {
        [
            c.label(),
            self.own.as_ref().map_or("", |k| &k.name),
            &self.stack_name,
        ]
        .into_iter()
        .find(|n| !n.trim().is_empty())
        .unwrap_or("Compound Clip")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct MediaRef {
    pub url: String,
    pub shown: String,
    pub paths: Vec<PathBuf>,
    pub file_name: String,
    pub sequence: Option<Rational>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Counted {
    InItem,
    InFile { skipped: f64 },
    ByTimecode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedClip {
    pub key: usize,
    pub track: String,
    pub layer: usize,
    pub clip: Timed,
    pub own: bool,
    pub named: bool,
    pub color: Option<String>,
    pub media: MediaRef,
    pub counted: Counted,
    pub sources: Vec<(u32, u32)>,
    pub link: Option<i64>,
    pub title_from: Option<Kept>,
    pub compound: Option<ImportedCompound>,
    pub markers: Vec<NewMarker>,
}

impl ImportedClip {
    pub fn label(&self) -> &str {
        self.clip.name.as_deref().unwrap_or_default()
    }

    pub fn is_block(&self) -> bool {
        self.clip.is_generator() || self.compound.is_some()
    }

    pub fn has_picture(&self) -> bool {
        crate::lookup::picture::has_picture(&self.clip)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedTransition {
    pub id: Option<TransitionId>,
    pub sound: bool,
    pub from: Option<usize>,
    pub to: Option<usize>,
    pub before: i64,
    pub after: i64,
    pub kind: TransitionKind,
    pub name: String,
    pub kept_otio: Option<Kept>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub name: String,
    pub fps: Rational,
    pub start_tc: i64,
    pub clips: Vec<ImportedClip>,
    pub transitions: Vec<ImportedTransition>,
    pub tracks: Vec<NamedTrack>,
    pub markers: Vec<NewMarker>,
    pub own: bool,
    pub has_audio_tracks: bool,
    pub project: Option<Project>,
    pub strips: Strips<String>,
    pub warnings: Vec<String>,
}

pub fn same_media<'a>(r: &MediaRef, among: &[&'a Media]) -> Option<&'a Media> {
    let kind = || {
        among
            .iter()
            .copied()
            .filter(|m| m.subclip.is_none() && m.sequence.is_some() == r.sequence.is_some())
    };
    if let Some(m) = kind().find(|m| r.paths.contains(&m.path)) {
        return Some(m);
    }
    let mut named = kind().filter(|m| m.path.file_name().is_some_and(|n| *n == *r.file_name));
    match (named.next(), named.next()) {
        (Some(m), None) => Some(m),
        _ => None,
    }
}

fn collect_text_fonts(text: &str, out: &mut HashSet<String>) {
    for span in rich::spans(text) {
        if let Some(face) = span
            .look
            .face
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.insert(face.to_lowercase());
        }
    }
}

fn collect_title_fonts(t: &Title, out: &mut HashSet<String>) {
    if let Some(font) = t
        .style
        .font
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.insert(font.to_lowercase());
    }
    collect_text_fonts(&t.text, out);
}

fn collect_subtitle_track_fonts(
    st: &SubtitleTrack,
    span: Option<(i64, i64)>,
    out: &mut HashSet<String>,
) {
    if let Some((a, b)) = span
        && !st.cues.iter().any(|q| q.start.max(a) < q.end().min(b))
    {
        return;
    }
    let add = |s: &Option<String>, out: &mut HashSet<String>| {
        if let Some(f) = s.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.insert(f.to_lowercase());
        }
    };
    add(&st.style.font, out);
    for q in &st.cues {
        if let Some((a, b)) = span
            && q.start.max(a) >= q.end().min(b)
        {
            continue;
        }
        if let Some(s) = &q.style {
            add(&s.font, out);
        }
        for w in &q.words {
            if let Some(s) = &w.style {
                add(&s.font, out);
            }
        }
        collect_text_fonts(&q.text, out);
    }
}

fn collect_picture_fonts(pic: &Picture, out: &mut HashSet<String>) {
    if let Some(comp) = &pic.composition {
        for n in &comp.nodes {
            if let Tool::TextPlus(t) = &n.tool {
                let mut add = |s: Option<&str>| {
                    if let Some(font) = s.map(str::trim).filter(|f| !f.is_empty()) {
                        out.insert(font.to_lowercase());
                    }
                };
                add(t.font.as_deref());
                for m in &t.modifiers {
                    if let TextModifier::CharacterLevelStyling(cls) = m {
                        for s in cls
                            .styles
                            .iter()
                            .chain(cls.style_keys.iter().flat_map(|k| k.styles.iter()))
                        {
                            add(s.font.as_deref());
                        }
                    }
                }
                collect_text_fonts(&t.text, out);
            }
        }
    }
}

fn collect_clip_fonts<'a>(
    p: &'a Project,
    c: &'a Clip,
    files: Files,
    out: &mut HashSet<String>,
    seen: &mut HashSet<TimelineId>,
) {
    if let Some(t) = c.title() {
        collect_title_fonts(t, out);
    }
    if let Some(pic) = &c.picture {
        collect_picture_fonts(pic, out);
    }
    if let Some(k) = p.clip_played(c)
        && seen.insert(k.id())
    {
        for child in clips_for(files, k.contents().tracks) {
            collect_clip_fonts(p, child.clip, files, out, seen);
        }
    }
}

pub fn clips_for(files: Files, tracks: &Tracks) -> Vec<Timed<&Clip>> {
    match files {
        Files::Held => tracks.iter().flat_map(TrackView::every_clip).collect(),
        Files::Played => tracks.iter().flat_map(TrackView::playing).collect(),
    }
}

pub fn files_of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    files: Files,
    clips: &[&'a Clip],
    span: Option<(i64, i64)>,
) -> Vec<MediaId> {
    let mut families = HashSet::new();
    let mut seen = HashSet::new();
    for c in clips {
        collect_clip_fonts(p, c, files, &mut families, &mut seen);
    }
    for st in p.subtitles(sheet_id).iter() {
        collect_subtitle_track_fonts(st, span, &mut families);
    }
    let named = |m: &&Media| {
        (m.font.as_ref()).is_some_and(|f| families.iter().any(|name| f.matches_family(name)))
    };
    let fonts = (p.media.iter().filter(|m| !m.removed))
        .filter(named)
        .map(|m| m.id);
    let nested = p.compounds_held(clips.iter().copied());
    let offline = (p.timelines.iter())
        .filter(|t| nested.contains(&t.id))
        .filter_map(|t| t.offline_ref.as_ref())
        .chain(p.offline_ref())
        .filter(|_| files == Files::Held)
        .map(|r| r.media);
    let mut listed = HashSet::new();
    (p.files_for(files, clips.iter().copied()).into_iter())
        .chain(fonts)
        .chain(offline)
        .filter(|id| listed.insert(*id))
        .collect()
}

pub fn pool_of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    clips: &[&'a Clip],
    span: Option<(i64, i64)>,
) -> HashSet<MediaId> {
    let mut pool: HashSet<MediaId> = files_of(p, sheet_id, Files::Held, clips, span)
        .into_iter()
        .collect();
    let owners: Vec<MediaId> = (p.media.iter().filter(|m| pool.contains(&m.id)))
        .filter_map(|m| m.matte.as_ref()?.of)
        .collect();
    pool.extend(owners);
    pool
}

fn down(v: f64) -> f64 {
    rounded(v).clamp(Title::DOWN.0, Title::DOWN.1)
}

fn take_keys(t: &mut Title, read: &Title) {
    let dy = t.place()[1] - read.place()[1];
    t.position_keys.clone_from(&read.position_keys);
    t.position_y = read.position_y.iter().map(|y| down(y + dy)).collect();
    t.position_handles.clone_from(&read.position_handles);
    t.zoom_keys.clone_from(&read.zoom_keys);
    t.zoom_y.clone_from(&read.zoom_y);
    t.rotation_keys.clone_from(&read.rotation_keys);
}

pub fn title_with_keys_of(mut t: Title, read: &Title) -> Title {
    take_keys(&mut t, read);
    t.keys.clone_from(&read.keys);
    if !t.moves() {
        (t.animation_in, t.animation_out) = (read.animation_in, read.animation_out);
    }
    if read.upper.is_some() {
        t.part_lines();
        t.swap_lines();
        take_keys(&mut t, &read.upper_view());
        t.swap_lines();
    }
    t
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleWriting {
    pub language: Option<String>,
    pub frame_rate: Option<f64>,
    pub positions: bool,
    pub style: crate::model::SubtitleStyle,
    pub timeline_height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleWritten {
    pub text: String,
    pub warnings: Vec<String>,
}
