use crate::error::{Error, Result};
use crate::model::{Clip, Project};

pub fn check(before: &Project, after: &Project) -> Result<()> {
    if before.open_id() != after.open_id()
        || before.compound_path.len() != after.compound_path.len()
    {
        return Ok(());
    }
    let all = before.settings.position_lock;
    for old in before.tracks.iter().filter(|t| all || t.position_lock) {
        if old.clips.iter().any(|o| moved(o, &old.id, before, after)) {
            return Err(Error::invalid(format!(
                "Position Lock is on for {}: the edit would move its clips",
                old.id
            )));
        }
    }
    Ok(())
}

fn moved(o: &Clip, track: &str, before: &Project, after: &Project) -> bool {
    let Some((ti, ci)) = after.find_clip(&o.id) else {
        return false;
    };
    let n = &after.tracks.at(ti).clips[ci];
    if after.tracks.at(ti).id != track || (n.start != o.start && n.end() != o.end()) {
        return true;
    }
    if n.start != o.start || n.end() >= o.end() {
        return false;
    }
    let mut rest = o.clone();
    rest.move_head(n.duration);
    (after.tracks.iter().flat_map(|t| t.clips.iter())).any(|c| {
        before.clip(&c.id).is_none()
            && c.media == o.media
            && c.source_in == rest.source_in
            && c.start != n.end()
    })
}
