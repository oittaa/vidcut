use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{
    ListedTrack, MarkersListAnswer, PlacedClip, SelectionAnswer, TimelineAnswer, TimelineAtAnswer,
    TimelineGetAnswer, TimelineIndexAnswer, TimelineListAnswer, TimelineTrackItem, TrackNames,
};
use vidcut_project::model::{AnyTrackId, BusOrTrack};

use super::json_err;

fn any_track_name(id: AnyTrackId, names: &TrackNames) -> String {
    match id {
        AnyTrackId::Track(id) => names.track_name(id),
        AnyTrackId::Subtitle(id) => names.subtitle_name(id),
    }
}

fn bus_or_track_name(m: &BusOrTrack, names: &TrackNames) -> String {
    match m {
        BusOrTrack::Bus(bus) => bus.to_string(),
        BusOrTrack::Track(id) => names.track_name(*id),
    }
}

fn placed_clip_public_json(c: &PlacedClip, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(c).unwrap_or_default();
    v["track"] = json!(names.track_name(c.track));
    if let Some(g) = &c.generator {
        v["generator"] = super::generator_shown_json(g);
    }
    v
}

fn timeline_get_public_json(a: &TimelineGetAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(tracks) = v["tracks"].as_array_mut() {
        for (tv, t) in tracks.iter_mut().zip(&a.tracks) {
            tv["id"] = json!(names.track_name(t.id));
            if let Some(items) = tv["items"].as_array_mut() {
                for (iv, item) in items.iter_mut().zip(&t.items) {
                    if let TimelineTrackItem::Clip(c) = item {
                        iv["track"] = json!(names.track_name(c.track));
                        if let Some(g) = &c.generator {
                            iv["generator"] = super::generator_shown_json(g);
                        }
                    }
                }
            }
            if let Some(layers) = tv.get_mut("layers").and_then(Value::as_array_mut) {
                for (lv, layer) in layers.iter_mut().zip(&t.layers) {
                    if let Some(clips) = lv.as_array_mut() {
                        for (cv, c) in clips.iter_mut().zip(layer) {
                            cv["track"] = json!(names.track_name(c.track));
                            if let Some(g) = &c.generator {
                                cv["generator"] = super::generator_shown_json(g);
                            }
                        }
                    }
                }
            }
        }
    }
    v
}

fn timeline_at_public_json(a: &TimelineAtAnswer, names: &TrackNames) -> Value {
    let clips: Vec<Value> = a
        .clips
        .iter()
        .map(|c| {
            let mut v = placed_clip_public_json(&c.clip, names);
            v["source_frame"] = json!(c.source_frame);
            if let Some(ff) = c.file_frame {
                v["file_frame"] = json!(ff);
            }
            v
        })
        .collect();
    json!({ "at": a.at, "at_tc": a.at_tc, "clips": clips })
}

fn timeline_list_public_json(a: &TimelineListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(rows) = v["timelines"].as_array_mut() {
        for (rv, r) in rows.iter_mut().zip(&a.timelines) {
            if let Some(m) = &r.monitor {
                rv["monitor"] = json!(bus_or_track_name(m, names));
            }
        }
    }
    v
}

fn track_list_public_json(tracks: &[ListedTrack], names: &TrackNames) -> Value {
    Value::Array(
        tracks
            .iter()
            .map(|t| {
                let mut v = serde_json::to_value(t).unwrap_or_default();
                match t {
                    ListedTrack::Av(av) => {
                        v["id"] = json!(names.track_name(av.id));
                        if let Some(duck) = &av.duck {
                            v["duck"]["sources"] = json!(
                                duck.sources
                                    .iter()
                                    .map(|&id| names.track_name(id))
                                    .collect::<Vec<_>>()
                            );
                        }
                    }
                    ListedTrack::Subtitle(sub) => {
                        v["id"] = json!(names.subtitle_name(sub.id));
                    }
                }
                v
            })
            .collect(),
    )
}

fn index_public_json(a: &TimelineIndexAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(rows) = v["rows"].as_array_mut() {
        for (rv, r) in rows.iter_mut().zip(&a.rows) {
            rv["track"] = json!(names.track_name(r.track));
        }
    }
    v
}

fn markers_list_public_json(a: &MarkersListAnswer, names: &TrackNames) -> Value {
    match a {
        MarkersListAnswer::All(rows) => Value::Array(
            rows.iter()
                .map(|r| {
                    let mut v = serde_json::to_value(r).unwrap_or_default();
                    if let Some(id) = r.track {
                        v["track"] = json!(names.track_name(id));
                    }
                    v
                })
                .collect(),
        ),
        MarkersListAnswer::Clip(rows) => serde_json::to_value(rows).unwrap_or_default(),
        MarkersListAnswer::Plain(rows) => serde_json::to_value(rows).unwrap_or_default(),
    }
}

fn selection_public_json(a: &SelectionAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(edit) = a.edit {
        v["edit"]["track"] = json!(names.track_name(edit.track));
    }
    if let Some(edits) = v["edits"].as_array_mut() {
        for (ev, e) in edits.iter_mut().zip(&a.edits) {
            ev["track"] = json!(names.track_name(e.track));
        }
    }
    v
}

pub(super) fn to_ipc_json(a: &TimelineAnswer) -> Value {
    match a {
        TimelineAnswer::MulticamLayout(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamCreate(a)
        | TimelineAnswer::MulticamSet(a)
        | TimelineAnswer::MulticamPlace(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamClip(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamCut(a) | TimelineAnswer::MulticamSwitch(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        TimelineAnswer::MulticamSmartSwitch(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamList(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamRows(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MulticamPick(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::TapeMarksSet(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::Get(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::At(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::EditPoints(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::Boring(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::Import(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::List(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::New(a) | TimelineAnswer::Open(a) | TimelineAnswer::Duplicate(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        TimelineAnswer::Delete(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::Set(Some(a)) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::TrackList(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::TrackAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MarksGet(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MarksSet(a) | TimelineAnswer::MarksClip(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        TimelineAnswer::Index(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::IndexLayoutsList(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::IndexLayoutsSave(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::IndexLayoutsUse(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::IndexLayoutsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MarkersList(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MarkersExport(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::MarkersAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        TimelineAnswer::SelectionGet(a) | TimelineAnswer::SelectionSet(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        TimelineAnswer::MulticamRemove
        | TimelineAnswer::MulticamRename
        | TimelineAnswer::MulticamMove
        | TimelineAnswer::TapeMarksClear
        | TimelineAnswer::Rename
        | TimelineAnswer::Set(None)
        | TimelineAnswer::TrackRemove
        | TimelineAnswer::TrackMove
        | TimelineAnswer::TrackSet
        | TimelineAnswer::MarksClear
        | TimelineAnswer::MarkersMove
        | TimelineAnswer::MarkersSet
        | TimelineAnswer::MarkersRemove => Value::Null,
    }
}

pub(super) fn to_public_json(a: &TimelineAnswer, names: &TrackNames) -> Value {
    match a {
        TimelineAnswer::Get(a) => timeline_get_public_json(a, names),
        TimelineAnswer::At(a) => timeline_at_public_json(a, names),
        TimelineAnswer::List(a) => timeline_list_public_json(a, names),
        TimelineAnswer::TrackList(tracks) => track_list_public_json(tracks, names),
        TimelineAnswer::TrackAdd(a) => json!({
            "tracks": a.tracks.iter().map(|&id| any_track_name(id, names)).collect::<Vec<_>>(),
        }),
        TimelineAnswer::Index(a) => index_public_json(a, names),
        TimelineAnswer::MarkersList(a) => markers_list_public_json(a, names),
        TimelineAnswer::SelectionGet(a) | TimelineAnswer::SelectionSet(a) => {
            selection_public_json(a, names)
        }
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<TimelineAnswer> {
    Ok(match method {
        "multicam.layout" => TimelineAnswer::MulticamLayout(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "multicam.create" => TimelineAnswer::MulticamCreate(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "multicam.clip" => {
            TimelineAnswer::MulticamClip(serde_json::from_value(value).map_err(json_err)?)
        }
        "multicam.cut" => {
            TimelineAnswer::MulticamCut(serde_json::from_value(value).map_err(json_err)?)
        }
        "multicam.switch" => {
            TimelineAnswer::MulticamSwitch(serde_json::from_value(value).map_err(json_err)?)
        }
        "multicam.smart_switch" => TimelineAnswer::MulticamSmartSwitch(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "multicam.set" => {
            TimelineAnswer::MulticamSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "multicam.place" => TimelineAnswer::MulticamPlace(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "multicam.list" => {
            TimelineAnswer::MulticamList(serde_json::from_value(value).map_err(json_err)?)
        }
        "multicam.remove" => TimelineAnswer::MulticamRemove,
        "multicam.rename" => TimelineAnswer::MulticamRename,
        "multicam.move" => TimelineAnswer::MulticamMove,
        "multicam.rows" => {
            TimelineAnswer::MulticamRows(serde_json::from_value(value).map_err(json_err)?)
        }
        "multicam.pick" => {
            TimelineAnswer::MulticamPick(serde_json::from_value(value).map_err(json_err)?)
        }
        "tape.marks.set" => {
            TimelineAnswer::TapeMarksSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "tape.marks.clear" => TimelineAnswer::TapeMarksClear,
        "timeline.get" => {
            TimelineAnswer::Get(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "timeline.at" => {
            TimelineAnswer::At(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "timeline.edit_points" => {
            TimelineAnswer::EditPoints(serde_json::from_value(value).map_err(json_err)?)
        }
        "timeline.boring" => {
            TimelineAnswer::Boring(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "timeline.import" => {
            TimelineAnswer::Import(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "timeline.list" => {
            TimelineAnswer::List(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "timeline.new" => TimelineAnswer::New(serde_json::from_value(value).map_err(json_err)?),
        "timeline.open" => TimelineAnswer::Open(serde_json::from_value(value).map_err(json_err)?),
        "timeline.rename" => TimelineAnswer::Rename,
        "timeline.duplicate" => {
            TimelineAnswer::Duplicate(serde_json::from_value(value).map_err(json_err)?)
        }
        "timeline.delete" => {
            TimelineAnswer::Delete(serde_json::from_value(value).map_err(json_err)?)
        }
        "timeline.set" => TimelineAnswer::Set(serde_json::from_value(value).map_err(json_err)?),
        "track.list" => TimelineAnswer::TrackList(serde_json::from_value(value).map_err(json_err)?),
        "track.add" => TimelineAnswer::TrackAdd(serde_json::from_value(value).map_err(json_err)?),
        "track.remove" => TimelineAnswer::TrackRemove,
        "track.move" => TimelineAnswer::TrackMove,
        "track.set" => TimelineAnswer::TrackSet,
        "marks.get" => {
            TimelineAnswer::MarksGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "marks.set" => TimelineAnswer::MarksSet(serde_json::from_value(value).map_err(json_err)?),
        "marks.clear" => TimelineAnswer::MarksClear,
        "marks.clip" => TimelineAnswer::MarksClip(serde_json::from_value(value).map_err(json_err)?),
        "timeline.index" => TimelineAnswer::Index(serde_json::from_value(value).map_err(json_err)?),
        "index.layouts.list" => TimelineAnswer::IndexLayoutsList(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "index.layouts.save" => TimelineAnswer::IndexLayoutsSave(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "index.layouts.use" => TimelineAnswer::IndexLayoutsUse(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "index.layouts.delete" => {
            TimelineAnswer::IndexLayoutsDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "markers.list" => {
            TimelineAnswer::MarkersList(serde_json::from_value(value).map_err(json_err)?)
        }
        "markers.export" => {
            TimelineAnswer::MarkersExport(serde_json::from_value(value).map_err(json_err)?)
        }
        "markers.add" => {
            TimelineAnswer::MarkersAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "markers.move" => TimelineAnswer::MarkersMove,
        "markers.set" => TimelineAnswer::MarkersSet,
        "markers.remove" => TimelineAnswer::MarkersRemove,
        "selection.get" => {
            TimelineAnswer::SelectionGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "selection.set" => {
            TimelineAnswer::SelectionSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        other => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown timeline answer for {other}"
            )));
        }
    })
}
