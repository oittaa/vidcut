use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{NamedCompound, Project, TrackClip, TrackView};
use vidcut_project::time::MOST_FRAMES;
use vidcut_project::values::{alone, compound, cue, track};

fn copied(t: &TrackClip) -> Option<String> {
    let own = || t.automation.problem();
    alone(t.clip.view()).or_else(|| own().map(|why| format!("{}: {why}", t.clip.id)))
}

fn within(k: &NamedCompound) -> Option<String> {
    let mut ids = vidcut_project::model::NextIds::first();
    let k = match k.clone().read(|| ids.alloc_track()) {
        Ok(k) => k,
        Err(e) => return Some(format!("compound {}: {}", k.id, e.message)),
    };
    let named = |why: String| format!("compound {}: {why}", k.id);
    let mut clips = k.sheet.tracks.iter().flat_map(TrackView::every_clip);
    (compound(&k).into_iter().next())
        .or_else(|| k.sheet.tracks.iter().flat_map(track).next().map(named))
        .or_else(|| clips.find_map(alone))
}

pub fn requested(request: &Request) -> Result<()> {
    let why = match request {
        Request::Edit(EditCommand::EditPaste(vidcut_commands::EditPaste {
            clips,
            compounds,
            cues,
            ..
        })) => {
            let clips = clips.iter().flatten().filter_map(copied);
            let cues = cues.iter().flatten().flat_map(|c| cue(&c.cue));
            clips
                .chain(compounds.iter().filter_map(within))
                .chain(cues)
                .next()
        }
        Request::Edit(EditCommand::ClipPasteAttributes(vidcut_commands::ClipPasteAttributes {
            copied: given,
            ..
        })) => given.iter().flatten().find_map(copied),
        _ => None,
    };
    match why {
        None => Ok(()),
        Some(why) => Err(Error::invalid(why)),
    }
}

pub fn reached(p: &Project, sheet_id: &SheetId) -> Result<()> {
    let clips = p
        .tracks(sheet_id)
        .iter()
        .map(|t| t.end().max(t.automation.end()));
    let cues = p.subtitles(sheet_id).iter().filter_map(|t| t.cues.last());
    match clips.chain(cues.map(|c| c.end())).max() {
        Some(end) if end > MOST_FRAMES => Err(Error::invalid(format!(
            "the timeline would go to frame {end}, past the limit of {MOST_FRAMES} frames"
        ))),
        _ => Ok(()),
    }
}
