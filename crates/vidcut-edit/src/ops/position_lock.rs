use vidcut_project::error::{Error, Result};
use vidcut_project::model::{Clip, Project};

pub fn check(before: &Project, after: &Project) -> Result<()> {
    if before.open_id() != after.open_id()
        || before.compound_path.len() != after.compound_path.len()
    {
        return Ok(());
    }
    let all = before.settings.position_lock;
    for old in before.tracks().iter().filter(|t| all || t.position_lock) {
        if old.every_clip().any(|o| moved(o, &old.id, before, after)) {
            return Err(Error::invalid(format!(
                "Position Lock is on for {}: the edit would move its clips",
                old.id
            )));
        }
    }
    Ok(())
}

fn moved(o: &Clip, track: &str, before: &Project, after: &Project) -> bool {
    let Some((at, n)) = after.tracks().find(o.id).zip(after.any_clip(o.id)) else {
        return false;
    };
    if after.tracks().at(at.track).id != track || (n.start != o.start && n.end() != o.end()) {
        return true;
    }
    if n.start != o.start || n.end() >= o.end() {
        return false;
    }
    let mut rest = o.clone();
    rest.move_head(n.duration);
    after.tracks().every_clip().any(|c| {
        before.any_clip(c.id).is_none()
            && c.media() == o.media()
            && c.source_in == rest.source_in
            && c.start != n.end()
    })
}
