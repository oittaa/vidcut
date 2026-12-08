use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_segmentation::UnicodeSegmentation;

use crate::shared::{Shared, SharedVec};
use crate::time::{Rational, TimeContext, TimeSpec, format_timecode, label_frames, rescale};

pub const STILL_LIMIT_SECS: f64 = 63_600.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "ProjectFile")]
pub struct Project {
    pub rev: u64,
    pub edited: Option<u64>,
    pub settings: Settings,
    pub media: SharedVec<Media>,
    pub tracks: SharedVec<Track>,
    pub compounds: SharedVec<Compound>,
    pub nested: SharedVec<Compound>,
    pub compound_path: Vec<OpenCompound>,
    pub marks: Marks,
    pub tape_marks: TapeMarks,
    pub markers: Vec<Marker>,
    pub subtitles: SharedVec<SubtitleTrack>,
    pub timelines: SharedVec<Timeline>,
    pub recent: Vec<String>,
    pub next_id: NextIds,
    pub bins: Vec<String>,
    pub groups: Vec<SyncGroup>,
    pub speakers: Speakers,
    pub queue: Vec<RenderJob>,
    pub stills: Vec<Still>,
    pub shared_nodes: Vec<SharedNode>,
    pub albums: Vec<Album>,
    pub color_groups: Vec<ColorGroup>,
    pub memories: Vec<Memory>,
}

/// A whole project: its media and its timelines.
#[derive(Deserialize, JsonSchema)]
pub struct ProjectFile {
    /// Increases with every change, including undo/redo. Mutations may pass
    /// `if_rev` to fail instead of clobbering a concurrent edit.
    pub rev: u64,
    /// When the project last changed (an edit, undo or redo), in
    /// milliseconds since 1970 UTC; `None` before its first change. For
    /// showing people when it was edited: scripts compare `rev`.
    #[serde(default)]
    pub edited: Option<u64>,
    pub settings: Settings,
    /// The media, in pool order.
    pub media: Vec<Media>,
    /// The timelines, in the order they were made. Left out when there are
    /// none.
    #[serde(default)]
    pub timelines: Vec<Timeline>,
    /// The ids of the timelines, the open one first, then the others from
    /// the one open most recently. Left out when there are no timelines.
    #[serde(default)]
    pub recent: Vec<String>,
    /// Compound clip definitions, in pool order. Left out when there are none.
    #[serde(default)]
    pub compounds: Vec<Compound>,
    /// Open compound clips from outermost to innermost. Left out when a
    /// top-level timeline is open.
    #[serde(default)]
    pub compound_path: Vec<OpenCompound>,
    /// Source Tape In/Out (decision D17). Empty until the tape is marked.
    /// Frames are tape frames of `order`; a span on one clip is also that
    /// clip's source marks.
    #[serde(default)]
    pub tape_marks: TapeMarks,
    pub next_id: NextIds,
    /// Bins of the Media tab, as `/`-separated paths below the top level
    /// (`Interviews`, `Interviews/Day 1`), sorted.
    #[serde(default)]
    pub bins: Vec<String>,
    /// Synced groups: pool items that line up whole files (`multicam.create`).
    /// Left out while there are none.
    #[serde(default)]
    pub groups: Vec<SyncGroup>,
    /// Who speaks: names, the files' speakers joined as one person, and
    /// words given to another (`speakers.*`).
    #[serde(default)]
    pub speakers: Speakers,
    /// The render queue of the Export page, from the top. Left out when it
    /// is empty. A change to it is not an undo step.
    #[serde(default)]
    pub queue: Vec<RenderJob>,
    /// The stills of the Gallery of the Color page, the oldest first. Left
    /// out while there are none.
    #[serde(default)]
    pub stills: Vec<Still>,
    /// The shared nodes of the clip grades, in the order they were made.
    /// Left out while there are none.
    #[serde(default)]
    pub shared_nodes: Vec<SharedNode>,
    /// The still albums of the Gallery, in the order they were made. A
    /// project has one or more.
    pub albums: Vec<Album>,
    /// The color groups of the Color page, in the order they were made.
    /// Left out while there are none.
    #[serde(default)]
    pub color_groups: Vec<ColorGroup>,
    /// The memories of the Gallery, in the order of their slots. Left out
    /// while there are none.
    #[serde(default)]
    pub memories: Vec<Memory>,
}

#[derive(Serialize)]
struct ProjectOut<'a> {
    rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    edited: Option<u64>,
    settings: &'a Settings,
    media: &'a [Media],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    timelines: Vec<TimelineOut<'a>>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    recent: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compounds: Vec<CompoundOut<'a>>,
    #[serde(skip_serializing_if = "<[OpenCompound]>::is_empty")]
    compound_path: &'a [OpenCompound],
    #[serde(skip_serializing_if = "TapeMarks::is_empty")]
    tape_marks: &'a TapeMarks,
    next_id: &'a NextIds,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    bins: &'a [String],
    #[serde(skip_serializing_if = "<[SyncGroup]>::is_empty")]
    groups: &'a [SyncGroup],
    #[serde(skip_serializing_if = "Speakers::is_empty")]
    speakers: &'a Speakers,
    #[serde(skip_serializing_if = "<[RenderJob]>::is_empty")]
    queue: &'a [RenderJob],
    #[serde(skip_serializing_if = "<[Still]>::is_empty")]
    stills: &'a [Still],
    #[serde(skip_serializing_if = "<[SharedNode]>::is_empty")]
    shared_nodes: &'a [SharedNode],
    albums: &'a [Album],
    #[serde(skip_serializing_if = "<[ColorGroup]>::is_empty")]
    color_groups: &'a [ColorGroup],
    #[serde(skip_serializing_if = "<[Memory]>::is_empty")]
    memories: &'a [Memory],
}

impl Serialize for Project {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let open = self.checked_out_timeline();
        let open_compound = self.checked_out_compound();
        ProjectOut {
            rev: self.rev,
            edited: self.edited,
            settings: &self.settings,
            media: &self.media,
            timelines: (self.timelines.iter())
                .map(|t| match Some(t.id.as_str()) == open {
                    true => TimelineOut::of(t, self.sheet()),
                    false => TimelineOut::of(t, t.sheet()),
                })
                .collect(),
            recent: &self.recent,
            compounds: (self.compounds.iter())
                .map(|k| match Some(k.id.as_str()) == open_compound {
                    true => CompoundOut::of(k, self.sheet()),
                    false => CompoundOut::of(k, k.sheet()),
                })
                .collect(),
            compound_path: &self.compound_path,
            tape_marks: &self.tape_marks,
            next_id: &self.next_id,
            bins: &self.bins,
            groups: &self.groups,
            speakers: &self.speakers,
            queue: &self.queue,
            stills: &self.stills,
            shared_nodes: &self.shared_nodes,
            albums: &self.albums,
            color_groups: &self.color_groups,
            memories: &self.memories,
        }
        .serialize(s)
    }
}

impl From<ProjectFile> for Project {
    fn from(f: ProjectFile) -> Self {
        let mut p = Self {
            rev: f.rev,
            edited: f.edited,
            settings: f.settings,
            media: f.media.into(),
            tracks: SharedVec::new(),
            compounds: f.compounds.into(),
            nested: SharedVec::new(),
            compound_path: f.compound_path,
            marks: Marks::default(),
            tape_marks: f.tape_marks,
            markers: Vec::new(),
            subtitles: SharedVec::new(),
            timelines: f.timelines.into(),
            recent: f.recent,
            next_id: f.next_id,
            bins: f.bins,
            groups: f.groups,
            speakers: f.speakers,
            queue: f.queue,
            stills: f.stills,
            shared_nodes: f.shared_nodes,
            albums: f.albums,
            color_groups: f.color_groups,
            memories: f.memories,
        };
        p.check_out();
        crate::ops::nested::synced(&mut p);
        p
    }
}

/// A timeline of the project: a pool item that the Media tab shows, and
/// that opens on the timeline.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct Timeline {
    /// `t<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The bin it is in (a path from `bins`); empty: the top level.
    #[serde(default)]
    pub bin: String,
    /// Record timecode of its frame 0, in frames: 01:00:00:00 by default.
    pub start_tc: i64,
    /// Its own settings in the place of the project's. Left out, it uses
    /// the project's.
    #[serde(default)]
    pub own: Option<TimelineSettings>,
    /// The timeline grade: a grade of the mixed picture of all its tracks,
    /// before the subtitles. Left out at its usual value.
    #[serde(default)]
    pub grade: Option<Grade>,
    /// What the Export page renders of it. Left out when it is `entire`.
    #[serde(default)]
    pub render: RenderRange,
    /// The clips that its Thumbnail timeline shows. Left out when it is
    /// `all`.
    #[serde(default)]
    pub clip_filter: ClipFilter,
    /// Its own buses, `B1` first. Left out, it has one: Bus 1, in Stereo.
    #[serde(default)]
    pub buses: Option<Vec<Bus>>,
    /// The bus that playback plays, as its id. Left out when it is `B1`.
    #[serde(default)]
    pub monitor: Option<String>,
    /// Its VCAs in the order of their numbers. A VCA is made when it gets
    /// its first member, and it stays when its members go. Left out when
    /// there are none.
    #[serde(default)]
    pub vcas: Vec<Vca>,
    /// The Automation button. On, playback and the export follow the
    /// automation points of its audio tracks. Left out when it is off.
    #[serde(default)]
    pub automation: bool,
    /// The end of the timeline before it got shorter while a nested clip
    /// held it, in its frames. Its nested clips can trim out to there. Left
    /// out when no nested clip holds it, or when it did not get shorter.
    #[serde(default)]
    pub nested_end: Option<i64>,
    /// Video tracks `V1…` first, then audio tracks `A1…`.
    pub tracks: SharedVec<Track>,
    /// Timeline In/Out marks.
    #[serde(default)]
    pub marks: Marks,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Subtitle tracks `S1…`, from the one nearest the video up.
    #[serde(default)]
    pub subtitles: SharedVec<SubtitleTrack>,
}

/// What the Export page renders of a timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderRange {
    /// The whole timeline.
    #[default]
    Entire,
    /// From the In to the Out of the timeline. Without an In, from its
    /// start. Without an Out, to its end.
    InOut,
    /// The clips that meet its clip filter. The pick sets the In at the
    /// first frame of the first of them, and the Out at the last frame of
    /// the last. Only with a clip filter.
    Filtered,
}

impl RenderRange {
    pub fn is_entire(&self) -> bool {
        *self == Self::Entire
    }
}

/// The clips that the Thumbnail timeline shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipFilter {
    /// Every clip.
    #[default]
    All,
    /// The clips that were selected in the Thumbnail timeline when the
    /// filter was picked.
    Selected {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clips: Vec<String>,
    },
    /// The clips with a grade that changes their picture, or a grade with
    /// keyframes.
    Graded,
    /// The clips with no such grade.
    Ungraded,
    /// The clips with a composition that has more nodes than its MediaIn
    /// and its MediaOut.
    Composition,
    /// The clips whose grade changed within the last `hours` hours (1, 2,
    /// 3, 6 or 24).
    Modified { hours: u32 },
    /// The clips not rendered by an Individual Clips export since their
    /// last grade change.
    Unrendered,
    /// The clips with no clip color. A clip with no color of its own shows
    /// the color of its media.
    NoClipColor,
    /// The clips with this clip color. Left out: any clip color.
    ClipColor {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips whose media has no flag.
    NoFlag,
    /// The clips whose media has a flag of this color. Left out: a flag of
    /// any color.
    Flagged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with no marker in the part of their media that they show.
    NoMarker,
    /// The clips with a marker of this color in the part of their media
    /// that they show. Left out: a marker of any color.
    Marked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips in this color group (`cg<N>`).
    Grouped { group: String },
    /// The clips with a tracked window or stabilization, excluding
    /// composition Tracker nodes.
    Tracked,
    /// The clips with a Magic Mask in their grade.
    MagicMask,
    /// The clips with effects on their picture.
    Effects,
    /// The clips whose media has a frame rate that is not the frame rate
    /// of the timeline.
    OtherRate,
    /// The clips with a changed transform or crop.
    Sizing,
    /// The clips with a changed Input Sizing, on a keyframe or not.
    InputSizing,
    /// The clips sharing this media (`m<N>`) or compound clip (`k<N>` /
    /// `t<N>`). When both are left out in `timeline.set`, uses the current
    /// clip at the playhead.
    CommonSource {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
    },
    /// The clips whose pool item lies directly in this bin path. Empty: the
    /// top-level Master bin.
    Bin {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        bin: String,
    },
    /// The clips with a Matte node in their grade.
    MatteNodes,
    /// The clips whose media has an attached clip matte.
    MattesAvailable,
}

impl ClipFilter {
    pub fn is_all(&self) -> bool {
        *self == Self::All
    }
}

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

    pub fn apply(&self, pg: &mut PowerGrades, forward: bool) {
        let advance = |next: &mut u64, id: &str, prefix: &str| {
            if let Some(n) = id.strip_prefix(prefix).and_then(|s| s.parse::<u64>().ok()) {
                *next = (*next).max(n + 1);
            }
        };
        for (id, before, after) in &self.albums {
            let target = if forward { after } else { before };
            match target {
                Some(a) => {
                    advance(&mut pg.next_album, &a.id, "p");
                    if let Some(cur) = pg.albums.iter_mut().find(|x| x.id == *id) {
                        *cur = a.clone();
                    } else {
                        pg.albums.push(a.clone());
                    }
                }
                None => {
                    if pg.albums.len() > 1 {
                        pg.albums.retain(|x| x.id != *id);
                    }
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

/// A job of the render queue: an export of a timeline that waits for a
/// render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderJob {
    /// `r<N>`.
    pub id: String,
    /// The name that `render.rename` gave it. Left out, the Export page
    /// names it by its place: Job 1 is at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The timeline that it renders.
    pub timeline: String,
    /// What it renders and how. Its `range` is in frames of the timeline,
    /// as the range was when the job was added.
    pub export: crate::request::ExportParams,
    /// What its last render gave. Left out before its first render and
    /// after `render.clear_status`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RenderStatus>,
}

/// What the last render of a job gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RenderStatus {
    /// The render wrote its files in `seconds`.
    Completed { seconds: f64 },
    /// The render was stopped.
    Cancelled,
    /// The render failed with `error`.
    Failed { error: String },
}

/// The settings that a timeline has in the place of the project's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineSettings {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    /// Record timecode counts drop-frame (decision D47): at 29.97, 59.94 and
    /// 119.88, and nothing at other rates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// The timeline color space (decision D50); left out when `auto`.
    #[serde(default, skip_serializing_if = "TimelineColors::is_auto")]
    pub timeline_colors: TimelineColors,
    /// The output color space; left out when it follows the timeline.
    #[serde(default, skip_serializing_if = "OutputColors::is_same")]
    pub output_colors: OutputColors,
    /// How the pictures of its clips go into its frame, for the clips that
    /// follow it; left out at `fit`.
    #[serde(default, skip_serializing_if = "Scaling::is_fit")]
    pub scaling: Scaling,
    /// The resize filter for scaled pictures, for the clips that follow it;
    /// left out at `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
}

impl TimelineSettings {
    pub fn of(s: &Settings) -> Self {
        Self {
            fps: s.fps,
            width: s.width,
            height: s.height,
            drop_frame: s.drop_frame,
            timeline_colors: s.timeline_colors,
            output_colors: s.output_colors,
            scaling: s.scaling,
            resize_filter: s.resize_filter,
        }
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }
}

#[derive(Serialize)]
struct TimelineOut<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    start_tc: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<TimelineSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<&'a Grade>,
    #[serde(skip_serializing_if = "RenderRange::is_entire")]
    render: RenderRange,
    #[serde(skip_serializing_if = "ClipFilter::is_all")]
    clip_filter: &'a ClipFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    buses: Option<&'a [Bus]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    monitor: Option<&'a str>,
    #[serde(skip_serializing_if = "<[Vca]>::is_empty")]
    vcas: &'a [Vca],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    automation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    nested_end: Option<i64>,
    tracks: &'a [Track],
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "<[SubtitleTrack]>::is_empty")]
    subtitles: &'a [SubtitleTrack],
}

impl<'a> TimelineOut<'a> {
    fn of(t: &'a Timeline, s: Sheet<'a>) -> Self {
        Self {
            id: &t.id,
            name: &t.name,
            bin: &t.bin,
            start_tc: t.start_tc,
            own: t.own,
            grade: t.grade.as_ref(),
            render: t.render,
            clip_filter: &t.clip_filter,
            buses: t.buses.as_deref(),
            monitor: t.monitor.as_deref(),
            vcas: &t.vcas,
            automation: t.automation,
            nested_end: t.nested_end,
            tracks: s.tracks,
            marks: s.marks,
            markers: s.markers,
            subtitles: s.subtitles,
        }
    }
}

impl Serialize for Timeline {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        TimelineOut::of(self, self.sheet()).serialize(s)
    }
}

#[derive(Clone, Copy)]
pub struct Sheet<'a> {
    pub tracks: &'a [Track],
    pub marks: &'a Marks,
    pub markers: &'a [Marker],
    pub subtitles: &'a [SubtitleTrack],
}

impl Sheet<'_> {
    pub fn end(&self) -> i64 {
        crate::ops::compound::end_of(self.tracks).max(subtitles_end(self.subtitles))
    }
}

pub(crate) fn subtitles_end(subtitles: &[SubtitleTrack]) -> i64 {
    subtitles
        .iter()
        .flat_map(|t| t.cues.iter())
        .map(Cue::end)
        .max()
        .unwrap_or(0)
}

impl Timeline {
    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &self.subtitles,
        }
    }

    pub fn has_clips(&self) -> bool {
        self.tracks.iter().any(|t| !t.clips.is_empty())
    }
}

/// Who speaks in the transcripts the project uses. A transcript numbers
/// its speakers; a speaker of a paid run over several files has one number
/// in all of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Speakers {
    /// A person's name, by person (`speakers.list`). Unnamed, a person is
    /// `Speaker N`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    /// The person a file's speaker is, by voice (`m3/0/2`: the media, its
    /// sound stream and the speaker's number), where it isn't the person its
    /// transcript gives.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, String>,
    /// Words given to another person, the last one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assigned: Vec<Assigned>,
    /// A person's color, by person (`speakers.set`), which their cues are
    /// painted with as their subtitle track's `speaker_color` says.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}

/// A file's words given to a person: those whose middle is from `start` to
/// `end`, in seconds of the file's sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Assigned {
    pub media: String,
    pub stream: u32,
    pub start: f64,
    pub end: f64,
    pub person: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Settings {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u16,
    /// Track 1 ripples on insert, delete, move and trim (Ripple On).
    pub ripple_on: bool,
    /// Position Lock of all tracks: no edit moves a clip left, right or to
    /// another track, and nothing ripples. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_lock: bool,
    /// The automation of an audio track goes with the clips under it when
    /// they move, and goes away when they are deleted (Automation Follows
    /// Edit). Left out when it is on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub automation_follows_edit: bool,
    /// Write or Trim: how a pass of automation recording writes. Left out
    /// at `write`.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::RecordMode::is_write"
    )]
    pub automation_mode: crate::automation::RecordMode,
    /// The Touch mode of automation recording. Left out at `off`.
    #[serde(default, skip_serializing_if = "crate::automation::Touch::is_off")]
    pub automation_touch: crate::automation::Touch,
    /// What a pass of automation recording writes after its stop (On
    /// Stop). Left out at `hold`.
    #[serde(default, skip_serializing_if = "crate::automation::OnStop::is_hold")]
    pub automation_on_stop: crate::automation::OnStop,
    /// The Enables: the controls that automation recording writes, in the
    /// order fader, pan, mute. Left out when it is all three.
    #[serde(
        default = "crate::automation::Param::all",
        skip_serializing_if = "crate::automation::Param::are_all"
    )]
    pub automation_enables: Vec<crate::automation::Param>,
    /// Record timecode counts drop-frame (decision D47): at 29.97, 59.94 and
    /// 119.88, and nothing at other rates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// Format not chosen yet: the first video media added sets fps and size.
    pub auto_format: bool,
    /// The preview plays a fresh proxy instead of the original picture
    /// (decision D41). Export, frames, analysis and OTIO ignore this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_proxies: bool,
    /// Filler words this project marks, per language code, each list in
    /// place of the preferences' or the built-in one (`project.set`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fillers: BTreeMap<String, Vec<String>>,
    /// The timeline color space (decision D50); left out when `auto`.
    #[serde(default, skip_serializing_if = "TimelineColors::is_auto")]
    pub timeline_colors: TimelineColors,
    /// The output color space; left out when it follows the timeline.
    #[serde(default, skip_serializing_if = "OutputColors::is_same")]
    pub output_colors: OutputColors,
    /// How the pictures of clips go into the frame of each timeline that
    /// uses the project's settings, for the clips that follow it; left out
    /// at `fit`.
    #[serde(default, skip_serializing_if = "Scaling::is_fit")]
    pub scaling: Scaling,
    /// The resize filter for scaled pictures on timelines that use the
    /// project's settings, for clips that follow it; left out at `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
    /// The Retime Process of the clips that follow the project; left out
    /// when `auto`.
    #[serde(default, skip_serializing_if = "ProjectRetime::is_auto")]
    pub retime: ProjectRetime,
    /// The upscaler for the media that follow the project;
    /// left out when `auto`.
    #[serde(default, skip_serializing_if = "ProjectUpscaler::is_auto")]
    pub upscaler: ProjectUpscaler,
    /// What the render cache makes for the viewer; left out when `off`.
    #[serde(default, skip_serializing_if = "RenderCache::is_off")]
    pub render_cache: RenderCache,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the pictures of each
    /// clip go through just after their conversion into the timeline color
    /// space, when its media has no input LUT of its own. Left out when there
    /// is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<PathBuf>,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the whole timeline goes
    /// through after its subtitles, before each output's colors. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_lut: Option<PathBuf>,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the monitored picture
    /// goes through after every other step. It is only for monitoring: no
    /// export gets it. Left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_monitor_lut: Option<PathBuf>,
    /// The LUT that the viewer of the Color page goes through after every
    /// other step. Left out while it follows `video_monitor_lut`.
    #[serde(
        default = "MonitorLut::video_monitor",
        skip_serializing_if = "MonitorLut::follows"
    )]
    pub color_viewer_lut: MonitorLut,
    /// The LUT that the scopes read the picture through. Left out while the
    /// scopes read the picture as it is.
    #[serde(default, skip_serializing_if = "MonitorLut::is_none")]
    pub scopes_lut: MonitorLut,
    /// The `start` and `end` that each new keyframe of a grade gets. Left
    /// out at 1 and 1.
    #[serde(default, skip_serializing_if = "DynamicsProfile::is_usual")]
    pub dynamics_profile: DynamicsProfile,
    /// The names of the node stack layers of each clip grade, layer 1
    /// first: 1 to 8 names. Their number is the number of layers. Left out
    /// at one layer named `L1`.
    #[serde(
        default = "Settings::one_layer",
        skip_serializing_if = "Settings::has_one_layer"
    )]
    pub node_stack_layers: Vec<String>,
    /// The Target Loudness Level in LUFS: the 0 LU of the loudness meter.
    /// Left out at -23.
    #[serde(
        default = "Settings::usual_target_loudness",
        skip_serializing_if = "Settings::has_usual_target_loudness"
    )]
    pub target_loudness: f64,
    /// The scale of the loudness meter. Left out at `ebu9`.
    #[serde(default, skip_serializing_if = "LoudnessScale::is_usual")]
    pub loudness_scale: LoudnessScale,
    /// Apply Grades Using: how Apply Grade of a still gives the keyframes
    /// of its clip grade. Left out at `none`.
    #[serde(default, skip_serializing_if = "ApplyKeys::is_none")]
    pub apply_keys: ApplyKeys,
    /// Preserve Number Of Nodes, from 0 to 10: an applied grade keeps the
    /// nodes 1 to this number of each clip. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub preserve_nodes: u8,
    /// The names that the Version Name dialog offers, ten at most. Left out
    /// while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version_names: Vec<String>,
    /// The clips that come onto a timeline use remote versions of their
    /// grades, not local versions. Left out while it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_versions: bool,
    /// Project Camera Raw settings for CinemaDNG and Blackmagic RAW. Left out
    /// at their defaults.
    #[serde(
        default,
        skip_serializing_if = "crate::camera_raw::ProjectCameraRaw::is_default"
    )]
    pub camera_raw: crate::camera_raw::ProjectCameraRaw,
}

/// How an applied grade of a still gives its keyframes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApplyKeys {
    /// No Keyframes: each node takes the values of its last keyframe at or
    /// before the grabbed frame, with no keyframes.
    #[default]
    None,
    /// Keyframes Aligning Source Timecode: each keyframe keeps its source
    /// timecode, when the two clips have source timecode in common. Else
    /// as `start_frames`.
    SourceTimecode,
    /// Keyframes Aligning Start Frames: each keyframe keeps its distance
    /// from the first frame of the clip.
    StartFrames,
    /// Align Keyframes to Current Frame: each keyframe keeps its distance
    /// from the grabbed frame, which goes on `at`. Not a setting.
    CurrentFrame,
}

impl ApplyKeys {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: Rational::new(30, 1).expect("valid"),
            width: 1920,
            height: 1080,
            sample_rate: 48_000,
            channels: 2,
            ripple_on: true,
            position_lock: false,
            automation_follows_edit: true,
            automation_mode: crate::automation::RecordMode::Write,
            automation_touch: crate::automation::Touch::Off,
            automation_on_stop: crate::automation::OnStop::Hold,
            automation_enables: crate::automation::Param::all(),
            drop_frame: false,
            auto_format: true,
            use_proxies: false,
            fillers: BTreeMap::new(),
            timeline_colors: TimelineColors::Auto,
            output_colors: OutputColors::SameAsTimeline,
            scaling: Scaling::Fit,
            resize_filter: ResizeFilter::Sharper,
            retime: ProjectRetime::Auto,
            upscaler: ProjectUpscaler::Auto,
            render_cache: RenderCache::Off,
            input_lut: None,
            output_lut: None,
            video_monitor_lut: None,
            color_viewer_lut: MonitorLut::VideoMonitor,
            scopes_lut: MonitorLut::None,
            dynamics_profile: DynamicsProfile::default(),
            node_stack_layers: Self::one_layer(),
            target_loudness: crate::loudness::TARGET,
            loudness_scale: LoudnessScale::Ebu9,
            apply_keys: ApplyKeys::None,
            preserve_nodes: 0,
            version_names: Vec::new(),
            remote_versions: false,
            camera_raw: crate::camera_raw::ProjectCameraRaw::default(),
        }
    }
}

/// The scale of the loudness meter, around the Target Loudness Level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoudnessScale {
    /// EBU +9: from 18 LU under the target to 9 LU over it.
    #[default]
    Ebu9,
    /// EBU +18: from 36 LU under the target to 18 LU over it.
    Ebu18,
}

impl LoudnessScale {
    pub fn is_usual(&self) -> bool {
        *self == Self::Ebu9
    }

    pub fn span(self) -> (f64, f64) {
        match self {
            Self::Ebu9 => (-18.0, 9.0),
            Self::Ebu18 => (-36.0, 18.0),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ebu9 => "EBU +9",
            Self::Ebu18 => "EBU +18",
        }
    }
}

/// A LUT for monitoring: of the viewer of the Color page, or of the scopes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MonitorLut {
    /// The Video Monitor LUT of the project.
    VideoMonitor,
    /// No LUT.
    #[default]
    None,
    /// This `.cube`, `.vlt`, `.clf` or `.xml` file.
    File(PathBuf),
}

impl MonitorLut {
    fn video_monitor() -> Self {
        Self::VideoMonitor
    }

    pub fn follows(&self) -> bool {
        matches!(self, Self::VideoMonitor)
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub fn file<'a>(&'a self, video_monitor: Option<&'a Path>) -> Option<&'a Path> {
        match self {
            Self::VideoMonitor => video_monitor,
            Self::None => None,
            Self::File(path) => Some(path),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Format {
    pub fps: Option<String>,
    pub size: Option<(u32, u32)>,
    pub drop_frame: Option<bool>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
}

impl Format {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn settings(&self) -> crate::error::Result<Settings> {
        let mut s = Settings::with_format(self.fps.as_deref(), self.size)?;
        if let Some(d) = self.drop_frame {
            s.set_drop_frame(d)?;
        }
        if let Some(r) = self.sample_rate {
            s.sample_rate = r;
        }
        if let Some(c) = self.channels {
            s.channels = c;
        }
        Ok(s)
    }
}

impl Settings {
    pub fn usual_target_loudness() -> f64 {
        crate::loudness::TARGET
    }

    pub fn has_usual_target_loudness(target: &f64) -> bool {
        *target == crate::loudness::TARGET
    }

    pub fn one_layer() -> Vec<String> {
        vec![Self::layer_name(1)]
    }

    pub fn layer_name(n: usize) -> String {
        format!("L{n}")
    }

    fn has_one_layer(names: &[String]) -> bool {
        names == Self::one_layer()
    }

    pub const MOST_CHANNELS: u16 = 24;

    pub fn viewer_lut_file(&self) -> Option<&Path> {
        self.color_viewer_lut
            .file(self.video_monitor_lut.as_deref())
    }

    pub fn scopes_lut_file(&self) -> Option<&Path> {
        self.scopes_lut.file(self.video_monitor_lut.as_deref())
    }

    pub fn with_format(fps: Option<&str>, size: Option<(u32, u32)>) -> crate::error::Result<Self> {
        let mut s = Self::default();
        if let Some(f) = fps {
            s.set_fps(
                f.parse().map_err(|e: crate::time::TimeError| {
                    crate::error::Error::usage(e.to_string())
                })?,
            );
            s.auto_format = false;
        }
        if let Some((w, h)) = size {
            (s.width, s.height) = timeline_size(w, h);
            s.auto_format = false;
        }
        Ok(s)
    }

    pub fn set_drop_frame(&mut self, on: bool) -> crate::error::Result<()> {
        if on && !self.fps.has_drop_frame() {
            return Err(crate::error::Error::invalid(format!(
                "drop-frame timecode is for 29.97, 59.94 and 119.88 fps, not {}",
                self.fps.decimal()
            )));
        }
        self.drop_frame = on;
        Ok(())
    }

    pub fn set_fps(&mut self, fps: Rational) {
        self.fps = fps;
        self.drop_frame &= fps.has_drop_frame();
    }

    pub fn start_context(&self) -> TimeContext {
        TimeContext {
            fps: self.fps,
            start_tc: 0,
            drop_frame: self.counts_drop_frame(),
            end: 0,
            mark_in: None,
            mark_out: None,
            playhead: None,
        }
    }

    pub fn start_frames(&self, tc: &TimeSpec) -> crate::error::Result<i64> {
        let frames = self.start_context().resolve(tc)?;
        if frames < 0 {
            return Err(crate::error::Error::invalid(
                "a start timecode is 00:00:00:00 or later",
            ));
        }
        Ok(frames)
    }

    pub fn first_hour(&self) -> i64 {
        self.start_frames(&TimeSpec::parse("01:00:00:00").expect("a timecode"))
            .expect("one hour")
    }

    pub fn relabel(&self, start_tc: i64, was: &Settings) -> i64 {
        let label = format_timecode(0, was.fps, start_tc, was.counts_drop_frame());
        TimeSpec::parse(&label.replace(';', ":"))
            .ok()
            .and_then(|t| self.start_context().resolve(&t).ok())
            .unwrap_or_else(|| self.fps.secs_to_frames(was.fps.frames_to_secs(start_tc)))
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }

    pub fn length_timecode(&self, frames: i64) -> String {
        format_timecode(frames, self.fps, 0, self.counts_drop_frame())
    }
}

pub const TIMELINE_SIDE: (u32, u32) = (256, 32768);

pub fn timeline_size(width: u32, height: u32) -> (u32, u32) {
    let (least, most) = TIMELINE_SIDE;
    if width < least || height < least {
        (least, least)
    } else if width > most || height > most {
        (most, most)
    } else {
        (width, height)
    }
}

pub const PROXY_LONGEST: u32 = 960;

pub fn proxy_size(width: u32, height: u32, longest: u32) -> (u32, u32) {
    let longest = longest.max(2) & !1;
    let (w, h) = (width.max(2) & !1, height.max(2) & !1);
    if w.max(h) <= longest {
        return (w, h);
    }
    let scale = f64::from(longest) / f64::from(w.max(h));
    let even = |v: f64| (v.round() as u32).max(2) & !1;
    (even(f64::from(w) * scale), even(f64::from(h) * scale))
}

/// A pool item that holds cameras of one moment: rows of files, lined up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SyncGroup {
    /// `g<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// The timecode of its first frame, as a frame count from 00:00:00:00.
    pub start: i64,
    /// Its rows, in camera order. A file can be in more than one group. The
    /// newest group that holds it counts.
    pub rows: Vec<GroupRow>,
    /// The files that the row rule or a drag took off its rows. They are not
    /// in the group, and the Sync Clips icon does not count them as new files.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<String>,
}

impl SyncGroup {
    pub fn clips(&self) -> impl Iterator<Item = &GroupClip> {
        self.rows.iter().flat_map(|r| &r.clips)
    }

    pub fn at_of(&self, media: &str) -> Option<i64> {
        self.clips()
            .find(|c| c.media == media)
            .map(GroupClip::start)
    }
}

/// A row of a synced group. The row keeps its files when a camera name
/// changes later, until Auto Sync reads the names again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupRow {
    /// The camera name of its files. Left out for a file with no camera name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// The sync lock: a drag or a nudge in the Sync Clips window does not
    /// move a file of this row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Its files, in time order. They do not overlap.
    pub clips: Vec<GroupClip>,
}

/// The visible part of a file on a row of a synced group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupClip {
    pub media: String,
    /// The frame of the group at which the first visible frame lies.
    pub at: i64,
    /// The frames of far gaps that the group closes before this part. `at`
    /// plus `hidden` is the part's place in real time. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub hidden: i64,
    /// The frames that the file loses at its start. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub head: i64,
    /// The frames that the file loses at its end. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub tail: i64,
}

impl GroupClip {
    pub fn start(&self) -> i64 {
        self.at - self.head
    }
}

/// A media file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Media {
    /// `m<N>`, never reused.
    pub id: String,
    /// Absolute. The project file stores it relative to the project's
    /// folder when the file is in or under it.
    pub path: PathBuf,
    pub name: String,
    /// File size and modification time (Unix ns) when probed; for an image
    /// sequence, the total size of its pictures and the newest of their
    /// times. Used for cache keys and to notice changed or missing files.
    pub size: u64,
    pub mtime_ns: i64,
    pub info: MediaInfo,
    /// Source In/Out (spec §4.4; decision D6: remembered per clip). Edits
    /// without an explicit source range use them. The source frames of a
    /// pool item are the frames of its video at the video's frame rate. A
    /// still or a sound file counts frames of the project.
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// For a numbered image sequence, its files; `path` is the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<ImageSequence>,
    /// How long a still lasts, in seconds: the still duration of the
    /// preferences when it came into the pool (decision D38). Left out for
    /// other files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_secs: Option<f64>,
    /// A smaller copy the preview can play. Absent until one is generated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Its Clip Color (spec §3), which its clips show unless they have
    /// their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its flags (`media.flags.add`): marker colors, each one time at most,
    /// in the order of the marker colors. Each of its clips shows them.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// The name of the camera that recorded it: text, such as a letter or a
    /// number. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Date Created, as `YYYY-MM-DD`. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// Its scene: text, such as a number. Left out until `media.set` gives
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Its shot: text, such as a letter or a number. Left out until
    /// `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    /// Its take: text, such as a number. Left out until `media.set` gives
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<String>,
    /// A note on the clip. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// SHA-256 of the file when it was added or relinked
    /// ([`fingerprint`](crate::fingerprint)): of the whole file up to
    /// 10 MiB (its `sha256sum`), else of 1 MiB from its start, middle and
    /// end; for an image sequence, of its first, middle and last pictures'.
    /// Relinking checks the files it finds against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// How its pictures' colors are read: as the file's tags say, or as this
    /// says in their place, for a file whose tags are wrong.
    #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
    pub color_space: ColorSpace,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that its pictures go through
    /// just after their conversion into the timeline color space. Each of its
    /// clips on the timeline gets it in place of the project's input LUT. Left
    /// out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<PathBuf>,
    /// How the alpha channel of its pictures is read. Left out while it is
    /// `straight`.
    #[serde(default, skip_serializing_if = "AlphaMode::is_straight")]
    pub alpha_mode: AlphaMode,
    /// Upscale: its pictures are enlarged with an AI upscaler or the
    /// classic one, as much as they need, before they are fitted. Absent
    /// while it is off.
    #[serde(default, skip_serializing_if = "MediaUpscale::is_off")]
    pub upscale: MediaUpscale,
    /// Source frames left out of every edit of this media (`media.leave_out`,
    /// Delete in the Transcription window), each `[start, end)`, in order and
    /// apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<(i64, i64)>,
    /// The words this project takes from the transcripts of each sound
    /// stream: which transcript, and the words changed in it
    /// (`media.transcripts.main`, `media.words.set`). Left out while the
    /// newest transcript is taken as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<ChosenWords>,
    /// A subtitle file (SRT, SRTX, WebVTT, TTML): what was read from it when it
    /// was added or relinked. It has no pictures or sound; its cues are read
    /// again when it is placed on a subtitle track (`subtitles.import` with
    /// `media`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleFile>,
    /// For a subclip (`media.subclip`), the part of the file it is. Its
    /// source frames count from the start of that part. Left out for a
    /// whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subclip: Option<Subclip>,
    /// The markers on this source clip, at its source frames (`markers.add`
    /// with `media`), in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// It is not in the pool: `media.remove` took it out while clips or
    /// compound clips still use it. Those clips are offline. Adding its file
    /// again puts it back. Left out while it is in the pool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// It is a matte: a clip matte of one pool item, or a timeline matte.
    /// Left out for other media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    /// The remote versions of the grades of its clips, the default version
    /// first. The clips that use the same remote version share its grade,
    /// in every timeline. Left out while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_versions: Vec<GradeVersion>,
}

/// What a matte belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Matte {
    /// The pool item that it is a clip matte of. The pool shows it under
    /// that item. Left out for a timeline matte, which the pool shows as an
    /// item of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
}

/// The part of a file that a subclip is, in frames from the file's first
/// frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Subclip {
    /// The first frame of the part.
    pub start: i64,
    /// The frame after the last frame of the part.
    pub end: i64,
    /// The frame rate that `start` and `end` count: the rate of the video,
    /// or for a still or a sound file the project's rate when the part was
    /// set.
    pub rate: Rational,
}

impl Subclip {
    pub fn same_part(self, other: Self) -> bool {
        let at = |f: i64, r: Rational, o: Rational| {
            i128::from(f) * i128::from(r.den()) * i128::from(o.num())
        };
        at(self.start, self.rate, other.rate) == at(other.start, other.rate, self.rate)
            && at(self.end, self.rate, other.rate) == at(other.end, other.rate, self.rate)
    }

    pub fn at(self, rate: Rational) -> (i64, i64) {
        (
            crate::time::rescale(self.start, self.rate, rate),
            crate::time::rescale(self.end, self.rate, rate),
        )
    }
}

/// The words a project takes from the transcripts of one sound stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChosenWords {
    pub stream: u32,
    /// The kept transcript that the words come from (a key from
    /// `media.transcripts.list`). Left out to take the newest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// Stretches whose words come from somewhere else than the main
    /// transcript, in order and apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<WordsChange>,
}

/// Words that take the place of the main transcript's words from `start` to
/// `end`: each word whose middle is in that time goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WordsChange {
    /// Seconds of the file's sound.
    pub start: f64,
    pub end: f64,
    /// The words put in their place, in seconds of the file's sound.
    pub words: Vec<ChangedWord>,
    /// The kept transcript the words were taken from. Left out for words
    /// that were typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// One word of a [`WordsChange`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// It follows the word before it without a space.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
}

/// The format of a subtitle file vidcut reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleFileFormat {
    /// SubRip (`.srt`).
    Srt,
    /// Extended SubRip with a speaker line before each cue's text (`.srtx`).
    Srtx,
    /// WebVTT (`.vtt`, `.webvtt`).
    Vtt,
    /// TTML (`.ttml`, `.dfxp`, `.xml`, IMSC1 too).
    Ttml,
}

/// A subtitle file in the Media tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleFile {
    pub format: SubtitleFileFormat,
    /// The text encoding it was read in, such as UTF-8 or Windows-1252.
    pub encoding: String,
    /// How many cues it holds.
    pub cues: usize,
    /// The language it names, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Its first cue's text, without styling.
    pub first: String,
    /// What reading it found wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub fn uncovered(a: i64, b: i64, spans: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let mut out = Vec::new();
    let mut at = a;
    for (s, e) in spans {
        if e <= at || s >= b {
            continue;
        }
        if s > at {
            out.push((at, s));
        }
        at = e;
        if at >= b {
            break;
        }
    }
    if at < b {
        out.push((at, b));
    }
    out
}

/// Upscale of a media item: on or off, and its upscaler.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct MediaUpscale {
    pub on: bool,
    pub sharpness: Sharpness,
    pub upscaler: MediaUpscaler,
}

impl MediaUpscale {
    pub fn is_off(&self) -> bool {
        !self.on
    }
}

/// How Upscale enlarges a picture, with the upscaler that runs on this
/// computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Upscale {
    pub on: bool,
    pub sharpness: Sharpness,
    pub upscaler: Upscaler,
}

impl Upscale {
    pub fn is_off(&self) -> bool {
        !self.on
    }

    pub fn ai(&self) -> bool {
        self.on && self.upscaler != Upscaler::Classic
    }
}

/// The upscaler.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Upscaler {
    /// The super-resolution scaler of macOS 26 and later, for pictures up
    /// to 1920x1080. It enlarges by a factor that macOS offers, and the
    /// result is fitted. It reads the frames of a clip in order from its
    /// first frame. macOS downloads its models only with `download`. The
    /// upscaler of Auto on macOS, where the app calls it AI.
    #[cfg_attr(target_os = "macos", default)]
    Macos,
    /// A diffusion network (FlashVSR+ Turbo) on the GPU, for SDR pictures:
    /// slow, with more detail. It reads the frames of a clip in order from
    /// its first frame. Its weights (7.0 GB) download at their first use. The
    /// viewer and an export refuse a picture that it cannot take, where the
    /// picture needs enlarging. Off on macOS.
    AiSlow,
    /// A neural network (NanoVSR 5.4M) on the GPU, for SDR and HDR pictures.
    /// It reads 15 frames at a time. Its weights (25 MB) download at their
    /// first use. The upscaler of Auto elsewhere. Off on macOS.
    #[cfg_attr(not(target_os = "macos"), default)]
    AiFast,
    /// The classic upscalers, on the GPU.
    Classic,
}

/// The upscaler of a media item's Upscale: the project's, or one of
/// its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaUpscaler {
    /// The upscaler of the project settings.
    #[default]
    Project,
    /// The super-resolution scaler of macOS: on macOS only.
    Macos,
    /// FlashVSR+ Turbo on the GPU: off on macOS.
    AiSlow,
    /// NanoVSR 5.4M on the GPU: off on macOS.
    AiFast,
    /// The classic upscalers.
    Classic,
}

impl MediaUpscaler {
    pub fn upscaler(self) -> Option<Upscaler> {
        match self {
            Self::Project => None,
            Self::Macos => Some(Upscaler::Macos),
            Self::AiSlow => Some(Upscaler::AiSlow),
            Self::AiFast => Some(Upscaler::AiFast),
            Self::Classic => Some(Upscaler::Classic),
        }
    }
}

/// What the render cache makes: the frames on disk that the viewer plays
/// in place of the frames that are slow to make. Exports do not use it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderCache {
    /// No render cache.
    #[default]
    Off,
    /// The parts that are slow to make: the clips set to `on`, the effects
    /// with `render_cache`, slow media, speed changes, Retime Processes, AI
    /// Upscale, transitions, opacity and composite modes.
    Smart,
    /// The clips set to `on`, the effects with `render_cache`, and the
    /// kinds that the preferences turn on. A track with `render_cache` off
    /// gives none of its speed changes, Retime Processes, transitions,
    /// opacity and composite modes.
    User,
}

impl RenderCache {
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Smart => "Smart",
            Self::User => "User",
        }
    }
}

/// How a clip's sound keeps its pitch at a speed change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ElasticWave {
    /// Elastic Wave is off. The sound does not play the speed keyframes:
    /// it plays at 100%. A speed with no keyframes keeps its pitch.
    #[default]
    Off,
    /// For speech and singing. The pitch stays.
    Voice,
    /// For music and effects. The pitch stays.
    GeneralPurpose,
    /// The pitch goes up and down with the speed.
    Varispeed,
}

impl ElasticWave {
    pub const ALL: [Self; 4] = [
        Self::Off,
        Self::Voice,
        Self::GeneralPurpose,
        Self::Varispeed,
    ];

    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Voice => "Voice",
            Self::GeneralPurpose => "General Purpose",
            Self::Varispeed => "Varispeed",
        }
    }
}

/// A clip's Render Cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipCache {
    /// As the mode of the project gives.
    #[default]
    Auto,
    /// Rendered in the Smart mode and in the User mode.
    On,
    /// Its slow media and AI Upscale are not rendered. Speed changes,
    /// Retime Processes, transitions, opacity and composite modes still
    /// are.
    Off,
}

impl ClipCache {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "On",
            Self::Off => "Off",
        }
    }
}

/// The project's upscaler, for the media that follow it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectUpscaler {
    /// The AI upscaler of the computer that plays or exports: the scaler of
    /// macOS on macOS, AI Fast elsewhere.
    #[default]
    Auto,
    /// The super-resolution scaler of macOS: on macOS only.
    Macos,
    /// FlashVSR+ Turbo on the GPU: off on macOS.
    AiSlow,
    /// NanoVSR 5.4M on the GPU: off on macOS.
    AiFast,
    /// The classic upscalers.
    Classic,
}

impl ProjectUpscaler {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn upscaler(self) -> Upscaler {
        match self {
            Self::Auto => Upscaler::default(),
            Self::Macos => Upscaler::Macos,
            Self::AiSlow => Upscaler::AiSlow,
            Self::AiFast => Upscaler::AiFast,
            Self::Classic => Upscaler::Classic,
        }
    }
}

/// How much detail Upscale gives the enlarged pictures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sharpness {
    Low,
    #[default]
    Medium,
    High,
}

/// How the angles of a multicam clip line up: by their start timecodes, so
/// that the In or the Out marks of the items meet, by their sound, or so
/// that the first marker of each item meets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleSync {
    #[default]
    Timecode,
    In,
    Out,
    Sound,
    Marker,
}

/// How a multicam clip maps its angles' audio onto timeline tracks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MulticamAudio {
    #[default]
    Source,
    Reference,
    Adaptive,
    All,
}

impl MulticamAudio {
    pub const ALL: [Self; 4] = [Self::Source, Self::Reference, Self::Adaptive, Self::All];

    pub fn is_source(&self) -> bool {
        *self == Self::Source
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Reference => "Reference",
            Self::Adaptive => "Adaptive",
            Self::All => "All",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaTags {
    pub camera: Option<String>,
    pub scene: Option<String>,
    pub take: Option<String>,
    pub comment: Option<String>,
}

/// Which parts of a multicam clip a cut or a switch of angle changes: the
/// picture and the sound, the picture only, or the sound only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleTracks {
    #[default]
    Both,
    Video,
    Audio,
}

/// The angle to show: its number from 1, or `next` or `previous`. After the
/// last angle, `next` gives Angle 1, and before Angle 1, `previous` gives
/// the last angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum AngleChoice {
    Number(u32),
    Step(AngleStep),
}

impl<'de> Deserialize<'de> for AngleChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Given {
            Number(u32),
            Text(String),
        }
        match Given::deserialize(d)? {
            Given::Number(n) => Ok(Self::Number(n)),
            Given::Text(t) => match t.trim() {
                "next" => Ok(Self::Step(AngleStep::Next)),
                "previous" => Ok(Self::Step(AngleStep::Previous)),
                n => n.parse().map(Self::Number).map_err(|_| {
                    serde::de::Error::custom(format!(
                        "angle {t:?}: give a number from 1, next or previous"
                    ))
                }),
            },
        }
    }
}

/// The next or the previous angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleStep {
    Next,
    Previous,
}

/// How many angles the multicam grid shows at once. `default` is the
/// smallest square grid that holds all the angles, up to 5x5. `1x2` shows two
/// angles side by side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum MulticamGrid {
    #[default]
    #[serde(rename = "default")]
    Fit,
    #[serde(rename = "1x1")]
    One,
    #[serde(rename = "1x2")]
    Two,
    #[serde(rename = "2x2")]
    Four,
    #[serde(rename = "3x3")]
    Nine,
    #[serde(rename = "4x4")]
    Sixteen,
    #[serde(rename = "5x5")]
    TwentyFive,
}

impl MulticamGrid {
    pub const ALL: [Self; 7] = [
        Self::Fit,
        Self::One,
        Self::Two,
        Self::Four,
        Self::Nine,
        Self::Sixteen,
        Self::TwentyFive,
    ];

    pub fn shape(self, angles: u32) -> (usize, usize) {
        match self {
            Self::Fit => {
                let n = (1..=5).find(|n| n * n >= angles as usize).unwrap_or(5);
                (n, n)
            }
            Self::One => (1, 1),
            Self::Two => (2, 1),
            Self::Four => (2, 2),
            Self::Nine => (3, 3),
            Self::Sixteen => (4, 4),
            Self::TwentyFive => (5, 5),
        }
    }

    pub fn cells(self, angles: u32) -> usize {
        let (columns, rows) = self.shape(angles);
        columns * rows
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fit => "Default",
            Self::One => "1x1",
            Self::Two => "1x2",
            Self::Four => "2x2",
            Self::Nine => "3x3",
            Self::Sixteen => "4x4",
            Self::TwentyFive => "5x5",
        }
    }

    pub fn pages(self, angles: u32) -> u32 {
        (angles as usize).div_ceil(self.cells(angles)).max(1) as u32
    }
}

/// How a media item's pictures' colors are read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorSpace {
    /// As the file's color tags say.
    #[default]
    Tagged,
    /// SDR in BT.709, as HD video is.
    Bt709,
    /// SDR in BT.601, as SD video is.
    Bt601,
    /// HDR in BT.2100 PQ, as HDR10 is.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
}

impl ColorSpace {
    pub fn is_tagged(&self) -> bool {
        *self == Self::Tagged
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Tagged => "tagged",
            Self::Bt709 => "bt709",
            Self::Bt601 => "bt601",
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }

    pub fn hdr(self) -> Option<Hdr> {
        match self {
            Self::Pq => Some(Hdr::Pq),
            Self::Hlg => Some(Hdr::Hlg),
            _ => None,
        }
    }
}

/// How the alpha channel of a picture is read, over the picture below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlphaMode {
    /// The alpha is left out: the picture is opaque.
    None,
    /// Color + below x (1 - alpha), at most 1.
    Premultiplied,
    /// Below + (color - below) x alpha.
    #[default]
    Straight,
    /// Below + (color - below) x (1 - alpha).
    Invert,
}

impl AlphaMode {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::Premultiplied,
        Self::Straight,
        Self::Invert,
    ];

    pub fn is_straight(&self) -> bool {
        *self == Self::Straight
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Premultiplied => "Premultiplied",
            Self::Straight => "Straight",
            Self::Invert => "Invert",
        }
    }
}

/// The timeline color space. Every dissolve, wipe, placed picture, title
/// and subtitle mixes in it, and each export converts the mixed frame to
/// its own colors (decision D50).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineColors {
    /// HDR when more than half of the timeline's pictures are HDR: HLG when
    /// every HDR picture is HLG, else PQ. Otherwise SDR.
    #[default]
    Auto,
    /// SDR in BT.709: HDR pictures are tone-mapped.
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
    /// DaVinci Wide Gamut with DaVinci Intermediate log encoding.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
}

impl TimelineColors {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// The output color space of exports. When left at `same_as_timeline`, each
/// export targets the timeline color space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputColors {
    /// Match the timeline color space.
    #[default]
    SameAsTimeline,
    /// SDR in BT.709.
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
}

impl OutputColors {
    pub fn is_same(&self) -> bool {
        *self == Self::SameAsTimeline
    }

    pub fn space(self) -> Option<TimelineSpace> {
        match self {
            Self::SameAsTimeline => None,
            Self::Sdr => Some(TimelineSpace::Sdr),
            Self::P3D65 => Some(TimelineSpace::P3D65),
            Self::P3D65Gamma24 => Some(TimelineSpace::P3D65Gamma24),
            Self::P3Dci => Some(TimelineSpace::P3Dci),
            Self::P3D60 => Some(TimelineSpace::P3D60),
            Self::Rec2020 => Some(TimelineSpace::Rec2020),
            Self::Pq => Some(TimelineSpace::Pq),
            Self::Hlg => Some(TimelineSpace::Hlg),
        }
    }

    pub fn title(self) -> &'static str {
        match self.space() {
            None => "Same as Timeline",
            Some(space) => space.title(),
        }
    }
}

/// A resolved timeline color space: the space every mix, grade and effect
/// works in (decision D50).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSpace {
    /// SDR in BT.709.
    #[default]
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
    /// DaVinci Wide Gamut with DaVinci Intermediate log encoding.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
}

impl TimelineSpace {
    pub fn is_sdr(&self) -> bool {
        *self == Self::Sdr
    }

    pub fn is_sdr_range(self) -> bool {
        matches!(
            self,
            Self::Sdr
                | Self::P3D65
                | Self::P3D65Gamma24
                | Self::P3Dci
                | Self::P3D60
                | Self::Rec2020
        )
    }

    pub fn gamma(self) -> Option<f64> {
        match self {
            Self::Sdr | Self::P3D65Gamma24 | Self::Rec2020 => Some(2.4),
            Self::P3D65 | Self::P3Dci | Self::P3D60 => Some(2.6),
            Self::Pq | Self::Hlg | Self::DaVinciWideGamut => None,
        }
    }

    pub fn is_wide(self) -> bool {
        self == Self::DaVinciWideGamut
    }

    pub fn preserves_hdr(self) -> bool {
        matches!(self, Self::Pq | Self::Hlg | Self::DaVinciWideGamut)
    }

    pub fn hdr(self) -> Option<Hdr> {
        match self {
            Self::Pq => Some(Hdr::Pq),
            Self::Hlg => Some(Hdr::Hlg),
            _ => None,
        }
    }

    pub fn from_hdr(hdr: Option<Hdr>) -> Self {
        match hdr {
            None => Self::Sdr,
            Some(Hdr::Pq) => Self::Pq,
            Some(Hdr::Hlg) => Self::Hlg,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sdr => "sdr",
            Self::P3D65 => "p3_d65",
            Self::P3D65Gamma24 => "p3_d65_gamma24",
            Self::P3Dci => "p3_dci",
            Self::P3D60 => "p3_d60",
            Self::Rec2020 => "rec2020",
            Self::Pq => "pq",
            Self::Hlg => "hlg",
            Self::DaVinciWideGamut => "davinci_wide_gamut",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::P3D65 => "P3-D65",
            Self::P3D65Gamma24 => "P3-D65 Gamma 2.4",
            Self::P3Dci => "P3-DCI",
            Self::P3D60 => "P3-D60",
            Self::Rec2020 => "Rec.2020 SDR",
            Self::Pq => "HDR PQ",
            Self::Hlg => "HDR HLG",
            Self::DaVinciWideGamut => "DaVinci Wide Gamut",
        }
    }
}

/// A playback proxy of a pool item: an easy-to-play file whose frames carry
/// the source's presentation timestamps (decision D41).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Proxy {
    /// The proxy file's name. Each computer looks for it in its own proxy
    /// folder (preferences `playback_files.folder`), so the project names no
    /// computer's folder.
    pub file: String,
    /// [`Media::size`] when the proxy was made.
    pub source_size: u64,
    /// [`Media::mtime_ns`] when the proxy was made. A different size or
    /// time means the source changed and the proxy is stale.
    pub source_mtime_ns: i64,
    pub width: u32,
    pub height: u32,
    /// Encoder name, e.g. `h264`.
    pub codec: String,
    /// [`Media::color_space`] when the proxy was made. A different one means
    /// the proxy is stale.
    #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
    pub color_space: ColorSpace,
}

impl Proxy {
    pub fn path_in(&self, dir: &Path) -> PathBuf {
        dir.join(&self.file)
    }
}

impl Media {
    pub fn input_lut_in<'a>(&'a self, settings: &'a Settings) -> Option<&'a Path> {
        self.input_lut.as_deref().or(settings.input_lut.as_deref())
    }

    pub fn opaque(&self) -> bool {
        self.info
            .video
            .as_ref()
            .is_some_and(|v| !v.alpha || self.alpha_mode == AlphaMode::None)
    }

    pub fn video_as_read(&self) -> Option<VideoInfo> {
        let mut v = self.info.video.clone()?;
        if !self.color_space.is_tagged() {
            v.hdr = self.color_space.hdr();
            v.mastering = None;
            v.light = None;
            v.hdr10plus = false;
            v.dolby_vision = None;
        }
        Some(v)
    }

    pub fn is_still(&self) -> bool {
        self.info.video.as_ref().is_some_and(|v| v.still)
    }

    pub fn skipped(&self) -> f64 {
        self.subclip.map_or(0.0, |s| s.rate.frames_to_secs(s.start))
    }

    pub fn origin(&self) -> f64 {
        let first = self
            .info
            .video
            .as_ref()
            .map(|v| v.first_pts)
            .or_else(|| self.info.audio.first().map(|a| a.first_pts))
            .unwrap_or(0.0);
        first + self.skipped()
    }

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        let file = self.info.timecode.map_or(0.0, |tc| tc.frames_at(fps));
        file + self.skipped_at(fps)
    }

    pub fn skipped_at(&self, fps: Rational) -> f64 {
        self.subclip.map_or(0.0, |s| {
            let per = fps.over(s.rate);
            (s.start * per.num()) as f64 / per.den() as f64
        })
    }

    pub fn rate(&self, fps: Rational) -> Rational {
        match &self.info.video {
            Some(v) if !v.still => v.fps,
            Some(_) | None => fps,
        }
    }

    pub fn sequence_file(&self, k: u64) -> Option<PathBuf> {
        let s = self.sequence.as_ref()?;
        Some(s.file(self.path.parent().unwrap_or(Path::new("")), k))
    }

    pub fn fresh_proxy(&self) -> Option<&Proxy> {
        self.proxy.as_ref().filter(|p| {
            p.source_size == self.size
                && p.source_mtime_ns == self.mtime_ns
                && p.color_space == self.color_space
        })
    }
}

pub const FRAME_PAD_MAX: usize = 32;

pub fn padded_frame(n: u64, width: usize) -> String {
    format!("{n:0width$}", width = width.min(FRAME_PAD_MAX))
}

/// Numbered image files making one clip: the pictures of a render
/// or a scan, one file per frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct ImageSequence {
    /// The files' name with the number as FFmpeg's image2 demuxer reads it:
    /// `%06d` for six zero-padded digits, `%d` for unpadded ones, `%%` for
    /// a percent sign (`frame_%06d.png`).
    pub pattern: String,
    /// The first file's number, and how many files follow in a row.
    pub first: u64,
    pub count: u64,
}

impl ImageSequence {
    fn fill(&self, mut number: impl FnMut(usize) -> String) -> String {
        let mut out = String::with_capacity(self.pattern.len() + 16);
        let mut rest = self.pattern.as_str();
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            if let Some(r) = rest.strip_prefix('%') {
                out.push('%');
                rest = r;
                continue;
            }
            let digits = rest.find('d').unwrap_or(0);
            let width = rest[..digits]
                .parse::<usize>()
                .unwrap_or(0)
                .min(FRAME_PAD_MAX);
            out.push_str(&number(width));
            rest = &rest[(digits + 1).min(rest.len())..];
        }
        out.push_str(rest);
        out
    }

    pub fn parts(&self) -> (String, usize, String) {
        let mut width = None;
        let marked = self.fill(|w| {
            width = Some(w);
            "\u{0}".into()
        });
        let (prefix, suffix) = marked.split_once('\u{0}').unwrap_or((&marked, ""));
        (prefix.to_string(), width.unwrap_or(0), suffix.to_string())
    }

    pub fn name(&self, n: u64) -> String {
        self.fill(|w| padded_frame(n, w))
    }

    pub fn display(&self) -> String {
        let last = self.first + self.count.saturating_sub(1);
        self.fill(|w| {
            format!(
                "[{}-{}]",
                padded_frame(self.first, w),
                padded_frame(last, w)
            )
        })
    }

    pub fn file(&self, dir: &Path, k: u64) -> PathBuf {
        dir.join(self.name(self.first + k))
    }
}

/// What the media layer found out about a file (stored so headless edits never
/// need to re-probe).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MediaInfo {
    /// Demuxer name(s), e.g. `mov,mp4,m4a,3gp,3g2,mj2`.
    pub format: String,
    /// Container duration in seconds.
    pub duration: f64,
    /// Container start time in seconds.
    pub start_time: f64,
    pub video: Option<VideoInfo>,
    pub audio: Vec<AudioInfo>,
    /// Where the file's own clock starts: a camera's start timecode, a sound
    /// recorder's time of day. Timeline interchange counts source positions
    /// from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<StartTimecode>,
}

/// A media file's start timecode: `count` units at `rate` from midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartTimecode {
    /// Video frames (a recorded timecode, drop-frame counted out), or audio
    /// samples (a broadcast WAV's time reference).
    pub count: i64,
    /// The video's frame rate, or the sample rate.
    pub rate: Rational,
    /// The file counts its timecode drop-frame (`01:00:00;00`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
}

impl StartTimecode {
    pub fn label_seconds(&self) -> f64 {
        let frames = label_frames(self.count, self.rate, self.drop_frame);
        frames as f64 / self.rate.timecode_base() as f64
    }

    pub fn frames_at(&self, fps: Rational) -> f64 {
        if self.rate == fps {
            return self.count as f64;
        }
        let n = i128::from(self.count) * i128::from(self.rate.den()) * i128::from(fps.num());
        let d = i128::from(self.rate.num()) * i128::from(fps.den());
        n as f64 / d as f64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Sample aspect ratio `[num, den]`.
    pub sar: [i32; 2],
    pub pix_fmt: String,
    /// Average frame rate, snapped to a standard rate when within 0.1%.
    pub fps: Rational,
    /// Variable frame rate.
    pub vfr: bool,
    /// Raw timestamp of the first frame in seconds (`o` in the time map).
    pub first_pts: f64,
    /// Seconds from the first frame's start to the last frame's end.
    pub duration: f64,
    /// Clockwise rotation (0, 90, 180 or 270) that shows the stored pictures
    /// upright: phones store portrait video sideways with this.
    pub rotation: u16,
    /// For interlaced video, the field shown first; `None` when progressive.
    pub fields: Option<FieldOrder>,
    /// The HDR transfer; `None` for SDR video.
    pub hdr: Option<Hdr>,
    /// A single picture (a still image file): it lasts as long as an edit
    /// makes it, and `fps` and `duration` mean nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still: bool,
    /// The display the pictures were mastered on, as the file says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mastering: Option<MasteringDisplay>,
    /// Content light levels, as the file says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<LightLevel>,
    /// HDR10+ dynamic metadata (SMPTE ST 2094-40) on the frames.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr10plus: bool,
    /// The pictures have an alpha channel: they show the tracks below
    /// where they are transparent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha: bool,
    /// Dolby Vision on the frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dolby_vision: Option<DolbyVision>,
    /// Camera Raw metadata discovered when probing a RAW clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<crate::camera_raw::RawInfo>,
}

/// The display HDR pictures were mastered on (SMPTE ST 2086): its color
/// volume.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MasteringDisplay {
    /// Red, green and blue primaries as CIE 1931 `[x, y]`.
    pub primaries: [[f64; 2]; 3],
    /// White point as CIE 1931 `[x, y]`.
    pub white: [f64; 2],
    /// Luminance range, cd/m².
    pub min_nits: f64,
    pub max_nits: f64,
}

/// Content light levels (CTA-861.3), cd/m²: the brightest pixel of all
/// frames, and the brightest frame on average.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LightLevel {
    pub max_cll: u32,
    pub max_fall: u32,
}

/// Dolby Vision in a stream: its profile (5, 8, 10, …) and the base layer's
/// signal compatibility (8.1: HDR10, 8.4: HLG).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DolbyVision {
    pub profile: u8,
    pub compatibility: u8,
}

impl VideoInfo {
    pub fn display_size(&self) -> (u32, u32) {
        let sar = if self.sar[0] > 0 && self.sar[1] > 0 {
            f64::from(self.sar[0]) / f64::from(self.sar[1])
        } else {
            1.0
        };
        let w = ((f64::from(self.width) * sar).round() as u32).max(2) & !1;
        let h = self.height.max(2) & !1;
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// Which field of an interlaced frame is shown first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FieldOrder {
    Top,
    Bottom,
}

/// High dynamic range transfer functions (ITU-R BT.2100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Hdr {
    /// Perceptual quantizer (SMPTE ST 2084): HDR10, Dolby Vision.
    Pq,
    /// Hybrid log-gamma (ARIB STD-B67): broadcast and phone HDR.
    Hlg,
}

/// What a media file says about itself, read from it again: its container
/// and every stream, with the tags they carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MediaDetails {
    /// The container's long name, such as `QuickTime / MOV`.
    pub format: String,
    /// Bits per second of the whole file, as the container says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// The container's tags, such as `creation_time`, `make`, `model` and
    /// `encoder`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    pub streams: Vec<StreamDetails>,
}

/// One stream of a media file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamDetails {
    /// Its index in the file, all kinds counted.
    pub index: u32,
    /// `video`, `audio`, `subtitle`, `data` or `attachment`.
    pub kind: String,
    pub codec: String,
    /// The codec's long name, such as `H.264 / AVC / MPEG-4 AVC / MPEG-4
    /// part 10`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub codec_name: String,
    /// The codec's profile, such as `High` or `Main 10`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// Pixel format, bits per component and chroma subsampling (`4:2:0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pix_fmt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<String>,
    /// Color tags as the stream states them: primaries, transfer, matrix
    /// and range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// The channel layout, such as `stereo` or `5.1(side)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_format: Option<String>,
    /// Its language tag, such as `eng`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInfo {
    /// Index among the file's audio streams (0 = first audio stream).
    pub index: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// The sound tracks that this stream gives. Left out when it gives one
    /// Mono, Stereo or Adaptive track.
    #[serde(default, skip_serializing_if = "StreamTracks::is_one")]
    pub tracks: StreamTracks,
    /// Raw timestamp of the first sample in seconds.
    pub first_pts: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrackFormat {
    Mono,
    #[default]
    Stereo,
    Lrc,
    Lcr,
    Lrcs,
    Lcrs,
    Quad,
    Five,
    FiveFilm,
    FiveOne,
    FiveOneFilm,
    Seven,
    SevenFilm,
    SevenOne,
    SevenOneFilm,
    Adaptive(u8),
}

pub const ADAPTIVE_MOST: u8 = 36;

impl TrackFormat {
    pub const NAMED: [TrackFormat; 15] = [
        Self::Mono,
        Self::Stereo,
        Self::Lrc,
        Self::Lcr,
        Self::Lrcs,
        Self::Lcrs,
        Self::Quad,
        Self::Five,
        Self::FiveFilm,
        Self::FiveOne,
        Self::FiveOneFilm,
        Self::Seven,
        Self::SevenFilm,
        Self::SevenOne,
        Self::SevenOneFilm,
    ];

    pub fn all() -> impl Iterator<Item = TrackFormat> {
        Self::NAMED
            .into_iter()
            .chain((1..=ADAPTIVE_MOST).map(Self::Adaptive))
    }

    pub fn channels(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Lrc | Self::Lcr => 3,
            Self::Lrcs | Self::Lcrs | Self::Quad => 4,
            Self::Five | Self::FiveFilm => 5,
            Self::FiveOne | Self::FiveOneFilm => 6,
            Self::Seven | Self::SevenFilm => 7,
            Self::SevenOne | Self::SevenOneFilm => 8,
            Self::Adaptive(n) => usize::from(n),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Mono => "mono".into(),
            Self::Stereo => "stereo".into(),
            Self::Lrc => "lrc".into(),
            Self::Lcr => "lcr".into(),
            Self::Lrcs => "lrcs".into(),
            Self::Lcrs => "lcrs".into(),
            Self::Quad => "quad".into(),
            Self::Five => "5.0".into(),
            Self::FiveFilm => "5.0_film".into(),
            Self::FiveOne => "5.1".into(),
            Self::FiveOneFilm => "5.1_film".into(),
            Self::Seven => "7.0".into(),
            Self::SevenFilm => "7.0_film".into(),
            Self::SevenOne => "7.1".into(),
            Self::SevenOneFilm => "7.1_film".into(),
            Self::Adaptive(n) => format!("adaptive_{n}"),
        }
    }

    pub fn title(self) -> String {
        match self {
            Self::Mono => "Mono".into(),
            Self::Stereo => "Stereo".into(),
            Self::Lrc => "LRC".into(),
            Self::Lcr => "LCR".into(),
            Self::Lrcs => "LRCS".into(),
            Self::Lcrs => "LCRS".into(),
            Self::Quad => "Quad".into(),
            Self::Five => "5.0".into(),
            Self::FiveFilm => "5.0 Film".into(),
            Self::FiveOne => "5.1".into(),
            Self::FiveOneFilm => "5.1 Film".into(),
            Self::Seven => "7.0".into(),
            Self::SevenFilm => "7.0 Film".into(),
            Self::SevenOne => "7.1".into(),
            Self::SevenOneFilm => "7.1 Film".into(),
            Self::Adaptive(n) => format!("Adaptive {n}"),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Mono => "1.0".into(),
            Self::Stereo => "2.0".into(),
            Self::FiveFilm => "5.0F".into(),
            Self::FiveOneFilm => "5.1F".into(),
            Self::SevenFilm => "7.0F".into(),
            Self::SevenOneFilm => "7.1F".into(),
            Self::Adaptive(n) => format!("({n})"),
            _ => self.title(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase().replace(' ', "_");
        if let Some(n) = s.strip_prefix("adaptive_") {
            return n
                .parse()
                .ok()
                .filter(|n| (1..=ADAPTIVE_MOST).contains(n))
                .map(Self::Adaptive);
        }
        Self::NAMED.into_iter().find(|f| f.name() == s)
    }

    pub fn of_stream(channels: u16) -> Self {
        match channels {
            0 | 1 => Self::Mono,
            2 => Self::Stereo,
            n => Self::Adaptive(n.min(u16::from(ADAPTIVE_MOST)) as u8),
        }
    }

    pub fn of_mix(channels: u16) -> Self {
        match channels {
            0 | 1 => Self::Mono,
            2 => Self::Stereo,
            6 => Self::FiveOne,
            8 => Self::SevenOne,
            n => Self::Adaptive(n.min(u16::from(ADAPTIVE_MOST)) as u8),
        }
    }

    pub fn is_stereo(&self) -> bool {
        *self == Self::Stereo
    }

    pub fn spreads_mono(self) -> bool {
        matches!(self, Self::Mono | Self::Stereo)
    }
}

/// A bus of a timeline: it mixes the tracks and the buses that output to
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bus {
    /// Its number, from 1. The id of bus 3 is `B3`. A bus keeps its number
    /// when another bus is removed.
    pub number: usize,
    /// The name in the Mixer and in the menus of the outputs.
    pub name: String,
    /// Its channels, as the type of an audio track.
    pub format: TrackFormat,
    /// The fader, in dB, from -100 to 10. -100 stands for the fader's
    /// bottom, minus infinity: the bus is silent. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// The bus is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// The buses that it outputs to (`B2`), never itself. A bus may not
    /// reach itself through other buses. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    /// The pan of what it gives to its outputs, from -100 (all the way
    /// left) to 100 (all the way right), by the pan law of a track of its
    /// format. It acts on the outputs to a bus of two channels or more.
    /// Its own sound and an output to a Mono bus do not change. Left out at
    /// 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The VCA that it is on (`VCA1`). Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
    /// The effects on the inserts of this bus, in the order that they run:
    /// at most 6. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<Insert>,
    /// Effects In: the inserts of this bus are heard. Off, each one keeps
    /// its settings, and the sound passes as it is. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub effects_in: bool,
    /// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on this bus.
    /// Left out at the default `fx_dy_eq`.
    #[serde(default, skip_serializing_if = "EffectsOrder::is_default")]
    pub effects_order: EffectsOrder,
    /// The Dynamics of this bus: a compressor with optional sidechain, a
    /// limiter, and make up gain. Expander/Gate is inactive on buses. Left
    /// out when the bus has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<TrackDynamics>,
    /// The color of the bus: one of the track colors, such as `teal`. Left
    /// out for the usual bus color (`orange`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

pub const OUTPUTS_MOST: usize = 10;
pub const BUSES_MOST: usize = 256;
pub const BUS_CHANNELS_MOST: usize = 2048;

impl Bus {
    pub fn first() -> Self {
        Self::new(1, TrackFormat::Stereo)
    }

    pub fn new(number: usize, format: TrackFormat) -> Self {
        Self {
            number,
            name: format!("Bus {number}"),
            format,
            volume_db: 0.0,
            muted: false,
            outputs: Vec::new(),
            pan: 0.0,
            vca: None,
            inserts: Vec::new(),
            effects_in: true,
            effects_order: EffectsOrder::FxDyEq,
            dynamics: None,
            color: None,
        }
    }

    pub fn id(&self) -> String {
        Self::id_of(self.number)
    }

    pub fn id_of(number: usize) -> String {
        format!("B{number}")
    }

    pub fn number_of(id: &str) -> Option<usize> {
        let n: usize = id.strip_prefix('B')?.parse().ok()?;
        (n >= 1 && id == Self::id_of(n)).then_some(n)
    }

    pub fn position(buses: &[Bus], id: &str) -> Option<usize> {
        let n = Self::number_of(id)?;
        buses.iter().position(|b| b.number == n)
    }
}

pub const FIRST_BUS: &str = "B1";

/// A VCA of a timeline: one fader, mute and solo for its members, the
/// audio tracks, buses and VCAs that are on it. A member keeps a fader of
/// its own, and the fader of its VCA adds to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vca {
    /// Its number, from 1 to 128. The id of VCA 3 is `VCA3`, and its name
    /// is VCA 3.
    pub number: usize,
    /// The fader, in dB, from -100 to 10. It adds to the fader of each
    /// member, and -100 adds as -100. A member is silent where the sum is
    /// -100 or less. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// Its members are muted. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Its members are soloed. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// The VCA that it is on (`VCA2`), never itself. A VCA may not reach
    /// itself through other VCAs. Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
}

pub const VCAS_MOST: usize = 128;

impl Vca {
    pub fn new(number: usize) -> Self {
        Self {
            number,
            volume_db: 0.0,
            muted: false,
            solo: false,
            vca: None,
        }
    }

    pub fn id(&self) -> String {
        Self::id_of(self.number)
    }

    pub fn id_of(number: usize) -> String {
        format!("VCA{number}")
    }

    pub fn name(&self) -> String {
        format!("VCA {}", self.number)
    }

    pub fn number_of(id: &str) -> Option<usize> {
        let n: usize = id.strip_prefix("VCA")?.parse().ok()?;
        ((1..=VCAS_MOST).contains(&n) && id == Self::id_of(n)).then_some(n)
    }

    pub fn position(vcas: &[Vca], id: &str) -> Option<usize> {
        let n = Self::number_of(id)?;
        vcas.iter().position(|v| v.number == n)
    }

    pub fn under(vcas: &[Vca], on: Option<&str>, id: &str) -> bool {
        let mut next = on;
        for _ in 0..VCAS_MOST {
            match next {
                Some(n) if n == id => return true,
                Some(n) => next = Self::position(vcas, n).and_then(|i| vcas[i].vca.as_deref()),
                None => return false,
            }
        }
        false
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VcaLevel {
    pub volume_db: f64,
    pub muted: bool,
    pub solo: bool,
}

impl VcaLevel {
    pub fn of(vcas: &[Vca], on: Option<&str>) -> Self {
        let mut level = Self::default();
        let mut next = on;
        for _ in 0..VCAS_MOST {
            let Some(v) = next
                .and_then(|id| Vca::position(vcas, id))
                .map(|i| &vcas[i])
            else {
                break;
            };
            level.volume_db += v.volume_db;
            level.muted |= v.muted;
            level.solo |= v.solo;
            next = v.vca.as_deref();
        }
        level
    }
}

/// A Bus Send of an audio track: its sound to one more bus, at a level and
/// a pan of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BusSend {
    /// The bus that it goes to (`B2`). Not a bus that the track outputs to.
    pub bus: String,
    /// The level, in dB, from -100 to 10. -100 is -inf: the send is silent.
    pub level_db: f64,
    /// The pan of the send, from -100 (all the way left) to 100 (all the
    /// way right). Only a send of a Mono track has a pan, and the pans of
    /// the track and its clips do not act on it. A send of another track
    /// takes the pans of the track and its clips. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// Pre: the send takes the sound before the fader and the mute of its
    /// track. A solo of another track does not silence it. Left out when
    /// off: the send takes the sound after the fader and the mute.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre: bool,
    /// Mute: the send is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
}

pub const SENDS_MOST: usize = 10;

impl BusSend {
    pub fn new(bus: &str) -> Self {
        Self {
            bus: bus.to_string(),
            level_db: *crate::validate::FADER.start(),
            pan: 0.0,
            pre: false,
            mute: false,
        }
    }

    pub fn heard(&self) -> bool {
        !self.mute && !crate::validate::fader_silent(self.level_db)
    }
}

fn first_bus() -> Vec<String> {
    vec![FIRST_BUS.to_string()]
}

fn is_first_bus(outputs: &[String]) -> bool {
    outputs == [FIRST_BUS]
}

impl std::fmt::Display for TrackFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name())
    }
}

impl std::str::FromStr for TrackFormat {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Self::parse(s).ok_or_else(|| {
            format!("{s:?} is not a track format (mono, stereo, 5.1, adaptive_4, …)")
        })
    }
}

impl Serialize for TrackFormat {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackFormat {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for TrackFormat {
    fn schema_name() -> Cow<'static, str> {
        "TrackFormat".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let names: Vec<String> = Self::all().map(Self::name).collect();
        schemars::json_schema!({
            "type": "string",
            "description": "The channels of an audio track: `mono`, `stereo`, `lrc`, `lcr`, `lrcs`, `lcrs`, `quad`, `5.0`, `5.0_film`, `5.1`, `5.1_film`, `7.0`, `7.0_film`, `7.1`, `7.1_film`, or `adaptive_1` to `adaptive_36`.",
            "enum": names,
        })
    }
}

/// How the channels of an audio stream make the sound tracks of its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum StreamTracks {
    /// One track: Mono for one channel, Stereo for two, else Adaptive.
    #[default]
    #[serde(rename = "one")]
    One,
    /// A Mono track for each channel.
    #[serde(rename = "each")]
    Each,
    /// One 5.1 track, with the channels in the order of the stream.
    #[serde(rename = "5.1")]
    FiveOne,
    /// One 5.1 Film track. The channels of the stream are L, R, C, LFE, Ls
    /// and Rs, and the track takes them as L, C, R, Ls, Rs and LFE.
    #[serde(rename = "5.1_film")]
    FiveOneFilm,
}

impl StreamTracks {
    fn is_one(&self) -> bool {
        *self == Self::One
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundTrack {
    pub stream: u32,
    pub channels: Vec<u32>,
    pub format: TrackFormat,
}

impl MediaInfo {
    pub fn sound_tracks(&self) -> Vec<SoundTrack> {
        let mut out = Vec::new();
        for (k, a) in self.audio.iter().enumerate() {
            let stream = k as u32;
            let one = |format, channels| SoundTrack {
                stream,
                channels,
                format,
            };
            match a.tracks {
                StreamTracks::Each => out
                    .extend((0..u32::from(a.channels)).map(|ch| one(TrackFormat::Mono, vec![ch]))),
                StreamTracks::One => out.push(one(TrackFormat::of_stream(a.channels), Vec::new())),
                StreamTracks::FiveOne => out.push(one(TrackFormat::FiveOne, Vec::new())),
                StreamTracks::FiveOneFilm => {
                    out.push(one(TrackFormat::FiveOneFilm, vec![0, 2, 1, 4, 5, 3]))
                }
            }
        }
        out
    }

    pub fn stream_channels(&self, stream: u32) -> u16 {
        self.audio.get(stream as usize).map_or(0, |a| a.channels)
    }

    pub fn heard(&self, audio: &ClipAudio) -> Vec<u32> {
        if audio.channels.is_empty() {
            (0..u32::from(self.stream_channels(audio.stream).max(1))).collect()
        } else {
            audio.channels.clone()
        }
    }

    pub fn embedded(&self, stream: u32, channel: u32) -> u32 {
        let before: u32 = self.audio[..(stream as usize).min(self.audio.len())]
            .iter()
            .map(|a| u32::from(a.channels.max(1)))
            .sum();
        before + channel + 1
    }

    pub fn of_embedded(&self, n: u32) -> Option<(u32, u32)> {
        let mut left = n.checked_sub(1)?;
        for (k, a) in self.audio.iter().enumerate() {
            let c = u32::from(a.channels.max(1));
            if left < c {
                return Some((k as u32, left));
            }
            left -= c;
        }
        None
    }

    pub fn embedded_count(&self) -> u32 {
        self.audio
            .iter()
            .map(|a| u32::from(a.channels.max(1)))
            .sum()
    }

    pub fn sound_track_of(&self, stream: u32, channel: u32) -> Option<(usize, u32)> {
        self.sound_tracks().iter().enumerate().find_map(|(i, t)| {
            if t.stream != stream {
                return None;
            }
            if t.channels.is_empty() {
                return Some((i, channel));
            }
            t.channels
                .iter()
                .position(|&c| c == channel)
                .map(|k| (i, k as u32))
        })
    }

    pub fn of_sound_track(&self, track: usize, channel: u32) -> Option<(u32, u32)> {
        let t = self.sound_tracks().into_iter().nth(track)?;
        if t.channels.is_empty() {
            return Some((t.stream, channel));
        }
        t.channels.get(channel as usize).map(|&c| (t.stream, c))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    /// Picture clips (`V1`, `V2`, …).
    Video,
    /// Sound clips (`A1`, `A2`, …).
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    /// `V<N>` or `A<N>`, by position: video tracks count up from V1, audio
    /// tracks from A1.
    pub id: String,
    pub kind: TrackKind,
    /// Sorted by `start`, never overlapping. On an audio track with
    /// `layers`, the bottom layer.
    pub clips: SharedVec<Clip>,
    /// The layers of an audio track above `clips`, the lowest first. Each
    /// is sorted by `start`, never overlapping. Where a clip covers a clip
    /// of a lower layer, only the upper one is heard, except during the
    /// fades of the upper clip. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<SharedVec<Clip>>,
    pub locked: bool,
    /// The sound of this audio track is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// While any audio track is soloed, only the soloed tracks and the Solo
    /// Safe tracks are heard (the mixer). Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// Solo Safe: the track is heard also while other tracks are soloed.
    /// Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_safe: bool,
    /// The mixer fader of an audio track, in dB, from -100 to 10. -100
    /// stands for the fader's bottom, minus infinity: the track is silent.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// Voice Isolation on the clips of an audio track that have none of
    /// their own. Left out, it is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolation>,
    /// The Dialogue Leveler of an audio track, on the mix of its clips,
    /// before its Dynamics. It runs on a track of one or two channels.
    /// Left out when the track has none, as a new track: then it is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue_leveler: Option<DialogueLeveler>,
    /// Ducking: an audio track dips where its sources are active (decision
    /// D76). Left out when the track has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<Duck>,
    /// The effects on the inserts of the Mixer strip of an audio track, in
    /// the order that they run: at most 6. They run on the mix of its
    /// clips, after its Dialogue Leveler and before its Dynamics. Left out
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<Insert>,
    /// Effects In: the inserts of an audio track are heard. Off, each one
    /// keeps its settings, and the sound passes as it is. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub effects_in: bool,
    /// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on an audio
    /// track. Left out at the default `fx_dy_eq`.
    #[serde(default, skip_serializing_if = "EffectsOrder::is_default")]
    pub effects_order: EffectsOrder,
    /// Path Settings Trim gain of an audio track, in dB, from -18 to 24.
    /// Applied after Track FX and before inserts, Dynamics and equalizer.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub trim_db: f64,
    /// Path Settings Trim polarity invert of an audio track. Applied with
    /// `trim_db` after Track FX and before inserts, Dynamics and equalizer.
    /// Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// The equalizer of an audio track, after its Dynamics and before its
    /// fader. Left out when the track has none, as a new track: then it is
    /// off, with the usual bands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<TrackEqualizer>,
    /// The Dynamics of an audio track, after its ducking and before its
    /// equalizer. Left out when the track has none, as a new track: then
    /// they are on, with each module off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<TrackDynamics>,
    /// The pan of an audio track, after its equalizer and before its
    /// fader, from -100 (all the way left) to 100 (all the way right). The
    /// pan of each clip adds to it. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The switch of the pan of an audio track. Off keeps the pan, and the
    /// sound plays as at 0. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pan_on: bool,
    /// Video of this track is shown (video tracks only).
    pub video_enabled: bool,
    /// The channels of an audio track. It plays the first channels of each
    /// clip, as many as it has. A clip of one channel plays on each side of
    /// a Mono or Stereo track, and on channel 1 of the other tracks. Left
    /// out when stereo, and on a video track.
    #[serde(default, skip_serializing_if = "TrackFormat::is_stereo")]
    pub format: TrackFormat,
    /// The buses of its timeline that an audio track outputs to (`B2`), at
    /// most 10. A track with none is heard only through its sends. Inside a
    /// compound clip, the track goes to the track that holds the clip
    /// instead. Left out when it is `B1` alone, as on a new track.
    #[serde(default = "first_bus", skip_serializing_if = "is_first_bus")]
    pub outputs: Vec<String>,
    /// The Bus Sends of an audio track, in the order made: at most 10, one
    /// to each bus at most, and none to a bus of its `outputs`. A track with
    /// no outputs is heard through its sends. Inside a compound clip, they
    /// have no effect. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<BusSend>,
    /// The VCA of its timeline that an audio track is on (`VCA1`). Not on a
    /// track of a compound clip. Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
    /// The automation of an audio track: its fader, its pan and its mute
    /// over time. Not on a track of a compound clip. Left out when it has
    /// no points.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::Automation::is_empty"
    )]
    pub automation: crate::automation::Automation,
    /// The automation arm button of an audio track. With Touch off, a
    /// control of an armed track writes in a pass of automation recording,
    /// as in Latch. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation_armed: bool,
    /// A name shown in the track header and the mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Sync Lock: the track moves with the ripple of an edit on another
    /// track. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub sync_lock: bool,
    /// Auto Select: the edits of the timeline take the track in. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub auto_select: bool,
    /// The color of the track header. Left out for the default color: blue
    /// for a video track, green for an audio track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Position Lock of this track: no edit moves its clips left, right or
    /// to another track, and nothing ripples it. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_lock: bool,
    /// Transitions on its edit points, carried from another editor: picture
    /// transitions on a video track, sound transitions on an audio track.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<Transition>,
    /// Off, the render cache's User mode renders none of its speed
    /// changes, Retime Processes, transitions, opacity and composite modes
    /// (video tracks only). Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub render_cache: bool,
    /// Monitor: this audio track appears in the Monitor source list. Left out
    /// when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub monitor: bool,
    /// Automatic Delay Compensation: aligns the latency of this audio track's
    /// inserts in playback and export. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub adc: bool,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// The format of an installed audio plugin.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    /// VST3 plugin (Windows, Linux, macOS).
    Vst3,
    /// Audio Unit plugin (macOS).
    Au,
    /// CLAP plugin (Linux, Windows, macOS).
    Clap,
}

impl PluginFormat {
    pub const ALL: [Self; 3] = [Self::Vst3, Self::Au, Self::Clap];

    pub fn label(self) -> &'static str {
        match self {
            Self::Vst3 => "VST3",
            Self::Au => "AU",
            Self::Clap => "CLAP",
        }
    }
}

pub mod u32_map {
    use std::collections::BTreeMap;

    use serde::de::{Deserializer, Error, MapAccess, Visitor};
    use serde::ser::{SerializeMap, Serializer};

    pub fn serialize<S>(map: &BTreeMap<u32, f64>, s: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut m = s.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            m.serialize_entry(&k.to_string(), v)?;
        }
        m.end()
    }

    pub fn deserialize<'de, D>(d: D) -> Result<BTreeMap<u32, f64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = BTreeMap<u32, f64>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of parameter ids to numbers")
            }

            fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut out = BTreeMap::new();
                while let Some((k, v)) = access.next_entry::<String, f64>()? {
                    let id = k
                        .parse::<u32>()
                        .map_err(|_| A::Error::custom(format!("invalid parameter id {k:?}")))?;
                    out.insert(id, v);
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

/// An audio plugin on a clip or a track insert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioPlugin {
    /// Plugin format: `vst3`, `au` or `clap`.
    pub format: PluginFormat,
    /// Stable plugin identifier from the plugin catalog.
    pub id: String,
    /// Display name of the plugin.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Switch of the plugin. Off keeps its parameters and state.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// Parameter values keyed by the plugin's parameter id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "u32_map")]
    #[schemars(with = "BTreeMap<u32, f64>")]
    pub params: BTreeMap<u32, f64>,
    /// Opaque base64-encoded binary state saved by the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

impl AudioPlugin {
    pub fn new(format: PluginFormat, id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            format,
            id: id.into(),
            name: name.into(),
            on: true,
            params: BTreeMap::new(),
            state: None,
        }
    }

    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn heard(&self) -> bool {
        self.on && !self.id.is_empty()
    }
}

/// The effect on an insert of the Mixer strip of an audio track, with its
/// settings. Its own switch turns it on and off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Insert {
    /// Noise Reduction.
    NoiseReduction(NoiseReduction),
    /// The Reverb. It runs on a track of 1 or 2 channels.
    Reverb(Reverb),
    /// An installed audio plugin (VST3, Audio Unit or CLAP).
    Plugin(AudioPlugin),
}

/// An effect that an insert can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InsertEffect {
    /// Noise Reduction.
    NoiseReduction,
    /// The Reverb.
    Reverb,
    /// An installed audio plugin.
    Plugin,
}

impl Insert {
    pub fn first(effect: InsertEffect) -> Self {
        match effect {
            InsertEffect::NoiseReduction => Self::NoiseReduction(crate::noise_reduction::first()),
            InsertEffect::Reverb => Self::Reverb(crate::reverb::first()),
            InsertEffect::Plugin => Self::Plugin(AudioPlugin::new(PluginFormat::Vst3, "", "")),
        }
    }

    pub fn effect(&self) -> InsertEffect {
        match self {
            Self::NoiseReduction(_) => InsertEffect::NoiseReduction,
            Self::Reverb(_) => InsertEffect::Reverb,
            Self::Plugin(_) => InsertEffect::Plugin,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::NoiseReduction(_) => "Noise Reduction",
            Self::Reverb(_) => "Reverb",
            Self::Plugin(p) => p.display_name(),
        }
    }

    pub fn on(&self) -> bool {
        match self {
            Self::NoiseReduction(n) => n.on,
            Self::Reverb(r) => r.on,
            Self::Plugin(p) => p.on,
        }
    }

    pub fn switched(mut self, on: bool) -> Self {
        match &mut self {
            Self::NoiseReduction(n) => n.on = on,
            Self::Reverb(r) => r.on = on,
            Self::Plugin(p) => p.on = on,
        }
        self
    }

    pub fn heard(&self) -> bool {
        match self {
            Self::NoiseReduction(n) => n.heard(),
            Self::Reverb(r) => r.heard(),
            Self::Plugin(p) => p.heard(),
        }
    }

    pub fn problem(&self) -> Option<String> {
        match self {
            Self::NoiseReduction(n) => crate::noise_reduction::problem(n),
            Self::Reverb(r) => crate::reverb::problem(r),
            Self::Plugin(p) => crate::plugins::problem(p),
        }
    }
}

/// A track's ducking (decision D76): its sound dips by the Duck Amount
/// where any of its sources is active, with the same gain on every
/// channel. A value left out has its usual value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Duck {
    /// It dips the track. Off keeps the settings.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The audio tracks whose sound dips it (`A2`), never its own. A source
    /// counts only where it is heard: not muted, and soloed or Solo Safe
    /// while any track is soloed.
    #[serde(default)]
    pub sources: Vec<String>,
    /// The Duck Amount: how far it dips, in dB, from 0 to 18. 2.7 unless
    /// set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_db: Option<f64>,
    /// How long before a source starts the full dip is reached, in ms,
    /// from 0 to 500. 15 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead_ms: Option<f64>,
    /// The Rise Time: how long the gain takes to fall to the full dip, in
    /// ms, from 0 to 1000. 10 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_ms: Option<f64>,
    /// How long the full dip stays after a source stops, in ms, from 0 to
    /// 1000. A pause shorter than this keeps the dip. 150 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// The Recovery Time: how long the gain takes to come back after the
    /// hold, in ms, from 0 to 1000. 750 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_ms: Option<f64>,
    /// What makes a source active. `speech` unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect: Option<DuckDetect>,
    /// With `detect` `level`: a source is active where its peak, after its
    /// clip gain and fader, is at or above this many dBFS, from -96 to 0.
    /// -40.5 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
}

fn on() -> bool {
    true
}

fn is_on(v: &bool) -> bool {
    *v
}

/// What makes a ducking source active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuckDetect {
    /// Speech that the speech detector (Silero VAD, on the CPU) hears in
    /// it. Room noise, breaths and bumps don't dip the track.
    #[default]
    Speech,
    /// Sound at or above `threshold_db`.
    Level,
}

/// A transition another editor put on an edit point, which vidcut keeps
/// while it fits there, shown as a cut. `otio::transitions`
/// places and writes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    /// `t<N>`, never reused.
    pub id: String,
    /// The clip before the cut; none for a gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The clip after the cut; none for a gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Frames it covers before the cut (OTIO's `in_offset`) and after it
    /// (`out_offset`).
    pub before: i64,
    pub after: i64,
    /// The OTIO `Transition` as read.
    pub otio: Kept,
}

/// How the pictures of a transition meet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PictureTransition {
    /// A cross dissolve.
    #[default]
    Dissolve,
    /// A dissolve through `color` (`#rrggbb`, black if left out): the
    /// outgoing picture fades to it, then the incoming picture fades in.
    DipToColor {
        #[serde(default, with = "hex_rgb")]
        #[schemars(with = "String")]
        color: [u8; 3],
    },
    /// An edge wipe: a straight edge crosses the frame, and the incoming
    /// picture shows behind it.
    Wipe {
        #[serde(flatten)]
        wipe: EdgeWipe,
    },
    /// The outgoing picture morphs into the incoming picture, which hides a
    /// jump cut.
    SmoothCut {
        #[serde(default, skip_serializing_if = "SmoothMode::is_better")]
        mode: SmoothMode,
        #[serde(default, skip_serializing_if = "SmoothProcess::is_ai")]
        process: SmoothProcess,
        #[serde(flatten)]
        course: Course,
    },
    /// The incoming picture pushes the outgoing picture out of the frame.
    Push {
        preset: PushPreset,
        #[serde(flatten)]
        motion: Motion,
    },
    /// The incoming picture slides in over the outgoing picture, or with
    /// `out` the outgoing picture slides out over the incoming picture.
    Slide {
        preset: SlidePreset,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        out: bool,
        #[serde(flatten)]
        motion: Motion,
    },
}

/// The way the pictures of a Push go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PushPreset {
    /// The pictures move right: the incoming picture comes in from the left.
    Left,
    /// The pictures move left: the incoming picture comes in from the right.
    Right,
    /// The pictures move up: the incoming picture comes in from the bottom.
    Up,
    /// The pictures move down: the incoming picture comes in from the top.
    Down,
}

/// The edge or the corner that a Slide comes in from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlidePreset {
    /// From the left edge toward the right.
    LeftRight,
    /// From the right edge toward the left.
    RightLeft,
    /// From the bottom edge toward the top.
    BottomUp,
    /// From the top edge toward the bottom.
    TopDown,
    /// From the top-left corner toward the bottom-right.
    TopLeft,
    /// From the bottom-right corner toward the top-left.
    BottomRight,
}

impl PushPreset {
    pub const ALL: [PushPreset; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];
}

impl SlidePreset {
    pub const ALL: [SlidePreset; 6] = [
        Self::LeftRight,
        Self::RightLeft,
        Self::BottomUp,
        Self::TopDown,
        Self::TopLeft,
        Self::BottomRight,
    ];
}

/// The values of a Push or a Slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Motion {
    /// A band of `color` on the moving edge, as a part of the shorter side
    /// of the frame, from 0 to 0.25.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub border: f64,
    /// The band fades one picture into the other and shows no color.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    /// The color of the band, `#rrggbb`. White if left out.
    #[serde(default = "white", with = "hex_rgb", skip_serializing_if = "is_white")]
    #[schemars(with = "String")]
    pub color: [u8; 3],
    /// A blur along the move, from 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub motion_blur: f64,
    #[serde(flatten)]
    pub course: Course,
}

/// The values of an edge wipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeWipe {
    /// The angle of the edge in degrees, from -360 to 360. At 0 the
    /// incoming picture comes in from the bottom, at 90 from the left, at
    /// 30 from the bottom-left.
    #[serde(default, skip_serializing_if = "is_zero_angle")]
    pub angle: i32,
    /// A band of `color` centered on the edge, as a part of the timeline
    /// width, from 0 to 0.25.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub border: f64,
    /// The band fades the incoming picture into the outgoing picture and
    /// shows no color.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    /// The color of the band, `#rrggbb`. White if left out.
    #[serde(default = "white", with = "hex_rgb", skip_serializing_if = "is_white")]
    #[schemars(with = "String")]
    pub color: [u8; 3],
    #[serde(flatten)]
    pub course: Course,
}

impl EdgeWipe {
    pub const PLAIN: EdgeWipe = EdgeWipe {
        angle: 0,
        border: 0.0,
        feather: false,
        color: WHITE,
        course: Course::PLAIN,
    };
}

pub const MAX_ANGLE: i32 = 360;

fn is_zero_angle(a: &i32) -> bool {
    *a == 0
}

impl Motion {
    pub const PLAIN: Motion = Motion {
        border: 0.0,
        feather: false,
        color: WHITE,
        motion_blur: 0.0,
        course: Course::PLAIN,
    };
}

/// How a wipe, a Push, a Slide or a Smooth Cut goes from the outgoing
/// picture to the incoming picture over its frames.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Course {
    /// How the transition speeds up and slows down.
    #[serde(default, skip_serializing_if = "MotionEase::is_none")]
    pub ease: MotionEase,
    /// With a `custom` ease, the keys of the transition: from 0, the
    /// outgoing picture, to 1, the incoming picture, at frames from the
    /// start of the transition, in order and no two on one frame. Without
    /// keys, the transition stays at `progress`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curve: Vec<Keyframe>,
    /// With a `custom` ease and no keys, the transition at each frame, from
    /// 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub progress: f64,
}

impl Course {
    pub const PLAIN: Course = Course {
        ease: MotionEase::None,
        curve: Vec::new(),
        progress: 0.0,
    };
}

/// Which frames a Smooth Cut morphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmoothMode {
    /// The outgoing picture stops at the first frame of the transition, and
    /// the incoming picture at its last frame. The morph goes from one still
    /// to the other.
    Faster,
    /// Both clips play on, as in a cross dissolve, and each frame morphs the
    /// outgoing frame into the incoming frame. Thus the motion of the
    /// subject stays.
    #[default]
    Better,
}

impl SmoothMode {
    pub const ALL: [SmoothMode; 2] = [Self::Faster, Self::Better];

    pub fn is_better(&self) -> bool {
        *self == Self::Better
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Faster => "Faster",
            Self::Better => "Better",
        }
    }
}

/// How a Smooth Cut makes each frame from the outgoing and the incoming
/// picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmoothProcess {
    /// The AI of the computer that plays or exports: the frame rate
    /// conversion of macOS on macOS, AI Fast (RIFE 4.25) elsewhere.
    #[default]
    Ai,
    /// EMA-VFI on the GPU: slower, and nearer to the real frames. Off on
    /// macOS.
    AiSlow,
    /// The two pictures, mixed by how far the transition is.
    FrameBlend,
}

impl SmoothProcess {
    pub fn is_ai(&self) -> bool {
        *self == Self::Ai
    }

    pub fn here() -> &'static [SmoothProcess] {
        if Retime::ai_here() == Retime::Macos {
            &[Self::Ai, Self::FrameBlend]
        } else {
            &[Self::Ai, Self::AiSlow, Self::FrameBlend]
        }
    }

    pub fn retime(self) -> Retime {
        match self {
            Self::Ai => Retime::ai_here(),
            Self::AiSlow => Retime::AiSlow,
            Self::FrameBlend => Retime::FrameBlend,
        }
    }

    pub fn title(&self) -> &'static str {
        self.retime().title()
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self::PLAIN
    }
}

pub const WHITE: [u8; 3] = [255, 255, 255];

pub const MAX_BORDER: f64 = 0.25;

fn white() -> [u8; 3] {
    WHITE
}

fn is_white(c: &[u8; 3]) -> bool {
    *c == WHITE
}

/// How a wipe, a Push, a Slide or a Smooth Cut goes over its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotionEase {
    /// At one speed.
    #[default]
    None,
    /// Slow at the start.
    In,
    /// Slow at the end.
    Out,
    /// Slow at the start and at the end.
    InOut,
    /// As the keys of `curve` give.
    Custom,
}

impl MotionEase {
    pub const ALL: [MotionEase; 5] = [Self::None, Self::In, Self::Out, Self::InOut, Self::Custom];

    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

mod hex_rgb {
    pub fn serialize<S: serde::Serializer>(c: &[u8; 3], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::hex(*c))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[u8; 3], D::Error> {
        let text = <String as serde::Deserialize>::deserialize(d)?;
        crate::subtitles::rgb(&text).ok_or_else(|| serde::de::Error::custom("a color is #rrggbb"))
    }
}

impl PictureTransition {
    pub fn is_dissolve(&self) -> bool {
        matches!(self, Self::Dissolve)
    }

    pub fn motion(&self) -> Option<&Motion> {
        match self {
            Self::Push { motion, .. } | Self::Slide { motion, .. } => Some(motion),
            _ => None,
        }
    }

    pub fn motion_mut(&mut self) -> Option<&mut Motion> {
        match self {
            Self::Push { motion, .. } | Self::Slide { motion, .. } => Some(motion),
            _ => None,
        }
    }

    pub fn course(&self) -> Option<&Course> {
        match self {
            Self::SmoothCut { course, .. }
            | Self::Wipe {
                wipe: EdgeWipe { course, .. },
            } => Some(course),
            k => k.motion().map(|m| &m.course),
        }
    }

    pub fn course_mut(&mut self) -> Option<&mut Course> {
        match self {
            Self::SmoothCut { course, .. }
            | Self::Wipe {
                wipe: EdgeWipe { course, .. },
            } => Some(course),
            k => k.motion_mut().map(|m| &mut m.course),
        }
    }
}

/// A clip on the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    /// `c<N>`, never reused.
    pub id: String,
    /// Media id.
    pub media: String,
    /// First timeline frame.
    pub start: i64,
    /// Length in frames.
    pub duration: i64,
    /// Source position of the clip's first frame, in project frames from the
    /// media's first video frame.
    pub source_in: i64,
    /// The part of a project frame from `source_in` to the exact source
    /// position of the clip's first frame, from 0 up to 1. A clip that starts
    /// on a frame of media at another frame rate has one. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub phase: f64,
    /// Whether the clip shows video: true on a video track, false on an
    /// audio track.
    pub video: bool,
    /// The sound of a clip on an audio track. A clip on a video track has
    /// none: its sound is a linked clip on an audio track. Left out on a
    /// clip with no sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<ClipAudio>,
    /// Disabled clips are kept but not shown (the D key).
    pub enabled: bool,
    /// Its own name. Left out, it shows the name of its compound clip or of
    /// its media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Effects on its picture, carried from another editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// A generator: a picture made with no file. It has no
    /// media (`media` is empty) and no audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<Generator>,
    /// A title (decision D65): its text drawn on a clear picture of the
    /// timeline's size, on a video track. Its `picture` places that picture
    /// over the tracks below it. It has no media (`media` is empty) and no
    /// audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Title>,
    /// An adjustment clip: it has no media and no sound, and applies its
    /// own picture settings, effects, composition and grade to the tracks
    /// below it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// Where its picture goes over the frame: moved, zoomed, turned,
    /// flipped and cropped. Left out, it fills the frame as it always has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Shared<Picture>>,
    /// The id of a compound clip definition in [`Project::compounds`], or of
    /// a timeline (`t<N>`) for a nested timeline. It is a block with no
    /// media and no audio of its own. On an audio track it stands for the
    /// sound of what it holds (`video` false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// Its speed, when not 100% forward: one speed, or sections between
    /// speed keyframes (decision D48). The clip plays and edits at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// How it makes a frame that falls between two of its source frames:
    /// at a speed change, or where its media's frame rate isn't the
    /// timeline's. Left out at `project`, the Retime Process of the project.
    #[serde(default, skip_serializing_if = "ClipRetime::is_project")]
    pub retime: ClipRetime,
    /// Its own Clip Color (spec §3). Without one it shows its media's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its Render Cache: `on` renders it in both modes. `off` keeps its
    /// slow media and AI Upscale out of both. Left out at `auto`.
    #[serde(default, skip_serializing_if = "ClipCache::is_auto")]
    pub render_cache: ClipCache,
    /// Its link group: the clips with the same number act as one clip in
    /// an edit, as the picture and the sound of one clip. Each clip of a
    /// group moves and trims by the same frames, so a J or L cut stays.
    /// Left out when the clip has no link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    /// The frame where its source started on the timeline (`start` minus
    /// `source_in`) when `clip.link` linked it. The sync offset to the
    /// other clips of the group counts from it. Left out when `clip.link`
    /// did not make the group: then only clips of the same media have an
    /// offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_at: Option<i64>,
    /// The id of its color group (`cg1`). Left out when it is in none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_group: Option<String>,
    /// The angle of its multicam clip that it shows, from 1: the video
    /// track `V<angle>` of the multicam clip for a clip on a video track,
    /// else its audio track `A<angle>`. Left out on a clip that is not of a
    /// multicam clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
    /// The versions of its grade. Left out while it has one version with no
    /// name and no flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<GradeVersions>,
    /// Its takes: it is a take selector, and it shows the take in use. Left
    /// out on a clip that is not a take selector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<Takes>,
    /// Per-clip Camera Raw decode settings. Left out while it follows the
    /// project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_raw: Option<crate::camera_raw::ClipCameraRaw>,
    /// Rendered by an Individual Clips export since its last grade change.
    /// Left out while unrendered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rendered: bool,
    /// When its grade last changed, in milliseconds since 1970 UTC. Left
    /// out before its first grade change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade_modified: Option<u64>,
    /// Embedded 0-based channels that a multicam clip plays on this audio
    /// track. Left out for other clips or when all channels of its angle play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sound_channels: Vec<u32>,
    /// Clip markers on this clip, in project frames from its source start.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
}

/// The takes of a take selector. The clip shows the take in use, with the
/// settings, grade and effects of the clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Takes {
    /// The takes, in the order they were added. The clip it was made from
    /// is take 1.
    pub list: Vec<Take>,
    /// The number of the take in use, from 1.
    pub current: usize,
    /// Ripple Take: the clip is as long as the take in use, and the clips
    /// after it move. Off, the clip is as long as the take in use up to
    /// `length`, and a shorter take leaves a gap. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ripple: bool,
    /// The length of the take selector in frames: the longest that a take
    /// shows with Ripple Take off. A trim of the clip with Ripple Take off
    /// sets it.
    pub length: i64,
    /// The source position after the last frame of the take in use, as
    /// `source_in` of the clip.
    pub out: i64,
    /// The length of the clip after the last take request, in frames. A
    /// clip of another length was trimmed since then.
    pub shown: i64,
}

impl Takes {
    pub fn frames(&self, c: &Clip) -> i64 {
        self.out.max(c.source_in + c.duration) - c.source_in
    }
}

/// A take of a take selector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Take {
    /// Its frames. Left out on the take in use: its frames are the frames
    /// of the clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TakeSource>,
}

/// The frames of a take that is not in use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TakeSource {
    /// Media id. Left out for a compound clip.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media: String,
    /// The id of a compound clip. Left out for media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// Source position of its first frame, as `source_in` of a clip.
    pub source_in: i64,
    /// As `phase` of a clip. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub phase: f64,
    /// Its length in frames: all of it, also where the take selector shows
    /// less.
    pub duration: i64,
    /// An adjustment clip. Left out for other clips.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// The angle of a multicam clip. Left out for other clips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
}

impl TakeSource {
    pub fn of(c: &Clip, duration: i64) -> Self {
        Self {
            media: c.media.clone(),
            compound: c.compound.clone(),
            source_in: c.source_in,
            phase: c.phase,
            duration,
            adjustment: c.adjustment,
            angle: c.angle,
        }
    }

    pub fn put(self, c: &mut Clip) {
        c.media = self.media;
        c.compound = self.compound;
        c.source_in = self.source_in;
        c.phase = self.phase;
        c.adjustment = self.adjustment;
        c.angle = self.angle;
    }
}

/// The versions of the grade of a clip. The clip uses one of its local
/// versions or one of the remote versions of its media.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeVersions {
    /// The local versions, the default version first. While the clip uses a
    /// local version, there is one at least.
    pub local: Vec<GradeVersion>,
    /// The number of the version in use, from 1.
    pub current: usize,
    /// The version in use is a remote version of the media of the clip.
    /// Left out while it is a local version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote: bool,
}

/// A kind of grade version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    /// A version of one clip.
    Local,
    /// A version of a media item, which its clips share.
    Remote,
}

impl GradeVersions {
    pub fn grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        self.local.iter_mut().filter_map(|v| v.grade.as_mut())
    }
}

/// A version of the grade of a clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeVersion {
    /// The name. Left out with no name: the version shows `Version` and its
    /// number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The grade. Left out at its usual value. The local version in use
    /// also leaves it out: its grade is the grade of the picture of the
    /// clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// Render Disabled: Commercial Workflow leaves this version out. Left
    /// out while off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_disabled: bool,
    /// Enable Flat Pass: with `video.flat_pass` `clip`, a clip renders with
    /// no grade while it uses this version. Left out while off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flat_pass: bool,
}

impl GradeVersion {
    pub fn shown(&self, number: usize) -> String {
        match self.name.is_empty() {
            true => format!("Version {number}"),
            false => self.name.clone(),
        }
    }
}

/// The motion path of a pattern of a tracker: where its thing is on the
/// frames of the clip's file. A path that `motion.track` made holds its
/// place: before its first sample and after its last, the area is where that
/// sample puts it. Another path lasts from its first sample to its last:
/// before and after them it has no area. Between two samples the area moves
/// in a straight line, or along its `bends` at an even speed.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct MotionPath {
    /// The kind of thing that `motion.find` found for this path. Left out on
    /// a path that it did not make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// On, `motion.track` made this path. It then holds its first and its
    /// last place. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tracked: bool,
    /// The area on frames of the file: at least one sample, one for a
    /// frame, in the order of the frames.
    pub samples: Arc<Vec<PathSample>>,
    /// The parts of the path that `motion.track` found, each its first and
    /// its last frame of the file, in the order of the frames. Each frame in
    /// them is a point of the path, and each end has a sample. Left out when
    /// it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<[i64; 2]>,
    /// Points with no frame in the gaps between the points of the path, in
    /// the order of the path. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bends: Vec<PathBend>,
}

impl PartialEq for MotionPath {
    fn eq(&self, other: &Self) -> bool {
        self.subject == other.subject
            && self.tracked == other.tracked
            && (Arc::ptr_eq(&self.samples, &other.samples) || self.samples == other.samples)
            && self.tracks == other.tracks
            && self.bends == other.bends
    }
}

impl std::fmt::Debug for MotionPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MotionPath")
            .field("subject", &self.subject)
            .field("tracked", &self.tracked)
            .field("samples", &self.samples.len())
            .field("tracks", &self.tracks.len())
            .field("bends", &self.bends.len())
            .finish()
    }
}

pub(crate) fn is_zero_pair(p: &[f64; 2]) -> bool {
    *p == [0.0, 0.0]
}

fn middle_pair() -> [f64; 2] {
    Picture::MIDDLE
}

fn is_middle_pair(p: &[f64; 2]) -> bool {
    *p == Picture::MIDDLE
}

fn mask_size() -> [f64; 2] {
    EffectMask::SIZE
}

fn is_mask_size(p: &[f64; 2]) -> bool {
    *p == EffectMask::SIZE
}

fn mask_soft() -> f64 {
    EffectMask::SOFT
}

fn is_mask_soft(s: &f64) -> bool {
    *s == EffectMask::SOFT
}

/// A tracked motion path on a clip that a title, an overlay clip, an effect
/// mask or a grade window follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathFollow {
    /// Off, the follow stays and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The id of the clip whose tracker holds the path.
    pub clip: String,
    /// The name of the Tracker node in that clip's composition.
    pub node: String,
    /// The number of the pattern in the tracker, from 1.
    pub pattern: u32,
    /// Follow the center of the path across and down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub position: bool,
    /// Follow the change of size of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scale: bool,
    /// Follow the change of rotation of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rotation: bool,
    /// Move from the path's position on `reference` instead of pinning the
    /// middle to the path. Usual: off on a clip, title or effect mask, on on a
    /// grade window.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
    /// Shift from the followed position, `[x, y]` as fractions of the timeline
    /// frame, Y down. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub offset: [f64; 2],
    /// Timeline frame where `scale`, `rotation` and `relative` position match
    /// the follower's own values. Left out, the follower's first frame (or the
    /// path's first frame on a timeline grade).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<i64>,
}

impl PathFollow {
    pub fn new(clip: String, node: String, pattern: u32) -> Self {
        Self {
            on: true,
            clip,
            node,
            pattern,
            position: true,
            scale: false,
            rotation: false,
            relative: false,
            offset: [0.0, 0.0],
            reference: None,
        }
    }

    pub fn active(&self) -> bool {
        self.on && (self.position || self.scale || self.rotation || self.offset != [0.0, 0.0])
    }
}

/// The ways that `motion.track` goes from its first frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackWay {
    /// Forward, then backward from the same frame.
    #[default]
    Both,
    /// Only forward.
    Forward,
    /// Only backward.
    Backward,
}

impl TrackWay {
    pub fn backward(self) -> bool {
        self != Self::Forward
    }

    pub fn forward(self) -> bool {
        self != Self::Backward
    }
}

/// A kind of move that a track of a window finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowFind {
    /// The move to the left and to the right.
    Pan,
    /// The move up and down.
    Tilt,
    /// The change of size.
    Zoom,
    /// The turn.
    Rotate,
    /// The change of perspective of a plane that turns in depth.
    Perspective,
}

impl WindowFind {
    pub const ALL: [Self; 5] = [
        Self::Pan,
        Self::Tilt,
        Self::Zoom,
        Self::Rotate,
        Self::Perspective,
    ];
}

/// A kind of thing that `motion.find` finds in a picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// The faces of people. A small neural network (YuNet) on the CPU finds
    /// them. Its file (233 kB) downloads at its first use. The `slow` model
    /// is a larger network on the GPU.
    #[default]
    Face,
    /// Lines of text: signs, captions, documents and screens. A small
    /// neural network (PP-OCRv5) on the CPU finds them. Its file (4.8 MB)
    /// downloads at its first use.
    Text,
    /// People. The area of a person is the box around all of the person
    /// that shows. A neural network (YOLOX-S) on the CPU finds them. Its
    /// file (35.9 MB) downloads at its first use.
    Person,
    /// Vehicles: bicycles, cars, motorcycles, buses, trains and trucks. The
    /// neural network of `person` finds them, from the same file.
    Vehicle,
}

impl Subject {
    pub const ALL: [Self; 4] = [Self::Face, Self::Text, Self::Person, Self::Vehicle];

    pub fn name(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Text => "text",
            Self::Person => "person",
            Self::Vehicle => "vehicle",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Text => "Text",
            Self::Person => "Person",
            Self::Vehicle => "Vehicle",
        }
    }

    pub fn many(self) -> &'static str {
        match self {
            Self::Face => "Faces",
            Self::Text => "Text",
            Self::Person => "People",
            Self::Vehicle => "Vehicles",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// The neural network that `motion.find` uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindModel {
    /// The small network of the subject, on the CPU.
    #[default]
    Fast,
    /// For `face` only: a larger network (RetinaFace with a ResNet-34) on
    /// the GPU. Its file (88.5 MB) downloads at its first use.
    Slow,
}

impl FindModel {
    pub const ALL: [Self; 2] = [Self::Fast, Self::Slow];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Slow => "slow",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Slow => "Slow",
        }
    }

    pub fn finds(self, subject: Subject) -> bool {
        self == Self::Fast || subject == Subject::Face
    }

    pub fn for_subject(self, subject: Subject) -> Self {
        if self.finds(subject) {
            self
        } else {
            Self::Fast
        }
    }
}

/// A point of a motion path with no frame, in a gap between two points of
/// the path. The points are the samples and the frames that a track found.
/// The middle of the area on the frames of the
/// gap goes at an even speed along the lines from the first sample through
/// the bends of the gap to the second sample. The size and the turn of the
/// area change in a straight line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathBend {
    /// The frame of the sample at the start of the gap.
    pub after: i64,
    /// The frame of the sample at the end of the gap.
    pub before: i64,
    /// The point, `[x, y]` as fractions of the source picture from its top
    /// left, each from -10 to 10.
    pub center: [f64; 2],
}

/// The area of a motion path on one frame of the clip's file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathSample {
    /// The frame of the file, at the frame rate of the file. It counts from
    /// the frame where a clip's `source_in` counts from. When the file has
    /// the frame rate of the timeline, it is the source frame.
    pub frame: i64,
    /// The middle of the area, `[x, y]` as fractions of the source picture
    /// from its top left, each from -10 to 10.
    pub center: [f64; 2],
    /// The width and the height of the area, as fractions of the source
    /// picture, each from 0 to 10. A point has no size: `[0, 0]`.
    pub size: [f64; 2],
    /// Degrees the area is turned counterclockwise, from -100000 to 100000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Kept(Arc<serde_json::Value>);

impl Kept {
    pub fn make_mut(&mut self) -> &mut serde_json::Value {
        Arc::make_mut(&mut self.0)
    }

    pub fn into_value(self) -> serde_json::Value {
        Arc::try_unwrap(self.0).unwrap_or_else(|shared| (*shared).clone())
    }
}

impl std::ops::Deref for Kept {
    type Target = serde_json::Value;
    fn deref(&self) -> &serde_json::Value {
        &self.0
    }
}

impl From<serde_json::Value> for Kept {
    fn from(v: serde_json::Value) -> Self {
        Self(Arc::new(v))
    }
}

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl Serialize for Kept {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Kept {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::Value::deserialize(d).map(Self::from)
    }
}

impl JsonSchema for Kept {
    fn inline_schema() -> bool {
        serde_json::Value::inline_schema()
    }
    fn schema_name() -> Cow<'static, str> {
        serde_json::Value::schema_name()
    }
    fn schema_id() -> Cow<'static, str> {
        serde_json::Value::schema_id()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        serde_json::Value::json_schema(generator)
    }
}

/// Retime Process: how a clip makes a frame that falls between two of its
/// source frames.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Retime {
    /// The source frame that the frame falls in.
    #[default]
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// A neural network (RIFE 4.25) on the GPU makes the frame from the
    /// motion between the two source frames. Its weights (25 MB) download at
    /// their first use.
    AiFast,
    /// A larger neural network (EMA-VFI) on the GPU, as AI Fast: slower, and
    /// nearer to the real frames. Its weights (264 MB) download at their
    /// first use.
    AiSlow,
    /// The frame rate conversion of macOS (VideoToolbox) makes the frame
    /// from the motion between the two source frames. It is on macOS only,
    /// where the app calls it AI, and where AI Fast and AI Slow are off.
    Macos,
}

impl Retime {
    pub const ALL: [Retime; 5] = [
        Retime::Nearest,
        Retime::FrameBlend,
        Retime::AiFast,
        Retime::AiSlow,
        Retime::Macos,
    ];

    pub fn is_nearest(&self) -> bool {
        *self == Retime::Nearest
    }

    pub fn ai(&self) -> bool {
        matches!(self, Retime::AiFast | Retime::AiSlow | Retime::Macos)
    }

    #[cfg(target_os = "macos")]
    pub fn ai_here() -> Self {
        Retime::Macos
    }

    #[cfg(not(target_os = "macos"))]
    pub fn ai_here() -> Self {
        Retime::AiFast
    }

    pub fn title(&self) -> &'static str {
        match self {
            Retime::Nearest => "Nearest",
            Retime::FrameBlend => "Frame Blend",
            Retime::AiFast => "AI Fast",
            Retime::AiSlow => "AI Slow",
            Retime::Macos => "AI",
        }
    }
}

/// A clip's Retime Process: the project's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipRetime {
    /// The Retime Process of the project settings.
    #[default]
    Project,
    /// The source frame that the frame falls in.
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// RIFE 4.25 on the GPU: off on macOS.
    AiFast,
    /// EMA-VFI on the GPU: off on macOS.
    AiSlow,
    /// The frame rate conversion of macOS: on macOS only.
    Macos,
}

impl ClipRetime {
    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn process(self) -> Option<Retime> {
        match self {
            Self::Project => None,
            Self::Nearest => Some(Retime::Nearest),
            Self::FrameBlend => Some(Retime::FrameBlend),
            Self::AiFast => Some(Retime::AiFast),
            Self::AiSlow => Some(Retime::AiSlow),
            Self::Macos => Some(Retime::Macos),
        }
    }

    pub fn title(&self) -> &'static str {
        self.process().map_or("Project Settings", |r| r.title())
    }
}

/// The project's Retime Process, for the clips that follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRetime {
    /// The AI of the computer that plays or exports for slow motion: the
    /// frame rate conversion of macOS on macOS, AI Fast elsewhere. Nearest
    /// for the rest: other speeds and other frame rates.
    #[default]
    Auto,
    /// The source frame that the frame falls in.
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// RIFE 4.25 on the GPU: off on macOS.
    AiFast,
    /// EMA-VFI on the GPU: off on macOS.
    AiSlow,
    /// The frame rate conversion of macOS: on macOS only.
    Macos,
}

impl ProjectRetime {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn process(self) -> Option<Retime> {
        match self {
            Self::Auto => None,
            Self::Nearest => Some(Retime::Nearest),
            Self::FrameBlend => Some(Retime::FrameBlend),
            Self::AiFast => Some(Retime::AiFast),
            Self::AiSlow => Some(Retime::AiSlow),
            Self::Macos => Some(Retime::Macos),
        }
    }

    pub fn title(&self) -> &'static str {
        self.process().map_or("Auto", |r| r.title())
    }
}

/// How a picture of another size than the frame goes into the frame. Each
/// way keeps the middle of the picture on the middle of the frame, and
/// rounds no size or place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// At its own size: one pixel of its media on one pixel of the frame.
    /// A smaller picture leaves bars around it, and a larger one is cut.
    Crop,
    /// As large as fits in the frame, the same on both axes. A picture of
    /// another shape leaves bars.
    #[default]
    Fit,
    /// As small as covers the frame, the same on both axes. A picture of
    /// another shape is cut.
    Fill,
    /// The width of the frame across and its height down.
    Stretch,
}

impl Scaling {
    pub const ALL: [Self; 4] = [Self::Crop, Self::Fit, Self::Fill, Self::Stretch];

    pub fn is_fit(&self) -> bool {
        *self == Self::Fit
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Crop => "Center Crop with No Resizing",
            Self::Fit => "Scale Entire Image to Fit",
            Self::Fill => "Scale Full Frame with Crop",
            Self::Stretch => "Stretch Frame to All Corners",
        }
    }
}

/// A clip's scaling: the timeline's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipScaling {
    /// The scaling of the timeline settings.
    #[default]
    Project,
    Crop,
    Fit,
    Fill,
    Stretch,
}

impl ClipScaling {
    pub const ALL: [Self; 5] = [
        Self::Project,
        Self::Crop,
        Self::Fit,
        Self::Fill,
        Self::Stretch,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn own(self) -> Option<Scaling> {
        match self {
            Self::Project => None,
            Self::Crop => Some(Scaling::Crop),
            Self::Fit => Some(Scaling::Fit),
            Self::Fill => Some(Scaling::Fill),
            Self::Stretch => Some(Scaling::Stretch),
        }
    }

    pub fn of(s: Scaling) -> Self {
        match s {
            Scaling::Crop => Self::Crop,
            Scaling::Fit => Self::Fit,
            Scaling::Fill => Self::Fill,
            Scaling::Stretch => Self::Stretch,
        }
    }

    pub fn or(self, timeline: Scaling) -> Scaling {
        self.own().unwrap_or(timeline)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Project Settings",
            Self::Crop => "Crop",
            Self::Fit => "Fit",
            Self::Fill => "Fill",
            Self::Stretch => "Stretch",
        }
    }
}

/// The resampling filter used when scaling, rotating or shifting a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResizeFilter {
    /// Sixteen-tap Hann-windowed sinc interpolated at half pixels.
    #[default]
    Sharper,
    /// Mitchell-Netravali cubic filter (B=1/3, C=1/3).
    Smoother,
    /// Catmull-Rom cubic filter (B=0, C=1/2).
    Bicubic,
    /// Linear triangle filter.
    Bilinear,
    /// Box averaging filter.
    Box,
    /// Three-lobe Lanczos filter.
    Lanczos,
    /// Mitchell-Netravali cubic filter (B=1/3, C=1/3).
    Mitchell,
    /// Nearest-neighbor box filter.
    NearestNeighbor,
    /// Quadratic B-spline filter.
    Quadratic,
    /// Four-lobe Hann-windowed sinc filter.
    Sinc,
}

impl ResizeFilter {
    pub const ALL: [Self; 10] = [
        Self::Sharper,
        Self::Smoother,
        Self::Bicubic,
        Self::Bilinear,
        Self::Box,
        Self::Lanczos,
        Self::Mitchell,
        Self::NearestNeighbor,
        Self::Quadratic,
        Self::Sinc,
    ];

    pub fn is_sharper(&self) -> bool {
        *self == Self::Sharper
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sharper => "Sharper",
            Self::Smoother => "Smoother",
            Self::Bicubic => "Bicubic",
            Self::Bilinear => "Bilinear",
            Self::Box => "Box",
            Self::Lanczos => "Lanczos",
            Self::Mitchell => "Mitchell",
            Self::NearestNeighbor => "Nearest Neighbor",
            Self::Quadratic => "Quadratic",
            Self::Sinc => "Sinc",
        }
    }
}

/// A clip's resize filter: the timeline's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipResizeFilter {
    /// The resize filter of the timeline settings.
    #[default]
    Project,
    Sharper,
    Smoother,
    Bicubic,
    Bilinear,
    Box,
    Lanczos,
    Mitchell,
    NearestNeighbor,
    Quadratic,
    Sinc,
}

impl ClipResizeFilter {
    pub const ALL: [Self; 11] = [
        Self::Project,
        Self::Sharper,
        Self::Smoother,
        Self::Bicubic,
        Self::Bilinear,
        Self::Box,
        Self::Lanczos,
        Self::Mitchell,
        Self::NearestNeighbor,
        Self::Quadratic,
        Self::Sinc,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn own(self) -> Option<ResizeFilter> {
        match self {
            Self::Project => None,
            Self::Sharper => Some(ResizeFilter::Sharper),
            Self::Smoother => Some(ResizeFilter::Smoother),
            Self::Bicubic => Some(ResizeFilter::Bicubic),
            Self::Bilinear => Some(ResizeFilter::Bilinear),
            Self::Box => Some(ResizeFilter::Box),
            Self::Lanczos => Some(ResizeFilter::Lanczos),
            Self::Mitchell => Some(ResizeFilter::Mitchell),
            Self::NearestNeighbor => Some(ResizeFilter::NearestNeighbor),
            Self::Quadratic => Some(ResizeFilter::Quadratic),
            Self::Sinc => Some(ResizeFilter::Sinc),
        }
    }

    pub fn of(f: ResizeFilter) -> Self {
        match f {
            ResizeFilter::Sharper => Self::Sharper,
            ResizeFilter::Smoother => Self::Smoother,
            ResizeFilter::Bicubic => Self::Bicubic,
            ResizeFilter::Bilinear => Self::Bilinear,
            ResizeFilter::Box => Self::Box,
            ResizeFilter::Lanczos => Self::Lanczos,
            ResizeFilter::Mitchell => Self::Mitchell,
            ResizeFilter::NearestNeighbor => Self::NearestNeighbor,
            ResizeFilter::Quadratic => Self::Quadratic,
            ResizeFilter::Sinc => Self::Sinc,
        }
    }

    pub fn or(self, timeline: ResizeFilter) -> ResizeFilter {
        self.own().unwrap_or(timeline)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Project Settings",
            _ => self.own().map_or("Project Settings", ResizeFilter::title),
        }
    }
}

/// A clip's speed (decision D48): sections that each play at one speed,
/// on the clip's retimed source. A speed keyframe starts each section
/// after the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Speed {
    /// The sections in order. A speed keyframe starts each one after the
    /// first.
    /// The first also covers the frames before it, and the last the frames
    /// after it.
    pub sections: Arc<[Section]>,
    /// Frames of the retimed source before the clip's first frame: the
    /// parts a split or trim leaves show the frames they showed.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub skip: i64,
    /// The OTIO time effect as read from another editor's file, written back
    /// while the clip keeps the speed that it gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Kept>,
}

/// A section of a clip's speed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    /// Its first frame on the retimed source.
    pub at: i64,
    /// The source position there, in source frames from the section list's
    /// source 0.
    pub from: f64,
    /// Source frames for each frame: 2.0 twice as fast, 0.5 half, -1.0
    /// backward, 0 a freeze frame.
    pub speed: f64,
    /// The ease of the speed keyframe at `at`: the frames before and after
    /// it in which the speed changes on a curve. Left out, the speed
    /// changes at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<[f64; 2]>,
}

fn is_zero_frames(n: &i64) -> bool {
    *n == 0
}

impl Speed {
    pub const RANGE: std::ops::RangeInclusive<f64> = 0.0001..=1000.0;

    pub fn freezes(speed: f64) -> bool {
        (0.0..*Self::RANGE.start()).contains(&speed)
    }

    pub fn percent(speed: f64) -> f64 {
        let percent = speed * 100.0;
        let places = if percent.abs() < 1.0 { 100.0 } else { 1.0 };
        (percent * places).round() / places
    }

    pub fn constant(speed: f64) -> Self {
        Self {
            sections: Arc::from([Section {
                at: 0,
                from: 0.0,
                speed,
                ease: None,
            }]),
            skip: 0,
            effect: None,
        }
    }

    pub fn scalar(&self) -> Option<f64> {
        match &*self.sections {
            [one] => Some(one.speed),
            _ => None,
        }
    }

    pub fn keyframes(&self) -> Vec<Keyframe> {
        self.sections
            .iter()
            .skip(1)
            .map(|s| Keyframe {
                frame: s.at,
                value: s.speed,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            })
            .collect()
    }

    pub fn label(&self) -> String {
        match self.scalar() {
            Some(0.0) => "freeze".to_string(),
            Some(x) => format!("{}%", (x * 100.0).round()),
            None => "ramp".to_string(),
        }
    }
}

/// A kind of generator that vidcut draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorKind {
    SolidColor,
    FourColorGradient,
    #[serde(rename = "10_step")]
    TenStep,
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    GreyScale,
    YcbcrRamp,
    EbuColorBar,
    SmpteColorBar,
    Bt2111HlgNarrow,
    Bt2111PqFull,
    Bt2111PqNarrow,
    Window,
}

/// The Level of an EBU Color Bar: the percent of its colored bars, `75` or
/// `100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum EbuLevel {
    #[default]
    #[serde(rename = "75")]
    Percent75,
    #[serde(rename = "100")]
    Percent100,
}

impl EbuLevel {
    pub const ALL: [Self; 2] = [Self::Percent75, Self::Percent100];
}

/// A picture that a rule draws from the size of the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Chart {
    #[serde(rename = "10_step")]
    TenStep,
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    GreyScale,
    YcbcrRamp,
    EbuColorBar(EbuLevel),
    SmpteColorBar,
    Bt2111HlgNarrow,
    Bt2111PqFull,
    Bt2111PqNarrow,
    Window,
}

/// A Four Color Gradient: the colors of its corners and the center where they
/// meet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Gradient {
    /// Center X: -1 is the left edge, 0 the middle and 1 the right edge.
    /// `center_x_keys` replace it while they are there.
    pub center_x: f64,
    /// The keyframes of Center X, on the source frames of the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_x_keys: Vec<Keyframe>,
    /// Center Y: -1 is the top edge, 0 the middle and 1 the bottom edge.
    /// `center_y_keys` replace it while they are there.
    pub center_y: f64,
    /// The keyframes of Center Y, on the source frames of the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_y_keys: Vec<Keyframe>,
    /// The upper left color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub upper_left: [u8; 3],
    /// The upper right color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub upper_right: [u8; 3],
    /// The lower left color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub lower_left: [u8; 3],
    /// The lower right color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub lower_right: [u8; 3],
}

/// What a generator makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Generator {
    /// One color over the whole picture.
    SolidColor {
        /// `#rrggbb`.
        #[serde(with = "hex_rgb")]
        #[schemars(with = "String")]
        color: [u8; 3],
    },
    /// Four colors that mix from the corners of the picture.
    FourColorGradient(Gradient),
    /// Eleven grey bars, from black to white.
    #[serde(rename = "10_step")]
    TenStep,
    /// Eight grey steps, from black to white.
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    /// A grey ramp, from black at the left to white at the right.
    GreyScale,
    /// A ramp in each color channel, across the picture.
    YcbcrRamp,
    /// Eight bars: white, six colors at the `level`, and black.
    EbuColorBar { level: EbuLevel },
    /// Seven bars at 75%, with a row of reversed bars, a ramp and a row with
    /// white and near-black patches under them.
    SmpteColorBar,
    /// The BT.2111 bars, in the narrow-range code values of HLG.
    Bt2111HlgNarrow,
    /// The BT.2111 bars, in the full-range code values of PQ.
    Bt2111PqFull,
    /// The BT.2111 bars, in the narrow-range code values of PQ.
    Bt2111PqNarrow,
    /// A white box over the middle half of the width and the height, on black.
    Window,
    /// A generator, a title or a clip with no media from another editor's
    /// file that vidcut doesn't draw: a block that plays as a
    /// gap. On an audio track, a clip with no media stands for its sound
    /// (`video` false).
    Carried {
        /// The OTIO media reference as read: a `GeneratorReference`, or a
        /// `MissingReference` for a clip with no media. The `vidcut` metadata
        /// of a `MissingReference` holds the `channels` of its sound and the
        /// `link` group of the file.
        reference: Kept,
    },
}

impl Generator {
    pub const SOLID_COLOR: &str = "Solid Color";
    pub const FOUR_COLOR_GRADIENT: &str = "Four Color Gradient";
    pub const TEN_STEP: &str = "10 Step";
    pub const HUNDRED_MV_STEPS: &str = "100mV Steps";
    pub const GREY_SCALE: &str = "Grey Scale";
    pub const YCBCR_RAMP: &str = "YCbCr Ramp";
    pub const EBU_COLOR_BAR: &str = "EBU Color Bar";
    pub const SMPTE_COLOR_BAR: &str = "SMPTE Color Bar";
    pub const BT2111_HLG_NARROW: &str = "BT.2111 Color Bar HLG Narrow";
    pub const BT2111_PQ_FULL: &str = "BT.2111 Color Bar PQ Full";
    pub const BT2111_PQ_NARROW: &str = "BT.2111 Color Bar PQ Narrow";
    pub const WINDOW: &str = "Window";

    pub fn draws(&self) -> bool {
        !matches!(self, Self::Carried { .. })
    }

    pub fn chart(&self) -> Option<Chart> {
        match self {
            Self::TenStep => Some(Chart::TenStep),
            Self::HundredMvSteps => Some(Chart::HundredMvSteps),
            Self::GreyScale => Some(Chart::GreyScale),
            Self::YcbcrRamp => Some(Chart::YcbcrRamp),
            Self::EbuColorBar { level } => Some(Chart::EbuColorBar(*level)),
            Self::SmpteColorBar => Some(Chart::SmpteColorBar),
            Self::Bt2111HlgNarrow => Some(Chart::Bt2111HlgNarrow),
            Self::Bt2111PqFull => Some(Chart::Bt2111PqFull),
            Self::Bt2111PqNarrow => Some(Chart::Bt2111PqNarrow),
            Self::Window => Some(Chart::Window),
            Self::SolidColor { .. } | Self::FourColorGradient(_) | Self::Carried { .. } => None,
        }
    }

    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Carried { reference }
            if reference["OTIO_SCHEMA"]
                .as_str()
                .is_some_and(|s| s.starts_with("MissingReference")))
    }
}

/// A title: text drawn on a clear picture of the timeline's size (decision
/// D65). A field left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Title {
    /// `text`, one block of text, `lower_third`, two lines at the bottom
    /// of the title-safe area, or `scroll`, lines that rise from below the
    /// picture to above it over the clip.
    #[serde(default, skip_serializing_if = "TitleKind::is_text")]
    pub kind: TitleKind,
    /// How it lines up: `left`, `middle` or `right`. On a `text` title, this
    /// sets each line in the block, which is as wide as its widest line.
    /// Usual: middle for a `text` title, left for a lower third and a scroll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TitleAlign>,
    /// The point that goes to its `position`: `top_left`, `top`, `top_right`,
    /// `left`, `middle`, `right`, `bottom_left`, `bottom` or `bottom_right`.
    /// On a `text` title, a point of its block. Usual: `middle`. On a lower
    /// third, a point of its lower line. Usual: the end of the line's top edge
    /// by `align`. On a scroll, a point of a text box as wide as the picture.
    /// Usual: `middle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
    /// Its lines, separated by `\n`: two at most for a lower third. `<b>`,
    /// `<i>`, `<u>`, `<o>` (a line over), `<s>` (a line through), `<sup>`,
    /// `<sub>` and `<font color="…" face="…" size="…" spacing="…"
    /// tracking="…" case="…">` style the words between them apart from the
    /// rest, `size` a fraction of the picture height like the style's, `spacing`
    /// the line spacing of their line, `tracking` and `case` like the style's;
    /// `&lt;`, `&gt;` and `&amp;` stand for `<`, `>` and `&`.
    pub text: String,
    #[serde(default, skip_serializing_if = "TitleStyle::is_empty")]
    pub style: TitleStyle,
    /// Where it goes, as fractions of the picture's width and height from
    /// its top left, from -4 to 4 across and from -3 to 5 down: the `anchor`
    /// of a `text` title's block (usual: `[0.5, 0.5]`), the `anchor` of a lower
    /// third's lower line (usual: 10%, 50% or 90% across by its `align` and
    /// 78% down: `[0.1, 0.78]`, `[0.5, 0.78]` and `[0.9, 0.78]`). A scroll's
    /// `x` is where its lines' left edge, middle or right edge goes by its
    /// `align` (usual: 1%, 50% or 99% across), with an `anchor` in the middle
    /// column; its `y` moves only a `shape`. With `position_keys`, the place
    /// at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// Position keyframes, one for X and Y, on the clip's source frames.
    /// `value` is X. `position_y` is Y, one number for each keyframe, in the
    /// same order. Their own `in_handle` and `out_handle` stay empty:
    /// `position_handles` bends the path. Left out when the position has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    /// Y of each `position_keys` entry. Left out with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y: Vec<f64>,
    /// The handles of the `position_keys` that have any, in order of frame.
    /// `keyframes.set` with `ease` or an OTIO import gives them. A scroll has
    /// none. Left out when no keyframe has a handle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_handles: Vec<PositionHandles>,
    /// How much larger its text is drawn across and down, `[x, y]`, each
    /// from 1/4 to 4, about the `position` of a `text` title or a lower
    /// third's line; a scroll has none. Usual: `[1, 1]`. With `zoom_keys`,
    /// the zoom at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    /// Zoom keyframes, one for X and Y, on the clip's source frames. `value`
    /// is X. `zoom_y` is Y, one number for each keyframe, in the same order.
    /// A handle value moves X. Y keeps the handle frames and a value offset
    /// of 0. Left out when the zoom has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    /// Y of each `zoom_keys` entry. Left out with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y: Vec<f64>,
    /// The Zoom link: `false` when it is off. Off, Zoom X and Zoom Y change
    /// apart in the Title section. Left out when on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    /// Degrees it is turned counterclockwise, with its background and
    /// shadow, about the same point as `zoom`. Usual: 0. With
    /// `rotation_keys`, the angle at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// Rotation keyframes, on the clip's source frames. Left out when the
    /// rotation has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
    /// A lower third's upper line, when it goes apart from the lower line.
    /// `position`, `zoom`, `zoom_link` and `rotation` and their keyframes
    /// above are then the lower line's alone. `anchor` above is always the lower line's. Left
    /// out when the two lines go together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<TitleLine>,
    /// Keyframes of the text style, the shadow and the background, on the
    /// clip's source frames, one entry for each value with keyframes, sorted
    /// by value: `shadow_offset`, `shadow_blur`, `shadow_opacity`,
    /// `background_outline_width`, `background_width`, `background_height`,
    /// `background_corner_radius`, `background_center`, `background_opacity`,
    /// `text_size`, `text_tracking`, `text_line_spacing` and
    /// `text_outline_size`. Their numbers are those of `style`. A value of
    /// the shadow or the background takes keyframes only while `style` has
    /// its part: `shadow`, `background` or `shape`. A scroll takes none on
    /// its tracking and line spacing. With keyframes, the value at a frame is
    /// that curve. A lower third keeps them for its whole title. Left out
    /// when no value has keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// One line of a lower third: `upper` or `lower`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LowerThirdLine {
    Upper,
    Lower,
}

/// The place, anchor, zoom and rotation of a lower third's upper line. The
/// fields work as the title's fields with the same names. `position` is this
/// line's `anchor`, and `zoom` and `rotation` work about it. The usual `anchor`
/// is the left, middle or right end of this line's bottom edge, by the title's
/// `align`. With no `upper`, this point is 2% of the picture height below the
/// lower line's point.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TitleLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_handles: Vec<PositionHandles>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlePart {
    Whole,
    Shape,
    Backing,
    Upper,
    Lower,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBlock {
    pub part: TitlePart,
    pub anchor: [f64; 2],
    pub pivot: [f64; 2],
    pub edge: f64,
    pub zoom: [f64; 2],
    pub turn: f64,
}

impl TitleBlock {
    pub fn stretch(&self) -> f64 {
        self.zoom[0] / self.zoom[1]
    }
}

/// The handles of one position keyframe of a title, as fractions of the
/// picture from that keyframe, `[x, y]`. Between two keyframes the title
/// moves on a cubic path. Its inner points are the first keyframe plus its
/// `out_handle` and the second keyframe plus its `in_handle`. The title moves
/// at one speed along the path, with the length in fractions of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PositionHandles {
    /// The source frame of the keyframe in `position_keys`.
    pub frame: i64,
    /// The handle toward the keyframe before it. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<[f64; 2]>,
    /// The handle toward the keyframe after it. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<[f64; 2]>,
}

/// What kind of title: one block of text, a lower third, or a scroll.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleKind {
    #[default]
    Text,
    LowerThird,
    Scroll,
}

impl TitleKind {
    pub fn is_text(&self) -> bool {
        *self == Self::Text
    }
}

/// How a title's lines line up. It also sets where a lower third sits at the
/// bottom of the title-safe area, and a scroll across the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TitleAlign {
    #[default]
    Left,
    Middle,
    Right,
}

impl TitleAlign {
    pub fn fraction(self) -> f64 {
        match self {
            Self::Left => 0.0,
            Self::Middle => 0.5,
            Self::Right => 1.0,
        }
    }
}

/// The point of a title's or a subtitle's text that goes to its position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    #[default]
    Middle,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl TitleAnchor {
    pub fn fractions(self) -> [f64; 2] {
        let across = match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => 0.0,
            Self::Top | Self::Middle | Self::Bottom => 0.5,
            Self::TopRight | Self::Right | Self::BottomRight => 1.0,
        };
        let down = match self {
            Self::TopLeft | Self::Top | Self::TopRight => 0.0,
            Self::Left | Self::Middle | Self::Right => 0.5,
            Self::BottomLeft | Self::Bottom | Self::BottomRight => 1.0,
        };
        [across, down]
    }

    pub fn at([across, down]: [f64; 2]) -> Self {
        const ALL: [[TitleAnchor; 3]; 3] = [
            [
                TitleAnchor::TopLeft,
                TitleAnchor::Top,
                TitleAnchor::TopRight,
            ],
            [TitleAnchor::Left, TitleAnchor::Middle, TitleAnchor::Right],
            [
                TitleAnchor::BottomLeft,
                TitleAnchor::Bottom,
                TitleAnchor::BottomRight,
            ],
        ];
        let index = |v: f64| ((v * 2.0).round() as usize).min(2);
        ALL[index(down)][index(across)]
    }
}

/// How a title looks. A field left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct TitleStyle {
    /// Font family, used when that font is installed. Usual: the burned-in
    /// subtitles' font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Text height as a fraction of the picture height, from 1/1080 to
    /// 4096/1080. Usual: 96/1080 for `text`, 108 pixels of the timeline for
    /// `scroll` at any timeline height, and for a `lower_third` 76/1080 on its
    /// lower line and 48/1080 on its upper line.
    /// A size set here goes on both lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// For a `scroll`, `size` is in points rather than pixels: glyphs draw at
    /// `size * 4/3` rounded to whole pixels, line distance uses `size`, and
    /// frame `-1` places the top of the first line's em box at the bottom of
    /// the picture. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub size_in_points: bool,
    /// Pixels of the timeline added below each line, from -4096 to 4096.
    /// Below the last line, it only makes the block taller. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// Space after each letter, from -4096 to 4096. One unit is 1/100 of the
    /// width of the font's letter X, and 1/200 below 0. Usual: 0, and 11 on
    /// the upper line of a lower third.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// How its letters draw: `mixed` (as typed), `upper`, `lower`, `small`
    /// (small letters as small capitals) or `title` (each word starts with a
    /// capital). Usual: `mixed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<TitleCase>,
    /// `#rrggbb`, `#rgb` or a name such as `yellow`. Usual: white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Outline color and width. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<SubtitleOutline>,
    /// A box behind the whole block of text. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SubtitleBackground>,
    /// The size and place of the `background`, which it needs for its color
    /// and opacity. Usual: a box that fits the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<TitleShape>,
    /// A soft copy of the text behind it, over its background. An offset of
    /// 0 draws nothing. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TitleShadow>,
}

/// A title's background at its own size and place. It keeps them for any
/// text and any zoom. It moves and turns with the title's `position` and
/// `rotation`, a lower third's with its lower line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TitleShape {
    /// Its width and height, as fractions of the picture's width and height,
    /// from 0 to 2. A side of 0 draws no box.
    pub size: [f64; 2],
    /// Its middle from the title's `position`, as fractions of the picture,
    /// `[x, y]` to the right and down, from -4 to 4. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The radius of its corners, as a fraction of the picture's height, from
    /// 0 to 1. No radius passes half of a side. Usual: 1/27.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner: Option<f64>,
    /// The color of its outline: `#rrggbb`, `#rgb` or a name. It is not
    /// changed by the background's opacity. Usual: black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_color: Option<String>,
    /// The width of its outline in whole pixels of the timeline, from 0 to
    /// 30. Half of it is outside the box. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_width: Option<u32>,
}

/// A title's drop shadow. A field left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct TitleShadow {
    /// `#rrggbb`, `#rgb` or a name such as `navy`. Usual: black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// From 0 to 1. On a title, it is in steps of 1/100. Usual: 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// `[x, y]`: how far it falls right and down, as fractions of the
    /// picture's width and height, each from -4 to 4. Usual: `[0, 0]`, which
    /// draws no shadow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How soft its edge is, from 1 to 100, where the blur's radius is
    /// about 3% of the picture height. On a title, it is a whole number.
    /// Usual: 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    /// `true` draws no shadow and keeps these values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<bool>,
}

impl TitleShadow {
    pub const OPACITY: f64 = 0.75;
    pub const OFFSET: [f64; 2] = [0.0, 0.0];
    pub const BLUR: f64 = 20.0;
    pub const BLURS: (f64, f64) = (1.0, 100.0);
    pub const BLUR_PER_PICTURE: f64 = 3370.0;

    pub fn is_off(&self) -> bool {
        self.off == Some(true)
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.color.as_deref(), [0, 0, 0])
    }

    pub fn alpha(&self) -> f64 {
        self.opacity.unwrap_or(Self::OPACITY)
    }

    pub fn shift(&self) -> [f64; 2] {
        self.offset.unwrap_or(Self::OFFSET)
    }

    pub fn softness(&self) -> f64 {
        self.blur.unwrap_or(Self::BLUR)
    }
}

impl TitleStyle {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn size_fits(v: f64, most: u32) -> bool {
    v.is_finite() && (1.0 / 1080.0..=f64::from(most) / 1080.0).contains(&v)
}

impl Title {
    pub const MOST_SIZE: u32 = 4096;
    pub const SIZES: (f64, f64) = (1.0 / 1080.0, Self::MOST_SIZE as f64 / 1080.0);
    pub const MOST_SPACING: f64 = 4096.0;
    pub const ZOOM: (f64, f64) = (0.25, 4.0);
    pub const TRACKING_SHARE: f64 = 100.0;
    pub const TRACKING_SHARE_LESS: f64 = 200.0;
    pub const TRACKING_FILE: f64 = 0.85;
    pub const PIXEL_STEPS: f64 = 64.0;
    pub const SHIFTED_SHARE: [f64; 2] = [2.0, 3.0];
    pub const WIDTH_SLACK: f64 = 1e-3;
    pub const BOX_MOST: f64 = 2.0;
    pub const BOX_WIDTH: f64 = 0.9;
    pub const BOX_WHOLE: f64 = 1e-6;
    pub const BOX_CORNER: f64 = 1.0 / 27.0;
    pub const BOX_MOST_OUTLINE: u32 = 30;
    pub const BOX_OPACITY: f64 = 0.5;
    pub const LINE: f64 = 1.31;
    pub const PADDING: f64 = 0.15;
    pub const SAFE: f64 = 0.9;
    pub const LOWER_IN: f64 = 0.1;
    pub const LOWER_DOWN: f64 = 0.78;
    pub const UPPER_DROP: f64 = 0.02;
    pub const SCROLL_IN: f64 = 0.01;
    pub const SCROLL_POINT: f64 = 4.0 / 3.0;
    pub const SCROLL_LEAD: f64 = 10.0;
    pub const SCROLL_SIZE: f64 = 108.0;
    pub const UPPER_SIZE: f64 = 48.0 / 1080.0;
    pub const UPPER_TRACKING: f64 = 11.0;
    pub const ACROSS: (f64, f64) = (-Picture::REACH, Picture::REACH);
    pub const DOWN: (f64, f64) = (1.0 - Picture::REACH, 1.0 + Picture::REACH);

    pub fn spacing_fits(v: f64) -> bool {
        v.is_finite() && v.abs() <= Self::MOST_SPACING
    }

    pub fn places([x, y]: [f64; 2]) -> bool {
        (Self::ACROSS.0..=Self::ACROSS.1).contains(&x) && (Self::DOWN.0..=Self::DOWN.1).contains(&y)
    }

    pub fn new(text: impl Into<String>) -> Self {
        Self {
            kind: TitleKind::Text,
            align: None,
            anchor: None,
            text: text.into(),
            style: TitleStyle::default(),
            position: None,
            position_keys: Vec::new(),
            position_y: Vec::new(),
            position_handles: Vec::new(),
            zoom: None,
            zoom_keys: Vec::new(),
            zoom_y: Vec::new(),
            zoom_link: None,
            rotation: None,
            rotation_keys: Vec::new(),
            upper: None,
            keys: Vec::new(),
        }
    }

    pub fn align(&self) -> TitleAlign {
        match self.kind {
            TitleKind::Text => self.align.unwrap_or(TitleAlign::Middle),
            TitleKind::LowerThird | TitleKind::Scroll => self.align.unwrap_or_default(),
        }
    }

    pub fn usual_position(kind: TitleKind, align: TitleAlign) -> [f64; 2] {
        match (kind, align) {
            (TitleKind::Text, _) => [0.5, 0.5],
            (TitleKind::LowerThird, TitleAlign::Left) => [Self::LOWER_IN, Self::LOWER_DOWN],
            (TitleKind::LowerThird, TitleAlign::Middle) => [0.5, Self::LOWER_DOWN],
            (TitleKind::LowerThird, TitleAlign::Right) => [1.0 - Self::LOWER_IN, Self::LOWER_DOWN],
            (TitleKind::Scroll, TitleAlign::Left) => [Self::SCROLL_IN, 0.5],
            (TitleKind::Scroll, TitleAlign::Middle) => [0.5, 0.5],
            (TitleKind::Scroll, TitleAlign::Right) => [1.0 - Self::SCROLL_IN, 0.5],
        }
    }

    pub fn place(&self) -> [f64; 2] {
        self.position
            .unwrap_or_else(|| Self::usual_position(self.kind, self.align()))
    }

    pub fn usual_anchor(kind: TitleKind, align: TitleAlign, part: TitlePart) -> TitleAnchor {
        match (kind, part, align) {
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Left) => TitleAnchor::BottomLeft,
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Middle) => TitleAnchor::Bottom,
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Right) => {
                TitleAnchor::BottomRight
            }
            (TitleKind::LowerThird, _, TitleAlign::Left) => TitleAnchor::TopLeft,
            (TitleKind::LowerThird, _, TitleAlign::Middle) => TitleAnchor::Top,
            (TitleKind::LowerThird, _, TitleAlign::Right) => TitleAnchor::TopRight,
            (TitleKind::Text | TitleKind::Scroll, _, _) => TitleAnchor::Middle,
        }
    }

    pub fn anchor_of(&self, part: TitlePart) -> [f64; 2] {
        self.anchor
            .unwrap_or_else(|| Self::usual_anchor(self.kind, self.align(), part))
            .fractions()
    }

    pub fn usual_size(kind: TitleKind, timeline_height: u32) -> f64 {
        match kind {
            TitleKind::Text => 96.0 / 1080.0,
            TitleKind::Scroll => Self::SCROLL_SIZE / f64::from(timeline_height.max(1)),
            TitleKind::LowerThird => 76.0 / 1080.0,
        }
    }

    fn usual_upper(&self, text: &str) -> String {
        let size = match self.style.size {
            Some(_) => String::new(),
            None => format!(" size=\"{}\"", Self::UPPER_SIZE),
        };
        let tracking = match self.style.tracking {
            Some(_) => String::new(),
            None => format!(" tracking=\"{}\"", Self::UPPER_TRACKING),
        };
        if size.is_empty() && tracking.is_empty() {
            text.to_string()
        } else {
            format!("<font{size}{tracking}>{text}</font>")
        }
    }

    pub fn sized_text(&self) -> std::borrow::Cow<'_, str> {
        match (self.kind, self.text.split_once('\n')) {
            (TitleKind::LowerThird, Some((upper, lower))) => {
                format!("{}\n{lower}", self.usual_upper(upper)).into()
            }
            _ => self.text.as_str().into(),
        }
    }

    pub fn moves(&self) -> bool {
        self.kind == TitleKind::Scroll
    }

    pub fn text_fraction(&self, timeline_height: u32) -> f64 {
        self.style
            .size
            .unwrap_or(Self::usual_size(self.kind, timeline_height))
    }

    fn tracking_share(tracking: f64) -> f64 {
        if tracking < 0.0 {
            Self::TRACKING_SHARE_LESS
        } else {
            Self::TRACKING_SHARE
        }
    }

    pub fn tracking_pixels(tracking: f64, letter: f64) -> f64 {
        let pixels = tracking * letter / Self::tracking_share(tracking);
        (pixels * Self::PIXEL_STEPS).trunc() / Self::PIXEL_STEPS
    }

    pub fn tracking_from_file(pixels: f64) -> f64 {
        pixels * Self::tracking_share(pixels) / (Self::TRACKING_SHARE * Self::TRACKING_FILE)
    }

    pub fn tracking_to_file(tracking: f64) -> f64 {
        tracking * Self::TRACKING_SHARE * Self::TRACKING_FILE / Self::tracking_share(tracking)
    }

    pub fn scroll_size(text: f64, scale: f64) -> f64 {
        (text / scale + Self::WIDTH_SLACK).floor().max(1.0) * scale
    }

    pub fn whole_size(text: f64, scale: f64) -> f64 {
        (text / scale + Self::WIDTH_SLACK).round().max(1.0) * scale
    }

    pub fn shifted_size(text: f64, scale: f64) -> f64 {
        let [part, whole] = Self::SHIFTED_SHARE;
        ((text / scale).round() * part / whole).floor().max(1.0) * scale
    }

    pub fn small_size(text: f64, scale: f64) -> f64 {
        ((text / scale).round() * TitleCase::SMALL_CAPS + Self::WIDTH_SLACK)
            .round()
            .max(1.0)
            * scale
    }

    pub fn underline_drop(thickness: f64) -> f64 {
        (thickness / 3.0 + 0.5).ceil() + 0.5
    }

    pub fn line_end(from_block: f64, scale: f64) -> f64 {
        (from_block / scale + Self::WIDTH_SLACK).floor() * scale
    }

    pub fn block_width(line: f64, freed: f64, pixel: f64) -> f64 {
        ((line - freed.min(pixel)) / pixel + Self::WIDTH_SLACK).floor() + 1.0
    }

    pub fn seated_left(
        &self,
        across: f64,
        middle: f64,
        width: f64,
        (widest, wrap): (f64, f64),
        pixel: f64,
    ) -> f64 {
        let lined = self.align().fraction();
        ((middle / pixel).round() - across * width) * pixel + lined * (widest - wrap)
    }

    pub fn line_gap(heights: [f64; 3], text: f64, pixel: f64, zoom: f64) -> f64 {
        let size = (text / zoom / pixel).round();
        let line: f64 = heights
            .iter()
            .map(|part| (part * size * Self::PIXEL_STEPS).floor() / Self::PIXEL_STEPS)
            .sum();
        line.ceil() * zoom * pixel
    }

    pub fn scroll_em(text: f64, pixel: f64) -> u32 {
        (text / pixel * Self::SCROLL_POINT).round().max(1.0) as u32
    }

    pub fn scroll_drawn(text: f64, pixel: f64, in_points: bool) -> f64 {
        let raw = Self::scroll_size(text, pixel);
        if in_points {
            f64::from(Self::scroll_em(raw, pixel)) * pixel
        } else {
            raw
        }
    }

    pub fn scroll_metrics_em(drawn: f64, pixel: f64, in_points: bool) -> u32 {
        if in_points {
            (drawn / pixel).round().max(1.0) as u32
        } else {
            Self::scroll_em(drawn, pixel)
        }
    }

    pub fn scroll_gap(screen: u32, pixel: f64) -> f64 {
        (f64::from(screen) + Self::SCROLL_LEAD) * pixel
    }

    pub fn scroll_travel(height: f64, gap: f64, lines: f64) -> f64 {
        gap * ((height / gap + 1e-6).floor() + 1.0) + lines
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.style.color.as_deref(), [255, 255, 255])
    }

    pub fn stroke(&self) -> Option<TextStroke> {
        stroke_of(self.style.outline.as_ref(), 0.0, [0, 0, 0])
    }

    pub fn backing(&self) -> Option<([u8; 3], f64)> {
        backing_of(self.style.background.as_ref())
    }

    pub fn shape(&self) -> Option<&TitleShape> {
        self.backing().and(self.style.shape.as_ref())
    }

    pub fn shape_pixels(&self, pivot: [f64; 2], (width, height): (f64, f64)) -> Option<[f64; 4]> {
        let s = self.shape()?;
        let [ox, oy] = s.center.unwrap_or([0.0, 0.0]);
        let across = (s.size[0] * width + Self::BOX_WHOLE).floor();
        let down = (s.size[1] * height + Self::BOX_WHOLE).floor();
        let left = ((pivot[0] + ox) * width - across / 2.0 + 0.5).floor();
        let top = ((pivot[1] + oy) * height - down / 2.0 + 0.5).floor();
        Some([left, top, across, down])
    }

    pub fn shape_past_edge(&self, (width, height): (u32, u32)) -> bool {
        let (w, h) = (f64::from(width), f64::from(height));
        let pivot = self.block(TitlePart::Shape).pivot;
        let Some([left, top, across, down]) = self.shape_pixels(pivot, (w, h)) else {
            return false;
        };
        let ring = self.shape_outline().1 / 2.0;
        left - ring < 0.0 || top - ring < 0.0 || left + across + ring > w || top + down + ring > h
    }

    pub fn shape_outline(&self) -> ([u8; 3], f64) {
        let s = self.style.shape.as_ref();
        (
            paint(s.and_then(|s| s.outline_color.as_deref()), [0, 0, 0]),
            s.and_then(|s| s.outline_width).map_or(0.0, f64::from),
        )
    }

    pub fn scale(&self) -> [f64; 2] {
        self.zoom.unwrap_or([1.0, 1.0])
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn lower_line(&self, timeline_height: u32) -> f64 {
        let lines = crate::rich::lines(&self.text);
        let base = self.text_fraction(timeline_height);
        let size = lines
            .last()
            .map_or(base, |line| crate::rich::largest(line, base));
        size * Self::LINE
    }

    pub fn line(&self) -> TitleLine {
        TitleLine {
            anchor: self.anchor,
            position: self.position,
            position_keys: self.position_keys.clone(),
            position_y: self.position_y.clone(),
            position_handles: self.position_handles.clone(),
            zoom: self.zoom,
            zoom_keys: self.zoom_keys.clone(),
            zoom_y: self.zoom_y.clone(),
            zoom_link: self.zoom_link,
            rotation: self.rotation,
            rotation_keys: self.rotation_keys.clone(),
        }
    }

    pub fn upper_with_lower(&self) -> TitleLine {
        let dropped = |y: f64| crate::otio::effects::rounded(y + Self::UPPER_DROP);
        let [x, y] = self.place();
        TitleLine {
            anchor: None,
            position: Some([x, dropped(y)]),
            position_y: self.position_y.iter().map(|y| dropped(*y)).collect(),
            ..self.line()
        }
    }

    pub fn part_lines(&mut self) {
        if self.upper.is_none() {
            self.upper = Some(self.upper_with_lower());
        }
    }

    pub fn swap_lines(&mut self) {
        let Some(mut u) = self.upper.take() else {
            return;
        };
        std::mem::swap(&mut self.anchor, &mut u.anchor);
        std::mem::swap(&mut self.position, &mut u.position);
        std::mem::swap(&mut self.position_keys, &mut u.position_keys);
        std::mem::swap(&mut self.position_y, &mut u.position_y);
        std::mem::swap(&mut self.position_handles, &mut u.position_handles);
        std::mem::swap(&mut self.zoom, &mut u.zoom);
        std::mem::swap(&mut self.zoom_keys, &mut u.zoom_keys);
        std::mem::swap(&mut self.zoom_y, &mut u.zoom_y);
        std::mem::swap(&mut self.zoom_link, &mut u.zoom_link);
        std::mem::swap(&mut self.rotation, &mut u.rotation);
        std::mem::swap(&mut self.rotation_keys, &mut u.rotation_keys);
        self.upper = Some(u);
    }

    pub fn upper_view(&self) -> Title {
        let mut t = self.clone();
        t.part_lines();
        t.swap_lines();
        let [x, y] = Self::usual_position(self.kind, self.align());
        t.position.get_or_insert([x, y + Self::UPPER_DROP]);
        t
    }

    pub fn each_line(&mut self, mut change: impl FnMut(&mut Title)) {
        change(self);
        if self.upper.is_some() {
            self.swap_lines();
            change(self);
            self.swap_lines();
        }
    }

    fn block(&self, part: TitlePart) -> TitleBlock {
        let place = self.place();
        TitleBlock {
            part,
            anchor: self.anchor_of(part),
            pivot: if part == TitlePart::Shape && self.kind == TitleKind::Scroll {
                [place[0] + 0.5 - self.align().fraction(), place[1]]
            } else {
                place
            },
            edge: if self.kind == TitleKind::Scroll {
                1.0
            } else {
                place[1]
            },
            zoom: if part == TitlePart::Shape {
                [1.0, 1.0]
            } else {
                self.scale()
            },
            turn: self.turn(),
        }
    }

    pub fn blocks(&self) -> Vec<TitleBlock> {
        let mut out = Vec::new();
        if self.shape().is_some() {
            out.push(self.block(TitlePart::Shape));
        }
        if self.kind != TitleKind::LowerThird {
            out.push(self.block(TitlePart::Whole));
            return out;
        }
        if self.backing().is_some() && self.shape().is_none() {
            out.push(self.block(TitlePart::Backing));
        }
        out.push(self.block(TitlePart::Lower));
        out.push(self.upper_view().block(TitlePart::Upper));
        out
    }

    pub fn block_text(&self, part: TitlePart) -> std::borrow::Cow<'_, str> {
        let lines = crate::rich::lines(&self.text);
        let none = crate::rich::Look::default();
        match part {
            TitlePart::Whole | TitlePart::Backing | TitlePart::Shape => self.sized_text(),
            TitlePart::Lower => lines
                .last()
                .map_or(String::new(), |l| crate::rich::write(l, &none))
                .into(),
            TitlePart::Upper if lines.len() < 2 => "".into(),
            TitlePart::Upper => self
                .usual_upper(&crate::rich::write(&lines[0], &none))
                .into(),
        }
    }

    pub fn label(&self) -> String {
        let text = crate::rich::plain(&self.text);
        let line = text.lines().find(|l| !l.trim().is_empty());
        line.map_or_else(|| "Title".to_string(), |l| l.trim().to_string())
    }
}

/// Where a clip's picture goes over the frame, and the effects on it:
/// footage, a still, an image sequence, a compound clip or a generator,
/// which has no effects. A field left out is at its usual value; at all of
/// them the picture goes into the frame by the scaling of the timeline. The
/// tracks below show wherever it doesn't cover the frame: in the bars around
/// a picture of another size, around it, where it is cropped and through its
/// soft edges and its opacity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Picture {
    /// Where the middle of the whole picture goes before the zoom and the
    /// rotation, `[x, y]`, each from -3.5 to 4.5. `[0.5, 0.5]` is the middle
    /// of the frame. Each 1 from there moves the picture by its own width or
    /// height as its scaling maps it, before the zoom, with Y down. Thus a
    /// narrower picture moves less. With an anchor away from the middle, the
    /// zoom and the rotation then move the middle about the anchor. Usual:
    /// `[0.5, 0.5]`. An axis with keyframes plays them in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// Position X keyframes (decision D75). X plays its own keyframes, and
    /// Y plays `position_y_keys`. Without keyframes, an axis keeps its value
    /// of `position`. Left out when X has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    /// Position Y keyframes, on frames of their own. Left out when Y has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y_keys: Vec<Keyframe>,
    /// How much larger it is drawn across and down, about its anchor, `[x,
    /// y]`, each from 0 to 100. At 0, it does not show. Usual: `[1, 1]`.
    /// An axis with keyframes plays them in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    /// Zoom X keyframes (decision D75). X plays its own keyframes, and Y
    /// plays `zoom_y_keys`. Without keyframes, an axis keeps its value of
    /// `zoom`. Left out when X has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    /// Zoom Y keyframes, on frames of their own. Left out when Y has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y_keys: Vec<Keyframe>,
    /// The Zoom link: `false` when it is off. Off, Zoom X and Zoom Y change
    /// apart in the Inspector. It changes no zoom. Left out when on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    /// Degrees it is turned counterclockwise about its anchor, from -100000
    /// to 100000. Usual: 0. With `rotation_keys`, the angle at a frame is
    /// that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// Rotation keyframes, in degrees (decision D75). Left out when the
    /// rotation has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
    /// The point of the picture that the zoom and the rotation work about,
    /// `[x, y]` as fractions of the picture from its top left, as it shows
    /// after the flips, each from -3.5 to 4.5. A Dynamic Zoom does not move
    /// it. Usual: `[0.5, 0.5]`, the middle. With `anchor_keys`, the anchor
    /// point at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 2]>,
    /// Anchor point X keyframes (decision D92), one for X and Y: Y has a
    /// keyframe on each of their frames, in `anchor_y_keys`. Left out when
    /// the anchor point has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchor_keys: Vec<Keyframe>,
    /// Anchor point Y keyframes, on the frames of `anchor_keys`. Left out
    /// with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchor_y_keys: Vec<Keyframe>,
    /// Pitch about the middle of the picture, in its own axes, before the
    /// zoom and the rotation, from -1.5 to 1.5. Positive puts the top
    /// farther away. Usual: 0. With `pitch_keys`, the pitch at a frame is
    /// that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// Pitch keyframes, from -1.5 to 1.5 (decision D93). Left out when the
    /// pitch has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pitch_keys: Vec<Keyframe>,
    /// Yaw about the middle of the picture, in its own axes, before the
    /// zoom and the rotation, from -1.5 to 1.5. Positive puts the left
    /// closer. Usual: 0. With `yaw_keys`, the yaw at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw: Option<f64>,
    /// Yaw keyframes, from -1.5 to 1.5 (decision D93). Left out when the
    /// yaw has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yaw_keys: Vec<Keyframe>,
    /// Mirrored left to right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// Mirrored top to bottom.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
    /// Turned off, the position, zoom, rotation, anchor, pitch, yaw and
    /// flips stay on the clip and do nothing. Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transform_off: bool,
    /// What is cut off each side, as fractions of the source picture; the
    /// rest stays where it was. A side with keyframes takes its curve at
    /// the frame (`crop_left_keys` and the three beside it).
    #[serde(default, skip_serializing_if = "Crop::is_none")]
    pub crop: Crop,
    /// Crop Left keyframes, as fractions of the width (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_left_keys: Vec<Keyframe>,
    /// Crop Right keyframes, as fractions of the width.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_right_keys: Vec<Keyframe>,
    /// Crop Top keyframes, as fractions of the height.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_top_keys: Vec<Keyframe>,
    /// Crop Bottom keyframes, as fractions of the height.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_bottom_keys: Vec<Keyframe>,
    /// How soft the edges of the crop are, from -100 to 100. Above 0, each
    /// cropped edge fades out over what it cuts off. Below 0, all four edges
    /// fade in over the picture, cropped or not. The fade is |softness| / 400
    /// of the width that its scaling gives the picture, before the zoom.
    /// Usual: 0. With `crop_softness_keys`, the softness at a frame is that
    /// curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_softness: Option<f64>,
    /// Crop Softness keyframes, from -100 to 100 (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_softness_keys: Vec<Keyframe>,
    /// Turned off, the crop and its softness stay on the clip and do
    /// nothing. Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crop_off: bool,
    /// Radial lens distortion correction, from -1 to 1. Negative corrects
    /// pincushion distortion; positive corrects barrel distortion. Usual: 0.
    /// With `distortion_keys`, the distortion at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distortion: Option<f64>,
    /// Lens Correction distortion keyframes, from -1 to 1. Left out when the
    /// distortion has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distortion_keys: Vec<Keyframe>,
    /// Turned off, the lens distortion stays on the clip and does nothing.
    /// Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lens_correction_off: bool,
    /// How the picture goes into the frame before its crop and its
    /// transform: its size and its place about the middle of the frame.
    /// Left out at `project`, the scaling of the timeline.
    #[serde(default, skip_serializing_if = "ClipScaling::is_project")]
    pub scaling: ClipScaling,
    /// The resize filter for this clip's scaled picture. Left out at
    /// `project`, the filter of the timeline.
    #[serde(default, skip_serializing_if = "ClipResizeFilter::is_project")]
    pub resize_filter: ClipResizeFilter,
    /// A slow push or pull and pan across the clip, from a start box to an
    /// end box. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_zoom: Option<DynamicZoom>,
    /// How it mixes with the tracks below. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_mode: Option<CompositeMode>,
    /// How much of it shows over the tracks below, from 0 (none) to 1 (all
    /// of it): the mix of its composite mode, faded over them. Usual: 1.
    /// With `opacity_keys`, the opacity at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Opacity keyframes, from 0 to 1 (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity_keys: Vec<Keyframe>,
    /// The effects on the picture, in the order they work. Left out when it
    /// has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// The nodes that work on the clip's own picture, before its crop, its
    /// transform and its effects. Left out, the picture comes as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<Composition>,
    /// The grade of its colors, after its effects and before its composite
    /// mode and its opacity. Left out at its usual value: one corrector at
    /// its usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// The values of its stabilization and the correction that
    /// `picture.stabilize` made. The correction moves the cropped picture,
    /// before its transform and its Dynamic Zoom. Left out at the usual
    /// values with no correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilization: Option<Stabilization>,
    /// The Input Sizing of the Color page: a transform of the picture
    /// after its transform and its stabilization, before its effects and
    /// its grade. Left out at the usual values with no keyframes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_sizing: Option<InputSizing>,
    /// The Pre-Clip grade of the color group of the clip, before its
    /// effects. Only a render plan has it, from the group: a clip leaves it
    /// out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_clip_grade: Option<Grade>,
    /// A tracked motion path on another clip that this clip's picture or title
    /// follows. Left out when it follows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
}

/// The stabilization of a clip's picture.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stabilization {
    #[serde(flatten)]
    pub values: Stabilizing,
    /// Turned off, the correction stays on the clip and does nothing.
    /// Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// The correction that `picture.stabilize` made, with the values that
    /// it used. A change of a value changes nothing until
    /// `picture.stabilize` runs again. Left out before it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Stabilized>,
}

/// The values that set how `picture.stabilize` steadies a picture. Each is
/// left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stabilizing {
    /// The motion that the analysis finds and takes out. Usual:
    /// `perspective`.
    #[serde(default, skip_serializing_if = "StabilizeMode::is_usual")]
    pub mode: StabilizeMode,
    /// On, the picture holds the view of the first frame. The cropping
    /// ratio, the smoothing and the strength do nothing. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub camera_lock: bool,
    /// On, the picture is zoomed so that no edge shows in the frame. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub zoom: bool,
    /// The share of the width and the height of the picture that stays in
    /// the frame at the most, from 0.25 to 1. Lower values allow more
    /// correction and more zoom. At 1 there is no correction. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cropping_ratio: Option<f64>,
    /// How smooth the camera path becomes, from 0.25 to 1. Higher values
    /// take out slower motion too. Usual: 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    /// How much of the correction the picture gets, from -1 to 1. At 0 it
    /// gets none. Below 0 the motion grows. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
}

impl Default for Stabilizing {
    fn default() -> Self {
        Self {
            mode: StabilizeMode::default(),
            camera_lock: false,
            zoom: true,
            cropping_ratio: None,
            smooth: None,
            strength: None,
        }
    }
}

impl Stabilizing {
    pub const CROPPING_RATIO: (f64, f64) = (0.25, 1.0);
    pub const SMOOTH: (f64, f64) = (0.25, 1.0);
    pub const STRENGTH: (f64, f64) = (-1.0, 1.0);
    pub const USUAL_CROPPING_RATIO: f64 = 0.5;
    pub const USUAL_SMOOTH: f64 = 0.25;
    pub const USUAL_STRENGTH: f64 = 1.0;

    pub fn cropping_ratio(&self) -> f64 {
        self.cropping_ratio.unwrap_or(Self::USUAL_CROPPING_RATIO)
    }

    pub fn smooth(&self) -> f64 {
        self.smooth.unwrap_or(Self::USUAL_SMOOTH)
    }

    pub fn strength(&self) -> f64 {
        self.strength.unwrap_or(Self::USUAL_STRENGTH)
    }

    pub fn normal(self) -> Self {
        Self {
            cropping_ratio: self
                .cropping_ratio
                .filter(|v| *v != Self::USUAL_CROPPING_RATIO),
            smooth: self.smooth.filter(|v| *v != Self::USUAL_SMOOTH),
            strength: self.strength.filter(|v| *v != Self::USUAL_STRENGTH),
            ..self
        }
    }

    pub fn is_usual(&self) -> bool {
        self.normal() == Self::default()
    }
}

/// The motion that a stabilization finds and takes out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StabilizeMode {
    /// Moves, turns, zooms and the perspective of the camera.
    #[default]
    Perspective,
    /// Moves, turns and zooms of the camera.
    Similarity,
    /// Moves of the camera across and up and down.
    Translation,
}

impl StabilizeMode {
    pub const ALL: [Self; 3] = [Self::Perspective, Self::Similarity, Self::Translation];

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Perspective => "perspective",
            Self::Similarity => "similarity",
            Self::Translation => "translation",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Similarity => "Similarity",
            Self::Translation => "Translation",
        }
    }
}

/// The correction of each frame of the source that a stabilization made.
/// The source is the file of a clip, or the content of a compound clip.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Stabilized {
    /// The values that made it.
    #[serde(flatten)]
    pub with: Stabilizing,
    /// The frame of the source of the first correction. The frames before it
    /// take the first correction, and the frames after the last take the
    /// last.
    pub first: i64,
    /// One correction for each frame, from `first`: the map from a point
    /// of the corrected picture to the point of the picture that shows
    /// there, `[a, b, c, d, e, f, g, h]` of the matrix `[[a, b, c], [d, e,
    /// f], [g, h, 1]]`, in fractions of the picture from its top left.
    pub frames: Arc<Vec<[f32; 8]>>,
}

impl PartialEq for Stabilized {
    fn eq(&self, other: &Self) -> bool {
        self.with == other.with
            && self.first == other.first
            && (Arc::ptr_eq(&self.frames, &other.frames) || self.frames == other.frames)
    }
}

impl std::fmt::Debug for Stabilized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut hasher = std::hash::DefaultHasher::new();
        for v in self.frames.iter().flatten() {
            v.to_bits().hash(&mut hasher);
        }
        f.debug_struct("Stabilized")
            .field("with", &self.with)
            .field("first", &self.first)
            .field("frames", &self.frames.len())
            .field("digest", &hasher.finish())
            .finish()
    }
}

impl Stabilized {
    pub fn at(&self, frame: i64) -> Option<[f32; 8]> {
        let last = self.frames.len().checked_sub(1)?;
        let i = (frame - self.first).clamp(0, last as i64) as usize;
        self.frames.get(i).copied()
    }
}

impl Stabilization {
    pub fn is_usual(&self) -> bool {
        self.values.is_usual() && !self.off && self.made.is_none()
    }

    pub fn working(&self) -> Option<&Stabilized> {
        self.made.as_ref().filter(|_| !self.off)
    }

    pub fn ready(&self) -> bool {
        self.made
            .as_ref()
            .is_some_and(|m| m.with.normal() == self.values.normal())
    }
}

/// The Input Sizing of a clip's picture: its values and its keyframes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputSizing {
    /// The values before the first keyframe, and with no keyframes.
    #[serde(flatten)]
    pub values: Sizing,
    /// The keyframes of the Sizing track, sorted, one on a frame at most.
    /// Each holds every value. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<SizingKey>,
}

/// The values of an Input Sizing. Each is left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sizing {
    /// How far the picture moves to the right, in widths of the frame,
    /// after the zoom, the rotation and the flips. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// How far the picture moves up, in heights of the frame, after the
    /// zoom, the rotation and the flips. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tilt: f64,
    /// How much larger the picture is drawn about the middle of the frame,
    /// from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub zoom: f64,
    /// Degrees the picture turns clockwise about the middle of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: f64,
    /// How much wider the picture is drawn, from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub width: f64,
    /// How much taller the picture is drawn, from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub height: f64,
    /// Forward and backward lean about the horizontal middle, from -1.5 to
    /// 1.5. Positive pitch puts the top farther away. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pitch: f64,
    /// Side-to-side lean about the vertical middle, from -1.5 to 1.5.
    /// Positive yaw puts the left closer. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f64,
    /// The picture is mirrored left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// The picture is turned upside down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
}

impl Default for Sizing {
    fn default() -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            zoom: 1.0,
            rotate: 0.0,
            width: 1.0,
            height: 1.0,
            pitch: 0.0,
            yaw: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

impl Sizing {
    pub const SCALE: (f64, f64) = (0.25, 4.0);
    pub const REACH: f64 = 4.0;

    fn unit() -> f64 {
        1.0
    }

    fn is_unit(v: &f64) -> bool {
        *v == 1.0
    }

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn largest_scale(&self) -> f64 {
        self.zoom * self.width.max(self.height)
    }
}

/// A keyframe of the Input Sizing: every value on one frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SizingKey {
    /// The source frame, counted as the `frame` of a `Keyframe` is.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, from 0 to 10, as the
    /// `start` of a grade keyframe.
    pub start: u8,
    /// How the blend to the next keyframe ends, from 0 to 10, as the `end`
    /// of a grade keyframe.
    pub end: u8,
    /// The values on this frame. The numbers blend into those of the next
    /// keyframe. The flips change on the frame of the next keyframe.
    #[serde(default, skip_serializing_if = "Sizing::is_usual")]
    pub values: Sizing,
}

impl InputSizing {
    pub fn is_usual(&self) -> bool {
        self.values.is_usual() && self.keys.is_empty()
    }

    pub fn changes(&self) -> bool {
        !self.values.is_usual() || self.keys.iter().any(|k| !k.values.is_usual())
    }

    pub fn largest_scale(&self) -> f64 {
        (self.keys.iter().map(|k| &k.values))
            .chain(std::iter::once(&self.values))
            .fold(0.0_f64, |m, v| m.max(v.largest_scale()))
    }
}

/// A grade: the nodes of the color page. The picture comes in, goes through
/// the nodes that the inputs join, and goes out from the link `output`.
/// A node's number is its place in `nodes`, from 1. The number 0 is the
/// picture that comes into the grade. While a corrector or a splitter has
/// an empty input, a parallel mixer, a layer mixer or a combiner has no
/// input with a link, or nothing goes out, the grade does nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grade {
    /// The nodes, in the order of their numbers.
    pub nodes: Vec<GradeNode>,
    /// What goes out. Left out when nothing goes out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<GradeLink>,
    /// The Alpha Output of a clip grade. Left out when the grade has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaOutput>,
    /// The grades of node stack layers 2 and up of a clip grade, in order.
    /// This grade is layer 1. Each layer takes the picture that the layer
    /// before it gives. A layer that is not here has one corrector at its
    /// usual values. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Grade>,
    /// The grades of the layers above the project's `node_stack_layers`
    /// count, in order. They do not act. A higher count gives them back.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_layers: Vec<Grade>,
}

/// A link into an input: the node that it leaves and the output of that
/// node. A key that goes into an RGB input or the output is a gray
/// picture: R, G and B are the key. A picture that goes into a key input
/// gives its Rec. 709 luma, 0.2126 R + 0.7152 G + 0.0722 B, as the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GradeLink {
    /// The number of the node, or 0 for the picture that comes into the
    /// grade.
    pub node: u32,
    /// The link leaves a key output of the node, not its RGB output. A
    /// corrector, a key mixer and a matte node have a key output. Left out
    /// when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key: bool,
    /// The order in which the links were made: a link made later has a
    /// higher number. After each new node, the nodes get their numbers in
    /// the order of a walk from the picture that comes in, one step of
    /// links at a time, with the links of each node in this order. Left
    /// out at 0.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub made: u32,
    /// The RGB output of a splitter that the link leaves: 0 red, 1 green,
    /// 2 blue. With `key`, the key output of a matte node: 0 alpha, 1 red,
    /// 2 green, 3 blue. Left out at 0, the one output of the other nodes.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub output: u8,
}

/// An Alpha Output: its link gives the alpha of the clip, in place of the
/// alpha of its media. A key goes in as it is, clamped to 0 to 1, and a
/// picture gives its Rec. 709 luma. The colors stay as the output gives
/// them, and the clip goes over the tracks below as color x alpha + below
/// x (1 - alpha). The last node stack layer with an Alpha Output gives the
/// alpha. A layer with none keeps the alpha of the layer before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct AlphaOutput {
    /// What goes in. Left out when nothing goes in: then the alpha is 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<GradeLink>,
}

impl GradeLink {
    pub fn same_output(self, other: Self) -> bool {
        (self.node, self.key, self.output) == (other.node, other.key, other.output)
    }

    pub fn new(node: u32, key: bool) -> Self {
        Self {
            node,
            key,
            made: 0,
            output: 0,
        }
    }

    pub fn picture(node: u32) -> Self {
        Self::new(node, false)
    }

    pub fn key(node: u32) -> Self {
        Self::new(node, true)
    }

    pub fn split(node: u32, output: u8) -> Self {
        Self {
            output,
            ..Self::new(node, false)
        }
    }

    pub fn matte_key(node: u32, output: u8) -> Self {
        Self {
            output,
            ..Self::new(node, true)
        }
    }

    pub fn leaves_picture_of(&self, node: u32) -> bool {
        self.node == node && !self.key
    }
}

fn is_zero_u8(n: &u8) -> bool {
    *n == 0
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

impl Grade {
    pub fn usual(frame: [f64; 2]) -> Self {
        let source = Some(GradeLink::picture(0));
        Self {
            nodes: vec![GradeNode::corrector(source, [0.0, 0.0], frame)],
            output: Some(GradeLink::picture(1)),
            alpha: None,
            layers: Vec::new(),
            kept_layers: Vec::new(),
        }
    }

    pub fn every_node(&self) -> impl Iterator<Item = &GradeNode> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(g) = stack.pop() {
            for layer in g.kept_layers.iter().rev().chain(g.layers.iter().rev()) {
                stack.push(layer);
            }
            for d in &g.nodes {
                out.push(d);
                if let Some(inner) = d.tool.compound() {
                    stack.push(inner);
                }
            }
        }
        out.into_iter()
    }

    pub fn visit_nodes_mut(&mut self, f: &mut impl FnMut(&mut GradeNode)) {
        for d in &mut self.nodes {
            f(d);
            if let Some(inner) = d.tool.compound_mut() {
                inner.visit_nodes_mut(f);
            }
        }
        for layer in self.layers.iter_mut().chain(&mut self.kept_layers) {
            layer.visit_nodes_mut(f);
        }
    }

    pub fn unshared(&mut self) {
        self.visit_nodes_mut(&mut |d| d.shared = None);
    }

    pub fn is_usual(&self, frame: [f64; 2]) -> bool {
        if self.nodes.len() != 1
            || !self.layers.is_empty()
            || !self.kept_layers.is_empty()
            || self.alpha.is_some()
        {
            return false;
        }
        let mut copy = self.clone();
        if let Some(o) = &mut copy.output {
            o.made = 0;
        }
        for l in copy.nodes[0].inputs.iter_mut().flatten() {
            l.made = 0;
        }
        copy == Self::usual(frame)
    }

    pub fn layer(&self, n: usize, frame: [f64; 2]) -> Grade {
        match n {
            0 | 1 => self.own(),
            _ => (self.layers.get(n - 2).cloned()).unwrap_or_else(|| Self::usual(frame)),
        }
    }

    fn own(&self) -> Grade {
        Grade {
            nodes: self.nodes.clone(),
            output: self.output,
            alpha: self.alpha,
            layers: Vec::new(),
            kept_layers: Vec::new(),
        }
    }

    pub fn with_layer(&self, n: usize, grade: Grade, frame: [f64; 2]) -> Grade {
        let mut whole = self.padded(n, frame);
        match n {
            0 | 1 => {
                (whole.nodes, whole.output, whole.alpha) = (grade.nodes, grade.output, grade.alpha)
            }
            _ => whole.layers[n - 2] = grade,
        }
        whole.trim(frame);
        whole
    }

    pub fn padded(&self, n: usize, frame: [f64; 2]) -> Grade {
        let mut whole = self.clone();
        if whole.layers.len() + 1 < n {
            whole.layers.resize_with(n - 1, || Self::usual(frame));
        }
        whole
    }

    pub fn below(&self, n: usize, top: Grade, frame: [f64; 2]) -> Grade {
        let mut whole = self.padded(n, frame);
        whole.layers.truncate(n.saturating_sub(1));
        whole.kept_layers.clear();
        match n {
            0 | 1 => (whole.nodes, whole.output, whole.alpha) = (top.nodes, top.output, top.alpha),
            _ => whole.layers[n - 2] = top,
        }
        whole
    }

    fn trim(&mut self, frame: [f64; 2]) {
        while self.kept_layers.last().is_some_and(|l| l.is_usual(frame)) {
            self.kept_layers.pop();
        }
        if self.kept_layers.is_empty() {
            while self.layers.last().is_some_and(|l| l.is_usual(frame)) {
                self.layers.pop();
            }
        }
    }

    pub fn counted(&mut self, count: usize, frame: [f64; 2]) {
        let mut all = std::mem::take(&mut self.layers);
        all.append(&mut self.kept_layers);
        let shown = count.saturating_sub(1);
        if all.len() > shown {
            self.kept_layers = all.split_off(shown);
        }
        self.layers = all;
        self.trim(frame);
    }

    pub fn reset_layers(&mut self, frame: [f64; 2]) {
        let shown = self.layers.len();
        *self = Grade {
            layers: vec![Self::usual(frame); shown],
            kept_layers: std::mem::take(&mut self.kept_layers),
            ..Self::usual(frame)
        };
        self.trim(frame);
    }

    pub fn layer_start(&self, n: usize) -> u32 {
        match n {
            0 | 1 => 0,
            _ => (0..n - 2).fold(self.expanded_len(), |at, i| {
                at + self.layers.get(i).map_or(1, Grade::expanded_len)
            }),
        }
    }

    pub fn expanded_len(&self) -> u32 {
        match self.has_compound() {
            true => expand_compounds(self.own(), 0).last(),
            false => self.last(),
        }
    }

    pub fn ends_mut(&mut self) -> impl Iterator<Item = &mut Option<GradeLink>> {
        std::iter::once(&mut self.output).chain(self.alpha.as_mut().map(|a| &mut a.link))
    }

    pub fn has_compound(&self) -> bool {
        self.nodes
            .iter()
            .any(|d| matches!(d.tool, GradeTool::Compound { .. }))
            || self.layers.iter().any(Grade::has_compound)
    }

    pub fn stacked(&self) -> Cow<'_, Grade> {
        if self.layers.is_empty() && !self.has_compound() {
            return Cow::Borrowed(self);
        }
        let mut whole = expand_compounds(self.own(), 0);
        for layer in &self.layers {
            let layer = expand_compounds(layer.clone(), 0);
            let (start, below) = (whole.last(), whole.output);
            let moved = |l: GradeLink| match l.node {
                0 => below,
                n => Some(GradeLink {
                    node: n + start,
                    ..l
                }),
            };
            whole.nodes.extend(layer.nodes.iter().map(|d| GradeNode {
                inputs: d.inputs.iter().map(|l| l.and_then(moved)).collect(),
                key_from: d.key_from.and_then(moved),
                ..d.clone()
            }));
            if let Some(a) = layer.alpha {
                whole.alpha = Some(AlphaOutput {
                    link: a.link.and_then(moved),
                });
            }
            whole.output = layer.output.and_then(moved);
        }
        Cow::Owned(whole)
    }

    pub fn node(&self, number: u32) -> Option<&GradeNode> {
        self.nodes.get((number as usize).checked_sub(1)?)
    }

    pub fn stacked_node(&self, layer: usize, node: u32) -> u32 {
        let base = self.layer_start(layer);
        let target = match layer {
            0 | 1 => self,
            _ => match self.layers.get(layer - 2) {
                Some(l) => l,
                None => return base + node,
            },
        };
        if !target.has_compound() {
            return base + node;
        }
        let mut at = base;
        for (i, d) in target.nodes.iter().enumerate() {
            let k = i as u32 + 1;
            if k == node {
                return at + 1;
            }
            at += match &d.tool {
                GradeTool::Compound { grade } => {
                    if d.on {
                        let sub = expand_compounds(grade.stacked().into_owned(), 1);
                        if sub.output.is_some() { sub.last() } else { 0 }
                    } else {
                        0
                    }
                }
                _ => 1,
            };
        }
        base + node
    }

    pub fn node_mut(&mut self, number: u32) -> Option<&mut GradeNode> {
        self.nodes.get_mut((number as usize).checked_sub(1)?)
    }

    pub fn corrector(&self, number: u32) -> Option<&Corrector> {
        match &self.node(number)?.tool {
            GradeTool::Corrector(c) => Some(c),
            _ => None,
        }
    }

    pub fn last(&self) -> u32 {
        self.nodes.len() as u32
    }
}

fn expand_compounds(g: Grade, depth: usize) -> Grade {
    if depth >= 16
        || !g
            .nodes
            .iter()
            .any(|d| matches!(d.tool, GradeTool::Compound { .. }))
    {
        return g;
    }
    enum Mapped {
        Single(u32),
        Bypass(Option<GradeLink>),
        Expanded {
            start: u32,
            output: Option<GradeLink>,
            in_link: Option<GradeLink>,
            nodes: Vec<GradeNode>,
        },
    }
    let mut mapped: Vec<Mapped> = Vec::with_capacity(g.nodes.len());
    let mut next_id = 1u32;
    for d in &g.nodes {
        match &d.tool {
            GradeTool::Compound { grade: inner } => {
                let in_link = d.inputs.first().copied().flatten();
                if !d.on {
                    mapped.push(Mapped::Bypass(in_link));
                } else {
                    let sub = expand_compounds(inner.stacked().into_owned(), depth + 1);
                    if sub.nodes.is_empty() || sub.output.is_none() {
                        mapped.push(Mapped::Bypass(in_link));
                    } else {
                        let start = next_id - 1;
                        next_id += sub.nodes.len() as u32;
                        mapped.push(Mapped::Expanded {
                            start,
                            output: sub.output,
                            in_link,
                            nodes: sub.nodes,
                        });
                    }
                }
            }
            _ => {
                let id = next_id;
                next_id += 1;
                mapped.push(Mapped::Single(id));
            }
        }
    }
    fn resolve(mapped: &[Mapped], link: Option<GradeLink>, hops: usize) -> Option<GradeLink> {
        let l = link?;
        if l.node == 0 || hops >= mapped.len() + 2 {
            return Some(l);
        }
        match mapped.get((l.node - 1) as usize)? {
            Mapped::Single(id) => Some(GradeLink { node: *id, ..l }),
            Mapped::Bypass(src) => resolve(mapped, *src, hops + 1),
            Mapped::Expanded {
                start,
                output,
                in_link,
                ..
            } => {
                let out = (*output)?;
                if out.node == 0 {
                    resolve(mapped, *in_link, hops + 1)
                } else {
                    Some(GradeLink {
                        node: out.node + start,
                        output: out.output,
                        key: l.key,
                        made: l.made,
                    })
                }
            }
        }
    }
    let mut flat_nodes: Vec<GradeNode> = Vec::with_capacity(next_id as usize - 1);
    for (d, m) in g.nodes.iter().zip(&mapped) {
        match m {
            Mapped::Single(_) => {
                flat_nodes.push(GradeNode {
                    inputs: d.inputs.iter().map(|&l| resolve(&mapped, l, 0)).collect(),
                    key_from: resolve(&mapped, d.key_from, 0),
                    ..d.clone()
                });
            }
            Mapped::Bypass(_) => {}
            Mapped::Expanded {
                start,
                in_link,
                nodes,
                ..
            } => {
                let resolved_in = resolve(&mapped, *in_link, 0);
                let remap_inner = |l: Option<GradeLink>| match l? {
                    l if l.node == 0 => resolved_in,
                    l => Some(GradeLink {
                        node: l.node + start,
                        ..l
                    }),
                };
                for sub_d in nodes {
                    flat_nodes.push(GradeNode {
                        inputs: sub_d.inputs.iter().map(|&l| remap_inner(l)).collect(),
                        key_from: remap_inner(sub_d.key_from),
                        ..sub_d.clone()
                    });
                }
            }
        }
    }
    Grade {
        nodes: flat_nodes,
        output: resolve(&mapped, g.output, 0),
        alpha: g.alpha.map(|a| AlphaOutput {
            link: resolve(&mapped, a.link, 0),
        }),
        layers: Vec::new(),
        kept_layers: Vec::new(),
    }
}

/// A node of a grade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeNode {
    #[serde(flatten)]
    pub tool: GradeTool,
    /// What comes into each input, in order, or null for nothing. A
    /// corrector and a splitter have one input, an RGB input. A combiner
    /// has three: red, green and blue. A mixer has one or more. The inputs
    /// of a key mixer are key inputs.
    pub inputs: Vec<Option<GradeLink>>,
    /// Off, a corrector passes on the picture that comes into it, and a
    /// layer mixer mixes in `normal`. A parallel mixer mixes the same way
    /// off and on. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// Its place in the node editor, `[x, y]` in node widths across and
    /// node heights down.
    pub place: [f64; 2],
    /// The label above the node in the node editor. Left out when it has
    /// none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The keyframes of a corrector or a key mixer, in the order of their
    /// frames, one at most on a frame. Each holds every value of the node
    /// but its windows, which have keyframes of their own. Before the first
    /// keyframe, the node has its own values. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<GradeKey>,
    /// Its keyframes have held different values since its first keyframe
    /// came. The node editor then shows a keyframe badge. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    /// How the key of a corrector or a key mixer goes out. The other
    /// mixers have none. Left out at its usual value.
    #[serde(default, skip_serializing_if = "KeyOutput::is_usual")]
    pub key: KeyOutput,
    /// What comes into the key input of a corrector. Left out when nothing
    /// comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_from: Option<GradeLink>,
    /// How the key input of a corrector takes the key that comes in. Left
    /// out at its usual value.
    #[serde(default, skip_serializing_if = "KeyInput::is_usual")]
    pub key_input: KeyInput,
    /// The qualifier of a corrector. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Qualifier::is_usual")]
    pub qualifier: Qualifier,
    /// A locked node keeps its grade: the values, the keyframes and the
    /// Key Output of a corrector, and the kind and mode of a mixer. It can
    /// still go, move, switch off and on, and take links. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Auto-Keyframe of a corrector or a key mixer: a change to the node
    /// on a frame where it has no keyframe first adds a Dynamic keyframe
    /// there. That keyframe holds the values that the picture has on its
    /// frame. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_key: bool,
    /// The windows of a corrector, in the order of the window list. They
    /// make the key of the corrector. A corrector has a linear, a circle, a
    /// polygon and a gradient window first, off at first, which stay. The
    /// windows that `grade.window.add` adds come after them. A mixer has
    /// none, and leaves it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<GradeWindow>,
    /// The Magic Mask of a corrector. Left out when it has no clicks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_mask: Option<MagicMask>,
    /// The number of the shared node that this corrector is a copy of.
    /// Left out when it is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<u64>,
}

impl GradeNode {
    pub fn corrector(input: Option<GradeLink>, place: [f64; 2], frame: [f64; 2]) -> Self {
        Self {
            tool: GradeTool::Corrector(Box::default()),
            inputs: vec![input],
            on: true,
            place,
            label: String::new(),
            keys: Vec::new(),
            animated: false,
            key: KeyOutput::default(),
            key_from: None,
            key_input: KeyInput::default(),
            qualifier: Qualifier::default(),
            locked: false,
            auto_key: false,
            windows: GradeWindow::fixed(frame),
            magic_mask: None,
            shared: None,
        }
    }

    pub fn shared_part(&self) -> Self {
        Self {
            inputs: Vec::new(),
            place: [0.0; 2],
            key_from: None,
            magic_mask: None,
            shared: None,
            ..self.clone()
        }
    }

    pub fn take_shared(&mut self, part: &Self) {
        let mut d = Self {
            inputs: std::mem::take(&mut self.inputs),
            place: self.place,
            key_from: self.key_from,
            magic_mask: self.magic_mask.take(),
            shared: self.shared,
            ..part.clone()
        };
        std::mem::swap(self, &mut d);
    }

    pub fn mixer(tool: GradeTool, inputs: Vec<Option<GradeLink>>, place: [f64; 2]) -> Self {
        Self {
            tool,
            inputs,
            on: true,
            place,
            label: String::new(),
            keys: Vec::new(),
            animated: false,
            key: KeyOutput::default(),
            key_from: None,
            key_input: KeyInput::default(),
            qualifier: Qualifier::default(),
            locked: false,
            auto_key: false,
            windows: Vec::new(),
            magic_mask: None,
            shared: None,
        }
    }

    pub fn links(&self) -> impl Iterator<Item = GradeLink> + '_ {
        self.inputs.iter().flatten().copied().chain(self.key_from)
    }

    pub fn takes_keys(&self) -> bool {
        matches!(self.tool, GradeTool::KeyMixer { .. })
    }

    pub fn takes_keyframes(&self) -> bool {
        matches!(
            self.tool,
            GradeTool::Corrector(_) | GradeTool::KeyMixer { .. }
        )
    }

    pub fn is_animated(&self) -> bool {
        let own = |k: &GradeKey| match &self.tool {
            GradeTool::Corrector(c) => k.values != **c,
            GradeTool::KeyMixer { mix } => k.mix != *mix,
            _ => false,
        };
        let changes = |k: &GradeKey| {
            own(k)
                || k.key != self.key
                || k.key_input != self.key_input
                || k.qualifier != self.qualifier
        };
        let keyed = |w: &GradeWindow| w.keys.iter().any(|k| k.window != w.untracked());
        (!self.keys.is_empty() && (self.animated || self.keys.iter().any(changes)))
            || self.windows.iter().any(keyed)
    }
}

/// A window of a corrector. The windows that are on make the key of the
/// corrector: the windows of one shape join first, then the shapes, in
/// the order circle, linear, polygon, curve, gradient. A mask takes its key away
/// from the key of the others. The place of a window is in pixels of the
/// timeline frame, from its middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeWindow {
    #[serde(flatten)]
    pub shape: WindowShape,
    /// Off, the window is not in the key. The first windows of a corrector
    /// are off at first, and an added window is on. Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The name in the window list. Left out when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The window gives 1 minus its key. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// The window takes its key away from the key of the other windows,
    /// and alone gives 1 minus its key. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
    /// From 0. Up to 50, the shape grows to its usual size. Above 50, it
    /// grows by 0.06 of that size a step, a circle by 0.08. Usual: 50.
    pub size: f64,
    /// From 0 to 100. Above 50 the shape is wider, and below 50 it is
    /// taller. A linear window and a circle only. Usual: 50.
    pub aspect: f64,
    /// To the right by 81.92 pixels of the timeline a step. Usual: 50.
    pub pan: f64,
    /// Up by 81.92 pixels of the timeline a step. Usual: 50.
    pub tilt: f64,
    /// Degrees, clockwise. Usual: 0.
    pub rotate: f64,
    /// The share of the key of the window, from 0 to 100. Usual: 100.
    pub opacity: f64,
    /// Where the picture under the window moves. The key of the window
    /// moves with it. Only the `windows` of a node have it, and a gradient
    /// has none. Left out when the window has no track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<WindowTrack>,
    /// A tracked motion path on a clip that this window follows. Only the
    /// `windows` of a node have it, and a gradient has none. Left out when the
    /// window follows no path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
    /// The keyframes of Frame mode, by frame. Each adds to the window
    /// values on its frame. Between two keyframes, the change blends
    /// linearly. Before the first and after the last, it holds. With `keys`,
    /// they make one list: each `keys` entry holds its own window there, and
    /// next to a Frame mode keyframe the window blends linearly. Only the
    /// `windows` of a node have them. Left out when the window has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<WindowMove>,
    /// The keyframes of the window, in the order of their frames, one at
    /// most on a frame. Before the first keyframe, the window has its own
    /// values. Only the `windows` of a node have them. Left out when it has
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<WindowKey>,
    /// Auto-Keyframe of the window: a change to it on a frame where it has
    /// no keyframe first adds a Dynamic keyframe there. Only the `windows`
    /// of a node have it. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_key: bool,
}

/// A keyframe of a window: the window values on one frame. The numbers
/// blend as the values of a corrector do. `on`, `invert`, `mask` and `name`
/// change on the frame of the next keyframe, and so do the points of a
/// list of another length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowKey {
    /// On a clip, the source frame, counted as the `frame` of a `Keyframe`
    /// is. On the timeline grade, the frame of the timeline.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, as the `start` of a
    /// `GradeKey`.
    pub start: u8,
    /// How the blend to the next keyframe ends, as the `end` of a
    /// `GradeKey`.
    pub end: u8,
    /// The window on this frame, with no `track`, `moves`, `keys` or
    /// `auto_key`.
    pub window: GradeWindow,
    /// A mark of Add EDL Marks on Tracks, as the `edl` of a `GradeKey`.
    /// Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

/// A keyframe of Frame mode: what it adds to the window values on its frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowMove {
    /// The source frame, counted as the `frame` of a `GradeKey` is.
    pub frame: i64,
    pub size: f64,
    pub aspect: f64,
    pub pan: f64,
    pub tilt: f64,
    pub rotate: f64,
    pub opacity: f64,
    /// What it adds to the `soft` values of the shape, in their order. Left
    /// out when it adds to none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub soft: Vec<f64>,
    /// What it adds to the `inside` softness of a polygon or a curve.
    pub inside: f64,
    /// What it adds to the `outside` softness of a polygon or a curve.
    pub outside: f64,
    /// What it adds to each point of the shape, in the order of `points`. A
    /// point of a curve counts as three: its in handle, the point and its
    /// out handle. A shape with another number of points takes none of
    /// them. Left out when it moves none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
}

/// The track of a window: one matrix for each frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowTrack {
    /// The source frame of the first matrix, counted as the `frame` of a
    /// `GradeKey` is.
    pub first: i64,
    /// One matrix for each frame from `first` on: 3 by 3, row by row. It
    /// moves a place of the window to its place on that frame. A place is
    /// in pixels of the timeline, x to the right and y up from the place of
    /// a window at `pan` 50 and `tilt` 50. Null for a frame with no data:
    /// that frame blends the matrices next to it linearly, number by number.
    /// The first and the last are not null. A frame before `first` takes the
    /// first matrix, and a frame after the last takes the last. From 1 to
    /// 1000000 matrices.
    pub matrices: Arc<Vec<Option<[f64; 9]>>>,
}

pub type CurvePoint = [[f64; 2]; 3];

/// The shape of a window, with its softness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum WindowShape {
    /// A shape with four corners. A new one is a rectangle, 0.4 of the
    /// frame wide and 0.4 of the frame high at size 50.
    Linear {
        /// The softness of the left, the top, the right and the bottom
        /// side: 16 pixels of the timeline a step. Usual: 1.25 each.
        soft: [f64; 4],
        /// The corners `[x, y]`: bottom left, top left, top right and
        /// bottom right, in frame widths and frame heights from the middle
        /// of the window, y up. Size, Aspect and Rotate act about their
        /// mean. A new linear window has them at 0.2 of the frame.
        points: [[f64; 2]; 4],
    },
    /// A round shape with a radius of 0.15 of the frame width at size 50.
    Circle {
        /// The softness of the edge: 16 pixels of the timeline a step. A
        /// new circle gets 0.015 of the frame diagonal.
        soft: f64,
    },
    /// A shape with straight sides.
    Polygon {
        /// The corners `[x, y]`, in frame widths and frame heights from the
        /// middle of the window, y up. A new polygon has its corners at
        /// 0.25 of the frame.
        points: Vec<[f64; 2]>,
        /// The softness inside the edge: 0.04 of the frame diagonal a step.
        /// Usual: 0.
        inside: f64,
        /// The softness outside the edge: 0.04 of the frame diagonal a
        /// step. Usual: 0.
        outside: f64,
    },
    /// A shape with curved sides: a closed path of cubic Bezier segments.
    Curve {
        /// The points, each `[in handle, point, out handle]`, each `[x, y]`
        /// in frame widths and frame heights from the middle of the window,
        /// y up. A segment goes from a point by its out handle and the in
        /// handle of the next point. The last point joins the first. A new
        /// curve has no points.
        points: Vec<CurvePoint>,
        /// A blur of the edge: 0.005 of the frame height a step. Usual: 0.
        soft: f64,
        /// The softness inside the edge: 0.001414 of the frame width a
        /// step. Usual: 0.
        inside: f64,
        /// The softness outside the edge: 0.004243 of the frame width a
        /// step. Usual: 0.
        outside: f64,
        /// The inner softness point of each point, as a move `[x, y]` from
        /// that point, in the units of `points`. Left out while `inside`
        /// gives the inner edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inner: Option<Vec<[f64; 2]>>,
        /// The outer softness point of each point, as `inner`. Left out
        /// while `outside` gives the outer edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outer: Option<Vec<[f64; 2]>>,
    },
    /// A line through the middle of the window. The key is 1 above it and
    /// goes to 0 below it.
    Gradient {
        /// The softness below the line: 100 pixels of the timeline a step.
        /// Usual: 2.
        soft: f64,
    },
}

/// The shape of a new window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Linear,
    Circle,
    Polygon,
    Curve,
    Gradient,
}

impl WindowKind {
    pub const ALL: [Self; 5] = [
        Self::Linear,
        Self::Circle,
        Self::Polygon,
        Self::Curve,
        Self::Gradient,
    ];
}

impl WindowShape {
    pub fn kind(&self) -> WindowKind {
        match self {
            Self::Linear { .. } => WindowKind::Linear,
            Self::Circle { .. } => WindowKind::Circle,
            Self::Polygon { .. } => WindowKind::Polygon,
            Self::Curve { .. } => WindowKind::Curve,
            Self::Gradient { .. } => WindowKind::Gradient,
        }
    }
}

impl GradeWindow {
    pub fn new(kind: WindowKind, [w, h]: [f64; 2]) -> Self {
        let shape = match kind {
            WindowKind::Linear => WindowShape::Linear {
                soft: [1.25; 4],
                points: [[-0.2, -0.2], [-0.2, 0.2], [0.2, 0.2], [0.2, -0.2]],
            },
            WindowKind::Circle => WindowShape::Circle {
                soft: 0.015 * w.hypot(h) / 16.0,
            },
            WindowKind::Polygon => WindowShape::Polygon {
                points: vec![[-0.25, -0.25], [-0.25, 0.25], [0.25, 0.25], [0.25, -0.25]],
                inside: 0.0,
                outside: 0.0,
            },
            WindowKind::Curve => WindowShape::Curve {
                points: Vec::new(),
                soft: 0.0,
                inside: 0.0,
                outside: 0.0,
                inner: None,
                outer: None,
            },
            WindowKind::Gradient => WindowShape::Gradient { soft: 2.0 },
        };
        Self {
            shape,
            on: true,
            name: String::new(),
            invert: false,
            mask: false,
            size: 50.0,
            aspect: 50.0,
            pan: 50.0,
            tilt: 50.0,
            rotate: 0.0,
            opacity: 100.0,
            track: None,
            follow: None,
            moves: Vec::new(),
            keys: Vec::new(),
            auto_key: false,
        }
    }

    pub fn fixed(frame: [f64; 2]) -> Vec<Self> {
        WindowKind::ALL
            .map(|kind| Self {
                on: false,
                ..Self::new(kind, frame)
            })
            .into()
    }
}

/// The key that a corrector or a key mixer gives out. A corrector with no
/// window, no qualifier and no key input has the key 1 everywhere. The key
/// out is `gain` times the key plus `offset`, or 1 minus that with
/// `invert`, kept from 0 to 1. The corrector changes its input by that
/// share of its change. A layer mixer puts the whole change of the
/// corrector over the inputs before it, by that share.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyOutput {
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
    /// Usual: off.
    pub invert: bool,
}

impl Default for KeyOutput {
    fn default() -> Self {
        Self {
            gain: 1.0,
            offset: 0.0,
            invert: false,
        }
    }
}

impl KeyOutput {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key).clamp(0.0, 1.0)
    }
}

fn scaled_key((gain, offset, invert): (f64, f64, bool), key: f64) -> f64 {
    let v = gain * key + offset;
    if invert { 1.0 - v } else { v }
}

/// The Magic Mask of a corrector. Clicks on a person or a thing make a
/// mask of that subject on the frame of the clicks. The mask, the windows
/// and the qualifier of the corrector make its key together: the key is
/// where all of them are. On a frame with no map, the mask is empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MagicMask {
    /// The clicks, in the order that they came. With no click, the mask
    /// keeps only Invert Mask, Quality and the Matte Finesse.
    pub clicks: Vec<MaskClick>,
    /// Invert Mask: the mask is where the subjects are not. Left out when
    /// off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Quality: the model that makes the maps. Left out for `faster`.
    #[serde(default, skip_serializing_if = "MaskQuality::is_usual")]
    pub quality: MaskQuality,
    /// Matte Finesse: the changes of the mask after the maps. Left out when
    /// all its values are the defaults.
    #[serde(default, skip_serializing_if = "MaskFinesse::is_usual")]
    pub finesse: MaskFinesse,
    /// The reference frame: the frame of the first click on the mask when
    /// it had no click. Tracks start on it. It stays after a delete of that
    /// click. Left out before the first click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<i64>,
    /// The first and the last frame that the tracks reached. Left out
    /// before a track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<[i64; 2]>,
    /// The first and the last tracked frame whose maps are current. The
    /// other tracked frames need a track again. Left out when no tracked
    /// frame is current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<[i64; 2]>,
    /// One map for each subject on each frame that has clicks of it that
    /// are on, and on each frame that a track of it reached. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<MaskMap>,
    /// The paint strokes, in the order that they came, 256 at most. Each
    /// acts on its frame only, after the maps and before the Matte Finesse.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<MaskStroke>,
}

/// A paint stroke of a Magic Mask: a line with round ends and a hard edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskStroke {
    /// The source frame of the stroke, counted as the `frame` of a
    /// `GradeKey` is.
    pub frame: i64,
    /// The points of its middle line, 1 to 2048, each `[x, y]` from 0 to 1
    /// across and down the frame. One point gives a round dot.
    pub points: Vec<[f64; 2]>,
    /// Its width, from 0 to 1, as a part of the frame width. A stroke is at
    /// least one pixel wide.
    pub width: f64,
    /// A Subtract Paint Stroke: the mask is 0 under it. Left out for an Add
    /// Paint Stroke, under which the mask is 1.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subtract: bool,
}

impl MagicMask {
    pub fn stale(&self) -> impl Iterator<Item = i64> + '_ {
        let [a, b] = self.tracked.unwrap_or([1, 0]);
        let current = self.current;
        (a..=b).filter(move |f| current.is_none_or(|[c, d]| !(c..=d).contains(f)))
    }
}

/// The Quality of a Magic Mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskQuality {
    /// A looser mask, made quickly by SAM 2.1 tiny.
    #[default]
    Faster,
    /// More detail, made by SAM 2.1 large.
    Better,
}

impl MaskQuality {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// The Matte Finesse of a Magic Mask. Mode works first, then Blur Radius,
/// then In/Out Ratio, then Black Clip and White Clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskFinesse {
    /// Mode: what Radius does to the edge of the mask.
    pub mode: MorphMode,
    /// Shape: the shape that the edge moves by.
    pub shape: MorphShape,
    /// Radius: how many pixels of the timeline frame the edge moves, from 0
    /// to 5. 0 for no change.
    pub radius: u32,
    /// Iterations: how many times Mode works, from 1 to 30.
    pub iterations: u32,
    /// Blur Radius: a blur of the mask, from 0 to 2000. 0 for none.
    pub blur_radius: f64,
    /// In/Out Ratio, from -100 to 100. Below 0 the soft edge goes toward 0,
    /// as Black Clip does. Above 0 it goes toward 1, as White Clip does.
    pub in_out_ratio: f64,
    /// Black Clip, from 0 to 100: the values below it go to 0, and the
    /// others spread out to 1.
    pub black_clip: f64,
    /// White Clip, from 0 to 100: the values above it go to 1, and the
    /// others spread out from 0.
    pub white_clip: f64,
}

impl Default for MaskFinesse {
    fn default() -> Self {
        Self {
            mode: MorphMode::Shrink,
            shape: MorphShape::Circle,
            radius: 0,
            iterations: 1,
            blur_radius: 0.0,
            in_out_ratio: 0.0,
            black_clip: 0.0,
            white_clip: 100.0,
        }
    }
}

impl MaskFinesse {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// What the Radius of a Matte Finesse does to the edge of a mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MorphMode {
    /// The mask gets smaller: each value is the lowest under the shape.
    Shrink,
    /// The mask gets larger: each value is the highest under the shape.
    Grow,
    /// Shrink, then Grow: small light parts go.
    Opening,
    /// Grow, then Shrink: small dark holes go.
    Closing,
}

/// The shape that the edge of a mask moves by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MorphShape {
    /// A square of side 2 × Radius + 1.
    Square,
    /// The pixels no more than Radius from the middle.
    Circle,
    /// The pixels whose steps across and down add up to no more than
    /// Radius.
    Diamond,
}

/// A click of the Magic Mask.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskClick {
    /// The source frame of the click, counted as the `frame` of a
    /// `GradeKey` is.
    pub frame: i64,
    /// The place of the click, `[x, y]`, from 0 to 1 across and down the
    /// frame.
    pub at: [f64; 2],
    /// A negative click takes the part under it away from its subject.
    /// Left out for a positive click.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
    /// The subject of the click, from 1. The mask is all the subjects
    /// together.
    pub subject: u32,
    /// Off, the click does not act. Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
}

/// The map of one subject on one frame. The model gives 256 by 256 values
/// over the frame. The mask is where these values, scaled to the frame
/// size, are above 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskMap {
    /// The source frame of the map.
    pub frame: i64,
    /// The subject of the map.
    pub subject: u32,
    /// The name of the map in the mask store of the cache folder.
    pub name: String,
    /// The frame of the clicks that a track carried to this frame. Left
    /// out for a map of the clicks on its own frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
}

/// How the key input of a corrector takes the key that comes in. The key
/// in is `gain` times the key plus `offset`, or 1 minus that with
/// `invert`. With no window on, the key of the corrector comes from the
/// key in alone. With a window on, in Matte the key is where the key in
/// and the key of the windows both are, and with `mask` where either is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyInput {
    /// Usual: off.
    pub invert: bool,
    /// The key in adds to the key of the windows. Off, it is Matte. Usual:
    /// off.
    pub mask: bool,
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
    /// A blur of the key in, from -1 to 1. Each step blurs by 0.00844 of
    /// the frame height. 0 and below give no blur. Usual: 0.
    pub blur: f64,
    /// From -1 to 1. Above 0 the blur is less high, and below 0 less
    /// wide. Usual: 0.
    pub blur_ratio: f64,
}

impl Default for KeyInput {
    fn default() -> Self {
        Self {
            invert: false,
            mask: false,
            gain: 1.0,
            offset: 0.0,
            blur: 0.0,
            blur_ratio: 0.0,
        }
    }
}

impl KeyInput {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key)
    }
}

pub const QUALIFIER_HUE_STEP: f64 = 3.6;
pub const QUALIFIER_SAT_SCALE: f64 = 0.4115;
pub const QUALIFIER_LUM_MIDDLE: f64 = 0.5;
pub const QUALIFIER_LUM_SCALE: f64 = 0.25;
pub const QUALIFIER_LUMA: [f64; 3] = [0.299, 0.587, 0.114];
pub const QUALIFIER_CHROMA: [f64; 2] = [1.402, 1.772];
pub const QUALIFIER_SYM_HARD: [f64; 2] = [30.0, 70.0];
pub const QUALIFIER_SYM_SPAN: f64 = 20.0;
pub const QUALIFIER_RGB_PICK: [f64; 2] = [2.0, 1.0];
pub const QUALIFIER_LUM_PICK: [f64; 2] = [5.0, 2.5];

pub const MAX_QUALIFIER_STROKES: usize = 64;
pub const MAX_STROKE_SAMPLES: usize = 32;
pub const MAX_STROKE_POINTS: usize = 128;

/// What a qualifier reads from the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualifierMode {
    /// The hue, the saturation and the luminance.
    #[default]
    Hsl,
    /// The red, the green and the blue. The key is the smallest key of the
    /// channels that are on.
    Rgb,
    /// The luminance alone: `hsl` with the hue and the saturation off.
    Lum,
    /// A 3D color-volume key built from positive and negative strokes.
    #[serde(rename = "3d")]
    ThreeD,
}

/// The color space of the 3D qualifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Qualifier3dSpace {
    #[default]
    Yuv,
    Hsl,
    Hsp,
    Lab,
}

impl Qualifier3dSpace {
    pub const ALL: [Self; 4] = [Self::Yuv, Self::Hsl, Self::Hsp, Self::Lab];

    pub fn code(self) -> u32 {
        match self {
            Self::Yuv => 0,
            Self::Hsl => 1,
            Self::Hsp => 2,
            Self::Lab => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Yuv => "YUV",
            Self::Hsl => "HSL",
            Self::Hsp => "HSP",
            Self::Lab => "LAB",
        }
    }
}

/// The falloff preset of the 3D qualifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Qualifier3dMode {
    Soft,
    #[default]
    Flat,
    Tight,
    Luma,
}

impl Qualifier3dMode {
    pub const ALL: [Self; 4] = [Self::Soft, Self::Flat, Self::Tight, Self::Luma];

    pub fn code(self) -> u32 {
        match self {
            Self::Soft => 0,
            Self::Flat => 1,
            Self::Tight => 2,
            Self::Luma => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Flat => "Flat",
            Self::Tight => "Tight",
            Self::Luma => "Luma",
        }
    }
}

/// How the qualifier picker changes the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualifierPickOp {
    /// Replace the selection with the sampled pixel or drag stroke.
    #[default]
    Pick,
    /// Add Color Range: widen the inner range, or add a positive 3D stroke.
    Add,
    /// Subtract Color Range: narrow the range, or add a negative 3D stroke.
    Subtract,
    /// Add Softness: widen the outer soft edge around the sampled values.
    AddSoft,
    /// Subtract Softness: narrow the outer soft edge around the sampled
    /// values.
    SubtractSoft,
}

/// One sampled stroke of the 3D qualifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QualifierStroke {
    /// On: add these colors to the key. Off: subtract them from the key.
    pub add: bool,
    /// Whether this stroke contributes to the 3D key.
    pub enabled: bool,
    /// Normalized `[x, y]` viewer points along the stroke, from 0 to 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    /// Sampled float RGB colors along the stroke.
    pub samples: Vec<[f64; 3]>,
    /// The average float RGB color of the stroke.
    pub average: [f64; 3],
}

/// The qualifier of a corrector: a key from the colors of the picture that
/// comes into the corrector. In `hsl`, the hue is the angle of the Rec. 601
/// chroma, the saturation 0.4115 times its length, and the luminance 0.5
/// plus a quarter of the Rec. 601 luma. In `rgb`, each channel is 0.5 plus
/// a quarter of its value. In `3d`, positive and negative strokes define a
/// 3D color volume in `space_3d`. The values of the ranges are from 0 to
/// 100. In `hsl` and `lum`, the key is the product of the parts that are
/// on. In `rgb`, it is the smallest key of the channels that are on. It is
/// 1 with no part on. Each soft edge falls as a smoothstep. With a window
/// on, in Matte the key is where the qualifier and the windows both are,
/// and with `mask` where either is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Qualifier {
    /// What the qualifier reads. Usual: `hsl`.
    pub mode: QualifierMode,
    /// The middle of the hue range. 3.6 times it is the angle in degrees.
    /// Usual: 50.
    pub hue_center: f64,
    /// The width of the hue range. 3.6 times it is the range in degrees.
    /// Usual: 100.
    pub hue_width: f64,
    /// The soft edge on both sides of the hue range, at most 2 times
    /// `hue_width`. 1.8 times it is its half in degrees. Usual: 0.
    pub hue_soft: f64,
    /// Below 50, the soft edge on the side of the larger angles is
    /// shorter, and at 30 and below it ends hard. Above 50, the soft edge
    /// on the other side is, and at 70 and above. Usual: 50.
    pub hue_sym: f64,
    /// The lowest saturation of the range. Usual: 0.
    pub sat_low: f64,
    /// The highest saturation of the range. Usual: 100.
    pub sat_high: f64,
    /// The soft edge at `sat_low`, half below it and half above it.
    /// Usual: 0.
    pub sat_low_soft: f64,
    /// The soft edge at `sat_high`. Usual: 0.
    pub sat_high_soft: f64,
    /// The lowest luminance of the range. Usual: 0.
    pub lum_low: f64,
    /// The highest luminance of the range. Usual: 100.
    pub lum_high: f64,
    /// The soft edge at `lum_low`. Usual: 0.
    pub lum_low_soft: f64,
    /// The soft edge at `lum_high`. Usual: 0.
    pub lum_high_soft: f64,
    /// The lowest red of the range of `rgb`. Usual: 0.
    pub red_low: f64,
    /// The highest red of the range of `rgb`. Usual: 100.
    pub red_high: f64,
    /// The soft edge at `red_low`, half below it and half above it.
    /// Usual: 0.
    pub red_low_soft: f64,
    /// The soft edge at `red_high`. Usual: 0.
    pub red_high_soft: f64,
    /// The lowest green of the range of `rgb`. Usual: 0.
    pub green_low: f64,
    /// The highest green of the range of `rgb`. Usual: 100.
    pub green_high: f64,
    /// The soft edge at `green_low`, half below it and half above it.
    /// Usual: 0.
    pub green_low_soft: f64,
    /// The soft edge at `green_high`. Usual: 0.
    pub green_high_soft: f64,
    /// The lowest blue of the range of `rgb`. Usual: 0.
    pub blue_low: f64,
    /// The highest blue of the range of `rgb`. Usual: 100.
    pub blue_high: f64,
    /// The soft edge at `blue_low`, half below it and half above it.
    /// Usual: 0.
    pub blue_low_soft: f64,
    /// The soft edge at `blue_high`. Usual: 0.
    pub blue_high_soft: f64,
    /// The hue part is on. Usual: on.
    pub hue: bool,
    /// The saturation part is on. Usual: on.
    pub sat: bool,
    /// The luminance part is on. Usual: on.
    pub lum: bool,
    /// The red part of `rgb` is on. Usual: on.
    pub red: bool,
    /// The green part of `rgb` is on. Usual: on.
    pub green: bool,
    /// The blue part of `rgb` is on. Usual: on.
    pub blue: bool,
    /// The key of the qualifier is turned over: 1 minus it. Usual: off.
    pub invert: bool,
    /// The gain of the key of the qualifier in the key of the corrector,
    /// from 0 to 2. Usual: 1.
    pub gain: f64,
    /// The offset of the key of the qualifier in the key of the corrector,
    /// from -1 to 1. Usual: 0.
    pub offset: f64,
    /// The key with `gain` and `offset` is turned over: 1 minus it. Usual:
    /// off.
    pub key_invert: bool,
    /// The key of the qualifier adds to the key of the windows. Off, it is
    /// Matte. Usual: off.
    pub mask: bool,
    /// The color space of `3d`. Usual: `yuv`.
    pub space_3d: Qualifier3dSpace,
    /// The falloff preset of `3d`. Usual: `flat`.
    pub mode_3d: Qualifier3dMode,
    /// The spill suppression of `3d`, from 0 to 1. Usual: 0.
    pub despill: f64,
    /// The chroma tolerance of `3d`, from -160 to 160. Usual: 0.
    pub chroma_tolerance: f64,
    /// The chroma softness of `3d`, from 0 to 100. Usual: 25.
    pub chroma_softness: f64,
    /// Scale the chroma softness of `3d` with stroke spread. Usual: on.
    pub adaptive_softness: bool,
    /// Horizontal chroma shift of `3d`, from -2 to 2. Usual: 0.
    pub chroma_x: f64,
    /// Vertical chroma shift of `3d`, from -2 to 2. Usual: 0.
    pub chroma_y: f64,
    /// Chroma rotation of `3d` in degrees, from -360 to 360. Usual: 0.
    pub chroma_angle: f64,
    /// Low luma offset of `3d`, from -1 to 1. Usual: 0.
    pub luma_low_3d: f64,
    /// High luma offset of `3d`, from -1 to 1. Usual: 0.
    pub luma_high_3d: f64,
    /// Low luma softness of `3d`, from 0 to 100. Usual: 20.
    pub luma_low_soft_3d: f64,
    /// High luma softness of `3d`, from 0 to 100. Usual: 20.
    pub luma_high_soft_3d: f64,
    /// The sampled strokes of `3d`. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<QualifierStroke>,
}

impl Default for Qualifier {
    fn default() -> Self {
        Self {
            mode: QualifierMode::Hsl,
            hue_center: 50.0,
            hue_width: 100.0,
            hue_soft: 0.0,
            hue_sym: 50.0,
            sat_low: 0.0,
            sat_high: 100.0,
            sat_low_soft: 0.0,
            sat_high_soft: 0.0,
            lum_low: 0.0,
            lum_high: 100.0,
            lum_low_soft: 0.0,
            lum_high_soft: 0.0,
            red_low: 0.0,
            red_high: 100.0,
            red_low_soft: 0.0,
            red_high_soft: 0.0,
            green_low: 0.0,
            green_high: 100.0,
            green_low_soft: 0.0,
            green_high_soft: 0.0,
            blue_low: 0.0,
            blue_high: 100.0,
            blue_low_soft: 0.0,
            blue_high_soft: 0.0,
            hue: true,
            sat: true,
            lum: true,
            red: true,
            green: true,
            blue: true,
            invert: false,
            gain: 1.0,
            offset: 0.0,
            key_invert: false,
            mask: false,
            space_3d: Qualifier3dSpace::Yuv,
            mode_3d: Qualifier3dMode::Flat,
            despill: 0.0,
            chroma_tolerance: 0.0,
            chroma_softness: 25.0,
            adaptive_softness: true,
            chroma_x: 0.0,
            chroma_y: 0.0,
            chroma_angle: 0.0,
            luma_low_3d: 0.0,
            luma_high_3d: 0.0,
            luma_low_soft_3d: 20.0,
            luma_high_soft_3d: 20.0,
            strokes: Vec::new(),
        }
    }
}

impl Qualifier {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn row_usual(&self) -> bool {
        let usual = Self::default();
        self.gain == usual.gain
            && self.offset == usual.offset
            && self.key_invert == usual.key_invert
            && self.mask == usual.mask
    }

    pub fn palette_usual(&self) -> bool {
        let usual = Self::default();
        Self {
            gain: usual.gain,
            offset: usual.offset,
            key_invert: usual.key_invert,
            mask: usual.mask,
            ..self.clone()
        } == usual
    }

    pub fn parts(&self) -> [bool; 3] {
        match self.mode {
            QualifierMode::Hsl => [self.hue, self.sat, self.lum],
            QualifierMode::Lum => [false, false, self.lum],
            QualifierMode::Rgb => [self.red, self.green, self.blue],
            QualifierMode::ThreeD => [true, true, true],
        }
    }

    pub fn all_on(&self) -> bool {
        self.mode != QualifierMode::Lum && self.parts().iter().all(|on| *on)
    }

    pub fn place(value: f64) -> f64 {
        100.0 * (QUALIFIER_LUM_MIDDLE + QUALIFIER_LUM_SCALE * value)
    }

    pub fn picked(self, rgb: [f64; 3]) -> Option<Self> {
        self.picked_many(QualifierPickOp::Pick, Vec::new(), &[rgb])
    }

    pub fn picked_many(
        mut self,
        op: QualifierPickOp,
        points: Vec<[f64; 2]>,
        colors: &[[f64; 3]],
    ) -> Option<Self> {
        if colors.is_empty() {
            return Some(self);
        }
        let span = |vals: &[f64]| {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for &v in vals {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            (lo, hi)
        };
        let adjust_range = |cur: [f64; 4], (lo, hi): (f64, f64), [half, soft]: [f64; 2]| {
            let at = |e: f64| e.clamp(0.0, 100.0);
            let untouched = cur[0] == 0.0 && cur[1] == 100.0 && cur[2] == 0.0 && cur[3] == 0.0;
            match op {
                QualifierPickOp::Pick => [at(lo - half), at(hi + half), soft, soft],
                QualifierPickOp::Add => {
                    if untouched {
                        [at(lo - half), at(hi + half), soft, soft]
                    } else {
                        [
                            cur[0].min(at(lo - half)),
                            cur[1].max(at(hi + half)),
                            cur[2].max(soft),
                            cur[3].max(soft),
                        ]
                    }
                }
                QualifierPickOp::Subtract => {
                    let mid = 0.5 * (cur[0] + cur[1]);
                    let smid = 0.5 * (lo + hi);
                    if smid <= mid {
                        let next = at(hi + soft);
                        [cur[0].max(next).min(cur[1]), cur[1], cur[2], cur[3]]
                    } else {
                        let next = at(lo - soft);
                        [cur[0], cur[1].min(next).max(cur[0]), cur[2], cur[3]]
                    }
                }
                QualifierPickOp::AddSoft => {
                    let mut low_s = cur[2];
                    let mut high_s = cur[3];
                    if lo < cur[0] {
                        low_s = low_s.max((2.0 * (cur[0] - lo)).clamp(0.0, 100.0));
                    }
                    if hi > cur[1] {
                        high_s = high_s.max((2.0 * (hi - cur[1])).clamp(0.0, 100.0));
                    }
                    if lo >= cur[0] && hi <= cur[1] {
                        low_s = (low_s + soft).min(100.0);
                        high_s = (high_s + soft).min(100.0);
                    }
                    [cur[0], cur[1], low_s, high_s]
                }
                QualifierPickOp::SubtractSoft => {
                    let mut low_s = cur[2];
                    let mut high_s = cur[3];
                    if lo < cur[0] {
                        low_s = low_s.min((2.0 * (cur[0] - hi).max(0.0)).clamp(0.0, 100.0));
                    }
                    if hi > cur[1] {
                        high_s = high_s.min((2.0 * (lo - cur[1]).max(0.0)).clamp(0.0, 100.0));
                    }
                    if lo >= cur[0] && hi <= cur[1] {
                        low_s = (low_s - soft).max(0.0);
                        high_s = (high_s - soft).max(0.0);
                    }
                    [cur[0], cur[1], low_s, high_s]
                }
            }
        };
        match self.mode {
            QualifierMode::Hsl => None,
            QualifierMode::Lum => {
                let [r, g, b] = QUALIFIER_LUMA;
                let vals: Vec<f64> = colors
                    .iter()
                    .map(|c| Self::place(r * c[0] + g * c[1] + b * c[2]))
                    .collect();
                let cur = [
                    self.lum_low,
                    self.lum_high,
                    self.lum_low_soft,
                    self.lum_high_soft,
                ];
                let [low, high, low_soft, high_soft] =
                    adjust_range(cur, span(&vals), QUALIFIER_LUM_PICK);
                self.lum_low = low;
                self.lum_high = high;
                self.lum_low_soft = low_soft;
                self.lum_high_soft = high_soft;
                Some(self)
            }
            QualifierMode::Rgb => {
                let cur = [
                    [
                        self.red_low,
                        self.red_high,
                        self.red_low_soft,
                        self.red_high_soft,
                    ],
                    [
                        self.green_low,
                        self.green_high,
                        self.green_low_soft,
                        self.green_high_soft,
                    ],
                    [
                        self.blue_low,
                        self.blue_high,
                        self.blue_low_soft,
                        self.blue_high_soft,
                    ],
                ];
                let spans: [(f64, f64); 3] = std::array::from_fn(|ch| {
                    let vals: Vec<f64> = colors.iter().map(|c| Self::place(c[ch])).collect();
                    span(&vals)
                });
                let next = if op == QualifierPickOp::Subtract {
                    let mut best_ch = 0usize;
                    let mut best_dist = -1.0f64;
                    for ch in 0..3 {
                        let mid = 0.5 * (cur[ch][0] + cur[ch][1]);
                        let smid = 0.5 * (spans[ch].0 + spans[ch].1);
                        let dist = (smid - mid).abs();
                        if dist > best_dist {
                            best_dist = dist;
                            best_ch = ch;
                        }
                    }
                    let mut out = cur;
                    out[best_ch] = adjust_range(cur[best_ch], spans[best_ch], QUALIFIER_RGB_PICK);
                    out
                } else {
                    std::array::from_fn(|ch| adjust_range(cur[ch], spans[ch], QUALIFIER_RGB_PICK))
                };
                [
                    self.red_low,
                    self.red_high,
                    self.red_low_soft,
                    self.red_high_soft,
                ] = next[0];
                [
                    self.green_low,
                    self.green_high,
                    self.green_low_soft,
                    self.green_high_soft,
                ] = next[1];
                [
                    self.blue_low,
                    self.blue_high,
                    self.blue_low_soft,
                    self.blue_high_soft,
                ] = next[2];
                Some(self)
            }
            QualifierMode::ThreeD => {
                match op {
                    QualifierPickOp::AddSoft => {
                        self.chroma_softness = (self.chroma_softness + 5.0).min(100.0);
                        return Some(self);
                    }
                    QualifierPickOp::SubtractSoft => {
                        self.chroma_softness = (self.chroma_softness - 5.0).max(0.0);
                        return Some(self);
                    }
                    QualifierPickOp::Pick => {
                        self.strokes.clear();
                    }
                    QualifierPickOp::Add | QualifierPickOp::Subtract => {}
                }
                let samples = downsample_colors(colors, MAX_STROKE_SAMPLES);
                let mut sum = [0.0; 3];
                for c in colors {
                    for k in 0..3 {
                        sum[k] += c[k];
                    }
                }
                let n = colors.len().max(1) as f64;
                let average = sum.map(|v| v / n);
                let pts = downsample_points(&points, MAX_STROKE_POINTS);
                let stroke = QualifierStroke {
                    add: op != QualifierPickOp::Subtract,
                    enabled: true,
                    points: pts,
                    samples,
                    average,
                };
                if self.strokes.len() >= MAX_QUALIFIER_STROKES {
                    self.strokes.remove(0);
                }
                self.strokes.push(stroke);
                Some(self)
            }
        }
    }

    pub fn with_hue_width(self, width: f64) -> Self {
        Self {
            hue_width: width,
            hue_soft: self.hue_soft.min(2.0 * width),
            ..self
        }
    }

    pub fn with_hue_soft(self, soft: f64) -> Self {
        Self {
            hue_soft: soft,
            hue_width: self.hue_width.max(soft / 2.0),
            ..self
        }
    }

    pub fn hue_edges(&self) -> [f64; 4] {
        let half = self.hue_width * QUALIFIER_HUE_STEP / 2.0;
        let soft = self.hue_soft * QUALIFIER_HUE_STEP / 2.0;
        let inner = (half - soft).max(0.0);
        let span = half + soft - inner;
        let [hard_low, hard_high] = QUALIFIER_SYM_HARD;
        let share = |v: f64| (v / QUALIFIER_SYM_SPAN).clamp(0.0, 1.0);
        [
            self.hue_center * QUALIFIER_HUE_STEP,
            inner,
            inner + span * share(self.hue_sym - hard_low),
            inner + span * share(hard_high - self.hue_sym),
        ]
    }

    pub fn range_edges(low: f64, high: f64, low_soft: f64, high_soft: f64) -> [f64; 4] {
        let edge = |e: f64, s: f64| {
            let (e, s) = (e / 100.0, s / 100.0);
            [(e - s / 2.0).max(0.0), (e + s / 2.0).min(1.0)]
        };
        let [a, b] = edge(low, low_soft);
        let [c, d] = edge(high, high_soft);
        [a, b, c, d]
    }

    pub fn sat_edges(&self) -> [f64; 4] {
        Self::range_edges(
            self.sat_low,
            self.sat_high,
            self.sat_low_soft,
            self.sat_high_soft,
        )
    }

    pub fn lum_edges(&self) -> [f64; 4] {
        Self::range_edges(
            self.lum_low,
            self.lum_high,
            self.lum_low_soft,
            self.lum_high_soft,
        )
    }

    pub fn rgb_edges(&self) -> [[f64; 4]; 3] {
        [
            Self::range_edges(
                self.red_low,
                self.red_high,
                self.red_low_soft,
                self.red_high_soft,
            ),
            Self::range_edges(
                self.green_low,
                self.green_high,
                self.green_low_soft,
                self.green_high_soft,
            ),
            Self::range_edges(
                self.blue_low,
                self.blue_high,
                self.blue_low_soft,
                self.blue_high_soft,
            ),
        ]
    }

    pub fn pack_three_d_strokes(&self) -> (u32, Vec<f32>) {
        let mut data = Vec::new();
        let mut count = 0u32;
        let base_r = match self.mode_3d {
            Qualifier3dMode::Soft => 0.095,
            Qualifier3dMode::Flat => 0.060,
            Qualifier3dMode::Tight => 0.032,
            Qualifier3dMode::Luma => 0.0,
        };
        let luma_pad = match self.mode_3d {
            Qualifier3dMode::Soft => 0.12,
            Qualifier3dMode::Flat => 0.08,
            Qualifier3dMode::Tight => 0.04,
            Qualifier3dMode::Luma => 0.05,
        };
        let tol = 2.0_f64.powf((self.chroma_tolerance / 50.0).clamp(-3.2, 3.2));
        let core_r = (base_r * tol).max(0.002);
        let soft_base = (self.chroma_softness / 100.0) * 0.18;
        let lsoft = (self.luma_low_soft_3d / 100.0) * 0.4;
        let hsoft = (self.luma_high_soft_3d / 100.0) * 0.4;
        let rad = self.chroma_angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        for s in self.strokes.iter().filter(|s| s.enabled) {
            let src: &[[f64; 3]] = match s.samples.is_empty() {
                true => std::slice::from_ref(&s.average),
                false => &s.samples,
            };
            let pts: Vec<[f64; 3]> = src
                .iter()
                .take(MAX_STROKE_SAMPLES)
                .map(|&c| three_d_coords(c, self.space_3d))
                .collect();
            let n = pts.len().max(1) as f64;
            let (mut min_l, mut max_l) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut mean_x, mut mean_y) = (0.0, 0.0);
            for &[l, x, y] in &pts {
                min_l = min_l.min(l);
                max_l = max_l.max(l);
                mean_x += x;
                mean_y += y;
            }
            mean_x /= n;
            mean_y /= n;
            let spread = pts
                .iter()
                .map(|&[_, x, y]| (x - mean_x).hypot(y - mean_y))
                .sum::<f64>()
                / n;
            let adaptive = self.adaptive_softness
                && matches!(self.mode_3d, Qualifier3dMode::Soft | Qualifier3dMode::Flat);
            let soft_w = match adaptive {
                true => soft_base * (0.75 + 2.5 * spread).clamp(0.75, 2.5),
                false => soft_base,
            };
            let lo = min_l - luma_pad + self.luma_low_3d;
            let hi = max_l + luma_pad + self.luma_high_3d;
            data.push(if s.add { 1.0 } else { -1.0 });
            data.push(pts.len() as f32);
            data.push(core_r as f32);
            data.push(soft_w as f32);
            data.push(lo as f32);
            data.push(hi as f32);
            data.push(lsoft as f32);
            data.push(hsoft as f32);
            for &[_, x, y] in &pts {
                let dx = x - mean_x;
                let dy = y - mean_y;
                let rx = mean_x + dx * cos_a - dy * sin_a + self.chroma_x;
                let ry = mean_y + dx * sin_a + dy * cos_a + self.chroma_y;
                data.push(rx as f32);
                data.push(ry as f32);
            }
            count += 1;
        }
        (count, data)
    }

    pub fn despill_chroma(&self) -> Option<[f64; 3]> {
        if self.mode != QualifierMode::ThreeD || self.despill <= 0.0 {
            return None;
        }
        let mut sum = [0.0; 3];
        let mut count = 0usize;
        for s in self.strokes.iter().filter(|s| s.enabled && s.add) {
            for k in 0..3 {
                sum[k] += s.average[k];
            }
            count += 1;
        }
        if count == 0 {
            return None;
        }
        Some(sum.map(|v| v / count as f64))
    }
}

pub fn three_d_coords(rgb: [f64; 3], space: Qualifier3dSpace) -> [f64; 3] {
    let [r, g, b] = rgb;
    match space {
        Qualifier3dSpace::Yuv => {
            let [wr, wg, wb] = QUALIFIER_LUMA;
            let [cr_d, cb_d] = QUALIFIER_CHROMA;
            let y = wr * r + wg * g + wb * b;
            let u = (b - y) / cb_d;
            let v = (r - y) / cr_d;
            [y, u, v]
        }
        Qualifier3dSpace::Hsl => {
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let l = 0.5 * (mx + mn);
            let d = mx - mn;
            let sat = if d <= 1e-6 {
                0.0
            } else {
                (d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4)).clamp(0.0, 1.0)
            };
            let h = rgb_hue_rad(r, g, b, mx, d);
            [l, 0.5 * sat * h.cos(), 0.5 * sat * h.sin()]
        }
        Qualifier3dSpace::Hsp => {
            let [wr, wg, wb] = QUALIFIER_LUMA;
            let p2 = wr * r * r.abs() + wg * g * g.abs() + wb * b * b.abs();
            let p = p2.signum() * p2.abs().sqrt();
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let d = mx - mn;
            let sat = if mx.abs() <= 1e-6 {
                0.0
            } else {
                (d / mx.abs()).clamp(0.0, 1.0)
            };
            let h = rgb_hue_rad(r, g, b, mx, d);
            [p, 0.5 * sat * h.cos(), 0.5 * sat * h.sin()]
        }
        Qualifier3dSpace::Lab => {
            let lin = |v: f64| v.signum() * v.abs().powf(2.2);
            let (lr, lg, lb) = (lin(r), lin(g), lin(b));
            let x = (0.4124564 * lr + 0.3575761 * lg + 0.1804375 * lb) / 0.95047;
            let y = 0.2126729 * lr + 0.7151522 * lg + 0.0721750 * lb;
            let z = (0.0193339 * lr + 0.1191920 * lg + 0.9503041 * lb) / 1.08883;
            let f = |t: f64| {
                if t > 0.008856 {
                    t.cbrt()
                } else {
                    7.787 * t + 16.0 / 116.0
                }
            };
            let (fx, fy, fz) = (f(x), f(y), f(z));
            let l = (116.0 * fy - 16.0) / 100.0;
            let a = (5.0 * (fx - fy)) / 1.28;
            let b_c = (2.0 * (fy - fz)) / 1.28;
            [l, a, b_c]
        }
    }
}

fn rgb_hue_rad(r: f64, g: f64, b: f64, mx: f64, d: f64) -> f64 {
    if d <= 1e-6 {
        return 0.0;
    }
    let h = if (mx - r).abs() <= 1e-9 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (mx - g).abs() <= 1e-9 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h * (std::f64::consts::PI / 3.0)
}

fn downsample_colors(colors: &[[f64; 3]], limit: usize) -> Vec<[f64; 3]> {
    if colors.len() <= limit {
        return colors.to_vec();
    }
    let last = colors.len() - 1;
    (0..limit).map(|i| colors[i * last / (limit - 1)]).collect()
}

fn downsample_points(points: &[[f64; 2]], limit: usize) -> Vec<[f64; 2]> {
    if points.len() <= limit {
        return points.to_vec();
    }
    let last = points.len() - 1;
    (0..limit).map(|i| points[i * last / (limit - 1)]).collect()
}

/// How an input of a key mixer takes its key. The key in is `gain` times
/// the key plus `offset`, or 1 minus that with `invert`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyMix {
    /// Usual: off.
    pub invert: bool,
    /// The key in limits the mix to where it is. Off, it is Mask: the key
    /// in adds to the mix. Usual: off.
    pub matte: bool,
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
}

impl Default for KeyMix {
    fn default() -> Self {
        Self {
            invert: false,
            matte: false,
            gain: 1.0,
            offset: 0.0,
        }
    }
}

impl KeyMix {
    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key)
    }
}

/// A keyframe of a corrector or a key mixer: every value of the node on
/// one frame, but the windows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeKey {
    /// On a clip, the source frame, counted as the `frame` of a `Keyframe`
    /// is. On the timeline grade, the frame of the timeline.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, from 0 to 10. 0 holds
    /// the values up to the next keyframe. 1 starts at one speed. 2 to 6
    /// start slowly, and 7 to 10 start fast.
    pub start: u8,
    /// How the blend to the next keyframe ends, from 0 to 10. 0 holds the
    /// values up to the next keyframe. 1 ends at one speed. 2 to 6 end
    /// slowly, and 7 to 10 end fast.
    pub end: u8,
    /// The values of a corrector on this frame. Left out at their usual
    /// values, and on a key mixer.
    #[serde(default, skip_serializing_if = "Corrector::is_usual")]
    pub values: Corrector,
    /// The Key Output of the node on this frame. Gain and offset blend as
    /// the values do. Invert changes on the frame of the next keyframe.
    /// Left out at its usual value.
    #[serde(default, skip_serializing_if = "KeyOutput::is_usual")]
    pub key: KeyOutput,
    /// The Key Input of a corrector on this frame. Gain, offset and the
    /// blur blend as the values do. Invert and mask change on the frame of
    /// the next keyframe. Left out at its usual value, and on a key mixer.
    #[serde(default, skip_serializing_if = "KeyInput::is_usual")]
    pub key_input: KeyInput,
    /// The qualifier of a corrector on this frame. The numbers blend as the
    /// values do. The mode, the switches, `invert`, `key_invert` and `mask`
    /// change on the frame of the next keyframe. Left out at its usual
    /// value, and on a key mixer.
    #[serde(default, skip_serializing_if = "Qualifier::is_usual")]
    pub qualifier: Qualifier,
    /// How each input of a key mixer takes its key on this frame, in the
    /// order of the inputs. Gain and offset blend as the values do. Invert
    /// and matte change on the frame of the next keyframe. A corrector
    /// leaves it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix: Vec<KeyMix>,
    /// A mark of Add EDL Marks on Tracks, on an edit of the timeline.
    /// Delete EDL Marks on Tracks removes only these marks. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

/// What a keyframe does up to the next keyframe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeKeyKind {
    /// Its values stay. The next keyframe changes them on its frame.
    Static,
    /// Its values blend into the values of the next keyframe, as its
    /// `start` and `end` shape the blend.
    #[default]
    Dynamic,
}

/// The `start` and `end` of each new keyframe of a grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicsProfile {
    /// From 0 to 10, as a keyframe's `start`.
    pub start: u8,
    /// From 0 to 10, as a keyframe's `end`.
    pub end: u8,
}

impl Default for DynamicsProfile {
    fn default() -> Self {
        Self { start: 1, end: 1 }
    }
}

impl DynamicsProfile {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// What a node of a grade does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum GradeTool {
    /// A primary correction of the picture on its input.
    Corrector(Box<Corrector>),
    /// It adds the change of each input to the picture that all inputs come
    /// from: the nearest node on the path of each input, or the source. An
    /// input that is that picture itself adds nothing.
    ParallelMixer,
    /// Each input goes over the mix of the inputs before it with `mode`, as
    /// a clip goes over the tracks below it. With `normal`, the last input
    /// shows.
    LayerMixer {
        /// How each input mixes with the inputs before it. Usual: `normal`.
        #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
        mode: BlendMode,
    },
    /// It mixes the keys of its inputs into one key at its key output. The
    /// inputs in Mask add first, in input order. Then each input in Matte
    /// limits the mix. `key` of the node acts on the mix. A key mixer takes
    /// no picture and gives none.
    KeyMixer {
        /// How each input takes its key, one for each input, in input
        /// order.
        mix: Vec<KeyMix>,
    },
    /// It splits the picture on its one input into its channels. RGB
    /// output 0 gives red, 1 green and 2 blue, each as a gray picture: R, G
    /// and B are that channel. It has no key input and no key output.
    Splitter,
    /// It joins three pictures into one: red from input 0, green from
    /// input 1 and blue from input 2. The alpha comes from the first input
    /// that has a link. An input with no link gives 0 to its channel. At
    /// least one input needs a link. It has no key input or key output.
    Combiner,
    /// It gives the picture of a file on each frame of the clip. It has no
    /// input. Its RGB output gives the colors of the file. Its key outputs
    /// give the alpha (`output` 0), red (1), green (2) and blue (3) of the
    /// file. The picture fits into the frame, in the middle, and each
    /// output is 0 outside the picture. On a clip frame, the matte frame
    /// follows its timing (`Offset`, `Loop` and `Freeze`) from the source
    /// frame of the clip, counted from the first frame of its file. Only
    /// a clip grade has it.
    Matte(MatteNode),
    /// A compound node holding a self-contained node graph. Its input feeds
    /// the inner graph's source and its output gives the inner graph's output.
    Compound {
        /// The self-contained node graph inside the compound node.
        grade: Box<Grade>,
    },
}

/// Frame timing of a matte node. Each field is left out at its usual value.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct MatteTiming {
    /// Whole frames added to the clip source frame, or the held frame when
    /// `freeze` is on. Usual: 0.
    #[serde(default, skip_serializing_if = "MatteTiming::is_zero")]
    pub offset: i64,
    /// Wrap frames outside the matte length modulo its frame count. Off,
    /// frames outside the matte give 0 on every output. Usual: on.
    #[serde(
        rename = "loop",
        default = "MatteTiming::loops",
        skip_serializing_if = "Clone::clone"
    )]
    pub loop_matte: bool,
    /// Hold the frame at `offset` on every frame of the clip. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub freeze: bool,
}

impl Default for MatteTiming {
    fn default() -> Self {
        Self {
            offset: 0,
            loop_matte: true,
            freeze: false,
        }
    }
}

impl MatteTiming {
    fn is_zero(v: &i64) -> bool {
        *v == 0
    }

    fn loops() -> bool {
        true
    }

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn frame_at(&self, source: i64, frames: i64) -> Option<i64> {
        let frames = frames.max(1);
        let raw = match self.freeze {
            true => self.offset,
            false => source.saturating_add(self.offset),
        };
        match self.loop_matte {
            true => Some(raw.rem_euclid(frames)),
            false => (0..frames).contains(&raw).then_some(raw),
        }
    }
}

/// Transform of an unlocked matte node. Each field is left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteTransform {
    /// Horizontal shift in 1/4096 of the frame width; positive moves right.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// Vertical shift in 1/4096 of the frame height; positive moves up.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tilt: f64,
    /// Uniform scale about the middle of the frame, from 0.25 to 4. Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub zoom: f64,
    /// Degrees the matte turns clockwise about the middle of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: f64,
    /// Horizontal scale about the middle of the frame, from 0.25 to 4.
    /// Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub width: f64,
    /// Vertical scale about the middle of the frame, from 0.25 to 4.
    /// Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub height: f64,
    /// Mirror the matte left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// Turn the matte upside down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
}

impl Default for MatteTransform {
    fn default() -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            zoom: 1.0,
            rotate: 0.0,
            width: 1.0,
            height: 1.0,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

impl MatteTransform {
    pub const PAN_UNIT: f64 = 4096.0;
    pub const SCALE: (f64, f64) = Sizing::SCALE;
    pub const REACH: f64 = Sizing::REACH * Self::PAN_UNIT;

    fn unit() -> f64 {
        1.0
    }

    fn is_unit(v: &f64) -> bool {
        *v == 1.0
    }

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn as_sizing(&self) -> Sizing {
        Sizing {
            pan: self.pan / Self::PAN_UNIT,
            tilt: self.tilt / Self::PAN_UNIT,
            zoom: self.zoom,
            rotate: self.rotate,
            width: self.width,
            height: self.height,
            pitch: 0.0,
            yaw: 0.0,
            flip_horizontal: self.flip_horizontal,
            flip_vertical: self.flip_vertical,
        }
    }
}

/// The file of a matte node, how its alpha goes out, and its Key palette settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteNode {
    /// The pool item of the file: the clip's own item, a clip matte of it,
    /// or a timeline matte. While the item is out of the pool, each output
    /// gives 0.
    pub media: String,
    /// The alpha output gives the Rec. 709 luma of the colors. Off, it
    /// gives the alpha of the file, or 1 for a file with no alpha.
    pub lum: bool,
    /// On, the matte follows the clip's Edit transform and ignores
    /// `transform`. Off, the matte ignores the Edit transform and applies
    /// `transform`. Left out at its usual value (on).
    #[serde(default = "MatteNode::locked", skip_serializing_if = "Clone::clone")]
    pub lock: bool,
    /// Frame timing of the matte (`offset`, `loop`, `freeze`). Left out at
    /// its usual value.
    #[serde(default, skip_serializing_if = "MatteTiming::is_usual")]
    pub timing: MatteTiming,
    /// Transform applied when `lock` is off. Kept while `lock` is on. Left
    /// out at its usual value.
    #[serde(default, skip_serializing_if = "MatteTransform::is_usual")]
    pub transform: MatteTransform,
}

impl MatteNode {
    fn locked() -> bool {
        true
    }

    pub fn new(media: String, lum: bool) -> Self {
        Self {
            media,
            lum,
            lock: true,
            timing: MatteTiming::default(),
            transform: MatteTransform::default(),
        }
    }

    pub fn active_transform(&self) -> Option<MatteTransform> {
        (!self.lock).then_some(self.transform)
    }
}

impl GradeTool {
    pub fn is_mixer(&self) -> bool {
        !matches!(self, Self::Corrector(_))
    }

    pub fn matte(&self) -> Option<&MatteNode> {
        match self {
            Self::Matte(m) => Some(m),
            _ => None,
        }
    }

    pub fn compound(&self) -> Option<&Grade> {
        match self {
            Self::Compound { grade } => Some(grade),
            _ => None,
        }
    }

    pub fn compound_mut(&mut self) -> Option<&mut Grade> {
        match self {
            Self::Compound { grade } => Some(grade),
            _ => None,
        }
    }

    pub fn key_outputs(&self) -> u8 {
        match self {
            Self::Corrector(_) | Self::KeyMixer { .. } => 1,
            Self::Matte(_) => MATTE_KEYS,
            _ => 0,
        }
    }

    pub fn takes_inputs(&self) -> bool {
        matches!(
            self,
            Self::ParallelMixer | Self::LayerMixer { .. } | Self::KeyMixer { .. }
        )
    }

    pub fn outputs(&self) -> u8 {
        match self {
            Self::Splitter => SPLIT_OUTPUTS,
            _ => 1,
        }
    }
}

pub const SPLIT_OUTPUTS: u8 = 3;

pub const MATTE_KEYS: u8 = 4;

pub const COMBINER_INPUTS: usize = 3;

/// A primary correction: the numbers of the Primaries palette and the
/// Curves palette. Each value keeps its own channel order, `[red, green,
/// blue]`, with the master or the luma last where it has one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Corrector {
    /// Lift of red, green, blue and the master. Usual: 0.
    pub lift: [f64; 4],
    /// Gamma of red, green, blue and the master. Usual: 0.
    pub gamma: [f64; 4],
    /// Gain of red, green, blue and the master. Usual: 1.
    pub gain: [f64; 4],
    /// Offset of red, green and blue. Usual: 25.
    pub offset: [f64; 3],
    /// Contrast about the pivot, from 0 to 2. Usual: 1.
    pub contrast: f64,
    /// The pivot of the contrast, from 0 to 1. Usual: 0.435.
    pub pivot: f64,
    /// Saturation, from 0 (gray) to 100 (double). Usual: 50.
    pub saturation: f64,
    /// Hue, from 0 to 100. 0 and 100 turn the colors half around. Usual: 50.
    pub hue: f64,
    /// How much the luma stays, from 0 to 100. Usual: 100.
    pub lum_mix: f64,
    /// Warmer above 0 and cooler below, from -4000 to 4000. Usual: 0.
    pub temp: f64,
    /// More magenta above 0 and more green below, from -100 to 100. Usual: 0.
    pub tint: f64,
    /// Saturation that changes pale colors more, from -100 to 100. Usual: 0.
    pub color_boost: f64,
    /// Lighter or darker shadow areas, from -100 to 100. Usual: 0.
    pub shadows: f64,
    /// Lighter or darker highlight areas, from -100 to 100. Usual: 0.
    pub highlights: f64,
    /// More or less contrast of the midtone detail, from -100 to 100.
    /// Usual: 0.
    pub midtone_detail: f64,
    /// The Shadow wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_shadow: [f64; 3],
    /// The Midtone wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_midtone: [f64; 3],
    /// The Highlight wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_highlight: [f64; 3],
    /// Where the Shadow range of the Log mode ends, above 0 and below
    /// `high_range`. Usual: 0.333.
    pub low_range: f64,
    /// Where the Highlight range of the Log mode starts, below 1. Usual:
    /// 0.55.
    pub high_range: f64,
    /// The Custom curves of red, green, blue and luma. Each curve is a list
    /// of points `[input, output]`, from 0 to 1, in the order of their
    /// inputs. The first point is the black point and the last point is the
    /// white point. A curve has 1024 points at most. Usual: `[0, 0]` and
    /// `[1, 1]`.
    pub curves: CustomCurves,
    /// The Intensity of each Custom curve, red, green, blue and luma, from 0
    /// (no change) to 100 (the whole curve). Usual: 100.
    pub curve_intensity: [f64; 4],
    /// The Hue vs Hue curve: a list of points `[hue, rotate]`, with hues
    /// that go up. A hue is from 0 to below 1: 0 red, 1/6 yellow, 1/3
    /// green, 1/2 cyan, 2/3 blue and 5/6 magenta. The rotate is from -180
    /// to 180 degrees. The curve goes on past 1 to the first point. With no
    /// point, the curve changes nothing. Usual: no point.
    pub hue_vs_hue: Vec<[f64; 2]>,
    /// The Hue vs Sat curve: a list of points `[hue, saturation]`, with the
    /// hues of `hue_vs_hue`. The saturation is a gain from 0 to 2, 1 for no
    /// change. Usual: no point.
    pub hue_vs_sat: Vec<[f64; 2]>,
    /// The Hue vs Lum curve: a list of points `[hue, lum]`, with the hues of
    /// `hue_vs_hue`. The lum is a gain of the luma from 0 to 2, 1 for no
    /// change. Usual: no point.
    pub hue_vs_lum: Vec<[f64; 2]>,
    /// The Lum vs Sat curve: a list of points `[luma, saturation]`, with
    /// lumas from 0 to 1 that go up. The first point is at 0 and the last
    /// point at 1. The saturation is a gain from 0 to 2. Usual: `[0, 1]` and
    /// `[1, 1]`.
    pub lum_vs_sat: Vec<[f64; 2]>,
    /// The Sat vs Sat curve: a list of points `[saturation, gain]`, with
    /// saturations from 0 to 1 that go up. A primary or a secondary color
    /// has the saturation 1. The first point is at 0 and the last point is
    /// at 1. The gain of the saturation is from 0 to 2. Usual: `[0, 1]` and
    /// `[1, 1]`.
    pub sat_vs_sat: Vec<[f64; 2]>,
    /// The Sat vs Lum curve: a list of points `[saturation, lum]`, with the
    /// saturations of `sat_vs_sat`. The lum is a gain of the luma, from 0
    /// to 2. Usual: `[0, 1]` and `[1, 1]`.
    pub sat_vs_lum: Vec<[f64; 2]>,
    /// The Auto Color tool of the node or viewer Tools. Left out until
    /// Auto Color runs on this corrector, and after its reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_color: Option<AutoColor>,
}

/// The Auto Color tool of a corrector, with its own exposure, tone and
/// white balance numbers, apart from the Primaries palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoColor {
    /// The tool changes the picture. Off, it keeps its values.
    pub on: bool,
    /// Six exposure and tone numbers of the Auto Color tool.
    pub exposure: [f64; 6],
    /// Three white balance numbers of the Auto Color tool.
    pub white: [f64; 3],
}

impl Default for Corrector {
    fn default() -> Self {
        Self {
            lift: [0.0; 4],
            gamma: [0.0; 4],
            gain: [1.0; 4],
            offset: [25.0; 3],
            contrast: 1.0,
            pivot: 0.435,
            saturation: 50.0,
            hue: 50.0,
            lum_mix: 100.0,
            temp: 0.0,
            tint: 0.0,
            color_boost: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            midtone_detail: 0.0,
            log_shadow: [0.0; 3],
            log_midtone: [0.0; 3],
            log_highlight: [0.0; 3],
            low_range: 0.333,
            high_range: 0.55,
            curves: std::array::from_fn(|_| NEUTRAL_CURVE.to_vec()),
            curve_intensity: [FULL_INTENSITY; 4],
            hue_vs_hue: Vec::new(),
            hue_vs_sat: Vec::new(),
            hue_vs_lum: Vec::new(),
            lum_vs_sat: FLAT_CURVE.to_vec(),
            sat_vs_sat: FLAT_CURVE.to_vec(),
            sat_vs_lum: FLAT_CURVE.to_vec(),
            auto_color: None,
        }
    }
}

pub type CustomCurves = [Vec<[f64; 2]>; 4];

pub const NEUTRAL_CURVE: [[f64; 2]; 2] = [[0.0, 0.0], [1.0, 1.0]];

pub const FULL_INTENSITY: f64 = 100.0;

pub const MOST_CURVE_POINTS: usize = 1024;

pub const FLAT_CURVE: [[f64; 2]; 2] = [[0.0, 1.0], [1.0, 1.0]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HslCurve {
    HueVsHue,
    HueVsSat,
    HueVsLum,
    LumVsSat,
    SatVsSat,
    SatVsLum,
}

impl HslCurve {
    pub const ALL: [HslCurve; 6] = [
        HslCurve::HueVsHue,
        HslCurve::HueVsSat,
        HslCurve::HueVsLum,
        HslCurve::LumVsSat,
        HslCurve::SatVsSat,
        HslCurve::SatVsLum,
    ];

    pub fn field(self) -> &'static str {
        match self {
            HslCurve::HueVsHue => "hue_vs_hue",
            HslCurve::HueVsSat => "hue_vs_sat",
            HslCurve::HueVsLum => "hue_vs_lum",
            HslCurve::LumVsSat => "lum_vs_sat",
            HslCurve::SatVsSat => "sat_vs_sat",
            HslCurve::SatVsLum => "sat_vs_lum",
        }
    }

    pub fn around(self) -> bool {
        matches!(
            self,
            HslCurve::HueVsHue | HslCurve::HueVsSat | HslCurve::HueVsLum
        )
    }

    pub fn range(self) -> (f64, f64) {
        match self {
            HslCurve::HueVsHue => (-HALF_TURN, HALF_TURN),
            _ => (0.0, 2.0),
        }
    }

    pub fn neutral(self) -> f64 {
        match self {
            HslCurve::HueVsHue => 0.0,
            _ => 1.0,
        }
    }

    pub fn usual(self) -> Vec<[f64; 2]> {
        match self.around() {
            true => Vec::new(),
            false => FLAT_CURVE.to_vec(),
        }
    }
}

pub const HALF_TURN: f64 = 180.0;

impl Corrector {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn changes_nothing(&self) -> bool {
        let tool = self.auto_tool().is_none();
        tool && Self {
            auto_color: None,
            ..self.clone()
        } == Self::default()
    }

    pub fn auto_tool(&self) -> Option<&AutoColor> {
        self.auto_color.as_ref().filter(|a| a.on)
    }

    pub fn hsl(&self, c: HslCurve) -> &Vec<[f64; 2]> {
        match c {
            HslCurve::HueVsHue => &self.hue_vs_hue,
            HslCurve::HueVsSat => &self.hue_vs_sat,
            HslCurve::HueVsLum => &self.hue_vs_lum,
            HslCurve::LumVsSat => &self.lum_vs_sat,
            HslCurve::SatVsSat => &self.sat_vs_sat,
            HslCurve::SatVsLum => &self.sat_vs_lum,
        }
    }

    pub fn hsl_mut(&mut self, c: HslCurve) -> &mut Vec<[f64; 2]> {
        match c {
            HslCurve::HueVsHue => &mut self.hue_vs_hue,
            HslCurve::HueVsSat => &mut self.hue_vs_sat,
            HslCurve::HueVsLum => &mut self.hue_vs_lum,
            HslCurve::LumVsSat => &mut self.lum_vs_sat,
            HslCurve::SatVsSat => &mut self.sat_vs_sat,
            HslCurve::SatVsLum => &mut self.sat_vs_lum,
        }
    }

    pub fn hsl_changed(&self) -> bool {
        HslCurve::ALL.iter().any(|c| *self.hsl(*c) != c.usual())
    }
}

/// The shape of an effect mask window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectMaskShape {
    /// A closed polygon of 3 to 128 vertices.
    #[default]
    Polygon,
    /// An ellipse sized by `size`.
    Ellipse,
    /// A rectangle sized by `size`.
    Rectangle,
}

impl EffectMaskShape {
    pub const ALL: [Self; 3] = [Self::Polygon, Self::Ellipse, Self::Rectangle];

    pub fn is_polygon(&self) -> bool {
        *self == Self::Polygon
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Polygon => "Polygon",
            Self::Ellipse => "Ellipse",
            Self::Rectangle => "Rectangle",
        }
    }
}

/// A mask window that limits where a clip effect applies, optionally following
/// a tracked motion path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectMask {
    /// Off, the mask stays on the effect and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// `polygon`, `ellipse` or `rectangle`. Usual: `polygon`.
    #[serde(default, skip_serializing_if = "EffectMaskShape::is_polygon")]
    pub shape: EffectMaskShape,
    /// Center of the mask in timeline fractions from top left, Y down.
    /// Usual: `[0.5, 0.5]`.
    #[serde(default = "middle_pair", skip_serializing_if = "is_middle_pair")]
    pub center: [f64; 2],
    /// Width and height of an `ellipse` or `rectangle` mask as fractions of
    /// the timeline frame. Usual: `[0.25, 0.25]`.
    #[serde(default = "mask_size", skip_serializing_if = "is_mask_size")]
    pub size: [f64; 2],
    /// Vertices of a `polygon` mask relative to `center`, in timeline frame
    /// fractions, Y down (3 to 128 points).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    /// Counterclockwise rotation in degrees. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub rotation: f64,
    /// Softness of the mask edge as a fraction of frame width, from 0 to 0.5.
    /// Usual: 0.02.
    #[serde(default = "mask_soft", skip_serializing_if = "is_mask_soft")]
    pub soft: f64,
    /// Apply the effect outside the mask instead of inside. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// A tracked motion path on a clip that this mask follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
}

impl EffectMask {
    pub const SIZE: [f64; 2] = [0.25, 0.25];
    pub const SOFT: f64 = 0.02;
    pub const MOST_SOFT: f64 = 0.5;
    pub const POLYGON_DEFAULT: [[f64; 2]; 4] =
        [[-0.12, -0.12], [0.12, -0.12], [0.12, 0.12], [-0.12, 0.12]];

    pub fn new(shape: EffectMaskShape) -> Self {
        Self {
            on: true,
            shape,
            center: Picture::MIDDLE,
            size: Self::SIZE,
            points: match shape {
                EffectMaskShape::Polygon => Self::POLYGON_DEFAULT.to_vec(),
                EffectMaskShape::Ellipse | EffectMaskShape::Rectangle => Vec::new(),
            },
            rotation: 0.0,
            soft: Self::SOFT,
            invert: false,
            follow: None,
        }
    }
}

/// An effect on a clip's picture. It works on the picture as its transform
/// and its crop put it in the frame, with the clear area around it, before
/// its composite mode and its opacity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Effect {
    /// Off, the effect stays on the clip and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    #[serde(flatten)]
    pub kind: EffectKind,
    /// How much of the effect shows, from 0 (the picture as it comes in)
    /// to 1 (all of the effect). Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// On, the effect also works on the picture's transparency. Off, the
    /// picture keeps its own shape, and the clear area around it counts as
    /// black. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub use_alpha: bool,
    /// On, the render cache renders the frames of the effect, in its Smart
    /// mode and in its User mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_cache: bool,
    /// A mask window that limits where the effect applies, optionally
    /// following a tracked motion path. Left out, the effect applies to the
    /// whole picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<EffectMask>,
    /// The keyframes of its values, on source frames. A value with keyframes
    /// follows them, and its plain value returns when the last one goes.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// The nodes of a clip's composition. They work on the clip's own picture,
/// in its own pixels, before its crop, its transform and its effects. The
/// picture goes from the `media_in` node, through the nodes that each
/// `input` joins, to the `media_out` node. A clip without a composition has
/// `MediaIn1` joined to `MediaOut1`. Without a `media_out` node, or with
/// nothing on its input, the clip shows nothing, and an export stops with
/// an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Composition {
    /// The nodes, in the order they were added.
    pub nodes: Vec<Node>,
    /// The Loop button of the effects page. On, play on the page goes on
    /// at the other end of the clip. Off, it stops at the In or the Out.
    /// Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub loop_play: bool,
    /// On, play that loops turns back at the In and the Out. Off, it goes
    /// on from the other end. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ping_pong: bool,
    /// The frame of the clip's file that is frame 0 of the composition: the
    /// frame at the clip's In when the composition was made. The keyframes
    /// of its nodes and the effects page count frames of the file from it.
    /// A trim of the clip does not move it. Left out when 0.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start: i64,
}

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}

fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

fn frames_at(secs: f64, rate: Rational) -> i64 {
    (secs * rate.as_f64() + 0.05).floor().max(0.0) as i64
}

fn clip_secs(media: &Media) -> f64 {
    media.subclip.map_or_else(
        || file_secs(media),
        |s| s.rate.frames_to_secs(s.end - s.start),
    )
}

fn file_secs(media: &Media) -> f64 {
    match (&media.info.video, media.info.audio.first()) {
        (Some(v), _) if v.still => media.still_secs.unwrap_or_default(),
        (Some(v), _) => v.duration,
        (None, Some(a)) => a.duration,
        (None, None) => 0.0,
    }
}

/// A node of a composition: the clip's picture coming in, a tool, a mask,
/// or the picture going out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    /// Its name: letters, digits and `_`, with no digit first. No other node
    /// of the composition has it. Requests name the node by it.
    pub name: String,
    #[serde(flatten)]
    pub tool: Tool,
    /// The node whose picture comes in, for a tool and for `media_out`. The
    /// picture of a `merge` goes over it. Left out, nothing comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// The node whose picture a `merge` puts over the picture on its
    /// `input`. Left out, a merge passes on its `input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    /// The mask node on its effect mask input. A tool then works only where
    /// the mask is. A mask adds its own shape to the masks that come in.
    /// On a tool, it can also be a node that gives a picture: one channel of
    /// that picture is then the mask (`mask_channel`). Left out, a tool
    /// works on the whole picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_mask: Option<String>,
    /// The mask node on the detail map input of a `fast_noise`. Where the
    /// mask is clear, the noise has no detail. Left out, the noise has its
    /// full detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_map: Option<String>,
    /// The mask node on the brightness map input of a `fast_noise`. The
    /// level of the noise is multiplied by the mask. Thus where the mask is
    /// clear, the level is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness_map: Option<String>,
    /// The nodes on the color image inputs of a `text_plus`, for its
    /// shading elements 1 to 8. The picture of each fills its element when
    /// that element's `color_type` is `image`. Left out when no node is
    /// there.
    #[serde(default, skip_serializing_if = "Node::no_color_images")]
    pub color_images: [Option<String>; 8],
    /// On, the node does nothing. A tool passes on the picture that comes
    /// in, and a mask passes on the masks that come in. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pass_through: bool,
    /// On, the values of the node do not change. `comp.set` then takes
    /// only `place`, `pass_through` and `locked`. `comp.key`, `comp.reset`
    /// and the `motion` requests refuse the node. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// How much of a `blur`, an `effect`, a `merge` or a `tracker` shows,
    /// from 0 (the picture on its `input`) to 1 (all of the tool). A
    /// `tracker` with `fg_only` mixes with its `foreground`. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Off, a Gaussian Blur `effect` does not blur the alpha. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub blur_alpha: bool,
    /// On, a Color Space Transform `effect` divides RGB by alpha before the
    /// transform and multiplies by alpha afterward. Off, it transforms raw
    /// premultiplied RGB. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pre_divide_post_multiply: bool,
    /// On, with a mask on its effect mask, a tool works on the full picture,
    /// and its picture is then multiplied by the masks and by its `blend`.
    /// Outside the masks, it is clear. With no mask, and on a `tracker`, it
    /// changes nothing. A mask, `media_in` and `media_out` do not take it.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiply_by_mask: bool,
    /// With a picture on the effect mask input of a tool: the channel of
    /// that picture that gives the mask. Usual: `alpha`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_channel: Option<MaskChannel>,
    /// With a picture on the effect mask input of a tool: `[low, high]`,
    /// each from -1000000 to 1000000, low at most high. The mask is
    /// (level - low) / (high - low); low equal to high gives a hard step at
    /// low. Usual: `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_range: Option<[f64; 2]>,
    /// With a picture on the effect mask input of a tool: `[black, white]`.
    /// White on keeps the mask at 1 at most. The mask is never below 0, so
    /// black changes nothing. Usual: both on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_clip: Option<[bool; 2]>,
    /// Its place in the node editor, `[x, y]` in node widths across and
    /// node heights down.
    pub place: [f64; 2],
    /// The keyframes of its values, on frames of the composition. A value
    /// with keyframes follows them. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
    /// The output of a tracker that its `center` follows. Its own center
    /// is then at its usual value, with no keyframes. A path that
    /// `motion.track` made keeps its first box before it starts and its
    /// last box after it ends. On a frame where a path of `motion.find` has
    /// no box, a mask that follows it has no shape. Left out, the node has
    /// its own center. When `comp.set` stops the connection, the center
    /// keeps the point of that frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<Connect>,
    /// The numbers of the node that follow outputs of trackers, one for
    /// each number. Such a number is at its usual value, with no keyframes.
    /// When `comp.set` takes a number out of the list, the number keeps its
    /// value of that frame. A tracker takes none. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connect_numbers: Vec<NumberConnect>,
}

/// What a node does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Tool {
    /// The clip's own picture, as its source gives it.
    MediaIn,
    /// The picture that the clip shows: the picture on its `input`.
    MediaOut,
    /// A blur in the clip's own pixels.
    Blur(Blur),
    /// An effect of one of the kinds of the clip's effects, with their
    /// values. It works on the clip's own picture. Each size that follows
    /// the picture on the frame follows the clip's own picture. A Gaussian
    /// Blur's spread is 0.075 × strength² × √(width × height) of the
    /// picture. A Sharpen works in its pixels.
    Effect(EffectKind),
    /// An ellipse mask.
    Ellipse(Mask),
    /// A box mask.
    Rectangle(Mask),
    /// A mask with straight sides through its `points`.
    Polygon(Mask),
    /// A tracker: the place of the thing in each of its patterns on each
    /// frame. The center of a node can follow a pattern (`connect`). The
    /// picture on its `input` goes on as it comes in.
    Tracker(Tracker),
    /// The picture on its `foreground` over the picture on its `input`.
    Merge(Merge),
    /// Text on a clear picture of the size of the clip's own picture. Its
    /// `effect_mask` crops it.
    TextPlus(Box<TextPlus>),
    /// A picture of one color or of blended colors. Its `effect_mask` crops
    /// it.
    Background(Background),
    /// Smooth noise in one color or in blended colors. Its `effect_mask`
    /// crops it. Masks on its `detail_map` and `brightness_map` set its
    /// detail and its level at each pixel.
    FastNoise(FastNoise),
    /// Bands of color in rings about up to four circles. Its `effect_mask`
    /// crops it.
    Plasma(Plasma),
    /// The Mandelbrot set. Its `effect_mask` crops it.
    Mandelbrot(Mandelbrot),
    /// The light of a clear sky by day, at a place, a date and an hour. Its
    /// `effect_mask` crops it.
    DaySky(DaySky),
}

/// The patterns of a tracker and what it does with its pictures. A field
/// left out is at its usual value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tracker {
    /// The patterns, in their order. A mask names a pattern by its number
    /// in this list, from 1. From 0 to 256 of them.
    pub patterns: Vec<Pattern>,
    /// What the tracker does with its pictures. Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<TrackerOperation>,
    /// Which pictures a `match_move` moves and gives. Usual: `fg_over_bg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<TrackerMerge>,
    /// What lies around the moved picture of a `match_move`. Usual:
    /// `canvas`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<MergeEdges>,
    /// How a `match_move` reads the moved picture between its pixels, as on
    /// a `merge`. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_method: Option<FilterMethod>,
    /// The window of a `sinc` or a `bessel` filter. Usual: `hanning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_method: Option<WindowMethod>,
    /// The math that puts one picture of a `match_move` on the other, as on
    /// a `merge`. Only `fg_over_bg` and `bg_over_fg` take it. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_mode: Option<ApplyMode>,
    /// Which parts of the two pictures a `normal` or a `screen` merge
    /// keeps, as on a `merge`. Only `fg_over_bg` and `bg_over_fg` take it.
    /// Usual: `over`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<MergeOperator>,
    /// From 0 to 1, as on a `merge`. Only `fg_over_bg` and `bg_over_fg`
    /// take it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtractive_additive: Option<f64>,
    /// On, a merge or a tracker that takes the picture of a `match_move`
    /// reads it as this tracker made it. Off, it reads the moved picture,
    /// once, through the two transforms. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flatten_transform: bool,
    /// Off, a `match_move` does not follow the move of the pivot. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_position: bool,
    /// Off, a `match_move` does not follow the turn of the patterns about
    /// the pivot. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_rotation: bool,
    /// Off, a `match_move` does not follow the change of the distances of
    /// the patterns from the pivot. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_scaling: bool,
    /// How a `corner_positioning` or a `perspective_positioning` maps the
    /// foreground. Usual: `perspective`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_type: Option<MappingType>,
    /// The patterns at the top left, top right, bottom left and bottom
    /// right corner of a `corner_positioning` or a
    /// `perspective_positioning`, by their numbers in the list, from 1
    /// to 256. While a corner has no pattern, the tracker gives its
    /// background as it is. Usual: `[1, 2, 3, 4]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<[u32; 4]>,
    /// The point that a `match_move` turns and sizes about. Usual:
    /// `average`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_type: Option<PivotType>,
    /// The pattern of a `selected` pivot, by its number in the list, from
    /// 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_tracker: Option<u32>,
    /// A `manual` pivot, `[x, y]` as fractions of the picture from its
    /// bottom left, each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,
    /// Where a `match_move` leaves the pictures where they are: on one
    /// frame, or on a smooth path. Usual: `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_time: Option<ReferenceTime>,
    /// The frame of the composition of a `custom` reference time, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_time: Option<f64>,
    /// How many places between the first and the last frame of a path
    /// the smooth path of `start_end` goes through, from 0 to 1000. At 0,
    /// it is a straight line. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intermediate_points: Option<u32>,
    /// A pattern whose path starts after the first path of the tracker, or
    /// ends before its last, counts less near those ends. Its weight goes
    /// from 0 to 1 over this many frames, from 0 to 1000000. Usual: 25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_frames: Option<f64>,
    /// How a track takes the picture of a `point` pattern again. Usual:
    /// `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_mode: Option<AdaptiveMode>,
    /// The most that the picture of a `point` pattern can change on a frame
    /// for `best_match` to take it again, from 0 to 1. At 0 it takes no
    /// change, and at 1 it takes each. Usual: 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_tolerance: Option<f64>,
    /// Where a track puts the new part of a path. Usual: `pattern_center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_center: Option<PathCenter>,
    /// The values of Find of the tracker. `motion.find` takes each value
    /// that its request leaves out from them. Usual: none, which gives the
    /// usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub find: Option<FindValues>,
    /// How many patterns the tracker has made, also the ones deleted
    /// since. A new pattern takes the next number in its name, and its
    /// place follows the count. Left out while it is the number of
    /// patterns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<u32>,
}

/// How a track takes the picture of a `point` pattern again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveMode {
    /// On each frame, it looks for the picture of the box on the first
    /// frame of the track.
    #[default]
    None,
    /// It takes the picture where it found the pattern on each frame, and
    /// looks for that on the next frame. This follows slow changes, and it
    /// can drift.
    EveryFrame,
    /// As `every_frame`, but it keeps the last picture when the new one
    /// differs from the first by more than `match_tolerance`.
    BestMatch,
}

/// Where a track of a tracker puts the new part of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathCenter {
    /// Where the track finds the pattern.
    #[default]
    PatternCenter,
    /// The new part continues the old path, and it moves as the found
    /// pattern moves. It starts from the old path on `select_time` of a
    /// `placed` pattern, else on the first frame of the track. The jump of
    /// a start on another frame than `select_time` is added. With no old
    /// path, as `pattern_center`.
    TrackCenter,
}

/// The way a track follows a pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    /// A neural network (VitTrack) on the CPU follows the box. The box
    /// grows and shrinks with the thing. Its file (715 kB) downloads at its
    /// first use.
    #[default]
    Model,
    /// On each frame, the track looks for the pixels of the box in the
    /// search area around its last place, in one channel. The box keeps its
    /// size.
    Point,
}

/// The channel of the picture in which a `point` pattern is looked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternChannel {
    /// The red channel.
    Red,
    /// The green channel.
    Green,
    /// The blue channel.
    Blue,
    /// The alpha channel.
    Alpha,
    /// 0.2126 red, 0.7152 green and 0.0722 blue.
    #[default]
    Luminance,
    /// The channel in which the box has the most contrast on the first
    /// frame of the track.
    Auto,
}

/// The values of Find of a tracker, as `motion.find` takes them. A value
/// left out is at its usual value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FindValues {
    /// The kind of thing to find. Usual: `face`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// The neural network that finds the things: `fast`, or `slow` for
    /// `face`. Usual: `fast`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<FindModel>,
    /// The longer side, in pixels, of the picture that the model sees,
    /// from 320 to 3840. Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// The score, from 0 to 1, at which a box starts a path. Usual: as
    /// `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f32>,
    /// The score, from 0 to `start`, at which a box continues a path.
    /// Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<f32>,
    /// How much a box must overlap the last box of a path to join that
    /// path, from 0 to 1. Usual: 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    /// The seconds that a path waits for its thing while no box joins it,
    /// from 0 to 60. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<f64>,
    /// The seconds that a path must last, from 0 to 60. Usual: as
    /// `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortest: Option<f64>,
    /// The share of its frames on which a path must have a box, from 0 to
    /// 1. Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady: Option<f64>,
}

/// What a `tracker` does with its pictures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerOperation {
    /// It gives its background as it is.
    #[default]
    None,
    /// It moves, turns and sizes a picture as the patterns move from their
    /// reference places. P is the place of a pattern and C the pivot, in
    /// pixels. The turn is the weighted mean change of the angle of P - C,
    /// over the patterns that are on. The size is the sum of the weights
    /// over the weighted sum of |P - C| at the reference / |P - C| now. A
    /// pattern at the pivot is not counted.
    MatchMove,
    /// It puts the corners of the foreground on the four patterns of
    /// `corners`, as they are on each frame. A pattern place `[x, y]` is at
    /// pixel `[x × width, y × height]` from the bottom left, with the pixel
    /// centers at whole numbers. The foreground uses the same rule.
    CornerPositioning,
    /// It stretches the foreground so that the four patterns of `corners`
    /// go to the corners of the picture. It uses the pixel rule of
    /// `corner_positioning`.
    PerspectivePositioning,
}

/// How a `corner_positioning` or a `perspective_positioning` tracker maps
/// the foreground between its four corners.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingType {
    /// The foreground spreads evenly between the four corners. A line
    /// along its width or its height stays straight.
    Bilinear,
    /// A straight line stays straight, as on a flat picture seen at a
    /// slant.
    #[default]
    Perspective,
}

/// Which pictures the `match_move` of a `tracker` moves and gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerMerge {
    /// The background, moved back to where it was on the reference frame.
    BgOnly,
    /// The foreground, moved with the patterns. Clear around it.
    FgOnly,
    /// The foreground, moved with the patterns, on the background.
    #[default]
    FgOverBg,
    /// The background of `bg_only`, on the foreground. The foreground does
    /// not move.
    BgOverFg,
}

/// The point that the `match_move` of a `tracker` turns and sizes about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PivotType {
    /// The mean place of the patterns that are on.
    #[default]
    Average,
    /// The pattern of `pivot_tracker`, also when it is off.
    Selected,
    /// The point of `pivot`, on each frame.
    Manual,
}

/// The reference place of each pattern of the `match_move` of a `tracker`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceTime {
    /// Its place on the first frame of its path.
    #[default]
    Start,
    /// A smooth path through its places on the first frame of its path,
    /// on the last, and on `intermediate_points` frames evenly between.
    StartEnd,
    /// Its place on the last frame of its path.
    End,
    /// Its place on the frame of `custom_time`.
    Custom,
}

/// A pattern of a tracker: a box on the clip's own picture, and its motion
/// path (`motion.track`, `motion.find`, `motion.set`). On each frame, the
/// pattern is where its path puts it. Without a path, it is where its own
/// box is. A field left out is at its usual value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pattern {
    /// Its name in the list of the tracker, for example `Pattern 1`. A new
    /// pattern takes the number of the patterns that the tracker has made.
    pub name: String,
    /// Off, the track buttons of the effects page pass over the pattern.
    /// `motion.track` still tracks it. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// Its motion path, on frames of the clip's file. A track of the
    /// pattern makes it, and `motion.find` gives a pattern with a path for
    /// each thing it finds. Left out before a track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<MotionPath>,
    /// The middle of its own box, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. A new pattern of a tracker is
    /// at `[0.25, 0.75]`, `[0.75, 0.75]`, `[0.25, 0.25]` or `[0.75, 0.25]`
    /// for the first four patterns that it makes, and then at `[0.5, 0.5]`.
    /// Usual: `[0.25, 0.75]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The width of its own box, as a fraction of the width of the picture,
    /// from 0.001 to 0.5. Usual: 0.03.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of its own box, as a fraction of the height of the
    /// picture, from 0.001 to 0.5. Usual: 0.0534.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// How far the point that a node follows is from the middle of the
    /// pattern, `[x, y]` as fractions of the width and the height of the
    /// picture, up. Each from -1000000 to 1000000. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How a track follows it. Usual: `model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PatternKind>,
    /// The width of the area around the box in which a track of a `point`
    /// pattern looks on the next frame, as a fraction of the width of the
    /// picture, from 0.001 to 1. Usual: 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_width: Option<f64>,
    /// The height of that area, as a fraction of the height of the
    /// picture, from 0.001 to 1. Usual: 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_height: Option<f64>,
    /// The channel in which a track of a `point` pattern looks. Usual:
    /// `luminance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<PatternChannel>,
    /// The frame of the composition where its box was set last: the frame
    /// of `add_pattern` or `add_point`, or of the last move of its box with
    /// `pattern_handle`. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select_time: Option<i64>,
    /// On, its own box was set after its last track: by `add_pattern`,
    /// `add_point` or a move with `pattern_handle`. A track turns it off.
    /// While it is on, a `point` pattern shows its own box on each frame.
    /// A track of it then starts from its own box on `select_time`. On
    /// another frame, it starts where the picture of the own box on
    /// `select_time` matches best, in the search area around the own box.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed: bool,
    /// The Tracked Center of a pattern with no path, `[x, y]` as fractions
    /// of the picture from its bottom left, each from -10 to 10. A move
    /// with `pattern_handle` leaves it where it was. A node follows the own
    /// box, not this point. Left out while it is the middle of the own box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked_center: Option<[f64; 2]>,
    /// The keyframes of its `x_offset` and `y_offset`, and of the
    /// `search_width` and `search_height` of a `point` pattern, on frames of
    /// the composition. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// An output of a tracker that the center of a node follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Connect {
    /// The name of the tracker node in the same composition.
    pub tracker: String,
    /// The number of the pattern in the list of the tracker, from 1. Left
    /// out for an output of the whole tracker: `steady_axis`, and its own
    /// `steady_position` and `unsteady_position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// Which output of the pattern or of the tracker. Usual:
    /// `offset_position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<PointOutput>,
    /// On, a mask also grows, shrinks and turns with the box of the
    /// pattern: its width, its height and its points are then fractions of
    /// that box. Off, only its center follows. Only a mask takes it, with
    /// `offset_position`. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub size: bool,
}

/// An output of a tracker that gives a point, as fractions of the picture
/// from its bottom left, with any `operation`. The output of a pattern
/// refers to its place on the first frame of its path. The output of the
/// whole tracker refers to the places at its `reference_time`, about the
/// pivot of its `pivot_type`. On the current frame, each place there has
/// the `offset` of its pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointOutput {
    /// The middle of the pattern plus the `offset` of the pattern.
    #[default]
    OffsetPosition,
    /// The same point as `offset_position`.
    PerspectiveOffsetPosition,
    /// `[0.5, 0.5]` less the move since the reference place: the move of
    /// the pattern, or the move of the pivot for the whole tracker. A
    /// center there counters the move.
    SteadyPosition,
    /// `[0.5, 0.5]` plus the move since the reference place.
    UnsteadyPosition,
    /// The pivot on the frame. Only the whole tracker gives it.
    SteadyAxis,
}

/// A number of a node that follows an output of a tracker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NumberConnect {
    /// The number: one value of the node that is not a point, for example
    /// `size` or `angle`.
    pub value: EffectValue,
    /// The name of the tracker node in the same composition.
    pub tracker: String,
    /// Which output of the tracker.
    pub output: NumberOutput,
}

/// An output of a tracker that gives a number, with any `operation`. The
/// turn and the size come from the places of the patterns, as for a
/// `match_move` with `match_rotation` and `match_scaling` on. On the
/// current frame, each place has the `offset` of its pattern. With one
/// pattern, the turn is 0 and the size is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NumberOutput {
    /// The degrees that counter the turn: the turn, clockwise.
    SteadyAngle,
    /// The size that counters the change of size: the weighted mean of
    /// |P - C| at the reference / |P - C| now. P is the place of a pattern
    /// and C the pivot, in pixels.
    SteadySize,
    /// The degrees of the turn, counterclockwise.
    UnsteadyAngle,
    /// 1 / `steady_size`.
    UnsteadySize,
}

/// A merge of the picture on the `foreground` of its node over the
/// picture on its `input`, the background. The result has the size of the
/// background. First the foreground is flipped, sized, turned and moved,
/// about its middle, and read with its `filter_method`. A field left out is
/// at its usual value. Its numbers can have keyframes, in the `keys` of its
/// node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Merge {
    /// Where the middle of the foreground goes, `[x, y]` as fractions of
    /// the background from its bottom left, each from -10 to 10. Usual:
    /// `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The size of the foreground, from 0 to 1000000. At 1, a pixel of the
    /// foreground is a pixel of the background. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Degrees the foreground is turned counterclockwise. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// On, the foreground is mirrored left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// On, the foreground is mirrored top to bottom. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
    /// On, the foreground moves, turns and sizes the other way: the merge
    /// undoes its `center`, `angle` and `size`. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert_transform: bool,
    /// On, a merge or a tracker that takes this picture reads it as this
    /// merge made it. Off, it reads the foreground of this merge, once,
    /// through the two transforms. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flatten_transform: bool,
    /// What lies around the foreground. Usual: `canvas`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<MergeEdges>,
    /// How the foreground is read between its pixels. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_method: Option<FilterMethod>,
    /// The window of a `sinc` or a `bessel` filter. Usual: `hanning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_method: Option<WindowMethod>,
    /// The math that puts the foreground on the background. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_mode: Option<ApplyMode>,
    /// Which parts of the two pictures a `normal` or a `screen` merge
    /// keeps. Usual: `over`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<MergeOperator>,
    /// From 0 to 1. At 0, the colors of the foreground are multiplied by
    /// its alpha first: a foreground with straight colors. At 1, they are
    /// used as they are: premultiplied colors. Only a `normal` merge uses
    /// it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtractive_additive: Option<f64>,
    /// What the alpha of the foreground is multiplied by, from 0 to 1. At
    /// 0, a `normal` foreground is added to the background. The other apply
    /// modes multiply the colors of the foreground too. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_gain: Option<f64>,
    /// How much less the alpha of the foreground covers the background,
    /// from 0 to 1. The foreground is still added in full. Only a `normal`
    /// merge with the `over` operator uses it. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn_in: Option<f64>,
    /// On, a `normal` or a `screen` merge counts an alpha above 1 as 1
    /// where the foreground covers the background, and a `screen` merge
    /// also each color. Off, such a foreground takes away more than the
    /// whole background. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamp_coverage: Option<bool>,
    /// The width that the center is shown in: its x shows as x × this
    /// width. It does not change the picture. From 1 to 32767. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_width: Option<f64>,
    /// The height that the center is shown in: its y shows as y × this
    /// height. From 1 to 32767. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height: Option<f64>,
    /// On, the reference size is the size of the picture of the clip, and
    /// the reference width and height cannot be set or keyed. Turned off,
    /// they keep that size. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resolution: bool,
    /// On, the merge puts the pixels of the two pictures in the order of
    /// their depth channels. A picture without a depth channel is merged as
    /// usual, and no picture has one. Thus this changes nothing. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub depth_merge: bool,
    /// What a depth merge adds to the depth of the foreground, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_z_offset: Option<f64>,
    /// As `subtractive_additive`, for the pixels of the background that a
    /// depth merge puts in front of the foreground, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_subtractive_additive: Option<f64>,
}

/// The picture of a `background` node: one color, or colors that blend
/// across it. A color is `[r, g, b, a]`, each from -1000000 to 1000000. A
/// field left out is at its usual value. Its numbers can have keyframes, in
/// the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Background {
    /// How the colors fill the picture. Usual: `solid_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<BackgroundFill>,
    /// The color of `solid_color`, the left of `horizontal`, the top of
    /// `vertical` and the top left of `four_corner`. Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_left: Option<[f64; 4]>,
    /// The right of `horizontal` and the top right of `four_corner`.
    /// Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_right: Option<[f64; 4]>,
    /// The bottom of `vertical` and the bottom left of `four_corner`.
    /// Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_left: Option<[f64; 4]>,
    /// The bottom right of `four_corner`. Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_right: Option<[f64; 4]>,
    /// The form of a `gradient`. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_type: Option<GradientType>,
    /// Where a `gradient` starts, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. Usual: `[0, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<[f64; 2]>,
    /// Where a `gradient` ends, as `start`. Usual: `[1, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<[f64; 2]>,
    /// The colors of a `gradient`, from 2 to 64 stops. Left out, black at
    /// 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// How a `gradient` blends the colors between two stops. Usual: `rgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation_space: Option<InterpolationSpace>,
    /// Moves a `gradient` along its line, as a part of its length, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// What a `gradient` shows past its start and its end. Usual: `once`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<GradientRepeat>,
    /// The samples of a `gradient` in each pixel. Usual: `1x1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_pixel: Option<SubPixel>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the colors of a `background` fill its picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundFill {
    /// One color, `top_left`.
    #[default]
    SolidColor,
    /// `top_left` at the left blends into `top_right` at the right. The
    /// first column of pixels is `top_left`, the last is `top_right`.
    Horizontal,
    /// `top_left` at the top blends into `bottom_left` at the bottom. The
    /// top row of pixels is `top_left`, the bottom row is `bottom_left`.
    Vertical,
    /// The four colors in their corner pixels blend across, then down.
    FourCorner,
    /// The `stops` from `start` to `end`, in the form of `gradient_type`.
    Gradient,
}

/// The form of the gradient of a `background`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradientType {
    /// Along the straight line from `start` to `end`.
    #[default]
    Linear,
    /// The linear gradient, mirrored on each side of `start`.
    Reflect,
    /// In squares about `start`.
    Square,
    /// In a cross about `start`.
    Cross,
    /// In circles about `start`.
    Radial,
    /// In a counterclockwise sweep about `start`.
    Angle,
}

/// How a gradient blends the colors between two stops. The alpha blends in a
/// straight line in each space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InterpolationSpace {
    /// Red, green and blue each blend in a straight line.
    #[default]
    Rgb,
    /// The hue turns the shorter way, and lightness and saturation blend in
    /// straight lines. A gray has the hue of red.
    Hls,
    /// The hue turns the shorter way, and saturation and value blend in
    /// straight lines. A gray has the hue of red.
    Hsv,
    /// CIE L*a*b* with the D65 white blends in straight lines. The colors
    /// go to XYZ as linear values with the Rec. 709 primaries.
    Lab,
}

/// The picture of a `plasma` node. Each circle gives a value v at each
/// pixel, and `circle_operation` joins the values of the circles into one
/// value. Each channel is then `(1 + cos(2π × (v + phase + its own
/// phase))) / 2`.
/// A field left out is at its usual value. Its numbers can have keyframes,
/// in the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plasma {
    /// The size of all rings: 2 makes them twice as wide. From 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// How the values of the circles join. Usual: `add`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle_operation: Option<PlasmaOperation>,
    /// The four circles, from circle 1 to circle 4.
    #[serde(default, skip_serializing_if = "Plasma::circles_usual")]
    pub circles: [PlasmaCircle; 4],
    /// Added to the phase of each channel, from -1000000 to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f64>,
    /// The phase of red, from -1000000 to 1000000. Usual: 0.0625.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_phase: Option<f64>,
    /// The phase of green, from -1000000 to 1000000. Usual: 0.1875.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_phase: Option<f64>,
    /// The phase of blue, from -1000000 to 1000000. Usual: 0.3125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_phase: Option<f64>,
    /// The phase of the alpha, from -1000000 to 1000000. Usual: 0.4375.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_phase: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// The picture of a `mandelbrot` node: the points of the plane that stay
/// near 0 when z × z + the point is taken again and again from z = 0. A
/// point that leaves gets a level from its steps, and each channel gets a
/// color from the level. A field left out is at its usual value. Its
/// numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mandelbrot {
    /// The point of the plane at the middle of the picture across, from -3
    /// to 2. Usual: -0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_position: Option<f64>,
    /// The point of the plane at the middle of the picture up, from -2.1 to
    /// 2.1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_position: Option<f64>,
    /// How large the set shows, from 1 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    /// A point leaves the set when its distance from 0 is this or more, from
    /// 2 to 1000000. Usual: 16.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape_limit: Option<f64>,
    /// The most steps of a point, from 1 to 1000000. Usual: 256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<f64>,
    /// Turns the set counterclockwise about the middle of the picture, in
    /// degrees, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// How the steps of a point become its level. Usual:
    /// `continuous_potential`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_method: Option<MandelbrotGradient>,
    /// How wide the blend from the set to the outside is, from 0 to 1. Usual:
    /// 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_curve: Option<f64>,
    /// How many times red repeats over the levels, from -1000000 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_repetitions: Option<f64>,
    /// How many times green repeats over the levels, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_repetitions: Option<f64>,
    /// How many times blue repeats over the levels, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_repetitions: Option<f64>,
    /// How many times the alpha repeats over the levels, as
    /// `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_repetitions: Option<f64>,
    /// Moves red along the levels, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_phase: Option<f64>,
    /// Moves green along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_phase: Option<f64>,
    /// Moves blue along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_phase: Option<f64>,
    /// Moves the alpha along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_phase: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// The picture of a `day_sky` node: the whole sky. The left edge looks south
/// and a quarter of the width looks east. The top looks up and the bottom
/// looks at the horizon. The light is not clamped without `tone_mapping`. A field left out is at its usual
/// value. Its numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DaySky {
    /// The latitude of the place, in degrees north, from 0 to 1000000.
    /// Usual: 41.38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    /// The longitude of the place, in degrees, from 0 to 1000000. Usual:
    /// 2.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    /// The day of the month, from 1 to 31. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u8>,
    /// The month, from 1 (January) to 12. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<u8>,
    /// The hour of the day, from 0 to 1000000. Usual: 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    /// How hazy the air is: 0 is clear and 1 is hazy. From 0 to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbidity: Option<f64>,
    /// On, a tone map brings the light into 0 to 1. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub tone_mapping: bool,
    /// With `tone_mapping`, the mean light of the picture before the tone
    /// map, from 0 to 1000000. Usual: 0.72.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    /// Multiplies the light near the horizon, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_brightness: Option<f64>,
    /// Multiplies how fast the light changes toward the horizon, from 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_luminance: Option<f64>,
    /// Multiplies the light near the sun, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_intensity: Option<f64>,
    /// Multiplies the width of the light near the sun, from 0 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_width: Option<f64>,
    /// Multiplies the backscattered light, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backscattered_light: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the steps of a point of a `mandelbrot` become its level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MandelbrotGradient {
    /// A smooth level from the steps and from the distance at the last step.
    /// The outside blends into the set.
    #[default]
    ContinuousPotential,
    /// A level from the steps alone. Each step gives a band of one level.
    Iterations,
}

/// A circle of a `plasma`. A field left out is at its usual value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlasmaCircle {
    /// The form of its rings. Usual: `type1` on circle 1 and `type2` on
    /// the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<CircleShape>,
    /// Its middle, `[x, y]` as fractions of the picture from its bottom
    /// left, each from -10 to 10. Usual: `[0.33, 0.67]`, `[0.67, 0.67]`,
    /// `[0.67, 0.33]` and `[0.33, 0.33]` on circles 1 to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The size of its rings: 2 makes them twice as wide. From 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// The form of the rings of a circle of a `plasma`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CircleShape {
    /// The circle gives no value. It is not in `circle_operation`.
    None,
    /// Rings of the same width all the way out.
    Type1,
    /// Rings that get wider and narrower again, with dark blue at the middle
    /// with the usual phases.
    Type2,
}

/// How a `plasma` joins the values of its circles. The circles join in
/// turn, from circle 1 to circle 4. A circle
/// with the shape `none` is not in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlasmaOperation {
    /// The value plus the value of the circle.
    #[default]
    Add,
    /// The value less the value of the circle.
    Subtract,
    /// The value times the value of the circle.
    Multiply,
    /// The value divided by the value of the circle.
    Divide,
    /// The larger of the two values.
    Maximum,
    /// The smaller of the two values.
    Minimum,
    /// The size of the difference between the two values.
    Difference,
}

/// What a gradient shows when its `offset` moves it past its start and its
/// end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradientRepeat {
    /// The colors of the ends go on.
    #[default]
    Once,
    /// The gradient starts again.
    Repeat,
    /// The gradient goes back and forth.
    PingPong,
}

/// How many samples a gradient takes across and down in each pixel. The
/// colors of the samples are averaged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SubPixel {
    /// One sample.
    #[default]
    #[serde(rename = "1x1")]
    One,
    /// 2 by 2 samples.
    #[serde(rename = "2x2")]
    Two,
    /// 3 by 3 samples.
    #[serde(rename = "3x3")]
    Three,
    /// 4 by 4 samples.
    #[serde(rename = "4x4")]
    Four,
    /// 5 by 5 samples.
    #[serde(rename = "5x5")]
    Five,
}

/// A color of a gradient, at a place along it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradientStop {
    /// Its place, from 0 (the start) to 1 (the end).
    pub position: f64,
    /// `[r, g, b, a]`, each from -1000000 to 1000000.
    pub color: [f64; 4],
}

/// The picture of a `fast_noise` node: smooth noise, colored by two colors
/// or by a gradient. Its level is 0.5 with no noise, or 0 with
/// `discontinuous`, and it is not clamped.
/// A color is `[r, g, b, a]`, each from -1000000 to 1000000. A field left
/// out is at its usual value. Its numbers can have keyframes, in the `keys`
/// of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FastNoise {
    /// On, each layer of the noise is its absolute value, with hard lines
    /// along some of its contours. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discontinuous: bool,
    /// On, the level before `brightness` is taken from 1. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    /// The middle of the noise, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How many layers of finer noise it adds, from 0 to 10. A part of 1
    /// adds a part of the next layer. 0 gives a flat level. Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<f64>,
    /// Half of it is added to the level, from -1000 to 1000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    /// Scales the noise before `brightness`, from -1000 to 1000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// Off, `y_scale` sets how fine the noise is down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub lock_xy: bool,
    /// How fine the noise is: the cells of the noise across the width of
    /// the picture, from 0 to 1000000. With `lock_xy`, the cells are square.
    /// Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Without `lock_xy`, the cells of the noise up a distance of one width
    /// of the picture, from 0 to 1000000. Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_scale: Option<f64>,
    /// Turns the noise counterclockwise about `center`, in degrees, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Moves the noise along a third axis, so that it changes in place,
    /// from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe: Option<f64>,
    /// On each frame of the composition, a tenth of it is added to
    /// `seethe`. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe_rate: Option<f64>,
    /// How the level becomes a color. Usual: `two_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coloring: Option<NoiseColoring>,
    /// The color at level 0 of `two_color`. Usual: `[0, 0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color1: Option<[f64; 4]>,
    /// The color at level 1 of `two_color`. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<[f64; 4]>,
    /// The colors of `gradient` at the levels of their places, from 2 to 64
    /// stops. Left out, black at 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// How `gradient` blends the colors between two stops. Usual: `rgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation_space: Option<InterpolationSpace>,
    /// Moves the level of `gradient` along its stops: the level less the
    /// offset gives the color. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// What `gradient` shows below level 0 and above level 1. Usual: `once`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<GradientRepeat>,
    /// The samples of `gradient` in each pixel. Usual: `1x1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_pixel: Option<SubPixel>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the level of a `fast_noise` becomes a color.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoiseColoring {
    /// `color1` at level 0 blends into `color2` at level 1.
    #[default]
    TwoColor,
    /// The `stops` at their levels.
    Gradient,
}

/// The size of the picture that a node makes. A field left out is at its
/// usual value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageFormat {
    /// On, the picture has the size of the clip's own picture. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub auto_resolution: bool,
    /// Without `auto_resolution`, the width in pixels, from 1 to 32768.
    /// Usual: the width of the clip's own picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Without `auto_resolution`, the height in pixels, from 1 to 32768.
    /// Usual: the height of the clip's own picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

impl Default for ImageFormat {
    fn default() -> Self {
        Self {
            auto_resolution: true,
            width: None,
            height: None,
        }
    }
}

/// The text of a `text_plus` node and how it lies on the picture. S is its
/// `size` and W the width of the picture. The line height of the font, from
/// its ascent to its descent, is 0.8 × S × W. A field left out is at its
/// usual value. Its numbers can have keyframes, in the `keys` of its node.
/// It draws its text with each of its shading elements that is on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextPlus {
    /// The text. A line break starts a new line. Usual: no text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The font family. Usual: Open Sans where it is installed, else the
    /// sans-serif font of the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The face of the family, for example `Regular`, `Bold` or `Bold
    /// Italic`. Usual: `Bold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// S, from 0 to 1000000. Usual: 0.08.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// The space between two characters grows by (tracking - 1) × S × W,
    /// from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// The baselines of two lines are 0.8 × S × W × line spacing apart, from
    /// -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// The point of the text that goes on `center`, down, from -1000000 to
    /// 1000000. At
    /// -1 the top of the block, which is one em less the descent of the font
    /// above the first baseline. At 1 the last baseline. In between, a
    /// straight blend; 0 is the middle. In a text box with `wrap_to_box` or
    /// `clip_to_box`, where the lines lie down the box: -1 the first ascent
    /// on its top, 1 the last descent on its bottom. Without both, the
    /// block above lies down the box in the same way. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_anchor: Option<f64>,
    /// The point of each line that goes on `center`, across, from -1000000
    /// to 1000000.
    /// At -1 the start of the line, at 1 the end of its last character's
    /// advance, 0 the middle. In a text box, where each line lies across the
    /// box: -1 its start on the left side, 1 its end on the right side.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_anchor: Option<f64>,
    /// In a `text_box`, how far the lines spread down to fill the box, from
    /// -1000000 to 1000000. At 1 the block is as high as the box. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_justify: Option<f64>,
    /// In a `text_box`, how far each line spreads across to fill the box,
    /// from -1000000 to 1000000. At 1 the line is as wide as the box. The
    /// spaces of the line take the room. Below 0 it does not spread. The
    /// last line of each paragraph does not spread. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_justify: Option<f64>,
    /// How the lines lie. Usual: `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_type: Option<TextLayout>,
    /// The width of the `text_box`, or the diameter of the `circle`, as a
    /// part of the width of the picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of the `text_box`, as a part of the height of the
    /// picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// On, the lines of a `text_box` break at spaces to fit its width. A
    /// word wider than the box breaks between its letters. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_to_box: Option<bool>,
    /// On, a `text_box` draws only the characters that are fully inside it.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_to_box: bool,
    /// How the characters fit along the `circle`. Usual: `spacing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_characters: Option<FitCharacters>,
    /// The points of the `path`, each `[in handle, point, out handle]`, each
    /// `[x, y]` in picture widths and picture heights from `center`, y up. A
    /// segment goes from a point by its out handle and the in handle of the
    /// next point. At most 128 points. Usual: no points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<CurvePoint>,
    /// Where the anchor of the text lies along the `path`, as a part of its
    /// length from its first point, from -1000000 to 1000000. Out of 0 to
    /// 1, the text goes on along the line of the end. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_on_path: Option<f64>,
    /// Where the text goes, `[x, y]` as fractions of the picture from its
    /// bottom left, each from -1000000 to 1000000. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How large the laid out text is, about `center`, from -1000000 to
    /// 1000000. Below 0 the text also turns half a turn. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_size: Option<f64>,
    /// Degrees the text is turned counterclockwise about `center`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Degrees the text turns about the line across `center`. At 90 its
    /// top goes away from the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees the text turns about the line up through `center`. At 90 its
    /// right side comes toward the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// The order of the three turns of the text. Usual: `xyz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_order: Option<RotationOrder>,
    /// How far the text goes away from the viewer, in picture widths, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_z: Option<f64>,
    /// The viewer looks at `center` from 1 / perspective picture widths in
    /// front of it, from -1000000 to 1000000. At 0 the depth of a point does
    /// not move it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<f64>,
    /// Each space between two words grows by (word spacing - 1) × its own
    /// width, from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_spacing: Option<f64>,
    /// How each character changes about its axis: the middle of its
    /// advance, on its baseline. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub character: TextTransform,
    /// How each word changes about its axis: the middle of its advance, on
    /// its baseline. A word changes after its characters. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub word: TextTransform,
    /// How each line changes about its axis: the middle of its advance, on
    /// its baseline. A line changes after its words. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub line: TextTransform,
    /// The order in which the shading elements draw. Usual: `priority`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<SortBy>,
    /// The shading elements that are not at their usual values, one for
    /// each `element` at most. Usual: none, and then only element 1 is on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shading: Vec<ShadingElement>,
}

/// The order in which the shading elements of a text draw, from the back to
/// the front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    /// By the `priority` of each element. Of two elements with the same
    /// priority, the lower `element` draws over.
    #[default]
    Priority,
    /// By each character of each element: the character farthest from the
    /// viewer draws at the back. The viewer is the width of the picture ÷
    /// `perspective` in front of its middle. The distance is to the axis
    /// of the character: the middle of its advance, on its baseline. A
    /// border goes by the axis of its `border_level`. At `perspective` 0,
    /// the order is the order of depth. At the same distance, the order of
    /// `priority` stays.
    Distance,
    /// By the `offset_z` of each element: the farthest element draws at the
    /// back. Elements at the same depth draw in the order of `priority`.
    ZPosition,
}

/// How a shading element of a `text_plus` is colored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorType {
    /// One `color`.
    #[default]
    Solid,
    /// The `stops` of a gradient, from the bottom to the top of the box of
    /// its `mapping_level`.
    Gradient,
    /// The picture of the node on its color image input, on the box of its
    /// `mapping_level`. With no node there, the element draws in its `color`.
    Image,
}

/// How the picture of an `image` shading element fits the box of its
/// `mapping_level`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShadingMapping {
    /// The picture fills the box: its width goes to the width of the box,
    /// and its height to the height of the box.
    StretchToFit,
    /// The picture keeps its aspect: its height goes to the height of the
    /// box. At `text` and `full_image` it fills the box.
    #[default]
    MaintainAspect,
}

/// How an `image` shading element reads its picture between pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageSampling {
    /// The nearest pixel.
    None,
    /// A straight blend of the four nearest pixels.
    #[default]
    Pixel,
    /// The mean of the pixels under each pixel of the text.
    Area,
}

/// What an `image` shading element shows past the edges of its picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageEdges {
    /// Nothing: the element is clear there.
    Black,
    /// The picture again, side by side.
    #[default]
    Wrap,
    /// The pixels of its edge, drawn out.
    Duplicate,
}

/// The box that one gradient of a shading element spans. The box goes with
/// the characters as they move and turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingLevel {
    /// The picture.
    FullImage,
    /// The whole text: from the last baseline up to one em less the descent
    /// of the font above the first baseline, as wide as the widest line.
    Text,
    /// Each line: its advance with the descent of the font added at each
    /// side, from the descent to the ascent of the font.
    Line,
    /// Each word: its advance with the descent of the font added at each
    /// side, from the descent to the ascent of the font.
    Word,
    /// Each character: its advance, from the descent to the ascent of the
    /// font.
    #[default]
    Character,
}

/// The order of three turns in 3D. `xyz` turns about x first, then about y,
/// then about z.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RotationOrder {
    /// X, then y, then z.
    #[default]
    Xyz,
    /// X, then z, then y.
    Xzy,
    /// Y, then x, then z.
    Yxz,
    /// Y, then z, then x.
    Yzx,
    /// Z, then x, then y.
    Zxy,
    /// Z, then y, then x.
    Zyx,
}

/// How each character, word or line of a `text_plus` changes about its
/// axis. It is sized, then sheared, then turned. W is the width of the
/// picture. A field left out is at its usual value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextTransform {
    /// The axis moves by `[x, y]` × W, y up, each from -1000000 to 1000000.
    /// Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,
    /// The axis moves away from the viewer by this × W, from -1000000 to
    /// 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_z: Option<f64>,
    /// Degrees it turns counterclockwise about the axis. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Degrees it turns about the line across the axis. At 90 its top goes
    /// away from the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees it turns about the line up through the axis. At 90 its right
    /// side comes toward the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// The order of its three turns. Usual: `xyz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_order: Option<RotationOrder>,
    /// Each point moves left by this × its height above the axis, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shear_x: Option<f64>,
    /// Each point moves down by this × its distance to the right of the
    /// axis, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shear_y: Option<f64>,
    /// Its width grows by this about the axis, from -1000000 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_x: Option<f64>,
    /// Its height grows by this about the axis, from -1000000 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_y: Option<f64>,
}

/// One of the eight shading elements of a `text_plus`: a fill, an outline
/// or a box that it draws its text with. S is the `size` of the text and W
/// the width of the picture. An element of a higher `priority` draws over
/// one of a lower priority; with the same priority, the lower `element`
/// draws over. A field left out is at the usual value of its element.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShadingElement {
    /// Which element, from 1 to 8.
    pub element: u8,
    /// On, the element draws. Usual: on for element 1, off for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Its name. Usual: `White Solid Fill`, `Red Outline`, `Black Shadow`
    /// and `Blue Border` for elements 1 to 4, then `Element 5` to `Element 8`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What it draws. Usual: `text_outline` for element 2, `border_fill`
    /// for element 4, else `text_fill`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    /// Its color, `[r, g, b]`, each from -1000000 to 1000000. Usual:
    /// `[1, 0, 0]` for element 2,
    /// `[0, 0, 0]` for element 3, `[0, 0, 1]` for element 4, else `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// How much of it shows, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// How it is colored. Usual: `solid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_type: Option<ColorType>,
    /// The colors of a `gradient`, from 2 to 64 stops. Left out, black at
    /// 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// What one `gradient` or `image` spans. Usual: `character`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_level: Option<MappingLevel>,
    /// Turns a `gradient` or an `image` counterclockwise about the middle
    /// of its box, in degrees, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_angle: Option<f64>,
    /// Makes a `gradient` or an `image` larger about the middle of its box,
    /// from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_size: Option<f64>,
    /// Makes a `gradient` longer along its own line, or an `image` higher,
    /// after `mapping_size`, from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_aspect: Option<f64>,
    /// How the picture of an `image` fits its box. Usual:
    /// `maintain_aspect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_mapping: Option<ShadingMapping>,
    /// How an `image` reads its picture. Usual: `pixel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sampling: Option<ImageSampling>,
    /// What an `image` shows past the edges of its picture. Usual: `wrap`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_edges: Option<ImageEdges>,
    /// The width of an outline, thickness × S × W, from 0 to 1000000. The
    /// outline is centered on the edge. Usual: 0.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// On, an outline keeps only its half outside the edge. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_only: bool,
    /// How the corners of an outline are drawn. Usual: `rounded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// What one border goes around. Usual: `character`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_level: Option<BorderLevel>,
    /// The left and the right side of each border move out by 0.2 ×
    /// this × S × W, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_horizontal: Option<f64>,
    /// The top and the bottom of each border move out by 0.2 × this × S × W,
    /// from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_vertical: Option<f64>,
    /// The radius of the corners of a border, round × S × W, from 0 to
    /// 1000000. It goes up to half of the shorter side. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// How soft it is across, from 0 to 1000000. Each character, outline
    /// or border blurs alone, and then draws over the ones before it.
    /// Usual: 5 for element 3, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_x: Option<f64>,
    /// How soft it is down, from 0 to 1000000. Usual: 5 for element 3,
    /// else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_y: Option<f64>,
    /// Makes the soft element brighter, × 1 ÷ (1 − this), from 0 to 1. The
    /// values can go above 1. It has no effect without softness. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_glow: Option<f64>,
    /// How much of the soft element shows, from 0 to 1. The sharp element
    /// fills the rest. It has no effect without softness. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_blend: Option<f64>,
    /// On, softness blurs the picture of an `image` element with its alpha.
    /// Off, the sharp picture shows under the blurred alpha. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub softness_on_fill: bool,
    /// How far it moves, `[x, y]` in units of S × W, up, each from -1000000
    /// to 1000000. It turns and sizes with the text. Usual: `[0.05, -0.05]`
    /// for element 3, else `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How far it moves away from the viewer, in units of S × W, from
    /// -1000000 to 1000000. It turns and sizes with the text. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_z: Option<f64>,
    /// How each character changes about its axis, before its own
    /// `character` change. Its `pivot` and `pivot_z` are in units of S × W.
    /// A border changes about the axis of its `border_level`, a `text`
    /// border about `center`. Its `rotation_order` stays `xyz`. Usual: no
    /// change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub transform: TextTransform,
    /// Its place in the stack, from -1000000 to 1000000. Usual: 9 less its
    /// element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<f64>,
    /// The keyframes of its values, on frames of the composition. Left out
    /// when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// How a `text_plus` lays out its lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextLayout {
    /// The anchors of the text go on `center`.
    #[default]
    Point,
    /// The text lies in a box of `width` × `height` about `center`. The
    /// anchors set where the lines lie in the box: -1 the top or the left
    /// side, 1 the bottom or the right side. There the block goes from the
    /// ascent of the first line to the descent of the last line.
    TextBox,
    /// The lines run clockwise along a circle about `center`, of `width`.
    /// Each character stands upright on the circle. The text is laid out as
    /// for `point`, with its anchor at the top of the circle. The vertical
    /// anchor sets how far out the lines lie: at 1 the last baseline is on
    /// the circle.
    Circle,
    /// The lines run along `path`. The text is laid out as for `point`,
    /// with its anchor at `position_on_path`. Each character turns with the
    /// path at the middle of its advance. The vertical anchor sets how far
    /// the lines lie from the path: at 1 the last baseline is on the path.
    /// With fewer than two points, the text lies as for `point`.
    Path,
}

/// How the characters of a `text_plus` fit along its `circle`. A character
/// on the circle is narrower at its baseline than at the circle when its
/// baseline is inside the circle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FitCharacters {
    /// The advances go along the circle. The characters keep their size.
    None,
    /// The advances go along the baseline of each line. Thus the characters
    /// do not overlap at their baselines.
    #[default]
    Spacing,
    /// The advances go along the circle. Each character is narrower or
    /// wider by the radius of its baseline over the radius of the circle.
    HorizontalSize,
    /// As `horizontal_size`, but the character is also lower or higher,
    /// about its baseline.
    Size,
}

/// What a shading element of a `text_plus` draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// The shapes of the characters, filled.
    #[default]
    TextFill,
    /// A line along the edges of the characters.
    TextOutline,
    /// A filled box behind the text.
    BorderFill,
    /// A line along the edge of the box.
    BorderOutline,
}

/// How the corners of an outline are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JoinStyle {
    /// A point.
    Sharp,
    /// An arc.
    #[default]
    Rounded,
    /// A straight cut.
    Beveled,
}

/// What one border of a `text_plus` goes around. Each box is as high as
/// its lines, from the ascent of the font to its descent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BorderLevel {
    /// The whole text: as wide as its widest line.
    Text,
    /// Each line.
    Line,
    /// Each word.
    Word,
    /// Each character that is not a space: one advance wide.
    #[default]
    Character,
}

/// What lies around the foreground of a `merge`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeEdges {
    /// Clear black.
    #[default]
    Canvas,
    /// The foreground again, in a grid.
    Wrap,
    /// The pixels of its edges, repeated.
    Duplicate,
    /// The foreground again, in a grid, each other copy mirrored.
    Mirror,
}

/// How a `merge` or the `match_move` of a `tracker` reads the moved
/// picture between its pixels. Each filter but `nearest_neighbor` weighs
/// the pixels near the point by a kernel of their distance d, in pixels of
/// the picture, across and down. The weights add up to 1. Where the picture
/// gets smaller by a factor, the kernel gets wider by that factor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterMethod {
    /// The pixel under the point, also where the picture gets smaller.
    NearestNeighbor,
    /// 1 for d under 0.5, and 0.5 at 0.5.
    Box,
    /// 1 - d, out to 1.
    #[default]
    Linear,
    /// The quadratic B-spline, out to 1.5.
    Quadratic,
    /// The cubic B-spline, out to 2. It is soft.
    Cubic,
    /// The Catmull-Rom spline, out to 2.
    CatmullRom,
    /// exp(-2 d²), out to 2.5.
    Gaussian,
    /// The Mitchell-Netravali cubic with B and C at 1/3, out to 2.
    Mitchell,
    /// sinc(d) × sinc(d / 3), out to 3.
    Lanczos,
    /// sinc(d) × the window of `window_method`, out to 4.
    Sinc,
    /// 2 J1(π d) / (π d) × the window of `window_method`, out to 3.2383.
    Bessel,
}

/// The window of a `sinc` or a `bessel` filter. t is d over the reach of
/// the filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowMethod {
    /// 0.5 + 0.5 cos(π t).
    #[default]
    Hanning,
    /// 0.54 + 0.46 cos(π t).
    Hamming,
    /// 0.42 + 0.5 cos(π t) + 0.08 cos(2π t).
    Blackman,
    /// I0(6.5 √(1 - t²)) / I0(6.5).
    Kaiser,
}

/// The math of a `merge`. F and B are the colors of the foreground and the
/// background, with their alphas multiplied in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApplyMode {
    /// F × x + B × y, with x and y from the `operator`.
    #[default]
    Normal,
    /// As `normal`, with each color of F and B, up to 1, as its alpha.
    Screen,
    /// As `normal` with `over`.
    Dissolve,
    /// The darker of the two colors.
    Darken,
    /// The two colors multiplied.
    Multiply,
    /// The background darker by the foreground.
    ColorBurn,
    /// The sum of the colors less 1.
    LinearBurn,
    /// The whole color with the lower luma.
    DarkerColor,
    /// The lighter of the two colors.
    Lighten,
    /// The background lighter by the foreground.
    ColorDodge,
    /// The sum of the colors, up to 1.
    LinearDodge,
    /// The whole color with the higher luma.
    LighterColor,
    /// Multiply or screen, by the background.
    Overlay,
    /// A soft darker or lighter, by the foreground.
    SoftLight,
    /// Multiply or screen, by the foreground.
    HardLight,
    /// Color burn or color dodge, by the foreground.
    VividLight,
    /// Linear burn or linear dodge, by the foreground.
    LinearLight,
    /// Darken or lighten, by the foreground.
    PinLight,
    /// 0 or 1, by the sum of the colors.
    HardMix,
    /// The difference of the colors.
    Difference,
    /// As `difference`, with less contrast.
    Exclusion,
    /// The hue of the foreground, with the saturation and the lightness of
    /// the background.
    Hue,
    /// The saturation of the foreground, with the hue and the lightness of
    /// the background.
    Saturation,
    /// The hue and the saturation of the foreground, with the luma of the
    /// background.
    Color,
    /// The luma of the foreground, with the hue and the saturation of the
    /// background.
    Luminosity,
    /// √(F² + B²), alpha too.
    Hypotenuse,
    /// 2 × F × B ÷ (F + B), alpha too.
    Geometric,
}

/// Which parts of the two pictures a `normal` or `screen` merge keeps, as
/// x and y of F × x + B × y. fa and ba are the alphas of the foreground and
/// the background.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeOperator {
    /// x = 1, y = 1 - fa.
    #[default]
    Over,
    /// x = ba, y = 0.
    In,
    /// x = 1 - ba, y = 0.
    HeldOut,
    /// x = ba, y = 1 - fa.
    Atop,
    /// x = 1 - ba, y = 1 - fa.
    #[serde(rename = "xor")]
    XOr,
    /// x = 1. Where fa is less than ba, y = 1 - fa ÷ ba, else 0.
    Conjoint,
    /// x = 1. Where fa + ba is less than 1, y = 1, else (1 - fa) ÷ ba.
    Disjoint,
    /// x = 0, y = fa.
    Mask,
    /// x = 0, y = 1 - fa.
    Stencil,
    /// x = 1 - ba, y = 1.
    Under,
}

/// The tools that a composition takes: `blur`, the kinds of effect, the
/// masks, `merge`, `text_plus`, `background`, and the picture coming in and
/// going out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolType {
    Blur,
    GaussianBlur,
    MosaicBlur,
    Glow,
    FilmGrain,
    Vignette,
    Sharpen,
    ColorSpaceTransform,
    Ellipse,
    Rectangle,
    Polygon,
    Tracker,
    Merge,
    TextPlus,
    Background,
    FastNoise,
    Plasma,
    Mandelbrot,
    DaySky,
    MediaIn,
    MediaOut,
}

/// A blur of the clip's own pixels. Its spread follows the width of the
/// picture, across and down. With `fast_gaussian`, the sigma is 0.000598 ×
/// the size × the width of the picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Blur {
    /// The shape of the blur. Usual: `fast_gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// How much it blurs, across and with `lock_xy` also down, from 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Off, `y_size` sets the blur down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub lock_xy: bool,
    /// Without `lock_xy`, how much it blurs down, from 0 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_size: Option<f64>,
    /// How many boxes a `multi_box` filter uses, from 1 to 64. Usual: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// What lies beyond the edges of the picture. Usual: `frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
    /// Which of red, green, blue and alpha it blurs. Usual: all four.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<[bool; 4]>,
}

/// The shape of a `blur`. The spreads below are for each unit of size, as
/// parts of the width of the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlurFilter {
    /// One flat box, 0.002831 wide.
    Box,
    /// A triangle, 0.001445 from its middle to each end: two boxes.
    Bartlett,
    /// `passes` flat boxes in a row, with the sigma of `fast_gaussian`.
    MultiBox,
    /// A Gaussian curve with a sigma of 0.000605.
    Gaussian,
    /// A Gaussian curve with a sigma of 0.000598.
    #[default]
    FastGaussian,
}

/// What a `blur` takes from beyond the edges of the picture, and where a
/// mask is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlurClipping {
    /// Clear black, so the edges of a blurred picture fade. A mask is also
    /// made beyond the picture.
    None,
    /// The pixels of the edge, repeated. Not for a mask.
    Domain,
    /// The pixels of the edge, repeated. A mask is made in the picture only.
    #[default]
    Frame,
}

/// The channel of a picture on the effect mask input of a tool that gives
/// the mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskChannel {
    Red,
    Green,
    Blue,
    #[default]
    Alpha,
    /// The hue, from 0 to 1: red 0, green 1/3 and blue 2/3.
    Hue,
    /// 0.299 × red + 0.587 × green + 0.114 × blue.
    Luminance,
    /// (largest − smallest) / largest of red, green and blue.
    Saturation,
    /// 0. A picture of a composition has no coverage channel.
    Coverage,
}

/// A mask: where the tool that it is on works. A field left out is at its
/// usual value. Its numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mask {
    /// Off, the viewer shows no handles of the mask. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub show_view_controls: bool,
    /// How strong the mask is, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// How soft its edge is, from 0 to 1: a blur of the mask by its
    /// `filter`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    /// How the soft edge blurs the mask. `fast_gaussian` has a sigma of
    /// 0.431 × `soft_edge` × the width of the picture, and `gaussian` 0.4276.
    /// `box`, `bartlett` and `multi_box` have 0.4135, from one, two or
    /// `passes` flat boxes. Usual: `fast_gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// How many boxes a `multi_box` soft edge uses, from 1 to 64. Usual: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// How far its edge moves out, from -1 to 1: half of this × the width
    /// of the picture. Below 0, the edge moves in. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    /// How its own mask joins the masks on its effect mask input. With
    /// nothing on that input, the mask is its own mask. Usual: `merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_mode: Option<PaintMode>,
    /// On, the mask is the part outside its shape. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Off, the mask is only the band within half of `border_width` × the
    /// width of the picture from its edge. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub solid: bool,
    /// Its middle, `[x, y]` as fractions of the picture from its bottom left,
    /// each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The width of an `ellipse` or a `rectangle`, as a fraction of the
    /// width of the picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of an `ellipse`, as a fraction of the width of the
    /// picture. The height of a `rectangle`, as a fraction of the height of
    /// the picture. From 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Degrees an `ellipse` or a `rectangle` is turned counterclockwise
    /// about its middle, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// How large a `polygon` is, from 0 to 1000000: its points are this
    /// many times as far from its middle. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Degrees a `polygon` is turned counterclockwise about its middle,
    /// before its `x_rotation` and its `y_rotation`. From -1000000 to
    /// 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_rotation: Option<f64>,
    /// Degrees a `polygon` is tilted about its horizontal axis, after its
    /// `z_rotation`. It is seen from the front, with no perspective: its
    /// height becomes the cosine of this × its height. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees a `polygon` is tilted about its vertical axis, after its
    /// `x_rotation`. It is seen from the front, with no perspective. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// How round the corners of a `rectangle` are, from 0 to 1: each corner
    /// is a quarter circle with a radius of this × half of its shorter side.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f64>,
    /// How the sharp corners of a `rectangle` are drawn where its edge moves
    /// out: `sharp` keeps a square corner, `rounded` gives an arc and
    /// `beveled` cuts the corner straight. Usual: `sharp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// Which parts a `polygon` whose sides cross covers. Usual: `alternate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_method: Option<FillMethod>,
    /// Where it is made: `none` or `frame`. `none` also makes it beyond the
    /// picture, so the soft edge of a part outside reaches in. `frame` makes
    /// it in the picture only, and its soft edge repeats the edge pixels.
    /// Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
    /// The corners of a `polygon`, in their order. Each is `[x, y]` from its
    /// middle: x as a fraction of the width of the picture, and y as a
    /// fraction of its height, up. From 3 to 128 of them. With fewer, it
    /// covers nothing. Usual: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
}

/// How a mask joins its own mask n with the masks i on its effect mask
/// input. n is its shape after `invert` and `level`. c is its shape before
/// `level`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaintMode {
    /// n + i × (1 − c).
    #[default]
    Merge,
    /// i + n, at most 1.
    Add,
    /// i − n, at least 0.
    Subtract,
    /// The smaller of i and n.
    Minimum,
    /// The larger of i and n.
    Maximum,
    /// (i + n) / 2.
    Average,
    /// i × n.
    Multiply,
    /// n where n is above 0, else i.
    Replace,
    /// i + n − 2 × i × n: n turns i over.
    Invert,
    /// n.
    Copy,
    /// i.
    Ignore,
}

/// Which parts a polygon whose sides cross covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FillMethod {
    /// A part that the sides go around an even number of times is a hole.
    #[default]
    Alternate,
    /// Each part that the sides go around is covered.
    NonZeroWinding,
}

/// The keyframes of one value of an effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectKeys {
    pub value: EffectValue,
    /// On a point (`position`, `center`), `value` is X. A handle value moves
    /// X. Y keeps the handle frames and a value offset of 0.
    pub keys: Vec<Keyframe>,
    /// Y of each keyframe of a point, in the same order. Left out for a
    /// value of one number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub y: Vec<f64>,
}

/// A value of an effect that can have keyframes. A color or a list of
/// channels has one value for each of its numbers. A position or a center is
/// one value, a point with X and Y. `softness`, `opacity` and `saturation` are
/// values of more than one kind of effect. The six `area_` values are the
/// center, the size, the rotation and the softness of the area of an effect.
/// An effect of any kind has them while it has an area. A node of a
/// composition has the values of its tool: `size` and `y_size` of a blur,
/// and `level`, `soft_edge`, `border_width`, `center`, `width`, `height`,
/// `angle`, `corner_radius`, `size`, `z_rotation`, `x_rotation` and
/// `y_rotation` of a mask. A blur and an effect also have `blend`. A
/// `text_plus` has `size`, `tracking`, `line_spacing`, its two anchors and
/// its two justifies, `center`, `layout_size`, `angle`, `position_on_path`,
/// `width` and `height` of its text box, `word_spacing`, `x_rotation`,
/// `y_rotation`, `center_z`, `perspective`, and the pivots, the angles, the
/// shears and the sizes of its `character`, `word` and `line` transforms,
/// from `character_pivot` to `line_y_rotation`. A shading element of a `text_plus` has `opacity`, its color, `softness_x`,
/// `softness_y`, `softness_glow`, `softness_blend`, `shading_offset`, `shading_offset_z` and `priority`, `mapping_angle`,
/// `mapping_size` and `mapping_aspect` of a gradient, with `thickness` on an
/// outline, and `extend_horizontal`, `extend_vertical` and `round` on a
/// border, and the pivot, the angles, the shears and the sizes of its
/// `transform`, from `shading_pivot` to `shading_size_y`. A `background` has the four channels of each of its four
/// colors, from `top_left_red` to `bottom_right_alpha`, and `start`, `end`
/// and `offset` of its gradient. A `fast_noise` has `center`, `detail`,
/// `brightness`, `contrast`, `scale`, `y_scale`, `angle`, `seethe`,
/// `seethe_rate` and the four channels of `color1` and `color2`. A `plasma`
/// has `scale`, `phase`, `red_phase`, `green_phase`, `blue_phase`,
/// `alpha_phase`, and `circle1_center` to `circle4_scale`. A `mandelbrot`
/// has `x_position`, `y_position`, `zoom`, `escape_limit`, `iterations`,
/// `rotation`, `gradient_curve`, and the four phases and repetitions. A
/// `day_sky` has `latitude`, `longitude`, `time`, `turbidity`, `exposure`
/// and the five values of its Advanced rows. A title has the values of its
/// shadow and its background, from `shadow_offset` to `background_opacity`.
/// `shadow_offset` and `background_center` are points. A pattern of a
/// `tracker` has `x_offset` and `y_offset`, and a `point` pattern also
/// `search_width` and `search_height`.
/// `freeze` of a Film Grain is a curve from 0 to 1. Freeze is on where the
/// curve is 0.5 or more. A Color Space Transform has `max_input`,
/// `max_output`, `adaptation`, `sat_rolloff_start`, `sat_rolloff_limit`,
/// `saturation_knee` and `saturation_max`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EffectValue {
    Blend,
    Strength,
    VerticalStrength,
    HorizontalRed,
    HorizontalGreen,
    HorizontalBlue,
    HorizontalAlpha,
    VerticalRed,
    VerticalGreen,
    VerticalBlue,
    VerticalAlpha,
    PixelFrequency,
    SmoothStrength,
    Aliasing,
    XOffset,
    YOffset,
    Aspect,
    Position,
    Threshold,
    AlphaThreshold,
    Spread,
    HvRatio,
    RelativeSpreadRed,
    RelativeSpreadGreen,
    RelativeSpreadBlue,
    Gain,
    Gamma,
    ColorFilterRed,
    ColorFilterGreen,
    ColorFilterBlue,
    SecondaryGain,
    SecondarySpread,
    SecondaryColorRed,
    SecondaryColorGreen,
    SecondaryColorBlue,
    AtmosphereStrength,
    AtmosphereDetail,
    AtmosphereScale,
    AtmosphereRatio,
    AtmosphereEvolution,
    AtmosphereSeethe,
    Recovery,
    Opacity,
    Freeze,
    Texture,
    GrainSize,
    GrainAspect,
    GrainStrength,
    Offset,
    Symmetry,
    Softness,
    Saturation,
    DetailLoss,
    ChannelGainRed,
    ChannelGainGreen,
    ChannelGainBlue,
    Shadows,
    Midtones,
    Highlights,
    Size,
    Rotation,
    Anamorphism,
    Center,
    Transparency,
    ColorRed,
    ColorGreen,
    ColorBlue,
    SharpenAmount,
    FineDetailSize,
    FineDetails,
    MediumDetails,
    LargeDetails,
    SharpenChroma,
    MaxInput,
    MaxOutput,
    Adaptation,
    SatRolloffStart,
    SatRolloffLimit,
    SaturationKnee,
    SaturationMax,
    YSize,
    Level,
    SoftEdge,
    BorderWidth,
    Width,
    Height,
    Angle,
    CornerRadius,
    ZRotation,
    XRotation,
    YRotation,
    SubtractiveAdditive,
    AlphaGain,
    BurnIn,
    ForegroundZOffset,
    BackgroundSubtractiveAdditive,
    ReferenceWidth,
    ReferenceHeight,
    Tracking,
    LineSpacing,
    LayoutSize,
    PositionOnPath,
    CharacterPivot,
    CharacterAngle,
    CharacterShearX,
    CharacterShearY,
    CharacterSizeX,
    CharacterSizeY,
    WordSpacing,
    WordPivot,
    WordAngle,
    WordShearX,
    WordShearY,
    WordSizeX,
    WordSizeY,
    LinePivot,
    LineAngle,
    LineShearX,
    LineShearY,
    LineSizeX,
    LineSizeY,
    CenterZ,
    Perspective,
    CharacterPivotZ,
    CharacterXRotation,
    CharacterYRotation,
    WordPivotZ,
    WordXRotation,
    WordYRotation,
    LinePivotZ,
    LineXRotation,
    LineYRotation,
    VerticalAnchor,
    HorizontalAnchor,
    VerticalJustify,
    HorizontalJustify,
    Thickness,
    ExtendHorizontal,
    ExtendVertical,
    Round,
    SoftnessX,
    SoftnessY,
    SoftnessGlow,
    SoftnessBlend,
    ShadingOffset,
    ShadingOffsetZ,
    ShadingPivot,
    ShadingPivotZ,
    ShadingAngle,
    ShadingXRotation,
    ShadingYRotation,
    ShadingShearX,
    ShadingShearY,
    ShadingSizeX,
    ShadingSizeY,
    MappingAngle,
    MappingSize,
    MappingAspect,
    Priority,
    TopLeftRed,
    TopLeftGreen,
    TopLeftBlue,
    TopLeftAlpha,
    TopRightRed,
    TopRightGreen,
    TopRightBlue,
    TopRightAlpha,
    BottomLeftRed,
    BottomLeftGreen,
    BottomLeftBlue,
    BottomLeftAlpha,
    BottomRightRed,
    BottomRightGreen,
    BottomRightBlue,
    BottomRightAlpha,
    Start,
    End,
    Detail,
    Brightness,
    Contrast,
    Scale,
    YScale,
    Seethe,
    SeetheRate,
    Color1Red,
    Color1Green,
    Color1Blue,
    Color1Alpha,
    Color2Red,
    Color2Green,
    Color2Blue,
    Color2Alpha,
    Phase,
    RedPhase,
    GreenPhase,
    BluePhase,
    AlphaPhase,
    Circle1Center,
    Circle1Scale,
    Circle2Center,
    Circle2Scale,
    Circle3Center,
    Circle3Scale,
    Circle4Center,
    Circle4Scale,
    XPosition,
    YPosition,
    Zoom,
    EscapeLimit,
    Iterations,
    GradientCurve,
    RedRepetitions,
    GreenRepetitions,
    BlueRepetitions,
    AlphaRepetitions,
    Latitude,
    Longitude,
    Time,
    Turbidity,
    Exposure,
    HorizonBrightness,
    HorizonLuminance,
    CircumsolarIntensity,
    CircumsolarWidth,
    BackscatteredLight,
    ShadowOffset,
    ShadowBlur,
    ShadowOpacity,
    BackgroundOutlineWidth,
    BackgroundWidth,
    BackgroundHeight,
    BackgroundCornerRadius,
    BackgroundCenter,
    BackgroundOpacity,
    TextSize,
    TextTracking,
    TextLineSpacing,
    TextOutlineSize,
    SearchWidth,
    SearchHeight,
}

/// What an effect does, with its own values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectKind {
    /// A Gaussian blur across and down the frame.
    GaussianBlur(GaussianBlur),
    /// The picture as cells of one color each.
    MosaicBlur(MosaicBlur),
    /// A soft light around the bright parts of the picture.
    Glow(Box<Glow>),
    /// Noise with the look of film over the picture.
    FilmGrain(Box<FilmGrain>),
    /// A soft shape with the picture inside it and a color around it.
    Vignette(Vignette),
    /// Makes the detail of the picture stronger.
    Sharpen(Sharpen),
    /// Takes the picture from one color space and gamma to another.
    ColorSpaceTransform(ColorSpaceTransform),
}

/// The effects there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectType {
    GaussianBlur,
    MosaicBlur,
    Glow,
    FilmGrain,
    Vignette,
    Sharpen,
    ColorSpaceTransform,
}

/// A Gaussian blur. Its spread (the sigma of its curve) is 0.075 × the
/// strength² × √(width × height) of the picture on the frame, after its fit
/// and its zoom, times the zoom of the compound clips around it. A channel
/// value multiplies it for that channel and that way. It works on the code
/// values, across and down the frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GaussianBlur {
    /// How strong the blur is, from 0 (none) to 1; with `split`, across.
    /// Usual: 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Across and down at strengths of their own: `strength` across and
    /// `vertical_strength` down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub split: bool,
    /// With `split`, how strong the blur is down, from 0 to 1. Usual: 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_strength: Option<f64>,
    /// The blur across on red, green, blue and alpha, each a multiple of
    /// its spread from 0 (none) to 2. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_channels: Option<[f64; 4]>,
    /// The blur down on red, green, blue and alpha, each a multiple of its
    /// spread from 0 (none) to 2. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_channels: Option<[f64; 4]>,
    /// What the blur takes from beyond the frame's edges. Usual: `reflect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
}

/// A mosaic: the frame in cells, each of one color. A cell is 2 × √(the
/// picture's width × its height) / `pixel_frequency` high, and `aspect` times
/// that wide. The picture's size is its size on the frame: its fit, times the
/// zoom of the picture and of the compound clips around it. A cell's color is
/// the mean of a box around its middle, `aliasing` cells across and down,
/// which repeats the frame's edge pixels beyond the frame. It works on the
/// code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MosaicBlur {
    /// How many cells there are: from 0.1 (few, large) to 4000. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_frequency: Option<f64>,
    /// From 0 to 1. It does not change the picture. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_strength: Option<f64>,
    /// The shape of the cells. Usual: `square`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_shape: Option<CellShape>,
    /// The size of the box that makes a cell's color, in cells, from 0 (the
    /// one pixel at its middle) to 2. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliasing: Option<f64>,
    /// Moves the cells to the right by this many half cells, from -1 to 1.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_offset: Option<f64>,
    /// Moves the cells up by this many half cells, from -1 to 1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_offset: Option<f64>,
    /// A cell's width over its height, from 0.001 to 1000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// The point the cells line up on, `[x, y]` as fractions of the picture
    /// on the frame from its bottom left, each from -1000000 to 1000000.
    /// Usual: `[0.5, 0.5]`, the picture's middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// It does not change the picture: the box always repeats the edge
    /// pixels. Usual: `reflect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    /// Works at twice the size and then takes the mean of each 2 × 2, for
    /// clean lines between the cells. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub antialias: bool,
    /// On, a cell also takes the mean of the alpha. Off, the picture keeps
    /// its own alpha and the cells keep their colors, so a clear part adds
    /// its cell's color to the tracks below. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_alpha: Option<bool>,
    /// With `blur_alpha` on, only a cell with no clear part in its box stays,
    /// with an alpha of 1. Elsewhere the alpha is 0, and the picture's own
    /// colors add to the tracks below. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_cells: bool,
}

/// A vignette: a soft shape, with the picture inside it and `color` around
/// it. The shape's radius is 0.7 × (`size` + 0.01) × the picture's height. Its
/// softness is three box blurs, on cells 2 pixels apart. The picture's size is
/// its fit in the frame, before its zoom and its position. They do not move
/// the shape. It works on the code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vignette {
    /// `basic` is an oval in the middle, with `color` in the `normal` mode.
    /// It uses only `size`, `softness`, `anamorphism` and `color`. `advanced`
    /// uses all the values. Usual: `basic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_mode: Option<VignetteMode>,
    /// The shape, in `advanced`. Usual: `oval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_shape: Option<VignetteShape>,
    /// How large the shape is, from 0.01 to 2. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Turns the shape counter-clockwise, in `advanced`, in degrees from
    /// -360 to 360. It comes before `anamorphism`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// How much wider than high the shape is, from 0.2 to 5. Usual: 1.78.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anamorphism: Option<f64>,
    /// The middle of the shape, in `advanced`, `[x, y]` as fractions of the
    /// picture from its bottom left, each from 0 to 1. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How soft the edge of the shape is, from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// How much of the picture shows through the color, in `advanced`, from
    /// 0 (none) to 1 (all). Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparency: Option<f64>,
    /// The color around the shape, `[r, g, b]` in code values. Usual: black,
    /// `[0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// How the color mixes with the picture, in `advanced`. The formulas are
    /// those of a clip's composite mode, with these differences: `divide`
    /// takes a color below 0 as 0, and `hue` with black or white takes the
    /// hue of red and with another gray one fixed hue. Usual: `multiply`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_type: Option<BlendMode>,
}

/// A sharpen: it makes three bands of detail stronger, from fine to large. A
/// band is the difference between two smoothings that keep strong edges. It
/// works on the code values, after the transform and the crop, in pixels of
/// the frame. No value grows with the frame's size. The alpha does not change,
/// and nothing stops the colors at 0 or 1 before the output.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sharpen {
    /// How strong the detail of the brightness is, from 1 (no change) to 5.
    /// Usual: 1.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_amount: Option<f64>,
    /// How large each band's detail is, from 0.01 to 0.1. Usual: 0.05.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_detail_size: Option<f64>,
    /// Multiplies the strength of the fine band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_details: Option<f64>,
    /// Multiplies the strength of the medium band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium_details: Option<f64>,
    /// Multiplies the strength of the large band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_details: Option<f64>,
    /// How strong the detail of the colors is, from 1 to 5. Above 1 it
    /// multiplies the three Details values, and `sharpen_amount` does not
    /// change it. At 1 the colors keep their detail. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_chroma: Option<f64>,
}

/// A color space transform. It decodes `input_gamma` to linear light,
/// changes the primaries of `input_color_space` to those of
/// `output_color_space` through CIE XYZ, and encodes `output_gamma`. The
/// inverse OOTF works after the decode, the gamut mapping and the forward
/// OOTF before the encode. Nikon N-Log, Apple Log, the ACEScct decode and the
/// PQ curves stop the colors. The alpha does not change. It works on the code values, after the transform and the
/// crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColorSpaceTransform {
    /// The primaries of the picture that comes in. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_color_space: Option<TransformSpace>,
    /// The curve of the picture that comes in. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_gamma: Option<TransformGamma>,
    /// The primaries of the picture that goes out. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_color_space: Option<TransformSpace>,
    /// The curve of the picture that goes out. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_gamma: Option<TransformGamma>,
    /// How the light of the input fits into the range of the output.
    /// Usual: `davinci`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_mapping: Option<TransformToneMapping>,
    /// With `luminance_mapping`, `davinci` or `saturation_preserving`,
    /// `max_input` sets the input peak luminance. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_input: Option<bool>,
    /// The input peak luminance in nits, from 48 to 10000, with
    /// `custom_max_input`. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input: Option<f64>,
    /// With `clip`, `luminance_mapping`, `davinci` or `saturation_preserving`,
    /// `max_output` sets the output peak luminance. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_output: Option<bool>,
    /// The top of the output in nits, from 48 to 10000, with
    /// `custom_max_output`. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<f64>,
    /// The mid-tone anchor in nits, from 0.01 to 500, with
    /// `luminance_mapping`, `davinci` or `saturation_preserving`. Usual: 9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptation: Option<f64>,
    /// The luminance in nits where `saturation_preserving` begins to lower
    /// saturation, from 1 to 500. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_start: Option<f64>,
    /// The luminance in nits where `saturation_preserving` reaches neutral
    /// gray, from 500 to 20000. Usual: 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_limit: Option<f64>,
    /// What happens to colors outside the output gamut. Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamut_mapping: Option<TransformGamutMapping>,
    /// The saturation level where `saturation_compression` begins to compress,
    /// from 0.5 to 1.2. Usual: 0.9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_knee: Option<f64>,
    /// The top compressed saturation of `saturation_compression`, from 0.5 to
    /// 1.2. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_max: Option<f64>,
    /// Applies the OOTF of `output_gamma` before the encode: scene light to
    /// display light. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_ootf: Option<bool>,
    /// Applies the inverse OOTF of `input_gamma` after the decode: display
    /// light to scene light. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_ootf: Option<bool>,
    /// Changes the white of `input_color_space` to that of
    /// `output_color_space` with a linear CAT02. Off, the primaries change
    /// and the whites do not. Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_point_adaptation: Option<bool>,
    /// 1.0 in the linear light of the ST2084 and HLG gammas is 203 nits.
    /// Off, it is 100 nits. Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffuse_white_203: Option<bool>,
    /// On, the OOTF of an ST2084 or HLG gamma is the PQ OOTF. Off, an HLG
    /// gamma takes the HLG OOTF, with 1.0 of the scene light at 1200 nits.
    /// Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr_standard_conversion: Option<bool>,
}

/// How a color space transform fits the light of the input into the range
/// of the output, in the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformToneMapping {
    /// The light stays as it is.
    None,
    /// The light stops at the low end and the top of the output gamma.
    Clip,
    /// A fixed highlight rolloff curve from scene light to display light, or
    /// its reverse from display to HDR.
    Simple,
    /// A smooth luminance curve anchored at `adaptation` on both input and
    /// output.
    LuminanceMapping,
    /// A smooth highlight curve anchored at `adaptation` with a shifted
    /// mid-tone output.
    #[default]
    #[serde(rename = "davinci")]
    DaVinci,
    /// Scales each pixel by the luminance curve and lowers saturation above
    /// `sat_rolloff_start` toward `sat_rolloff_limit`.
    SaturationPreserving,
}

impl TransformToneMapping {
    pub const ALL: [TransformToneMapping; 6] = [
        Self::None,
        Self::Clip,
        Self::Simple,
        Self::LuminanceMapping,
        Self::DaVinci,
        Self::SaturationPreserving,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Clip => "Clip",
            Self::Simple => "Simple",
            Self::LuminanceMapping => "Luminance Mapping",
            Self::DaVinci => "DaVinci",
            Self::SaturationPreserving => "Saturation Preserving",
        }
    }
}

/// What a color space transform does to colors outside the output gamut, in
/// the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformGamutMapping {
    /// They stay as they are.
    #[default]
    None,
    /// Compresses out-of-gamut saturation above `saturation_knee` toward
    /// `saturation_max` while keeping luminance.
    SaturationCompression,
    /// Each value below 0 in the output linear light becomes 0.
    Clip,
}

impl TransformGamutMapping {
    pub const ALL: [TransformGamutMapping; 3] =
        [Self::None, Self::SaturationCompression, Self::Clip];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::SaturationCompression => "Saturation Compression",
            Self::Clip => "Clip",
        }
    }
}

/// The primaries of a color space transform, in the order of the menu. Each
/// has a D65 white, unless its doc names another white.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformSpace {
    /// The color space of the timeline: `rec709` in an SDR timeline,
    /// `rec2100` in an HDR timeline and `davinci_wide_gamut` in a
    /// DaVinci Wide Gamut timeline.
    #[default]
    UseTimeline,
    /// ACES AP0, of ACES2065-1, with the ACES white.
    AcesAp0,
    /// ACES AP1, of ACEScg and ACEScct, with the ACES white.
    AcesAp1,
    /// Adobe RGB (1998).
    AdobeRgb,
    /// ARRI Wide Gamut 3, of ALEXA cameras with LogC3.
    ArriWideGamut3,
    /// ARRI Wide Gamut 4, of ALEXA 35 cameras with LogC4.
    ArriWideGamut4,
    /// Blackmagic Wide Gamut (Generation 5), with a D65 white.
    BlackmagicWideGamut,
    /// Canon Cinema Gamut.
    CanonCinemaGamut,
    /// DaVinci Wide Gamut.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
    /// DCDM: the axes of CIE XYZ. Use White Point Adaptation changes the
    /// white to the DCI white: x 0.314, y 0.351.
    Dcdm,
    /// DJI D-Gamut.
    DjiDGamut,
    /// Fujifilm F-Gamut C.
    FujifilmFGamutC,
    /// Panasonic V-Gamut.
    PanasonicVGamut,
    /// P3 with a D60 white: x 0.32169, y 0.3378.
    P3D60,
    /// P3 with a D65 white.
    P3D65,
    /// P3 with the DCI white: x 0.314, y 0.351.
    P3Dci,
    /// ITU-R BT.709, as HD video is.
    Rec709,
    /// ITU-R BT.2020. Fujifilm F-Gamut and Nikon N-Gamut are the same.
    Rec2020,
    /// ITU-R BT.2100: the primaries of BT.2020.
    Rec2100,
    /// REDWideGamutRGB.
    RedWideGamutRgb,
    /// SMPTE-C, of SMPTE RP 145.
    SmpteC,
    /// Sony S-Gamut: the primaries of S-Gamut3.
    SonySGamut,
    /// Sony S-Gamut3.
    SonySGamut3,
    /// Sony S-Gamut3.Cine.
    SonySGamut3Cine,
    /// sRGB: the primaries of BT.709.
    Srgb,
    /// CIE XYZ, with the white E.
    XyzCie,
}

impl TransformSpace {
    pub const ALL: [TransformSpace; 26] = [
        Self::UseTimeline,
        Self::AcesAp0,
        Self::AcesAp1,
        Self::AdobeRgb,
        Self::ArriWideGamut3,
        Self::ArriWideGamut4,
        Self::BlackmagicWideGamut,
        Self::CanonCinemaGamut,
        Self::DaVinciWideGamut,
        Self::Dcdm,
        Self::DjiDGamut,
        Self::FujifilmFGamutC,
        Self::PanasonicVGamut,
        Self::P3D60,
        Self::P3D65,
        Self::P3Dci,
        Self::Rec709,
        Self::Rec2020,
        Self::Rec2100,
        Self::RedWideGamutRgb,
        Self::SmpteC,
        Self::SonySGamut,
        Self::SonySGamut3,
        Self::SonySGamut3Cine,
        Self::Srgb,
        Self::XyzCie,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::UseTimeline => "Use Timeline",
            Self::AcesAp0 => "ACES (AP0)",
            Self::AcesAp1 => "ACES (AP1)",
            Self::AdobeRgb => "Adobe RGB",
            Self::ArriWideGamut3 => "ARRI Wide Gamut 3",
            Self::ArriWideGamut4 => "ARRI Wide Gamut 4",
            Self::BlackmagicWideGamut => "Blackmagic Design Wide Gamut Gen 4 / 5",
            Self::CanonCinemaGamut => "Canon Cinema Gamut",
            Self::DaVinciWideGamut => "DaVinci Wide Gamut",
            Self::Dcdm => "DCDM",
            Self::DjiDGamut => "DJI D-Gamut",
            Self::FujifilmFGamutC => "Fujifilm F-Gamut C",
            Self::PanasonicVGamut => "Panasonic V-Gamut",
            Self::P3D60 => "P3-D60",
            Self::P3D65 => "P3-D65",
            Self::P3Dci => "P3-DCI",
            Self::Rec709 => "Rec.709",
            Self::Rec2020 => "Rec.2020",
            Self::Rec2100 => "Rec.2100",
            Self::RedWideGamutRgb => "REDWideGamutRGB",
            Self::SmpteC => "SMPTE-C",
            Self::SonySGamut => "Sony S-Gamut",
            Self::SonySGamut3 => "Sony S-Gamut3",
            Self::SonySGamut3Cine => "Sony S-Gamut3.Cine",
            Self::Srgb => "sRGB",
            Self::XyzCie => "XYZ (CIE)",
        }
    }
}

/// The curve of a color space transform, from linear light to code values,
/// in the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformGamma {
    /// The curve of the timeline: `gamma24` in an SDR timeline,
    /// `rec2100_st2084` in a PQ timeline, `rec2100_hlg` in an HLG
    /// timeline and `davinci_intermediate` in a DaVinci Wide Gamut timeline.
    #[default]
    UseTimeline,
    /// ACEScct, of Academy S-2016-001.
    Acescct,
    /// A pure power of 256 / 563, as Adobe RGB (1998) is. It mirrors
    /// below 0.
    AdobeRgb,
    /// Apple Log.
    AppleLog,
    /// The hybrid log-gamma of ARIB STD-B67, as `rec2100_hlg`.
    AribStdB67Hlg,
    /// ARRI LogC3, at EI 800.
    ArriLogC3,
    /// ARRI LogC4.
    ArriLogC4,
    /// Blackmagic Film Generation 5.
    BlackmagicFilmGen5,
    /// Canon Log.
    CanonLog,
    /// Canon Log 2.
    CanonLog2,
    /// Canon Log 3.
    CanonLog3,
    /// Kodak Cineon film log (95 / 685 / 300). Clamps below -0.005651 to 0.
    CineonFilmLog,
    /// DaVinci Intermediate.
    #[serde(rename = "davinci_intermediate")]
    DaVinciIntermediate,
    /// DCI: a power of 2.6 of the light × 48 / 52.37, as DCDM X'Y'Z'.
    Dci,
    /// DJI D-Log.
    DjiDLog,
    /// Fujifilm F-Log.
    FujifilmFLog,
    /// Fujifilm F-Log2.
    FujifilmFLog2,
    /// A pure power of 1 / 2.2. It mirrors below 0.
    Gamma22,
    /// A pure power of 1 / 2.4, as the BT.1886 display is. It mirrors below
    /// 0.
    Gamma24,
    /// A pure power of 1 / 2.5. It mirrors below 0.
    Gamma25,
    /// A pure power of 1 / 2.6. It mirrors below 0.
    Gamma26,
    /// Leica L-Log.
    LeicaLLog,
    /// Linear light: no curve.
    Linear,
    /// Nikon N-Log.
    NikonNLog,
    /// Panasonic V-Log.
    PanasonicVLog,
    /// The camera curve of ITU-R BT.709. Below its cut it is a line, also
    /// below 0.
    Rec709,
    /// A pure power of 1 / 1.961. It mirrors below 0.
    Rec709A,
    /// The hybrid log-gamma of ITU-R BT.2100, for a 1000-nit display. 1.0 in
    /// linear light is 203 nits. The system gamma of 1.2 works on the BT.2020
    /// luminance, not on each value.
    Rec2100Hlg,
    /// As `rec2100_hlg`.
    Rec2100HlgScene,
    /// The PQ curve of SMPTE ST 2084. 1.0 in linear light is 203 nits. The
    /// code values stop at 0 and 1.
    Rec2100St2084,
    /// As `rec2100_st2084`.
    Rec2100St2084Scene,
    /// RED Log3G10.
    RedLog3G10,
    /// REDlogFilm: Kodak Cineon film log (95 / 685 / 300).
    RedLogFilm,
    /// Sony S-Log.
    SonySLog,
    /// Sony S-Log2.
    SonySLog2,
    /// Sony S-Log3.
    SonySLog3,
    /// The sRGB curve of IEC 61966-2-1. Below its cut it is a line, also below
    /// 0.
    Srgb,
    /// Photographic stops centered on 18% gray at 0.5 and 100 at 1.0.
    #[serde(rename = "stops_18_gray")]
    Stops18Gray,
    /// As `rec2100_st2084`.
    St2084,
    /// As `st2084`, but the encode stops the light at 300 nits.
    St2084Nit300,
    /// As `st2084`, but the encode stops the light at 500 nits.
    St2084Nit500,
    /// As `st2084`, but the encode stops the light at 800 nits.
    St2084Nit800,
    /// As `st2084`, but the encode stops the light at 1000 nits.
    St2084Nit1000,
    /// As `st2084`, but the encode stops the light at 2000 nits.
    St2084Nit2000,
    /// As `st2084`, but the encode stops the light at 3000 nits.
    St2084Nit3000,
    /// As `st2084`, but the encode stops the light at 4000 nits.
    St2084Nit4000,
}

impl TransformGamma {
    pub const ALL: [TransformGamma; 46] = [
        Self::UseTimeline,
        Self::Acescct,
        Self::AdobeRgb,
        Self::AppleLog,
        Self::AribStdB67Hlg,
        Self::ArriLogC3,
        Self::ArriLogC4,
        Self::BlackmagicFilmGen5,
        Self::CanonLog,
        Self::CanonLog2,
        Self::CanonLog3,
        Self::CineonFilmLog,
        Self::DaVinciIntermediate,
        Self::Dci,
        Self::DjiDLog,
        Self::FujifilmFLog,
        Self::FujifilmFLog2,
        Self::Gamma22,
        Self::Gamma24,
        Self::Gamma25,
        Self::Gamma26,
        Self::LeicaLLog,
        Self::Linear,
        Self::NikonNLog,
        Self::PanasonicVLog,
        Self::Rec709,
        Self::Rec709A,
        Self::Rec2100Hlg,
        Self::Rec2100HlgScene,
        Self::Rec2100St2084,
        Self::Rec2100St2084Scene,
        Self::RedLog3G10,
        Self::RedLogFilm,
        Self::SonySLog,
        Self::SonySLog2,
        Self::SonySLog3,
        Self::Srgb,
        Self::Stops18Gray,
        Self::St2084,
        Self::St2084Nit300,
        Self::St2084Nit500,
        Self::St2084Nit800,
        Self::St2084Nit1000,
        Self::St2084Nit2000,
        Self::St2084Nit3000,
        Self::St2084Nit4000,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::UseTimeline => "Use Timeline",
            Self::Acescct => "ACEScct",
            Self::AdobeRgb => "Adobe RGB",
            Self::AppleLog => "Apple Log",
            Self::AribStdB67Hlg => "ARIB STD-B67 HLG",
            Self::ArriLogC3 => "ARRI LogC3",
            Self::ArriLogC4 => "ARRI LogC4",
            Self::BlackmagicFilmGen5 => "Blackmagic Design Film Gen 5",
            Self::CanonLog => "Canon Log",
            Self::CanonLog2 => "Canon Log 2",
            Self::CanonLog3 => "Canon Log 3",
            Self::CineonFilmLog => "Cineon Film Log",
            Self::DaVinciIntermediate => "DaVinci Intermediate",
            Self::Dci => "DCI",
            Self::DjiDLog => "DJI D-Log",
            Self::FujifilmFLog => "Fujifilm F-Log",
            Self::FujifilmFLog2 => "Fujifilm F-Log2",
            Self::Gamma22 => "Gamma 2.2",
            Self::Gamma24 => "Gamma 2.4",
            Self::Gamma25 => "Gamma 2.5",
            Self::Gamma26 => "Gamma 2.6",
            Self::LeicaLLog => "Leica L-Log",
            Self::Linear => "Linear",
            Self::NikonNLog => "Nikon N-Log",
            Self::PanasonicVLog => "Panasonic V-Log",
            Self::Rec709 => "Rec.709",
            Self::Rec709A => "Rec.709-A",
            Self::Rec2100Hlg => "Rec.2100 HLG",
            Self::Rec2100HlgScene => "Rec.2100 HLG (Scene)",
            Self::Rec2100St2084 => "Rec.2100 ST2084",
            Self::Rec2100St2084Scene => "Rec.2100 ST2084 (Scene)",
            Self::RedLog3G10 => "RED Log3G10",
            Self::RedLogFilm => "REDlogFilm",
            Self::SonySLog => "Sony S-Log",
            Self::SonySLog2 => "Sony S-Log2",
            Self::SonySLog3 => "Sony S-Log3",
            Self::Srgb => "sRGB",
            Self::Stops18Gray => "Stops (18% Gray)",
            Self::St2084 => "ST2084",
            Self::St2084Nit300 => "ST2084 300 nit",
            Self::St2084Nit500 => "ST2084 500 nit",
            Self::St2084Nit800 => "ST2084 800 nit",
            Self::St2084Nit1000 => "ST2084 1000 nit",
            Self::St2084Nit2000 => "ST2084 2000 nit",
            Self::St2084Nit3000 => "ST2084 3000 nit",
            Self::St2084Nit4000 => "ST2084 4000 nit",
        }
    }
}

/// Which values of a vignette work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VignetteMode {
    /// Only its size, softness, anamorphism and color.
    #[default]
    Basic,
    /// All of them.
    Advanced,
}

impl VignetteMode {
    pub const ALL: [VignetteMode; 2] = [VignetteMode::Basic, VignetteMode::Advanced];
}

/// The shape of a vignette.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VignetteShape {
    /// An oval.
    #[default]
    Oval,
    /// A triangle with a flat top and its point down.
    Triangle,
    /// A square on its corner.
    Diamond,
    /// A rectangle.
    Rectangle,
    /// A hexagon, flat at the top and the bottom.
    Hexagon,
    /// An octagon.
    Octagon,
}

impl VignetteShape {
    pub const ALL: [VignetteShape; 6] = [
        VignetteShape::Oval,
        VignetteShape::Triangle,
        VignetteShape::Diamond,
        VignetteShape::Rectangle,
        VignetteShape::Hexagon,
        VignetteShape::Octagon,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32
    }
}

/// The shape of a mosaic's cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CellShape {
    /// Rows and columns of rectangles. An edge of a cell is on the point the
    /// cells line up on.
    #[default]
    Square,
    /// Hexagons, flat at the top and the bottom. One has its middle on the
    /// point the cells line up on.
    Hexagon,
    /// Triangles in rows, pointing up and down in turn.
    Triangle,
}

impl CellShape {
    pub const ALL: [CellShape; 3] = [CellShape::Square, CellShape::Hexagon, CellShape::Triangle];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32
    }
}

/// What a blur takes from beyond the frame's edges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Border {
    /// Nothing: black and clear.
    Black,
    /// The pixels of the edge, repeated.
    Replicate,
    /// The picture, mirrored about the pixels of the edge.
    #[default]
    Reflect,
    /// The picture from the other side.
    WrapAround,
}

impl Border {
    pub const ALL: [Border; 4] = [
        Border::Black,
        Border::Replicate,
        Border::Reflect,
        Border::WrapAround,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|b| *b == self).unwrap_or(2) as u32
    }
}

/// A glow: the bright parts of the picture, blurred and put over it. The
/// blur's sigma is 0.146667 × `spread` × √(the picture's width × its height,
/// on the frame). It works on the code values, after the transform and the
/// crop, in the frame's pixels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glow {
    /// What the effect gives. Usual: `glowing_image`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<GlowOutput>,
    /// How the picture's alpha acts. Usual: `masks_sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_alpha: Option<GlowAlpha>,
    /// The code value where a channel starts to shine, from 0 to 1. Usual:
    /// 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// With `input_alpha` `is_source`, the alpha where the picture starts to
    /// shine, from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_threshold: Option<f64>,
    /// How wide the glow is, from 0 to 10. The Inspector goes to 3. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// Multiplies the spread across by 1 + this and down by 1 − this, from
    /// -1 to 1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hv_ratio: Option<f64>,
    /// The spread on red, green and blue, each a multiple from 0 to 2. Usual:
    /// `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_spread: Option<[f64; 3]>,
    /// How bright the glow is, from 0 to 10. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f64>,
    /// The gamma of the glow, from 0.1 to 10. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f64>,
    /// The colorfulness of the glow, from 0 to 10. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Multiplies the glow's red, green and blue, each from 0 to 1000000.
    /// Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_filter: Option<[f64; 3]>,
    /// Adds a second glow with its own gain, spread and color. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secondary: bool,
    /// How bright the second glow is, from 0 to 10. Usual: 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_gain: Option<f64>,
    /// How wide the second glow is, from 0 to 3. Its sigma is 3 times that of
    /// a `spread` of the same value, and `spread` does not change it. Usual:
    /// 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_spread: Option<f64>,
    /// Multiplies the second glow's red, green and blue, each from 0 to
    /// 1000000. Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_color: Option<[f64; 3]>,
    /// Breaks up the glow with soft noise. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atmosphere: bool,
    /// How much the noise changes the glow, from -5 to 5. Usual: 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_strength: Option<f64>,
    /// How much fine noise there is, from 0 to 1. Usual: 0.55.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_detail: Option<f64>,
    /// The size of the noise, from 0.01 to 100. Usual: 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_scale: Option<f64>,
    /// Multiplies the noise's size across by 1 + this and down by 1 − this,
    /// from -0.99 to 0.99. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_ratio: Option<f64>,
    /// Another pattern of the noise, from 0 to 1000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_evolution: Option<f64>,
    /// How fast the noise changes from frame to frame, from 0 to 10. Usual:
    /// 0.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_seethe: Option<f64>,
    /// It does not change the picture. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atmosphere_tracked: bool,
    /// What the blur takes from beyond the frame. Usual: `reflect_in_camera`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<GlowFraming>,
    /// How the glow goes over the picture. Usual: `add`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_type: Option<BlendMode>,
    /// How much of the composite shows, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Works on the picture's negative, and gives the negative of the result.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Takes the glow away where the picture shines, from 0 to 5. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<f64>,
}

/// What a glow gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowOutput {
    /// The parts of the picture that shine, not blurred.
    ShinyRegions,
    /// The glow alone.
    GlowAlone,
    /// The glow over the picture.
    #[default]
    GlowingImage,
}

impl GlowOutput {
    pub const ALL: [GlowOutput; 3] = [
        GlowOutput::ShinyRegions,
        GlowOutput::GlowAlone,
        GlowOutput::GlowingImage,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|o| *o == self).unwrap_or(2) as u32
    }
}

/// How a glow uses the picture's alpha.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowAlpha {
    /// The alpha multiplies what shines, and the result is opaque.
    #[default]
    MasksSources,
    /// The same picture as `masks_sources`.
    Usual,
    /// The alpha itself shines, in gray, and the result is opaque.
    IsSource,
}

impl GlowAlpha {
    pub const ALL: [GlowAlpha; 3] = [
        GlowAlpha::MasksSources,
        GlowAlpha::Usual,
        GlowAlpha::IsSource,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0) as u32
    }
}

/// What a glow's blur takes from beyond the frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowFraming {
    /// Nothing. The glow also fades in the last pixels of the frame.
    OnlyAsSeen,
    /// The picture, mirrored just outside the frame.
    #[default]
    ReflectInCamera,
}

impl GlowFraming {
    pub const ALL: [GlowFraming; 2] = [GlowFraming::OnlyAsSeen, GlowFraming::ReflectInCamera];
}

/// Film grain: noise with the spectrum of a film stock, mixed with the
/// picture. It stays in the frame's pixels, so the transform does not move it.
/// It works on the code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilmGrain {
    /// The film stock that the grain values come from, or `custom` after a
    /// change of one of them. Left out: `16mm_s1`, the stock of a new Film
    /// Grain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<GrainPreset>,
    /// How the grain goes over the picture. Usual: `overlay`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_composite: Option<GrainComposite>,
    /// How much grain shows, from 0 to 1. It scales the grain and mixes the
    /// composite, so the grain goes with its square. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Shows the grain alone, with the picture's alpha. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grain_only: bool,
    /// The grain of the clip's first frame on each frame. With keyframes,
    /// a frozen frame has the grain of the latest Freeze keyframe at or
    /// before it. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub freeze: bool,
    /// The pattern of the grain, from 0 to 1: a higher value has a narrower
    /// band of sizes. Usual: 0.704.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<f64>,
    /// How large the grain is, from 0 to 1. Usual: 0.66.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<f64>,
    /// The width of the grain over its height, from 0.2 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_aspect: Option<f64>,
    /// How strong the grain is, from 0 to 1. Usual: 0.14875.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_strength: Option<f64>,
    /// The code value of the grain with `grain_only`, from 0 to 1. The grain
    /// on a picture changes only where it reaches 0 or 1. Usual: 0.482.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// Moves the grain to the dark side, under 0.5, or to the bright side,
    /// from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<f64>,
    /// How soft the grain is, from 0 to 1. Its sigma is 5 × this^1.5 × the
    /// frame's height / 1080 pixels. Usual: 0.2984.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// How much the grain differs on red, green and blue, from 0 (gray) to 1.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Blurs the picture under the grain, from 0 to 2. Its sigma is 4.32 ×
    /// this² × √(width × height / (1920 × 1080)) pixels of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_loss: Option<f64>,
    /// Multiplies the grain on red, green and blue, each from -10 to 10.
    /// Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_gains: Option<[f64; 3]>,
    /// How much grain the dark parts of the picture take, from 0 to 1. Usual:
    /// 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<f64>,
    /// How much grain the middle tones of the picture take, from 0 to 1.
    /// Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtones: Option<f64>,
    /// How much grain the bright parts of the picture take, from 0 to 1.
    /// Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlights: Option<f64>,
    /// On, another pattern with the same look. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animate: bool,
}

/// How a Film Grain goes over the picture. Each value but `custom` is the
/// composite mode of its name, with the grain as `a` and the picture as `b`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrainComposite {
    #[default]
    Overlay,
    Multiply,
    Darken,
    Lighten,
    Screen,
    Subtract,
    Hardlight,
    Softlight,
    LinearLight,
    VividLight,
    PinLight,
    /// As `linear_light`.
    Custom,
}

impl GrainComposite {
    pub const ALL: [GrainComposite; 12] = [
        Self::Overlay,
        Self::Multiply,
        Self::Darken,
        Self::Lighten,
        Self::Screen,
        Self::Subtract,
        Self::Hardlight,
        Self::Softlight,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::Custom,
    ];

    pub fn mode(self) -> BlendMode {
        match self {
            Self::Overlay => BlendMode::Overlay,
            Self::Multiply => BlendMode::Multiply,
            Self::Darken => BlendMode::Darken,
            Self::Lighten => BlendMode::Lighten,
            Self::Screen => BlendMode::Screen,
            Self::Subtract => BlendMode::Subtract,
            Self::Hardlight => BlendMode::Hardlight,
            Self::Softlight => BlendMode::Softlight,
            Self::LinearLight | Self::Custom => BlendMode::LinearLight,
            Self::VividLight => BlendMode::VividLight,
            Self::PinLight => BlendMode::PinLight,
        }
    }
}

/// A film stock of a Film Grain: a set of its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum GrainPreset {
    #[serde(rename = "8mm_s1")]
    S1At8,
    #[serde(rename = "8mm_50d")]
    D50At8,
    #[serde(rename = "8mm_100d")]
    D100At8,
    #[serde(rename = "8mm_250d")]
    D250At8,
    #[serde(rename = "8mm_200t")]
    T200At8,
    #[serde(rename = "8mm_500t")]
    T500At8,
    #[serde(rename = "16mm_s1")]
    S1At16,
    #[serde(rename = "16mm_50d")]
    D50At16,
    #[serde(rename = "16mm_250d")]
    D250At16,
    #[serde(rename = "16mm_500t")]
    T500At16,
    #[serde(rename = "16mm_archival")]
    ArchivalAt16,
    #[serde(rename = "16mm_archival_print")]
    ArchivalPrintAt16,
    #[serde(rename = "16mm_reversal")]
    ReversalAt16,
    #[serde(rename = "35mm_s1")]
    S1At35,
    #[serde(rename = "35mm_200t")]
    T200At35,
    #[serde(rename = "35mm_400t")]
    T400At35,
    #[serde(rename = "35mm_reversal_bw")]
    ReversalBwAt35,
    /// Values of no film stock.
    #[serde(rename = "custom")]
    Custom,
}

impl GrainPreset {
    pub const ALL: [GrainPreset; 18] = [
        Self::S1At8,
        Self::D50At8,
        Self::D100At8,
        Self::D250At8,
        Self::T200At8,
        Self::T500At8,
        Self::S1At16,
        Self::D50At16,
        Self::D250At16,
        Self::T500At16,
        Self::ArchivalAt16,
        Self::ArchivalPrintAt16,
        Self::ReversalAt16,
        Self::S1At35,
        Self::T200At35,
        Self::T400At35,
        Self::ReversalBwAt35,
        Self::Custom,
    ];

    fn values(self) -> Option<[f64; 6]> {
        let usual = [
            FilmGrain::TEXTURE,
            FilmGrain::SIZE,
            FilmGrain::STRENGTH,
            FilmGrain::OFFSET,
            FilmGrain::SYMMETRY,
            FilmGrain::SOFTNESS,
        ];
        match self {
            Self::S1At8 => Some([
                0.613_684_237_003_326_4,
                0.682_000_041_007_995_6,
                0.307_500_004_768_371_6,
                0.483_999_997_377_395_63,
                0.5,
                0.659_025_967_121_124_3,
            ]),
            Self::D50At8 => Some([
                0.682_297_348_976_135_3,
                0.693_000_018_596_649_2,
                0.170_000_001_788_139_34,
                0.515_999_972_820_282,
                0.5,
                0.215_443_462_133_407_6,
            ]),
            Self::D100At8 => Some([
                0.794_900_536_537_170_4,
                0.215_599_954_128_265_38,
                1.0,
                0.545_000_016_689_300_5,
                0.5,
                0.321_154_654_026_031_5,
            ]),
            Self::D250At8 => Some([
                0.727_819_561_958_313,
                0.807_399_988_174_438_5,
                0.272_499_978_542_327_9,
                0.5,
                0.5,
                0.265_754_342_079_162_6,
            ]),
            Self::T200At8 => Some([
                0.771_309_494_972_229,
                0.638_000_011_444_091_8,
                0.317_499_995_231_628_4,
                0.5,
                0.5,
                0.269_619_941_711_425_8,
            ]),
            Self::T500At8 => Some([
                0.761_538_505_554_199_2,
                0.728_200_018_405_914_3,
                1.0,
                0.398_000_001_907_348_63,
                0.800_000_011_920_929,
                0.341_995_179_653_167_7,
            ]),
            Self::S1At16 => Some(usual),
            Self::D50At16 => Some([
                0.703_740_179_538_726_8,
                0.261_799_991_130_828_86,
                0.170_000_001_788_139_34,
                0.5,
                0.5,
                0.218_306_541_442_871_1,
            ]),
            Self::D250At16 => Some([
                0.726_035_058_498_382_6,
                0.409_200_012_683_868_4,
                0.216_249_987_483_024_6,
                0.476_999_998_092_651_37,
                0.512_000_024_318_695_1,
                0.166_599_079_966_545_1,
            ]),
            Self::T500At16 => Some([
                0.704_328_417_778_015_1,
                0.362_999_975_681_304_93,
                0.237_499_997_019_767_76,
                0.495_999_991_893_768_3,
                0.5,
                0.202_314_764_261_245_73,
            ]),
            Self::ArchivalAt16 => Some([
                0.646_250_009_536_743_2,
                0.307_999_968_528_747_56,
                0.166_250_005_364_418_03,
                0.504_999_995_231_628_4,
                0.5,
                0.202_314_764_261_245_73,
            ]),
            Self::ArchivalPrintAt16 => Some([
                0.682_380_318_641_662_6,
                0.272_800_028_324_127_2,
                0.341_250_002_384_185_8,
                0.492_000_013_589_859,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::ReversalAt16 => Some([
                0.726_079_106_330_871_6,
                0.488_400_042_057_037_35,
                0.397_499_978_542_327_9,
                0.414_000_004_529_953,
                0.942_999_958_992_004_4,
                0.218_306_541_442_871_1,
            ]),
            Self::S1At35 => Some([
                0.783_991_873_264_312_7,
                0.262_019_991_874_694_8,
                0.158_749_997_615_814_2,
                0.485_000_014_305_114_75,
                0.5,
                0.219_731_062_650_680_54,
            ]),
            Self::T200At35 => Some([
                0.726_426_959_037_780_8,
                0.136_400_043_964_386,
                0.173_749_998_211_860_66,
                0.501_999_974_250_793_5,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::T400At35 => Some([
                0.750_200_033_187_866_2,
                0.0,
                0.283_749_997_615_814_2,
                0.5,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::ReversalBwAt35 => Some([
                0.501_734_733_581_543,
                0.021_999_955_177_307_13,
                0.263_749_986_886_978_15,
                0.514_999_985_694_885_3,
                0.5,
                0.218_306_541_442_871_1,
            ]),
            Self::Custom => None,
        }
    }
}

impl EffectType {
    pub const ALL: [EffectType; 7] = [
        EffectType::GaussianBlur,
        EffectType::MosaicBlur,
        EffectType::Glow,
        EffectType::FilmGrain,
        EffectType::Vignette,
        EffectType::Sharpen,
        EffectType::ColorSpaceTransform,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::GaussianBlur => "Gaussian Blur",
            Self::MosaicBlur => "Mosaic Blur",
            Self::Glow => "Glow",
            Self::FilmGrain => "Film Grain",
            Self::Vignette => "Vignette",
            Self::Sharpen => "Sharpen",
            Self::ColorSpaceTransform => "Color Space Transform",
        }
    }

    pub fn made(self) -> Effect {
        let kind = match self {
            Self::GaussianBlur => EffectKind::GaussianBlur(GaussianBlur::default()),
            Self::MosaicBlur => EffectKind::MosaicBlur(MosaicBlur::default()),
            Self::Glow => EffectKind::Glow(Box::default()),
            Self::FilmGrain => EffectKind::FilmGrain(Box::default()),
            Self::Vignette => EffectKind::Vignette(Vignette::default()),
            Self::Sharpen => EffectKind::Sharpen(Sharpen::default()),
            Self::ColorSpaceTransform => {
                EffectKind::ColorSpaceTransform(ColorSpaceTransform::default())
            }
        };
        Effect {
            on: true,
            kind,
            blend: None,
            use_alpha: true,
            render_cache: false,
            mask: None,
            keys: Vec::new(),
        }
    }
}

impl Effect {
    pub fn kind(&self) -> EffectType {
        EffectType::of(&self.kind)
    }

    pub fn moves_by_itself(&self) -> bool {
        match &self.kind {
            EffectKind::Glow(g) => g.atmosphere,
            EffectKind::FilmGrain(g) => {
                !g.freeze || self.keys.iter().any(|k| k.value == EffectValue::Freeze)
            }
            _ => false,
        }
    }

    pub fn mixed(&self) -> f64 {
        self.blend.unwrap_or(1.0)
    }
}

impl GaussianBlur {
    pub const STRENGTH: f64 = 0.4;
    pub const STRENGTHS: (f64, f64) = (0.0, 1.0);
    pub const CHANNELS: (f64, f64) = (0.0, 2.0);
    pub const SPREAD: f64 = 0.075;
    pub const SAME: [f64; 4] = [1.0; 4];

    pub fn across(&self) -> f64 {
        self.strength.unwrap_or(Self::STRENGTH)
    }

    pub fn down(&self) -> f64 {
        if self.split {
            self.vertical_strength.unwrap_or(Self::STRENGTH)
        } else {
            self.across()
        }
    }

    pub fn across_channels(&self) -> [f64; 4] {
        self.horizontal_channels.unwrap_or(Self::SAME)
    }

    pub fn down_channels(&self) -> [f64; 4] {
        self.vertical_channels.unwrap_or(Self::SAME)
    }

    pub fn edge(&self) -> Border {
        self.border.unwrap_or_default()
    }

    pub fn spreads(&self, [w, h]: [f64; 2]) -> ([f64; 4], [f64; 4]) {
        let side = (w * h).sqrt();
        let of = |s: f64, k: [f64; 4]| k.map(|k| Self::SPREAD * s * s * side * k);
        (
            of(self.across(), self.across_channels()),
            of(self.down(), self.down_channels()),
        )
    }
}

impl MosaicBlur {
    pub const CELL: f64 = 2.0;
    pub const FREQUENCY: f64 = 100.0;
    pub const FREQUENCIES: (f64, f64) = (0.1, 4000.0);
    pub const ALIASING: f64 = 1.0;
    pub const ALIASINGS: (f64, f64) = (0.0, 2.0);
    pub const STRETCH: f64 = 1.0;
    pub const STRETCHES: (f64, f64) = (0.001, 1000.0);
    pub const OFFSETS: (f64, f64) = (-1.0, 1.0);
    pub const SMOOTHS: (f64, f64) = (0.0, 1.0);
    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const PLACES: (f64, f64) = (-1e6, 1e6);

    pub fn frequency(&self) -> f64 {
        self.pixel_frequency.unwrap_or(Self::FREQUENCY)
    }

    pub fn blurs_alpha(&self) -> bool {
        self.blur_alpha.unwrap_or(true)
    }

    pub fn smooth(&self) -> f64 {
        self.smooth_strength.unwrap_or(0.0)
    }

    pub fn shape(&self) -> CellShape {
        self.cell_shape.unwrap_or_default()
    }

    pub fn box_size(&self) -> f64 {
        self.aliasing.unwrap_or(Self::ALIASING)
    }

    pub fn offsets(&self) -> [f64; 2] {
        [self.x_offset.unwrap_or(0.0), self.y_offset.unwrap_or(0.0)]
    }

    pub fn stretch(&self) -> f64 {
        self.aspect.unwrap_or(Self::STRETCH)
    }

    pub fn place(&self) -> [f64; 2] {
        self.position.unwrap_or(Self::MIDDLE)
    }

    pub fn edge(&self) -> Border {
        self.border.unwrap_or_default()
    }
}

impl Glow {
    pub const SIGMA: f64 = 0.146_666_666_666_666_66;
    pub const SECOND: f64 = 3.0;
    pub const THRESHOLD: f64 = 0.75;
    pub const ALPHA_THRESHOLD: f64 = 0.5;
    pub const UNIT: (f64, f64) = (0.0, 1.0);
    pub const SPREAD: f64 = 0.5;
    pub const SPREADS: (f64, f64) = (0.0, 3.0);
    pub const MOST_SPREADS: (f64, f64) = (0.0, 10.0);
    pub const RATIOS: (f64, f64) = (-1.0, 1.0);
    pub const WHITE: [f64; 3] = [1.0; 3];
    pub const RELATIVES: (f64, f64) = (0.0, 2.0);
    pub const GAIN: f64 = 0.5;
    pub const GAINS: (f64, f64) = (0.0, 10.0);
    pub const GAMMAS: (f64, f64) = (0.1, 10.0);
    pub const SATURATIONS: (f64, f64) = (0.0, 10.0);
    pub const COLORS: (f64, f64) = (0.0, 1e6);
    pub const SECONDARY_GAIN: f64 = 0.75;
    pub const SECONDARY_SPREAD: f64 = 0.25;
    pub const STRENGTH: f64 = 0.25;
    pub const STRENGTHS: (f64, f64) = (-5.0, 5.0);
    pub const DETAIL: f64 = 0.55;
    pub const SCALE: f64 = 0.6;
    pub const SCALES: (f64, f64) = (0.01, 100.0);
    pub const NOISE_RATIOS: (f64, f64) = (-0.99, 0.99);
    pub const EVOLUTIONS: (f64, f64) = (0.0, 1000.0);
    pub const SEETHE: f64 = 0.3;
    pub const SEETHES: (f64, f64) = (0.0, 10.0);
    pub const RECOVERIES: (f64, f64) = (0.0, 5.0);

    pub fn shows(&self) -> GlowOutput {
        self.output.unwrap_or_default()
    }

    pub fn alpha(&self) -> GlowAlpha {
        self.input_alpha.unwrap_or_default()
    }

    pub fn shine(&self) -> f64 {
        self.threshold.unwrap_or(Self::THRESHOLD)
    }

    pub fn alpha_shine(&self) -> f64 {
        self.alpha_threshold.unwrap_or(Self::ALPHA_THRESHOLD)
    }

    pub fn wide(&self) -> f64 {
        self.spread.unwrap_or(Self::SPREAD)
    }

    pub fn ratio(&self) -> f64 {
        self.hv_ratio.unwrap_or(0.0)
    }

    pub fn relative(&self) -> [f64; 3] {
        self.relative_spread.unwrap_or(Self::WHITE)
    }

    pub fn bright(&self) -> f64 {
        self.gain.unwrap_or(Self::GAIN)
    }

    pub fn curve(&self) -> f64 {
        self.gamma.unwrap_or(1.0)
    }

    pub fn colorful(&self) -> f64 {
        self.saturation.unwrap_or(1.0)
    }

    pub fn filter(&self) -> [f64; 3] {
        self.color_filter.unwrap_or(Self::WHITE)
    }

    pub fn second_bright(&self) -> f64 {
        self.secondary_gain.unwrap_or(Self::SECONDARY_GAIN)
    }

    pub fn second_wide(&self) -> f64 {
        self.secondary_spread.unwrap_or(Self::SECONDARY_SPREAD)
    }

    pub fn second_color(&self) -> [f64; 3] {
        self.secondary_color.unwrap_or(Self::WHITE)
    }

    pub fn noise_strength(&self) -> f64 {
        self.atmosphere_strength.unwrap_or(Self::STRENGTH)
    }

    pub fn noise_detail(&self) -> f64 {
        self.atmosphere_detail.unwrap_or(Self::DETAIL)
    }

    pub fn noise_scale(&self) -> f64 {
        self.atmosphere_scale.unwrap_or(Self::SCALE)
    }

    pub fn noise_ratio(&self) -> f64 {
        self.atmosphere_ratio.unwrap_or(0.0)
    }

    pub fn noise_evolution(&self) -> f64 {
        self.atmosphere_evolution.unwrap_or(0.0)
    }

    pub fn noise_seethe(&self) -> f64 {
        self.atmosphere_seethe.unwrap_or(Self::SEETHE)
    }

    pub fn frames(&self) -> GlowFraming {
        self.framing.unwrap_or_default()
    }

    pub fn over(&self) -> BlendMode {
        self.composite_type.unwrap_or(BlendMode::Add)
    }

    pub fn shown(&self) -> f64 {
        self.opacity.unwrap_or(1.0)
    }

    pub fn recovers(&self) -> f64 {
        self.recovery.unwrap_or(0.0)
    }
}

impl FilmGrain {
    pub const UNIT: (f64, f64) = (0.0, 1.0);
    pub const OPACITY: f64 = 0.5;
    pub const TEXTURE: f64 = 0.704;
    pub const SIZE: f64 = 0.66;
    pub const ASPECTS: (f64, f64) = (0.2, 5.0);
    pub const STRENGTH: f64 = 0.14875;
    pub const OFFSET: f64 = 0.482;
    pub const SYMMETRY: f64 = 0.5;
    pub const SOFTNESS: f64 = 0.298_395_127_058_029_2;
    pub const DETAILS: (f64, f64) = (0.0, 2.0);
    pub const WHITE: [f64; 3] = [1.0; 3];
    pub const GAINS: (f64, f64) = (-10.0, 10.0);
    pub const TONE: f64 = 0.5;

    pub fn over(&self) -> GrainComposite {
        self.grain_composite.unwrap_or_default()
    }

    pub fn shown(&self) -> f64 {
        self.opacity.unwrap_or(Self::OPACITY)
    }

    pub fn rough(&self) -> f64 {
        self.texture.unwrap_or(Self::TEXTURE)
    }

    pub fn large(&self) -> f64 {
        self.grain_size.unwrap_or(Self::SIZE)
    }

    pub fn stretch(&self) -> f64 {
        self.grain_aspect.unwrap_or(1.0)
    }

    pub fn strong(&self) -> f64 {
        self.grain_strength.unwrap_or(Self::STRENGTH)
    }

    pub fn middle(&self) -> f64 {
        self.offset.unwrap_or(Self::OFFSET)
    }

    pub fn lean(&self) -> f64 {
        self.symmetry.unwrap_or(Self::SYMMETRY)
    }

    pub fn soft(&self) -> f64 {
        self.softness.unwrap_or(Self::SOFTNESS)
    }

    pub fn colorful(&self) -> f64 {
        self.saturation.unwrap_or(0.0)
    }

    pub fn lost(&self) -> f64 {
        self.detail_loss.unwrap_or(0.0)
    }

    pub fn gains(&self) -> [f64; 3] {
        self.channel_gains.unwrap_or(Self::WHITE)
    }

    pub fn tones(&self) -> [f64; 3] {
        [self.shadows, self.midtones, self.highlights].map(|t| t.unwrap_or(Self::TONE))
    }

    pub fn preset(&self) -> GrainPreset {
        self.preset.unwrap_or(GrainPreset::S1At16)
    }

    pub fn stock(&self) -> [f64; 7] {
        [
            self.rough(),
            self.large(),
            self.strong(),
            self.middle(),
            self.lean(),
            self.soft(),
            self.colorful(),
        ]
    }

    pub fn take_preset(&mut self, preset: GrainPreset) {
        let Some([texture, size, strength, offset, symmetry, softness]) = preset.values() else {
            return;
        };
        *self = Self {
            preset: Some(preset),
            texture: Some(texture),
            grain_size: Some(size),
            grain_strength: Some(strength),
            offset: Some(offset),
            symmetry: Some(symmetry),
            softness: Some(softness),
            saturation: None,
            ..self.clone()
        };
    }
}

impl Vignette {
    pub const SIZE: f64 = 0.5;
    pub const SIZES: (f64, f64) = (0.01, 2.0);
    pub const TURNS: (f64, f64) = (-360.0, 360.0);
    pub const STRETCH: f64 = 1.78;
    pub const STRETCHES: (f64, f64) = (0.2, 5.0);
    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const PLACES: (f64, f64) = (0.0, 1.0);
    pub const SOFTNESS: f64 = 0.5;
    pub const SHARES: (f64, f64) = (0.0, 1.0);
    pub const BLACK: [f64; 3] = [0.0; 3];
    pub const MIXING: BlendMode = BlendMode::Multiply;

    pub fn mode(&self) -> VignetteMode {
        self.operating_mode.unwrap_or_default()
    }

    pub fn shape(&self) -> VignetteShape {
        self.border_shape.unwrap_or_default()
    }

    pub fn large(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn stretch(&self) -> f64 {
        self.anamorphism.unwrap_or(Self::STRETCH)
    }

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Self::MIDDLE)
    }

    pub fn soft(&self) -> f64 {
        self.softness.unwrap_or(Self::SOFTNESS)
    }

    pub fn through(&self) -> f64 {
        self.transparency.unwrap_or(0.0)
    }

    pub fn tint(&self) -> [f64; 3] {
        self.color.unwrap_or(Self::BLACK)
    }

    pub fn mixing(&self) -> BlendMode {
        self.composite_type.unwrap_or(Self::MIXING)
    }
}

impl Sharpen {
    pub const AMOUNT: f64 = 1.8;
    pub const GAIN: f64 = 1.0;
    pub const GAINS: (f64, f64) = (1.0, 5.0);
    pub const SIZE: f64 = 0.05;
    pub const SIZES: (f64, f64) = (0.01, 0.1);

    pub fn amount(&self) -> f64 {
        self.sharpen_amount.unwrap_or(Self::AMOUNT)
    }

    pub fn size(&self) -> f64 {
        self.fine_detail_size.unwrap_or(Self::SIZE)
    }

    pub fn fine(&self) -> f64 {
        self.fine_details.unwrap_or(Self::GAIN)
    }

    pub fn medium(&self) -> f64 {
        self.medium_details.unwrap_or(Self::GAIN)
    }

    pub fn large(&self) -> f64 {
        self.large_details.unwrap_or(Self::GAIN)
    }

    pub fn chroma(&self) -> f64 {
        self.sharpen_chroma.unwrap_or(Self::GAIN)
    }
}

impl ColorSpaceTransform {
    pub const MAX_INPUT: f64 = 100.0;
    pub const MAX_INPUTS: (f64, f64) = (48.0, 10000.0);
    pub const MAX_OUTPUT: f64 = 100.0;
    pub const MAX_OUTPUTS: (f64, f64) = (48.0, 10000.0);
    pub const ADAPTATION: f64 = 9.0;
    pub const ADAPTATIONS: (f64, f64) = (0.01, 500.0);
    pub const SAT_ROLLOFF_START: f64 = 100.0;
    pub const SAT_ROLLOFF_STARTS: (f64, f64) = (1.0, 500.0);
    pub const SAT_ROLLOFF_LIMIT: f64 = 10000.0;
    pub const SAT_ROLLOFF_LIMITS: (f64, f64) = (500.0, 20000.0);
    pub const SATURATION_KNEE: f64 = 0.9;
    pub const SATURATION_KNEES: (f64, f64) = (0.5, 1.2);
    pub const SATURATION_MAX: f64 = 1.0;
    pub const SATURATION_MAXES: (f64, f64) = (0.5, 1.2);

    pub fn input_space(&self) -> TransformSpace {
        self.input_color_space.unwrap_or_default()
    }

    pub fn input_curve(&self) -> TransformGamma {
        self.input_gamma.unwrap_or_default()
    }

    pub fn output_space(&self) -> TransformSpace {
        self.output_color_space.unwrap_or_default()
    }

    pub fn output_curve(&self) -> TransformGamma {
        self.output_gamma.unwrap_or_default()
    }

    pub fn gamut(&self) -> TransformGamutMapping {
        self.gamut_mapping.unwrap_or_default()
    }

    pub fn forward(&self) -> bool {
        self.forward_ootf.unwrap_or(false)
    }

    pub fn inverse(&self) -> bool {
        self.inverse_ootf.unwrap_or(false)
    }

    pub fn adapts(&self) -> bool {
        self.white_point_adaptation.unwrap_or(true)
    }

    pub fn tone(&self) -> TransformToneMapping {
        self.tone_mapping.unwrap_or_default()
    }

    pub fn custom_max_in(&self) -> bool {
        self.custom_max_input.unwrap_or(false)
    }

    pub fn max_in_nits(&self) -> f64 {
        self.max_input.unwrap_or(Self::MAX_INPUT)
    }

    pub fn custom_max(&self) -> bool {
        self.custom_max_output.unwrap_or(false)
    }

    pub fn max_nits(&self) -> f64 {
        self.max_output.unwrap_or(Self::MAX_OUTPUT)
    }

    pub fn adapt(&self) -> f64 {
        self.adaptation.unwrap_or(Self::ADAPTATION)
    }

    pub fn rolloff_start(&self) -> f64 {
        self.sat_rolloff_start.unwrap_or(Self::SAT_ROLLOFF_START)
    }

    pub fn rolloff_limit(&self) -> f64 {
        self.sat_rolloff_limit.unwrap_or(Self::SAT_ROLLOFF_LIMIT)
    }

    pub fn sat_knee(&self) -> f64 {
        self.saturation_knee.unwrap_or(Self::SATURATION_KNEE)
    }

    pub fn sat_max(&self) -> f64 {
        self.saturation_max.unwrap_or(Self::SATURATION_MAX)
    }

    pub fn white_203(&self) -> bool {
        self.diffuse_white_203.unwrap_or(true)
    }

    pub fn standard_conversion(&self) -> bool {
        self.hdr_standard_conversion.unwrap_or(true)
    }

    pub fn on_timeline(&self, timeline: TimelineSpace) -> Self {
        Self {
            input_color_space: Some(self.input_space().on(timeline)),
            input_gamma: Some(self.input_curve().on(timeline)),
            output_color_space: Some(self.output_space().on(timeline)),
            output_gamma: Some(self.output_curve().on(timeline)),
            ..self.clone()
        }
    }
}

/// Dynamic Zoom: the part of the picture that fills its place goes from
/// the `start` box on the clip's first frame to the `end` box a frame
/// after its last, along the `ease`. The picture is drawn larger about the
/// box's middle, which goes to the picture's middle, after the flips and
/// before the zoom, rotation and position. Turned on, it is a pull out: a
/// start box 0.8 of the picture and an end box all of it, both in the
/// middle, `linear`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicZoom {
    pub start: ZoomBox,
    pub end: ZoomBox,
    /// How it speeds up and slows down. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Ease::is_linear")]
    pub ease: Ease,
}

/// A box of a Dynamic Zoom, the picture's shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ZoomBox {
    /// Its middle, `[x, y]` as fractions of the picture from its top left,
    /// as it shows after the flips, each from -100 to 100: `[0.5, 0.5]` is
    /// the picture's middle.
    pub center: [f64; 2],
    /// Its width and height as a fraction of the picture's, from 1/100 to
    /// 100.
    pub size: f64,
}

/// How a Dynamic Zoom goes from its start box to its end box, with `t` the
/// share of the clip played, from 0 to 1. On a keyframe, the handles it
/// gets: flat, a third of the way to the keyframe before (In) or after
/// (Out).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// At one speed: `t`. On a keyframe: no handles.
    #[default]
    Linear,
    /// Slow at first: `t²`. On a keyframe: an In handle.
    EaseIn,
    /// Slow at the end: `1 − (1 − t)²`. On a keyframe: an Out handle.
    EaseOut,
    /// Slow at both ends: `3t² − 2t³`. On a keyframe: both handles.
    EaseInOut,
}

impl Ease {
    pub const ALL: [Ease; 4] = [Ease::Linear, Ease::EaseIn, Ease::EaseOut, Ease::EaseInOut];

    pub fn is_linear(&self) -> bool {
        *self == Self::Linear
    }

    pub fn backward(self) -> Self {
        match self {
            Self::EaseIn => Self::EaseOut,
            Self::EaseOut => Self::EaseIn,
            other => other,
        }
    }

    pub fn of(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        }
    }
}

impl Default for DynamicZoom {
    fn default() -> Self {
        Self {
            start: ZoomBox {
                center: Picture::MIDDLE,
                size: 0.8,
            },
            end: ZoomBox {
                center: Picture::MIDDLE,
                size: 1.0,
            },
            ease: Ease::Linear,
        }
    }
}

impl DynamicZoom {
    pub const REACH: f64 = 100.0;
    pub const SIZE: (f64, f64) = (0.01, 100.0);

    pub fn at(&self, t: f64) -> ZoomBox {
        let e = self.ease.of(t);
        let (a, b) = (self.start, self.end);
        let mix = |x: f64, y: f64| x + (y - x) * e;
        ZoomBox {
            center: [mix(a.center[0], b.center[0]), mix(a.center[1], b.center[1])],
            size: mix(a.size, b.size),
        }
    }

    pub fn swapped(&self) -> Self {
        Self {
            start: self.end,
            end: self.start,
            ease: self.ease,
        }
    }

    pub fn closest(&self) -> f64 {
        self.start.size.min(self.end.size)
    }
}

/// What is cut off each side of a picture, as fractions of its width
/// (`left`, `right`) and height (`top`, `bottom`), each from 0 to 1. When
/// two opposite sides meet, it does not show. Usual: 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Crop {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub right: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub top: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bottom: f64,
}

impl Crop {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    pub fn sides(&self) -> [f64; 4] {
        [self.left, self.right, self.top, self.bottom]
    }
}

/// How a layer or effect blends with what lies beneath it, in R'G'B',
/// with `a` the source color and `b` the color below. Usual: `normal`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    /// `a`.
    #[default]
    Normal,
    /// `a + b`.
    Add,
    /// `b − a`.
    Subtract,
    /// `|a − b|`.
    Difference,
    /// `a × b`.
    Multiply,
    /// `1 − (1 − a)(1 − b)`.
    Screen,
    /// `2ab` where `b` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Overlay,
    /// `2ab` where `a` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Hardlight,
    /// `b − (1 − 2a)b(1 − b)` where `a` is up to 0.5, else `b + (2a − 1)(d
    /// − b)`, with `d` = `√b`, or `((16b − 12)b + 4)b` where `b` is up to
    /// 0.25.
    Softlight,
    /// The lower of `a` and `b`.
    Darken,
    /// The higher of `a` and `b`.
    Lighten,
    /// `b / (1 − a)`; 1 where `a` is 1 or more.
    ColorDodge,
    /// `1 − (1 − b) / a`; 0 where `a` is 0 or less.
    ColorBurn,
    /// `a + b − 2ab`.
    Exclusion,
    /// The hue of `a`, with the colorfulness and the luma (BT.709) of `b`.
    Hue,
    /// The colorfulness of `a`, with the hue and the luma (BT.709) of `b`.
    Saturation,
    /// The chroma of `a`, with the luma (BT.601) of `b`.
    Color,
    /// The luma (BT.601) of `a`, with the chroma of `b`.
    Luminosity,
    /// `b / (a + 0.000001)`.
    Divide,
    /// `a + b`, as `add`.
    LinearDodge,
    /// `a + b − 1`, from 0.
    LinearBurn,
    /// `b + 2a − 1`.
    LinearLight,
    /// `color_burn` by `2a` where `a` is up to 0.5, else `color_dodge` by
    /// `2a − 1`.
    VividLight,
    /// The lower of `b` and `2a` where `a` is below 0.5, else the higher of
    /// `b` and `2a − 1`.
    PinLight,
    /// 1 where `a + b` is 1 or more, else 0.
    HardMix,
    /// `a` where the sum of its channels is at least that of `b`, else `b`.
    LighterColor,
    /// `a` where the sum of its channels is at most that of `b`, else `b`.
    DarkerColor,
}

impl BlendMode {
    pub const ALL: [BlendMode; 27] = [
        Self::Normal,
        Self::Add,
        Self::Subtract,
        Self::Difference,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Hardlight,
        Self::Softlight,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::Divide,
        Self::LinearDodge,
        Self::LinearBurn,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::HardMix,
        Self::LighterColor,
        Self::DarkerColor,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as u32
    }

    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

impl From<BlendMode> for CompositeMode {
    fn from(mode: BlendMode) -> Self {
        match mode {
            BlendMode::Normal => Self::Normal,
            BlendMode::Add => Self::Add,
            BlendMode::Subtract => Self::Subtract,
            BlendMode::Difference => Self::Difference,
            BlendMode::Multiply => Self::Multiply,
            BlendMode::Screen => Self::Screen,
            BlendMode::Overlay => Self::Overlay,
            BlendMode::Hardlight => Self::Hardlight,
            BlendMode::Softlight => Self::Softlight,
            BlendMode::Darken => Self::Darken,
            BlendMode::Lighten => Self::Lighten,
            BlendMode::ColorDodge => Self::ColorDodge,
            BlendMode::ColorBurn => Self::ColorBurn,
            BlendMode::Exclusion => Self::Exclusion,
            BlendMode::Hue => Self::Hue,
            BlendMode::Saturation => Self::Saturation,
            BlendMode::Color => Self::Color,
            BlendMode::Luminosity => Self::Luminosity,
            BlendMode::Divide => Self::Divide,
            BlendMode::LinearDodge => Self::LinearDodge,
            BlendMode::LinearBurn => Self::LinearBurn,
            BlendMode::LinearLight => Self::LinearLight,
            BlendMode::VividLight => Self::VividLight,
            BlendMode::PinLight => Self::PinLight,
            BlendMode::HardMix => Self::HardMix,
            BlendMode::LighterColor => Self::LighterColor,
            BlendMode::DarkerColor => Self::DarkerColor,
        }
    }
}

/// How a picture mixes with the tracks below it, on each channel of their
/// code values from 0 (black) to 1 (white): `a` is the picture, `b` is
/// what is below it. Results above 1 and below 0 are kept for the opacity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompositeMode {
    /// `a`.
    #[default]
    Normal,
    /// `a + b`.
    Add,
    /// `b − a`.
    Subtract,
    /// `|a − b|`.
    Difference,
    /// `a × b`.
    Multiply,
    /// `1 − (1 − a)(1 − b)`.
    Screen,
    /// `2ab` where `b` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Overlay,
    /// `2ab` where `a` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Hardlight,
    /// `b − (1 − 2a)b(1 − b)` where `a` is up to 0.5, else `b + (2a − 1)(d
    /// − b)`, with `d` = `√b`, or `((16b − 12)b + 4)b` where `b` is up to
    /// 0.25.
    Softlight,
    /// The lower of `a` and `b`.
    Darken,
    /// The higher of `a` and `b`.
    Lighten,
    /// `b / (1 − a)`; 1 where `a` is 1 or more.
    ColorDodge,
    /// `1 − (1 − b) / a`; 0 where `a` is 0 or less.
    ColorBurn,
    /// `a + b − 2ab`.
    Exclusion,
    /// The hue of `a`, with the colorfulness and the luma (BT.709) of `b`.
    Hue,
    /// The colorfulness of `a`, with the hue and the luma (BT.709) of `b`.
    Saturation,
    /// The chroma of `a`, with the luma (BT.601) of `b`.
    Color,
    /// The luma (BT.601) of `a`, with the chroma of `b`.
    Luminosity,
    /// `b / (a + 0.000001)`.
    Divide,
    /// `a + b`, as `add`.
    LinearDodge,
    /// `a + b − 1`, from 0.
    LinearBurn,
    /// `b + 2a − 1`.
    LinearLight,
    /// `color_burn` by `2a` where `a` is up to 0.5, else `color_dodge` by
    /// `2a − 1`.
    VividLight,
    /// The lower of `b` and `2a` where `a` is below 0.5, else the higher of
    /// `b` and `2a − 1`.
    PinLight,
    /// 1 where `a + b` is 1 or more, else 0.
    HardMix,
    /// `a` where the sum of its channels is at least that of `b`, else `b`.
    LighterColor,
    /// `a` where the sum of its channels is at most that of `b`, else `b`.
    DarkerColor,
    /// Takes its transparency from the mask clip or clips directly below it.
    Foreground,
    /// Supplies its alpha channel as a mask to a `foreground` clip above it.
    Alpha,
    /// Supplies its inverted alpha channel as a mask to a `foreground` clip
    /// above it.
    InvertedAlpha,
    /// Supplies its BT.709 luma as a mask to a `foreground` clip above it.
    Lum,
    /// Supplies its inverted BT.709 luma as a mask to a `foreground` clip above
    /// it.
    InvertedLum,
}

impl CompositeMode {
    pub const ALL: [CompositeMode; 32] = [
        Self::Normal,
        Self::Add,
        Self::Subtract,
        Self::Difference,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Hardlight,
        Self::Softlight,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::Divide,
        Self::LinearDodge,
        Self::LinearBurn,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::HardMix,
        Self::LighterColor,
        Self::DarkerColor,
        Self::Foreground,
        Self::Alpha,
        Self::InvertedAlpha,
        Self::Lum,
        Self::InvertedLum,
    ];

    pub const FOREGROUND: u32 = 27;

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as u32
    }

    pub fn of_code(code: u32) -> Option<Self> {
        Self::ALL.get(usize::try_from(code).ok()?).copied()
    }

    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub fn is_mask(self) -> bool {
        matches!(
            self,
            Self::Alpha | Self::InvertedAlpha | Self::Lum | Self::InvertedLum
        )
    }

    pub fn is_matte(self) -> bool {
        self == Self::Foreground || self.is_mask()
    }
}

/// Which of a picture's tools: `transform` (its position, zoom, rotation,
/// anchor, pitch, yaw and flips), `crop` (its sides and softness),
/// `lens_correction` (its distortion and keyframes), `dynamic_zoom`,
/// `composite` (its composite mode and opacity) or `stabilization` (its
/// values and its correction).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PictureTool {
    Transform,
    Crop,
    #[serde(rename = "lens_correction")]
    LensCorrection,
    #[serde(rename = "dynamic_zoom")]
    DynamicZoom,
    Composite,
    Composition,
    Stabilization,
}

impl Picture {
    pub fn on_timeline(&mut self, timeline: TimelineSpace) {
        let nodes = (self.composition.iter_mut())
            .flat_map(|c| &mut c.nodes)
            .filter_map(|n| match &mut n.tool {
                Tool::Effect(kind) => Some(kind),
                _ => None,
            });
        for kind in self.effects.iter_mut().map(|e| &mut e.kind).chain(nodes) {
            if let EffectKind::ColorSpaceTransform(t) = kind {
                *t = t.on_timeline(timeline);
            }
        }
    }

    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const REACH: f64 = 4.0;
    pub const ZOOM: (f64, f64) = (0.0, 100.0);
    pub const TURNS: f64 = 100_000.0;
    pub const LEAN: f64 = 1.5;
    pub const SOFT: f64 = 100.0;
    pub const DISTORTION: f64 = 1.0;

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn place(&self) -> [f64; 2] {
        self.position.unwrap_or(Self::MIDDLE)
    }

    pub fn scale(&self) -> [f64; 2] {
        self.zoom.unwrap_or([1.0, 1.0])
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn pivot(&self) -> [f64; 2] {
        self.anchor.unwrap_or(Self::MIDDLE)
    }

    pub fn pitch(&self) -> f64 {
        self.pitch.unwrap_or(0.0)
    }

    pub fn yaw(&self) -> f64 {
        self.yaw.unwrap_or(0.0)
    }

    pub fn softness(&self) -> f64 {
        self.crop_softness.unwrap_or(0.0)
    }

    pub fn distortion(&self) -> f64 {
        self.distortion.unwrap_or(0.0)
    }

    pub fn opaque(&self) -> f64 {
        self.opacity.unwrap_or(1.0)
    }

    pub fn mode(&self) -> CompositeMode {
        self.composite_mode.unwrap_or_default()
    }
}

/// A compound clip definition: its tracks, markers and format live here once,
/// and clips on timelines refer to it by `id` (`Clip::compound`).
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct Compound {
    /// `k<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// Removed from the Media tab while clips still refer to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// OTIO `Sequence ID` for interchange with other editors.
    pub sequence_id: String,
    /// The frame rate that its tracks count at: the rate of the timeline
    /// where it was made.
    pub fps: Rational,
    /// Count drop-frame timecode (`01:00:00;00`) at 29.97, 59.94 and 119.88.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// Starting timecode, as frames from 00:00:00:00 at `fps` / `drop_frame`.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start_tc: i64,
    /// Its length in frames at `fps`.
    pub frames: i64,
    /// The tracks inside it (video and audio, frames from 0 at `fps`).
    /// Empty while checked out as the active open sheet, or while offline.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub tracks: SharedVec<Track>,
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    /// Timeline markers inside the compound clip. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// Preserved OTIO `Stack` from an imported file (foreign metadata, or
    /// full contents while media are offline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_otio: Option<Kept>,
    /// A multicam clip: angle n is its video track `Vn` and its audio track
    /// `An`, and each of its clips on a timeline shows one angle
    /// (`Clip::angle`). Left out on a compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multicam: bool,
    /// Audio track mapping mode for a multicam clip. Left out at `source`.
    #[serde(default, skip_serializing_if = "MulticamAudio::is_source")]
    pub multicam_audio: MulticamAudio,
}

#[derive(Serialize)]
struct CompoundOut<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
    sequence_id: &'a str,
    fps: Rational,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    drop_frame: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    start_tc: i64,
    frames: i64,
    #[serde(skip_serializing_if = "<[Track]>::is_empty")]
    tracks: &'a [Track],
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_otio: Option<&'a Kept>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(skip_serializing_if = "MulticamAudio::is_source")]
    multicam_audio: MulticamAudio,
}

impl<'a> CompoundOut<'a> {
    fn of(k: &'a Compound, s: Sheet<'a>) -> Self {
        Self {
            id: &k.id,
            name: &k.name,
            bin: &k.bin,
            removed: k.removed,
            sequence_id: &k.sequence_id,
            fps: k.fps,
            drop_frame: k.drop_frame,
            start_tc: k.start_tc,
            frames: k.frames,
            tracks: s.tracks,
            marks: s.marks,
            markers: s.markers,
            kept_otio: k.kept_otio.as_ref(),
            multicam: k.multicam,
            multicam_audio: k.multicam_audio,
        }
    }
}

impl Serialize for Compound {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        CompoundOut::of(self, self.sheet()).serialize(s)
    }
}

impl Compound {
    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        StartTimecode {
            count: self.start_tc,
            rate: self.fps,
            drop_frame: self.drop_frame,
        }
        .frames_at(fps)
    }

    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &[],
        }
    }

    pub fn has_picture(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| t.kind == TrackKind::Video && t.clips.iter().any(|c| c.video))
    }

    pub fn has_sound(&self) -> bool {
        self.tracks.iter().any(|t| {
            t.clips
                .iter()
                .any(|c| c.audio.is_some() || c.is_sound_block())
        })
    }
}

/// Where an open compound clip writes its edits back when closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompoundTarget {
    Clip { clip: String },
    Pooled { compound: String },
}

impl CompoundTarget {
    pub fn key(&self) -> String {
        match self {
            Self::Clip { clip } => format!("clip:{clip}"),
            Self::Pooled { compound } => format!("pooled:{compound}"),
        }
    }
}

/// One open compound clip, outermost first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenCompound {
    /// The compound definition in [`Project::compounds`].
    pub compound: String,
    pub target: CompoundTarget,
}

/// Clip effects another editor applied, which vidcut keeps without showing
/// or playing them: the OTIO effects of a clip's picture or
/// of its sound. `otio::effects` reads, cuts and writes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Effects {
    /// The frame their keyframe times count from, on the axis of the
    /// keyframes (`Keyframe`'s `frame`): the first of the picture or sound
    /// when they were read. Keyframes stay on their frames through trims,
    /// slips and splits.
    pub from: i64,
    /// OTIO `Effect`s as read, keyframe times and fade lengths in project
    /// frames.
    pub list: Vec<Kept>,
}

/// A value of a clip at one of its source frames (decision D81). Before
/// the first keyframe, the value is the first one's; after the last, the
/// last one's. Between two keyframes, it follows the cubic Bezier curve
/// through the first, its Out handle, the second's In handle and the
/// second. A missing handle is on its keyframe, so without handles the
/// change is a straight line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyframe {
    /// The source frame, counted as a clip's `source_in` is, or on a clip
    /// with a speed, its frame on the retimed source, counted as the speed's
    /// `skip` is. The keyframe stays on its content through trims, slips
    /// and splits.
    pub frame: i64,
    /// The value there: the volume in dB, from -100 to 30.
    pub value: f64,
    /// The In handle, which shapes the change before the keyframe.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// The Out handle, which shapes the change after the keyframe.
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
    /// A step to the next keyframe in place of the curve. Left out for the
    /// curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<KeyStep>,
    /// A repeat: `loop` or `ping_pong` on its first keyframe, and `end` on
    /// its last. Left out on the other keyframes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<KeyRepeat>,
}

/// How a value goes from a keyframe to the next one in a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyStep {
    /// The value holds up to the frame before the next keyframe.
    In,
    /// The value is the next keyframe's from the frame after this one.
    Out,
}

/// A part of a repeat of keyframes. A repeat goes on up to the next
/// keyframe after its `end`, or to the end of the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyRepeat {
    /// From here, the curve up to the `end` plays again and again. The
    /// frame of the `end` shows the value of this keyframe.
    Loop,
    /// From here, the curve plays forward to the `end` and back again,
    /// again and again.
    PingPong,
    /// From here, the curve up to the `end` plays again and again. Each
    /// repeat adds the value of the `end` less the value of this keyframe.
    Relative,
    /// The last keyframe of a repeat.
    End,
}

/// A Bezier handle of a keyframe: a point `frames` and `value` from it.
/// An In handle is before its keyframe (`frames` at most 0), an Out handle
/// after it. The curve takes a handle no farther than the next keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Handle {
    pub frames: f64,
    pub value: f64,
}

/// A clip with the track it is on: what `edit.copy` returns and `edit.paste`
/// takes (paste puts clips back on their own tracks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackClip {
    pub track: String,
    #[serde(flatten)]
    pub clip: Clip,
    /// The automation of its track over the clip, with frames from its
    /// first frame. A paste puts it under the pasted clip while Automation
    /// Follows Edit is on. Left out when there is none.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::Automation::is_empty"
    )]
    pub automation: crate::automation::Automation,
}

/// The audio part of a clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipAudio {
    /// Index into the media's audio streams.
    pub stream: u32,
    /// The channels of the stream that the clip holds, from 0, in order.
    /// Left out when it holds all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<u32>,
    /// The volume in dB, from -100 to 30, while the clip has no volume
    /// keyframes.
    pub gain_db: f64,
    /// The volume keyframes (decision D81), in the order of their frames,
    /// one at most on a frame. With them, the volume is their curve.
    /// Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gain_keys: Vec<Keyframe>,
    pub muted: bool,
    /// The pan, from -100 (all the way left) to 100 (all the way right),
    /// while the clip has no pan keyframes. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The switch of the pan. Off keeps the pan, and the sound plays as at
    /// 0. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pan_on: bool,
    /// The pan keyframes, in the order of their frames, one at most on a
    /// frame. With them, the pan is their curve. Left out when the clip has
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan_keys: Vec<Keyframe>,
    /// The equalizer. Left out when the clip has none, as a new clip:
    /// then it is off, with the usual bands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<Equalizer>,
    /// The Dialogue Leveler. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue_leveler: Option<DialogueLeveler>,
    /// The compressor. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<ClipCompressor>,
    /// Noise Reduction. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_reduction: Option<NoiseReduction>,
    /// The Reverb. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<Reverb>,
    /// Installed audio plugins on the clip, run in order. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<AudioPlugin>,
    /// Effects on its sound, carried from another editor. The clip volume
    /// is `gain_db` and `gain_keys`, and the pan is `pan`, `pan_on` and
    /// `pan_keys`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// Voice Isolation of the clip. A clip that has it off stays off, also
    /// when its track has it on. Left out, the clip follows its track's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolation>,
    /// The fade in at its start. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<SoundFade>,
    /// The fade out at its end. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<SoundFade>,
    /// Elastic Wave: how the sound keeps its pitch at a speed change, and
    /// whether the Audio page shows the speed keyframes on the clip. Left
    /// out when off.
    #[serde(default, skip_serializing_if = "ElasticWave::is_off")]
    pub elastic_wave: ElasticWave,
}

/// A fade at one end of a clip's sound: from silence at the edge of the
/// clip to the whole sound, along a curve. It is part of the clip, not a
/// transition. At an X-Point of 50, the gain at `t` of the way from the
/// silent end is `t` to the power of -X-Level/60.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoundFade {
    /// The length in frames from the edge of the clip, more than 0. It can
    /// have a part of a frame.
    pub frames: f64,
    /// X-Level: how high the curve goes at its X-Point, from -120 to -10.
    /// Left out at -60: with the X-Point at 50, a straight line.
    #[serde(default = "usual_x_level", skip_serializing_if = "is_usual_x_level")]
    pub x_level: f64,
    /// X-Point: where the curve has its X-Level, in percent of the fade
    /// from its left end, from 1 to 99. Left out at 50.
    #[serde(default = "usual_x_point", skip_serializing_if = "is_usual_x_point")]
    pub x_point: f64,
}

pub const USUAL_X_LEVEL: f64 = -60.0;

pub const USUAL_X_POINT: f64 = 50.0;

fn usual_x_level() -> f64 {
    USUAL_X_LEVEL
}

fn is_usual_x_level(v: &f64) -> bool {
    *v == USUAL_X_LEVEL
}

fn usual_x_point() -> f64 {
    USUAL_X_POINT
}

fn is_usual_x_point(v: &f64) -> bool {
    *v == USUAL_X_POINT
}

/// An equalizer: six bands, one after the other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Equalizer {
    /// The switch. Off keeps the bands.
    pub on: bool,
    /// Bands 1 to 6, from the low end to the high end.
    pub bands: [EqBand; 6],
}

/// The equalizer of a track: six bands, one after the other, with one
/// response curve for all of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackEqualizer {
    /// The switch. Off keeps the bands.
    pub on: bool,
    /// The response curve of the bands.
    pub r#type: EqType,
    /// Bands 1 to 6, from the low end to the high end.
    pub bands: [EqBand; 6],
    /// The slope of band 1 as a `hi_pass` filter, in dB per octave: 6, 12,
    /// 18 or 24.
    pub hi_pass_slope: u32,
    /// The slope of band 6 as a `lo_pass` filter, in dB per octave: 6, 12,
    /// 18 or 24.
    pub lo_pass_slope: u32,
    /// The Gain after the bands, in dB, from -20 to 20, at all frequencies.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_db: f64,
}

/// The response curve of a track equalizer: `earth`, the native one, or one
/// of three classic mixing desks. A new track equalizer has `fire`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqType {
    Earth,
    Air,
    Ice,
    Fire,
}

/// One band of an equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EqBand {
    /// The switch of this band. Off keeps its values.
    pub on: bool,
    /// Its filter.
    pub kind: EqKind,
    /// Its frequency in Hz, from 20 to 22000.
    pub freq: f64,
    /// Its gain in dB: on a clip from -70 to 24, on a track from -20 to 20.
    /// Only `bell`, `lo_shelf` and `hi_shelf` use it.
    pub gain: f64,
    /// Its width: on a clip from 0.3 to 100, on a track from 0.3 to 10.3.
    /// `bell` uses it, and on a track of the `fire` type the shelves too.
    pub q: f64,
}

/// The filter of an equalizer band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqKind {
    Bell,
    LoShelf,
    HiShelf,
    Notch,
    HiPass,
    LoPass,
}

/// The Dialogue Leveler: it rides the level of dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DialogueLeveler {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// How far each of the three processes goes.
    pub preset: LevelerPreset,
    /// Rides loud dialogue down.
    pub reduce_loud: bool,
    /// Lifts soft dialogue.
    pub lift_soft: bool,
    /// Lowers the sound between the lines of dialogue.
    pub background_reduction: bool,
    /// The output gain in dB, from 0 to 6. Only with `reduce_loud` on.
    pub output_gain_db: f64,
}

/// The preset of a Dialogue Leveler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelerPreset {
    AllowWiderDynamics,
    OptimizeModerateLevels,
    MoreLiftForLowLevels,
    LiftSoftWhisperySources,
}

/// A compressor: it lowers the level above its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Compressor {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The level above which it compresses, in dB, from -50 to 0.
    pub threshold_db: f64,
    /// The ratio of the input to the output, from 1.2 to 20.
    pub ratio: f64,
    /// How soft the curve is around the threshold, from 0 to 100. At 0,
    /// compression starts at the threshold. At 100, it starts about 10 dB
    /// below it and is full 10 dB above it.
    pub knee: f64,
    /// The share of the input in the result, from 0 to 100: 0 is all
    /// compressed sound, and 100 is the input alone.
    pub mix: f64,
    /// How fast it starts to compress, in ms, from 0.7 to 100.
    pub attack_ms: f64,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    pub hold_ms: f64,
    /// How fast it stops to compress, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// The compressor of a clip, with its own gain on the compressed sound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipCompressor {
    #[serde(flatten)]
    pub compressor: Compressor,
    /// The gain of the compressed sound before the mix, in dB, from 0 to
    /// 24.
    pub makeup_db: f64,
}

/// The Dynamics of a track: an expander or gate, a compressor and a
/// limiter, one after the other, then the make up gain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackDynamics {
    /// The switch. Off keeps the settings.
    pub on: bool,
    pub expander: Expander,
    pub compressor: Compressor,
    pub limiter: Limiter,
    /// The gain after the modules, in dB, from 0 to 20.
    pub makeup_db: f64,
    /// The Sidechain of the Compressor. Left out when it is off with no
    /// source.
    #[serde(default, skip_serializing_if = "Sidechain::is_off")]
    pub sidechain: Sidechain,
}

/// The Sidechain of a track's Compressor: the Compressor reads the sound of
/// another audio track instead of its own. The Expander or Gate and the
/// Limiter still read their own track.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sidechain {
    /// On: the Compressor reads `source`. It needs a source. Left out when
    /// off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on: bool,
    /// The audio track that the Compressor reads (`A2`), never its own. It
    /// reads the clips of that track after their volume, and before the
    /// track's mute, fader and pan. Left out when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Sidechain {
    pub fn is_off(&self) -> bool {
        *self == Self::default()
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_deref().filter(|_| self.on)
    }
}

/// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on an audio strip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectsOrder {
    /// FX, Dynamics, Equalizer (default).
    #[default]
    FxDyEq,
    /// FX, Equalizer, Dynamics.
    FxEqDy,
    /// Dynamics, Equalizer, FX.
    DyEqFx,
    /// Dynamics, FX, Equalizer.
    DyFxEq,
    /// Equalizer, Dynamics, FX.
    EqDyFx,
    /// Equalizer, FX, Dynamics.
    EqFxDy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripStage {
    Fx,
    Dy,
    Eq,
}

impl EffectsOrder {
    pub const ALL: [Self; 6] = [
        Self::FxDyEq,
        Self::FxEqDy,
        Self::DyEqFx,
        Self::DyFxEq,
        Self::EqDyFx,
        Self::EqFxDy,
    ];

    pub fn is_default(&self) -> bool {
        *self == Self::FxDyEq
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FxDyEq => "FX DY EQ",
            Self::FxEqDy => "FX EQ DY",
            Self::DyEqFx => "DY EQ FX",
            Self::DyFxEq => "DY FX EQ",
            Self::EqDyFx => "EQ DY FX",
            Self::EqFxDy => "EQ FX DY",
        }
    }

    pub fn stages(self) -> [StripStage; 3] {
        use StripStage::{Dy, Eq, Fx};
        match self {
            Self::FxDyEq => [Fx, Dy, Eq],
            Self::FxEqDy => [Fx, Eq, Dy],
            Self::DyEqFx => [Dy, Eq, Fx],
            Self::DyFxEq => [Dy, Fx, Eq],
            Self::EqDyFx => [Eq, Dy, Fx],
            Self::EqFxDy => [Eq, Fx, Dy],
        }
    }

    pub fn fx_before_dy(self) -> bool {
        matches!(self, Self::FxDyEq | Self::FxEqDy | Self::EqFxDy)
    }
}

/// A saved user preset of the Dynamics processor. It stores every value
/// except the Sidechain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicsUserPreset {
    pub name: String,
    pub on: bool,
    pub expander: Expander,
    pub compressor: Compressor,
    pub limiter: Limiter,
    pub makeup_db: f64,
}

/// A named preset of the Dynamics of a track. It sets every value but the
/// Sidechain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DynamicsPreset {
    /// Dialog - Basic.
    DialogBasic,
    /// Dialog - Compression.
    DialogCompression,
    /// Dialog leveler - Expander.
    DialogLevelerExpander,
    /// Dialog leveler - Full expander.
    DialogLevelerFullExpander,
    /// Dialog leveler - Soft knee.
    DialogLevelerSoftKnee,
    /// Music pumper.
    MusicPumper,
}

/// A named preset of the equalizer of a track. It sets the type Earth, the
/// switch on, the Gain and every band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqPreset {
    /// Dialog - Clean add hi end.
    DialogCleanAddHiEnd,
    /// Dialog - Female lav mic fixer.
    DialogFemaleLavMicFixer,
    /// Dialog - Male lav finisher.
    DialogMaleLavFinisher,
    /// Dialog - Male.
    DialogMale,
    /// General - Telephone effect.
    GeneralTelephoneEffect,
    /// Music Master - Top end Boost.
    MusicMasterTopEndBoost,
}

/// An expander or a gate: it lowers the level below its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expander {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// A gate: it lowers the level by 4 dB for each dB below the threshold.
    /// Off, an expander: by its ratio.
    pub gate: bool,
    /// The level below which it lowers the level, in dB, from -50 to 0.
    pub threshold_db: f64,
    /// The most that it lowers the level, in dB, from 0 to 60.
    pub range_db: f64,
    /// The expander's change of the output for each dB of the input below
    /// the threshold, in dB, from 1.1 to 3.
    pub ratio: f64,
    /// How fast it opens, in ms, from 0.5 to 100.
    pub attack_ms: f64,
    /// How long it stays open after the level falls, in ms, from 0 to 4000.
    pub hold_ms: f64,
    /// How fast it closes, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// A limiter: a compressor of ratio 20 above its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Limiter {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The level above which it limits, in dB, from -30 to 0.
    pub threshold_db: f64,
    /// How fast it starts to limit, in ms, from 0.7 to 30.
    pub attack_ms: f64,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    pub hold_ms: f64,
    /// How fast it stops to limit, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// Noise Reduction: it lowers the steady noise of the room and the hiss.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoiseReduction {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// How far above the noise a sound must be to stay, in dB, from 0 to
    /// 40. A higher value removes more.
    pub threshold_db: f64,
    /// How fast the noise profile follows a change, in ms, from 10 to 1000.
    pub attack_ms: f64,
    /// How much the noise profile is raised, in dB, from 0 to 12. A higher
    /// value removes more, also of the dialogue.
    pub sensitivity_db: f64,
    /// How much faster the signal profile is than the noise profile, from
    /// 1 to 10.
    pub ratio: f64,
    /// How much the result is smoothed across frequencies, in percent,
    /// from 0 to 100.
    pub frequency_smoothing: f64,
    /// Smooths the result over time.
    pub time_smoothing: bool,
    /// The share of the processed sound, in percent, from 0 to 100.
    pub dry_wet: f64,
    /// The gain before the mix with the dry sound, in dB, from -6 to 18.
    pub level_db: f64,
}

/// The Reverb: the sound in a room. Its output is the sum of three paths:
/// the direct sound, the early reflections from the walls, and the late
/// reverberation. The room is a box. The listener is at its center.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Reverb {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The height of the room in m, from 2 to 10.
    pub room_height_m: f64,
    /// The length of the room in m, from 3 to 30.
    pub room_length_m: f64,
    /// The width of the room in m, from 4 to 40.
    pub room_width_m: f64,
    /// The time added before the reflections and the reverberation, in
    /// ms, from -200 to 200. The direct sound does not move.
    pub pre_delay_ms: f64,
    /// The decay time of the late reverberation, in ms, from 100 to 4000.
    pub reverb_time_ms: f64,
    /// The distance from the source to the listener, in m, from 0.01 to
    /// 30.
    pub distance_m: f64,
    /// How the decay time changes with the frequency, from 6 to 100. At
    /// 100 it is the same at all frequencies.
    pub brightness: f64,
    /// From 0 to 100. It does not change the sound.
    pub modulation: f64,
    /// The low shelf of the early reflections, in Hz, from 150 to 500.
    pub early_low_freq_hz: f64,
    /// The high shelf of the early reflections, in Hz, from 1000 to 16000.
    pub early_high_freq_hz: f64,
    /// The gain of the low shelf of the early reflections, in dB, from -18
    /// to 6.
    pub early_low_gain_db: f64,
    /// The gain of the high shelf of the early reflections, in dB, from -18
    /// to 6.
    pub early_high_gain_db: f64,
    /// The low shelf of the late reverberation, in Hz, from 150 to 500.
    pub late_low_freq_hz: f64,
    /// The high shelf of the late reverberation, in Hz, from 1000 to 16000.
    pub late_high_freq_hz: f64,
    /// The gain of the low shelf of the late reverberation, in dB, from -18
    /// to 6.
    pub late_low_gain_db: f64,
    /// The gain of the high shelf of the late reverberation, in dB, from
    /// -18 to 6.
    pub late_high_gain_db: f64,
    /// The share of the processed sound, in percent, from 0 to 100. At 0
    /// the sound does not change.
    pub dry_wet: f64,
    /// The level of the direct sound, in dB, from -42.4 to 6.02. -42.4 stands
    /// for minus infinity: the path is off.
    pub direct_db: f64,
    /// The level of the early reflections, in dB, from -42.4 to 6.02. -42.4
    /// stands for minus infinity: the path is off.
    pub early_db: f64,
    /// The level of the late reverberation, in dB, from -42.4 to 6.02. -42.4
    /// stands for minus infinity: the path is off.
    pub late_db: f64,
}

/// Voice Isolation: a switch and an Amount.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiceIsolation {
    /// The switch. Off keeps the Amount for the next time it goes on.
    pub on: bool,
    /// From 0 to 100: that much of the voice the model hears in the sound,
    /// mixed with the rest of the sound. At 0 the sound equals the source,
    /// and the model does not run.
    pub amount: f64,
}

impl VoiceIsolation {
    pub fn heard(self) -> Option<f64> {
        (self.on && self.amount > 0.0).then_some(self.amount)
    }
}

impl ClipAudio {
    pub fn of(stream: u32) -> Self {
        Self::of_track(&SoundTrack {
            stream,
            channels: Vec::new(),
            format: TrackFormat::Stereo,
        })
    }

    pub fn of_track(t: &SoundTrack) -> Self {
        Self {
            stream: t.stream,
            channels: t.channels.clone(),
            gain_db: 0.0,
            gain_keys: Vec::new(),
            muted: false,
            pan: 0.0,
            pan_on: true,
            pan_keys: Vec::new(),
            equalizer: None,
            dialogue_leveler: None,
            compressor: None,
            noise_reduction: None,
            reverb: None,
            plugins: Vec::new(),
            effects: None,
            voice_isolation: None,
            fade_in: None,
            fade_out: None,
            elastic_wave: ElasticWave::Off,
        }
    }
}

impl Clip {
    pub fn grades(&self) -> impl Iterator<Item = &Grade> {
        let live = self.picture.as_ref().and_then(|x| x.grade.as_ref());
        let kept = (self.versions.iter()).flat_map(|v| v.local.iter());
        live.into_iter()
            .chain(kept.filter_map(|v| v.grade.as_ref()))
    }

    pub fn grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        let live = self.picture.as_mut().and_then(|x| x.grade.as_mut());
        let kept = (self.versions.iter_mut()).flat_map(|v| v.local.iter_mut());
        live.into_iter()
            .chain(kept.filter_map(|v| v.grade.as_mut()))
    }

    pub fn kept_grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        self.versions.iter_mut().flat_map(GradeVersions::grades_mut)
    }

    pub fn shares_grade(&self) -> bool {
        self.versions.as_ref().is_some_and(|v| v.remote)
    }

    pub fn tied_with(&self, o: &Clip) -> bool {
        self.link.is_some() && self.link == o.link
    }

    pub const ADJUSTMENT_CLIP: &str = "Adjustment Clip";

    pub fn shown_color<'a>(&'a self, media: Option<&'a Media>) -> Option<&'a str> {
        self.color
            .as_deref()
            .or_else(|| media.and_then(|m| m.color.as_deref()))
    }

    pub fn is_generator(&self) -> bool {
        self.generator.is_some() || self.title.is_some() || self.adjustment
    }

    pub fn take_sources(&self) -> impl Iterator<Item = &TakeSource> {
        (self.takes.iter())
            .flat_map(|t| &t.list)
            .filter_map(|t| t.source.as_ref())
    }

    pub fn compound_refs(&self) -> impl Iterator<Item = &str> {
        (self.compound.as_deref().into_iter())
            .chain(self.take_sources().filter_map(|s| s.compound.as_deref()))
    }

    pub fn compound_refs_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let takes = (self.takes.iter_mut())
            .flat_map(|t| &mut t.list)
            .filter_map(|t| t.source.as_mut())
            .filter_map(|s| s.compound.as_mut());
        self.compound.as_mut().into_iter().chain(takes)
    }

    pub fn takes_speed(&self) -> bool {
        !self.is_generator() || self.is_offline()
    }

    pub fn generates(&self) -> bool {
        self.draws() || self.title.is_some()
    }

    pub fn is_block(&self) -> bool {
        self.is_generator() || self.compound.is_some()
    }

    pub fn is_sound_block(&self) -> bool {
        self.is_block() && !self.video
    }

    pub fn uses(&self, media: &str) -> bool {
        self.media == media
    }

    pub fn draws(&self) -> bool {
        self.generator.as_ref().is_some_and(Generator::draws)
    }

    pub fn is_offline(&self) -> bool {
        self.generator.as_ref().is_some_and(Generator::is_offline)
    }

    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn pace(&self) -> crate::render::Pace {
        match &self.speed {
            None => crate::render::Pace::default(),
            Some(s) => crate::render::Pace::mapped(s.sections.clone(), s.skip),
        }
    }

    pub fn source_at(&self, t: i64) -> i64 {
        match &self.speed {
            None => self.source_in + t - self.start,
            Some(_) => self.source_in + self.pace().offset(t - self.start),
        }
    }

    pub fn runs(&self, a: i64, b: i64) -> Vec<(i64, i64)> {
        let pace = self.pace();
        let mut out = Vec::new();
        let mut x = a;
        while x < b {
            let y = pace.steady(x - self.start).map_or(b, |n| (x + n).min(b));
            out.push((x, y));
            x = y;
        }
        out
    }

    pub fn sound_at(&self, t: f64) -> f64 {
        self.source_in as f64 + self.phase + self.pace().sound(t - self.start as f64)
    }

    pub fn walk(&mut self, k: i64) {
        self.source_in += match self.unretimed() {
            true => k,
            false => self.pace().offset(k),
        };
        if let Some(s) = self.speed.as_mut() {
            s.skip += k;
        }
    }

    pub fn move_head(&mut self, k: i64) {
        self.start += k;
        self.duration -= k;
        self.walk(k);
    }

    pub fn shown(&self) -> (i64, i64) {
        let (mut lo, mut hi) = (i64::MAX, i64::MIN);
        for (a, b) in self.runs(self.start, self.end()) {
            for s in [self.source_at(a), self.source_at(b - 1)] {
                (lo, hi) = (lo.min(s), hi.max(s));
            }
        }
        (lo, hi + 1)
    }

    pub fn unretimed(&self) -> bool {
        !self.video
            && !self.is_block()
            && self.audio.as_ref().is_some_and(|a| a.elastic_wave.is_off())
            && self.speed.as_ref().is_some_and(|s| s.sections.len() > 1)
    }

    pub fn heard(&self) -> std::borrow::Cow<'_, Clip> {
        if !self.unretimed() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut n = self.clone();
        n.speed = None;
        std::borrow::Cow::Owned(n)
    }

    pub fn sound_span(&self) -> Option<(f64, f64)> {
        self.audio.as_ref()?;
        let (a, b) = (self.start, self.end());
        if self.constant_speed().is_some() {
            if self.speed_at(self.start) == 0.0 {
                return None;
            }
            let (x, y) = (self.sound_at(a as f64), self.sound_at(b as f64));
            return Some((x.min(y), x.max(y)));
        }
        let pace = self.pace();
        let base = self.source_in as f64;
        let mut span: Option<(f64, f64)> = None;
        for (x, y) in self.runs(a, b) {
            let k = x - self.start;
            if pace.speed_at(k) == 0.0 {
                continue;
            }
            for t in [x, y] {
                let s = base + pace.sound_in(k, (t - self.start) as f64);
                span = Some(span.map_or((s, s), |(lo, hi)| (lo.min(s), hi.max(s))));
            }
        }
        span
    }

    pub fn room(&self, tail: bool, have: Range<i64>) -> i64 {
        if self.unretimed() {
            return self.heard().room(tail, have);
        }
        let at = |n: i64| {
            let t = if tail {
                self.end() - 1 + n
            } else {
                self.start - n
            };
            have.contains(&self.source_at(t))
        };
        let span = (have.end - have.start) as f64;
        let pace = self.pace();
        let (reach, edge) = if tail {
            let last = pace.map.last().expect("a section");
            ((last.at - pace.skip - self.duration + 1).max(0), last.speed)
        } else {
            let reach = pace.map.get(1).map_or(0, |s| (pace.skip - s.at + 1).max(0));
            (reach, pace.map[0].speed)
        };
        if edge == 0.0 && (reach == 0 || at(reach)) {
            return i64::MAX / 4;
        }
        let slow = pace
            .map
            .iter()
            .map(|s| s.speed.abs())
            .filter(|&v| v > 0.0)
            .fold(f64::INFINITY, f64::min);
        let far = ((span + 2.0) / slow).min((i64::MAX / 4) as f64);
        let (mut lo, mut hi) = (0, (far as i64 + 2).saturating_add(reach));
        if !at(lo) {
            return 0;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if at(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }

    pub fn content_at(&self, t: i64) -> i64 {
        match &self.speed {
            None => self.source_in + t - self.start,
            Some(s) => s.skip + t - self.start,
        }
    }

    pub fn in_step(&self, other: &Clip) -> bool {
        if self.phase != other.phase || self.unretimed() != other.unretimed() {
            return false;
        }
        match (&self.speed, &other.speed) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                let step = match self.unretimed() {
                    true => b.skip - a.skip,
                    false => self.pace().offset(b.skip - a.skip),
                };
                a.sections == b.sections && other.source_in == self.source_in + step
            }
            _ => false,
        }
    }

    pub fn constant_speed(&self) -> Option<f64> {
        match &self.speed {
            None => Some(1.0),
            Some(s) => s.scalar(),
        }
    }

    pub fn speed_at(&self, t: i64) -> f64 {
        match &self.speed {
            None => 1.0,
            Some(s) => match s.scalar() {
                Some(x) => x,
                None => self.pace().speed_at(t - self.start),
            },
        }
    }

    pub fn is_frozen(&self) -> bool {
        self.constant_speed() == Some(0.0)
    }
}

/// In/Out marks (timeline or source); ranges are half-open, so `out` is the
/// first frame after the marked range. With split marks, `in` and `out` are
/// the video marks, and `audio` has the audio marks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marks {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
    /// The audio In and Out of split marks. Left out when the audio has the
    /// marks of the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<MarkPair>,
}

/// An In and an Out; `out` is the first frame after the range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarkPair {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
}

/// One part of a clip for split marks: its picture or its sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MarkPart {
    Video,
    Audio,
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none() && self.audio.is_none()
    }

    pub fn video(&self) -> MarkPair {
        MarkPair {
            mark_in: self.mark_in,
            mark_out: self.mark_out,
        }
    }

    pub fn audio(&self) -> MarkPair {
        self.audio.unwrap_or(self.video())
    }

    pub fn of(&self, part: MarkPart) -> MarkPair {
        match part {
            MarkPart::Video => self.video(),
            MarkPart::Audio => self.audio(),
        }
    }

    pub fn with(
        &self,
        part: Option<MarkPart>,
        mark_in: Option<Option<i64>>,
        mark_out: Option<Option<i64>>,
    ) -> Marks {
        let mut pairs = [
            (MarkPart::Video, self.video()),
            (MarkPart::Audio, self.audio()),
        ];
        for (kind, pair) in &mut pairs {
            if part.is_none_or(|x| x == *kind) {
                pair.mark_in = mark_in.unwrap_or(pair.mark_in);
                pair.mark_out = mark_out.unwrap_or(pair.mark_out);
            }
        }
        let [(_, v), (_, a)] = pairs;
        Marks {
            mark_in: v.mark_in,
            mark_out: v.mark_out,
            audio: (a != v).then_some(a),
        }
    }

    pub fn span(&self) -> MarkPair {
        let (v, a) = (self.video(), self.audio());
        MarkPair {
            mark_in: v.mark_in.into_iter().chain(a.mark_in).min(),
            mark_out: v.mark_out.into_iter().chain(a.mark_out).max(),
        }
    }
}

/// Source Tape In/Out (decision D17). `in` and `out` are tape frames of
/// `order` (the media ids in tape order when the marks were set). The range
/// is half-open, so `out` is the first frame after it (D16).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeMarks {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
    /// Media ids in the tape order these frames refer to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

impl TapeMarks {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    /// `k<N>`, never reused.
    pub id: String,
    pub at: i64,
    /// Length in frames: one, unless set or imported (spec D40). The
    /// timeline shows a marker as a point either way.
    #[serde(default = "one_frame", skip_serializing_if = "is_one_frame")]
    pub duration: i64,
    pub name: String,
    pub color: String,
    pub note: String,
    /// Keywords attached to this marker. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

fn one_frame() -> i64 {
    1
}

fn is_one_frame(frames: &i64) -> bool {
    *frames == 1
}

/// How a subtitle track looks burned in, and in an IMSC1 file. A field
/// left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleStyle {
    /// Font family. The burn-in uses it when that font is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Text height as a fraction of the picture height, from 1/1080 to
    /// 400/1080. Usual: 58/1080 (about 0.054).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// `#rrggbb`, `#rgb` or a name such as `yellow`. Usual: white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Outline color and width. Usual: white, 1 pixel of the timeline wide,
    /// centered on the edge of the letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<SubtitleOutline>,
    /// A box with round corners behind the whole block of text. Usual:
    /// black, half opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SubtitleBackground>,
    /// Inset from the left and right, as a fraction of the picture width,
    /// and from the top or bottom for a cue placed there, as a fraction of
    /// the height. Usual: wrapped at 90% of the width, the block centered
    /// at 80%, 50% or 20% of the height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// The font's bold face. Usual: its regular one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    /// Every letter drawn as a capital (`upper`) or a small letter
    /// (`lower`), whatever the text has. Usual: as the text has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<LetterCase>,
    /// A soft copy of the text behind it. An offset of 0 draws nothing.
    /// Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TitleShadow>,
    /// The words shown as they are spoken, by the cues' word times. A cue
    /// without word times shows all at once. Usual: all at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<SubtitleWords>,
    /// What a cue's color, its own or its speaker's, paints: `text`, all of
    /// it but the words colored in it; `spoken`, the spoken word, or all of
    /// a cue whose words show at once; or `none`. Usual: `spoken` with
    /// `words`, else `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_color: Option<SpeakerPaint>,
    /// How the lines line up with the longest line: `left`, `center` or
    /// `right`. The block stays where it is. Usual: `center`. On a cue, left
    /// out keeps the track's alignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<SubtitleAlign>,
    /// Where the block sits, `[x, y]` as fractions of the picture from its
    /// top left, from -4 to 4 across and from -3 to 5 down. It is the point
    /// of the block that `anchor` names. Without an anchor, `x` is the middle
    /// of the longest line, and `y` the middle of the block, or with a
    /// `margin` the edge of a top or bottom cue. Usual: the cue's place. On a
    /// cue, left out keeps the track's position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// The point of the block that goes to `position`, or to the cue's
    /// place: a corner, the middle of a side, or `middle`. Across, the block
    /// is as wide as its longest line. Usual: the middle across; down, the
    /// middle, or with a `margin` the top edge of a top cue and the bottom
    /// edge of a bottom cue. On a cue, left out keeps the track's anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
}

/// What a cue's own or its speaker's color paints.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerPaint {
    Text,
    Spoken,
    None,
}

/// How the lines of a subtitle sit in their block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleAlign {
    Left,
    Center,
    Right,
}

fn one_upper(c: char) -> char {
    let mut mapped = c.to_uppercase();
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn one_lower(c: char) -> char {
    let mut mapped = c.to_lowercase();
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// How a title's letters draw.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TitleCase {
    #[default]
    Mixed,
    Upper,
    Lower,
    Small,
    Title,
}

impl TitleCase {
    pub const SMALL_CAPS: f64 = 0.7;

    pub fn word(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::Upper => "upper",
            Self::Lower => "lower",
            Self::Small => "small",
            Self::Title => "title",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        [
            Self::Mixed,
            Self::Upper,
            Self::Lower,
            Self::Small,
            Self::Title,
        ]
        .into_iter()
        .find(|c| c.word() == word)
    }

    pub fn pieces(self, text: &str, before: &str) -> Vec<(String, bool)> {
        match self {
            Self::Mixed => vec![(text.to_string(), false)],
            Self::Upper => vec![(text.chars().map(one_upper).collect(), false)],
            Self::Lower => vec![(text.chars().map(one_lower).collect(), false)],
            Self::Title => {
                let whole = format!("{before}{text}");
                let mut out = String::with_capacity(text.len());
                for (at, word) in whole.split_word_bound_indices() {
                    let mut start = true;
                    for (i, c) in word.char_indices() {
                        if at + i >= before.len() {
                            out.push(if start { one_upper(c) } else { c });
                        }
                        start = matches!(c, '.' | ':');
                    }
                }
                vec![(out, false)]
            }
            Self::Small => {
                let mut out: Vec<(String, bool)> = Vec::new();
                for c in text.chars() {
                    let small = get_general_category(c) == GeneralCategory::LowercaseLetter;
                    if out.last().is_none_or(|(_, s)| *s != small) {
                        out.push((String::new(), small));
                    }
                    let last = out.last_mut().expect("just pushed");
                    last.0.push(if small { one_upper(c) } else { c });
                }
                out
            }
        }
    }
}

/// Letters drawn all as capitals or all as small letters.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LetterCase {
    Upper,
    Lower,
}

/// How a cue's words show as they are spoken. A word is spoken from its
/// start until the next word starts, the last one until the cue ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleWords {
    /// Usual: `highlight`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<WordsShow>,
    /// The spoken word's color: `#rrggbb`, `#rgb` or a name such as
    /// `yellow`. Usual: `#ffd400` for `highlight`, the text's color
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How large the spoken word starts, as a multiple of the text's size,
    /// from 1 to 2: it eases back to the text's size within 0.2 s, about
    /// its own middle, over the words beside it. Usual: 1, no pop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pop: Option<f64>,
}

/// Which of a cue's words show while it is spoken.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WordsShow {
    /// Every word, the spoken one in its color.
    #[default]
    Highlight,
    /// Each word from when it is spoken, the others keeping their room.
    Reveal,
    /// Only the spoken word.
    Word,
}

/// An outline around a subtitle track's or a title's text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleOutline {
    /// `#rrggbb`, `#rgb` or a name. Usual: white on a subtitle track, black
    /// on a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Width in pixels of the timeline, from 0 to 16, whatever the text size
    /// and the timeline size. `0` draws none. Usual: 1 on a subtitle track,
    /// 0 on a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Half of the width always reaches past the letters. `true` draws it
    /// behind them and leaves them whole. Left out, it goes over them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStroke {
    pub ink: [u8; 3],
    pub width: f64,
    pub outside: bool,
}

impl TextStroke {
    pub const MOST: f64 = 16.0;

    pub fn past_letter(&self) -> f64 {
        self.width / 2.0
    }
}

/// A box behind a subtitle track's or a title's text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleBackground {
    /// `#rrggbb`, `#rgb` or a name.
    pub color: String,
    /// From 0 to 1. `0` draws no box on a subtitle track. On a title, it is
    /// in steps of 1/100. Usual: 1/2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// `true` draws no box and keeps these values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<bool>,
}

impl SubtitleBackground {
    pub fn is_off(&self) -> bool {
        self.off == Some(true)
    }
}

impl SubtitleStyle {
    pub const MOST_SIZE: u32 = 400;
    pub const SIZE: f64 = 58.0 / 1080.0;
    pub const LINE: f64 = 1.362;
    pub const STROKE: f64 = 1.0;
    pub const BOX_ACROSS: f64 = 0.3 * 1080.0;
    pub const BOX_DOWN: f64 = 5.0;
    pub const BOX_CORNER: f64 = 0.010;
    pub const BOX_OPACITY: f64 = 0.5;

    pub fn is_empty(&self) -> bool {
        self.font.is_none()
            && self.size.is_none()
            && self.color.is_none()
            && self.outline.is_none()
            && self.background.is_none()
            && self.margin.is_none()
            && self.bold.is_none()
            && self.case.is_none()
            && self.shadow.is_none()
            && self.words.is_none()
            && self.speaker_color.is_none()
            && self.align.is_none()
            && self.position.is_none()
            && self.anchor.is_none()
    }

    pub fn over(&self, cue: &Self) -> Self {
        Self {
            font: cue.font.clone().or_else(|| self.font.clone()),
            size: cue.size.or(self.size),
            color: cue.color.clone().or_else(|| self.color.clone()),
            outline: cue.outline.clone().or_else(|| self.outline.clone()),
            background: cue.background.clone().or_else(|| self.background.clone()),
            margin: cue.margin.or(self.margin),
            bold: cue.bold.or(self.bold),
            case: cue.case.or(self.case),
            shadow: cue.shadow.clone().or_else(|| self.shadow.clone()),
            words: cue.words.clone().or_else(|| self.words.clone()),
            speaker_color: cue.speaker_color.or(self.speaker_color),
            align: cue.align.or(self.align),
            position: cue.position.or(self.position),
            anchor: cue.anchor.or(self.anchor),
        }
    }

    pub fn line_align(&self) -> SubtitleAlign {
        self.align.unwrap_or(SubtitleAlign::Center)
    }

    pub fn for_cue(&self, cue: Option<&Self>) -> Self {
        match cue {
            Some(over) => self.over(over),
            None => self.clone(),
        }
    }

    pub fn paints(&self) -> SpeakerPaint {
        match (self.speaker_color, &self.words) {
            (Some(p), _) => p,
            (None, Some(_)) => SpeakerPaint::Spoken,
            (None, None) => SpeakerPaint::Text,
        }
    }

    pub fn text_fraction(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.color.as_deref(), [255, 255, 255])
    }

    pub fn stroke(&self) -> Option<TextStroke> {
        stroke_of(self.outline.as_ref(), Self::STROKE, [255, 255, 255])
    }

    pub fn backing(&self) -> Option<([u8; 3], f64)> {
        if self
            .background
            .as_ref()
            .is_some_and(SubtitleBackground::is_off)
        {
            return None;
        }
        let (ink, opacity) = self.background.as_ref().map_or(([0, 0, 0], None), |b| {
            (paint(Some(&b.color), [0, 0, 0]), b.opacity)
        });
        let opacity = opacity.unwrap_or(Self::BOX_OPACITY);
        (opacity > 0.0).then_some((ink, opacity))
    }

    pub fn inset(&self) -> f64 {
        self.margin.unwrap_or(0.05)
    }

    pub fn wrap_width(&self, picture_width: f64, picture_height: f64) -> f64 {
        (picture_width * (1.0 - 2.0 * self.inset())).max(self.text_fraction() * picture_height)
    }

    pub fn anchor(&self, place: Place) -> (f64, f64) {
        let (at, above) = match (self.margin, place) {
            (Some(m), Place::Top) => (m, 0.0),
            (Some(m), Place::Bottom) => (1.0 - m, 1.0),
            (_, Place::Middle) => (0.5, 0.5),
            (None, Place::Top) => (0.2, 0.5),
            (None, Place::Bottom) => (0.8, 0.5),
        };
        (at, self.anchor.map_or(above, |a| a.fractions()[1]))
    }

    pub fn anchor_across(&self) -> f64 {
        self.anchor.map_or(0.5, |a| a.fractions()[0])
    }

    pub fn anchor_in(&self, place: Place) -> TitleAnchor {
        TitleAnchor::at([self.anchor_across(), self.anchor(place).1])
    }

    pub fn usual_position(&self, place: Place) -> [f64; 2] {
        [0.5, self.anchor(place).0]
    }

    pub fn block_top(&self, place: Place, picture_height: f64, lines: f64) -> f64 {
        let (at, above) = self.anchor(place);
        picture_height * at - lines * above
    }

    pub fn block_box(
        &self,
        place: Place,
        (picture_w, picture_h): (f64, f64),
        (wrap, widest): (f64, f64),
        lines: f64,
    ) -> (f64, f64) {
        let (at, above) = self.anchor(place);
        let [x, y] = self.position.unwrap_or([0.5, at]);
        let lined = match self.line_align() {
            SubtitleAlign::Left => 0.0,
            SubtitleAlign::Center => 0.5,
            SubtitleAlign::Right => 1.0,
        };
        let point = lined * (wrap - widest) + self.anchor_across() * widest;
        (picture_w * x - point, picture_h * y - lines * above)
    }
}

fn paint(hex: Option<&str>, usual: [u8; 3]) -> [u8; 3] {
    hex.and_then(crate::subtitles::rgb).unwrap_or(usual)
}

fn stroke_of(o: Option<&SubtitleOutline>, usual: f64, ink: [u8; 3]) -> Option<TextStroke> {
    let width = o.and_then(|o| o.size).unwrap_or(usual);
    (width > 0.0).then(|| TextStroke {
        ink: paint(o.and_then(|o| o.color.as_deref()), ink),
        width,
        outside: o.and_then(|o| o.outside).unwrap_or(false),
    })
}

fn backing_of(b: Option<&SubtitleBackground>) -> Option<([u8; 3], f64)> {
    let b = b.filter(|b| !b.is_off())?;
    Some((
        paint(Some(&b.color), [0, 0, 0]),
        b.opacity.unwrap_or(Title::BOX_OPACITY),
    ))
}

/// A subtitle track: cues shown over the picture, one language or use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleTrack {
    /// `S<N>`, by place: S1 is the one nearest the video.
    pub id: String,
    /// A name shown in the track header and used in exported file names;
    /// `Subtitle N` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its language, as a code such as `en` or `pt-BR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Shown in the viewer. One subtitle track at a time is.
    pub shown: bool,
    /// Its destination control (ST1, ST2, …) is on. A paste of cues uses it.
    /// Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub destination: bool,
    pub locked: bool,
    /// How it looks burned in and in an IMSC1 file.
    #[serde(default, skip_serializing_if = "SubtitleStyle::is_empty")]
    pub style: SubtitleStyle,
    /// Sorted by `start`; cues may overlap.
    pub cues: SharedVec<Cue>,
}

/// One word of a cue. `at` is left out when the word has no start frame.
/// `style` is left out when the word keeps the cue's style. A field left
/// out of `style` keeps the cue's style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct CueWord {
    /// The frame it starts on, counted from the cue's start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// Its own style. The whole value is left out when it keeps the cue's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SubtitleStyle>,
}

impl CueWord {
    pub fn at(frame: i64) -> Self {
        Self {
            at: Some(frame),
            style: None,
        }
    }

    pub fn from_times(times: &[i64]) -> Vec<Self> {
        times.iter().copied().map(Self::at).collect()
    }
}

/// A cue with the subtitle track it is on: what `edit.copy` returns for
/// cues and `edit.paste` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackCue {
    pub track: String,
    #[serde(flatten)]
    pub cue: Cue,
}

/// One subtitle: its text over a span of the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cue {
    /// `q<N>`, never reused.
    pub id: String,
    pub start: i64,
    /// Frames, at least one.
    pub duration: i64,
    /// Its lines, separated by `\n`. `<i>`, `<b>`, `<u>` and `<font
    /// color="#rrggbb">` mark italic, bold, underlined and colored words.
    pub text: String,
    /// Where it shows on the picture: the bottom unless set.
    #[serde(default, skip_serializing_if = "Place::is_bottom")]
    pub place: Place,
    /// Its words, in order. Left out when no word has a start frame or a
    /// style. A word with no `at` has no start frame. A word with no
    /// `style` keeps the cue's style.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<CueWord>,
    /// The person saying it, as `speakers.list` gives them. Create
    /// Subtitles from Audio sets it when it tells the speakers apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// Its own color, `#rrggbb`, instead of its speaker's, painted as the
    /// track's `speaker_color` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its own style. A field left out keeps the track's style. The whole
    /// value is left out when the cue keeps the track's style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SubtitleStyle>,
    /// How its picture goes over the frame: position, zoom, rotation, pitch,
    /// yaw, crop and opacity, with their keyframes. The picture is as large
    /// as the frame. Keyframes count frames from the cue's start, and can be
    /// before or after the cue. The whole value is left out when nothing is
    /// changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Shared<Picture>>,
}

/// Where a cue shows on the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Bottom,
    Middle,
    Top,
}

impl Place {
    pub fn is_bottom(&self) -> bool {
        *self == Self::Bottom
    }
}

impl Cue {
    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn has_times(&self) -> bool {
        self.words.iter().any(|w| w.at.is_some())
    }

    pub fn times(&self) -> Vec<i64> {
        if self.has_times() {
            self.words.iter().map(|w| w.at.unwrap_or(0)).collect()
        } else {
            Vec::new()
        }
    }

    pub fn as_clip(&self) -> Clip {
        Clip {
            id: self.id.clone(),
            media: String::new(),
            start: self.start,
            duration: self.duration,
            source_in: 0,
            phase: 0.0,
            video: true,
            audio: None,
            enabled: true,
            name: Some(crate::subtitles::plain(&self.text).replace('\n', " ")),
            effects: None,
            generator: None,
            title: None,
            adjustment: false,
            picture: self.picture.clone(),
            compound: None,
            speed: None,
            retime: ClipRetime::Project,
            color: None,
            render_cache: ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
        }
    }

    pub fn move_keys(&mut self, by: i64) {
        if let Some(picture) = self.picture.as_mut() {
            picture.retarget(|f| f + by);
        }
    }
}

impl SubtitleTrack {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            language: None,
            shown: false,
            destination: true,
            locked: false,
            style: SubtitleStyle::default(),
            cues: SharedVec::new(),
        }
    }

    pub fn display_name(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("Subtitle {}", self.id.trim_start_matches('S')),
        }
    }

    pub fn sort(&mut self) {
        self.cues.sort_by_key(|c| (c.start, c.end()));
    }
}

/// Counters for new ids.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NextIds {
    pub media: u64,
    pub clip: u64,
    pub marker: u64,
    pub transition: u64,
    #[serde(default = "first_id")]
    pub cue: u64,
    pub group: u64,
    pub timeline: u64,
    pub still: u64,
    pub shared: u64,
    pub album: u64,
    pub color_group: u64,
}

fn first_id() -> u64 {
    1
}

impl Project {
    pub fn new(settings: Settings) -> Self {
        Self {
            rev: 0,
            edited: None,
            settings,
            media: SharedVec::new(),
            tracks: Self::fresh_tracks(),
            compounds: SharedVec::new(),
            nested: SharedVec::new(),
            compound_path: Vec::new(),
            marks: Marks::default(),
            tape_marks: TapeMarks::default(),
            markers: Vec::new(),
            subtitles: SharedVec::new(),
            timelines: SharedVec::new(),
            recent: Vec::new(),
            next_id: NextIds {
                media: 1,
                clip: 1,
                marker: 1,
                transition: 1,
                cue: 1,
                group: 1,
                timeline: 1,
                still: 1,
                shared: 1,
                album: 2,
                color_group: 1,
            },
            bins: Vec::new(),
            groups: Vec::new(),
            speakers: Default::default(),
            queue: Vec::new(),
            stills: Vec::new(),
            shared_nodes: Vec::new(),
            albums: vec![Album {
                id: "a1".into(),
                name: "Stills 1".into(),
            }],
            color_groups: Vec::new(),
            memories: Vec::new(),
        }
    }

    pub fn fresh_tracks() -> SharedVec<Track> {
        vec![Track::new("V1", TrackKind::Video)].into()
    }

    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &self.subtitles,
        }
    }

    pub fn checked_out_timeline(&self) -> Option<&str> {
        self.compound_path
            .is_empty()
            .then(|| self.open_id())
            .flatten()
    }

    pub fn checked_out_compound(&self) -> Option<&str> {
        self.compound_path.last().map(|c| c.compound.as_str())
    }

    pub fn open_compound(&self) -> Option<&Compound> {
        self.checked_out_compound().and_then(|id| self.compound(id))
    }

    pub fn compound(&self, id: &str) -> Option<&Compound> {
        (self.compounds.iter())
            .chain(self.nested.iter())
            .find(|k| k.id == id)
    }

    pub fn compound_mut(&mut self, id: &str) -> Option<&mut Compound> {
        self.compounds.iter_mut().find(|k| k.id == id)
    }

    pub fn pool_compounds(&self) -> impl Iterator<Item = &Compound> {
        self.compounds.iter().filter(|k| !k.removed)
    }

    pub fn pooled_compound(&self, id: &str) -> Option<&Compound> {
        self.pool_compounds().find(|k| k.id == id)
    }

    pub fn source_compound(&self, id: &str) -> Option<&Compound> {
        self.compound(id).filter(|k| !k.removed)
    }

    pub fn clip_compound(&self, c: &Clip) -> Option<&Compound> {
        c.compound.as_deref().and_then(|id| self.compound(id))
    }

    pub fn clip_name(&self, c: &Clip) -> Option<String> {
        c.name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| c.adjustment.then(|| Clip::ADJUSTMENT_CLIP.to_string()))
            .or_else(|| self.clip_compound(c).map(|k| self.compound_clip_name(k, c)))
            .or_else(|| self.media(&c.media).map(|m| m.name.clone()))
    }

    fn compound_clip_name(&self, k: &Compound, c: &Clip) -> String {
        if k.multicam
            && !c.video
            && matches!(
                k.multicam_audio,
                MulticamAudio::Adaptive | MulticamAudio::All
            )
        {
            return k.name.clone();
        }
        let angle = self
            .compound_tracks(k)
            .iter()
            .find(|t| crate::ops::compound::plays_track(k, c, t) && c.angle.is_some())
            .map(|t| t.name.clone().unwrap_or_else(|| t.id.clone()));
        match angle.filter(|_| k.multicam) {
            Some(angle) => format!("{} - {angle}", k.name),
            None => k.name.clone(),
        }
    }

    pub fn compound_frames(&self, k: &Compound) -> i64 {
        if k.fps == self.fps() {
            k.frames
        } else {
            rescale(k.frames, k.fps, self.fps())
        }
    }

    pub fn compound_sheet<'a>(&'a self, k: &'a Compound) -> Sheet<'a> {
        let id = Some(k.id.as_str());
        match (
            self.checked_out_compound() == id,
            self.checked_out_timeline() == id,
        ) {
            (true, _) => self.sheet(),
            (false, true) => Sheet {
                marks: &k.marks,
                subtitles: &[],
                ..self.sheet()
            },
            (false, false) => k.sheet(),
        }
    }

    pub fn compound_tracks<'a>(&'a self, k: &'a Compound) -> &'a [Track] {
        self.compound_sheet(k).tracks
    }

    pub fn sheet_key(&self) -> Option<String> {
        if self.compound_path.is_empty() {
            return self.open_id().map(str::to_string);
        }
        let mut key = self.open_id().unwrap_or_default().to_string();
        key.push_str("::");
        for (i, c) in self.compound_path.iter().enumerate() {
            if i > 0 {
                key.push('/');
            }
            key.push_str(&c.target.key());
        }
        Some(key)
    }

    pub fn sheets(&self) -> impl Iterator<Item = (&Timeline, Sheet<'_>)> {
        let open = self.checked_out_timeline();
        self.timelines
            .iter()
            .map(move |t| match Some(t.id.as_str()) == open {
                true => (t, self.sheet()),
                false => (t, t.sheet()),
            })
    }

    pub fn open_id(&self) -> Option<&str> {
        self.recent.first().map(String::as_str)
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        let id = self.open_id()?;
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_mut(&mut self) -> Option<&mut Timeline> {
        let id = self.recent.first()?;
        self.timelines.iter_mut().find(|t| t.id == *id)
    }

    pub fn find_timeline(&self, id: &str) -> Option<&Timeline> {
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn whole_timeline(&self, id: &str) -> Option<Timeline> {
        let t = self.find_timeline(id)?;
        Some(match self.checked_out_timeline() == Some(id) {
            true => Timeline {
                tracks: self.tracks.clone(),
                marks: self.marks.clone(),
                markers: self.markers.clone(),
                subtitles: self.subtitles.clone(),
                ..t.clone()
            },
            false => t.clone(),
        })
    }

    pub fn has_sheet(&self) -> bool {
        self.tracks.iter().any(|t| !t.clips.is_empty())
            || self.subtitles.iter().any(|t| !t.cues.is_empty())
    }

    pub fn is_fresh_sheet(&self) -> bool {
        self.tracks == Self::fresh_tracks()
            && self.marks.is_empty()
            && self.markers.is_empty()
            && self.subtitles.is_empty()
    }

    pub fn keep_sheet(&mut self) {
        let t = self.new_timeline(self.next_timeline_name(), String::new());
        self.adopt_sheet(t);
        if self.tracks_of(TrackKind::Audio).is_empty() {
            self.tracks
                .push(Track::new("A1".to_string(), TrackKind::Audio));
        }
    }

    pub fn check_in(&mut self) {
        use std::mem::{replace, take};
        let tracks = replace(&mut self.tracks, Self::fresh_tracks());
        let (marks, markers, subtitles) = (
            take(&mut self.marks),
            take(&mut self.markers),
            take(&mut self.subtitles),
        );
        if let Some(cid) = self.checked_out_compound().map(str::to_string)
            && let Some(k) = self.compound_mut(&cid)
        {
            (k.tracks, k.marks, k.markers) = (tracks, marks, markers);
        } else if let Some(t) = self.timeline_mut() {
            (t.tracks, t.marks, t.markers, t.subtitles) = (tracks, marks, markers, subtitles);
        }
    }

    pub fn check_out(&mut self) {
        use std::mem::take;
        let cid = self.checked_out_compound().map(str::to_string);
        let body = if let Some(k) = cid.as_deref().and_then(|id| self.compound_mut(id)) {
            Some((
                take(&mut k.tracks),
                take(&mut k.marks),
                take(&mut k.markers),
                SharedVec::new(),
            ))
        } else {
            self.timeline_mut().map(|t| {
                (
                    take(&mut t.tracks),
                    take(&mut t.marks),
                    take(&mut t.markers),
                    take(&mut t.subtitles),
                )
            })
        };
        (self.tracks, self.marks, self.markers, self.subtitles) = body.unwrap_or_else(|| {
            (
                Self::fresh_tracks(),
                Marks::default(),
                Vec::new(),
                SharedVec::new(),
            )
        });
    }

    pub fn adopt_sheet(&mut self, t: Timeline) {
        debug_assert!(self.timelines.is_empty());
        self.recent.insert(0, t.id.clone());
        self.timelines.push(Timeline {
            tracks: SharedVec::new(),
            ..t
        });
    }

    pub fn set_open_fps(&mut self, fps: Rational) {
        if let Some(id) = self.checked_out_compound().map(str::to_owned)
            && let Some(k) = self.compound_mut(&id)
        {
            k.fps = fps;
            return;
        }
        let mut f = self.format();
        f.fps = fps;
        f.drop_frame &= fps.has_drop_frame();
        match self.timeline_mut() {
            Some(t) => t.own = Some(f),
            None => self.settings.set_fps(fps),
        }
    }

    pub fn set_open_size(&mut self, (width, height): (u32, u32)) {
        let mut f = self.format();
        (f.width, f.height) = (width, height);
        match self.timeline_mut() {
            Some(t) => t.own = Some(f),
            None => {
                self.settings.width = width;
                self.settings.height = height;
            }
        }
    }

    pub fn flat_settings(&self) -> Settings {
        let f = self.format();
        Settings {
            fps: f.fps,
            width: f.width,
            height: f.height,
            drop_frame: f.drop_frame,
            timeline_colors: f.timeline_colors,
            output_colors: f.output_colors,
            scaling: f.scaling,
            resize_filter: f.resize_filter,
            ..self.settings.clone()
        }
    }

    pub fn take_timelines(&mut self) -> SharedVec<Timeline> {
        self.check_in();
        std::mem::take(&mut self.timelines)
    }

    pub fn put_timelines(&mut self, timelines: SharedVec<Timeline>) {
        self.timelines = timelines;
        self.check_out();
    }

    pub fn take_sheets(&mut self) -> (SharedVec<Timeline>, SharedVec<Compound>) {
        self.check_in();
        (
            std::mem::take(&mut self.timelines),
            std::mem::take(&mut self.compounds),
        )
    }

    pub fn put_sheets(&mut self, timelines: SharedVec<Timeline>, compounds: SharedVec<Compound>) {
        self.timelines = timelines;
        self.compounds = compounds;
        self.check_out();
    }

    pub fn open_timeline(&mut self, id: &str) -> crate::error::Result<()> {
        if self.find_timeline(id).is_none() {
            return Err(crate::error::Error::not_found(format!("no timeline {id}")));
        }
        if self.checked_out_timeline() == Some(id) {
            return Ok(());
        }
        self.check_in();
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.check_out();
        Ok(())
    }

    pub fn add_timeline(&mut self, t: Timeline) {
        self.check_in();
        self.recent.insert(0, t.id.clone());
        self.timelines.push(t);
        self.check_out();
    }

    pub fn new_timeline(&mut self, name: String, bin: String) -> Timeline {
        let id = format!("t{}", self.next_id.timeline);
        self.next_id.timeline += 1;
        Timeline {
            id,
            name,
            bin,
            start_tc: self.settings.first_hour(),
            own: None,
            grade: None,
            render: RenderRange::Entire,
            clip_filter: ClipFilter::All,
            buses: None,
            monitor: None,
            vcas: Vec::new(),
            automation: false,
            nested_end: None,
            tracks: Self::fresh_tracks(),
            marks: Marks::default(),
            markers: Vec::new(),
            subtitles: SharedVec::new(),
        }
    }

    pub fn next_timeline_name(&self) -> String {
        let used = |n: usize| {
            let name = format!("Timeline {n}");
            self.timelines.iter().any(|t| t.name == name)
        };
        let n = (self.timelines.len() + 1..)
            .find(|&n| !used(n))
            .expect("a free number");
        format!("Timeline {n}")
    }

    pub fn format(&self) -> TimelineSettings {
        let mut f = self
            .timeline()
            .and_then(|t| t.own)
            .unwrap_or_else(|| TimelineSettings::of(&self.settings));
        if let Some(k) = self.open_compound() {
            f.fps = k.fps;
            f.drop_frame = k.counts_drop_frame();
        }
        f
    }

    pub fn fps(&self) -> Rational {
        self.format().fps
    }

    pub fn width(&self) -> u32 {
        self.format().width
    }

    pub fn height(&self) -> u32 {
        self.format().height
    }

    pub fn frame_size(&self) -> [f64; 2] {
        [self.width(), self.height()].map(f64::from)
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.format().counts_drop_frame()
    }

    pub fn timeline_colors(&self) -> TimelineColors {
        self.format().timeline_colors
    }

    pub fn output_colors(&self) -> OutputColors {
        self.format().output_colors
    }

    pub fn scaling(&self) -> Scaling {
        self.format().scaling
    }

    pub fn resize_filter(&self) -> ResizeFilter {
        self.format().resize_filter
    }

    pub fn start_tc(&self) -> i64 {
        if let Some(k) = self.open_compound() {
            return k.start_tc;
        }
        self.timeline()
            .map_or_else(|| self.settings.first_hour(), |t| t.start_tc)
    }

    pub fn buses(&self) -> Cow<'_, [Bus]> {
        let own = match self.compound_path.is_empty() {
            true => self.timeline().and_then(|t| t.buses.as_deref()),
            false => None,
        };
        match own {
            Some(b) => Cow::Borrowed(b),
            None => Cow::Owned(vec![Bus::first()]),
        }
    }

    pub fn bus(&self, id: &str) -> Option<Bus> {
        let buses = self.buses();
        Bus::position(&buses, id).map(|i| buses[i].clone())
    }

    pub fn stored_bus(&self, id: &str) -> Option<&Bus> {
        if !self.compound_path.is_empty() {
            return None;
        }
        let buses = self.timeline()?.buses.as_deref()?;
        Bus::position(buses, id).map(|i| &buses[i])
    }

    pub fn monitor(&self) -> usize {
        let id = match self.compound_path.is_empty() {
            true => self.timeline().and_then(|t| t.monitor.as_deref()),
            false => None,
        };
        id.and_then(|id| Bus::position(&self.buses(), id))
            .unwrap_or(0)
    }

    pub fn monitor_track(&self) -> Option<&str> {
        if !self.compound_path.is_empty() {
            return None;
        }
        let id = self.timeline()?.monitor.as_deref()?;
        self.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && t.monitor && t.id == id)
            .map(|t| t.id.as_str())
    }

    pub fn buses_mut(&mut self) -> crate::error::Result<&mut Vec<Bus>> {
        if !self.compound_path.is_empty() {
            return Err(crate::error::Error::invalid(
                "close the open compound clip first: the buses are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            crate::error::Error::invalid("the project has no timeline: make one with timeline.new")
        })?;
        Ok(t.buses.get_or_insert_with(|| vec![Bus::first()]))
    }

    pub fn timeline_grade(&self) -> Option<&Grade> {
        if !self.compound_path.is_empty() {
            return None;
        }
        self.timeline().and_then(|t| t.grade.as_ref())
    }

    pub fn set_start_tc(&mut self, frames: i64) {
        if let Some(cid) = self.checked_out_compound().map(str::to_string) {
            if let Some(k) = self.compound_mut(&cid) {
                k.start_tc = frames;
            }
            return;
        }
        if let Some(t) = self.timeline_mut() {
            t.start_tc = frames;
        }
    }

    pub fn timecode(&self, frame: i64) -> String {
        let f = self.format();
        format_timecode(frame, f.fps, self.start_tc(), f.counts_drop_frame())
    }

    pub fn length_timecode(&self, frames: i64) -> String {
        let f = self.format();
        format_timecode(frames, f.fps, 0, f.counts_drop_frame())
    }

    pub fn group(&self, id: &str) -> Option<&SyncGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn group_of(&self, media: &str) -> Option<&SyncGroup> {
        self.groups
            .iter()
            .rev()
            .find(|g| g.clips().any(|c| c.media == media))
    }

    pub fn shown_clip(&self, playhead: i64) -> Option<&Clip> {
        for ti in self.tracks_of(TrackKind::Video).into_iter().rev() {
            let track = &self.tracks[ti];
            if !track.video_enabled {
                continue;
            }
            let Some(ci) = track.clip_at(playhead) else {
                continue;
            };
            let clip = &track.clips[ci];
            if clip.enabled && clip.video && !clip.is_block() {
                return Some(clip);
            }
        }
        None
    }

    pub fn track_index(&self, id: &str) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn tracks_of(&self, kind: TrackKind) -> Vec<usize> {
        (0..self.tracks.len())
            .filter(|&i| self.tracks[i].kind == kind)
            .collect()
    }

    pub fn any_solo(&self) -> bool {
        (self.tracks.iter()).any(|t| t.solo || self.vca_level(t.vca.as_deref()).solo)
    }

    pub fn vcas(&self) -> &[Vca] {
        match self.compound_path.is_empty() {
            true => self.timeline().map_or(&[][..], |t| t.vcas.as_slice()),
            false => &[],
        }
    }

    pub fn vcas_mut(&mut self) -> crate::error::Result<&mut Vec<Vca>> {
        if !self.compound_path.is_empty() {
            return Err(crate::error::Error::invalid(
                "close the open compound clip first: the VCAs are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            crate::error::Error::invalid("the project has no timeline: make one with timeline.new")
        })?;
        Ok(&mut t.vcas)
    }

    pub fn vca_level(&self, on: Option<&str>) -> VcaLevel {
        VcaLevel::of(self.vcas(), on)
    }

    pub fn fader_db(&self, t: &Track) -> f64 {
        t.volume_db + self.vca_level(t.vca.as_deref()).volume_db
    }

    pub fn in_mix(&self, t: &Track, any_solo: bool) -> bool {
        t.in_mix(
            self.held_muted(t),
            self.vca_level(t.vca.as_deref()),
            any_solo,
        )
    }

    pub fn automation_on(&self) -> bool {
        self.timeline().is_some_and(|t| t.automation)
    }

    pub fn followed<'a>(&self, t: &'a Track) -> &'a crate::automation::Automation {
        static NONE: crate::automation::Automation = crate::automation::Automation::NONE;
        match self.automation_on() {
            true => &t.automation,
            false => &NONE,
        }
    }

    pub fn held_muted(&self, t: &Track) -> bool {
        t.muted && self.followed(t).mute.is_empty()
    }

    pub fn audible(&self, t: &Track, any_solo: bool) -> bool {
        self.in_mix(t, any_solo) && !self.fader_silent(t)
    }

    pub fn fader_db_at(&self, t: &Track, frame: f64) -> f64 {
        let own = self.followed(t).at(crate::automation::Param::Fader, frame);
        own.unwrap_or(t.volume_db) + self.vca_level(t.vca.as_deref()).volume_db
    }

    pub fn audible_at(&self, t: &Track, any_solo: bool, frame: f64) -> bool {
        let muted = self.followed(t).at(crate::automation::Param::Mute, frame) == Some(1.0);
        self.in_mix(t, any_solo)
            && !muted
            && !crate::validate::fader_silent(self.fader_db_at(t, frame))
    }

    pub fn fader_silent(&self, t: &Track) -> bool {
        let vca = self.vca_level(t.vca.as_deref()).volume_db;
        match self.followed(t).fader.is_empty() {
            true => crate::validate::fader_silent(t.volume_db + vca),
            false => crate::validate::fader_silent(vca),
        }
    }

    pub fn bus_db(&self, b: &Bus) -> f64 {
        b.volume_db + self.vca_level(b.vca.as_deref()).volume_db
    }

    pub fn bus_muted(&self, b: &Bus) -> bool {
        b.muted || self.vca_level(b.vca.as_deref()).muted
    }

    pub fn bus_heard(&self, b: &Bus) -> bool {
        !self.bus_muted(b) && !crate::validate::fader_silent(self.bus_db(b))
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: &str) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    pub fn media(&self, id: &str) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
    }

    pub fn pool_media(&self) -> impl Iterator<Item = &Media> {
        self.media.iter().filter(|m| !m.removed)
    }

    pub fn pooled(&self, id: &str) -> Option<&Media> {
        self.media(id).filter(|m| !m.removed)
    }

    pub fn clip_mattes_kept(&self, of: &str) -> Option<&Media> {
        (self.media.iter()).find(|m| m.matte.as_ref().and_then(|x| x.of.as_deref()) == Some(of))
    }

    pub fn clip_mattes<'a>(&'a self, of: &'a str) -> impl Iterator<Item = &'a Media> {
        self.pool_media()
            .filter(move |m| m.matte.as_ref().and_then(|x| x.of.as_deref()) == Some(of))
    }

    pub fn offline_in<'a>(&'a self, clips: impl IntoIterator<Item = &'a Clip>) -> Vec<&'a Media> {
        let gone: Vec<&Media> = self.media.iter().filter(|m| m.removed).collect();
        let mut out: Vec<&Media> = Vec::new();
        for c in clips {
            for m in gone.iter().filter(|m| self.clip_uses(c, &m.id)) {
                if !out.iter().any(|o| o.id == m.id) {
                    out.push(m);
                }
            }
        }
        out
    }

    fn clip_uses_inner<'a>(
        &'a self,
        c: &'a Clip,
        media: &str,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if c.media == media || c.take_sources().any(|s| s.media == media) {
            return true;
        }
        c.compound_refs()
            .any(|id| self.compound_holds_inner(id, media, seen))
    }

    fn compound_holds_inner<'a>(
        &'a self,
        id: &'a str,
        media: &str,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if !seen.insert(id) {
            return false;
        }
        let Some(k) = self.compound(id) else {
            return false;
        };
        self.compound_tracks(k)
            .iter()
            .flat_map(|t| &t.clips)
            .any(|c| self.clip_uses_inner(c, media, seen))
    }

    pub fn clip_uses(&self, c: &Clip, media: &str) -> bool {
        self.clip_uses_inner(c, media, &mut HashSet::new())
    }

    pub fn compound_holds_media(&self, compound_id: &str, media: &str) -> bool {
        self.compound_holds_inner(compound_id, media, &mut HashSet::new())
    }

    pub fn is_compound_used(&self, compound_id: &str) -> bool {
        let open_tl = self.checked_out_timeline();
        let open_k = self.checked_out_compound();
        let holds = |ts: &[Track]| {
            ts.iter()
                .flat_map(|t| t.every_clip())
                .any(|c| c.compound_refs().any(|k| k == compound_id))
        };
        self.compound_path
            .iter()
            .any(|oc| oc.compound == compound_id)
            || holds(&self.tracks)
            || self
                .timelines
                .iter()
                .filter(|t| Some(t.id.as_str()) != open_tl)
                .any(|t| holds(&t.tracks))
            || self
                .compounds
                .iter()
                .filter(|k| k.id != compound_id && Some(k.id.as_str()) != open_k)
                .any(|k| holds(&k.tracks))
    }

    pub fn is_used(&self, media: &str) -> bool {
        self.clips_using(media).next().is_some()
            || self
                .compounds
                .iter()
                .any(|k| self.compound_holds_media(&k.id, media))
            || self.timelines_using(media).next().is_some()
    }

    pub fn timelines_using<'a>(&'a self, media: &'a str) -> impl Iterator<Item = &'a Timeline> {
        let open = self.checked_out_timeline();
        (self.timelines.iter())
            .filter(move |t| Some(t.id.as_str()) != open)
            .filter(move |t| {
                (t.tracks.iter().flat_map(|t| t.every_clip())).any(|c| self.clip_uses(c, media))
            })
    }

    pub fn pool(&self) -> HashMap<&str, &Media> {
        self.media.iter().map(|m| (m.id.as_str(), m)).collect()
    }

    pub fn clips_using<'a>(&'a self, media: &'a str) -> impl Iterator<Item = &'a Clip> {
        self.tracks
            .iter()
            .flat_map(|t| t.every_clip())
            .filter(move |c| self.clip_uses(c, media))
    }

    pub fn find_clip(&self, id: &str) -> Option<(usize, usize)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.clips.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
    }

    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.find_clip(id).map(|(t, c)| &self.tracks[t].clips[c])
    }

    pub fn any_clip(&self, id: &str) -> Option<&Clip> {
        self.clip(id).or_else(|| {
            (self.tracks.iter()).find_map(|t| t.layer_of(id).map(|(k, ci)| &t.layers[k][ci]))
        })
    }

    pub fn tied(&self, id: &str) -> Vec<String> {
        let Some(c) = self.clip(id) else {
            return Vec::new();
        };
        if c.link.is_none() {
            return Vec::new();
        }
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|o| o.id != id && o.tied_with(c))
            .map(|o| o.id.clone())
            .collect()
    }

    pub fn free_link(&self) -> u32 {
        self.tracks
            .iter()
            .flat_map(Track::every_clip)
            .filter_map(|c| c.link)
            .max()
            .map_or(1, |n| n + 1)
    }

    pub fn clip_color<'a>(&'a self, c: &'a Clip) -> Option<&'a str> {
        c.shown_color(self.media(&c.media))
    }

    pub fn end(&self) -> i64 {
        self.sheet().end()
    }

    pub fn media_frames(&self, media: &Media) -> i64 {
        self.frames_of(media, self.fps())
    }

    pub fn subclip_span(&self, media: &Media) -> Option<(i64, i64)> {
        Some(media.subclip?.at(media.rate(self.settings.fps)))
    }

    pub fn file_frames(&self, media: &Media) -> i64 {
        self.frames_in(file_secs(media))
    }

    pub fn clip_frames(&self, media: &Media) -> i64 {
        match self.subclip_span(media) {
            Some((a, b)) => b - a,
            None => self.whole_clip_frames(media),
        }
    }

    pub fn frames_of(&self, media: &Media, fps: Rational) -> i64 {
        if fps == media.rate(self.settings.fps) {
            return self.clip_frames(media);
        }
        frames_at(clip_secs(media), fps)
    }

    pub fn whole_clip_frames(&self, media: &Media) -> i64 {
        frames_at(file_secs(media), media.rate(self.settings.fps))
    }

    pub fn on_timeline(&self, media: &Media, range: (i64, i64)) -> ((i64, i64), f64) {
        self.on_rate(media, range, self.fps())
    }

    pub fn on_rate(&self, media: &Media, (a, b): (i64, i64), fps: Rational) -> ((i64, i64), f64) {
        let per = fps.over(media.rate(self.settings.fps));
        let (num, den) = (per.num(), per.den());
        let start = a * num;
        let first = start.div_euclid(den);
        let frames = ((b - a) * num).div_euclid(den);
        (
            (first, first + frames),
            start.rem_euclid(den) as f64 / den as f64,
        )
    }

    pub fn clip_rate(&self, media: &Media) -> (Rational, bool) {
        let rate = media.rate(self.settings.fps);
        let drop = match media.info.timecode.as_ref().filter(|t| t.rate == rate) {
            Some(t) => t.drop_frame,
            None => self.settings.drop_frame,
        };
        (rate, drop && rate.has_drop_frame())
    }

    pub fn clip_timecode(&self, media: &Media, frames: i64) -> String {
        let (rate, drop) = self.clip_rate(media);
        format_timecode(frames, rate, 0, drop)
    }

    pub fn marked_frames(&self, media: &Media) -> (i64, i64) {
        self.marks_at(media, self.fps())
    }

    pub fn marks_at(&self, media: &Media, fps: Rational) -> (i64, i64) {
        let frames = self.frames_of(media, fps);
        let i = media.marks.mark_in.unwrap_or(0);
        let ((a, b), _) = self.on_rate(media, (i, media.marks.mark_out.unwrap_or(i)), fps);
        match media.marks.mark_out {
            Some(_) => (a, b.min(frames)),
            None => (a, frames),
        }
    }

    pub fn left_out_frames(&self, media: &Media, phase: f64) -> Vec<(i64, i64)> {
        let per = self.fps().over(media.rate(self.settings.fps));
        let slack = crate::render::grid_slack(per);
        let at = |x: i64| (x as f64 * per.as_f64() - phase - slack).ceil() as i64;
        (media.left_out.iter())
            .map(|&(x, y)| (at(x), at(y)))
            .filter(|(a, b)| b > a)
            .collect()
    }

    pub fn clip_span(&self, media: &Media, (a, b): (i64, i64)) -> (i64, i64) {
        let at = |k: i64| self.clip_frame_at(media, k as f64);
        (at(a), if b > a { at(b - 1) + 1 } else { at(a) })
    }

    pub fn tape_frame(&self, media: &Media, frame: i64) -> i64 {
        let per = self.fps().over(media.rate(self.settings.fps));
        let n = frame * per.num();
        n.div_euclid(per.den()) + i64::from(n.rem_euclid(per.den()) != 0)
    }

    pub fn clip_frame_at(&self, media: &Media, source: f64) -> i64 {
        let per = media.rate(self.settings.fps).over(self.fps());
        crate::render::shown_frame(per, source)
    }

    pub fn marker(&self, id: &str) -> Option<&Marker> {
        self.markers
            .iter()
            .chain(self.media.iter().flat_map(|m| &m.markers))
            .chain(
                self.tracks
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .flat_map(|c| &c.markers),
            )
            .find(|k| k.id == id)
    }

    pub fn media_limit(&self, media: &Media) -> i64 {
        if media.is_still() {
            self.frames_in(STILL_LIMIT_SECS)
        } else {
            self.media_frames(media)
        }
    }

    pub fn clip_limit(&self, media: &Media) -> i64 {
        if media.is_still() {
            self.frames_in(STILL_LIMIT_SECS)
        } else {
            self.clip_frames(media)
        }
    }

    pub fn media_range(&self, media: &Media, c: &Clip) -> Range<i64> {
        let frames = self.media_limit(media);
        if !media.is_still() {
            return 0..frames;
        }
        let (lo, hi) = c.shown();
        let slack = frames - (hi - lo);
        lo - slack..hi + slack
    }

    pub fn source_range(&self, c: &Clip) -> Option<Range<i64>> {
        if let Some(cid) = &c.compound {
            return self.compound(cid).map(|k| 0..self.compound_frames(k));
        }
        if c.is_generator() {
            return None;
        }
        self.media(&c.media).map(|m| self.media_range(m, c))
    }

    pub fn handles(&self, c: &Clip) -> (i64, i64) {
        let Some(have) = self.source_range(c) else {
            return (0, 0);
        };
        let most = have.end - have.start;
        (
            c.room(false, have.clone()).min(most),
            c.room(true, have).min(most),
        )
    }

    fn frames_in(&self, secs: f64) -> i64 {
        frames_at(secs, self.fps())
    }

    pub fn time_context(&self, playhead: Option<i64>) -> TimeContext {
        TimeContext {
            fps: self.fps(),
            start_tc: self.start_tc(),
            drop_frame: self.counts_drop_frame(),
            end: self.end(),
            mark_in: self.marks.mark_in,
            mark_out: self.marks.mark_out,
            playhead,
        }
    }

    pub fn alloc_compound_id(&mut self) -> String {
        let id = format!("k{}", self.next_id.clip);
        self.next_id.clip += 1;
        id
    }

    pub fn alloc_clip_id(&mut self) -> String {
        let id = format!("c{}", self.next_id.clip);
        self.next_id.clip += 1;
        id
    }

    pub fn alloc_media_id(&mut self) -> String {
        let id = format!("m{}", self.next_id.media);
        self.next_id.media += 1;
        id
    }

    pub fn new_group_id(&mut self) -> String {
        let id = format!("g{}", self.next_id.group);
        self.next_id.group += 1;
        id
    }

    pub fn alloc_marker_id(&mut self) -> String {
        let id = format!("k{}", self.next_id.marker);
        self.next_id.marker += 1;
        id
    }

    pub fn alloc_transition_id(&mut self) -> String {
        let id = format!("t{}", self.next_id.transition);
        self.next_id.transition += 1;
        id
    }

    pub fn alloc_cue_id(&mut self) -> String {
        let id = format!("q{}", self.next_id.cue);
        self.next_id.cue += 1;
        id
    }

    pub fn alloc_still_id(&mut self) -> String {
        let id = format!("s{}", self.next_id.still);
        self.next_id.still += 1;
        id
    }

    pub fn still(&self, id: &str) -> Option<&Still> {
        self.stills.iter().find(|s| s.id == id)
    }

    pub fn alloc_album_id(&mut self) -> String {
        let id = format!("a{}", self.next_id.album);
        self.next_id.album += 1;
        id
    }

    pub fn album(&self, id: &str) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn alloc_color_group_id(&mut self) -> String {
        let id = format!("cg{}", self.next_id.color_group);
        self.next_id.color_group += 1;
        id
    }

    pub fn color_group(&self, id: &str) -> Option<&ColorGroup> {
        self.color_groups.iter().find(|g| g.id == id)
    }

    pub fn color_group_mut(&mut self, id: &str) -> Option<&mut ColorGroup> {
        self.color_groups.iter_mut().find(|g| g.id == id)
    }

    pub fn memory(&self, slot: char) -> Option<&Memory> {
        self.memories.iter().find(|m| m.slot == slot)
    }

    pub fn subtitle_index(&self, id: &str) -> Option<usize> {
        self.subtitles.iter().position(|t| t.id == id)
    }

    pub fn subtitle_track(&self, id: &str) -> Option<&SubtitleTrack> {
        self.subtitles.iter().find(|t| t.id == id)
    }

    pub fn find_cue(&self, id: &str) -> Option<(usize, usize)> {
        self.subtitles
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.cues.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
    }

    pub fn cue(&self, id: &str) -> Option<&Cue> {
        self.find_cue(id).map(|(t, c)| &self.subtitles[t].cues[c])
    }

    pub fn key_holder(&self, id: &str) -> Option<Clip> {
        self.clip(id)
            .cloned()
            .or_else(|| self.cue(id).map(Cue::as_clip))
    }
}

impl Track {
    pub fn new(id: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id: id.into(),
            kind,
            clips: SharedVec::new(),
            layers: Vec::new(),
            locked: false,
            muted: false,
            solo: false,
            solo_safe: false,
            volume_db: 0.0,
            voice_isolation: None,
            dialogue_leveler: None,
            duck: None,
            inserts: Vec::new(),
            effects_in: true,
            effects_order: EffectsOrder::FxDyEq,
            trim_db: 0.0,
            polarity: false,
            dynamics: None,
            equalizer: None,
            pan: 0.0,
            pan_on: true,
            video_enabled: true,
            format: TrackFormat::Stereo,
            outputs: first_bus(),
            sends: Vec::new(),
            vca: None,
            automation: crate::automation::Automation::default(),
            automation_armed: false,
            name: None,
            sync_lock: true,
            auto_select: true,
            color: None,
            position_lock: false,
            transitions: Vec::new(),
            render_cache: true,
            monitor: false,
            adc: true,
        }
    }

    pub fn heard_pan(&self) -> f64 {
        if self.pan_on { self.pan } else { 0.0 }
    }

    pub fn number(&self) -> usize {
        self.id[1..].parse().unwrap_or(1)
    }

    pub fn has_sound(&self) -> bool {
        self.kind == TrackKind::Audio
    }

    pub fn in_mix(&self, muted: bool, vca: VcaLevel, any_solo: bool) -> bool {
        !(muted || vca.muted) && (self.solo || vca.solo || self.solo_safe || !any_solo)
    }

    pub fn clip_covering(&self, t: i64) -> Option<usize> {
        let i = self.clips.partition_point(|c| c.start <= t);
        (i > 0 && t < self.clips[i - 1].end()).then(|| i - 1)
    }

    pub fn end(&self) -> i64 {
        self.every_clip().map(Clip::end).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.iter().position(|c| c.start <= t && t < c.end())
    }

    pub fn edit_points(&self) -> Vec<i64> {
        let mut points: Vec<i64> = std::iter::once(0)
            .chain(self.clips.iter().flat_map(|c| [c.start, c.end()]))
            .collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    pub fn sort(&mut self) {
        self.clips.sort_by_key(|c| c.start);
    }

    pub fn every_clip(&self) -> impl Iterator<Item = &Clip> {
        self.clips
            .iter()
            .chain(self.layers.iter().flat_map(|l| l.iter()))
    }

    pub fn layer_of(&self, id: &str) -> Option<(usize, usize)> {
        self.layers
            .iter()
            .enumerate()
            .find_map(|(k, l)| l.iter().position(|c| c.id == id).map(|ci| (k, ci)))
    }
}

pub(crate) fn float_bits(v: f64) -> u64 {
    (v + 0.0).to_bits()
}

fn floats_bits(v: Option<f64>) -> Option<u64> {
    v.map(float_bits)
}

fn pair_bits(v: Option<[f64; 2]>) -> Option<[u64; 2]> {
    v.map(|[a, b]| [float_bits(a), float_bits(b)])
}

impl Hash for Title {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let Title {
            kind,
            align,
            anchor,
            text,
            style,
            position,
            zoom,
            zoom_link,
            rotation,
            upper,
            ..
        } = self;
        (kind, align, anchor, text, style).hash(h);
        pair_bits(*position).hash(h);
        (pair_bits(*zoom), zoom_link, floats_bits(*rotation)).hash(h);
        upper
            .as_ref()
            .map(|u| {
                (
                    u.anchor,
                    pair_bits(u.position),
                    pair_bits(u.zoom),
                    u.zoom_link,
                    floats_bits(u.rotation),
                )
            })
            .hash(h);
    }
}

impl Eq for Title {}

impl Hash for TitleStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleStyle {
            font,
            size,
            size_in_points,
            line_spacing,
            tracking,
            case,
            color,
            outline,
            background,
            shape,
            shadow,
        } = self;
        (
            font,
            floats_bits(*size),
            size_in_points,
            floats_bits(*line_spacing),
            floats_bits(*tracking),
            case,
            color,
            outline,
            background,
            shape,
            shadow,
        )
            .hash(h);
    }
}

impl Eq for TitleStyle {}

impl Hash for TitleShape {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleShape {
            size,
            center,
            corner,
            outline_color,
            outline_width,
        } = self;
        (
            pair_bits(Some(*size)),
            pair_bits(*center),
            floats_bits(*corner),
            outline_color,
            outline_width,
        )
            .hash(h);
    }
}

impl Eq for TitleShape {}

impl Hash for TitleShadow {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleShadow {
            color,
            opacity,
            offset,
            blur,
            off,
        } = self;
        (
            color,
            floats_bits(*opacity),
            pair_bits(*offset),
            floats_bits(*blur),
            off,
        )
            .hash(h);
    }
}

impl Eq for TitleShadow {}

impl Hash for SubtitleStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleStyle {
            font,
            size,
            color,
            outline,
            background,
            margin,
            bold,
            case,
            shadow,
            words,
            speaker_color,
            align,
            position,
            anchor,
        } = self;
        (font, floats_bits(*size), color, outline, background).hash(h);
        (
            floats_bits(*margin),
            bold,
            case,
            shadow,
            words,
            speaker_color,
            align,
            pair_bits(*position),
            anchor,
        )
            .hash(h);
    }
}

impl Eq for SubtitleStyle {}

impl Hash for SubtitleOutline {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleOutline {
            color,
            size,
            outside,
        } = self;
        (color, floats_bits(*size), outside).hash(h);
    }
}

impl Eq for SubtitleOutline {}

impl Hash for SubtitleBackground {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleBackground {
            color,
            opacity,
            off,
        } = self;
        (color, floats_bits(*opacity), off).hash(h);
    }
}

impl Eq for SubtitleBackground {}

impl Hash for SubtitleWords {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleWords { show, color, pop } = self;
        (show, color, floats_bits(*pop)).hash(h);
    }
}

impl Eq for SubtitleWords {}

#[cfg(test)]
mod tests {
    use super::{FRAME_PAD_MAX, ImageSequence, Kept, Settings, padded_frame};
    use crate::time::TimeSpec;

    #[test]
    fn kept_data_is_written_as_the_json_it_holds() {
        let kept = Kept::from(serde_json::json!({"OTIO_SCHEMA": "Transition.1"}));
        assert_eq!(
            serde_json::to_string(&kept).unwrap(),
            r#"{"OTIO_SCHEMA":"Transition.1"}"#
        );
    }

    #[test]
    fn a_huge_frame_pad_stays_within_the_cap() {
        assert_eq!(padded_frame(7, FRAME_PAD_MAX + 1_000).len(), FRAME_PAD_MAX);
        let s = ImageSequence {
            pattern: "%0999999999d.png".into(),
            first: 1,
            count: 1,
        };
        assert_eq!(s.name(1).len(), FRAME_PAD_MAX + ".png".len());
        assert_eq!(s.parts().1, FRAME_PAD_MAX);
    }

    #[test]
    fn turning_drop_frame_off_keeps_the_start_label() {
        let mut was = Settings::with_format(Some("29.97"), None).unwrap();
        was.set_drop_frame(true).unwrap();
        let start = was
            .start_frames(&TimeSpec::parse("01:00:00;00").unwrap())
            .unwrap();
        assert_eq!(start, 107_892);
        let mut now = was.clone();
        now.set_drop_frame(false).unwrap();
        assert_eq!(now.relabel(start, &was), 108_000);
    }

    #[test]
    fn blend_mode_rejects_foreground() {
        assert!(serde_json::from_str::<super::BlendMode>("\"foreground\"").is_err());
    }
}
