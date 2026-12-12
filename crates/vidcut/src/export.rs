use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};
use vidcut_av::burn::FontSet;
use vidcut_av::export::encode::Availability;
use vidcut_av::export::renderer::Finish;
use vidcut_av::export::{self as engine, Progress, Report};
use vidcut_av::light::{Lights, Span};
use vidcut_core::editor::{media_context, source_context};
use vidcut_core::export::color::{self, ColorChoice, PictureKind, PictureShare};
use vidcut_core::export::metadata::{Measured, PieceMeta};
use vidcut_core::export::{
    Container, EncoderChoice, ExportSettings, FILENAME_DIGITS, FlatPass, HdrMetadata, HdrMode,
    Numbering, Preset, VideoSettings, apply_overrides, builtin_presets, validate,
};
use vidcut_core::fingerprint::short_digest;
use vidcut_core::looks::checked_name;
use vidcut_core::model::{Clip, Cue, Generator, padded_frame};
use vidcut_core::ops::conform::Rates;
use vidcut_core::ops::grade_versions;
use vidcut_core::ops::titles::default_length;
use vidcut_core::otio::{self, Locations};
use vidcut_core::render::{self, RenderPlan};
use vidcut_core::request::{ExportParams, LevelsFrom, SubtitlesAs, UniqueAs};
use vidcut_core::time::{TimeContext, TimeSpec};
use vidcut_core::{Error, ErrorCode, Project, Result};

use crate::bundle;
use crate::paths::{cache_dir, config_dir};

fn read_preset_file_as(path: &Path, name_override: Option<&str>) -> Result<Preset> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let mut value: toml::Table =
        toml::from_str(&text).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let resolved_name = match name_override {
        Some(n) => {
            let trimmed = n.trim();
            if trimmed.is_empty() {
                return Err(Error::usage("a preset needs a name"));
            }
            trimmed.to_string()
        }
        None => match value.get("name") {
            Some(toml::Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(Error::usage("a preset needs a name"));
                }
                trimmed.to_string()
            }
            Some(_) => {
                return Err(Error::usage(format!(
                    "{}: name must be a string",
                    path.display()
                )));
            }
            None => {
                let trimmed = stem.trim();
                if trimmed.is_empty() {
                    return Err(Error::usage("a preset needs a name"));
                }
                trimmed.to_string()
            }
        },
    };
    value.insert("name".into(), toml::Value::String(resolved_name.clone()));
    let title_blank = match value.get("title") {
        None => true,
        Some(toml::Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    if title_blank {
        value.insert("title".into(), toml::Value::String(resolved_name));
    }
    let preset: Preset = toml::Value::Table(value)
        .try_into()
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    validate(&preset.settings)
        .map_err(|e| Error::usage(format!("{}: {}", path.display(), e.message)))?;
    Ok(preset)
}

fn read_preset_file(path: &Path) -> Result<Preset> {
    read_preset_file_as(path, None)
}

pub fn presets() -> Result<Vec<Preset>> {
    let mut all = builtin_presets();
    let dir = config_dir().join("presets");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(all);
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    let mut users = Vec::with_capacity(files.len());
    for path in files {
        users.push(read_preset_file(&path)?);
    }
    users.sort_by(|a, b| a.name.cmp(&b.name));
    for preset in users {
        all.retain(|p| p.name != preset.name);
        all.push(preset);
    }
    Ok(all)
}

fn preset_file_in(dir: &Path, name: &str) -> PathBuf {
    let plain = name.is_ascii()
        && name.len() <= 64
        && name == name.to_ascii_lowercase()
        && checked_name("preset", name).is_ok_and(|n| n == name);
    let stem = if plain {
        name.to_string()
    } else {
        short_digest(name.as_bytes())
    };
    dir.join(format!("{stem}.toml"))
}

fn user_preset_path(name: &str) -> PathBuf {
    preset_file_in(&config_dir().join("presets"), name)
}

pub fn is_user_preset(name: &str) -> bool {
    user_preset_path(name).exists()
}

pub struct PresetSave<'a> {
    pub name: &'a str,
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub quick_export: bool,
    pub settings: Option<&'a ExportSettings>,
    pub from: Option<&'a str>,
    pub set: &'a [String],
    pub overwrite: bool,
    pub dry_run: bool,
}

pub fn save_preset(s: &PresetSave<'_>) -> Result<Value> {
    if s.name.is_empty() {
        return Err(Error::usage("a preset needs a name"));
    }
    let mut settings = match (s.settings, s.from) {
        (Some(settings), None) => settings.clone(),
        (None, Some(from)) => preset(from)?.settings,
        _ => {
            return Err(Error::usage(
                "presets.save needs exactly one of `settings` and `from`",
            ));
        }
    };
    apply_overrides(&mut settings, s.set)?;
    validate(&settings)?;
    let path = user_preset_path(s.name);
    let builtin = builtin_presets().iter().any(|p| p.name == s.name);
    if (path.exists() || builtin) && !s.overwrite {
        return Err(Error::invalid(format!(
            "preset {:?} exists{}; pass overwrite to replace it",
            s.name,
            if builtin { " (built in)" } else { "" }
        )));
    }
    let preset = Preset {
        name: s.name.into(),
        title: s.title.unwrap_or(s.name).into(),
        description: s.description.unwrap_or_default().into(),
        quick_export: s.quick_export,
        family: None,
        turns: false,
        settings,
    };
    if s.dry_run {
        return Ok(json!({ "preset": preset, "path": path }));
    }
    let text = toml::to_string(&preset).map_err(|e| Error::internal(e.to_string()))?;
    let dir = path.parent().expect("has a parent");
    std::fs::create_dir_all(dir).map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
    vidcut_core::temp::write(&path, text.as_bytes())
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    Ok(json!({ "preset": preset, "path": path }))
}

pub fn delete_preset(name: &str, dry_run: bool) -> Result<Value> {
    let path = user_preset_path(name);
    if !path.exists() {
        return Err(if builtin_presets().iter().any(|p| p.name == name) {
            Error::invalid(format!("{name:?} is built in and can't be deleted"))
        } else {
            Error::not_found(format!("no user preset {name:?}"))
        });
    }
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(json!({ "deleted": name, "path": path }))
}

fn export_preset_from(p: &Preset, path: &Path, overwrite: bool, dry_run: bool) -> Result<Value> {
    if path.exists() && !overwrite {
        return Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            path.display()
        )));
    }
    let text = toml::to_string(p).map_err(|e| Error::internal(e.to_string()))?;
    if !dry_run {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        }
        vidcut_core::temp::write(path, text.as_bytes())
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(json!({ "preset": p, "path": path }))
}

pub fn export_preset(name: &str, path: &Path, overwrite: bool, dry_run: bool) -> Result<Value> {
    let p = preset(name)?;
    export_preset_from(&p, path, overwrite, dry_run)
}

fn import_preset_into(
    dir: &Path,
    path: &Path,
    name: Option<&str>,
    overwrite: bool,
    dry_run: bool,
) -> Result<Value> {
    let p = read_preset_file_as(path, name)?;
    let dest = preset_file_in(dir, &p.name);
    let builtin = builtin_presets().iter().any(|b| b.name == p.name);
    if (dest.exists() || builtin) && !overwrite {
        return Err(Error::invalid(format!(
            "preset {:?} exists{}; pass overwrite to replace it",
            p.name,
            if builtin { " (built in)" } else { "" }
        )));
    }
    if dry_run {
        return Ok(json!({ "preset": p, "path": dest }));
    }
    let text = toml::to_string(&p).map_err(|e| Error::internal(e.to_string()))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
    vidcut_core::temp::write(&dest, text.as_bytes())
        .map_err(|e| Error::usage(format!("{}: {e}", dest.display())))?;
    Ok(json!({ "preset": p, "path": dest }))
}

pub fn import_preset(
    path: &Path,
    name: Option<&str>,
    overwrite: bool,
    dry_run: bool,
) -> Result<Value> {
    import_preset_into(
        &config_dir().join("presets"),
        path,
        name,
        overwrite,
        dry_run,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineFormat {
    Otio,
    Bundle(bundle::Kind),
}

impl TimelineFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Otio => "otio",
            Self::Bundle(kind) => kind.name(),
        }
    }
}

pub fn timeline_format(output: &Path) -> Option<TimelineFormat> {
    match bundle::Kind::of(output) {
        Some(kind) => Some(TimelineFormat::Bundle(kind)),
        None => is_otio(output).then_some(TimelineFormat::Otio),
    }
}

pub fn is_otio(output: &Path) -> bool {
    output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("otio"))
}

pub fn timeline_name(p: &Project, project_path: &Path) -> String {
    if let Some(c) = p.open_compound() {
        return c.name.clone();
    }
    match p.timeline() {
        Some(t) => t.name.clone(),
        None => project_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

pub struct Writing<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a mut dyn FnMut(u64, u64),
}

pub fn timeline(
    p: &Project,
    name: &str,
    params: &ExportParams,
    playhead: Option<i64>,
    write: Option<Writing>,
) -> Result<Value> {
    let format =
        timeline_format(&params.output).ok_or_else(|| Error::internal("not a timeline export"))?;
    check_clip_names(params)?;
    if params.per_clip
        || params.audio_only
        || params.preset.is_some()
        || params.settings.is_some()
        || !params.set.is_empty()
        || params.encoder.is_some()
        || params.name.is_some()
        || params.timeline_name
        || params.suffix.is_some()
        || params.subfolder.is_some()
        || params.no_timecode
        || params.start_tc.is_some()
        || params.timeline_effects
        || params.source_resolution
        || !params.more_outputs.is_empty()
    {
        return Err(Error::usage(format!(
            "an .{} export writes the edit, not rendered media: it takes only a range and \
             overwrite",
            format.name()
        )));
    }
    if params
        .subtitles_as
        .is_some_and(|how| how != SubtitlesAs::File)
    {
        return Err(Error::usage(format!(
            "an .{} export has no picture or streams: its subtitles go beside it as files",
            format.name()
        )));
    }
    if params.output.exists() && !params.overwrite {
        return Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            params.output.display()
        )));
    }
    let span = match &params.range {
        Some(r) => Some(p.time_context(playhead).range(r)?),
        None => None,
    };
    let (a, b) = span.unwrap_or((0, p.end()));
    if b <= a {
        return Err(Error::invalid("nothing to export: the range is empty"));
    }
    let subtitles = vidcut_core::subtitles::beside(
        p,
        &params.output,
        (a, b),
        params.subtitles.as_deref(),
        params.subtitle_format,
        true,
    )?;
    refuse_existing(&subtitles, params.overwrite)?;
    let ids = otio::used_media(p, span);
    let items = match format {
        TimelineFormat::Otio => Vec::new(),
        TimelineFormat::Bundle(_) => bundle::plan(p, &ids)?,
    };
    let names: HashMap<String, String> = items
        .iter()
        .map(|i| (i.media.clone(), i.location.clone()))
        .collect();
    let locations = match format {
        TimelineFormat::Otio => Locations::Absolute,
        TimelineFormat::Bundle(_) => Locations::Bundle(&names),
    };
    let clips = p
        .tracks
        .iter()
        .flat_map(|t| t.clips)
        .filter(|c| otio::exported(c, a, b))
        .count();
    let mut summary = json!({
        "path": params.output, "format": format.name(), "range": [a, b], "frames": b - a,
        "clips": clips,
    });
    summary["subtitles"] = subtitle_files(&subtitles);
    if let TimelineFormat::Bundle(_) = format {
        summary["media"] = json!(items.len());
        summary["files"] = json!(items.iter().map(|i| i.files.len()).sum::<usize>());
        summary["bytes"] = json!(items.iter().map(|i| i.bytes).sum::<u64>());
    }
    let mut notes = subtitle_notes(&subtitles);
    for (code, message) in otio::unheard(p, span) {
        notes.push(json!({ "code": code, "message": message }));
    }
    let Some(writing) = write else {
        return Ok(json!({
            "preset": null, "format": format.name(), "outputs": [summary], "notes": notes,
        }));
    };
    let fonts = FontSet::of(&p.fonts());
    let family = fonts.usual_family();
    let drawn = |t: &vidcut_core::model::Title| otio::titles::Drawn {
        family: family.clone(),
        backing: vidcut_av::burn::backing_box(&fonts, t, p.width(), p.height()),
    };
    let doc = otio::export_drawn(p, name, span, locations, &drawn)?;
    let text =
        serde_json::to_string_pretty(&doc).map_err(|e| Error::internal(e.to_string()))? + "\n";
    match format {
        TimelineFormat::Otio => {
            vidcut_core::temp::write(&params.output, text.as_bytes())
                .map_err(|e| Error::usage(format!("{}: {e}", params.output.display())))?;
        }
        TimelineFormat::Bundle(kind) => bundle::write(
            kind,
            &params.output,
            &text,
            &items,
            params.overwrite,
            writing.cancel,
            writing.progress,
        )?,
    }
    write_subtitles(&subtitles)?;
    Ok(json!({ "outputs": [summary], "notes": notes }))
}

pub fn refuse_existing(files: &[vidcut_core::subtitles::Beside], overwrite: bool) -> Result<()> {
    match files.iter().find(|f| f.path.exists()) {
        Some(f) if !overwrite => Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            f.path.display()
        ))),
        _ => Ok(()),
    }
}

pub fn subtitle_files(files: &[vidcut_core::subtitles::Beside]) -> Value {
    json!(
        files
            .iter()
            .map(|f| {
                let mut v = json!({ "path": f.path, "track": f.track, "cues": f.cues });
                if !f.warnings.is_empty() {
                    v["warnings"] = json!(f.warnings);
                }
                v
            })
            .collect::<Vec<_>>()
    )
}

pub fn subtitle_notes(files: &[vidcut_core::subtitles::Beside]) -> Vec<Value> {
    files
        .iter()
        .flat_map(|f| {
            let name = f
                .path
                .file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned());
            f.warnings.iter().map(
                move |w| json!({ "code": "subtitles_cut_off", "message": format!("{name}: {w}") }),
            )
        })
        .collect()
}

pub fn write_subtitles(files: &[vidcut_core::subtitles::Beside]) -> Result<()> {
    for f in files {
        vidcut_core::temp::write(&f.path, f.text.as_bytes())
            .map_err(|e| Error::usage(format!("{}: {e}", f.path.display())))?;
    }
    Ok(())
}

pub fn subtitles_beside(
    p: &Project,
    prepared: &Prepared,
    params: &ExportParams,
) -> Result<Vec<vidcut_core::subtitles::Beside>> {
    let mut all = Vec::new();
    if params
        .subtitles_as
        .is_some_and(|how| how != SubtitlesAs::File)
    {
        return Ok(all);
    }
    for o in &prepared.outputs {
        all.extend(vidcut_core::subtitles::beside(
            p,
            &o.path,
            o.range,
            params.subtitles.as_deref(),
            params.subtitle_format,
            false,
        )?);
    }
    Ok(all)
}

fn preset(name: &str) -> Result<Preset> {
    presets()?
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| Error::not_found(format!("no preset {name:?}; see `vidcut presets list`")))
}

pub(crate) fn usual_preset(params: &ExportParams) -> &'static str {
    match params.per_clip {
        true => "h264-master",
        false => default_preset(&params.output),
    }
}

fn default_preset(output: &Path) -> &'static str {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Container::from_extension)
    {
        Some(Container::Wav) => "audio-wav",
        Some(Container::Flac) => "audio-flac",
        Some(Container::Mp3) => "audio-mp3",
        Some(Container::M4a) => "audio-aac",
        Some(Container::Ogg) => "audio-opus",
        Some(Container::Webm) => "vp9-webm",
        Some(Container::Tiff) => "tiff",
        Some(Container::Exr) => "openexr",
        _ => "h264-master",
    }
}

pub struct Output {
    pub clip: Option<String>,
    pub plan: RenderPlan,
    pub range: (i64, i64),
    pub path: PathBuf,
    pub numbering: Numbering,
    pub settings: ExportSettings,
    pub color: Option<ColorChoice>,
    pub metadata: Option<vidcut_core::export::metadata::MetadataChoice>,
    pub hdr10plus_shots: Option<Vec<engine::ShotHdr10Plus>>,
    pub subtitles: engine::subtitles::Subtitles,
    pub more: Vec<More>,
}

pub struct More {
    pub path: PathBuf,
    pub numbering: Numbering,
    pub asked: ExportSettings,
    pub settings: ExportSettings,
    pub data_burn_in: vidcut_core::export::DataBurnIn,
    pub color: Option<ColorChoice>,
    pub metadata: Option<vidcut_core::export::metadata::MetadataChoice>,
    pub hdr10plus_shots: Option<Vec<engine::ShotHdr10Plus>>,
}

impl More {
    pub fn written(&self) -> PathBuf {
        self.settings.first_file(&self.path, &self.numbering)
    }
}

fn subtitle_tracks(p: &Project, params: &ExportParams, how: SubtitlesAs) -> Result<Vec<usize>> {
    let chosen: Vec<usize> = match &params.subtitles {
        Some(ids) => ids
            .iter()
            .map(|id| {
                p.subtitle_index(id)
                    .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))
            })
            .collect::<Result<_>>()?,
        None => p
            .subtitles
            .iter()
            .position(|t| t.shown)
            .into_iter()
            .collect(),
    };
    let what = match how {
        SubtitlesAs::Burn => "burn in",
        _ => "put in the file",
    };
    if chosen.is_empty()
        && !(how == SubtitlesAs::Burn
            && params.subtitles.is_none()
            && !vidcut_core::ops::nested::nested_subtitles(p).is_empty())
    {
        return Err(Error::invalid(format!(
            "no subtitle track is shown to {what}; name one in subtitles"
        )));
    }
    if how == SubtitlesAs::Burn && chosen.len() > 1 {
        return Err(Error::usage(
            "subtitles burn in one track at a time; name one in subtitles",
        ));
    }
    Ok(chosen)
}

fn export_cues(
    p: &Project,
    cues: &[Cue],
    (a, b): (i64, i64),
    rates: Option<Rates>,
) -> Vec<engine::subtitles::Cue> {
    let at_rate = |c: &Cue| {
        let mut c = c.clone();
        if let Some(r) = rates {
            vidcut_core::ops::conform::cue(&mut c, r);
        }
        c
    };
    cues.iter()
        .map(at_rate)
        .filter(|c| c.start < b && c.end() > a && !c.text.trim().is_empty())
        .map(|c| {
            let cut = c.start.max(a) - c.start;
            let mut keyed = c.clone();
            keyed.move_keys(-cut);
            engine::subtitles::Cue {
                start: c.start.max(a) - a,
                end: c.end().min(b) - a,
                text: c.text.clone(),
                place: c.place,
                words: c.times().into_iter().map(|w| (w - cut).max(0)).collect(),
                word_styles: c.words.iter().map(|w| w.style.clone()).collect(),
                color: p.speakers.color_of(&c),
                style: c.style.clone(),
                picture: keyed.picture.as_deref().cloned(),
            }
        })
        .collect()
}

fn subtitle_track(
    p: &Project,
    ti: usize,
    range: (i64, i64),
    rates: Option<Rates>,
) -> engine::subtitles::Track {
    let t = &p.subtitles[ti];
    engine::subtitles::Track {
        id: t.id.clone(),
        name: t.display_name(),
        language: t.language.clone(),
        shown: t.shown,
        style: t.style.clone(),
        cues: export_cues(p, &t.cues, range, rates),
    }
}

fn burn_track(
    p: &Project,
    ti: Option<usize>,
    range: (i64, i64),
    rates: Option<Rates>,
) -> Option<engine::subtitles::Track> {
    let nested = vidcut_core::ops::nested::nested_subtitles(p);
    match ti {
        Some(ti) if nested.is_empty() => Some(subtitle_track(p, ti, range, rates)),
        Some(ti) => {
            let t = &p.subtitles[ti];
            let (style, cues) =
                vidcut_core::ops::nested::merge_subtitles(p, &t.style, &t.cues, nested);
            Some(engine::subtitles::Track {
                id: t.id.clone(),
                name: t.display_name(),
                language: t.language.clone(),
                shown: t.shown,
                style,
                cues: export_cues(p, &cues, range, rates),
            })
        }
        None if !nested.is_empty() => Some(engine::subtitles::Track {
            id: String::new(),
            name: String::new(),
            language: None,
            shown: true,
            style: vidcut_core::model::SubtitleStyle::default(),
            cues: export_cues(p, &nested, range, rates),
        }),
        None => None,
    }
}

fn add_subtitles(
    p: &Project,
    params: &ExportParams,
    settings: &ExportSettings,
    outputs: &mut [Output],
) -> Result<()> {
    let how = params.subtitles_as.unwrap_or(SubtitlesAs::File);
    if how == SubtitlesAs::File {
        return Ok(());
    }
    if params.subtitle_format.is_some() {
        return Err(Error::usage(
            "subtitle_format is for subtitle files; a stream takes the container's format",
        ));
    }
    let tracks = subtitle_tracks(p, params, how)?;
    match how {
        SubtitlesAs::Stream if settings.container.subtitle_codec().is_none() => {
            let burn = if settings.video.is_some() {
                ", or burn the subtitles in"
            } else {
                ""
            };
            return Err(Error::usage(format!(
                ".{} files hold no subtitle streams: export to .mp4, .mov, .m4a, .mkv or \
                 .webm{burn}",
                settings.container.extension()
            )));
        }
        SubtitlesAs::Burn if settings.video.is_none() => {
            return Err(Error::usage(
                "an export without video has no picture to burn subtitles into",
            ));
        }
        _ => {}
    }
    for o in outputs {
        let range = o.plan.range;
        let rates = Rates::new(p.fps(), o.plan.fps);
        o.subtitles = match how {
            SubtitlesAs::Burn => engine::subtitles::Subtitles {
                streams: Vec::new(),
                burn: burn_track(p, tracks.first().copied(), range, rates),
            },
            _ => engine::subtitles::Subtitles {
                streams: tracks
                    .iter()
                    .map(|&ti| subtitle_track(p, ti, range, rates))
                    .collect(),
                burn: None,
            },
        };
    }
    Ok(())
}

struct Files<'a> {
    settings: &'a ExportSettings,
    path: &'a Path,
    numbering: &'a Numbering,
    frames: i64,
}

impl Files<'_> {
    fn named(&self) -> Result<()> {
        let last = self.frames.max(1) - 1;
        let file = match self.settings.container.image_sequence() {
            true => {
                self.settings
                    .numbered_file(self.path, self.numbering, self.numbering.first + last)
            }
            false => self.path.to_path_buf(),
        };
        match file.try_exists() {
            Ok(_) => Ok(()),
            Err(e) => Err(Error::usage(format!("{}: {e}", file.display()))),
        }
    }

    fn taken(&self) -> Option<PathBuf> {
        if !self.settings.container.image_sequence() {
            return Some(self.path.to_path_buf()).filter(|file| file.exists());
        }
        let numbers = self.numbering.first..self.numbering.first + self.frames;
        let first = self
            .settings
            .numbered_file(self.path, self.numbering, numbers.start);
        let dir = first
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let suffix = self.numbering.suffix.as_bytes();
        std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
            let name = entry.file_name();
            let name = name.as_encoded_bytes();
            let stem = &name[..name.iter().rposition(|&b| b == b'.')?];
            let stem = stem.strip_suffix(suffix)?;
            let run =
                &stem[stem.len() - stem.iter().rev().take_while(|b| b.is_ascii_digit()).count()..];
            (1..=run.len().min(18))
                .filter(|&k| k == 1 || run[run.len() - k] != b'0')
                .filter_map(|k| {
                    std::str::from_utf8(&run[run.len() - k..])
                        .ok()?
                        .parse::<i64>()
                        .ok()
                })
                .filter(|n| numbers.contains(n))
                .map(|n| self.settings.numbered_file(self.path, self.numbering, n))
                .find(|file| file.exists())
        })
    }
}

impl Output {
    pub fn written(&self) -> PathBuf {
        self.settings.first_file(&self.path, &self.numbering)
    }

    fn files(&self) -> impl Iterator<Item = Files<'_>> {
        let first = Files {
            settings: &self.settings,
            path: &self.path,
            numbering: &self.numbering,
            frames: self.plan.frames,
        };
        let more = self.more.iter().map(|m| Files {
            settings: &m.settings,
            path: &m.path,
            numbering: &m.numbering,
            frames: self.plan.frames,
        });
        std::iter::once(first).chain(more)
    }

    fn named(&self) -> Result<()> {
        self.files().try_for_each(|f| f.named())
    }

    pub(crate) fn taken(&self) -> Vec<PathBuf> {
        self.files().filter_map(|f| f.taken()).collect()
    }
}

pub struct Prepared {
    pub settings: ExportSettings,
    pub preset: Option<String>,
    pub outputs: Vec<Output>,
    pub encoder_changed: Option<String>,
    pub offline: Vec<String>,
    pub proxies_used: Vec<String>,
    pub unheard_reverb: Vec<String>,
}

const DEFAULT_REEL: &str = "DefaultReelNum";

fn bad_filename_char(c: char) -> bool {
    matches!(
        c,
        '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\0'
    ) || c.is_control()
}

fn sanitize_reel(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.is_empty() { DEFAULT_REEL.into() } else { s }
}

pub fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.is_empty() { "clip".into() } else { s }
}

fn sanitize_suffix(suffix: &str) -> String {
    let s: String = suffix
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    s.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

struct NameTags<'a> {
    timeline: &'a str,
    width: u32,
    height: u32,
    fps: vidcut_core::time::Rational,
    codec: &'a str,
    format: &'a str,
    source: Option<&'a str>,
    clip: Option<&'a str>,
    version: Option<&'a str>,
    index: Option<usize>,
}

fn match_percent_tag<'a>(rest: &str, table: &[(&str, &'a str); 9]) -> Option<(usize, &'a str)> {
    table.iter().find_map(|&(key, val)| {
        let tail = rest.get(key.len()..)?;
        let prefix = rest.get(..key.len())?;
        let boundary = tail
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        (prefix.eq_ignore_ascii_case(key) && boundary).then_some((key.len(), val))
    })
}

fn expand_tags(text: &str, tags: &NameTags<'_>) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let resolution = format!("{}x{}", tags.width, tags.height);
    let rate = tags.fps.decimal();
    let index = tags.index.map(|n| n.to_string()).unwrap_or_default();
    let table: [(&str, &str); 9] = [
        ("%Timeline Index", &index),
        ("%Timeline Name", tags.timeline),
        ("%Version Name", tags.version.unwrap_or_default()),
        ("%Source Name", tags.source.unwrap_or_default()),
        ("%Video Codec", tags.codec),
        ("%Frame Rate", &rate),
        ("%Resolution", &resolution),
        ("%Clip Name", tags.clip.unwrap_or_default()),
        ("%Format", tags.format),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match match_percent_tag(rest, &table) {
            Some((len, val)) => {
                out.push_str(val);
                rest = &rest[len..];
            }
            None => {
                out.push('%');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn open_timeline_title(p: &Project) -> &str {
    if let Some(c) = p.open_compound() {
        return &c.name;
    }
    p.timeline().map_or("Timeline", |t| t.name.as_str())
}

struct ClipName<'a> {
    index: usize,
    name: &'a str,
    clip: &'a str,
    media: &'a str,
    source: &'a Path,
    place: String,
    reel: Option<String>,
    folder: Option<String>,
    alt: Option<String>,
    count: i64,
}

fn file_name(template: &str, c: &ClipName, source: &str, tags: &NameTags<'_>) -> String {
    let resolution = format!("{}x{}", tags.width, tags.height);
    let rate = tags.fps.decimal();
    let index = c.index.to_string();
    let tag_index = tags.index.map(|n| n.to_string()).unwrap_or_default();
    let table: [(&str, &str); 9] = [
        ("%Timeline Index", &tag_index),
        ("%Timeline Name", tags.timeline),
        ("%Version Name", tags.version.unwrap_or_default()),
        ("%Source Name", tags.source.unwrap_or_default()),
        ("%Video Codec", tags.codec),
        ("%Frame Rate", &rate),
        ("%Resolution", &resolution),
        ("%Clip Name", tags.clip.unwrap_or_default()),
        ("%Format", tags.format),
    ];
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find(['{', '%']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('%') {
            match match_percent_tag(rest, &table) {
                Some((len, val)) => {
                    out.push_str(val);
                    rest = &rest[len..];
                }
                None => {
                    out.push('%');
                    rest = &rest[1..];
                }
            }
            continue;
        }
        let brace = [
            ("{source}", source),
            ("{name}", c.name),
            ("{clip}", c.clip),
            ("{media}", c.media),
            ("{index}", &index),
        ]
        .into_iter()
        .find(|&(key, _)| rest.starts_with(key));
        if let Some((key, val)) = brace {
            out.push_str(val);
            rest = &rest[key.len()..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("{index:0")
            && let Some(end) = after.find('}')
        {
            let width: usize = after[..end].parse().unwrap_or(1);
            out.push_str(&padded_frame(c.index as u64, width));
            rest = &after[end + 1..];
            continue;
        }
        out.push('{');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

fn clip_path(
    params: &ExportParams,
    settings: &ExportSettings,
    c: &ClipName,
    tags: &NameTags<'_>,
) -> Result<(PathBuf, &'static str, String)> {
    let source = c.source.file_stem().unwrap_or_default().to_string_lossy();
    let seq = settings.container.image_sequence();
    let (stem, separator, frame_suffix) = if seq {
        let mut stem = match params.source_names {
            true => source.to_string(),
            false => file_name(
                params.name.as_deref().unwrap_or("{source}"),
                c,
                &source,
                tags,
            ),
        };
        if params.unique.is_some() {
            stem = format!("{}_{stem}", c.place);
        }
        let stem = sanitize(&stem);
        let separator = if params.source_names {
            "."
        } else if stem.ends_with(|ch: char| ch.is_ascii_digit()) {
            "_"
        } else {
            ""
        };
        let frame_suffix = params
            .suffix
            .as_deref()
            .filter(|_| !params.source_names)
            .map(|s| sanitize_suffix(&expand_tags(s, tags)))
            .unwrap_or_default();
        (stem, separator, frame_suffix)
    } else {
        let mut stem = match params.source_names {
            true => source.to_string(),
            false => file_name(
                params.name.as_deref().unwrap_or("{source}"),
                c,
                &source,
                tags,
            ),
        };
        if !params.source_names && !params.no_frame_count {
            if stem.ends_with(|ch: char| ch.is_ascii_digit()) {
                stem.push('_');
            }
            let digits = settings.video.as_ref().and_then(|v| v.filename_digits);
            let digits = usize::from(digits.unwrap_or(FILENAME_DIGITS));
            stem.push_str(&padded_frame(c.count.max(0) as u64, digits));
        }
        if let Some(suffix) = params.suffix.as_deref().filter(|_| !params.source_names) {
            stem.push_str(&expand_tags(suffix, tags));
        }
        stem = match params.unique {
            Some(UniqueAs::Prefix) => format!("{}_{stem}", c.place),
            Some(UniqueAs::Suffix) => format!("{stem}_{}", c.place),
            None => stem,
        };
        (sanitize(&stem), "", String::new())
    };
    let mut dir = params.output.clone();
    let from = c.source.parent().unwrap_or(Path::new(""));
    dir.push(kept_levels(from, params.source_levels, params.levels_from)?);
    if let Some(reel) = &c.reel {
        dir.push(reel);
    }
    if let Some(folder) = &c.folder {
        dir.push(folder);
    }
    if let Some(sub) = params.subfolder.as_deref() {
        dir.push(sub.trim());
    }
    if let Some(alt) = &c.alt {
        dir.push(sanitize(alt));
    }
    Ok((
        dir.join(format!("{stem}.{}", settings.container.extension())),
        separator,
        frame_suffix,
    ))
}

struct SinglePaths {
    output: PathBuf,
    base_dir: PathBuf,
    stem: String,
    suffix: String,
}

fn single_paths(
    params: &ExportParams,
    settings: &ExportSettings,
    tags: &NameTags<'_>,
) -> SinglePaths {
    let raw_ext = params.output.extension().and_then(|e| e.to_str());
    let known_ext = raw_ext.and_then(Container::from_extension);
    let as_dir = params.timeline_name && known_ext.is_none();
    let base_dir = if as_dir {
        params.output.clone()
    } else {
        params
            .output
            .parent()
            .unwrap_or(Path::new(""))
            .to_path_buf()
    };
    let orig_stem = if as_dir {
        String::new()
    } else if known_ext.is_some() {
        params
            .output
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        params
            .output
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let expanded_stem = match params.timeline_name {
        true => sanitize(tags.timeline),
        false => expand_tags(&orig_stem, tags),
    };
    let suffix = params
        .suffix
        .as_deref()
        .map(|s| sanitize_suffix(&expand_tags(s, tags)))
        .unwrap_or_default();
    let untouched = !params.timeline_name
        && params.suffix.is_none()
        && params.subfolder.is_none()
        && expanded_stem == orig_stem;
    if untouched {
        return SinglePaths {
            output: params.output.clone(),
            base_dir,
            stem: orig_stem,
            suffix: String::new(),
        };
    }
    let stem = if params.timeline_name || expanded_stem != orig_stem {
        sanitize(&expanded_stem)
    } else {
        orig_stem
    };
    let ext = match (known_ext, raw_ext) {
        (Some(_), Some(ext)) => ext,
        _ => settings.container.extension(),
    };
    let dir = match params
        .subfolder
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sub) => base_dir.join(sub),
        None => base_dir.clone(),
    };
    let name = if settings.container.image_sequence() {
        format!("{stem}.{ext}")
    } else {
        format!("{stem}{suffix}.{ext}")
    };
    SinglePaths {
        output: dir.join(name),
        base_dir,
        stem,
        suffix,
    }
}

pub fn resolved_job_target(
    params: &ExportParams,
    timeline_id: &str,
    timeline_name: Option<&str>,
    project: Option<&Project>,
    recorded: Option<&[PathBuf]>,
) -> (PathBuf, bool) {
    if let Some(first) = recorded.and_then(|r| r.first()) {
        return (first.clone(), first.is_dir());
    }
    if params.per_clip {
        let mut dir = params.output.clone();
        let plain_root = params.source_levels == 0
            && !params.separate_folders
            && !params.commercial
            && !params.reel_folders
            && !params.clip_folders
            && !params.version_folders;
        if plain_root
            && let Some(sub) = params
                .subfolder
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            dir = dir.join(sub);
        }
        return (dir, true);
    }
    let tl = project.and_then(|p| p.timelines.iter().find(|t| t.id == timeline_id));
    let (width, height, fps) = match (tl.and_then(|t| t.own.as_ref()), project) {
        (Some(own), _) => (own.width, own.height, own.fps),
        (None, Some(p)) => (p.width(), p.height(), p.fps()),
        (None, None) => (
            1920,
            1080,
            vidcut_core::time::Rational::new(24, 1).expect("24/1"),
        ),
    };
    let tl_title = timeline_name
        .or_else(|| tl.map(|t| t.name.as_str()))
        .unwrap_or("Timeline 1");
    let fallback_settings = || ExportSettings {
        container: Container::Mp4,
        video: None,
        audio: None,
        declick: false,
        render_speed: None,
    };
    let mut settings = match (&params.settings, &params.preset) {
        (Some(s), None) => s.clone(),
        (None, Some(name)) => preset(name)
            .map(|p| p.settings_for((width, height)))
            .unwrap_or_else(|_| fallback_settings()),
        _ => preset(usual_preset(params))
            .map(|p| p.settings_for((width, height)))
            .unwrap_or_else(|_| fallback_settings()),
    };
    let _ = apply_overrides(&mut settings, &params.set);
    if let Some(enc) = params.encoder
        && let Some(v) = settings.video.as_mut()
    {
        v.encoder = enc;
    }
    if let Some(c) = params
        .output
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Container::from_extension)
    {
        settings.container = c;
    }
    if params.audio_only || settings.container.audio_only() {
        settings.video = None;
    }
    let (out_w, out_h) = settings
        .video
        .as_ref()
        .map_or((width, height), |v| v.written_size((width, height)));
    let codec_title = settings.video.as_ref().map_or("Audio", |v| v.codec.title());
    let format_name = settings.container.extension().to_ascii_uppercase();
    let tags = NameTags {
        timeline: tl_title,
        width: out_w,
        height: out_h,
        fps,
        codec: codec_title,
        format: &format_name,
        source: None,
        clip: None,
        version: None,
        index: None,
    };
    (single_paths(params, &settings, &tags).output, false)
}

pub fn kept_levels(dir: &Path, levels: u32, from: LevelsFrom) -> Result<PathBuf> {
    use std::path::{Component, Prefix};
    if levels == 0 {
        return Ok(PathBuf::new());
    }
    let names: Vec<_> = dir
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let n = levels as usize;
    match from {
        LevelsFrom::Tail => Ok(names[names.len().saturating_sub(n)..].iter().collect()),
        LevelsFrom::Head => {
            let disk = dir.components().next().is_some_and(|c| {
                matches!(c, Component::Prefix(p) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            });
            if !disk {
                return Err(Error::usage(format!(
                    "{}: levels_from head needs a path with a drive letter",
                    dir.display()
                )));
            }
            Ok(names[(n - 1).min(names.len())..].iter().collect())
        }
    }
}

pub fn preserved_path_preview(source: &Path, levels: u32, from: LevelsFrom) -> Option<String> {
    if levels == 0 {
        return None;
    }
    let parent = source.parent().unwrap_or(Path::new(""));
    let rel = kept_levels(parent, levels, from).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(format!("{}{}", std::path::MAIN_SEPARATOR, rel.display()))
}

fn check_clip_names(params: &ExportParams) -> Result<()> {
    let per_clip_only = params.name.is_some()
        || params.source_names
        || params.no_frame_count
        || params.unique.is_some()
        || params.separate_folders
        || params.source_levels > 0
        || params.levels_from != LevelsFrom::Tail
        || params.timeline_effects
        || params.source_resolution;
    if !params.per_clip && per_clip_only {
        return Err(Error::usage(
            "name, source_names, no_frame_count, unique, separate_folders, source_levels, \
             levels_from, timeline_effects and source_resolution are for per_clip",
        ));
    }
    if params.per_clip && params.timeline_name {
        return Err(Error::usage(
            "timeline_name is for single-clip exports, not per_clip",
        ));
    }
    if params.per_clip && params.start_tc.is_some() {
        return Err(Error::usage(
            "start_tc is for single-clip exports, not per_clip",
        ));
    }
    let commercial = params.alt_offset.is_some()
        || params.reel_folders
        || params.clip_folders
        || params.version_folders;
    if commercial && !params.commercial {
        return Err(Error::usage(
            "alt_offset, reel_folders, clip_folders and version_folders are for commercial",
        ));
    }
    if params.commercial && !params.per_clip {
        return Err(Error::usage("commercial is for per_clip"));
    }
    if params.commercial && params.separate_folders {
        return Err(Error::usage(
            "separate_folders is not for commercial: give clip_folders",
        ));
    }
    if let Some(sub) = params.subfolder.as_deref() {
        let plain = Path::new(sub.trim())
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain || sub.trim().is_empty() {
            return Err(Error::usage(format!(
                "subfolder {sub:?} must be a folder name or a relative path, with no .."
            )));
        }
    }
    Ok(())
}

pub fn refuse_written_twice(params: &ExportParams) -> Result<()> {
    if params.more_outputs.is_empty() {
        return Ok(());
    }
    let known_ext = params
        .output
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Container::from_extension);
    let mut settings = match (&params.settings, &params.preset) {
        (Some(s), None) => Some(s.clone()),
        (None, Some(n)) => preset(n).ok().map(|p| p.settings),
        (None, None) => preset(usual_preset(params)).ok().map(|p| p.settings),
        (Some(_), Some(_)) => None,
    };
    if let Some(s) = settings.as_mut() {
        let _ = apply_overrides(s, &params.set);
        if !params.per_clip
            && let Some(c) = known_ext
        {
            s.container = c;
        }
    }
    let ext = settings.as_ref().map_or("mov", |s| s.container.extension());
    let has_tag = params
        .output
        .file_name()
        .is_some_and(|n| n.to_string_lossy().contains('%'));
    let base = if !params.per_clip && params.timeline_name && known_ext.is_none() {
        params.output.join(format!("timeline.{ext}"))
    } else if !params.per_clip
        && known_ext.is_none()
        && (params.suffix.is_some() || params.subfolder.is_some() || has_tag)
    {
        let mut name = params.output.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(ext);
        params.output.with_file_name(name)
    } else {
        params.output.clone()
    };
    match vidcut_core::export::written_twice_in(
        &base,
        params.subfolder.as_deref(),
        &params.more_outputs,
    ) {
        Some(path) => Err(Error::invalid(format!(
            "two outputs write {}: give each more output a folder of its own",
            path.display()
        ))),
        None => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreRefused {
    PerClip,
    NoVideo,
    Bypass,
    TwoRuns,
}

impl MoreRefused {
    pub fn message(self) -> &'static str {
        match self {
            Self::PerClip => "vidcut does not combine more_outputs with per_clip yet",
            Self::NoVideo => "more_outputs need the video of output",
            Self::Bypass => "vidcut does not combine more_outputs with video.bypass_reencode yet",
            Self::TwoRuns => "more_outputs need one run of the encoder: set video.passes to 1",
        }
    }
}

pub fn more_refused(per_clip: bool, settings: &ExportSettings) -> Option<MoreRefused> {
    use vidcut_core::export::EncoderChoice;
    if per_clip {
        return Some(MoreRefused::PerClip);
    }
    let Some(v) = &settings.video else {
        return Some(MoreRefused::NoVideo);
    };
    if v.bypass_reencode {
        return Some(MoreRefused::Bypass);
    }
    let two = match v.passes {
        Some(n) => n == 2,
        None => v.bitrate.is_some(),
    };
    let runs_twice =
        v.encoder == EncoderChoice::Cpu && vidcut_av::export::encode::cpu_runs_twice(v.codec);
    (two && runs_twice).then_some(MoreRefused::TwoRuns)
}

fn more_outputs(
    params: &ExportParams,
    settings: &ExportSettings,
    first: &Numbering,
    single: Option<&SinglePaths>,
) -> Result<Vec<More>> {
    if params.more_outputs.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(why) = more_refused(params.per_clip, settings) {
        return Err(Error::usage(why.message()));
    }
    let streams = params.subtitles_as == Some(SubtitlesAs::Stream);
    let mut out = Vec::new();
    for (i, m) in params.more_outputs.iter().enumerate() {
        let at = |e: Error| Error::new(e.code, format!("more_outputs[{i}]: {}", e.message));
        m.check().map_err(at)?;
        let asked = m.settings(settings);
        validate(&asked).map_err(at)?;
        if streams && m.container.subtitle_codec().is_none() {
            return Err(Error::usage(format!(
                "more_outputs[{i}]: .{} files hold no subtitle streams",
                m.container.extension()
            )));
        }
        let mut numbering = asked.numbering(first.record, first.drop_frame);
        numbering.timecode = first.timecode;
        let path = match single {
            Some(s) => {
                let dir = match m.folder() {
                    Some(folder) => s.base_dir.join(folder),
                    None => s.base_dir.clone(),
                };
                if m.container.image_sequence() {
                    numbering.separator = if s.stem.ends_with(|ch: char| ch.is_ascii_digit()) {
                        "_"
                    } else {
                        ""
                    };
                    numbering.suffix = s.suffix.clone();
                    dir.join(format!("{}.{}", s.stem, m.container.extension()))
                } else {
                    dir.join(format!(
                        "{}{}.{}",
                        s.stem,
                        s.suffix,
                        m.container.extension()
                    ))
                }
            }
            None => m.path(&params.output),
        };
        out.push(More {
            path,
            numbering,
            settings: asked.clone(),
            asked,
            data_burn_in: m.data_burn_in,
            color: None,
            metadata: None,
            hdr10plus_shots: None,
        });
    }
    Ok(out)
}

fn chosen_clips(
    p: &Project,
    params: &ExportParams,
    range: (i64, i64),
) -> Result<Option<Vec<String>>> {
    let some = params.clip_filter.is_some() || !params.clips.is_empty();
    if some && !params.per_clip {
        return Err(Error::usage("clips and clip_filter need per_clip"));
    }
    if params.clip_filter.is_some() && !params.clips.is_empty() {
        return Err(Error::usage("give clips or clip_filter, not both"));
    }
    if let Some(f) = &params.clip_filter {
        return vidcut_core::ops::clip_filter::met(p, f, range).map(Some);
    }
    for id in &params.clips {
        let c = p
            .clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if c.start >= range.1 || c.end() <= range.0 {
            return Err(Error::invalid(format!(
                "clip {id} has no frame in the range"
            )));
        }
    }
    Ok((!params.clips.is_empty()).then(|| params.clips.clone()))
}

pub fn prepare(
    p: &Project,
    params: &ExportParams,
    playhead: Option<i64>,
    proxies: &Path,
) -> Result<Prepared> {
    let timeline = (p.width(), p.height());
    let (mut settings, preset_name) = match (&params.settings, &params.preset) {
        (Some(s), None) => (s.clone(), None),
        (None, Some(name)) => (preset(name)?.settings_for(timeline), Some(name.clone())),
        (None, None) => {
            let ext = params.output.extension().and_then(|e| e.to_str());
            if !params.per_clip
                && !params.timeline_name
                && let Some(ext) = ext.filter(|e| Container::from_extension(e).is_none())
            {
                return Err(Error::usage(format!(
                    "{}: vidcut doesn't export .{ext} files; name the file .mp4, .mov, .mkv, \
                     .webm, .tif, .exr, .m4a, .mp3, .flac, .wav or .ogg (or .otio, .otioz or \
                     .otiod for a timeline), or give a preset",
                    params.output.display()
                )));
            }
            let name = usual_preset(params);
            (preset(name)?.settings_for(timeline), Some(name.to_string()))
        }
        (Some(_), Some(_)) => {
            return Err(Error::usage("give either a preset or settings, not both"));
        }
    };
    apply_overrides(&mut settings, &params.set)?;
    check_clip_names(params)?;
    if let Some(enc) = params.encoder
        && let Some(v) = settings.video.as_mut()
    {
        v.encoder = enc;
    }
    if !params.per_clip
        && let Some(c) = params
            .output
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Container::from_extension)
    {
        settings.container = c;
    }
    if params.audio_only || settings.container.audio_only() {
        settings.video = None;
    }
    if params.per_clip
        && params.source_resolution
        && let Some(v) = settings.video.as_mut()
    {
        v.width = None;
        v.height = None;
    }
    validate(&settings)?;
    if !params.per_clip
        && !settings.container.image_sequence()
        && settings
            .video
            .as_ref()
            .is_some_and(|v| v.filename_digits.is_some())
    {
        return Err(Error::usage(format!(
            "video.filename_digits is for per_clip and for TIFF and OpenEXR: one .{} file has no \
             frame number in its name",
            settings.container.extension()
        )));
    }

    let end = p.end();
    if end == 0 {
        return Err(Error::invalid("the timeline is empty: nothing to export"));
    }
    let ctx: TimeContext = p.time_context(playhead);
    let (a, b) = match &params.range {
        Some(r) => ctx.range(r)?,
        None => match (p.marks.mark_in, p.marks.mark_out) {
            (Some(i), Some(o)) => (i, o),
            _ => (0, end),
        },
    };
    let (a, b) = (a.max(0), b.min(end));
    if b <= a {
        return Err(Error::invalid(format!("nothing to export in {a}..{b}")));
    }

    let mut proj = p.clone();
    let mut bus = 0;
    if let Some(audio) = &settings.audio {
        let buses = p.buses();
        let tracks = audio.tracks();
        let mut first = None;
        for t in tracks.iter() {
            let k = vidcut_core::model::Bus::position(&buses, &t.bus)
                .ok_or_else(|| Error::not_found(format!("no bus {}", t.bus)))?;
            let all = u16::try_from(buses[k].format.channels()).unwrap_or(u16::MAX);
            let channels = t.channels.unwrap_or(all);
            let rate = p.settings.sample_rate;
            let enc = vidcut_av::export::encode::resolve_audio(audio, rate, channels)
                .map_err(|e| av_error(&e, ErrorCode::Export, String::new()))?;
            first.get_or_insert((k, enc));
        }
        if let Some((k, enc)) = first {
            bus = k;
            proj.settings.sample_rate = enc.rate;
            proj.settings.channels = enc.channels;
        }
    }
    let flat = (settings.video.as_ref()).map_or(FlatPass::Off, |v| v.flat_pass);
    let graded = params.commercial.then(|| proj.clone());
    grade_versions::flat_passed(&mut proj, flat);
    let offset = match &params.alt_offset {
        Some(d) => d.frames(&ctx, 0).map_err(Error::from)?,
        None => 0,
    };
    if offset < 0 {
        return Err(Error::usage(format!(
            "alt_offset {offset} frames: it must not be below 0"
        )));
    }
    let drop_frame = p.counts_drop_frame();
    let mut outputs = Vec::new();
    let offline;
    let only = chosen_clips(p, params, (a, b))?;
    let tl_title = open_timeline_title(p);
    let codec_title = settings.video.as_ref().map_or("", |v| v.codec.title());
    let format_name = settings.container.extension().to_ascii_uppercase();
    let mut single_info = None;
    if params.per_clip {
        let mut clips: Vec<_> = proj
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().enumerate().map(move |(k, c)| (t, k, c)))
            .filter(|(_, _, c)| c.start < b && c.end() > a && !c.is_block())
            .filter(|(_, _, c)| only.as_ref().is_none_or(|ids| ids.contains(&c.id)))
            .map(|(t, k, c)| {
                let at = padded_frame(k as u64 + 1, 4);
                let place = format!("{}-{at}", t.id);
                let folder = format!("Event__{}_{at}", padded_frame(t.number() as u64, 4));
                (c.start, c.id.clone(), place, folder)
            })
            .collect();
        clips.sort();
        offline = p.offline_in(clips.iter().filter_map(|(_, id, _, _)| p.clip(id)));
        let clip_opts = render::ClipExport {
            timeline_effects: params.timeline_effects,
            source_resolution: params.source_resolution,
        };
        for (i, (start, id, place, event)) in clips.into_iter().enumerate() {
            let range = proj
                .clip(&id)
                .map_or((start, start), |c| (c.start, c.end()));
            let clip = p
                .clip(&id)
                .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
            let media = p.media(&clip.media);
            let per = media.map(|m| render::per_frame(m, p.settings.fps, p.fps()));
            let tc = media.map_or(0, |m| m.timecode_at(m.rate(p.settings.fps)).round() as i64);
            let source = |x: f64| per.map_or(0, |per| tc + render::shown_frame(per, x));
            let count = source(clip.source_in as f64 + clip.phase);
            let last = source((clip.shown().1 - 1) as f64 + clip.phase);
            let span = format!(
                "{}_{}",
                padded_frame(count.max(0) as u64, 8),
                padded_frame(last.max(0) as u64, 8)
            );
            let passes = match &graded {
                Some(_) => grade_versions::passes(p, clip)
                    .into_iter()
                    .map(Some)
                    .collect(),
                None => vec![None],
            };
            for (j, pass) in passes.into_iter().enumerate() {
                let (one, flat_clip) = match (&pass, &graded) {
                    (Some((kind, n, _)), Some(base)) => {
                        let mut one = base.clone();
                        grade_versions::rendered_with(&mut one, &id, (*kind, *n))?;
                        let on =
                            (one.clip(&id)).is_some_and(|c| grade_versions::is_flat(&one, c, flat));
                        grade_versions::flat_passed(&mut one, flat);
                        (std::borrow::Cow::Owned(one), on)
                    }
                    _ => (
                        std::borrow::Cow::Borrowed(&proj),
                        grade_versions::is_flat(p, clip, flat),
                    ),
                };
                let mut plan = render::flatten_clip_with(&one, &id, clip_opts)?;
                if flat_clip {
                    plan.timeline_grade = None;
                }
                let moved = j as i64 * offset;
                let count = count + per.map_or(0, |per| render::shown_frame(per, moved as f64));
                let seq_dup_folder = settings.container.image_sequence()
                    && params.no_frame_count
                    && !params.source_names;
                let folder = match (
                    params.commercial && params.clip_folders,
                    params.separate_folders || seq_dup_folder,
                ) {
                    (true, _) => Some(span.clone()),
                    (false, true) => Some(event.clone()),
                    (false, false) => None,
                };
                let alt = match (&pass, j, params.version_folders) {
                    (_, 0, _) | (None, _, _) => None,
                    (Some((_, _, name)), _, true) => Some(name.clone()),
                    (Some(_), _, false) => Some(format!("Ev0000.Alt{j:02}.{span}")),
                };
                let source_path = media.map_or(Path::new(""), |m| m.path.as_path());
                let source_stem = source_path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                let version_name = pass
                    .as_ref()
                    .map(|(_, _, n)| n.clone())
                    .or_else(|| {
                        let cur = clip.versions.as_ref().map_or(1, |vs| vs.current);
                        grade_versions::in_use(p, clip).map(|v| v.shown(cur))
                    })
                    .unwrap_or_else(|| "Version 1".to_string());
                let (out_w, out_h) = settings
                    .video
                    .as_ref()
                    .map_or((plan.width, plan.height), |v| {
                        v.written_size((plan.width, plan.height))
                    });
                let tags = NameTags {
                    timeline: tl_title,
                    width: out_w,
                    height: out_h,
                    fps: plan.fps,
                    codec: codec_title,
                    format: &format_name,
                    source: Some(&source_stem),
                    clip: Some(&plan.name),
                    version: Some(&version_name),
                    index: Some(i + 1),
                };
                let name = ClipName {
                    index: i + 1,
                    name: &plan.name,
                    clip: &id,
                    media: &clip.media,
                    source: source_path,
                    place: place.clone(),
                    reel: (params.commercial && params.reel_folders).then(|| {
                        p.media(&clip.media)
                            .and_then(|m| m.reel.as_deref())
                            .map(sanitize_reel)
                            .unwrap_or_else(|| DEFAULT_REEL.to_string())
                    }),
                    folder,
                    alt,
                    count,
                };
                let (path, separator, frame_suffix) = clip_path(params, &settings, &name, &tags)?;
                let record = p.start_tc() + start + moved;
                let record = Rates::new(p.fps(), plan.fps).map_or(record, |r| r.frame(record));
                let drop = drop_frame && plan.fps.has_drop_frame();
                let mut numbering = settings.numbering(record, drop);
                numbering.first = settings.first_number(count);
                numbering.timecode = !params.no_timecode;
                numbering.separator = separator;
                numbering.suffix = frame_suffix;
                outputs.push(Output {
                    clip: Some(id.clone()),
                    path,
                    numbering,
                    plan,
                    range,
                    settings: settings.clone(),
                    color: None,
                    metadata: None,
                    hdr10plus_shots: None,
                    subtitles: Default::default(),
                    more: Vec::new(),
                });
            }
        }
        if outputs.is_empty() {
            return Err(Error::invalid("no clips in the export range"));
        }
    } else {
        let plan = render::flatten_led(&proj, a, b)?;
        let from = a - plan.lead;
        let heard =
            |c: &&Clip| c.start < b && (c.end() > a || (c.audio.is_some() && c.end() > from));
        offline = p.offline_in(p.tracks.iter().flat_map(|t| t.clips).filter(heard));
        let origin = match &params.start_tc {
            Some(tc) => p.flat_settings().start_frames(tc)?,
            None => p.start_tc(),
        };
        let record = origin + a;
        let (out_w, out_h) = settings
            .video
            .as_ref()
            .map_or((plan.width, plan.height), |v| {
                v.written_size((plan.width, plan.height))
            });
        let tags = NameTags {
            timeline: tl_title,
            width: out_w,
            height: out_h,
            fps: plan.fps,
            codec: codec_title,
            format: &format_name,
            source: None,
            clip: None,
            version: None,
            index: None,
        };
        let single = single_paths(params, &settings, &tags);
        let mut numbering = settings.numbering(record, drop_frame);
        numbering.timecode = !params.no_timecode;
        if settings.container.image_sequence() {
            numbering.separator = if single.stem.ends_with(|ch: char| ch.is_ascii_digit()) {
                "_"
            } else {
                ""
            };
            numbering.suffix = single.suffix.clone();
        }
        outputs.push(Output {
            clip: None,
            range: plan.range,
            plan,
            path: single.output.clone(),
            numbering,
            settings: settings.clone(),
            color: None,
            metadata: None,
            hdr10plus_shots: None,
            subtitles: Default::default(),
            more: Vec::new(),
        });
        single_info = Some(single);
    }
    for o in &mut outputs {
        o.plan.bus = bus;
    }
    add_subtitles(p, params, &settings, &mut outputs)?;
    if let Some(first) = outputs.first_mut() {
        first.more = more_outputs(params, &settings, &first.numbering, single_info.as_ref())?;
    }
    let mut proxies_used = Vec::new();
    if settings.video.as_ref().is_some_and(|v| v.use_proxy_media) {
        for o in &mut outputs {
            for id in vidcut_core::preview::use_proxies(
                &mut o.plan,
                &proj,
                proxies,
                Path::is_file,
                |_, _| false,
            ) {
                let name = p.media(&id).map_or(id, |m| m.name.clone());
                if !proxies_used.contains(&name) {
                    proxies_used.push(name);
                }
            }
        }
    }
    let mut unheard_reverb: Vec<String> = Vec::new();
    for o in &outputs {
        if let Some(clip) = o.plan.broken_composition() {
            return Err(Error::invalid(format!(
                "the composition of {clip} gives no picture: nothing reaches its MediaOut node"
            )));
        }
        o.named()?;
        if settings.audio.is_some() {
            for id in vidcut_av::export::audio::unheard_reverbs(&o.plan) {
                let name = p.media(id).map_or(id, |m| m.name.as_str());
                if !unheard_reverb.iter().any(|n| n == name) {
                    unheard_reverb.push(name.to_string());
                }
            }
        }
        if !params.overwrite
            && let Some(taken) = o.taken().first()
        {
            return Err(Error::invalid(format!(
                "{} exists; pass overwrite to replace it",
                taken.display()
            )));
        }
    }
    Ok(Prepared {
        settings,
        preset: preset_name,
        outputs,
        encoder_changed: None,
        offline: offline.iter().map(|m| m.name.clone()).collect(),
        proxies_used,
        unheard_reverb,
    })
}

fn picture_kind(p: &Project, piece: &render::VideoPiece) -> PictureKind {
    let render::VideoPiece::Source { media, .. } = piece else {
        return PictureKind::default();
    };
    p.media(media)
        .and_then(|m| m.video_as_read())
        .map_or(PictureKind::default(), |v| PictureKind {
            hdr: v.hdr,
            depth: vidcut_av::probe::pixel_depth(&v.pix_fmt),
        })
}

fn piece_meta(p: &Project, piece: &render::VideoPiece) -> PieceMeta {
    let render::VideoPiece::Source { media, .. } = piece else {
        return PieceMeta::default();
    };
    p.media(media)
        .and_then(|m| m.video_as_read())
        .map_or(PieceMeta::default(), |v| PieceMeta {
            hdr: v.hdr,
            mastering: v.mastering,
            light: v.light,
            hdr10plus: v.hdr10plus,
            dolby_vision: v.dolby_vision,
            measured: Measured::No,
        })
}

pub fn fill_hdr_metadata(p: &mut Project, ids: &[String]) {
    let mut decoder = None;
    for id in ids {
        let Some(m) = p.media.get_mut(id) else {
            continue;
        };
        let Some(v) = m.info.video.as_mut() else {
            continue;
        };
        let bare = v.hdr.is_some()
            && v.mastering.is_none()
            && v.light.is_none()
            && !v.hdr10plus
            && v.dolby_vision.is_none();
        if !bare || m.sequence.is_some() || !m.color_space.is_tagged() {
            continue;
        }
        let decoder =
            decoder.get_or_insert_with(|| crate::preferences::gpu_decoding().own_decoder());
        if let Some(probed) = vidcut_av::probe::probe(&m.path, decoder.as_ref())
            .ok()
            .and_then(|i| i.video)
        {
            v.mastering = probed.hdr.mastering;
            v.light = probed.hdr.light;
            v.hdr10plus = probed.hdr.hdr10plus;
            v.dolby_vision = probed.hdr.dolby_vision;
        }
    }
}

pub struct Measuring<'a> {
    pub decoder: Option<&'a vidcut_av::hw::GpuDecoder>,
    pub cancel: &'a AtomicBool,
    pub progress: &'a mut dyn FnMut(f64),
}

pub fn choose_colors(
    prepared: &mut Prepared,
    p: &Project,
    available: &Availability,
    measure: Option<Measuring<'_>>,
) -> Result<()> {
    let lights = Lights::default();
    let todo = choose_once(prepared, p, available, &lights, false);
    let Some(mut m) = measure else {
        return Ok(());
    };
    if !todo.is_empty() {
        measure_spans(&todo, &lights, &mut m)?;
        choose_once(prepared, p, available, &lights, true);
    }
    measure_outputs(prepared, p, available, &mut m)
}

fn primary_shots(p: &Project, range: (i64, i64)) -> Vec<(i64, i64)> {
    let (start, end) = range;
    if end <= start {
        return Vec::new();
    }
    let len = end - start;
    let mut cuts = vec![0i64, len];
    for t in &p.tracks {
        if t.kind != vidcut_core::model::TrackKind::Video || !t.video_enabled {
            continue;
        }
        for c in &t.clips {
            if !c.enabled || c.adjustment || c.title.is_some() {
                continue;
            }
            if c.end() <= start || c.start >= end {
                continue;
            }
            cuts.push((c.start - start).clamp(0, len));
            cuts.push((c.end() - start).clamp(0, len));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter(|w| w[1] > w[0])
        .map(|w| (w[0], w[1]))
        .collect()
}

fn measure_outputs(
    prepared: &mut Prepared,
    p: &Project,
    available: &Availability,
    m: &mut Measuring<'_>,
) -> Result<()> {
    enum Work {
        Light,
        Shots,
    }
    let needs_light = |plan: &RenderPlan, s: &ExportSettings, c: bool| {
        c && s
            .video
            .as_ref()
            .is_some_and(|v| engine::needs_output_light(plan, v))
    };
    let needs_shots = |meta: Option<&vidcut_core::export::metadata::MetadataChoice>| {
        meta.is_some_and(|c| {
            c.values == vidcut_core::export::HdrValues::Manual && c.mode.hdr10plus()
        })
    };
    let mut todo: Vec<(usize, Option<usize>, Work)> = Vec::new();
    for (i, o) in prepared.outputs.iter().enumerate() {
        if needs_light(&o.plan, &o.settings, o.metadata.is_some()) {
            todo.push((i, None, Work::Light));
        }
        if needs_shots(o.metadata.as_ref()) {
            todo.push((i, None, Work::Shots));
        }
        for (k, more) in o.more.iter().enumerate() {
            if needs_light(&o.plan, &more.settings, more.metadata.is_some()) {
                todo.push((i, Some(k), Work::Light));
            }
            if needs_shots(more.metadata.as_ref()) {
                todo.push((i, Some(k), Work::Shots));
            }
        }
    }
    let count = todo.len() as f64;
    for (done, (i, k, work)) in todo.into_iter().enumerate() {
        let o = &mut prepared.outputs[i];
        let plan = &o.plan;
        let subtitles = &o.subtitles;
        let clip_mode = o.clip.is_some();
        let range = o.range;
        let (settings, metadata, hdr10plus_shots, path) = match k {
            None => (
                &mut o.settings,
                &mut o.metadata,
                &mut o.hdr10plus_shots,
                &o.path,
            ),
            Some(k) => {
                let more = &mut o.more[k];
                (
                    &mut more.settings,
                    &mut more.metadata,
                    &mut more.hdr10plus_shots,
                    &more.path,
                )
            }
        };
        match work {
            Work::Light => {
                let light = engine::output_light(
                    plan,
                    settings,
                    available,
                    m.decoder,
                    subtitles,
                    m.cancel,
                    &mut |share| (m.progress)((done as f64 + share) / count),
                )
                .map_err(|e| match engine::is_cancelled(&e) {
                    true => Error::new(ErrorCode::Cancelled, "export cancelled"),
                    false => av_error(&e, ErrorCode::Export, format!("{}: ", path.display())),
                })?;
                if let (Some(c), Some(v)) = (metadata.as_mut(), settings.video.as_mut()) {
                    c.measured(light);
                    c.apply(v);
                }
            }
            Work::Shots => {
                let ranges = if clip_mode {
                    vec![(0, plan.frames)]
                } else {
                    primary_shots(p, range)
                };
                let measured = engine::output_hdr10plus_shots(
                    plan,
                    settings,
                    &ranges,
                    available,
                    m.decoder,
                    subtitles,
                    m.cancel,
                    &mut |share| (m.progress)((done as f64 + share) / count),
                )
                .map_err(|e| match engine::is_cancelled(&e) {
                    true => Error::new(ErrorCode::Cancelled, "export cancelled"),
                    false => av_error(&e, ErrorCode::Export, format!("{}: ", path.display())),
                })?;
                *hdr10plus_shots = Some(measured);
            }
        }
    }
    Ok(())
}

fn filled_project(prepared: &Prepared, p: &Project) -> Project {
    let ids: Vec<String> = prepared
        .outputs
        .iter()
        .flat_map(|o| &o.plan.video)
        .flat_map(render::VideoPiece::with_flat_pieces)
        .flat_map(render::VideoPiece::layers)
        .filter_map(|(piece, _)| match piece {
            render::VideoPiece::Source { media, path, .. }
                if p.media(media).is_some_and(|m| m.path == *path) =>
            {
                Some(media.clone())
            }
            _ => None,
        })
        .collect();
    let mut filled = p.clone();
    fill_hdr_metadata(&mut filled, &ids);
    filled
}

struct Chosen {
    settings: ExportSettings,
    color: Option<ColorChoice>,
    metadata: Option<vidcut_core::export::metadata::MetadataChoice>,
}

fn choose_piece_kind(
    p: &Project,
    probed: &mut dyn FnMut(&render::VideoPiece) -> PictureKind,
    piece: &render::VideoPiece,
) -> PictureKind {
    if let render::VideoPiece::Source { media, path, .. } = piece
        && p.media(media).is_some_and(|m| m.path != *path)
    {
        return probed(piece);
    }
    picture_kind(p, piece)
}

fn choose_piece_meta(
    p: &Project,
    filled: &Project,
    probed: &mut dyn FnMut(&render::VideoPiece) -> PieceMeta,
    piece: &render::VideoPiece,
) -> PieceMeta {
    if let render::VideoPiece::Source { media, path, .. } = piece
        && p.media(media).is_some_and(|m| m.path != *path)
    {
        return probed(piece);
    }
    piece_meta(filled, piece)
}

struct Probed<'a> {
    kinds: &'a mut dyn FnMut(&render::VideoPiece) -> PictureKind,
    files: &'a mut dyn FnMut(&render::VideoPiece) -> PieceMeta,
}

fn choose_output(
    plan: &RenderPlan,
    asked: &ExportSettings,
    (p, filled): (&Project, &Project),
    available: &Availability,
    (lights, measured): (&Lights, bool),
    probed: &mut Probed<'_>,
    todo: &mut Vec<Span>,
) -> Chosen {
    let mut settings = asked.clone();
    let color = vidcut_av::export::choose_color(plan, &settings, available, |piece| {
        choose_piece_kind(p, probed.kinds, piece)
    });
    if let (Some(c), Some(v)) = (&color, settings.video.as_mut()) {
        c.apply(v);
    }
    let fps = plan.fps;
    let colored = settings.video.clone();
    let metadata = vidcut_av::export::choose_metadata(plan, &settings, |piece| {
        let mut m = choose_piece_meta(p, filled, probed.files, piece);
        if let Some(v) = &colored {
            m.measured = engine::measured_light(lights, piece, fps, v, &m, false, None, None);
            if m.measured == Measured::Pending {
                if measured {
                    m.measured = Measured::Failed;
                } else {
                    todo.extend(Span::of(piece, fps));
                }
            }
        }
        m
    });
    if let (Some(c), Some(v)) = (&metadata, settings.video.as_mut()) {
        c.apply(v);
    }
    Chosen {
        settings,
        color,
        metadata,
    }
}

pub fn auto_picks(prepared: &Prepared, p: &Project, available: &Availability, gpu: bool) -> Value {
    if prepared.settings.video.is_none() {
        return Value::Null;
    }
    let filled = filled_project(prepared, p);
    let lights = Lights::default();
    let mut kinds = engine::probed_kinds(None);
    let mut files = engine::probed_files(None);
    let mut probed = Probed {
        kinds: &mut kinds,
        files: &mut files,
    };
    let mut picks = |reset: &dyn Fn(&mut VideoSettings),
                     read: &dyn Fn(&Chosen) -> Option<Value>| {
        let mut asked = prepared.settings.clone();
        if let Some(v) = asked.video.as_mut() {
            reset(v);
            preferred(v, gpu);
        }
        let mut out: Vec<Value> = Vec::new();
        for o in &prepared.outputs {
            let chosen = choose_output(
                &o.plan,
                &asked,
                (p, &filled),
                available,
                (&lights, false),
                &mut probed,
                &mut Vec::new(),
            );
            if let Some(x) = read(&chosen)
                && !out.contains(&x)
            {
                out.push(x);
            }
        }
        json!(out)
    };
    let encoder = |c: &Chosen| {
        c.settings
            .video
            .as_ref()
            .and_then(|v| vidcut_av::export::encode::resolve_video(v, available).ok())
    };
    json!({
        "encoder": picks(&|v| v.encoder = EncoderChoice::Auto, &|c| encoder(c).map(|e| json!(e.name))),
        "passes": picks(&|v| v.passes = None, &|c| encoder(c).map(|e| json!(e.passes))),
        "bit_depth": picks(&|v| v.bit_depth = None, &|c| c.color.as_ref().map(|c| json!(c.bit_depth))),
        "hdr": picks(&|v| v.hdr = HdrMode::Auto, &|c| c.color.as_ref().map(|c| json!(c.hdr))),
        "metadata": picks(
            &|v| v.hdr_metadata = HdrMetadata::Auto,
            &|c| c.metadata.as_ref().map(|m| json!(m.mode)),
        ),
    })
}

fn choose_once(
    prepared: &mut Prepared,
    p: &Project,
    available: &Availability,
    lights: &Lights,
    measured: bool,
) -> Vec<Span> {
    let filled = filled_project(prepared, p);
    let mut kinds = engine::probed_kinds(None);
    let mut files = engine::probed_files(None);
    let mut probed = Probed {
        kinds: &mut kinds,
        files: &mut files,
    };
    let mut todo: Vec<Span> = Vec::new();
    for o in &mut prepared.outputs {
        let chosen = choose_output(
            &o.plan,
            &prepared.settings,
            (p, &filled),
            available,
            (lights, measured),
            &mut probed,
            &mut todo,
        );
        o.settings = chosen.settings;
        o.color = chosen.color;
        o.metadata = chosen.metadata;
        for m in &mut o.more {
            let chosen = choose_output(
                &o.plan,
                &m.asked,
                (p, &filled),
                available,
                (lights, measured),
                &mut probed,
                &mut todo,
            );
            m.settings = chosen.settings;
            m.color = chosen.color;
            m.metadata = chosen.metadata;
        }
        if o.plan.colors.is_sdr_range() {
            continue;
        }
        let fps = o.plan.fps;
        let is_manual = |meta: &Option<vidcut_core::export::metadata::MetadataChoice>| {
            meta.as_ref()
                .is_some_and(|c| c.values == vidcut_core::export::HdrValues::Manual)
        };
        let videos: Vec<&VideoSettings> = std::iter::once((&o.settings, &o.metadata))
            .chain(o.more.iter().map(|m| (&m.settings, &m.metadata)))
            .filter(|(_, meta)| !is_manual(meta))
            .filter_map(|(s, _)| s.video.as_ref())
            .collect();
        for (piece, _) in o.plan.video.iter().flat_map(render::VideoPiece::layers) {
            let meta = choose_piece_meta(p, &filled, probed.files, piece);
            if !videos.iter().any(|v| engine::makes_hdr10plus(v, &meta)) {
                continue;
            }
            if let Some(span) = Span::of(piece, fps)
                && !matches!(
                    lights.analysis(&span, false, None, None, &mut |_| {}),
                    Ok(Some(_))
                )
            {
                todo.push(span);
            }
        }
    }
    let mut unique: Vec<Span> = Vec::new();
    for s in todo {
        if !unique.contains(&s) {
            unique.push(s);
        }
    }
    unique
}

fn measure_spans(todo: &[Span], lights: &Lights, m: &mut Measuring<'_>) -> Result<()> {
    let weight = |s: &Span| {
        let d = s.to - s.from;
        if d.is_finite() { d.max(0.04) } else { 0.04 }
    };
    let total: f64 = todo.iter().map(weight).sum();
    let mut done = 0.0;
    for s in todo {
        let w = weight(s);
        let measured = lights.analysis(s, true, m.decoder, Some(m.cancel), &mut |share| {
            (m.progress)((done + share * w) / total)
        });
        if let Err(e) = measured
            && engine::is_cancelled(&e)
        {
            return Err(Error::new(ErrorCode::Cancelled, "export cancelled"));
        }
        done += w;
        (m.progress)(done / total);
    }
    Ok(())
}

pub fn notes(prepared: &Prepared, available: &Availability) -> Vec<Value> {
    let mut notes: Vec<Value> = prepared
        .encoder_changed
        .iter()
        .map(|why| json!({ "code": "encoder_changed", "message": why }))
        .collect();
    notes.extend(hdr_notes(prepared, available));
    if prepared
        .settings
        .video
        .as_ref()
        .is_some_and(|v| v.use_proxy_media)
    {
        let message = if prepared.proxies_used.is_empty() {
            "No fresh proxy media found; exporting original media".to_string()
        } else {
            format!(
                "Using proxy media for: {}",
                prepared.proxies_used.join(", ")
            )
        };
        notes.push(json!({ "code": "proxy_media", "message": message }));
    }
    if !prepared.offline.is_empty() {
        notes.push(json!({
            "code": "media_offline",
            "message": format!("Media Offline in the export: {}", prepared.offline.join(", ")),
        }));
    }
    if !prepared.unheard_reverb.is_empty() {
        notes.push(json!({
            "code": "reverb_not_heard",
            "message": format!(
                "A Reverb isn't heard on sound of more than 2 channels: {}",
                prepared.unheard_reverb.join(", ")
            ),
        }));
    }
    notes
}

fn hdr_notes(prepared: &Prepared, available: &Availability) -> Vec<Value> {
    let noted: Vec<&ColorChoice> = prepared
        .outputs
        .iter()
        .filter_map(|o| o.color.as_ref())
        .filter(|c| c.worth_a_note())
        .collect();
    let (Some(first), Some(v)) = (noted.first(), prepared.settings.video.as_ref()) else {
        return Vec::new();
    };
    let mut share = PictureShare::default();
    for c in &noted {
        share.add(&c.picture);
    }
    let (set, hdr) = color::keep_hdr_settings(v, share.transfer());
    let set = if vidcut_av::export::encode::abilities(&hdr, available).ten_bit {
        set
    } else {
        Vec::new()
    };
    let fps = prepared.outputs[0].plan.fps.as_f64();
    let seconds = share.hdr() as f64 / fps;
    let length = if seconds < 60.0 {
        format!("{seconds:.1} s")
    } else {
        format!("{}:{:02}", (seconds / 60.0) as u64, seconds as u64 % 60)
    };
    let why = if noted.iter().all(|c| c.why[0] == first.why[0]) {
        format!(" ({})", first.why[0].trim_start_matches("SDR: "))
    } else {
        String::new()
    };
    let message = if prepared.outputs.len() == 1 {
        format!("{length} of HDR picture will be tone-mapped to SDR{why}")
    } else {
        format!(
            "HDR picture in {} of {} files ({length} in all) will be tone-mapped to SDR{why}",
            noted.len(),
            prepared.outputs.len()
        )
    };
    vec![json!({ "code": "hdr_tone_mapped", "message": message, "set": set })]
}

pub fn metadata_words(m: &Value) -> String {
    let mut parts = Vec::new();
    if let Ok(d) =
        serde_json::from_value::<vidcut_core::model::MasteringDisplay>(m["mastering"].clone())
    {
        parts.push(vidcut_core::export::metadata::describe_mastering(&d));
    }
    if m["light"].is_object() {
        parts.push(format!(
            "MaxCLL {}, MaxFALL {}",
            m["light"]["max_cll"], m["light"]["max_fall"]
        ));
    } else if says(m, vidcut_core::export::metadata::FROM_OUTPUT) {
        parts.push("MaxCLL and MaxFALL from the output frames".into());
    }
    let mut words = if parts.is_empty() {
        String::new()
    } else {
        format!("HDR10: {}", parts.join(", "))
    };
    let mode = m["mode"].as_str().unwrap_or_default();
    for (kept, name) in [
        (matches!(mode, "hdr10plus" | "all"), "HDR10+"),
        (matches!(mode, "dolby_vision" | "all"), "Dolby Vision"),
    ] {
        if kept {
            if !words.is_empty() {
                words += "; ";
            }
            words += name;
        }
    }
    if words.is_empty() && graded(m) {
        return "None: a grade or a LUT changes the light".into();
    }
    words
}

fn says(m: &Value, line: &str) -> bool {
    m["why"]
        .as_array()
        .is_some_and(|why| why.iter().any(|w| w == line))
}

fn graded(m: &Value) -> bool {
    says(m, vidcut_core::export::metadata::GRADED)
}

pub fn graded_drops(m: &Value) -> Vec<&'static str> {
    (vidcut_core::export::metadata::GRADED_DROPS.into_iter())
        .filter(|line| says(m, line))
        .collect()
}

pub fn metadata_shown(m: &Value) -> bool {
    m.is_object() && (m["mode"].as_str() != Some("none") || graded(m))
}

fn video_encoder(v: &VideoSettings, available: &Availability) -> Value {
    match vidcut_av::export::encode::resolve_video(v, available) {
        Ok(e) => {
            let mut out = json!({ "name": e.name, "kind": e.kind, "pixel": vidcut_av::export::encode::pixel_name(e.pixel), "device": e.device, "options": e.options, "passes": e.passes });
            if let Some(speed) = &e.chosen.speed {
                out["speed"] = json!(speed);
            }
            if let Some(profile) = &e.chosen.profile {
                out["profile"] = json!(profile);
            }
            out
        }
        Err(err) => json!({ "error": err.to_string() }),
    }
}

fn output_audio_channels(o: &Output, settings: &ExportSettings) -> Vec<u16> {
    let Some(a) = &settings.audio else {
        return Vec::new();
    };
    a.tracks()
        .iter()
        .map(|t| {
            t.channels.unwrap_or_else(|| {
                o.plan
                    .buses
                    .iter()
                    .find(|b| b.id == t.bus)
                    .and_then(|b| u16::try_from(b.format.channels()).ok())
                    .unwrap_or(o.plan.channels)
            })
        })
        .collect()
}

fn describe_more(m: &More, o: &Output, available: &Availability) -> (Value, u64) {
    let timeline = (o.plan.width, o.plan.height);
    let ch = output_audio_channels(o, &m.settings);
    let est = vidcut_core::export::estimated_size_bytes(
        &m.settings,
        timeline,
        o.plan.fps,
        o.plan.frames,
        o.plan.sample_rate,
        &ch,
    );
    let mut out = json!({
        "path": m.written(),
        "settings": m.settings,
        "video_encoder": m.settings.video.as_ref().map(|v| video_encoder(v, available)),
        "data_burn_in": m.data_burn_in,
        "color": m.color,
        "metadata": m.metadata,
        "estimated_bytes": est,
    });
    if m.data_burn_in == vidcut_core::export::DataBurnIn::SameAsProject
        && let Some(t) = &o.subtitles.burn
    {
        out["burned_in"] = json!({ "track": t.id, "cues": t.cues.len() });
    }
    if let Some(r) = m.settings.video.as_ref().and_then(|v| v.rounded(timeline)) {
        out["rounded"] = json!(r);
    }
    (out, est)
}

pub fn describe(prepared: &Prepared, available: &Availability) -> Value {
    let video = prepared
        .outputs
        .first()
        .map_or(&prepared.settings, |o| &o.settings)
        .video
        .as_ref();
    let video_encoder = video.map(|v| video_encoder(v, available));
    let mut total_bytes: u64 = 0;
    let outputs: Vec<Value> = prepared
        .outputs
        .iter()
        .map(|o| {
            let ch = output_audio_channels(o, &o.settings);
            let est = vidcut_core::export::estimated_size_bytes(
                &o.settings,
                (o.plan.width, o.plan.height),
                o.plan.fps,
                o.plan.frames,
                o.plan.sample_rate,
                &ch,
            );
            total_bytes = total_bytes.saturating_add(est);
            let mut out = json!({
                "path": o.written(),
                "frames": o.plan.frames,
                "range": o.plan.range,
                "video_pieces": o.plan.video.len(),
                "audio_lanes": o.plan.audio.len(),
                "color": o.color,
                "metadata": o.metadata,
                "estimated_bytes": est,
                "plan": o.plan,
            });
            let codec = o.settings.container.subtitle_codec();
            if !o.subtitles.streams.is_empty() {
                out["subtitle_streams"] = json!(
                    o.subtitles
                        .streams
                        .iter()
                        .map(|t| json!({
                            "track": t.id, "codec": codec, "cues": t.cues.len(),
                        }))
                        .collect::<Vec<_>>()
                );
            }
            if let Some(t) = &o.subtitles.burn {
                out["burned_in"] = json!({ "track": t.id, "cues": t.cues.len() });
            }
            if let Some(r) = o
                .settings
                .video
                .as_ref()
                .and_then(|v| v.rounded((o.plan.width, o.plan.height)))
            {
                out["rounded"] = json!(r);
            }
            if let Some(n) = engine::bypass_plan(&o.plan, &o.settings, available, &o.subtitles) {
                out["bypass"] = json!({ "up_to": n.frames });
                if let Some(why) = n.why_not {
                    out["bypass"]["why_not"] = json!(why);
                }
                if !n.refused.is_empty() {
                    out["bypass"]["refused"] = json!(n.refused);
                }
            }
            if !o.more.is_empty() {
                let mut more_list = Vec::with_capacity(o.more.len());
                for m in &o.more {
                    let (mv, m_est) = describe_more(m, o, available);
                    total_bytes = total_bytes.saturating_add(m_est);
                    more_list.push(mv);
                }
                out["more"] = json!(more_list);
            }
            out
        })
        .collect();
    json!({
        "preset": prepared.preset,
        "settings": prepared.settings,
        "video_encoder": video_encoder,
        "estimated_bytes": total_bytes,
        "notes": notes(prepared, available),
        "outputs": outputs,
    })
}

pub fn availability(refresh: bool) -> Availability {
    detected(refresh).in_use()
}

fn tested_with() -> String {
    format!(
        "{:?}|{}|{}",
        vidcut_av::library_versions(),
        crate::system::version(),
        Value::from(crate::system::gpus()),
    )
}

pub fn detected(refresh: bool) -> Availability {
    let key = tested_with();
    let path = cache_dir().join("encoders.json");
    if !refresh
        && let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(cached) = serde_json::from_str::<Value>(&text)
        && cached["key"] == key
        && let Ok(a) = serde_json::from_value::<Availability>(cached["availability"].clone())
        && a.covers(&vidcut_av::export::encode::probes())
    {
        return a;
    }
    let testing = cache_dir().join("encoders.testing");
    let crashed = std::fs::read_to_string(&testing)
        .ok()
        .and_then(|pid| pid.trim().parse().ok())
        .is_some_and(|pid| !crate::ipc::registry::alive(pid));
    let dir = std::fs::create_dir_all(cache_dir()).is_ok();
    if dir {
        let _ = vidcut_core::temp::write(&testing, std::process::id().to_string().as_bytes());
    }
    let a = vidcut_av::export::encode::detect(!crashed);
    if dir {
        let text = json!({ "key": key, "availability": a }).to_string();
        let _ = vidcut_core::temp::write(&path, text.as_bytes());
        let _ = std::fs::remove_file(&testing);
    }
    a
}

pub fn plays(decoding: bool) -> Option<Vec<(String, String)>> {
    if !decoding {
        return None;
    }
    let tested = tested_with();
    let gpu = vidcut_av::gpus::in_use().map_or(String::new(), |g| g.id);
    let key = format!("{tested}|{gpu}");
    let path = cache_dir().join("plays.json");
    let mut cached: serde_json::Map<String, Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let codecs = vidcut_av::hw::plays_tests();
    if let Some(entry) = cached.get(&key)
        && let Some(named) = entry["codecs"].as_array()
        && codecs
            .iter()
            .all(|&c| named.iter().any(|n| n.as_str() == Some(c)))
        && let Some(found) = entry.get("found")
        && let Ok(found) = serde_json::from_value(found.clone())
    {
        return found;
    }
    let found = vidcut_av::hw::GpuDecoder::best().map(|d| {
        let clips = vidcut_core::disk_cache::Kind::DecoderTests.dir();
        vidcut_av::hw::plays(&d, &clips)
            .into_iter()
            .map(|(codec, kind)| (codec.to_string(), kind.label().to_string()))
            .collect::<Vec<_>>()
    });
    cached.retain(|k, _| k.starts_with(&tested));
    cached.insert(key, json!({ "found": found, "codecs": codecs }));
    if std::fs::create_dir_all(cache_dir()).is_ok() {
        let _ = vidcut_core::temp::write(&path, Value::Object(cached).to_string().as_bytes());
    }
    found
}

pub fn as_preferred(prepared: &mut Prepared, gpu: bool) {
    if let Some(v) = prepared.settings.video.as_mut()
        && let Some(why) = preferred(v, gpu)
    {
        prepared.encoder_changed = Some(why);
    }
    for m in prepared.outputs.iter_mut().flat_map(|o| &mut o.more) {
        for s in [&mut m.asked, &mut m.settings] {
            if let Some(v) = s.video.as_mut() {
                preferred(v, gpu);
            }
        }
    }
}

fn preferred(v: &mut VideoSettings, gpu: bool) -> Option<String> {
    if !gpu {
        v.encoder = EncoderChoice::Cpu;
        return None;
    }
    let g = vidcut_av::gpus::in_use().filter(|g| !g.encodes_with(v.encoder))?;
    let why = format!(
        "{} isn't on the GPU in use ({}): it encodes with its own, or the CPU does",
        v.encoder.title(),
        g.name
    );
    v.encoder = EncoderChoice::Auto;
    Some(why)
}

pub fn unavailable(
    settings: &ExportSettings,
    available: &Availability,
    gpu: bool,
) -> Option<String> {
    let video = settings
        .video
        .as_ref()
        .and_then(|v| video_unavailable(v, available, gpu));
    let audio = settings.audio.as_ref().and_then(|a| {
        vidcut_av::export::encode::resolve_audio(a, 48_000, 2)
            .err()
            .map(|e| e.to_string())
    });
    video.or(audio)
}

fn video_unavailable(
    v: &vidcut_core::export::VideoSettings,
    available: &Availability,
    gpu: bool,
) -> Option<String> {
    let mut v = v.clone();
    if !gpu {
        v.encoder = EncoderChoice::Cpu;
    }
    vidcut_av::export::encode::resolve_video(&v, available)
        .err()
        .map(|e| e.to_string())
}

pub fn encodable(available: &Availability, gpu: bool) -> Value {
    use vidcut_core::export::{AudioCodec, AudioSettings, VideoCodec, VideoSettings};
    let key = |v: Value| v.as_str().unwrap_or_default().to_string();
    let video: serde_json::Map<String, Value> = VideoCodec::ALL
        .iter()
        .map(|&codec| {
            let by_encoder: serde_json::Map<String, Value> = EncoderChoice::ALL
                .iter()
                .map(|&encoder| {
                    let mut v = VideoSettings::new(codec, encoder);
                    if vidcut_av::export::encode::bitrate_only(codec, encoder) {
                        v.bitrate = Some(20_000_000);
                    }
                    (
                        key(json!(encoder)),
                        json!(video_unavailable(&v, available, gpu)),
                    )
                })
                .collect();
            (key(json!(codec)), Value::Object(by_encoder))
        })
        .collect();
    let audio: serde_json::Map<String, Value> = AudioCodec::ALL
        .iter()
        .map(|&codec| {
            let a = AudioSettings {
                codec,
                bitrate: None,
                sample_rate: None,
                tracks: Vec::new(),
                loudness: None,
            };
            let why = vidcut_av::export::encode::resolve_audio(&a, 48_000, 2).err();
            (key(json!(codec)), json!(why.map(|e| e.to_string())))
        })
        .collect();
    json!({ "video": video, "audio": audio })
}

pub fn needs_gpu_info(prepared: &Prepared) -> bool {
    let more = prepared.outputs.iter().flat_map(|o| &o.more);
    std::iter::once(&prepared.settings)
        .chain(more.map(|m| &m.settings))
        .filter_map(|s| s.video.as_ref())
        .any(|v| v.encoder != EncoderChoice::Cpu)
}

pub fn completed_clips(prepared: &Prepared, done_outputs: usize) -> Vec<String> {
    let mut pending: HashMap<&str, usize> = HashMap::new();
    for o in &prepared.outputs {
        if let Some(id) = o.clip.as_deref() {
            *pending.entry(id).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for o in prepared.outputs.iter().take(done_outputs) {
        if let Some(id) = o.clip.as_deref()
            && let Some(left) = pending.get_mut(id)
        {
            *left = left.saturating_sub(1);
            if *left == 0 {
                out.push(id.to_string());
            }
        }
    }
    out
}

pub fn run(
    prepared: &Prepared,
    available: &Availability,
    decoder: Option<&vidcut_av::hw::GpuDecoder>,
    cancel: &AtomicBool,
    completed: &mut Vec<String>,
    progress: &mut dyn FnMut(usize, &Path, Progress),
) -> Result<Vec<Report>> {
    run_controlled(
        prepared, available, decoder, cancel, None, None, completed, progress,
    )
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn run_controlled(
    prepared: &Prepared,
    available: &Availability,
    decoder: Option<&vidcut_av::hw::GpuDecoder>,
    cancel: &AtomicBool,
    control: Option<&vidcut_av::export::RenderControl>,
    mut reload: Option<
        &mut dyn FnMut() -> std::result::Result<(RenderPlan, engine::subtitles::Subtitles), String>,
    >,
    completed: &mut Vec<String>,
    progress: &mut dyn FnMut(usize, &Path, Progress),
) -> Result<Vec<Report>> {
    check(prepared, available)?;
    let mut reports = Vec::new();
    let mut done = 0usize;
    let can_reload = prepared.outputs.len() == 1;
    for (i, o) in prepared.outputs.iter().enumerate() {
        if let Some(ctrl) = control {
            ctrl.wait_if_paused().map_err(|e| {
                if engine::is_cancelled(&e) {
                    Error::new(ErrorCode::Cancelled, "export cancelled")
                } else {
                    av_error(&e, ErrorCode::Export, format!("{}: ", o.path.display()))
                }
            })?;
        }
        let paths = std::iter::once(&o.path).chain(o.more.iter().map(|m| &m.path));
        for dir in paths.filter_map(|p| p.parent().filter(|d| !d.as_os_str().is_empty())) {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        }
        let more: Vec<engine::More> = o
            .more
            .iter()
            .map(|m| engine::More {
                settings: m.settings.clone(),
                output: m.path.clone(),
                numbering: m.numbering.clone(),
                data_burn_in: m.data_burn_in,
                hdr10plus_shots: m.hdr10plus_shots.clone(),
            })
            .collect();
        let outcome = if let Some(ctrl) = control {
            engine::run_controlled(
                &o.plan,
                &o.settings,
                &o.path,
                o.numbering.clone(),
                o.hdr10plus_shots.as_deref(),
                &more,
                available,
                decoder,
                &o.subtitles,
                ctrl,
                if can_reload { reload.take() } else { None },
                &mut |pr| progress(i, &o.written(), pr),
            )
        } else {
            engine::run_decoding_on_with_shots(
                &o.plan,
                &o.settings,
                &o.path,
                o.numbering.clone(),
                o.hdr10plus_shots.as_deref(),
                &more,
                available,
                decoder,
                &o.subtitles,
                cancel,
                &mut |pr| progress(i, &o.written(), pr),
            )
        };
        let made = match outcome {
            Ok(made) => made,
            Err(e) => {
                *completed = completed_clips(prepared, done);
                return Err(if engine::is_cancelled(&e) {
                    Error::new(ErrorCode::Cancelled, "export cancelled")
                } else {
                    av_error(&e, ErrorCode::Export, format!("{}: ", o.path.display()))
                });
            }
        };
        done += 1;
        let chosen = std::iter::once((&o.color, &o.metadata))
            .chain(o.more.iter().map(|m| (&m.color, &m.metadata)));
        for (report, (color, metadata)) in made.into_iter().zip(chosen) {
            reports.push(Report {
                color: report.color.or_else(|| color.clone()),
                metadata: report.metadata.or_else(|| metadata.clone()),
                ..report
            });
        }
    }
    *completed = completed_clips(prepared, done);
    Ok(reports)
}

fn check(prepared: &Prepared, available: &Availability) -> Result<()> {
    for o in &prepared.outputs {
        let more = o.more.iter().map(|m| (&m.settings, &m.path));
        for (settings, path) in std::iter::once((&o.settings, &o.path)).chain(more) {
            if let Some(v) = &settings.video {
                vidcut_av::export::encode::resolve_video(v, available).map_err(|e| {
                    av_error(&e, ErrorCode::Export, format!("{}: ", path.display()))
                })?;
            }
        }
    }
    Ok(())
}

fn from_av(e: vidcut_av::error::Error) -> Error {
    if vidcut_av::export::is_cancelled(&e) {
        Error::new(ErrorCode::Cancelled, "cancelled")
    } else {
        av_error(&e, ErrorCode::Export, String::new())
    }
}

pub fn av_error(e: &vidcut_av::error::Error, code: ErrorCode, prefix: String) -> Error {
    let code = match e {
        vidcut_av::error::Error::Missing(_) => ErrorCode::Dependency,
        _ => code,
    };
    Error::new(code, format!("{prefix}{e}"))
}

pub fn frame(
    p: &Project,
    at: &TimeSpec,
    out: &Path,
    media: Option<&str>,
    generator: Option<&Generator>,
    width: Option<u32>,
    playhead: Option<i64>,
) -> Result<Value> {
    let fps = p.fps();
    let (piece, (w, h), frame, colors, lut, grade, filter) = match (media, generator) {
        (Some(_), Some(_)) => {
            return Err(Error::usage("give media or generator, not both"));
        }
        (None, Some(generator)) => {
            let frames = default_length(p);
            let t = source_context(p, frames, &Default::default(), None).resolve(at)?;
            if t < 0 || t >= frames {
                return Err(Error::invalid(format!(
                    "frame {t} is outside the generator (0..{frames})"
                )));
            }
            let plan = render::generator_tape(p, generator, t, t + 1)?;
            (
                plan.video[0].clone(),
                (p.width(), p.height()),
                t,
                plan.colors,
                plan.output_lut,
                plan.timeline_grade,
                plan.resize_filter,
            )
        }
        (None, None) => {
            let t = p.time_context(playhead).resolve(at)?;
            if t < 0 || t >= p.end().max(1) {
                return Err(Error::invalid(format!(
                    "frame {t} is outside the timeline (0..{})",
                    p.end()
                )));
            }
            let plan = render::flatten_video(p, t, t + 1)?;
            (
                plan.video[0].clone(),
                (p.width(), p.height()),
                t,
                plan.colors,
                plan.output_lut,
                plan.timeline_grade,
                plan.resize_filter,
            )
        }
        (Some(id), None) => {
            let m = p
                .pooled(id)
                .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            let v = m
                .info
                .video
                .as_ref()
                .ok_or_else(|| Error::invalid(format!("{id} has no video")))?;
            let frames = p.clip_frames(m);
            let ctx = TimeContext {
                mark_in: None,
                mark_out: None,
                ..media_context(p, m, None)
            };
            let t = ctx.resolve(at)?;
            if t < 0 || t >= frames {
                return Err(Error::invalid(format!(
                    "frame {t} is outside {id} (0..{frames})"
                )));
            }
            (
                render::media_clip_frame(p, m, t),
                v.display_size(),
                t,
                vidcut_core::model::TimelineSpace::Sdr,
                None,
                None,
                p.resize_filter(),
            )
        }
    };
    let frame_size = (w, h);
    let (w, h) = match width {
        Some(nw) => (
            nw & !1,
            ((f64::from(nw) * f64::from(h) / f64::from(w)).round() as u32).max(2) & !1,
        ),
        None => (w, h),
    };
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let size = (w.max(2), h.max(2));
    let grade = grade.map(|g| g.at(frame as f64).into_owned());
    let finish = Finish {
        colors,
        lut: lut.as_deref(),
        grade: grade.as_ref(),
        filter,
        fonts: FontSet::of(&p.fonts()),
    };
    let sizes = (size, frame_size);
    vidcut_av::export::still::write_png(&piece, fps, sizes, finish, out, decoder.as_ref())
        .map_err(from_av)?;
    Ok(json!({ "path": out, "frame": frame, "width": w, "height": h }))
}

pub fn still(plan: &RenderPlan, out: &Path) -> Result<()> {
    let piece =
        (plan.video.first()).ok_or_else(|| Error::invalid("there is no picture at the frame"))?;
    let frame = plan.range.0;
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let grade = (plan.timeline_grade.as_ref()).map(|g| g.at(frame as f64).into_owned());
    let finish = Finish {
        lut: plan.output_lut.as_deref(),
        grade: grade.as_ref(),
        ..Finish::ungraded(plan)
    };
    let size = (plan.width, plan.height);
    vidcut_av::export::still::write_exr(piece, plan.fps, size, finish, out, decoder.as_ref())
        .map_err(from_av)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_av::export::encode::EncoderStatus;
    use vidcut_core::model::{Clip, Media, Settings};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("vidcut-export-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn proxy_project(use_proxies: bool, with_proxy: bool, hdr_original: bool) -> Project {
        let mut p = Project::new(Settings::default());
        p.settings.use_proxies = use_proxies;
        let pix_fmt = if hdr_original {
            "yuv420p10le"
        } else {
            "yuv420p"
        };
        let hdr = hdr_original.then_some("pq");
        let proxy = with_proxy.then(|| {
            json!({
                "file": "m1-proxy.mkv",
                "source_size": 100,
                "source_mtime_ns": 0,
                "width": 96,
                "height": 54,
                "codec": "h264",
            })
        });
        let media: Media = serde_json::from_value(json!({
            "id": "m1",
            "path": "/media/orig.mp4",
            "name": "Clip One",
            "size": 100,
            "mtime_ns": 0,
            "info": {
                "format": "mp4",
                "duration": 2.0,
                "start_time": 0.0,
                "video": {
                    "codec": "h264",
                    "width": 1920,
                    "height": 1080,
                    "sar": [1, 1],
                    "pix_fmt": pix_fmt,
                    "fps": "24",
                    "vfr": false,
                    "first_pts": 0.0,
                    "duration": 2.0,
                    "rotation": 0,
                    "hdr": hdr,
                },
                "audio": [],
            },
            "proxy": proxy,
        }))
        .unwrap();
        let clip: Clip = serde_json::from_value(json!({
            "id": "c1",
            "media": "m1",
            "start": 0,
            "duration": 24,
            "source_in": 0,
            "video": true,
            "enabled": true,
        }))
        .unwrap();
        p.media.push(media);
        p.tracks.clips_mut(0).push(clip);
        p
    }

    fn export_params(out: &Path, set: &[&str], per_clip: bool) -> ExportParams {
        serde_json::from_value(json!({
            "output": out,
            "preset": "h264-master",
            "set": set,
            "per_clip": per_clip,
            "overwrite": true,
        }))
        .unwrap()
    }

    #[test]
    fn vp9_on_qsv_is_choosable_where_qsv_encodes_it() {
        let intel = Availability {
            encoders: vec![EncoderStatus {
                encoder: "vp9_qsv".into(),
                kind: EncoderChoice::Qsv,
                device: None,
                pixel: "nv12".into(),
                ok: true,
                error: None,
            }],
        };
        assert_eq!(encodable(&intel, true)["video"]["vp9"]["qsv"], Value::Null);
    }

    #[test]
    fn prepare_keeps_original_by_default_even_with_use_proxies_on() {
        let dir = TempDir::new("default-orig");
        let proxy_file = dir.0.join("m1-proxy.mkv");
        std::fs::write(&proxy_file, b"proxy").unwrap();
        let p = proxy_project(true, true, false);
        let params = export_params(&dir.0.join("out.mov"), &[], false);
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert!(prepared.proxies_used.is_empty());
        assert!(notes(&prepared, &Default::default()).is_empty());
        match &prepared.outputs[0].plan.video[0] {
            render::VideoPiece::Source { path, .. } => {
                assert_eq!(path, Path::new("/media/orig.mp4"));
            }
            other => panic!("unexpected piece {other:?}"),
        }
    }

    #[test]
    fn prepare_with_use_proxy_media_uses_fresh_proxy_and_notes_it() {
        let dir = TempDir::new("with-proxy");
        let proxy_file = dir.0.join("m1-proxy.mkv");
        std::fs::write(&proxy_file, b"proxy").unwrap();
        let p = proxy_project(false, true, false);
        let params = export_params(
            &dir.0.join("out.mov"),
            &["video.use_proxy_media=true"],
            false,
        );
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(prepared.proxies_used, vec!["Clip One".to_string()]);
        assert_eq!(
            notes(&prepared, &Default::default()),
            vec![json!({
                "code": "proxy_media",
                "message": "Using proxy media for: Clip One",
            })]
        );
        match &prepared.outputs[0].plan.video[0] {
            render::VideoPiece::Source { path, .. } => assert_eq!(path, &proxy_file),
            other => panic!("unexpected piece {other:?}"),
        }
    }

    #[test]
    fn prepare_with_use_proxy_media_falls_back_when_proxy_missing() {
        let dir = TempDir::new("missing-proxy");
        let p = proxy_project(false, true, false);
        let params = export_params(
            &dir.0.join("out.mov"),
            &["video.use_proxy_media=true"],
            false,
        );
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert!(prepared.proxies_used.is_empty());
        assert_eq!(
            notes(&prepared, &Default::default()),
            vec![json!({
                "code": "proxy_media",
                "message": "No fresh proxy media found; exporting original media",
            })]
        );
        match &prepared.outputs[0].plan.video[0] {
            render::VideoPiece::Source { path, .. } => {
                assert_eq!(path, Path::new("/media/orig.mp4"));
            }
            other => panic!("unexpected piece {other:?}"),
        }
    }

    #[test]
    fn prepare_per_clip_with_use_proxy_media_substitutes_proxies() {
        let dir = TempDir::new("per-clip");
        let proxy_file = dir.0.join("m1-proxy.mkv");
        std::fs::write(&proxy_file, b"proxy").unwrap();
        let p = proxy_project(false, true, false);
        let params = export_params(&dir.0, &["video.use_proxy_media=true"], true);
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(prepared.proxies_used, vec!["Clip One".to_string()]);
        match &prepared.outputs[0].plan.video[0] {
            render::VideoPiece::Source { path, .. } => assert_eq!(path, &proxy_file),
            other => panic!("unexpected piece {other:?}"),
        }
    }

    #[test]
    fn choose_colors_uses_probed_proxy_color_not_original_hdr() {
        use vidcut_av::fixture::{Container, FixtureSpec, VideoCodec, generate};
        let dir = TempDir::new("probed-color");
        let proxy_file = dir.0.join("m1-proxy.mkv");
        let spec =
            FixtureSpec::new(VideoCodec::Ffv1, Container::Mkv, 96, 54, (24, 1), 2).no_audio();
        generate(&spec, &proxy_file).unwrap();
        let p = proxy_project(false, true, true);
        let params = export_params(
            &dir.0.join("out.mov"),
            &["video.use_proxy_media=true"],
            false,
        );
        let mut prepared = prepare(&p, &params, None, &dir.0).unwrap();
        choose_colors(&mut prepared, &p, &Default::default(), None).unwrap();
        assert_eq!(
            prepared.outputs[0].color.as_ref().unwrap().picture,
            PictureShare {
                frames: 24,
                pq: 0,
                hlg: 0,
                deep: 0,
            }
        );
    }

    #[test]
    fn completed_clips_marks_only_finished_per_clip_outputs_and_not_single_clip() {
        let dir = TempDir::new("completed-clips");
        let mut p = proxy_project(false, false, false);
        let mut c2 = p.tracks.at(0).clips[0].clone();
        c2.id = "c2".into();
        c2.start = 24;
        p.tracks.clips_mut(0).push(c2);
        let single = prepare(
            &p,
            &export_params(&dir.0.join("out.mov"), &[], false),
            None,
            &dir.0,
        )
        .unwrap();
        assert_eq!(
            completed_clips(&single, single.outputs.len()),
            Vec::<String>::new()
        );
        let per = prepare(&p, &export_params(&dir.0, &[], true), None, &dir.0).unwrap();
        assert_eq!(completed_clips(&per, 0), Vec::<String>::new());
        assert_eq!(completed_clips(&per, 1), vec!["c1".to_string()]);
        assert_eq!(
            completed_clips(&per, 2),
            vec!["c1".to_string(), "c2".to_string()]
        );
    }

    fn named_24fps_project(title: &str) -> Project {
        let mut p = proxy_project(false, false, false);
        p.settings.fps = vidcut_core::time::Rational::new(24, 1).unwrap();
        let tl: vidcut_core::model::Timeline = serde_json::from_value(json!({
            "id": "t1",
            "name": title,
            "start_tc": 86400,
            "tracks": [],
        }))
        .unwrap();
        p.timelines.push(tl);
        p.recent.push("t1".into());
        p
    }

    #[test]
    fn single_clip_timeline_name_suffix_subfolder_and_more_outputs() {
        let dir = TempDir::new("single-file-tab");
        let p = named_24fps_project("Reel A");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "timeline_name": true,
            "suffix": "_v2",
            "subfolder": "sub_a/sub_b",
            "more_outputs": [
                {"container": "mp4", "codec": "h264", "folder": "mp4_out"},
            ],
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].path,
            dir.0.join("sub_a/sub_b").join("Reel A_v2.mov")
        );
        assert_eq!(
            prepared.outputs[0].more[0].path,
            dir.0.join("mp4_out").join("Reel A_v2.mp4")
        );
    }

    #[test]
    fn single_clip_expands_percent_tags_and_leaves_unknown_percent_literal() {
        let dir = TempDir::new("single-tags");
        let p = named_24fps_project("Show");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("%Timeline Name_%Resolution_%Frame Rate_100%.mp4"),
            "preset": "h264-master",
            "suffix": "_%Video Codec_%Format",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].path,
            dir.0.join("Show_1920x1080_24_100%_H.264_MP4.mp4")
        );
    }

    #[test]
    fn single_clip_start_tc_adds_in_out_offset_for_movie_and_exr() {
        let dir = TempDir::new("start-tc");
        let mut p = named_24fps_project("Show");
        p.tracks.clip_mut(0, 0).duration = 300;
        let mov_params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mov"),
            "preset": "h264-master",
            "range": "240f..264f",
            "start_tc": "02:00:00:00",
            "overwrite": true,
        }))
        .unwrap();
        let mov = prepare(&p, &mov_params, None, &dir.0).unwrap();
        assert_eq!(mov.outputs[0].numbering.record, 173040);
        assert!(mov.outputs[0].numbering.timecode);

        let exr_params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("tc_exr_io10s.exr"),
            "preset": "openexr",
            "range": "240f..264f",
            "start_tc": "02:00:00:00",
            "no_timecode": true,
            "overwrite": true,
        }))
        .unwrap();
        let exr = prepare(&p, &exr_params, None, &dir.0).unwrap();
        assert_eq!(
            exr.outputs[0].written(),
            dir.0.join("tc_exr_io10s00173040.exr")
        );
        assert!(!exr.outputs[0].numbering.timecode);
    }

    #[test]
    fn single_clip_exr_suffix_goes_after_digits_and_taken_detects_existing() {
        let dir = TempDir::new("single-exr-suffix");
        let p = named_24fps_project("Show");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("stem1.exr"),
            "preset": "openexr",
            "suffix": "_v2",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let first = dir.0.join("stem1_00086400_v2.exr");
        assert_eq!(prepared.outputs[0].written(), first);
        std::fs::write(&first, b"exr").unwrap();
        assert_eq!(prepared.outputs[0].taken(), vec![first]);
    }

    #[test]
    fn per_clip_exr_source_names_uses_dot_separator_and_ignores_suffix() {
        let dir = TempDir::new("exr-source-names");
        let mut p = proxy_project(false, false, false);
        p.media.iter_mut().next().unwrap().path = PathBuf::from("/media/clip_o0.mov");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "openexr",
            "per_clip": true,
            "source_names": true,
            "suffix": "_ignored",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].written(),
            dir.0.join("clip_o0.00000000.exr")
        );
    }

    #[test]
    fn per_clip_exr_suffix_unique_and_no_frame_count_match_rules() {
        let dir = TempDir::new("exr-per-clip-rules");
        let mut p = proxy_project(false, false, false);
        p.media.iter_mut().next().unwrap().path = PathBuf::from("/media/Untitled.mov");
        let suffixed: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "openexr",
            "per_clip": true,
            "suffix": "_rsfx",
            "overwrite": true,
        }))
        .unwrap();
        assert_eq!(
            prepare(&p, &suffixed, None, &dir.0).unwrap().outputs[0].written(),
            dir.0.join("Untitled00000000_rsfx.exr")
        );

        let unique_suffix: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "openexr",
            "per_clip": true,
            "source_names": true,
            "unique": "suffix",
            "overwrite": true,
        }))
        .unwrap();
        assert_eq!(
            prepare(&p, &unique_suffix, None, &dir.0).unwrap().outputs[0].written(),
            dir.0.join("V1-0001_Untitled.00000000.exr")
        );

        let no_fc: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "openexr",
            "per_clip": true,
            "no_frame_count": true,
            "set": ["video.first_frame=1", "video.filename_digits=4"],
            "overwrite": true,
        }))
        .unwrap();
        assert_eq!(
            prepare(&p, &no_fc, None, &dir.0).unwrap().outputs[0].written(),
            dir.0.join("Event__0001_0001").join("Untitled0001.exr")
        );
    }

    #[test]
    fn per_clip_source_resolution_ignores_preset_dimensions() {
        let dir = TempDir::new("source-res");
        let mut p = proxy_project(false, false, false);
        let v = p.media.iter_mut().next().unwrap();
        let v = v.info.video.as_mut().unwrap();
        v.width = 640;
        v.height = 360;
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "youtube-1080p",
            "per_clip": true,
            "source_resolution": true,
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let out = &prepared.outputs[0];
        assert_eq!((out.plan.width, out.plan.height), (640, 360));
        let v = out.settings.video.as_ref().unwrap();
        assert_eq!((v.width, v.height), (None, None));
    }

    #[test]
    fn per_clip_commercial_reel_folders_places_default_reel_before_clip_folder() {
        let dir = TempDir::new("reel-folders");
        let p = named_24fps_project("Show");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "per_clip": true,
            "commercial": true,
            "reel_folders": true,
            "clip_folders": true,
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].path,
            dir.0
                .join("DefaultReelNum")
                .join("00000000_00000023")
                .join("orig00000000.mov")
        );
    }

    #[test]
    fn per_clip_commercial_reel_folders_uses_sanitized_media_reel() {
        let dir = TempDir::new("reel-folders-named");
        let mut p = named_24fps_project("Show");
        p.media.iter_mut().next().unwrap().reel = Some("A001/B:02".into());
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "per_clip": true,
            "commercial": true,
            "reel_folders": true,
            "clip_folders": true,
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].path,
            dir.0
                .join("A001_B_02")
                .join("00000000_00000023")
                .join("orig00000000.mov")
        );
        p.media.iter_mut().next().unwrap().reel = Some("...".into());
        let fallback = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            fallback.outputs[0].path,
            dir.0
                .join("DefaultReelNum")
                .join("00000000_00000023")
                .join("orig00000000.mov")
        );
    }

    #[test]
    fn preserved_path_preview_shows_tail_and_head_levels() {
        assert_eq!(
            preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 0, LevelsFrom::Tail),
            None
        );
        let tail = format!("{}c", std::path::MAIN_SEPARATOR);
        assert_eq!(
            preserved_path_preview(Path::new("/a/b/c/clip.mov"), 1, LevelsFrom::Tail),
            Some(tail)
        );
        #[cfg(windows)]
        {
            assert_eq!(
                preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 1, LevelsFrom::Head),
                Some("\\a\\b\\c".into())
            );
            assert_eq!(
                preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 2, LevelsFrom::Head),
                Some("\\b\\c".into())
            );
        }
    }

    #[test]
    fn mismatched_single_and_per_clip_flags_are_refused() {
        let dir = TempDir::new("flag-refusals");
        let p = proxy_project(false, false, false);
        let single_with_per_clip: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mp4"),
            "preset": "h264-master",
            "source_resolution": true,
        }))
        .unwrap();
        assert!(prepare(&p, &single_with_per_clip, None, &dir.0).is_err());

        let per_clip_with_start_tc: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "per_clip": true,
            "start_tc": "02:00:00:00",
        }))
        .unwrap();
        assert!(prepare(&p, &per_clip_with_start_tc, None, &dir.0).is_err());

        let reel_without_commercial: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "per_clip": true,
            "reel_folders": true,
        }))
        .unwrap();
        assert!(prepare(&p, &reel_without_commercial, None, &dir.0).is_err());
    }

    #[test]
    fn sanitize_and_suffix_strip_windows_reserved_chars_and_trailing_dots() {
        assert_eq!(sanitize("C: Master/1*?. "), "C_ Master_1__");
        assert_eq!(sanitize_suffix(":v2. "), "_v2");
        assert_eq!(sanitize_suffix(":v2?"), "_v2_");
    }

    #[test]
    fn single_clip_keeps_dotted_dir_and_dotted_extensionless_stem() {
        let dir = TempDir::new("dotted-paths");
        let p = named_24fps_project("Reel A");
        let dotted_dir = dir.0.join("v1.2");
        let tl_params: ExportParams = serde_json::from_value(json!({
            "output": dotted_dir,
            "timeline_name": true,
            "overwrite": true,
        }))
        .unwrap();
        let tl_prep = prepare(&p, &tl_params, None, &dir.0).unwrap();
        assert_eq!(tl_prep.outputs[0].path, dotted_dir.join("Reel A.mov"));

        let ep_params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("Episode 1.2"),
            "preset": "h264-master",
            "suffix": "_v2",
            "overwrite": true,
        }))
        .unwrap();
        let ep_prep = prepare(&p, &ep_params, None, &dir.0).unwrap();
        assert_eq!(ep_prep.outputs[0].path, dir.0.join("Episode 1.2_v2.mov"));
    }

    #[test]
    fn refuse_written_twice_respects_set_container_and_extensionless_suffix() {
        let dir = TempDir::new("refuse-twice-set");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("Episode 1.2"),
            "preset": "h264-master",
            "set": ["container=mp4"],
            "suffix": "_v2",
            "more_outputs": [
                {"container": "mp4", "codec": "h264"},
            ],
        }))
        .unwrap();
        assert!(refuse_written_twice(&params).is_err());
    }

    #[test]
    fn per_clip_template_expands_braces_and_percent_tags_in_one_pass() {
        let dir = TempDir::new("single-pass-tags");
        let mut p = named_24fps_project("Show");
        p.media.iter_mut().next().unwrap().path =
            PathBuf::from("/media/shot_%Resolution_{name}.mov");
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0,
            "preset": "h264-master",
            "per_clip": true,
            "no_frame_count": true,
            "name": "{source}_%Format",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(
            prepared.outputs[0].path,
            dir.0.join("shot_%Resolution_{name}_MOV.mov")
        );
    }

    fn trailing_subtitle_project(with_clip: bool, shown: bool) -> Project {
        let mut p = proxy_project(false, false, false);
        p.settings.fps = vidcut_core::time::Rational::new(24, 1).unwrap();
        if !with_clip {
            p.tracks.clips_mut(0).retain(|_| false);
        }
        vidcut_core::ops::subtitles::add_track(&mut p, None);
        vidcut_core::ops::subtitles::add_cue(
            &mut p,
            0,
            168,
            Some(240),
            None,
            "After clip",
            None,
            vec![],
        )
        .unwrap();
        p.subtitles[0].shown = shown;
        p
    }

    #[test]
    fn prepare_entire_timeline_extends_past_last_clip_for_shown_trailing_subtitle() {
        let dir = TempDir::new("trailing-sub-shown");
        let p = trailing_subtitle_project(true, true);
        let params = export_params(&dir.0.join("out.mov"), &[], false);
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let o = &prepared.outputs[0];
        assert_eq!((o.plan.frames, o.plan.range), (240, (0, 240)));
        assert_eq!(
            o.plan.video.last(),
            Some(&render::VideoPiece::Black { frames: 216 })
        );
        assert!(o.subtitles.burn.is_none());
    }

    #[test]
    fn prepare_entire_timeline_extends_for_hidden_trailing_subtitle() {
        let dir = TempDir::new("trailing-sub-hidden");
        let p = trailing_subtitle_project(true, false);
        let params = export_params(&dir.0.join("out.mov"), &[], false);
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let o = &prepared.outputs[0];
        assert_eq!((o.plan.frames, o.plan.range), (240, (0, 240)));
        assert_eq!(
            o.plan.video.last(),
            Some(&render::VideoPiece::Black { frames: 216 })
        );
        assert!(o.subtitles.burn.is_none());
    }

    #[test]
    fn prepare_burn_in_includes_trailing_cue_in_black_gap() {
        let dir = TempDir::new("trailing-sub-burn");
        let p = trailing_subtitle_project(true, true);
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mov"),
            "preset": "h264-master",
            "subtitles_as": "burn",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let o = &prepared.outputs[0];
        assert_eq!(o.plan.frames, 240);
        let burn = o.subtitles.burn.as_ref().unwrap();
        assert_eq!(burn.cues.len(), 1);
        assert_eq!(
            (
                burn.cues[0].start,
                burn.cues[0].end,
                burn.cues[0].text.as_str()
            ),
            (168, 240, "After clip")
        );
    }

    #[test]
    fn subtitles_beside_includes_trailing_cue_in_entire_timeline_export() {
        let dir = TempDir::new("trailing-sub-file");
        let p = trailing_subtitle_project(true, true);
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mov"),
            "preset": "h264-master",
            "subtitles": ["S1"],
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        assert_eq!(prepared.outputs[0].plan.frames, 240);
        let beside = subtitles_beside(&p, &prepared, &params).unwrap();
        assert_eq!(beside.len(), 1);
        assert_eq!(beside[0].cues, 1);
        assert!(beside[0].text.contains("00:00:07,000 --> 00:00:10,000"));
    }

    #[test]
    fn prepare_entire_timeline_succeeds_for_subtitle_only_timeline() {
        let dir = TempDir::new("trailing-sub-only");
        let p = trailing_subtitle_project(false, true);
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mov"),
            "preset": "h264-master",
            "subtitles_as": "burn",
            "overwrite": true,
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let o = &prepared.outputs[0];
        assert_eq!(o.plan.frames, 240);
        assert_eq!(
            o.plan.video,
            vec![render::VideoPiece::Black { frames: 240 }]
        );
        assert_eq!(o.subtitles.burn.as_ref().unwrap().cues.len(), 1);
    }

    #[test]
    fn choose_once_skips_hdr10plus_analysis_on_sdr_range_timelines() {
        use vidcut_core::model::TimelineColors;

        let dir = TempDir::new("sdr-range-hdr10plus");
        let lights = Lights::default();
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mp4"),
            "preset": "h265-master",
            "set": ["video.hdr=pq", "video.hdr_metadata=hdr10plus"],
            "overwrite": true,
        }))
        .unwrap();
        for space in [
            TimelineColors::Sdr,
            TimelineColors::P3D65,
            TimelineColors::P3D65Gamma24,
            TimelineColors::P3Dci,
            TimelineColors::P3D60,
            TimelineColors::Rec2020,
        ] {
            let mut p = proxy_project(false, false, true);
            p.settings.timeline_colors = space;
            let mut prepared = prepare(&p, &params, None, &dir.0).unwrap();
            let todo = choose_once(&mut prepared, &p, &Default::default(), &lights, false);
            assert!(todo.is_empty(), "{space:?}: {todo:?}");
        }
        let mut p = proxy_project(false, false, true);
        p.settings.timeline_colors = TimelineColors::Pq;
        let mut prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let todo = choose_once(&mut prepared, &p, &Default::default(), &lights, false);
        assert_eq!(todo.len(), 1);
    }

    #[test]
    fn export_and_import_preset_round_trip_and_refuse_conflicts() {
        let dir = TempDir::new("preset-io");
        let presets_dir = dir.0.join("presets");
        let out_file = dir.0.join("exported.toml");
        let base = builtin_presets()
            .into_iter()
            .find(|p| p.name == "h264-master")
            .unwrap();
        let exported = export_preset_from(&base, &out_file, false, false).unwrap();
        assert_eq!(exported["preset"]["name"], json!("h264-master"));
        assert!(out_file.is_file());
        assert!(export_preset_from(&base, &out_file, false, false).is_err());
        assert!(import_preset_into(&presets_dir, &out_file, None, false, false).is_err());
        let imported =
            import_preset_into(&presets_dir, &out_file, Some("web-copy"), false, false).unwrap();
        assert_eq!(imported["preset"]["name"], json!("web-copy"));
        assert!(presets_dir.join("web-copy.toml").is_file());
        assert!(
            import_preset_into(&presets_dir, &out_file, Some("web-copy"), false, false).is_err()
        );
        let replaced =
            import_preset_into(&presets_dir, &out_file, Some("web-copy"), true, false).unwrap();
        assert_eq!(replaced["preset"]["settings"], json!(base.settings));
    }

    #[test]
    fn describe_reports_estimated_bytes_and_additional_output_data_burn_in() {
        let dir = TempDir::new("describe-est-burn");
        let p = trailing_subtitle_project(true, true);
        let params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("out.mov"),
            "preset": "h264-master",
            "set": ["video.bitrate=8000000", "video.passes=1", "audio.bitrate=192000"],
            "subtitles_as": "burn",
            "overwrite": true,
            "more_outputs": [
                {
                    "container": "mov",
                    "codec": "prores",
                    "profile": "proxy",
                    "data_burn_in": "none",
                    "folder": "clean"
                },
                {
                    "container": "mov",
                    "codec": "prores",
                    "profile": "proxy",
                    "data_burn_in": "same_as_project",
                    "folder": "burned"
                }
            ]
        }))
        .unwrap();
        let prepared = prepare(&p, &params, None, &dir.0).unwrap();
        let plan = describe(&prepared, &Availability::default());
        let main = &plan["outputs"][0];
        let clean = &main["more"][0];
        let burned = &main["more"][1];
        assert_eq!(main["estimated_bytes"], json!(10_295_296));
        assert_eq!(clean["estimated_bytes"], json!(45_470_296));
        assert_eq!(burned["estimated_bytes"], json!(45_470_296));
        assert_eq!(plan["estimated_bytes"], json!(101_235_888));
        assert_eq!(main["burned_in"]["cues"], json!(1));
        assert_eq!(clean["data_burn_in"], json!("none"));
        assert!(clean.get("burned_in").is_none());
        assert_eq!(burned["data_burn_in"], json!("same_as_project"));
        assert_eq!(burned["burned_in"]["cues"], json!(1));
    }

    #[test]
    fn import_preset_defaults_title_to_name_override_and_trims_file_name() {
        let dir = TempDir::new("preset-import-title");
        let presets_dir = dir.0.join("presets");
        let minimal = dir.0.join("old-stem.toml");
        std::fs::write(
            &minimal,
            "[settings]\ncontainer = \"mp4\"\n[settings.video]\ncodec = \"h264\"\n",
        )
        .unwrap();
        let renamed =
            import_preset_into(&presets_dir, &minimal, Some("  web-copy  "), false, false).unwrap();
        assert_eq!(renamed["preset"]["name"], json!("web-copy"));
        assert_eq!(renamed["preset"]["title"], json!("web-copy"));

        let explicit = dir.0.join("explicit.toml");
        std::fs::write(
            &explicit,
            "name = \"  padded-name  \"\ntitle = \"Client Delivery\"\n[settings]\ncontainer = \"mp4\"\n[settings.video]\ncodec = \"h264\"\n",
        )
        .unwrap();
        let trimmed = import_preset_into(&presets_dir, &explicit, None, false, false).unwrap();
        assert_eq!(trimmed["preset"]["name"], json!("padded-name"));
        assert_eq!(trimmed["preset"]["title"], json!("Client Delivery"));
        assert!(presets_dir.join("padded-name.toml").is_file());
    }

    #[test]
    fn resolved_job_target_resolves_recorded_single_and_per_clip_paths() {
        let dir = TempDir::new("job-target");
        let p = named_24fps_project("Main Cut");
        let single: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("draft.mov"),
            "preset": "h264-master",
            "timeline_name": true,
            "suffix": "_v2",
            "subfolder": "deliver/day1"
        }))
        .unwrap();
        let (path, is_dir) = resolved_job_target(&single, "t1", None, Some(&p), None);
        assert!(!is_dir);
        assert_eq!(path, dir.0.join("deliver/day1/Main Cut_v2.mov"));

        let recorded = vec![dir.0.join("actual/rendered.mov")];
        let (rec_path, rec_dir) =
            resolved_job_target(&single, "t1", None, Some(&p), Some(&recorded));
        assert!(!rec_dir);
        assert_eq!(rec_path, dir.0.join("actual/rendered.mov"));

        let per_clip: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("uncreated-clips"),
            "preset": "h264-master",
            "per_clip": true,
            "subfolder": "vfx"
        }))
        .unwrap();
        let (clip_dir, clip_is_dir) = resolved_job_target(&per_clip, "t1", None, Some(&p), None);
        assert!(clip_is_dir);
        assert_eq!(clip_dir, dir.0.join("uncreated-clips/vfx"));
    }

    #[test]
    fn primary_shots_splits_by_video_cuts_and_ignores_titles() {
        let mut p = named_24fps_project("Shots");
        let base = p.tracks.at(0).clips[0].clone();
        p.tracks.clips_mut(0).retain(|_| false);
        let clip_a = Clip {
            id: "c1".into(),
            start: 0,
            duration: 48,
            ..base.clone()
        };
        let clip_b = Clip {
            id: "c2".into(),
            start: 72,
            duration: 48,
            ..base.clone()
        };
        p.tracks.clips_mut(0).push(clip_a);
        p.tracks.clips_mut(0).push(clip_b);
        let mut title = Clip {
            id: "t1".into(),
            start: 10,
            duration: 30,
            ..base
        };
        title.title = Some(vidcut_core::model::Title::new("Hi"));
        let mut v2 = vidcut_core::model::Track::new("V2", vidcut_core::model::TrackKind::Video);
        v2.clips.push(title);
        p.tracks.push(v2);

        assert_eq!(
            primary_shots(&p, (0, 120)),
            vec![(0, 48), (48, 72), (72, 120)]
        );
        assert_eq!(
            primary_shots(&p, (10, 90)),
            vec![(0, 38), (38, 62), (62, 80)]
        );
    }

    #[test]
    fn export_prepare_burns_nested_subtitles_only_when_burn_enabled() {
        let dir = TempDir::new("nested-sub-burn");
        let mut p = trailing_subtitle_project(true, true);
        let mut t1_tl = p.new_timeline("Inner".into(), String::new());
        t1_tl.tracks = std::mem::take(&mut p.tracks);
        t1_tl.subtitles = std::mem::take(&mut p.subtitles);
        let t1 = t1_tl.id.clone();
        p.add_timeline(t1_tl);
        let mut host = p.new_timeline("Host".into(), String::new());
        let nested: vidcut_core::model::Clip = serde_json::from_value(json!({
            "id": "c99",
            "media": "",
            "compound": t1,
            "start": 0,
            "duration": 240,
            "source_in": 0,
            "video": true,
            "enabled": true,
        }))
        .unwrap();
        host.tracks.clips_mut(0).push(nested);
        p.add_timeline(host);
        vidcut_core::ops::nested::synced(&mut p);
        assert!(p.subtitles.is_empty());

        let off_params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("no_burn.mp4"),
            "preset": "h264-master",
            "overwrite": true,
        }))
        .unwrap();
        let off = prepare(&p, &off_params, None, &dir.0).unwrap();
        assert!(off.outputs[0].subtitles.burn.is_none());

        let burn_params: ExportParams = serde_json::from_value(json!({
            "output": dir.0.join("burn.mp4"),
            "preset": "h264-master",
            "subtitles_as": "burn",
            "overwrite": true,
        }))
        .unwrap();
        let burned = prepare(&p, &burn_params, None, &dir.0).unwrap();
        let track = burned.outputs[0].subtitles.burn.as_ref().unwrap();
        assert_eq!(track.cues.len(), 1);
        assert_eq!(track.cues[0].text, "After clip");
    }
}
