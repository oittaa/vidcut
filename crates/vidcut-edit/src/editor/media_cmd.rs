use std::collections::HashSet;
use std::path::Path;

use crate::describe::{Words, bin_name, file_name, files, set};
use crate::ops;
use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AnalyzeBlack, AnalyzeDuckingAnswer, AnalyzeLoudnessAnswer, AnalyzeRangesEntry, AnalyzeScenes,
    AnalyzeScenesEntry, AnalyzeSilence, AnalyzeWords, AnalyzeWordsAnswer, AnalyzeWordsMix,
    AnalyzeWordsTarget, AnalyzedSceneCut, BusLoudnessEntry, ClipRef, DuckShownAnswer,
    KnownVoiceInfo, LoudnessHistory, MediaAdd, MediaAddFolderAnswer, MediaAnswer, MediaCommand,
    MediaCompoundAnswer, MediaCompoundRemoveAnswer, MediaDetailsAnswer, MediaGetAnswer,
    MediaIdAnswer, MediaIdsAnswer, MediaItemAnswer, MediaLeaveOutAnswer, MediaMarksAnswer,
    MediaMarksSet, MediaProxySummary, MediaSequenceSummary, MediaSet, MediaSubclip,
    MediaTranscriptsListAnswer, MediaTranscriptsMainAnswer, MediaTranscriptsRemoveAnswer,
    MediaUser, MediaVideoSummary, MediaWordsSet, MediaWordsSetAnswer, OneOrMany, PoolMode, PoolSet,
    PoolSort, Request, SidecarAction, StoryboardRender, TimelineRef, TrackNames, TrackRef,
    VoicesSave, VoicesSaveAnswer,
};
use vidcut_project::analysis::{self, BusLoudness, SilenceSettings};
use vidcut_project::lookup;
use vidcut_project::loudness::{self, LoudnessPoint};
use vidcut_project::model::{
    BusOrTrack, Media, MediaId, PoolItemId, Project, SheetId, WordsChange,
};
use vidcut_project::speech::{Detect, SpeechParams, SpokenWord};
use vidcut_project::time::{RangeSpec, Rational, TimeContext, TimeSpec, format_timecode};
use vidcut_project::transcript;

use super::import::marked_span;
use super::media::{
    FolderImport, PoolFiles, add_folder, add_media, checked_lut, no_media, pool_items,
    proxy_generate, proxy_remove, raw_get_clip, raw_reset_clip, raw_set_clip, raw_sidecar,
    raw_target, raw_targets, relink, still_secs,
};
use super::query::measured_range;
use super::resolve::*;
use super::speech::*;
use super::{Ask, CalcCtx, Missing};

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(MediaAnswer, TrackNames)>> {
    let settings = calc.settings;
    let Request::Media(cmd) = request else {
        return None;
    };
    let res = match cmd {
        MediaCommand::MediaAdd(params) => {
            return Some(media_add(p, sheet_id, params, calc).map(|a| (a, TrackNames::default())));
        }
        MediaCommand::MediaAddFolder {
            path,
            bin,
            sequence,
            fps,
        } => {
            return Some(
                media_add_folder(p, sheet_id, path, bin.as_deref(), *sequence, *fps, calc)
                    .map(|a| (a, TrackNames::default())),
            );
        }
        MediaCommand::MediaRemove { media } => media_remove(p, media),
        MediaCommand::MediaRelink {
            media,
            path,
            search,
        } => {
            return Some(
                media_relink(
                    p,
                    sheet_id,
                    calc,
                    media.as_ref(),
                    path.as_deref(),
                    search,
                    dry_run,
                )
                .map(|a| (a, TrackNames::default())),
            );
        }
        MediaCommand::MediaRename { media, name } => media_rename(p, *media, name),
        MediaCommand::MediaSubclip(params) => media_subclip(p, sheet_id, params, calc.now_ms),
        MediaCommand::MediaSubclipSet {
            media,
            range,
            full_extents,
        } => media_subclip_set(p, sheet_id, *media, range.as_ref(), *full_extents),
        MediaCommand::MediaTranscribe {
            media,
            stream,
            speech,
            again,
        } => {
            return Some(
                media_transcribe_edit(p, media, *stream, speech, *again, calc)
                    .map(|a| (a, TrackNames::default())),
            );
        }
        MediaCommand::MediaLeaveOut { media, words, back } => {
            media_leave_out(p, *media, words, *back)
        }
        MediaCommand::MediaTranscriptsMain {
            media,
            stream,
            transcript,
        } => {
            return Some(
                media_transcripts_main(p, *media, *stream, transcript.as_deref(), calc)
                    .map(|a| (a, TrackNames::default())),
            );
        }
        MediaCommand::MediaWordsSet(params) => {
            return Some(media_words_set(p, params, calc).map(|a| (a, TrackNames::default())));
        }
        MediaCommand::MediaSet(params) => {
            return Some(media_set(p, params, calc, dry_run).map(|a| (a, TrackNames::default())));
        }
        MediaCommand::MediaMarksSet(params) => media_marks_set(p, sheet_id, params),
        MediaCommand::MediaFlagsAdd {
            media,
            clips,
            color,
        } => media_flags_add(p, sheet_id, media.as_ref(), clips.as_ref(), color, playhead),
        MediaCommand::MediaFlagsClear {
            media,
            clips,
            color,
        } => media_flags_clear(
            p,
            sheet_id,
            media.as_ref(),
            clips.as_ref(),
            color.as_deref(),
            playhead,
        ),
        MediaCommand::MediaMarksClear {
            media,
            compound,
            timeline,
            part,
        } => media_marks_clear(
            p,
            sheet_id,
            *media,
            compound.as_ref(),
            timeline.as_ref(),
            *part,
        ),
        MediaCommand::MediaMove { media, bin } => media_move(p, media, bin),
        MediaCommand::ProxyGenerate { media, width, auto } => {
            return Some(
                proxy_generate(p, calc, settings, media.as_ref(), *width, *auto, dry_run)
                    .map(|a| (MediaAnswer::ProxyGenerate(a), TrackNames::default())),
            );
        }
        MediaCommand::ProxyRemove { media } => {
            proxy_remove(p, calc, settings, media.as_ref(), dry_run).map(MediaAnswer::ProxyRemove)
        }
        MediaCommand::BinsAdd { path } => bins_add(p, path),
        MediaCommand::BinsRemove { path } => bins_remove(p, path),
        MediaCommand::BinsRename { path, to } => bins_rename(p, path, to),
        MediaCommand::MediaCompound {
            range,
            name,
            bin,
            start_tc,
        } => media_compound(
            p,
            sheet_id,
            range.as_ref(),
            name.as_deref(),
            bin.as_deref(),
            start_tc.as_ref(),
            playhead,
        ),
        MediaCommand::MediaCompoundRemove { compound } => media_compound_remove(p, *compound),
        MediaCommand::RawSet { clips, raw } => raw_set(p, sheet_id, clips.as_ref(), raw, playhead),
        MediaCommand::RawReset { clips } => raw_reset(p, sheet_id, clips.as_ref(), playhead),
        MediaCommand::RawSidecar { clip, action } => {
            return Some(
                raw_sidecar_cmd(p, sheet_id, clip.as_ref(), *action, calc, playhead, dry_run)
                    .map(|a| (a, TrackNames::default())),
            );
        }
        _ => return None,
    };
    Some(
        res.map(|a| (a, TrackNames::default()))
            .map_err(Missing::from),
    )
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(MediaAnswer, TrackNames)>> {
    let Request::Media(cmd) = request else {
        return None;
    };
    let _settings = calc.settings;
    let plain = |res: Result<MediaAnswer>| {
        res.map(|a| (a, TrackNames::default()))
            .map_err(Missing::from)
    };
    Some(match cmd {
        MediaCommand::MediaList {} => media_list(p, calc).map(|a| (a, TrackNames::default())),
        MediaCommand::MediaGet { media } => {
            media_get(p, sheet_id, *media, calc).map(|a| (a, TrackNames::default()))
        }
        MediaCommand::MediaDetails { media } => {
            media_details(p, *media, calc).map(|a| (a, TrackNames::default()))
        }
        MediaCommand::MediaTranscribe {
            media,
            stream,
            speech,
            again,
        } => media_transcribe_query(p, media, *stream, speech, *again, calc)
            .map(|a| (a, TrackNames::default())),
        MediaCommand::VoicesSave(params) => {
            voices_save(p, params, calc, dry_run).map(|a| (a, TrackNames::default()))
        }
        MediaCommand::MediaTranscriptsList { media, stream } => {
            media_transcripts_list(p, *media, *stream, calc).map(|a| (a, TrackNames::default()))
        }
        MediaCommand::MediaTranscriptsRemove {
            media,
            stream,
            transcripts,
        } => media_transcripts_remove(p, *media, *stream, transcripts, calc, dry_run)
            .map(|a| (a, TrackNames::default())),
        MediaCommand::BinsList {} => Ok((bins_list(p), TrackNames::default())),
        MediaCommand::AnalyzeSilence(params) => {
            analyze_silence(p, sheet_id, params, calc, playhead)
        }
        MediaCommand::AnalyzeScenes(params) => analyze_scenes(p, sheet_id, params, calc, playhead),
        MediaCommand::AnalyzeBlack(params) => analyze_black(p, sheet_id, params, calc, playhead),
        MediaCommand::AnalyzeLoudness { range, history } => {
            analyze_loudness(p, sheet_id, range.as_ref(), *history, calc, playhead)
        }
        MediaCommand::AnalyzeDucking { track, range, duck } => analyze_ducking(
            p,
            sheet_id,
            track,
            range.as_ref(),
            duck.as_ref(),
            calc,
            playhead,
        ),
        MediaCommand::AnalyzeWords(params) => {
            return Some(analyze_words(p, sheet_id, params, calc, playhead));
        }
        MediaCommand::RawGet { clip } => plain(raw_get(p, sheet_id, clip.as_ref(), playhead)),
        MediaCommand::VoicesList {}
        | MediaCommand::VoicesRename { .. }
        | MediaCommand::VoicesRemove { .. }
        | MediaCommand::StoryboardRender(_)
        | MediaCommand::PoolSet(_) => Err(Error::internal(format!(
            "{} is answered by the session, not the editor",
            request.method()
        ))
        .into()),
        _ => return None,
    })
}

fn finite(db: f64) -> Option<f64> {
    db.is_finite().then_some(db)
}

pub(super) fn media_item(
    p: &Project,
    m: &Media,
    calc: &CalcCtx<'_>,
    proxies: &Path,
) -> Ask<MediaItemAnswer> {
    let frames = p.clip_frames(m);
    let still = m.is_still();
    let video = m.info.video.as_ref().map(|v| {
        let (width, height) = v.display_size();
        MediaVideoSummary {
            width,
            height,
            fps: (!still).then(|| v.fps.to_string()),
            codec: v.codec.clone(),
            rotation: v.rotation,
            fields: v.fields,
            hdr: m.video_as_read().and_then(|r| r.hdr),
        }
    });
    let proxy = match &m.proxy {
        Some(px) => {
            let (path, exists) = calc.proxy_file(proxies, &px.file)?;
            let missing = !exists;
            Some(MediaProxySummary {
                file: px.file.clone(),
                path,
                width: px.width,
                height: px.height,
                codec: px.codec.clone(),
                stale: m.fresh_proxy().is_none(),
                missing,
            })
        }
        None => None,
    };
    let timecode = m.info.timecode.map(|tc| {
        let fps = match &m.info.video {
            Some(v) if v.fps == tc.rate => v.fps,
            _ => p.fps(),
        };
        let frames = m.timecode_at(fps).round() as i64;
        format_timecode(frames, fps, 0, tc.drop_frame)
    });
    let mut transcripts = Vec::new();
    for s in 0..m.info.audio.len() as u32 {
        let kept = calc.transcripts(m, s)?.unwrap_or_default();
        let main = transcripts::main(&kept, transcripts::choice(m, s))
            .map(|k| k.key.clone())
            .unwrap_or_default();
        transcripts.extend(kept_info(s, &kept, &main));
    }
    Ok(MediaItemAnswer {
        id: m.id,
        name: m.name.clone(),
        path: m.path.clone(),
        frames,
        duration_tc: p.clip_timecode(m, frames),
        video,
        audio_streams: m.info.audio.len(),
        subtitles: m.subtitles.clone(),
        font: m.font.clone(),
        missing: !calc.is_present(m)?,
        marks: m.marks.clone(),
        bin: m.bin.clone(),
        imported_ms: m.imported_ms,
        matte: m.matte.clone(),
        color: m.color.clone(),
        flags: m.flags.clone(),
        camera: m.camera.clone(),
        reel: m.reel.clone(),
        created: m.created.clone(),
        scene: m.scene.clone(),
        shot: m.shot.clone(),
        take: m.take.clone(),
        comment: m.comment.clone(),
        group: p.group_of(m.id).map(|g| g.id),
        color_space: m.color_space,
        input_lut: m.input_lut.clone(),
        alpha_mode: m.alpha_mode,
        upscale: m.upscale,
        still,
        sequence: m.sequence.as_ref().map(MediaSequenceSummary::from),
        proxy,
        timecode,
        subclip: m.subclip,
        markers: m.markers.clone(),
        transcripts,
        words: m.words.clone(),
        left_out: m.left_out.clone(),
    })
}

fn media_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MediaAdd,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let settings = calc.settings;
    let MediaAdd {
        paths,
        bin,
        sequence,
        fps,
        matte,
    } = params;
    if fps.is_some() && !sequence {
        return Err(Error::usage(
            "fps is the frame rate of image sequences: add them with sequence",
        )
        .into());
    }
    matte_target(p, matte.as_ref(), bin.is_some())?;
    let (mut ids, mut named) = (Vec::new(), HashSet::new());
    let mut files = PoolFiles::of(p);
    for path in paths {
        let rate = sequence.then(|| fps.unwrap_or(p.fps()));
        let probed = calc.probe(path, rate)??;
        if matte.is_some() && probed.info.video.is_none() {
            return Err(Error::invalid(format!(
                "{} has no pictures to be a matte",
                path.display()
            ))
            .into());
        }
        let still = still_secs(p, sheet_id, settings)?;
        let (id, subclips) = add_media(
            p,
            sheet_id,
            &mut files,
            (probed, matte.as_ref()),
            still,
            calc.now_ms,
        );
        for id in std::iter::once(id).chain(subclips) {
            if named.insert(id) {
                ids.push(id);
            }
        }
    }
    if let Some(bin) = bin {
        ops::move_media(p, &pool_items(&ids), bin)?;
    }
    Ok(MediaAnswer::MediaAdd(MediaIdsAnswer { media: ids }))
}

#[allow(clippy::too_many_arguments)]
fn media_add_folder(
    p: &mut Project,
    sheet_id: &SheetId,
    path: &Path,
    bin: Option<&str>,
    sequence: bool,
    fps: Option<Rational>,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    if fps.is_some() && !sequence {
        return Err(Error::usage(
            "fps is the frame rate of image sequences: add them with sequence",
        )
        .into());
    }
    let parent = bin.unwrap_or_default().to_string();
    if !ops::has_bin(p, &parent) {
        return Err(Error::not_found(format!("no bin {parent:?}; add it with bins.add")).into());
    }
    let folder = calc.read_folder(path)??;
    let name = folder.name().trim().to_string();
    if name.is_empty() {
        return Err(Error::usage(format!("{} has no name to give its bin", path.display())).into());
    }
    let top = match parent.is_empty() {
        true => name,
        false => format!("{parent}/{name}"),
    };
    let mut out = FolderImport {
        sequence,
        fps,
        ..FolderImport::default()
    };
    let mut files = PoolFiles::of(p);
    add_folder(p, sheet_id, calc, &mut files, &folder, &top, &mut out)?;
    if out.media.is_empty() {
        return Err(Error::media(no_media(path, &out.skipped)).into());
    }
    Ok(MediaAnswer::MediaAddFolder(MediaAddFolderAnswer {
        bin: top,
        media: out.media,
        skipped: out.skipped,
    }))
}

fn media_list(p: &Project, calc: &CalcCtx<'_>) -> Ask<MediaAnswer> {
    calc.present_all(p.pool_media())?;
    let proxies = &calc.settings.proxy_dir;
    let mut items = Vec::new();
    for m in p.pool_media() {
        items.push(media_item(p, m, calc, proxies)?);
    }
    Ok(MediaAnswer::MediaList(items))
}

fn media_get(
    p: &Project,
    sheet_id: &SheetId,
    media: MediaId,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let m = pool_item(p, media)?;
    let item = media_item(p, m, calc, &calc.settings.proxy_dir)?;
    let pooled = p
        .pool_compounds()
        .filter(|k| p.compound_files(*k).contains(&media))
        .map(|k| MediaUser::Timeline(k.id));
    let users = p
        .clips_using(sheet_id, media)
        .map(|c| MediaUser::Clip(c.id));
    let timelines = p.timelines_using(media).map(|t| MediaUser::Timeline(t.id));
    Ok(MediaAnswer::MediaGet(Box::new(MediaGetAnswer {
        item,
        info: m.info.clone(),
        used_by: users.chain(pooled).chain(timelines).collect(),
    })))
}

fn media_details(p: &Project, media: MediaId, calc: &CalcCtx<'_>) -> Ask<MediaAnswer> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    Ok(MediaAnswer::MediaDetails(Box::new(MediaDetailsAnswer {
        media: m.id,
        path: m.path.clone(),
        size: m.size,
        details: calc.media_details(m)??,
    })))
}

fn media_remove(p: &mut Project, media: &OneOrMany<MediaId>) -> Result<MediaAnswer> {
    let media = media.to_vec();
    for &m in &media {
        p.pooled(m)
            .ok_or_else(|| Error::not_found(format!("no media {m}")))?;
    }
    remove_media(p, &media);
    Ok(MediaAnswer::MediaRemove)
}

#[allow(clippy::too_many_arguments)]
fn media_relink(
    p: &mut Project,
    sheet_id: &SheetId,
    calc: &mut CalcCtx<'_>,
    media: Option<&OneOrMany<MediaId>>,
    path: Option<&Path>,
    search: &[std::path::PathBuf],
    dry_run: bool,
) -> Ask<MediaAnswer> {
    relink(p, sheet_id, calc, media, path, search, dry_run).map(MediaAnswer::MediaRelink)
}

fn media_rename(p: &mut Project, media: MediaId, name: &str) -> Result<MediaAnswer> {
    let m = p
        .media
        .get_mut(media)
        .filter(|m| !m.removed)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    m.name = name.to_string();
    Ok(MediaAnswer::MediaRename)
}

fn media_subclip(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MediaSubclip,
    now_ms: u64,
) -> Result<MediaAnswer> {
    let MediaSubclip {
        media,
        range,
        name,
        bin,
        full_extents,
    } = params;
    if range.is_some() && *full_extents {
        return Err(Error::usage("give range or full_extents, not both"));
    }
    let m = pool_item(p, *media)?;
    let c = media_context(p, m, None);
    let span = match (range, *full_extents) {
        (Some(r), _) => c.range(r)?,
        (None, true) => (0, c.end),
        (None, false) => (
            m.marks.mark_in.unwrap_or(0),
            m.marks.mark_out.unwrap_or(c.end),
        ),
    };
    let id = ops::create_subclip(p, *media, span, name, bin.as_deref(), now_ms)?;
    if *full_extents {
        ops::use_full_extents(p, sheet_id, id)?;
    }
    Ok(MediaAnswer::MediaSubclip(MediaIdAnswer { media: id }))
}

fn media_subclip_set(
    p: &mut Project,
    sheet_id: &SheetId,
    media: MediaId,
    range: Option<&RangeSpec>,
    full_extents: bool,
) -> Result<MediaAnswer> {
    match (range, full_extents) {
        (Some(_), true) => {
            return Err(Error::usage("give range or full_extents, not both"));
        }
        (None, false) => return Err(Error::usage("give range or full_extents")),
        (None, true) => ops::use_full_extents(p, sheet_id, media)?,
        (Some(r), false) => {
            let m = pool_item(p, media)?;
            let whole = TimeContext {
                end: p.whole_clip_frames(m),
                mark_in: None,
                mark_out: None,
                ..media_context(p, m, None)
            };
            let span = whole.range(r)?;
            ops::set_subclip_limits(p, sheet_id, media, span)?;
        }
    }
    forget_tape_marks(p, media);
    Ok(MediaAnswer::MediaSubclipSet)
}

fn media_transcribe_edit(
    p: &mut Project,
    media: &OneOrMany<MediaId>,
    stream: u32,
    speech: &SpeechParams,
    again: bool,
    calc: &mut CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let mut sp = p.speakers.clone();
    let ask = MediaTranscribeParams {
        media,
        stream,
        again,
        asked: speech.to_asked(),
    };
    let out = run_media_transcribe(p, Some(&mut sp), calc, &ask)?;
    p.speakers = sp;
    Ok(MediaAnswer::MediaTranscribe(out))
}

fn media_transcribe_query(
    p: &Project,
    media: &OneOrMany<MediaId>,
    stream: u32,
    speech: &SpeechParams,
    again: bool,
    calc: &mut CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let ask = MediaTranscribeParams {
        media,
        stream,
        again,
        asked: speech.to_asked(),
    };
    run_media_transcribe(p, None, calc, &ask).map(MediaAnswer::MediaTranscribe)
}

fn voices_save(
    p: &Project,
    params: &VoicesSave,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<MediaAnswer> {
    let VoicesSave {
        person,
        media,
        stream,
        speaker,
        start,
        end,
        voice,
        name,
        color,
        download,
    } = params;
    let color_checked = match color.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(String::new()),
        Some(c) => Some(lookup::subtitles::checked_color(Some(c), "voice's")?.unwrap_or_default()),
    };
    let (sample, fallback_name, fallback_color) = match (person, media) {
        (Some(who), None) => {
            let key = p.speakers.key_for(who);
            if key.is_empty() {
                return Err(Error::usage("person: name a person from speakers.list").into());
            }
            let mut sigs: Vec<(f64, Vec<f32>)> = Vec::new();
            let mut sources: Vec<String> = Vec::new();
            for m in &p.media {
                for a in &m.info.audio {
                    let kept = calc.transcripts(m, a.index)??;
                    let Some(chosen) = transcripts::read_from(&kept, m, a.index) else {
                        continue;
                    };
                    let speech = &chosen.speech;
                    let Some(run) = &speech.speakers else {
                        continue;
                    };
                    let mut matching = Vec::new();
                    for n in 1..=transcript::speaker_count(&speech.said) {
                        let v = vidcut_project::speakers::voice(m.id, a.index, n);
                        let resolved = p
                            .speakers
                            .links
                            .get(&v)
                            .cloned()
                            .unwrap_or_else(|| vidcut_project::speakers::heard_person(run, n));
                        if resolved == key {
                            matching.push(n);
                        }
                    }
                    if matching.is_empty() {
                        continue;
                    }
                    let extracted = signatures_of_speech(p, calc, m, a.index, speech, *download)?;
                    for n in matching {
                        if let Some(sig) = extracted.get(&n) {
                            sigs.push((sig.secs, sig.vector.clone()));
                            if !sources.contains(&m.name) {
                                sources.push(m.name.clone());
                            }
                        }
                    }
                }
            }
            let items: Vec<(f64, &[f32])> = sigs.iter().map(|(s, v)| (*s, v.as_slice())).collect();
            let Some(vector) = vidcut_project::voices::centroid(&items) else {
                return Err(Error::invalid(format!(
                    "no clean speech found for {} to make a voice signature",
                    p.speakers.name(&key)
                ))
                .into());
            };
            let secs: f64 = sigs.iter().map(|(s, _)| *s).sum();
            (
                vidcut_project::voices::VoiceSample {
                    secs,
                    vector,
                    source: (!sources.is_empty()).then(|| sources.join(", ")),
                },
                p.speakers.names.get(&key).cloned(),
                p.speakers.colors.get(&key).cloned(),
            )
        }
        (None, Some(id)) => {
            let m = pool_item(p, *id)?;
            if *stream as usize >= m.info.audio.len() {
                return Err(Error::invalid(format!(
                    "{id} has {} sound stream(s), counted from 0",
                    m.info.audio.len()
                ))
                .into());
            }
            let sample = match (speaker, start, end) {
                (Some(n), None, None) => {
                    let kept = calc.transcripts(m, *stream)??;
                    let chosen = transcripts::read_from(&kept, m, *stream).ok_or_else(|| {
                        Error::invalid(format!("{id} has no transcript: transcribe it first"))
                    })?;
                    let extracted =
                        signatures_of_speech(p, calc, m, *stream, &chosen.speech, *download)?;
                    let sig = extracted.get(n).ok_or_else(|| {
                        Error::invalid(format!("no clean speech found for speaker {n} in {id}"))
                    })?;
                    vidcut_project::voices::VoiceSample {
                        secs: sig.secs,
                        vector: sig.vector.clone(),
                        source: Some(m.name.clone()),
                    }
                }
                (None, Some(a), Some(b)) => {
                    let plan = media_sound_plan(p, m, *stream, 1)?;
                    let sig =
                        calc.voice_span_signature(p, (m, *stream), &plan, (*a, *b), *download)??;
                    vidcut_project::voices::VoiceSample {
                        secs: sig.secs,
                        vector: sig.vector,
                        source: Some(m.name.clone()),
                    }
                }
                _ => {
                    return Err(Error::usage(
                        "with media, give either speaker or both start and end",
                    )
                    .into());
                }
            };
            (sample, None, None)
        }
        _ => {
            return Err(Error::usage("give either person (from speakers.list) or media").into());
        }
    };
    let chosen_name = name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(fallback_name);
    let chosen_color = color_checked.or(fallback_color);
    let (saved, created, path) = calc.save_known_voice(
        voice.as_deref(),
        chosen_name.as_deref(),
        chosen_color,
        sample,
        vidcut_project::voices::MODEL,
        dry_run,
    )??;
    Ok(MediaAnswer::VoicesSave(VoicesSaveAnswer {
        voice: KnownVoiceInfo::of(&saved),
        created,
        path,
    }))
}

fn media_leave_out(
    p: &mut Project,
    media: MediaId,
    words: &[SpokenWord],
    back: bool,
) -> Result<MediaAnswer> {
    if words.is_empty() {
        return Err(Error::usage("name the words to leave out"));
    }
    let m = pool_item(p, media)?;
    let c = media_context(p, m, None);
    let mut spans = Vec::with_capacity(words.len());
    for w in words {
        spans.push((c.resolve(&w.start)?, c.resolve(&w.end)?));
    }
    let left_out = ops::leave_out(p, media, &spans, back)?;
    Ok(MediaAnswer::MediaLeaveOut(MediaLeaveOutAnswer { left_out }))
}

fn media_transcripts_list(
    p: &Project,
    media: MediaId,
    stream: Option<u32>,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let m = pool_item(p, media)?;
    let streams: Vec<u32> = match stream {
        Some(s) => vec![s],
        None => (0..m.info.audio.len() as u32).collect(),
    };
    let mut list = Vec::new();
    for s in streams {
        let kept = calc.transcripts(m, s)??;
        let main = transcripts::main(&kept, transcripts::choice(m, s))
            .map(|k| k.key.clone())
            .unwrap_or_default();
        list.extend(kept_info(s, &kept, &main));
    }
    Ok(MediaAnswer::MediaTranscriptsList(
        MediaTranscriptsListAnswer {
            media,
            transcripts: list,
        },
    ))
}

fn media_transcripts_main(
    p: &mut Project,
    media: MediaId,
    stream: u32,
    transcript: Option<&str>,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let kept = calc.transcripts(pool_item(p, media)?, stream)??;
    if let Some(key) = transcript {
        known_transcript(&kept, media, key)?;
    }
    let m = pool_item_mut(p, media)?;
    transcripts::choice_mut(m, stream).main = transcript.map(str::to_string);
    transcripts::forget_empty(m);
    let main = transcripts::main(&kept, transcripts::choice(m, stream)).map(|k| k.key.clone());
    Ok(MediaAnswer::MediaTranscriptsMain(
        MediaTranscriptsMainAnswer {
            media,
            stream,
            transcript: main,
        },
    ))
}

fn media_transcripts_remove(
    p: &Project,
    media: MediaId,
    stream: u32,
    keys: &[String],
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<MediaAnswer> {
    let m = pool_item(p, media)?;
    let kept = calc.transcripts(m, stream)??;
    for key in keys {
        known_transcript(&kept, media, key)?;
    }
    if !dry_run {
        for key in keys {
            calc.remove_transcript(m, stream, key);
        }
    }
    Ok(MediaAnswer::MediaTranscriptsRemove(
        MediaTranscriptsRemoveAnswer {
            media,
            stream,
            removed: keys.to_vec(),
        },
    ))
}

fn media_words_set(
    p: &mut Project,
    params: &MediaWordsSet,
    calc: &CalcCtx<'_>,
) -> Ask<MediaAnswer> {
    let MediaWordsSet {
        media,
        stream,
        start,
        end,
        from,
        text,
        back,
    } = params;
    if !(start.is_finite() && end.is_finite() && end > start) {
        return Err(Error::usage("end must be after start, in seconds of the sound").into());
    }
    let (start, end) = (*start, *end);
    let m = pool_item(p, *media)?;
    let kept = calc.transcripts(m, *stream)??;
    let chosen = transcripts::chosen(&kept, transcripts::choice(m, *stream))
        .ok_or_else(|| Error::invalid(format!("{media} has no transcript")))?;
    let new = match (from, text, *back) {
        (None, None, true) => None,
        (Some(key), None, false) if *key == chosen.key => None,
        (Some(key), None, false) => {
            let k = known_transcript(&kept, *media, key)?;
            let theirs = transcript::spoken(&k.speech).map_err(Error::invalid)?;
            let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
            Some(WordsChange {
                start,
                end,
                words: transcripts::taken(&words, &theirs, start, end),
                from: Some(key.clone()),
            })
        }
        (None, Some(typed), false) => {
            if typed.trim().is_empty() {
                return Err(
                    Error::usage("text is empty: to leave words out, use media.leave_out").into(),
                );
            }
            let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
            let replaced: Vec<transcript::Word> = words
                .into_iter()
                .filter(|w| {
                    let middle = (w.start + w.end) / 2.0;
                    start <= middle && middle < end
                })
                .collect();
            Some(WordsChange {
                start,
                end,
                words: transcripts::typed(typed, &replaced, start, end),
                from: None,
            })
        }
        _ => return Err(Error::usage("give one of from, text or back").into()),
    };
    let m = pool_item_mut(p, *media)?;
    let choice = transcripts::choice_mut(m, *stream);
    transcripts::put(choice, start, end, new);
    let changes = choice.changes.len();
    transcripts::forget_empty(m);
    Ok(MediaAnswer::MediaWordsSet(MediaWordsSetAnswer {
        media: *media,
        stream: *stream,
        changes,
    }))
}

fn media_set(
    p: &mut Project,
    params: &MediaSet,
    calc: &CalcCtx<'_>,
    dry_run: bool,
) -> Ask<MediaAnswer> {
    let MediaSet {
        media,
        color,
        camera,
        reel,
        created,
        scene,
        shot,
        take,
        comment,
        color_space,
        input_lut,
        alpha_mode,
        upscale,
        sharpness,
        upscaler,
        download,
    } = params;
    let set = lookup::UpscaleSet {
        on: *upscale,
        sharpness: *sharpness,
        upscaler: *upscaler,
    };
    for id in media.to_vec() {
        pool_item(p, id)?;
    }
    let notes = [camera, reel, created, scene, shot, take, comment];
    if color.is_none()
        && notes.iter().all(|note| note.is_none())
        && color_space.is_none()
        && input_lut.is_none()
        && alpha_mode.is_none()
        && set.is_empty()
    {
        return Err(Error::usage(
            "give color, camera, reel, created, scene, shot, take, comment, \
             color_space, input_lut, alpha_mode, or an Upscale field: upscale, sharpness \
             or upscaler",
        )
        .into());
    }
    if let Some(path) = input_lut {
        let lut = checked_lut(calc, path)?;
        ops::set_media_input_lut(p, &media.to_vec(), lut)?;
    }
    if let Some(color) = color {
        let color = (!color.is_empty()).then(|| color.clone());
        ops::set_media_color(p, &media.to_vec(), color)?;
    }
    if let Some(date) = created.as_deref().filter(|date| !date.is_empty())
        && !ops::is_date(date)
    {
        return Err(Error::invalid(format!("{date} is not a date; give YYYY-MM-DD")).into());
    }
    let fields: [fn(&mut Media) -> &mut Option<String>; 7] = [
        |m| &mut m.camera,
        |m| &mut m.reel,
        |m| &mut m.created,
        |m| &mut m.scene,
        |m| &mut m.shot,
        |m| &mut m.take,
        |m| &mut m.comment,
    ];
    for (note, field) in notes.into_iter().zip(fields) {
        if let Some(note) = note {
            let note = (!note.is_empty()).then(|| note.clone());
            for id in media.to_vec() {
                field(pool_item_mut(p, id)?).clone_from(&note);
            }
        }
    }
    if let Some(space) = color_space {
        ops::set_media_color_space(p, &media.to_vec(), *space)?;
    }
    if let Some(mode) = alpha_mode {
        ops::set_media_alpha_mode(p, &media.to_vec(), *mode)?;
    }
    if *download && !dry_run {
        for upscaler in lookup::ai_upscalers(p, &media.to_vec(), &set) {
            calc.ai_upscaler(upscaler, true)??;
        }
    }
    if !set.is_empty() {
        ops::set_media_upscale(p, &media.to_vec(), set)?;
    }
    Ok(MediaAnswer::MediaSet)
}

fn media_marks_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MediaMarksSet,
) -> Result<MediaAnswer> {
    let MediaMarksSet {
        media,
        compound,
        timeline,
        part,
        mark_in,
        out,
        duration,
    } = params;
    let target = mark_target(p, *media, compound.as_ref(), timeline.as_ref())?;
    let (c, held) = match target {
        MarkTarget::Compound(id) => {
            let k = p.pooled_compound(id).expect("found above");
            (
                compound_context(p, sheet_id, k, None),
                k.contents().marks.clone(),
            )
        }
        MarkTarget::Timeline(id) => {
            let c = timeline_context(p, id, None).expect("found above");
            let held = p
                .timeline_contents()
                .find(|(t, _)| t.id == id)
                .expect("found above")
                .1
                .marks
                .clone();
            (c, held)
        }
        MarkTarget::Media(id) => {
            let m = pool_item(p, id)?;
            (media_context(p, m, None), m.marks.clone())
        }
    };
    let mut i = mark_in.as_ref().map(|t| c.resolve(t)).transpose()?;
    let mut o = out.as_ref().map(|t| c.resolve(t)).transpose()?;
    if let Some(d) = duration {
        (i, o) = mark_duration(d, &c, i.or(held.mark_in), o, &held)?;
    }
    if i.is_none() && o.is_none() {
        return Err(Error::usage(
            "media.marks.set needs `in`, `out` or `duration`",
        ));
    }
    let marks = match target {
        MarkTarget::Compound(id) => {
            ops::compound::set_marks(p, sheet_id, id, *part, i.map(Some), o.map(Some))?
        }
        MarkTarget::Timeline(id) => {
            ops::timelines::set_marks(p, id, *part, i.map(Some), o.map(Some))?
        }
        MarkTarget::Media(id) => {
            ops::set_media_marks(p, id, *part, i.map(Some), o.map(Some))?;
            p.media(id).expect("exists").marks.clone()
        }
    };
    Ok(MediaAnswer::MediaMarksSet(MediaMarksAnswer::from(&marks)))
}

fn media_flags_add(
    p: &mut Project,
    sheet_id: &SheetId,
    media: Option<&OneOrMany<MediaId>>,
    clips: Option<&OneOrMany<ClipRef>>,
    color: &str,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let ids = flag_targets(p, sheet_id, media, clips, playhead)?;
    ops::add_flag(p, &ids, color)?;
    Ok(MediaAnswer::MediaFlagsAdd(MediaIdsAnswer { media: ids }))
}

fn media_flags_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    media: Option<&OneOrMany<MediaId>>,
    clips: Option<&OneOrMany<ClipRef>>,
    color: Option<&str>,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let ids = flag_targets(p, sheet_id, media, clips, playhead)?;
    ops::clear_flags(p, &ids, color)?;
    Ok(MediaAnswer::MediaFlagsClear(MediaIdsAnswer { media: ids }))
}

fn media_marks_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    media: Option<MediaId>,
    compound: Option<&TimelineRef>,
    timeline: Option<&TimelineRef>,
    part: Option<vidcut_project::model::MarkPart>,
) -> Result<MediaAnswer> {
    match mark_target(p, media, compound, timeline)? {
        MarkTarget::Compound(id) => {
            ops::compound::set_marks(p, sheet_id, id, part, Some(None), Some(None))?;
        }
        MarkTarget::Timeline(id) => {
            ops::timelines::set_marks(p, id, part, Some(None), Some(None))?;
        }
        MarkTarget::Media(id) => ops::set_media_marks(p, id, part, Some(None), Some(None))?,
    }
    Ok(MediaAnswer::MediaMarksClear)
}

fn media_move(p: &mut Project, media: &OneOrMany<PoolItemId>, bin: &str) -> Result<MediaAnswer> {
    ops::move_media(p, &media.to_vec(), bin)?;
    Ok(MediaAnswer::MediaMove)
}

fn bins_list(p: &Project) -> MediaAnswer {
    MediaAnswer::BinsList(p.bins.clone())
}

fn bins_add(p: &mut Project, path: &str) -> Result<MediaAnswer> {
    ops::add_bin(p, path)?;
    Ok(MediaAnswer::BinsAdd)
}

fn bins_remove(p: &mut Project, path: &str) -> Result<MediaAnswer> {
    if path.is_empty() || !ops::has_bin(p, path) {
        return Err(Error::not_found(format!("no bin {path:?}")));
    }
    let inside = p.pool_media().filter(|m| ops::within(&m.bin, path));
    let media: Vec<MediaId> = inside.map(|m| m.id).collect();
    remove_media(p, &media);
    ops::remove_bin(p, path)?;
    Ok(MediaAnswer::BinsRemove)
}

fn bins_rename(p: &mut Project, path: &str, to: &str) -> Result<MediaAnswer> {
    ops::rename_bin(p, path, to)?;
    Ok(MediaAnswer::BinsRename)
}

fn analyze_silence(
    p: &Project,
    sheet_id: &SheetId,
    params: &AnalyzeSilence,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let AnalyzeSilence {
        media,
        clips,
        detect,
        threshold_db,
        speech_threshold,
        min_speech,
        min,
        download,
    } = params;
    let least = match (min, *detect) {
        (Some(t), _) => length(p, sheet_id, t)?.max(1),
        (None, Detect::Level) => analysis::SILENCE_MIN,
        (None, Detect::Speech) => {
            length(p, sheet_id, &TimeSpec::Seconds(analysis::SPEECH_MIN))?.max(1)
        }
    };
    let settings = SilenceSettings {
        threshold_db: *threshold_db,
        pre_head: 0,
        post_tail: 0,
        min: least,
    };
    let speech = speech_settings(p, sheet_id, *detect, *speech_threshold, min_speech)?;
    let mut names = TrackNames::default();
    let mut out = Vec::new();
    for target in targets(p, sheet_id, *media, clips, playhead, Needs::Sound)? {
        let ranges = silent_parts(
            p,
            sheet_id,
            calc,
            &target,
            &settings,
            speech.as_ref(),
            *download,
        )?;
        let (media, clip, track) = target.placed_track(p, sheet_id, &mut names);
        out.push(AnalyzeRangesEntry {
            media,
            clip,
            track,
            ranges: target.analyzed_ranges(p, &ranges),
        });
    }
    Ok((MediaAnswer::AnalyzeSilence(out), names))
}

fn analyze_scenes(
    p: &Project,
    sheet_id: &SheetId,
    params: &AnalyzeScenes,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let AnalyzeScenes {
        media,
        clips,
        threshold,
    } = params;
    let mut names = TrackNames::default();
    let mut out = Vec::new();
    for target in targets(p, sheet_id, *media, clips, playhead, Needs::Picture)? {
        let cuts = scene_cuts(p, calc, &target, *threshold)?
            .into_iter()
            .map(|(f, score)| AnalyzedSceneCut {
                frame: f,
                tc: target.tc(p, f),
                score,
            })
            .collect();
        let (media, clip, track) = target.placed_track(p, sheet_id, &mut names);
        out.push(AnalyzeScenesEntry {
            media,
            clip,
            track,
            cuts,
        });
    }
    Ok((MediaAnswer::AnalyzeScenes(out), names))
}

fn analyze_black(
    p: &Project,
    sheet_id: &SheetId,
    params: &AnalyzeBlack,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let AnalyzeBlack {
        media,
        clips,
        share,
        min,
    } = params;
    let min = length(p, sheet_id, min)?.max(1);
    let mut names = TrackNames::default();
    let mut out = Vec::new();
    for target in targets(p, sheet_id, *media, clips, playhead, Needs::Picture)? {
        let m = target.media(p)?;
        let stats = calc.picture_stats(m)??;
        let ranges = analysis::joined(&target.spans(p)?, |span| {
            analysis::black_parts(span, &stats, *share, min)
        });
        let (media, clip, track) = target.placed_track(p, sheet_id, &mut names);
        out.push(AnalyzeRangesEntry {
            media,
            clip,
            track,
            ranges: target.analyzed_ranges(p, &ranges),
        });
    }
    Ok((MediaAnswer::AnalyzeBlack(out), names))
}

fn loudness_history(points: &[LoudnessPoint]) -> LoudnessHistory {
    let curve = |of: fn(&LoudnessPoint) -> Option<f64>| {
        let hundredths = |lufs: f64| (lufs * 100.0).round() / 100.0;
        points.iter().map(|p| of(p).map(hundredths)).collect()
    };
    LoudnessHistory {
        per_second: loudness::STEPS_PER_SECOND,
        integrated: curve(|p| p.integrated),
        momentary: curve(|p| p.momentary),
        short: curve(|p| p.short),
    }
}

fn analyze_loudness(
    p: &Project,
    sheet_id: &SheetId,
    range: Option<&RangeSpec>,
    history: bool,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let (a, b) = measured_range(p, sheet_id, playhead, range)?;
    let points = (b - a) as f64 / p.fps().as_f64() * f64::from(loudness::STEPS_PER_SECOND);
    if history && points > loudness::HISTORY_POINTS as f64 {
        return Err(Error::invalid(
            "a loudness history holds 4 hours at most; give a shorter `range`",
        )
        .into());
    }
    let plan = vidcut_project::measure::PlanSpec::Flatten {
        sheet: *sheet_id,
        from: a,
        to: b,
        hear_ducking: true,
    };
    let target = p.settings.target_loudness;
    let tracks = p.tracks(sheet_id);
    let mut names = TrackNames::default();
    let mut buses = Vec::new();
    for measured in calc.loudness(p, &plan, history)?? {
        let BusLoudness {
            bus,
            loudness: l,
            history,
        } = measured;
        let Some(bus) = bus else { continue };
        let (name, format) = match bus {
            BusOrTrack::Bus(id) => p.bus(id).map(|b| (b.name, b.format)),
            BusOrTrack::Track(id) => tracks.by_id(id).map(|t| {
                names.tracks.insert(id, t.place());
                (t.name.clone().unwrap_or_else(|| t.place()), t.format)
            }),
        }
        .ok_or_else(|| Error::not_found(format!("no bus {bus}")))?;
        let integrated = finite(l.integrated);
        buses.push(BusLoudnessEntry {
            bus,
            name,
            format,
            integrated,
            from_target: integrated.map(|i| i - target),
            range: l.range,
            momentary_max: finite(l.momentary_max),
            short_max: finite(l.short_max),
            true_peak: finite(l.true_peak),
            sample_peak: finite(l.sample_peak),
            history: history.as_deref().map(loudness_history),
        });
    }
    let answer = AnalyzeLoudnessAnswer {
        timeline: sheet_id.timeline(),
        target,
        buses,
        from: a,
        to: b,
        from_tc: p.timecode(a),
        to_tc: p.timecode(b),
    };
    Ok((MediaAnswer::AnalyzeLoudness(answer), names))
}

fn analyze_ducking(
    p: &Project,
    sheet_id: &SheetId,
    track: &TrackRef,
    range: Option<&RangeSpec>,
    duck: Option<&vidcut_project::sound_sets::DuckSet>,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let (a, b) = measured_range(p, sheet_id, playhead, range)?;
    let id = resolve_track(p, sheet_id, track)?;
    let tracks = p.tracks(sheet_id);
    let mut names = TrackNames::default();
    if let Some(place) = tracks.place_of(id) {
        names.tracks.insert(id, place);
    }
    let d = patch_duck(p, sheet_id, id, &duck.cloned().unwrap_or_default())?;
    for &src in &d.sources {
        if let Some(place) = tracks.place_of(src) {
            names.tracks.insert(src, place);
        }
    }
    let g = calc.ducking_graph(p, sheet_id, id, &d, (a, b))??;
    Ok((
        MediaAnswer::AnalyzeDucking(AnalyzeDuckingAnswer {
            track: id,
            from: a,
            to: b,
            from_tc: p.timecode(a),
            to_tc: p.timecode(b),
            per_second: vidcut_project::duck::GRAPH_POINTS_PER_SECOND,
            duck: DuckShownAnswer {
                on: d.on,
                sources: d.sources.clone(),
                amount_db: d.amount(),
                lookahead_ms: d.lookahead(),
                rise_ms: d.rise(),
                hold_ms: d.hold(),
                recovery_ms: d.recovery(),
                detect: d.detect(),
                threshold_db: d.threshold(),
            },
            source_db: g.source_db,
            duck_db: g.duck_db,
        }),
        names,
    ))
}

fn analyze_words(
    p: &Project,
    sheet_id: &SheetId,
    params: &AnalyzeWords,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(MediaAnswer, TrackNames)> {
    let AnalyzeWords {
        media,
        stream,
        clips,
        range,
        tracks,
        speech,
    } = params;
    let mut names = TrackNames::default();
    if media.is_some() || clips.is_some() {
        if range.is_some() || tracks.is_some() {
            return Err(Error::usage(
                "`media` and `clips` read transcripts, `range` and `tracks` hear the \
                 timeline: give one or the other",
            )
            .into());
        }
        let mut out = Vec::new();
        for target in targets(p, sheet_id, *media, clips, playhead, Needs::Words)? {
            let m = target.media(p)?;
            let stream = match &target {
                Target::Media(m) => match stream {
                    Some(s) => *s,
                    None => {
                        let mut found = 0;
                        for s in 0..m.info.audio.len() as u32 {
                            if calc.transcripts(m, s)?.is_ok_and(|k| !k.is_empty()) {
                                found = s;
                                break;
                            }
                        }
                        found
                    }
                },
                Target::Clip(c) => c
                    .audio
                    .as_ref()
                    .map(|a| a.stream)
                    .ok_or_else(|| Error::invalid(format!("{} has no sound", c.id)))?,
            };
            let kept = calc.transcripts(m, stream)??;
            let chosen =
                transcripts::chosen(&kept, transcripts::choice(m, stream)).ok_or_else(|| {
                    Error::invalid(format!(
                        "{} has no transcript: transcribe it first (media.transcribe)",
                        m.id
                    ))
                })?;
            let speech_out = &chosen.speech;
            let timed = transcript::spoken(speech_out).map_err(Error::invalid)?;
            let tongue = filler_language(&speech.language, speech_out);
            let (fillers, fillers_from) = filler_words(p, calc.settings, tongue.as_deref());
            let placed: Vec<_> = (target.spans(p)?.iter())
                .flat_map(|span| analysis::words_in(span, &timed, m.skipped()))
                .collect();
            let words = placed
                .iter()
                .map(|&(i, a, b)| {
                    let w = &timed[i];
                    let mut out = analyzed_word(w, a, b, &fillers);
                    out.file_time = Some([w.start, w.end]);
                    let run = speech_out.speakers.as_deref();
                    if let Some(person) = p.speakers.word(m.id, stream, run, w) {
                        out.speaker = w.speaker;
                        out.name = Some(p.speakers.name(&person));
                        out.person = Some(person);
                    }
                    out
                })
                .collect();
            let (_, clip, track) = target.placed_track(p, sheet_id, &mut names);
            out.push(AnalyzeWordsTarget {
                media: m.id,
                clip,
                track,
                stream,
                words,
                model: speech_out.model.clone(),
                language: speech_out.language.clone(),
                filler_language: tongue,
                filler_words: fillers,
                fillers_from: fillers_from.to_string(),
                transcript: chosen.key.clone(),
                transcripts: kept_info(stream, &kept, &chosen.key),
                differences: word_differences(&timed, &kept, &placed),
            });
        }
        return Ok((
            MediaAnswer::AnalyzeWords(AnalyzeWordsAnswer::Targets(out)),
            names,
        ));
    }
    let (a, b) = transcribed_range(p, sheet_id, range.as_ref(), playhead)?;
    let heard = heard_tracks(p, sheet_id, tracks.as_deref())?;
    let asked = speech.to_asked();
    upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
    let speech = calc.transcribe(p, &sound_plan(p, sheet_id, a, b, &heard)?, &asked)?;
    let timed = transcript::spoken(&speech).map_err(Error::invalid)?;
    let tongue = filler_language(&None, &speech);
    let (fillers, fillers_from) = filler_words(p, calc.settings, tongue.as_deref());
    let words: Vec<_> = timed
        .iter()
        .flat_map(|w| {
            transcript::word_frames(std::slice::from_ref(w), p.fps(), a, b)
                .into_iter()
                .map(|(_, start, end)| {
                    let mut out = analyzed_word(w, start, end, &fillers);
                    if let (Some(n), Some(run)) = (w.speaker, &speech.speakers) {
                        let person = vidcut_project::speakers::heard_person(run, n);
                        out.speaker = Some(n);
                        out.name = Some(p.speakers.name(&person));
                        out.person = Some(person);
                    }
                    out
                })
        })
        .collect();
    let mut warnings = speech.warnings.clone();
    if words.is_empty() {
        warnings.push("no speech found".into());
    }
    let sounding = sounding_ids(p, sheet_id, &heard);
    for &id in &sounding {
        if let Some(t) = p.tracks(sheet_id).by_id(id) {
            names.tracks.insert(id, t.place());
        }
    }
    Ok((
        MediaAnswer::AnalyzeWords(AnalyzeWordsAnswer::Mix(Box::new(AnalyzeWordsMix {
            words,
            from: a,
            to: b,
            heard: sounding,
            model: speech.model.clone(),
            device: speech.device.clone(),
            language: speech.language.clone(),
            filler_language: tongue,
            filler_words: fillers,
            fillers_from: fillers_from.to_string(),
            timing: speech.timing,
            pieces: speech.pieces,
            longest_piece: speech.longest_piece,
            warnings,
            notes: speech.notes.clone(),
        }))),
        names,
    ))
}

fn media_compound(
    p: &mut Project,
    sheet_id: &SheetId,
    range: Option<&RangeSpec>,
    name: Option<&str>,
    bin: Option<&str>,
    start_tc: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let span = marked_span(p, sheet_id, playhead, range)?;
    let bin = bin.unwrap_or("");
    let start_tc = match start_tc {
        Some(tc) => p.flat_settings().start_frames(tc)?,
        None => 0,
    };
    let (id, warnings) = ops::compound::pool_range(p, sheet_id, span, name, bin, start_tc)?;
    Ok(MediaAnswer::MediaCompound(MediaCompoundAnswer {
        compound: id,
        warnings,
    }))
}

fn media_compound_remove(
    p: &mut Project,
    compound: vidcut_project::model::TimelineId,
) -> Result<MediaAnswer> {
    ops::compound::remove_pooled(p, compound)?;
    Ok(MediaAnswer::MediaCompoundRemove(
        MediaCompoundRemoveAnswer { removed: compound },
    ))
}

fn raw_get(
    p: &Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let id = raw_target(p, sheet_id, clip, playhead)?;
    raw_get_clip(p, sheet_id, id).map(|a| MediaAnswer::RawGet(Box::new(a)))
}

fn raw_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<ClipRef>>,
    raw: &vidcut_project::camera_raw::ClipRawChange,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let ids = raw_targets(p, sheet_id, clips, playhead)?;
    for id in &ids {
        raw_set_clip(p, sheet_id, *id, raw)?;
    }
    Ok(MediaAnswer::RawSet)
}

fn raw_reset(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<ClipRef>>,
    playhead: Option<i64>,
) -> Result<MediaAnswer> {
    let ids = raw_targets(p, sheet_id, clips, playhead)?;
    for id in &ids {
        raw_reset_clip(p, sheet_id, *id)?;
    }
    Ok(MediaAnswer::RawReset)
}

fn raw_sidecar_cmd(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    action: SidecarAction,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<MediaAnswer> {
    let id = raw_target(p, sheet_id, clip, playhead)?;
    raw_sidecar(p, sheet_id, id, action, calc, dry_run).map(MediaAnswer::RawSidecar)
}

fn pool_sort_name(sort: PoolSort) -> &'static str {
    match sort {
        PoolSort::Added => "added",
        PoolSort::Name => "name",
        PoolSort::Duration => "duration",
        PoolSort::Date => "date",
        PoolSort::Timecode => "timecode",
        PoolSort::Camera => "camera",
        PoolSort::DateTime => "date_time",
        PoolSort::Bin => "bin",
        PoolSort::SceneShot => "scene_shot",
        PoolSort::ClipColor => "clip_color",
        PoolSort::OnlineStatus => "online_status",
    }
}

fn pool_mode_name(mode: PoolMode) -> &'static str {
    match mode {
        PoolMode::Thumbnail => "thumbnail",
        PoolMode::Filmstrip => "filmstrip",
        PoolMode::List => "list",
        PoolMode::Metadata => "metadata",
    }
}

fn describe_pool_set(s: &PoolSet) -> String {
    let mut parts = Vec::new();
    if let Some(bin) = &s.bin {
        parts.push(format!("bin {bin}"));
    }
    if let Some(descending) = s.descending {
        parts.push(format!("descending {descending}"));
    }
    if let Some(search) = &s.search {
        parts.push(format!("search {search}"));
    }
    if let Some(sort) = s.sort {
        parts.push(format!("sort {}", pool_sort_name(sort)));
    }
    if let Some(view) = s.view {
        parts.push(format!("view {}", pool_mode_name(view)));
    }
    format!("Media: {}", parts.join(", "))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &MediaCommand) -> String {
    match cmd {
        MediaCommand::MediaAdd(MediaAdd { paths, .. }) => format!("Import {}", files(paths)),
        MediaCommand::MediaAddFolder { path, .. } => format!("Import folder {}", file_name(path)),
        MediaCommand::MediaRemove { media } => format!("Remove {}", d.media(&media.to_vec())),
        MediaCommand::MediaRelink {
            media,
            path: Some(path),
            ..
        } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!("Relink {} to {}", d.media(&ids), file_name(path))
        }
        MediaCommand::MediaRelink { media, search, .. } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!(
                "Relink {} from {}",
                d.media_or(&ids, "missing media"),
                files(search)
            )
        }
        MediaCommand::MediaRename { media, name } => {
            format!("Rename {} to {name}", d.media(&[*media]))
        }
        MediaCommand::MediaSubclip(MediaSubclip { media, name, .. }) => {
            format!("Create subclip {name} of {}", d.media(&[*media]))
        }
        MediaCommand::MediaSubclipSet { media, .. } => {
            format!("Change the limits of subclip {}", d.media(&[*media]))
        }
        MediaCommand::MediaSet(MediaSet {
            media,
            color,
            camera,
            reel,
            created,
            scene,
            shot,
            take,
            comment,
            color_space,
            input_lut,
            alpha_mode,
            upscale,
            sharpness,
            upscaler,
            ..
        }) => {
            let ids = media.to_vec();
            set::media_set(
                d,
                set::MediaSet {
                    media: &ids,
                    color: color.as_deref(),
                    camera: camera.as_deref(),
                    reel: reel.as_deref(),
                    created: created.as_deref(),
                    scene: scene.as_deref(),
                    shot: shot.as_deref(),
                    take: take.as_deref(),
                    comment: comment.as_deref(),
                    color_space: *color_space,
                    input_lut: input_lut.as_deref(),
                    alpha_mode: *alpha_mode,
                    upscale: *upscale,
                    sharpness: *sharpness,
                    upscaler: *upscaler,
                },
            )
        }
        MediaCommand::MediaMarksSet(MediaMarksSet {
            compound: Some(q),
            mark_in,
            out,
            duration,
            ..
        }) => {
            let marks = d.pooled_compound(q).map(|k| k.contents().marks);
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.source_compound(q)),
                marks,
                None,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksSet(MediaMarksSet {
            timeline: Some(q),
            mark_in,
            out,
            duration,
            ..
        }) => {
            let marks = d.project.and_then(|p| {
                let id = lookup::timelines::find(p, q).ok()?;
                p.timeline_contents()
                    .find(|(t, _)| t.id == id)
                    .map(|(_, s)| s.marks)
            });
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.source_timeline(q)),
                marks,
                None,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksSet(MediaMarksSet {
            media,
            mark_in,
            out,
            duration,
            ..
        }) => {
            let ids: Vec<MediaId> = media.iter().copied().collect();
            let m = media.and_then(|id| d.project?.media(id));
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.media(&ids)),
                m.map(|m| &m.marks),
                m,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksClear {
            compound: Some(q), ..
        } => format!("Clear the source marks of {}", d.source_compound(q)),
        MediaCommand::MediaMarksClear {
            timeline: Some(q), ..
        } => format!("Clear the source marks of {}", d.source_timeline(q)),
        MediaCommand::MediaMarksClear { media, .. } => {
            let ids: Vec<MediaId> = media.iter().copied().collect();
            format!("Clear the source marks of {}", d.media(&ids))
        }
        MediaCommand::MediaFlagsAdd {
            media,
            clips,
            color,
        } => {
            let m = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let c = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Flag {} {color}", d.flagged(sheet_id, &m, &c))
        }
        MediaCommand::MediaFlagsClear {
            media,
            clips,
            color,
        } => {
            let m = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let c = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            match color {
                Some(color) => format!("Clear the {color} flag of {}", d.flagged(sheet_id, &m, &c)),
                None => format!("Clear the flags of {}", d.flagged(sheet_id, &m, &c)),
            }
        }
        MediaCommand::MediaMove { media, bin } => {
            format!(
                "Move {} to bin {}",
                d.pool_items(&media.to_vec()),
                bin_name(Some(bin))
            )
        }
        MediaCommand::StoryboardRender(StoryboardRender { out, .. }) => {
            format!("Storyboard {}", file_name(out))
        }
        MediaCommand::RawSet { clips, .. } => {
            let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
            format!("Change Camera Raw of {}", d.clips(sheet_id, &ids))
        }
        MediaCommand::RawReset { clips } => {
            let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
            format!("Reset Camera Raw of {}", d.clips(sheet_id, &ids))
        }
        MediaCommand::RawSidecar { clip, action } => match action {
            SidecarAction::Save => {
                let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
                format!("Update Sidecar of {}", d.clips(sheet_id, &ids))
            }
            SidecarAction::Reload => {
                let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
                format!("Reload Sidecar of {}", d.clips(sheet_id, &ids))
            }
        },
        MediaCommand::ProxyGenerate { media, auto, .. } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            if *auto {
                format!(
                    "Make proxies by themselves: {}",
                    d.media_or(&ids, "the pool")
                )
            } else {
                format!("Make proxies: {}", d.media_or(&ids, "every video"))
            }
        }
        MediaCommand::ProxyRemove { media } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!("Remove proxies: {}", d.media_or(&ids, "all"))
        }
        MediaCommand::BinsAdd { path } => format!("New bin {path}"),
        MediaCommand::BinsRemove { path } => format!("Delete bin {path}"),
        MediaCommand::BinsRename { path, to } => format!("Rename bin {path} to {to}"),
        MediaCommand::MediaCompound { .. } => "Create Compound Clip of In to Out".to_string(),
        MediaCommand::MediaCompoundRemove { .. } => "Delete Compound Clip".to_string(),
        MediaCommand::AnalyzeWords(AnalyzeWords { range, .. }) => match range {
            Some(r) => format!("Words in {}", d.range(sheet_id, Some(r))),
            None => "Words in the speech".into(),
        },
        MediaCommand::MediaTranscribe { media, .. } => {
            format!("Transcribe {}", d.media(&media.to_vec()))
        }
        MediaCommand::MediaTranscriptsMain { media, .. } => {
            format!("Take the words of {} from a transcript", d.media(&[*media]))
        }
        MediaCommand::MediaWordsSet(MediaWordsSet {
            media, text, back, ..
        }) => {
            if text.is_some() {
                format!("Correct words of {}", d.media(&[*media]))
            } else if *back {
                format!("Bring back words of {}", d.media(&[*media]))
            } else {
                format!("Take words of {} from a transcript", d.media(&[*media]))
            }
        }
        MediaCommand::MediaLeaveOut {
            media, words, back, ..
        } => format!(
            "{} {} word(s) of {}",
            if *back { "Bring back" } else { "Leave out" },
            words.len(),
            d.media(&[*media])
        ),
        MediaCommand::PoolSet(s) => describe_pool_set(s),
        MediaCommand::MediaList {} => "media.list".into(),
        MediaCommand::MediaGet { .. } => "media.get".into(),
        MediaCommand::MediaDetails { .. } => "media.details".into(),
        MediaCommand::VoicesList {} => "voices.list".into(),
        MediaCommand::VoicesSave(_) => "voices.save".into(),
        MediaCommand::VoicesRename { .. } => "voices.rename".into(),
        MediaCommand::VoicesRemove { .. } => "voices.remove".into(),
        MediaCommand::MediaTranscriptsList { .. } => "media.transcripts.list".into(),
        MediaCommand::MediaTranscriptsRemove { .. } => "media.transcripts.remove".into(),
        MediaCommand::BinsList {} => "bins.list".into(),
        MediaCommand::AnalyzeSilence(_) => "analyze.silence".into(),
        MediaCommand::AnalyzeScenes(_) => "analyze.scenes".into(),
        MediaCommand::AnalyzeBlack(_) => "analyze.black".into(),
        MediaCommand::AnalyzeLoudness { .. } => "analyze.loudness".into(),
        MediaCommand::AnalyzeDucking { .. } => "analyze.ducking".into(),
        MediaCommand::RawGet { .. } => "raw.get".into(),
    }
}
