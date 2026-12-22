use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ExportCommand, ExportNote, ExportPlanAnswer, ExportStartAnswer, ProjectCommand,
    RenderStartAnswer, Request,
};
use vidcut_project::export::{
    AlphaOut, EncoderChoice, ExportOverride, ExportParams, FirstPass, FlatPass, HdrMetadata,
    HdrMode, HdrValues, ManualHdr, Multipass, typed_black, typed_light, typed_peak,
};

fn enum_name<T: Serialize>(v: &T) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    s.trim_matches('"').to_string()
}

fn json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

fn raw_text(s: &str, allow_number: bool) -> String {
    match serde_json::from_str::<Value>(s) {
        Err(_) => s.to_string(),
        Ok(Value::Number(_)) if allow_number => s.to_string(),
        Ok(_) => json_text(&s),
    }
}

fn opt_text<T>(v: &Option<T>, f: impl FnOnce(&T) -> String) -> String {
    match v {
        None => "null".to_string(),
        Some(x) => f(x),
    }
}

pub fn format_export_override(o: &ExportOverride) -> String {
    match o {
        ExportOverride::Container(c) => format!("container={}", enum_name(c)),
        ExportOverride::Video(v) => format!("video={}", opt_text(v, |v| json_text(v.as_ref()))),
        ExportOverride::Audio(a) => format!("audio={}", opt_text(a, |a| json_text(a.as_ref()))),
        ExportOverride::Declick(b) => format!("declick={b}"),
        ExportOverride::RenderSpeed(r) => {
            format!("render_speed={}", opt_text(r, |r| r.to_string()))
        }
        ExportOverride::VideoCodec(c) => format!("video.codec={}", enum_name(c)),
        ExportOverride::VideoEncoder(e) => format!("video.encoder={}", enum_name(e)),
        ExportOverride::VideoQuality(q) => {
            format!("video.quality={}", opt_text(q, |q| q.to_string()))
        }
        ExportOverride::VideoBitrate(b) => {
            format!("video.bitrate={}", opt_text(b, |b| b.to_string()))
        }
        ExportOverride::VideoSpeed(s) => {
            format!("video.speed={}", opt_text(s, |s| raw_text(s, false)))
        }
        ExportOverride::VideoProfile(p) => {
            format!("video.profile={}", opt_text(p, |p| raw_text(p, true)))
        }
        ExportOverride::VideoBitDepth(d) => {
            format!("video.bit_depth={}", opt_text(d, |d| d.to_string()))
        }
        ExportOverride::VideoWidth(w) => format!("video.width={}", opt_text(w, |w| w.to_string())),
        ExportOverride::VideoHeight(h) => {
            format!("video.height={}", opt_text(h, |h| h.to_string()))
        }
        ExportOverride::VideoHdr(h) => format!("video.hdr={}", enum_name(h)),
        ExportOverride::VideoPasses(p) => {
            format!("video.passes={}", opt_text(p, |p| p.to_string()))
        }
        ExportOverride::VideoFirstPass(p) => format!("video.first_pass={}", enum_name(p)),
        ExportOverride::VideoMultipass(m) => format!("video.multipass={}", enum_name(m)),
        ExportOverride::VideoLookahead(l) => {
            format!("video.lookahead={}", opt_text(l, |l| l.to_string()))
        }
        ExportOverride::VideoHdrMetadata(m) => format!("video.hdr_metadata={}", enum_name(m)),
        ExportOverride::VideoMasteringDisplay(m) => format!(
            "video.mastering_display={}",
            opt_text(m, |m| raw_text(m, false))
        ),
        ExportOverride::VideoMaxCll(m) => {
            format!("video.max_cll={}", opt_text(m, |m| raw_text(m, false)))
        }
        ExportOverride::VideoHdrValues(v) => format!("video.hdr_values={}", enum_name(v)),
        ExportOverride::VideoManualHdr(m) => format!("video.manual_hdr={}", json_text(m)),
        ExportOverride::VideoManualHdrEmbed(b) => format!("video.manual_hdr.embed={b}"),
        ExportOverride::VideoManualHdrDolbyVisionDisplay(d) => format!(
            "video.manual_hdr.dolby_vision_display={}",
            opt_text(d, enum_name)
        ),
        ExportOverride::VideoManualHdrHdr10plus(b) => format!("video.manual_hdr.hdr10plus={b}"),
        ExportOverride::VideoManualHdrPrimaries(p) => {
            format!("video.manual_hdr.primaries={}", opt_text(p, enum_name))
        }
        ExportOverride::VideoManualHdrMaxNits(n) => format!(
            "video.manual_hdr.max_nits={}",
            opt_text(n, |n| n.to_string())
        ),
        ExportOverride::VideoManualHdrMinNits(n) => {
            format!("video.manual_hdr.min_nits={}", opt_text(n, json_text))
        }
        ExportOverride::VideoManualHdrMaxCll(n) => {
            format!(
                "video.manual_hdr.max_cll={}",
                opt_text(n, |n| n.to_string())
            )
        }
        ExportOverride::VideoManualHdrMaxFall(n) => format!(
            "video.manual_hdr.max_fall={}",
            opt_text(n, |n| n.to_string())
        ),
        ExportOverride::VideoAlpha(b) => format!("video.alpha={b}"),
        ExportOverride::VideoAlphaMode(m) => format!("video.alpha_mode={}", enum_name(m)),
        ExportOverride::VideoFilenameDigits(d) => {
            format!("video.filename_digits={}", opt_text(d, |d| d.to_string()))
        }
        ExportOverride::VideoFirstFrame(n) => {
            format!("video.first_frame={}", opt_text(n, |n| n.to_string()))
        }
        ExportOverride::VideoCompressionLevel(c) => {
            format!("video.compression_level={}", opt_text(c, |c| c.to_string()))
        }
        ExportOverride::VideoBypassReencode(b) => format!("video.bypass_reencode={b}"),
        ExportOverride::VideoUseProxyMedia(b) => format!("video.use_proxy_media={b}"),
        ExportOverride::VideoFlatPass(p) => format!("video.flat_pass={}", enum_name(p)),
        ExportOverride::VideoForceDebayerHighestQuality(b) => {
            format!("video.force_debayer_highest_quality={b}")
        }
        ExportOverride::AudioCodec(c) => format!("audio.codec={}", enum_name(c)),
        ExportOverride::AudioBitrate(b) => {
            format!("audio.bitrate={}", opt_text(b, |b| b.to_string()))
        }
        ExportOverride::AudioSampleRate(r) => {
            format!("audio.sample_rate={}", opt_text(r, |r| r.to_string()))
        }
        ExportOverride::AudioTracks(t) => format!("audio.tracks={}", json_text(t)),
        ExportOverride::AudioLoudness(l) => {
            format!("audio.loudness={}", opt_text(l, json_text))
        }
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| Error::usage(format!("invalid --set: {e}")))
}

fn unknown_set_field(path: &str) -> Error {
    let detail = if !path.contains('.') {
        format!(
            "unknown field `{path}`, expected one of `container`, `video`, `audio`, `declick`, `render_speed`"
        )
    } else if let Some(field) = path.strip_prefix("video.manual_hdr.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `embed`, `dolby_vision_display`, `hdr10plus`, `primaries`, `max_nits`, `min_nits`, `max_cll`, `max_fall`"
        )
    } else if let Some(field) = path.strip_prefix("video.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `codec`, `encoder`, `quality`, `bitrate`, `speed`, `profile`, `bit_depth`, `width`, `height`, `hdr`, `passes`, `first_pass`, `multipass`, `lookahead`, `hdr_metadata`, `mastering_display`, `max_cll`, `hdr_values`, `manual_hdr`, `alpha`, `alpha_mode`, `filename_digits`, `first_frame`, `compression_level`, `bypass_reencode`, `use_proxy_media`, `flat_pass`, `force_debayer_highest_quality`"
        )
    } else if let Some(field) = path.strip_prefix("audio.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `codec`, `bitrate`, `sample_rate`, `tracks`, `loudness`"
        )
    } else {
        format!("unknown field `{path}`")
    };
    Error::usage(format!("invalid --set: {detail}"))
}

#[derive(Deserialize)]
struct PeakNits(#[serde(deserialize_with = "typed_peak")] Option<u32>);

#[derive(Deserialize)]
struct BlackNits(#[serde(deserialize_with = "typed_black")] Option<f64>);

#[derive(Deserialize)]
struct LightNits(#[serde(deserialize_with = "typed_light")] Option<u32>);

pub fn parse_export_override(set: &str) -> Result<ExportOverride> {
    let (path, raw) = set
        .split_once('=')
        .ok_or_else(|| Error::usage(format!("--set {set:?}: expected key=value")))?;
    let value = match serde_json::from_str(raw) {
        Ok(Value::Number(_)) if path == "video.profile" => Value::String(raw.to_string()),
        Ok(parsed) => parsed,
        Err(_) => Value::String(raw.to_string()),
    };
    if value.is_null() {
        return match path {
            "container" => Err(Error::usage("invalid --set: missing field `container`")),
            "video.codec" | "audio.codec" => {
                Err(Error::usage("invalid --set: missing field `codec`"))
            }
            "video" => Ok(ExportOverride::Video(None)),
            "audio" => Ok(ExportOverride::Audio(None)),
            "declick" => Ok(ExportOverride::Declick(true)),
            "render_speed" => Ok(ExportOverride::RenderSpeed(None)),
            "video.encoder" => Ok(ExportOverride::VideoEncoder(EncoderChoice::Auto)),
            "video.quality" => Ok(ExportOverride::VideoQuality(None)),
            "video.bitrate" => Ok(ExportOverride::VideoBitrate(None)),
            "video.speed" => Ok(ExportOverride::VideoSpeed(None)),
            "video.profile" => Ok(ExportOverride::VideoProfile(None)),
            "video.bit_depth" => Ok(ExportOverride::VideoBitDepth(None)),
            "video.width" => Ok(ExportOverride::VideoWidth(None)),
            "video.height" => Ok(ExportOverride::VideoHeight(None)),
            "video.hdr" => Ok(ExportOverride::VideoHdr(HdrMode::default())),
            "video.passes" => Ok(ExportOverride::VideoPasses(None)),
            "video.first_pass" => Ok(ExportOverride::VideoFirstPass(FirstPass::default())),
            "video.multipass" => Ok(ExportOverride::VideoMultipass(Multipass::default())),
            "video.lookahead" => Ok(ExportOverride::VideoLookahead(None)),
            "video.hdr_metadata" => Ok(ExportOverride::VideoHdrMetadata(HdrMetadata::default())),
            "video.mastering_display" => Ok(ExportOverride::VideoMasteringDisplay(None)),
            "video.max_cll" => Ok(ExportOverride::VideoMaxCll(None)),
            "video.hdr_values" => Ok(ExportOverride::VideoHdrValues(HdrValues::default())),
            "video.manual_hdr" => Ok(ExportOverride::VideoManualHdr(ManualHdr::default())),
            "video.manual_hdr.embed" => Ok(ExportOverride::VideoManualHdrEmbed(false)),
            "video.manual_hdr.dolby_vision_display" => {
                Ok(ExportOverride::VideoManualHdrDolbyVisionDisplay(None))
            }
            "video.manual_hdr.hdr10plus" => Ok(ExportOverride::VideoManualHdrHdr10plus(false)),
            "video.manual_hdr.primaries" => Ok(ExportOverride::VideoManualHdrPrimaries(None)),
            "video.manual_hdr.max_nits" => Ok(ExportOverride::VideoManualHdrMaxNits(None)),
            "video.manual_hdr.min_nits" => Ok(ExportOverride::VideoManualHdrMinNits(None)),
            "video.manual_hdr.max_cll" => Ok(ExportOverride::VideoManualHdrMaxCll(None)),
            "video.manual_hdr.max_fall" => Ok(ExportOverride::VideoManualHdrMaxFall(None)),
            "video.alpha" => Ok(ExportOverride::VideoAlpha(false)),
            "video.alpha_mode" => Ok(ExportOverride::VideoAlphaMode(AlphaOut::default())),
            "video.filename_digits" => Ok(ExportOverride::VideoFilenameDigits(None)),
            "video.first_frame" => Ok(ExportOverride::VideoFirstFrame(None)),
            "video.compression_level" => Ok(ExportOverride::VideoCompressionLevel(None)),
            "video.bypass_reencode" => Ok(ExportOverride::VideoBypassReencode(false)),
            "video.use_proxy_media" => Ok(ExportOverride::VideoUseProxyMedia(false)),
            "video.flat_pass" => Ok(ExportOverride::VideoFlatPass(FlatPass::Off)),
            "video.force_debayer_highest_quality" => {
                Ok(ExportOverride::VideoForceDebayerHighestQuality(true))
            }
            "audio.bitrate" => Ok(ExportOverride::AudioBitrate(None)),
            "audio.sample_rate" => Ok(ExportOverride::AudioSampleRate(None)),
            "audio.tracks" => Ok(ExportOverride::AudioTracks(Vec::new())),
            "audio.loudness" => Ok(ExportOverride::AudioLoudness(None)),
            _ => Err(unknown_set_field(path)),
        };
    }
    match path {
        "container" => Ok(ExportOverride::Container(parse_json(value)?)),
        "video" => Ok(ExportOverride::Video(Some(Box::new(parse_json(value)?)))),
        "audio" => Ok(ExportOverride::Audio(Some(Box::new(parse_json(value)?)))),
        "declick" => Ok(ExportOverride::Declick(parse_json(value)?)),
        "render_speed" => Ok(ExportOverride::RenderSpeed(Some(parse_json(value)?))),
        "video.codec" => Ok(ExportOverride::VideoCodec(parse_json(value)?)),
        "video.encoder" => Ok(ExportOverride::VideoEncoder(parse_json(value)?)),
        "video.quality" => Ok(ExportOverride::VideoQuality(Some(parse_json(value)?))),
        "video.bitrate" => Ok(ExportOverride::VideoBitrate(Some(parse_json(value)?))),
        "video.speed" => Ok(ExportOverride::VideoSpeed(Some(parse_json(value)?))),
        "video.profile" => Ok(ExportOverride::VideoProfile(Some(parse_json(value)?))),
        "video.bit_depth" => Ok(ExportOverride::VideoBitDepth(Some(parse_json(value)?))),
        "video.width" => Ok(ExportOverride::VideoWidth(Some(parse_json(value)?))),
        "video.height" => Ok(ExportOverride::VideoHeight(Some(parse_json(value)?))),
        "video.hdr" => Ok(ExportOverride::VideoHdr(parse_json(value)?)),
        "video.passes" => Ok(ExportOverride::VideoPasses(Some(parse_json(value)?))),
        "video.first_pass" => Ok(ExportOverride::VideoFirstPass(parse_json(value)?)),
        "video.multipass" => Ok(ExportOverride::VideoMultipass(parse_json(value)?)),
        "video.lookahead" => Ok(ExportOverride::VideoLookahead(Some(parse_json(value)?))),
        "video.hdr_metadata" => Ok(ExportOverride::VideoHdrMetadata(parse_json(value)?)),
        "video.mastering_display" => Ok(ExportOverride::VideoMasteringDisplay(Some(parse_json(
            value,
        )?))),
        "video.max_cll" => Ok(ExportOverride::VideoMaxCll(Some(parse_json(value)?))),
        "video.hdr_values" => Ok(ExportOverride::VideoHdrValues(parse_json(value)?)),
        "video.manual_hdr" => Ok(ExportOverride::VideoManualHdr(parse_json(value)?)),
        "video.manual_hdr.embed" => Ok(ExportOverride::VideoManualHdrEmbed(parse_json(value)?)),
        "video.manual_hdr.dolby_vision_display" => Ok(
            ExportOverride::VideoManualHdrDolbyVisionDisplay(Some(parse_json(value)?)),
        ),
        "video.manual_hdr.hdr10plus" => {
            Ok(ExportOverride::VideoManualHdrHdr10plus(parse_json(value)?))
        }
        "video.manual_hdr.primaries" => Ok(ExportOverride::VideoManualHdrPrimaries(Some(
            parse_json(value)?,
        ))),
        "video.manual_hdr.max_nits" => Ok(ExportOverride::VideoManualHdrMaxNits(
            parse_json::<PeakNits>(value)?.0,
        )),
        "video.manual_hdr.min_nits" => Ok(ExportOverride::VideoManualHdrMinNits(
            parse_json::<BlackNits>(value)?.0,
        )),
        "video.manual_hdr.max_cll" => Ok(ExportOverride::VideoManualHdrMaxCll(
            parse_json::<LightNits>(value)?.0,
        )),
        "video.manual_hdr.max_fall" => Ok(ExportOverride::VideoManualHdrMaxFall(
            parse_json::<LightNits>(value)?.0,
        )),
        "video.alpha" => Ok(ExportOverride::VideoAlpha(parse_json(value)?)),
        "video.alpha_mode" => Ok(ExportOverride::VideoAlphaMode(parse_json(value)?)),
        "video.filename_digits" => Ok(ExportOverride::VideoFilenameDigits(Some(parse_json(
            value,
        )?))),
        "video.first_frame" => Ok(ExportOverride::VideoFirstFrame(Some(parse_json(value)?))),
        "video.compression_level" => Ok(ExportOverride::VideoCompressionLevel(Some(parse_json(
            value,
        )?))),
        "video.bypass_reencode" => Ok(ExportOverride::VideoBypassReencode(parse_json(value)?)),
        "video.use_proxy_media" => Ok(ExportOverride::VideoUseProxyMedia(parse_json(value)?)),
        "video.flat_pass" => Ok(ExportOverride::VideoFlatPass(parse_json(value)?)),
        "video.force_debayer_highest_quality" => Ok(
            ExportOverride::VideoForceDebayerHighestQuality(parse_json(value)?),
        ),
        "audio.codec" => Ok(ExportOverride::AudioCodec(parse_json(value)?)),
        "audio.bitrate" => Ok(ExportOverride::AudioBitrate(Some(parse_json(value)?))),
        "audio.sample_rate" => Ok(ExportOverride::AudioSampleRate(Some(parse_json(value)?))),
        "audio.tracks" => Ok(ExportOverride::AudioTracks(parse_json(value)?)),
        "audio.loudness" => Ok(ExportOverride::AudioLoudness(Some(parse_json(value)?))),
        _ => Err(unknown_set_field(path)),
    }
}

pub(crate) fn rewrite_set_in_map(
    map: &BTreeMap<Cow<'_, str>, &RawValue>,
) -> Result<Option<String>> {
    let Some(raw_set) = map.get("set") else {
        return Ok(None);
    };
    let trimmed = raw_set.get().trim();
    if trimmed == "null" {
        return Ok(None);
    }
    let items: Vec<Value> =
        serde_json::from_str(trimmed).map_err(|e| Error::usage(format!("invalid --set: {e}")))?;
    let mut parsed = Vec::with_capacity(items.len());
    for item in items {
        let Value::String(s) = item else {
            return Err(Error::usage("invalid --set: expected string"));
        };
        let o = parse_export_override(&s)?;
        parsed.push(serde_json::to_value(&o).map_err(|e| Error::internal(e.to_string()))?);
    }
    let encoded_set = serde_json::to_string(&parsed).map_err(|e| Error::internal(e.to_string()))?;
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if let Ok(key_json) = serde_json::to_string(k.as_ref()) {
            out.push_str(&key_json);
        }
        out.push(':');
        if k.as_ref() == "set" {
            out.push_str(&encoded_set);
        } else {
            out.push_str(v.get());
        }
    }
    out.push('}');
    Ok(Some(out))
}

pub(crate) fn format_set_slice(v: &mut Value, set: &[ExportOverride]) {
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "set".into(),
            Value::Array(
                set.iter()
                    .map(|o| Value::String(format_export_override(o)))
                    .collect(),
            ),
        );
    }
}

pub(crate) fn parse_set_in_value(v: &mut Value) -> Result<()> {
    let Some(obj) = v.as_object_mut() else {
        return Ok(());
    };
    let Some(raw) = obj.get_mut("set") else {
        return Ok(());
    };
    let Value::Array(items) = raw else {
        return Ok(());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        match item {
            Value::String(s) => {
                let o = parse_export_override(&s)?;
                out.push(serde_json::to_value(&o).map_err(|e| Error::internal(e.to_string()))?);
            }
            other => {
                return Err(Error::usage(format!(
                    "invalid --set: expected string, got {other}"
                )));
            }
        }
    }
    *raw = Value::Array(out);
    Ok(())
}

pub(crate) fn format_export_params_set(v: &mut Value, export: &ExportParams) {
    format_set_slice(v, &export.set);
}

pub(crate) fn format_request_set(request: &Request, params: &mut Value) {
    match request {
        Request::Export(
            ExportCommand::ExportPlan(p)
            | ExportCommand::ExportStart(p)
            | ExportCommand::RenderAdd(p)
            | ExportCommand::RenderUpdate { export: p, .. },
        ) => format_export_params_set(params, p),
        Request::Project(ProjectCommand::PresetsSave(p)) => format_set_slice(params, &p.set),
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            if let Some(items) = params.get_mut("commands").and_then(Value::as_array_mut) {
                for (item, cmd) in items.iter_mut().zip(commands) {
                    if let Some(p) = item.get_mut("params") {
                        format_request_set(cmd, p);
                    }
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn parse_request_set_in_value(req: &mut Value) -> Result<()> {
    let Some(method) = req
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(());
    };
    let Some(params) = req.get_mut("params") else {
        return Ok(());
    };
    match method.as_str() {
        "export.plan" | "export.start" | "render.add" | "render.update" | "presets.save" => {
            parse_set_in_value(params)?;
        }
        "apply" => {
            if let Some(items) = params.get_mut("commands").and_then(Value::as_array_mut) {
                for item in items {
                    parse_request_set_in_value(item)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn note_to_json(n: &ExportNote) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("code".into(), Value::String(n.code.clone()));
    obj.insert("message".into(), Value::String(n.message.clone()));
    if n.code == "hdr_tone_mapped" || !n.set.is_empty() {
        obj.insert(
            "set".into(),
            Value::Array(
                n.set
                    .iter()
                    .map(|o| Value::String(format_export_override(o)))
                    .collect(),
            ),
        );
    }
    Value::Object(obj)
}

pub(crate) fn notes_to_json(notes: &[ExportNote]) -> Value {
    Value::Array(notes.iter().map(note_to_json).collect())
}

pub(crate) fn parse_notes_in_value(v: &mut Value) -> Result<()> {
    let Some(Value::Array(notes)) = v.get_mut("notes") else {
        return Ok(());
    };
    for note in notes {
        parse_set_in_value(note)?;
    }
    Ok(())
}

pub(crate) fn format_plan_notes(v: &mut Value, a: &ExportPlanAnswer) {
    match a {
        ExportPlanAnswer::Media(media) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("notes".into(), notes_to_json(&media.notes));
            }
        }
        ExportPlanAnswer::Timeline(t) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("notes".into(), notes_to_json(&t.notes));
            }
        }
    }
}

pub(crate) fn format_start_notes(v: &mut Value, a: &ExportStartAnswer) {
    match a {
        ExportStartAnswer::Media(m) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("notes".into(), notes_to_json(&m.notes));
            }
        }
        ExportStartAnswer::Timeline(t) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("notes".into(), notes_to_json(&t.notes));
            }
        }
        _ => {}
    }
}

pub(crate) fn format_render_start_notes(v: &mut Value, a: &RenderStartAnswer) {
    match a {
        RenderStartAnswer::Started { notes, .. } | RenderStartAnswer::Rendered { notes, .. } => {
            if let Some(obj) = v.as_object_mut()
                && !notes.is_empty()
            {
                obj.insert("notes".into(), notes_to_json(notes));
            }
        }
        _ => {}
    }
}

pub(crate) fn inline_export_override_schema(root: &mut Value) {
    if let Some(defs) = root.get_mut("$defs").and_then(Value::as_object_mut) {
        defs.remove("ExportOverride");
    }
    replace_override_ref(root);
}

fn replace_override_ref(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if map.get("$ref").and_then(Value::as_str) == Some("#/$defs/ExportOverride") {
                map.clear();
                map.insert("type".into(), Value::String("string".into()));
                return;
            }
            for val in map.values_mut() {
                replace_override_ref(val);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                replace_override_ref(val);
            }
        }
        _ => {}
    }
}
