use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::model::{
    AlbumId, AlbumKind, ClipId, ColorGroupId, CopiedNode, Grade, GradeWindow, StillId, TimelineId,
};
use vidcut_project::time::Rational;

use super::json_err;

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

pub(super) fn is_color_method(method: &str) -> bool {
    method.starts_with("grade.")
        || method.starts_with("gallery.")
        || method.starts_with("color_group.")
}

fn to_val<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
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

    pub fn to_public_json(&self) -> Value {
        match self {
            Self::GradeGet(g) => to_val(g),
            Self::GradeAdd { node } => json!({ "node": node }),
            Self::GradeEffectKey { node, frame, keyed } => {
                json!({ "node": node, "frame": frame, "keyed": keyed })
            }
            Self::GradeCopy(c) => to_val(c),
            Self::GradeApply { clips } => json!({ "clips": clips }),
            Self::GradeShare { shared } => json!({ "shared": shared }),
            Self::GradeSharedAdd { node } => json!({ "node": node }),
            Self::GradeRipple { clips } => json!({ "clips": clips }),
            Self::GradeKeysAdd(k) => to_val(k),
            Self::GradeWindowAdd { window } => json!({ "window": window }),
            Self::GradeWindowConvert { window } => json!({ "window": window }),
            Self::GradeWindowCopy(w) => to_val(w),
            Self::GradeWindowPaste { window } => json!({ "window": window }),
            Self::GradeWindowTrackRun(Some(r)) => to_val(r),
            Self::GradeMaskClick { subject, click } => {
                json!({ "subject": subject, "click": click })
            }
            Self::GradeMaskPaint { stroke } => json!({ "stroke": stroke }),
            Self::GradeMaskTrack {
                subjects,
                first,
                last,
                maps,
            } => json!({
                "subjects": subjects,
                "first": first,
                "last": last,
                "maps": maps,
            }),
            Self::GradeMaskRetrack { frames } => json!({ "frames": frames }),
            Self::GalleryGet(stills) => to_val(stills),
            Self::GalleryGrab(g) => to_val(g),
            Self::GalleryMove { moved } => json!({ "moved": moved }),
            Self::GalleryExport { exported } => json!({ "exported": exported }),
            Self::GalleryImport { stills } => json!({ "stills": stills }),
            Self::GalleryAlbumList(albums) => to_val(albums),
            Self::GalleryAlbumAdd { album } => json!({ "album": album }),
            Self::ColorGroupGet(groups) => to_val(groups),
            Self::ColorGroupAdd { group } => json!({ "group": group }),
            Self::GalleryMemoryList(memories) => to_val(memories),
            Self::GalleryMemoryToStill { still } => json!({ "still": still }),
            _ => Value::Null,
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        self.to_public_json()
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct NodeOut {
            node: u32,
        }
        #[derive(Deserialize)]
        struct EffectKeyOut {
            node: u32,
            frame: i64,
            keyed: bool,
        }
        #[derive(Deserialize)]
        struct ClipsOut {
            clips: Vec<ClipId>,
        }
        #[derive(Deserialize)]
        struct ShareOut {
            shared: u64,
        }
        #[derive(Deserialize)]
        struct WindowOut {
            window: usize,
        }
        #[derive(Deserialize)]
        struct MaskClickOut {
            subject: u32,
            click: usize,
        }
        #[derive(Deserialize)]
        struct MaskPaintOut {
            stroke: usize,
        }
        #[derive(Deserialize)]
        struct MaskTrackOut {
            subjects: Vec<u32>,
            first: i64,
            last: i64,
            maps: usize,
        }
        #[derive(Deserialize)]
        struct MaskRetrackOut {
            frames: usize,
        }
        #[derive(Deserialize)]
        struct MovedOut {
            moved: BTreeMap<StillId, StillId>,
        }
        #[derive(Deserialize)]
        struct ExportedOut {
            exported: Vec<GalleryExportedAnswer>,
        }
        #[derive(Deserialize)]
        struct StillsOut {
            stills: Vec<StillId>,
        }
        #[derive(Deserialize)]
        struct AlbumOut {
            album: AlbumId,
        }
        #[derive(Deserialize)]
        struct GroupOut {
            group: ColorGroupId,
        }
        #[derive(Deserialize)]
        struct StillOut {
            still: StillId,
        }
        fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
            serde_json::from_value(v).map_err(json_err)
        }
        Ok(match method {
            "grade.get" => Self::GradeGet(Box::new(parse(value)?)),
            "grade.set" => Self::GradeSet,
            "grade.clear" => Self::GradeClear,
            "grade.printer" => Self::GradePrinter,
            "grade.auto_color" => Self::GradeAutoColor,
            "grade.qualifier.pick" => Self::GradeQualifierPick,
            "grade.add" => Self::GradeAdd {
                node: parse::<NodeOut>(value)?.node,
            },
            "grade.effect.add" => Self::GradeEffectAdd,
            "grade.effect.set" => Self::GradeEffectSet,
            "grade.effect.key" => {
                let o: EffectKeyOut = parse(value)?;
                Self::GradeEffectKey {
                    node: o.node,
                    frame: o.frame,
                    keyed: o.keyed,
                }
            }
            "grade.effect.reset" => Self::GradeEffectReset,
            "grade.effect.remove" => Self::GradeEffectRemove,
            "grade.remove" => Self::GradeRemove,
            "grade.connect" => Self::GradeConnect,
            "grade.input.remove" => Self::GradeInputRemove,
            "grade.alpha.add" => Self::GradeAlphaAdd,
            "grade.alpha.remove" => Self::GradeAlphaRemove,
            "grade.copy" => Self::GradeCopy(Box::new(parse(value)?)),
            "grade.apply" => Self::GradeApply {
                clips: parse::<ClipsOut>(value)?.clips,
            },
            "grade.paste" => Self::GradePaste,
            "grade.share" => Self::GradeShare {
                shared: parse::<ShareOut>(value)?.shared,
            },
            "grade.unshare" => Self::GradeUnshare,
            "grade.shared.add" => Self::GradeSharedAdd {
                node: parse::<NodeOut>(value)?.node,
            },
            "grade.shared.delete" => Self::GradeSharedDelete,
            "grade.ripple" => Self::GradeRipple {
                clips: parse::<ClipsOut>(value)?.clips,
            },
            "grade.append_node" => Self::GradeAppendNode,
            "grade.cleanup" => Self::GradeCleanup,
            "grade.swap" => Self::GradeSwap,
            "grade.sizing.set" => Self::GradeSizingSet,
            "grade.keys.add" => Self::GradeKeysAdd(parse(value)?),
            "grade.keys.set" => Self::GradeKeysSet,
            "grade.keys.move" => Self::GradeKeysMove,
            "grade.keys.remove" => Self::GradeKeysRemove,
            "grade.window.add" => Self::GradeWindowAdd {
                window: parse::<WindowOut>(value)?.window,
            },
            "grade.window.set" => Self::GradeWindowSet,
            "grade.window.convert" => Self::GradeWindowConvert {
                window: parse::<WindowOut>(value)?.window,
            },
            "grade.window.copy" => Self::GradeWindowCopy(Box::new(parse(value)?)),
            "grade.window.paste" => Self::GradeWindowPaste {
                window: parse::<WindowOut>(value)?.window,
            },
            "grade.window.remove" => Self::GradeWindowRemove,
            "grade.window.track.set" => Self::GradeWindowTrackSet,
            "grade.window.move.add" => Self::GradeWindowMoveAdd,
            "grade.window.move.remove" => Self::GradeWindowMoveRemove,
            "grade.window.track.clear" => Self::GradeWindowTrackClear,
            "grade.window.track.run" => Self::GradeWindowTrackRun(if value.is_null() {
                None
            } else {
                Some(parse(value)?)
            }),
            "grade.mask.click" => {
                let o: MaskClickOut = parse(value)?;
                Self::GradeMaskClick {
                    subject: o.subject,
                    click: o.click,
                }
            }
            "grade.mask.paint" => Self::GradeMaskPaint {
                stroke: parse::<MaskPaintOut>(value)?.stroke,
            },
            "grade.mask.set" => Self::GradeMaskSet,
            "grade.mask.clear" => Self::GradeMaskClear,
            "grade.mask.track" => {
                let o: MaskTrackOut = parse(value)?;
                Self::GradeMaskTrack {
                    subjects: o.subjects,
                    first: o.first,
                    last: o.last,
                    maps: o.maps,
                }
            }
            "grade.mask.retrack" => Self::GradeMaskRetrack {
                frames: parse::<MaskRetrackOut>(value)?.frames,
            },
            "gallery.get" => Self::GalleryGet(parse(value)?),
            "gallery.grab" => Self::GalleryGrab(parse(value)?),
            "gallery.remove" => Self::GalleryRemove,
            "gallery.move" => Self::GalleryMove {
                moved: parse::<MovedOut>(value)?.moved,
            },
            "gallery.export" => Self::GalleryExport {
                exported: parse::<ExportedOut>(value)?.exported,
            },
            "gallery.import" => Self::GalleryImport {
                stills: parse::<StillsOut>(value)?.stills,
            },
            "gallery.album.list" => Self::GalleryAlbumList(parse(value)?),
            "gallery.album.add" => Self::GalleryAlbumAdd {
                album: parse::<AlbumOut>(value)?.album,
            },
            "gallery.album.rename" => Self::GalleryAlbumRename,
            "gallery.album.remove" => Self::GalleryAlbumRemove,
            "gallery.apply" => Self::GalleryApply,
            "gallery.append" => Self::GalleryAppend,
            "color_group.get" => Self::ColorGroupGet(parse(value)?),
            "color_group.add" => Self::ColorGroupAdd {
                group: parse::<GroupOut>(value)?.group,
            },
            "color_group.assign" => Self::ColorGroupAssign,
            "color_group.unassign" => Self::ColorGroupUnassign,
            "color_group.rename" => Self::ColorGroupRename,
            "color_group.remove" => Self::ColorGroupRemove,
            "color_group.collapse" => Self::ColorGroupCollapse,
            "color_group.version.add" => Self::ColorGroupVersionAdd,
            "color_group.version.load" => Self::ColorGroupVersionLoad,
            "color_group.version.rename" => Self::ColorGroupVersionRename,
            "color_group.version.remove" => Self::ColorGroupVersionRemove,
            "color_group.version.next" => Self::ColorGroupVersionNext,
            "color_group.version.previous" => Self::ColorGroupVersionPrevious,
            "grade.version.add" => Self::GradeVersionAdd,
            "grade.version.load" => Self::GradeVersionLoad,
            "grade.version.rename" => Self::GradeVersionRename,
            "grade.version.set" => Self::GradeVersionSet,
            "grade.version.remove" => Self::GradeVersionRemove,
            "grade.version.next" => Self::GradeVersionNext,
            "grade.version.previous" => Self::GradeVersionPrevious,
            "grade.version.remove_unused" => Self::GradeVersionRemoveUnused,
            "grade.version.to_local" => Self::GradeVersionToLocal,
            "grade.version.use" => Self::GradeVersionUse,
            "grade.version.copy" => Self::GradeVersionCopy,
            "gallery.label" => Self::GalleryLabel,
            "gallery.memory.list" => Self::GalleryMemoryList(parse(value)?),
            "gallery.memory.load" => Self::GalleryMemoryLoad,
            "gallery.memory.apply" => Self::GalleryMemoryApply,
            "gallery.memory.copy" => Self::GalleryMemoryCopy,
            "gallery.memory.to_still" => Self::GalleryMemoryToStill {
                still: parse::<StillOut>(value)?.still,
            },
            "gallery.memory.clear" => Self::GalleryMemoryClear,
            _ => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown color answer method {method}"
                )));
            }
        })
    }
}
