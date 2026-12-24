use std::path::PathBuf;
use std::time::Duration;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    EditAnswer, EditOverwrite, SoundAnswer, TrackNames, TrackRef, VoiceoverAnswer, VoiceoverRecord,
};
use vidcut_project::model::{Project, SheetId, TrackFormat, TrackId, TrackKind};
use vidcut_project::time::TimeSpec;

use super::media::{PoolFiles, add_media};
use super::resolve::{ctx, need, resolve};
use super::{Ask, CalcCtx};
use crate::ops;

const TRACK: &str = "VO";
const FILE: &str = "Voiceover";

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceoverTake {
    pub step: usize,
    pub sheet: SheetId,
    pub at: i64,
    pub device: Option<String>,
    pub stereo: bool,
    pub countdown: Duration,
    pub mute_timeline: bool,
    pub secs: Option<f64>,
    pub name: String,
    pub folder: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedVoiceover {
    pub sheet: SheetId,
    pub path: PathBuf,
    pub warnings: Vec<String>,
}

impl RecordedVoiceover {
    pub fn kept(&self, e: Error) -> Error {
        let path = self.path.display();
        Error::new(
            e.code,
            format!("{}; the recording was kept: {path}", e.message),
        )
    }
}

pub(super) fn record(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &VoiceoverRecord,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(SoundAnswer, TrackNames)> {
    let at = match &params.at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    if at < 0 {
        return Err(Error::invalid("the recording would start before 0").into());
    }
    let secs = match &params.duration {
        Some(d) => {
            let frames = ctx(p, sheet_id, playhead).duration(d)?;
            if frames <= 0 {
                return Err(Error::usage("duration must be more than 0").into());
            }
            Some(p.fps().frames_to_secs(frames))
        }
        None if playhead.is_none() => {
            return Err(Error::usage("duration is required without the window").into());
        }
        None => None,
    };
    let name = match &params.name {
        Some(name) => vidcut_settings::looks::checked_name("file", name)?,
        None => FILE.to_string(),
    };
    let folder = (params.folder.as_ref())
        .or(calc.settings.voiceovers_dir.as_ref())
        .ok_or_else(|| Error::usage("the project has no folder yet: folder is required"))?;
    let take = VoiceoverTake {
        step: calc.step,
        sheet: *sheet_id,
        at,
        device: params.device.clone(),
        stereo: params.stereo,
        countdown: Duration::from_secs(params.countdown.into()),
        mute_timeline: params.mute_timeline,
        secs,
        name,
        folder: folder.clone(),
    };
    let recorded = match calc.known.voiceover(take.step) {
        Some(r) => Some(r.clone()?),
        None => None,
    };
    let kept = |e: Error| match &recorded {
        Some(r) => r.kept(e),
        None => e,
    };
    if recorded.as_ref().is_some_and(|r| r.sheet != *sheet_id) {
        return Err(kept(Error::conflict(
            "another timeline was opened while the voice-over was recorded",
        ))
        .into());
    }
    let mut trial = dry_run.then(|| p.clone());
    let p = trial.as_mut().unwrap_or(p);
    let track = track(p, sheet_id, params.track.as_ref(), params.stereo).map_err(kept)?;
    let place = p.tracks(sheet_id).place_of(track).expect("found");
    let names = TrackNames {
        tracks: [(track, place)].into(),
        ..TrackNames::default()
    };
    let mut answer = VoiceoverAnswer {
        track,
        clip: None,
        media: None,
        path: None,
        warnings: Vec::new(),
    };
    if dry_run {
        return Ok((SoundAnswer::VoiceoverRecord(answer), names));
    }
    let Some(r) = &recorded else {
        return calc.voiceover(take);
    };
    let probed = calc.probe(&r.path, None)?.map_err(kept)?;
    let mut files = PoolFiles::of(p);
    let (media, _) = add_media(p, sheet_id, &mut files, (probed, None), 0.0, calc.now_ms);
    let mut placed = EditOverwrite {
        at: Some(TimeSpec::Frames(at)),
        use_marks: false,
        ..EditOverwrite::default()
    };
    placed.source.media = Some(media);
    placed.source.audio_only = true;
    placed.source.track = Some(TrackRef::Id(track));
    let (put, _) =
        super::edit_cmd::edit_overwrite(p, sheet_id, &placed, calc.settings, None).map_err(kept)?;
    if let EditAnswer::EditOverwrite(put) = put {
        answer.clip = put.clip;
    }
    answer.media = Some(media);
    answer.path = Some(r.path.clone());
    answer.warnings = r.warnings.clone();
    Ok((SoundAnswer::VoiceoverRecord(answer), names))
}

fn track(
    p: &mut Project,
    sheet_id: &SheetId,
    track: Option<&TrackRef>,
    stereo: bool,
) -> Result<TrackId> {
    let had = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let own = |p: &Project| {
        (p.tracks(sheet_id).iter())
            .find(|t| t.kind == TrackKind::Audio && !t.locked && t.name.as_deref() == Some(TRACK))
            .map(|t| t.id)
    };
    let id = match track {
        Some(TrackRef::Slot(slot)) => {
            let i = ops::resolve_slot(p, sheet_id, *slot)?;
            p.tracks(sheet_id).at(i).id
        }
        Some(track) => super::resolve_track(p, sheet_id, track)?,
        None => match own(p) {
            Some(id) => id,
            None => {
                let i = ops::nth_track(p, sheet_id, TrackKind::Audio, had);
                p.tracks_mut(sheet_id).head_mut(i).name = Some(TRACK.into());
                p.tracks(sheet_id).at(i).id
            }
        },
    };
    let i = p.tracks(sheet_id).index_of(id).expect("found");
    if p.tracks(sheet_id).at(i).kind != TrackKind::Audio {
        return Err(Error::usage(format!(
            "a voice-over goes on an audio track, not {}",
            p.tracks(sheet_id).at(i).place()
        )));
    }
    vidcut_project::lookup::unlocked(p, sheet_id, i)?;
    if p.tracks_of(sheet_id, TrackKind::Audio).len() > had {
        p.tracks_mut(sheet_id).head_mut(i).format = match stereo {
            true => TrackFormat::Stereo,
            false => TrackFormat::Mono,
        };
    }
    Ok(id)
}
