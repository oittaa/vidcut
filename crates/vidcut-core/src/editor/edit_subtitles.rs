use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, MediaCommand, ProjectCommand, Request, TimelineCommand};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;

use super::edit::{Pass, batch};
use super::import::*;
use super::resolve::*;
use super::speech::*;
use super::*;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Edit(EditCommand::EditRippleDeleteWords {
                words,
                quiet,
                clear_marks,
                lift,
            }) => {
                if words.is_empty() {
                    return Err(Error::usage("name the words to cut"));
                }
                let mut spans = Vec::with_capacity(words.len());
                for w in words {
                    let start = resolve(p, sheet_id, &w.start, playhead)?;
                    let end = resolve(p, sheet_id, &w.end, playhead)?;
                    spans.push((start, end));
                }
                let spans = match quiet {
                    true => quiet_edges(p, sheet_id, env, &spans)?,
                    false => spans,
                };
                let removed = ops::cut_ranges(p, sheet_id, &spans, *lift)?;
                if *clear_marks {
                    p.marks_mut(sheet_id).mark_in = None;
                    p.marks_mut(sheet_id).mark_out = None;
                }
                json!({
                    "removed": removed
                        .iter()
                        .map(|(s, e)| json!({"start": s, "end": e}))
                        .collect::<Vec<_>>(),
                    "frames": removed.iter().map(|(s, e)| e - s).sum::<i64>(),
                })
            }
            Request::Timeline(TimelineCommand::TimelineImport(
                vidcut_commands::TimelineImport {
                    path,
                    otio,
                    mode,
                    bin,
                    name,
                    search,
                    unpack,
                    flatten,
                },
            )) => import_timeline(
                p,
                sheet_id,
                &Import {
                    path: path.as_deref(),
                    doc: otio.as_ref(),
                    mode: *mode,
                    bin: bin.as_deref().unwrap_or_default(),
                    name: name.as_deref(),
                    search,
                    unpack: unpack.as_deref(),
                    write: !dry_run,
                    flatten: *flatten,
                    adopt_rate: true,
                },
                env,
            )?,
            Request::Edit(EditCommand::EditCompound(vidcut_commands::EditCompound {
                clips,
                name,
                bin,
                start_tc,
                alone,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let nested = ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
                    ops::compound::nest(
                        p,
                        sheet_id,
                        &ids,
                        name.as_deref(),
                        bin.as_deref().unwrap_or(""),
                        start_tc,
                    )
                })?;
                json!({ "clips": nested.clips, "warnings": nested.warnings })
            }
            Request::Edit(EditCommand::EditCompoundRange {
                range,
                name,
                bin,
                start_tc,
            }) => {
                let span = marked_span(p, sheet_id, playhead, range.as_ref())?;
                let bin = bin.as_deref().unwrap_or("");
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let nested =
                    ops::compound::nest_range(p, sheet_id, span, name.as_deref(), bin, start_tc)?;
                json!({ "clips": nested.clips, "warnings": nested.warnings })
            }
            Request::Media(MediaCommand::MediaCompound {
                range,
                name,
                bin,
                start_tc,
            }) => {
                let span = marked_span(p, sheet_id, playhead, range.as_ref())?;
                let bin = bin.as_deref().unwrap_or("");
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let (id, warnings) =
                    ops::compound::pool_range(p, sheet_id, span, name.as_deref(), bin, start_tc)?;
                json!({ "compound": id, "warnings": warnings })
            }
            Request::Media(MediaCommand::MediaCompoundRemove { compound }) => {
                ops::compound::remove_pooled(p, *compound)?;
                json!({ "removed": compound })
            }
            Request::Edit(EditCommand::EditDecompose { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let ids = ops::compound::leads(p, sheet_id, &ids);
                let (mut made, mut warnings, mut played) = (Vec::new(), Vec::new(), Vec::new());
                let mut joined = Joined::kept(p);
                for &id in &ids {
                    if let Some(k) = p.clip(sheet_id, id).and_then(|c| p.clip_played(c.clip)) {
                        played.extend(p.compound_files(k));
                    }
                    made.extend(decompose(
                        p,
                        sheet_id,
                        id,
                        env,
                        (Lookup::default(), false),
                        &mut joined,
                        &mut warnings,
                    )?);
                }
                let at = Lookup {
                    played: &played,
                    ..Lookup::default()
                };
                fill_contents(p, sheet_id, &made, env, at, &mut joined, &mut warnings);
                json!({ "clips": made, "warnings": warnings })
            }
            Request::Project(ProjectCommand::Apply { commands, .. }) => {
                batch(p, pg, commands, env, playhead, Pass::edit(dry_run), None)?
            }
            Request::Media(MediaCommand::MediaTranscribe {
                media,
                stream,
                speech,
                again,
            }) => {
                let mut sp = p.speakers.clone();
                let ask = MediaTranscribeParams {
                    media,
                    stream: *stream,
                    again: *again,
                    asked: speech.to_asked(),
                };
                let out = run_media_transcribe(p, Some(&mut sp), env, &ask)?;
                p.speakers = sp;
                out
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
