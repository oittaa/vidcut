use vidcut_commands::{
    CueRef, OneOrMany, ProjectCommand, Request, SubtitleTrackRef, SubtitlesAdd, SubtitlesCommand,
    SubtitlesSet,
};
use vidcut_project::lookup;
use vidcut_project::model::{Cue, CueId, Project, SheetId, SubtitleTrackId};
use vidcut_project::time::TimeSpec;

use crate::bridge;

pub(crate) const NEW_TEXT: &str = "Subtitle";

pub(crate) fn overwrite_requests(
    cues: &[Cue],
    id: Option<CueId>,
    was: (i64, i64),
    now: (i64, i64),
) -> Vec<Request> {
    let (from, to) = if now.0 < was.0 {
        (now.0, was.0)
    } else if now.1 > was.1 {
        (was.1, now.1)
    } else {
        return Vec::new();
    };
    let mut commands = Vec::new();
    let mut gone = Vec::new();
    for c in cues.iter().filter(|c| Some(c.id) != id) {
        let (start, end) = (c.start, c.end());
        if end <= from || start >= to {
            continue;
        }
        match (start < from, end > to) {
            (false, false) => gone.push(c.id),
            (true, false) => {
                let mut set = SubtitlesSet::new(CueRef::Id(c.id));
                set.end = Some(TimeSpec::Frames(from));
                commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
            }
            (false, true) => {
                let mut set = SubtitlesSet::new(CueRef::Id(c.id));
                set.start = Some(TimeSpec::Frames(to));
                commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
            }
            (true, true) => {}
        }
    }
    if !gone.is_empty() {
        commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesRemove {
            cues: OneOrMany::Many(gone.into_iter().map(CueRef::Id).collect()),
        }));
    }
    commands
}

pub(crate) fn new_cue(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<SubtitleTrackId>,
    at: i64,
) -> Request {
    let on = match track {
        Some(t) => p.subtitle_index_of(sheet_id, t),
        None => lookup::subtitles::usual_track(p, sheet_id),
    };
    let mut add = SubtitlesAdd::new(NEW_TEXT);
    add.at = Some(TimeSpec::Frames(at));
    if let (Some(id), Some(_)) = (track, on) {
        add.track = Some(SubtitleTrackRef::Id(id));
    }
    let first = Request::Subtitles(SubtitlesCommand::SubtitlesAdd(add));
    let mut commands = vec![first];
    if let Some(ti) = on {
        let end = at + lookup::subtitles::default_length(p);
        let cues = &p.subtitles(sheet_id)[ti].cues;
        commands.extend(overwrite_requests(cues, None, (at, at), (at, end)));
        for c in cues.iter().filter(|c| c.start < at && c.end() > end) {
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSplit {
                cue: CueRef::Id(c.id),
                at: Some(TimeSpec::Frames(end)),
            }));
            let mut set = SubtitlesSet::new(CueRef::Id(c.id));
            set.end = Some(TimeSpec::Frames(at));
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
        }
    }
    if commands.len() == 1 {
        return commands.pop().unwrap();
    }
    let label = bridge::ask().label(&commands[0], p, sheet_id);
    Request::Project(ProjectCommand::Apply {
        commands,
        label: Some(label),
    })
}
