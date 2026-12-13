use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// A still album of the Gallery: a named set of stills.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Album {
    /// `a<N>` for a project still album or `p<N>` for a PowerGrade album,
    /// never reused.
    pub id: String,
    pub name: String,
}

/// Whether a Gallery album belongs to the project or is shared across
/// projects as a PowerGrade album.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlbumKind {
    /// A still album of the project.
    #[default]
    Still,
    /// A PowerGrade album shared across projects.
    Powergrade,
}

/// How the Albums list of the Gallery sorts albums.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlbumSort {
    /// In the order in which the albums were made.
    #[default]
    DateCreated,
    /// By name.
    Name,
}

/// The direction of a sort.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Ascending,
    Descending,
}

/// The PowerGrade albums and stills shared across projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PowerGrades {
    /// The PowerGrade albums, in the order they were made. There is one
    /// or more.
    pub albums: Vec<Album>,
    /// The PowerGrade stills, the oldest first. Left out while there are
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stills: Vec<Still>,
    pub next_album: u64,
    pub next_still: u64,
}

impl Default for PowerGrades {
    fn default() -> Self {
        Self {
            albums: vec![Album {
                id: "p1".into(),
                name: "PowerGrade 1".into(),
            }],
            stills: Vec::new(),
            next_album: 2,
            next_still: 1,
        }
    }
}

impl PowerGrades {
    pub fn album(&self, id: &str) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn still(&self, id: &str) -> Option<&Still> {
        self.stills.iter().find(|s| s.id == id)
    }

    pub fn alloc_album_id(&mut self) -> String {
        let id = format!("p{}", self.next_album);
        self.next_album += 1;
        id
    }

    pub fn alloc_still_id(&mut self) -> String {
        let id = format!("pg{}", self.next_still);
        self.next_still += 1;
        id
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerGradesDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub albums: Vec<(String, Option<Album>, Option<Album>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stills: Vec<(String, Option<Still>, Option<Still>)>,
}

impl PowerGradesDelta {
    pub fn between(before: &PowerGrades, after: &PowerGrades) -> Option<Self> {
        let mut albums = Vec::new();
        for a in &before.albums {
            match after.album(&a.id) {
                Some(b) if b == a => {}
                other => albums.push((a.id.clone(), Some(a.clone()), other.cloned())),
            }
        }
        for b in &after.albums {
            if before.album(&b.id).is_none() {
                albums.push((b.id.clone(), None, Some(b.clone())));
            }
        }
        let mut stills = Vec::new();
        for s in &before.stills {
            match after.still(&s.id) {
                Some(t) if t == s => {}
                other => stills.push((s.id.clone(), Some(s.clone()), other.cloned())),
            }
        }
        for t in &after.stills {
            if before.still(&t.id).is_none() {
                stills.push((t.id.clone(), None, Some(t.clone())));
            }
        }
        if albums.is_empty() && stills.is_empty() {
            None
        } else {
            Some(Self { albums, stills })
        }
    }

    pub fn inverted(&self) -> Self {
        fn turned<T: Clone>(
            list: &[(String, Option<T>, Option<T>)],
        ) -> Vec<(String, Option<T>, Option<T>)> {
            (list.iter())
                .map(|(id, before, after)| (id.clone(), after.clone(), before.clone()))
                .collect()
        }
        Self {
            albums: turned(&self.albums),
            stills: turned(&self.stills),
        }
    }

    pub fn apply(&self, pg: &mut PowerGrades, forward: bool) {
        let advance = |next: &mut u64, id: &str, prefix: &str| {
            if let Some(n) = id.strip_prefix(prefix).and_then(|s| s.parse::<u64>().ok()) {
                *next = (*next).max(n + 1);
            }
        };
        let albums = (self.albums.iter())
            .map(|(id, before, after)| (id, if forward { after } else { before }.as_ref()));
        for (id, target) in albums.clone() {
            if let Some(a) = target {
                advance(&mut pg.next_album, &a.id, "p");
                if let Some(cur) = pg.albums.iter_mut().find(|x| x.id == *id) {
                    *cur = a.clone();
                } else {
                    pg.albums.push(a.clone());
                }
            }
        }
        for (id, before, after) in &self.stills {
            let target = if forward { after } else { before };
            match target {
                Some(s) => {
                    advance(&mut pg.next_still, &s.id, "pg");
                    if let Some(cur) = pg.stills.iter_mut().find(|x| x.id == *id) {
                        *cur = s.clone();
                    } else {
                        pg.stills.push(s.clone());
                    }
                }
                None => pg.stills.retain(|x| x.id != *id),
            }
        }
        for (id, target) in albums {
            let holds = pg.stills.iter().any(|s| s.album == *id);
            if target.is_none() && !holds && pg.albums.len() > 1 {
                pg.albums.retain(|x| x.id != *id);
            }
        }
        let first = pg.albums.first().map(|a| a.id.clone());
        for s in &mut pg.stills {
            if let Some(first) = &first
                && !pg.albums.iter().any(|a| a.id == s.album)
            {
                s.album.clone_from(first);
            }
        }
    }
}

pub fn sorted_albums(albums: &[Album], sort: AlbumSort, order: SortOrder) -> Vec<&Album> {
    let mut list: Vec<(usize, &Album)> = albums.iter().enumerate().collect();
    if sort == AlbumSort::Name {
        list.sort_by(|(ia, a), (ib, b)| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| ia.cmp(ib))
        });
    }
    if order == SortOrder::Descending {
        list.reverse();
    }
    list.into_iter().map(|(_, a)| a).collect()
}

/// How an Image Wipe splits or blends the viewer between the clip and a
/// still.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WipeStyle {
    /// A vertical split moved left and right.
    #[default]
    Horizontal,
    /// A horizontal split moved up and down.
    Vertical,
    /// An angled split that moves and turns.
    Diagonal,
    /// A mix between the clip and the still.
    Mix,
    /// The clip over the still by the clip alpha.
    Alpha,
    /// The difference between the clip and the still.
    Difference,
    /// A crop box showing the still inside the clip.
    Box,
    /// Horizontal bands of the still and the clip.
    VenetianBlind,
    /// Alternating checks of the still and the clip.
    Checkerboard,
}

impl WipeStyle {
    pub const ALL: [Self; 9] = [
        Self::Horizontal,
        Self::Vertical,
        Self::Diagonal,
        Self::Mix,
        Self::Alpha,
        Self::Difference,
        Self::Box,
        Self::VenetianBlind,
        Self::Checkerboard,
    ];

    pub fn code(self) -> u32 {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
            Self::Diagonal => 2,
            Self::Mix => 3,
            Self::Alpha => 4,
            Self::Difference => 5,
            Self::Box => 6,
            Self::VenetianBlind => 7,
            Self::Checkerboard => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::Diagonal => "Diagonal",
            Self::Mix => "Mix",
            Self::Alpha => "Alpha",
            Self::Difference => "Difference",
            Self::Box => "Box",
            Self::VenetianBlind => "Venetian Blind",
            Self::Checkerboard => "Checkerboard",
        }
    }
}

/// The settings of a Gallery Image Wipe in the Color viewer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WipeParams {
    pub style: WipeStyle,
    /// Swap the two sides of the wipe.
    pub invert: bool,
    /// The split, mix or strip position, from 0 to 1.
    pub position: f64,
    /// The angle of a `diagonal` wipe in degrees, from -180 to 180.
    pub angle: f64,
    /// The `[x0, y0, x1, y1]` crop box of a `box` wipe, from 0 to 1.
    pub box_rect: [f64; 4],
}

impl Default for WipeParams {
    fn default() -> Self {
        Self {
            style: WipeStyle::Horizontal,
            invert: false,
            position: 0.5,
            angle: 45.0,
            box_rect: [0.25, 0.25, 0.75, 0.75],
        }
    }
}

/// What the Color viewer shows in Split Screen mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitScreenMode {
    /// Up to 16 selected clips side by side.
    #[default]
    SelectedClips,
    /// The grade versions of the active clip.
    Versions,
    /// The ungraded original and the grade versions of the active clip.
    VersionsAndOriginal,
    /// The active clip and the pictures of the selected stills.
    SelectedStillImages,
    /// The active clip with the grade of each selected still.
    SelectedStillGrades,
    /// The active clip with the grade of each still in the open album.
    SelectedAlbum,
    /// The previous, active and next clips on the track.
    NeighborClips,
    /// The clips in the color group of the active clip.
    CurrentGroup,
    /// Four views of the active clip and node highlight.
    HighlightModes,
}

impl SplitScreenMode {
    pub const ALL: [Self; 9] = [
        Self::SelectedClips,
        Self::Versions,
        Self::VersionsAndOriginal,
        Self::SelectedStillImages,
        Self::SelectedStillGrades,
        Self::SelectedAlbum,
        Self::NeighborClips,
        Self::CurrentGroup,
        Self::HighlightModes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SelectedClips => "Selected Clips",
            Self::Versions => "Versions",
            Self::VersionsAndOriginal => "Versions and Original",
            Self::SelectedStillImages => "Selected Still Images",
            Self::SelectedStillGrades => "Selected Still Grades",
            Self::SelectedAlbum => "Selected Album",
            Self::NeighborClips => "Neighbor Clips",
            Self::CurrentGroup => "Current Group",
            Self::HighlightModes => "Highlight Modes",
        }
    }
}

/// A color group of the Color page: clips that share a Pre-Clip and a
/// Post-Clip grade. The picture of each clip in the group goes through the
/// Pre-Clip grade, then each node stack layer of its clip grade, then the
/// Post-Clip grade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColorGroup {
    /// `cg<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The Pre-Clip grade. It has no keyframes. Left out at its usual
    /// value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<Grade>,
    /// The Post-Clip grade. It has no keyframes. Left out at its usual
    /// value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<Grade>,
    /// The versions of the group grades. Left out while the group has one
    /// version, `Version 1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<GroupVersions>,
}

/// The versions of the grades of a color group. Each version has a
/// Pre-Clip grade and a Post-Clip grade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupVersions {
    pub list: Vec<GroupVersion>,
    /// The number of the version in use, from 1.
    pub current: usize,
}

/// A version of the grades of a color group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupVersion {
    pub name: String,
    /// The Pre-Clip grade. Left out at its usual value. The version in use
    /// also leaves it out: its grade is the `pre` grade of the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<Grade>,
    /// The Post-Clip grade. Left out at its usual value. The version in use
    /// also leaves it out: its grade is the `post` grade of the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<Grade>,
}

impl ColorGroup {
    pub fn grades(&self) -> impl Iterator<Item = &Grade> {
        let stored = (self.versions.iter())
            .flat_map(|v| v.list.iter())
            .flat_map(|x| [x.pre.as_ref(), x.post.as_ref()]);
        [self.pre.as_ref(), self.post.as_ref()]
            .into_iter()
            .chain(stored)
            .flatten()
    }

    pub fn grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        let stored = (self.versions.iter_mut())
            .flat_map(|v| v.list.iter_mut())
            .flat_map(|x| [x.pre.as_mut(), x.post.as_mut()]);
        [self.pre.as_mut(), self.post.as_mut()]
            .into_iter()
            .chain(stored)
            .flatten()
    }

    pub fn grade(&self, side: crate::request::GroupGrade) -> Option<&Grade> {
        match side {
            crate::request::GroupGrade::Pre => self.pre.as_ref(),
            crate::request::GroupGrade::Post => self.post.as_ref(),
        }
    }

    pub fn grade_mut(&mut self, side: crate::request::GroupGrade) -> &mut Option<Grade> {
        match side {
            crate::request::GroupGrade::Pre => &mut self.pre,
            crate::request::GroupGrade::Post => &mut self.post,
        }
    }

    pub fn acts(&self) -> bool {
        self.pre.is_some() || self.post.is_some()
    }
}

/// A still of the Gallery: a picture of a frame of a timeline, and the
/// grades of the clip that the Color page graded on that frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Still {
    /// `s<N>`, never reused.
    pub id: String,
    /// The album that holds the still.
    pub album: String,
    /// The clip: the topmost clip on the frame that takes a grade.
    pub clip: String,
    /// The timeline of the clip.
    pub timeline: String,
    /// The frame of the timeline.
    pub frame: i64,
    /// The video track of the clip at the grab: the first number of the
    /// still ID.
    pub track: usize,
    /// The place of the clip on its track at the grab, from 1: the second
    /// number of the still ID. Generators, titles and adjustment clips do
    /// not count.
    pub shot: usize,
    /// The number of node stack layers of its clip grade: those of the
    /// project at the grab, or 1 for a grade of a color group.
    pub layers: usize,
    /// The frames of the clip, counted as the keyframes of its grade are.
    pub source: StillSource,
    /// The whole grade of the clip: each node stack layer, with its
    /// keyframes. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// The timeline grade, with its keyframes. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_grade: Option<Grade>,
    /// The label under the picture. A new still has none, and leaves it
    /// out.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The file name of the picture in the `stills` folder: the frame as
    /// the viewer shows it, at the size of the timeline, in 32-bit float
    /// OpenEXR.
    pub picture: String,
    /// Grabbed while the Node Editor was in Timeline mode. Its still ID
    /// ends with `.T`. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_mode: bool,
    /// Imported from disk (`gallery.import`). Its still ID shows as `1.Still`
    /// instead of `track.shot.ver`. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

/// Output image or sidecar format for `gallery.export`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StillFormat {
    /// 10-bit DPX image plus `.drx` grade sidecar.
    #[default]
    Dpx,
    /// 10-bit Cineon image plus `.drx` grade sidecar.
    Cin,
    /// 16-bit TIFF image plus `.drx` grade sidecar.
    Tiff,
    /// 8-bit JPEG image plus `.drx` grade sidecar.
    Jpeg,
    /// 8-bit PNG image plus `.drx` grade sidecar.
    Png,
    /// 8-bit binary PPM image plus `.drx` grade sidecar.
    Ppm,
    /// 24-bit BMP image plus `.drx` grade sidecar.
    Bmp,
    /// XPM image plus `.drx` grade sidecar.
    Xpm,
    /// 32-bit float OpenEXR image plus `.drx` grade sidecar.
    Exr,
    /// Grade sidecar only (`.drx`), with no image file.
    Drx,
}

impl StillFormat {
    pub const ALL: [Self; 10] = [
        Self::Dpx,
        Self::Cin,
        Self::Tiff,
        Self::Jpeg,
        Self::Png,
        Self::Ppm,
        Self::Bmp,
        Self::Xpm,
        Self::Exr,
        Self::Drx,
    ];

    pub const IMAGE_EXTENSIONS: [&'static str; 11] = [
        "dpx", "cin", "tif", "tiff", "jpg", "jpeg", "png", "ppm", "bmp", "xpm", "exr",
    ];

    pub const fn ext(self) -> &'static str {
        match self {
            Self::Dpx => "dpx",
            Self::Cin => "cin",
            Self::Tiff => "tif",
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Ppm => "ppm",
            Self::Bmp => "bmp",
            Self::Xpm => "xpm",
            Self::Exr => "exr",
            Self::Drx => "drx",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dpx => "DPX",
            Self::Cin => "Cineon",
            Self::Tiff => "TIFF",
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Ppm => "PPM",
            Self::Bmp => "BMP",
            Self::Xpm => "XPM",
            Self::Exr => "OpenEXR",
            Self::Drx => "DRX (Grade Only)",
        }
    }

    pub const fn is_image(self) -> bool {
        !matches!(self, Self::Drx)
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "dpx" => Some(Self::Dpx),
            "cin" => Some(Self::Cin),
            "tif" | "tiff" => Some(Self::Tiff),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "ppm" => Some(Self::Ppm),
            "bmp" => Some(Self::Bmp),
            "xpm" => Some(Self::Xpm),
            "exr" => Some(Self::Exr),
            "drx" => Some(Self::Drx),
            _ => None,
        }
    }

    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }
}

pub const STILL_SIDECAR_SCHEMA: &str = "vidcut.still.v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StillSidecar {
    pub schema: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub frame: i64,
    pub layers: usize,
    pub source: StillSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_grade: Option<Grade>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_mode: bool,
}

fn unshared(grade: &Option<Grade>) -> Option<Grade> {
    grade.clone().map(|mut g| {
        g.visit_nodes_mut(&mut |d| d.shared = None);
        g
    })
}

impl Default for StillSource {
    fn default() -> Self {
        Self {
            first: 0,
            last: 0,
            at: 0,
            origin: 0.0,
        }
    }
}

impl StillSidecar {
    pub fn of_still(s: &Still) -> Self {
        Self {
            schema: STILL_SIDECAR_SCHEMA.to_string(),
            label: s.label.clone(),
            frame: s.frame,
            layers: s.layers.max(1),
            source: s.source,
            grade: unshared(&s.grade),
            timeline_grade: unshared(&s.timeline_grade),
            timeline_mode: s.timeline_mode,
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if let Ok(sidecar) = serde_json::from_slice::<Self>(bytes) {
            return Ok(sidecar);
        }
        let text = String::from_utf8_lossy(bytes);
        let trimmed = text.trim_start_matches('\u{feff}').trim_start();
        if trimmed.starts_with('<') {
            let label = xml_tag_text(trimmed, "Label").unwrap_or_default();
            return Ok(Self {
                schema: String::new(),
                label,
                frame: 0,
                layers: 1,
                source: StillSource::default(),
                grade: None,
                timeline_grade: None,
                timeline_mode: false,
            });
        }
        Err("unrecognized .drx still sidecar".into())
    }
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let raw = xml[start..start + end].trim();
    Some(
        raw.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"),
    )
}

/// A memory of the Gallery: the grades and the picture of a still, in a
/// slot from A to Z.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Memory {
    /// The slot, a letter from A to Z.
    pub slot: char,
    /// The clip of the still.
    pub clip: String,
    /// The timeline of the clip.
    pub timeline: String,
    /// The frame of the timeline.
    pub frame: i64,
    /// The frames of the clip, counted as the keyframes of its grade are.
    pub source: StillSource,
    /// The number of node stack layers of its clip grade: those of the
    /// project at the grab, or 1 for a grade of a color group.
    pub layers: usize,
    /// The whole grade of the clip: each node stack layer, with its
    /// keyframes. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// The timeline grade, with its keyframes. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_grade: Option<Grade>,
    /// The file name of the picture in the `stills` folder.
    pub picture: String,
    /// Grabbed while the Node Editor was in Timeline mode. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_mode: bool,
}

/// The frames of the clip of a still, counted as the keyframes of its grade
/// are. Apply Grade places the keyframes from them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StillSource {
    /// The first frame of the clip.
    pub first: i64,
    /// The last frame of the clip.
    pub last: i64,
    /// The grabbed frame.
    pub at: i64,
    /// The source timecode of frame 0, in seconds: the start timecode of
    /// the media or of the compound clip, else 0.
    pub origin: f64,
}

/// A shared node: a corrector that has copies in clip grades and group
/// grades. A change of one copy goes to each copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SharedNode {
    /// 1 and up, never reused.
    pub number: u64,
    /// The settings of each copy: all but its links, its place and its
    /// Magic Mask.
    pub node: GradeNode,
}
