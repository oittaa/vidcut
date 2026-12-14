use vidcut_project::error::{Error, Result};
use vidcut_project::model::{Clip, Project};

pub fn check(before: &Project, after: &Project) -> Result<()> {
    if before.open_id() != after.open_id()
        || before.compound_path.len() != after.compound_path.len()
        || before.tracks.same(&after.tracks)
    {
        return Ok(());
    }
    let all = before.settings.position_lock;
    if !all && !before.tracks.iter().any(|t| t.position_lock) {
        return Ok(());
    }
    let edited = after.tracks.edited(&before.tracks);
    let created: Vec<&Clip> = edited
        .iter()
        .filter(|e| e.was.is_none())
        .filter_map(|e| e.now.map(|s| s.clip))
        .collect();
    for e in edited {
        let Some(was) = e.was else {
            continue;
        };
        let locked = all || before.track(was.track).is_some_and(|t| t.position_lock);
        if !locked {
            continue;
        }
        let blocked = match e.now {
            Some(now) => moved(was.clip, was.track, now.track, now.clip, &created),
            None => after.tracks.find(&was.clip.id).is_some_and(|at| {
                moved(
                    was.clip,
                    was.track,
                    &after.tracks.at(at.track).id,
                    after.any_clip(&was.clip.id).expect("found clip"),
                    &created,
                )
            }),
        };
        if blocked {
            return Err(Error::invalid(format!(
                "Position Lock is on for {}: the edit would move its clips",
                was.track
            )));
        }
    }
    Ok(())
}

fn moved(o: &Clip, old_track: &str, new_track: &str, n: &Clip, created: &[&Clip]) -> bool {
    if new_track != old_track || (n.start != o.start && n.end() != o.end()) {
        return true;
    }
    if n.start != o.start || n.end() >= o.end() {
        return false;
    }
    let mut rest = o.clone();
    rest.move_head(n.duration);
    created
        .iter()
        .any(|c| c.media == o.media && c.source_in == rest.source_in && c.start != n.end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Settings, Track, TrackKind};

    #[test]
    fn position_lock_allows_non_moving_edit_and_blocks_moving_clip() {
        let mut before = Project::new(Settings::default());
        let c = Clip {
            id: "c1".into(),
            start: 10,
            duration: 40,
            enabled: true,
            ..Clip::default()
        };
        before.tracks = vec![Track {
            clips: vec![c].into(),
            position_lock: true,
            ..Track::new("V1", TrackKind::Video)
        }]
        .into();

        let mut toggled = before.clone();
        toggled.tracks.clip_mut(0, 0).enabled = false;
        assert!(check(&before, &toggled).is_ok());

        let mut shifted = before.clone();
        shifted.tracks.clip_mut(0, 0).start = 20;
        assert!(check(&before, &shifted).is_err());
    }
}
