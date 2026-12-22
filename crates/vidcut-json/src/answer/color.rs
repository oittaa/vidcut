use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{ColorAnswer, GalleryExportedAnswer};
use vidcut_project::model::{AlbumId, ClipId, ColorGroupId, StillId};

use super::json_err;

fn to_val<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

pub(super) fn to_public_json(a: &ColorAnswer) -> Value {
    match a {
        ColorAnswer::GradeGet(g) => to_val(g),
        ColorAnswer::GradeAdd { node } => json!({ "node": node }),
        ColorAnswer::GradeEffectKey { node, frame, keyed } => {
            json!({ "node": node, "frame": frame, "keyed": keyed })
        }
        ColorAnswer::GradeCopy(c) => to_val(c),
        ColorAnswer::GradeApply { clips } => json!({ "clips": clips }),
        ColorAnswer::GradeShare { shared } => json!({ "shared": shared }),
        ColorAnswer::GradeSharedAdd { node } => json!({ "node": node }),
        ColorAnswer::GradeRipple { clips } => json!({ "clips": clips }),
        ColorAnswer::GradeKeysAdd(k) => to_val(k),
        ColorAnswer::GradeWindowAdd { window } => json!({ "window": window }),
        ColorAnswer::GradeWindowConvert { window } => json!({ "window": window }),
        ColorAnswer::GradeWindowCopy(w) => to_val(w),
        ColorAnswer::GradeWindowPaste { window } => json!({ "window": window }),
        ColorAnswer::GradeWindowTrackRun(Some(r)) => to_val(r),
        ColorAnswer::GradeMaskClick { subject, click } => {
            json!({ "subject": subject, "click": click })
        }
        ColorAnswer::GradeMaskPaint { stroke } => json!({ "stroke": stroke }),
        ColorAnswer::GradeMaskTrack {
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
        ColorAnswer::GradeMaskRetrack { frames } => json!({ "frames": frames }),
        ColorAnswer::GalleryGet(stills) => to_val(stills),
        ColorAnswer::GalleryGrab(g) => to_val(g),
        ColorAnswer::GalleryMove { moved } => json!({ "moved": moved }),
        ColorAnswer::GalleryExport { exported } => json!({ "exported": exported }),
        ColorAnswer::GalleryImport { stills } => json!({ "stills": stills }),
        ColorAnswer::GalleryAlbumList(albums) => to_val(albums),
        ColorAnswer::GalleryAlbumAdd { album } => json!({ "album": album }),
        ColorAnswer::ColorGroupGet(groups) => to_val(groups),
        ColorAnswer::ColorGroupAdd { group } => json!({ "group": group }),
        ColorAnswer::GalleryMemoryList(memories) => to_val(memories),
        ColorAnswer::GalleryMemoryToStill { still } => json!({ "still": still }),
        _ => Value::Null,
    }
}

pub(super) fn to_ipc_json(a: &ColorAnswer) -> Value {
    to_public_json(a)
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<ColorAnswer> {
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
        "grade.get" => ColorAnswer::GradeGet(Box::new(parse(value)?)),
        "grade.set" => ColorAnswer::GradeSet,
        "grade.clear" => ColorAnswer::GradeClear,
        "grade.printer" => ColorAnswer::GradePrinter,
        "grade.auto_color" => ColorAnswer::GradeAutoColor,
        "grade.qualifier.pick" => ColorAnswer::GradeQualifierPick,
        "grade.add" => ColorAnswer::GradeAdd {
            node: parse::<NodeOut>(value)?.node,
        },
        "grade.effect.add" => ColorAnswer::GradeEffectAdd,
        "grade.effect.set" => ColorAnswer::GradeEffectSet,
        "grade.effect.key" => {
            let o: EffectKeyOut = parse(value)?;
            ColorAnswer::GradeEffectKey {
                node: o.node,
                frame: o.frame,
                keyed: o.keyed,
            }
        }
        "grade.effect.reset" => ColorAnswer::GradeEffectReset,
        "grade.effect.remove" => ColorAnswer::GradeEffectRemove,
        "grade.remove" => ColorAnswer::GradeRemove,
        "grade.connect" => ColorAnswer::GradeConnect,
        "grade.input.remove" => ColorAnswer::GradeInputRemove,
        "grade.alpha.add" => ColorAnswer::GradeAlphaAdd,
        "grade.alpha.remove" => ColorAnswer::GradeAlphaRemove,
        "grade.copy" => ColorAnswer::GradeCopy(Box::new(parse(value)?)),
        "grade.apply" => ColorAnswer::GradeApply {
            clips: parse::<ClipsOut>(value)?.clips,
        },
        "grade.paste" => ColorAnswer::GradePaste,
        "grade.share" => ColorAnswer::GradeShare {
            shared: parse::<ShareOut>(value)?.shared,
        },
        "grade.unshare" => ColorAnswer::GradeUnshare,
        "grade.shared.add" => ColorAnswer::GradeSharedAdd {
            node: parse::<NodeOut>(value)?.node,
        },
        "grade.shared.delete" => ColorAnswer::GradeSharedDelete,
        "grade.ripple" => ColorAnswer::GradeRipple {
            clips: parse::<ClipsOut>(value)?.clips,
        },
        "grade.append_node" => ColorAnswer::GradeAppendNode,
        "grade.cleanup" => ColorAnswer::GradeCleanup,
        "grade.swap" => ColorAnswer::GradeSwap,
        "grade.sizing.set" => ColorAnswer::GradeSizingSet,
        "grade.keys.add" => ColorAnswer::GradeKeysAdd(parse(value)?),
        "grade.keys.set" => ColorAnswer::GradeKeysSet,
        "grade.keys.move" => ColorAnswer::GradeKeysMove,
        "grade.keys.remove" => ColorAnswer::GradeKeysRemove,
        "grade.window.add" => ColorAnswer::GradeWindowAdd {
            window: parse::<WindowOut>(value)?.window,
        },
        "grade.window.set" => ColorAnswer::GradeWindowSet,
        "grade.window.convert" => ColorAnswer::GradeWindowConvert {
            window: parse::<WindowOut>(value)?.window,
        },
        "grade.window.copy" => ColorAnswer::GradeWindowCopy(Box::new(parse(value)?)),
        "grade.window.paste" => ColorAnswer::GradeWindowPaste {
            window: parse::<WindowOut>(value)?.window,
        },
        "grade.window.remove" => ColorAnswer::GradeWindowRemove,
        "grade.window.track.set" => ColorAnswer::GradeWindowTrackSet,
        "grade.window.move.add" => ColorAnswer::GradeWindowMoveAdd,
        "grade.window.move.remove" => ColorAnswer::GradeWindowMoveRemove,
        "grade.window.track.clear" => ColorAnswer::GradeWindowTrackClear,
        "grade.window.track.run" => ColorAnswer::GradeWindowTrackRun(if value.is_null() {
            None
        } else {
            Some(parse(value)?)
        }),
        "grade.mask.click" => {
            let o: MaskClickOut = parse(value)?;
            ColorAnswer::GradeMaskClick {
                subject: o.subject,
                click: o.click,
            }
        }
        "grade.mask.paint" => ColorAnswer::GradeMaskPaint {
            stroke: parse::<MaskPaintOut>(value)?.stroke,
        },
        "grade.mask.set" => ColorAnswer::GradeMaskSet,
        "grade.mask.clear" => ColorAnswer::GradeMaskClear,
        "grade.mask.track" => {
            let o: MaskTrackOut = parse(value)?;
            ColorAnswer::GradeMaskTrack {
                subjects: o.subjects,
                first: o.first,
                last: o.last,
                maps: o.maps,
            }
        }
        "grade.mask.retrack" => ColorAnswer::GradeMaskRetrack {
            frames: parse::<MaskRetrackOut>(value)?.frames,
        },
        "gallery.get" => ColorAnswer::GalleryGet(parse(value)?),
        "gallery.grab" => ColorAnswer::GalleryGrab(parse(value)?),
        "gallery.remove" => ColorAnswer::GalleryRemove,
        "gallery.move" => ColorAnswer::GalleryMove {
            moved: parse::<MovedOut>(value)?.moved,
        },
        "gallery.export" => ColorAnswer::GalleryExport {
            exported: parse::<ExportedOut>(value)?.exported,
        },
        "gallery.import" => ColorAnswer::GalleryImport {
            stills: parse::<StillsOut>(value)?.stills,
        },
        "gallery.album.list" => ColorAnswer::GalleryAlbumList(parse(value)?),
        "gallery.album.add" => ColorAnswer::GalleryAlbumAdd {
            album: parse::<AlbumOut>(value)?.album,
        },
        "gallery.album.rename" => ColorAnswer::GalleryAlbumRename,
        "gallery.album.remove" => ColorAnswer::GalleryAlbumRemove,
        "gallery.apply" => ColorAnswer::GalleryApply,
        "gallery.append" => ColorAnswer::GalleryAppend,
        "color_group.get" => ColorAnswer::ColorGroupGet(parse(value)?),
        "color_group.add" => ColorAnswer::ColorGroupAdd {
            group: parse::<GroupOut>(value)?.group,
        },
        "color_group.assign" => ColorAnswer::ColorGroupAssign,
        "color_group.unassign" => ColorAnswer::ColorGroupUnassign,
        "color_group.rename" => ColorAnswer::ColorGroupRename,
        "color_group.remove" => ColorAnswer::ColorGroupRemove,
        "color_group.collapse" => ColorAnswer::ColorGroupCollapse,
        "color_group.version.add" => ColorAnswer::ColorGroupVersionAdd,
        "color_group.version.load" => ColorAnswer::ColorGroupVersionLoad,
        "color_group.version.rename" => ColorAnswer::ColorGroupVersionRename,
        "color_group.version.remove" => ColorAnswer::ColorGroupVersionRemove,
        "color_group.version.next" => ColorAnswer::ColorGroupVersionNext,
        "color_group.version.previous" => ColorAnswer::ColorGroupVersionPrevious,
        "grade.version.add" => ColorAnswer::GradeVersionAdd,
        "grade.version.load" => ColorAnswer::GradeVersionLoad,
        "grade.version.rename" => ColorAnswer::GradeVersionRename,
        "grade.version.set" => ColorAnswer::GradeVersionSet,
        "grade.version.remove" => ColorAnswer::GradeVersionRemove,
        "grade.version.next" => ColorAnswer::GradeVersionNext,
        "grade.version.previous" => ColorAnswer::GradeVersionPrevious,
        "grade.version.remove_unused" => ColorAnswer::GradeVersionRemoveUnused,
        "grade.version.to_local" => ColorAnswer::GradeVersionToLocal,
        "grade.version.use" => ColorAnswer::GradeVersionUse,
        "grade.version.copy" => ColorAnswer::GradeVersionCopy,
        "gallery.label" => ColorAnswer::GalleryLabel,
        "gallery.memory.list" => ColorAnswer::GalleryMemoryList(parse(value)?),
        "gallery.memory.load" => ColorAnswer::GalleryMemoryLoad,
        "gallery.memory.apply" => ColorAnswer::GalleryMemoryApply,
        "gallery.memory.copy" => ColorAnswer::GalleryMemoryCopy,
        "gallery.memory.to_still" => ColorAnswer::GalleryMemoryToStill {
            still: parse::<StillOut>(value)?.still,
        },
        "gallery.memory.clear" => ColorAnswer::GalleryMemoryClear,
        _ => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown color answer method {method}"
            )));
        }
    })
}
