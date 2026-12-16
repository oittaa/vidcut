use crate::model::SheetId;
use crate::model::{AlbumId, ClipId, Project, Still, StillId, TrackKind, TrackView};

pub fn color_clip(p: &Project, sheet_id: &SheetId, at: i64) -> Option<ClipId> {
    p.tracks(sheet_id)
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(TrackView::every_clip)
        .find(|c| c.enabled && c.start <= at && at < c.end() && super::picture::takes_effects(c))
        .map(|c| c.id)
}

pub fn is_powergrade_album(id: AlbumId) -> bool {
    id.powergrade().is_some()
}

pub fn number_in(stills: &[Still], s: &Still) -> String {
    if s.imported {
        return "1.Still".to_string();
    }
    let at = |id: StillId| stills.iter().position(|o| o.id == id);
    let key = |o: &Still| {
        let secs = o.grab.raw().frame as f64 / o.grab.fps().as_f64();
        (secs, at(o.id))
    };
    let same = |o: &&Still| {
        !o.imported
            && (o.album == s.album && o.timeline == s.timeline)
            && (o.track, o.shot) == (s.track, s.shot)
            && key(o) < key(s)
    };
    let n = stills.iter().filter(same).count() + 1;
    match s.grab.raw().timeline_mode {
        true => format!("{}.{}.{}.T", s.track, s.shot, n),
        false => format!("{}.{}.{}", s.track, s.shot, n),
    }
}

pub fn numbered_in(stills: &[Still], album: AlbumId) -> Vec<(&Still, String)> {
    (stills.iter())
        .filter(|s| s.album == album)
        .map(|s| (s, number_in(stills, s)))
        .collect()
}
