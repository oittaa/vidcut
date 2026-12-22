use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vidcut_project::model::{
    AlbumId, AlbumKind, ClipId, ColorGroupId, CopiedNode, Grade, GradeWindow, StillId, TimelineId,
};
use vidcut_project::time::Rational;

#[derive(Debug, Clone, PartialEq)]
pub enum ColorAnswer {
    GradeGet(Box<Grade>),
    GradeSet,
    GradeClear,
    GradePrinter,
    GradeAutoColor,
    GradeQualifierPick,
    GradeAdd {
        node: u32,
    },
    GradeEffectAdd,
    GradeEffectSet,
    GradeEffectKey {
        node: u32,
        frame: i64,
        keyed: bool,
    },
    GradeEffectReset,
    GradeEffectRemove,
    GradeRemove,
    GradeConnect,
    GradeInputRemove,
    GradeAlphaAdd,
    GradeAlphaRemove,
    GradeCopy(Box<GradeCopyAnswer>),
    GradeApply {
        clips: Vec<ClipId>,
    },
    GradePaste,
    GradeShare {
        shared: u64,
    },
    GradeUnshare,
    GradeSharedAdd {
        node: u32,
    },
    GradeSharedDelete,
    GradeRipple {
        clips: Vec<ClipId>,
    },
    GradeAppendNode,
    GradeCleanup,
    GradeSwap,
    GradeSizingSet,
    GradeKeysAdd(GradeKeysAddAnswer),
    GradeKeysSet,
    GradeKeysMove,
    GradeKeysRemove,
    GradeWindowAdd {
        window: usize,
    },
    GradeWindowSet,
    GradeWindowConvert {
        window: usize,
    },
    GradeWindowCopy(Box<GradeWindowCopyAnswer>),
    GradeWindowPaste {
        window: usize,
    },
    GradeWindowRemove,
    GradeWindowTrackSet,
    GradeWindowMoveAdd,
    GradeWindowMoveRemove,
    GradeWindowTrackClear,
    GradeWindowTrackRun(Option<GradeWindowTrackRunAnswer>),
    GradeMaskClick {
        subject: u32,
        click: usize,
    },
    GradeMaskPaint {
        stroke: usize,
    },
    GradeMaskSet,
    GradeMaskClear,
    GradeMaskTrack {
        subjects: Vec<u32>,
        first: i64,
        last: i64,
        maps: usize,
    },
    GradeMaskRetrack {
        frames: usize,
    },
    GalleryGet(Vec<GalleryStillAnswer>),
    GalleryGrab(GalleryGrabAnswer),
    GalleryRemove,
    GalleryMove {
        moved: BTreeMap<StillId, StillId>,
    },
    GalleryExport {
        exported: Vec<GalleryExportedAnswer>,
    },
    GalleryImport {
        stills: Vec<StillId>,
    },
    GalleryAlbumList(Vec<GalleryAlbumAnswer>),
    GalleryAlbumAdd {
        album: AlbumId,
    },
    GalleryAlbumRename,
    GalleryAlbumRemove,
    GalleryApply,
    GalleryAppend,
    ColorGroupGet(Vec<ColorGroupAnswer>),
    ColorGroupAdd {
        group: ColorGroupId,
    },
    ColorGroupAssign,
    ColorGroupUnassign,
    ColorGroupRename,
    ColorGroupRemove,
    ColorGroupCollapse,
    ColorGroupVersionAdd,
    ColorGroupVersionLoad,
    ColorGroupVersionRename,
    ColorGroupVersionRemove,
    ColorGroupVersionNext,
    ColorGroupVersionPrevious,
    GradeVersionAdd,
    GradeVersionLoad,
    GradeVersionRename,
    GradeVersionSet,
    GradeVersionRemove,
    GradeVersionNext,
    GradeVersionPrevious,
    GradeVersionRemoveUnused,
    GradeVersionToLocal,
    GradeVersionUse,
    GradeVersionCopy,
    GalleryLabel,
    GalleryMemoryList(Vec<GalleryMemoryAnswer>),
    GalleryMemoryLoad,
    GalleryMemoryApply,
    GalleryMemoryCopy,
    GalleryMemoryToStill {
        still: StillId,
    },
    GalleryMemoryClear,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GradeCopyAnswer {
    Node {
        settings: Box<CopiedNode>,
        fps: Rational,
    },
    Grade {
        grade: Grade,
        fps: Rational,
        clip: ClipId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GradeKeysAddAnswer {
    Sizing { frame: i64, sizing: bool },
    Marks { frames: Vec<i64>, nodes: Vec<u32> },
    Keys { frame: i64, nodes: Vec<u32> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradeWindowCopyAnswer {
    pub settings: GradeWindow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeWindowTrackRunAnswer {
    pub first: i64,
    pub last: i64,
    pub whole: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalleryStillAnswer {
    pub id: StillId,
    pub album: AlbumId,
    pub kind: AlbumKind,
    pub clip: Option<ClipId>,
    pub timeline: Option<TimelineId>,
    pub frame: i64,
    pub fps: Rational,
    pub number: String,
    pub label: String,
    pub picture: PathBuf,
    pub keyframes: bool,
    pub timeline_keyframes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GalleryGrabAnswer {
    Still { still: StillId },
    Memory { memory: char },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalleryExportedAnswer {
    pub still: StillId,
    pub image: Option<PathBuf>,
    pub drx: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalleryAlbumAnswer {
    pub id: AlbumId,
    pub name: String,
    pub kind: AlbumKind,
    pub stills: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorGroupAnswer {
    pub id: ColorGroupId,
    pub name: String,
    pub clips: Vec<ClipId>,
    pub pre_clip: bool,
    pub post_clip: bool,
    pub versions: Vec<String>,
    pub version: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalleryMemoryAnswer {
    pub slot: char,
    pub clip: Option<ClipId>,
    pub timeline: Option<TimelineId>,
    pub frame: i64,
    pub fps: Rational,
    pub picture: PathBuf,
    pub keyframes: bool,
    pub timeline_keyframes: bool,
}

pub fn is_color_method(method: &str) -> bool {
    method.starts_with("grade.")
        || method.starts_with("gallery.")
        || method.starts_with("color_group.")
}

impl ColorAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::GradeSet
                | Self::GradeClear
                | Self::GradePrinter
                | Self::GradeAutoColor
                | Self::GradeQualifierPick
                | Self::GradeEffectAdd
                | Self::GradeEffectSet
                | Self::GradeEffectReset
                | Self::GradeEffectRemove
                | Self::GradeRemove
                | Self::GradeConnect
                | Self::GradeInputRemove
                | Self::GradeAlphaAdd
                | Self::GradeAlphaRemove
                | Self::GradePaste
                | Self::GradeUnshare
                | Self::GradeSharedDelete
                | Self::GradeAppendNode
                | Self::GradeCleanup
                | Self::GradeSwap
                | Self::GradeSizingSet
                | Self::GradeKeysSet
                | Self::GradeKeysMove
                | Self::GradeKeysRemove
                | Self::GradeWindowSet
                | Self::GradeWindowRemove
                | Self::GradeWindowTrackSet
                | Self::GradeWindowMoveAdd
                | Self::GradeWindowMoveRemove
                | Self::GradeWindowTrackClear
                | Self::GradeWindowTrackRun(None)
                | Self::GradeMaskSet
                | Self::GradeMaskClear
                | Self::GalleryRemove
                | Self::GalleryAlbumRename
                | Self::GalleryAlbumRemove
                | Self::GalleryApply
                | Self::GalleryAppend
                | Self::ColorGroupAssign
                | Self::ColorGroupUnassign
                | Self::ColorGroupRename
                | Self::ColorGroupRemove
                | Self::ColorGroupCollapse
                | Self::ColorGroupVersionAdd
                | Self::ColorGroupVersionLoad
                | Self::ColorGroupVersionRename
                | Self::ColorGroupVersionRemove
                | Self::ColorGroupVersionNext
                | Self::ColorGroupVersionPrevious
                | Self::GradeVersionAdd
                | Self::GradeVersionLoad
                | Self::GradeVersionRename
                | Self::GradeVersionSet
                | Self::GradeVersionRemove
                | Self::GradeVersionNext
                | Self::GradeVersionPrevious
                | Self::GradeVersionRemoveUnused
                | Self::GradeVersionToLocal
                | Self::GradeVersionUse
                | Self::GradeVersionCopy
                | Self::GalleryLabel
                | Self::GalleryMemoryLoad
                | Self::GalleryMemoryApply
                | Self::GalleryMemoryCopy
                | Self::GalleryMemoryClear
        )
    }
}
