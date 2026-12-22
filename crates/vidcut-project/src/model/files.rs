use std::collections::HashSet;

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Files {
    Held,
    Played,
}

struct Walk<'a> {
    project: &'a Project,
    files: Files,
    found: Vec<MediaId>,
    seen: HashSet<MediaId>,
    inside: HashSet<TimelineId>,
}

impl<'a> Walk<'a> {
    fn over(project: &'a Project, files: Files, clips: impl IntoIterator<Item = &'a Clip>) -> Self {
        let mut walk = Self {
            project,
            files,
            found: Vec::new(),
            seen: HashSet::new(),
            inside: HashSet::new(),
        };
        for c in clips {
            walk.clip(c);
        }
        walk
    }

    fn add(&mut self, media: MediaId) {
        if self.project.media(media).is_some() && self.seen.insert(media) {
            self.found.push(media);
        }
    }

    fn grade(&mut self, g: &'a Grade) {
        for d in g.every_node() {
            if let GradeTool::Matte(m) = &d.tool
                && let Some(id) = m.media
                && self.project.media(id).is_some_and(|x| !x.removed)
            {
                self.add(id);
            }
        }
    }

    fn clip(&mut self, c: &'a Clip) {
        let p = self.project;
        if let Some(m) = c.media() {
            self.add(m);
        }
        let group = c.color_group.and_then(|id| p.color_group(id));
        match self.files {
            Files::Held => {
                c.take_sources()
                    .filter_map(|s| s.media)
                    .for_each(|m| self.add(m));
                let stored = (p.clip_media(c).into_iter()).flat_map(|m| &m.remote_versions);
                (c.grades())
                    .chain(
                        group
                            .into_iter()
                            .flat_map(ColorGroup::grades)
                            .map(Copied::raw),
                    )
                    .chain(stored.filter_map(|v| v.raw().grade.as_ref()))
                    .for_each(|g| self.grade(g));
                c.compound_refs().for_each(|id| self.compound(id));
            }
            Files::Played => {
                let live = c.picture.as_ref().and_then(|x| x.grade.as_ref());
                live.into_iter()
                    .chain(
                        group
                            .into_iter()
                            .flat_map(|g| g.pre.iter().chain(&g.post))
                            .map(Copied::raw),
                    )
                    .for_each(|g| self.grade(g));
                if let Some(id) = c.compound() {
                    self.compound(id);
                }
            }
        }
    }

    fn compound(&mut self, id: TimelineId) {
        if !self.inside.insert(id) {
            return;
        }
        let Some(k) = self.project.played(id) else {
            return;
        };
        for t in k.contents().tracks.iter() {
            match self.files {
                Files::Held => t.every_clip().for_each(|c| self.clip(c.clip)),
                Files::Played => t.playing().for_each(|c| self.clip(c.clip)),
            }
        }
    }
}

impl Project {
    pub(crate) fn files_for<'a>(
        &'a self,
        files: Files,
        clips: impl IntoIterator<Item = &'a Clip>,
    ) -> Vec<MediaId> {
        Walk::over(self, files, clips).found
    }

    pub fn files_held<'a>(&'a self, clips: impl IntoIterator<Item = &'a Clip>) -> Vec<MediaId> {
        self.files_for(Files::Held, clips)
    }

    pub fn compounds_held<'a>(
        &'a self,
        clips: impl IntoIterator<Item = &'a Clip>,
    ) -> HashSet<TimelineId> {
        Walk::over(self, Files::Held, clips).inside
    }

    pub fn files_played<'a>(&'a self, clips: impl IntoIterator<Item = &'a Clip>) -> Vec<MediaId> {
        self.files_for(Files::Played, clips)
    }

    pub fn compound_files<'a>(&'a self, k: impl Into<Played<'a>>) -> Vec<MediaId> {
        self.files_held(sheet_clips(k.into().contents().tracks))
    }

    pub fn offline_in<'a>(&'a self, clips: impl IntoIterator<Item = &'a Clip>) -> Vec<&'a Media> {
        (self.files_played(clips).into_iter())
            .filter_map(|id| self.media(id).filter(|m| m.removed))
            .collect()
    }

    pub fn clips_using<'a>(
        &'a self,
        sheet_id: &SheetId,
        media: MediaId,
    ) -> impl Iterator<Item = &'a Clip> {
        sheet_clips(self.tracks(sheet_id)).filter(move |c| self.files_held([*c]).contains(&media))
    }

    pub fn timelines_using(&self, media: MediaId) -> impl Iterator<Item = &Timeline> {
        let open = self.place_timeline();
        (self.timelines.iter()).filter(move |t| {
            t.offline_ref.as_ref().is_some_and(|r| r.media == media)
                || Some(t.id) != open
                    && self
                        .files_held(sheet_clips(&t.sheet.tracks))
                        .contains(&media)
        })
    }

    pub fn files_used(&self) -> HashSet<MediaId> {
        let clips = crate::edited::tracks(self).flat_map(|(_, t)| sheet_clips(t));
        (self.files_held(clips).into_iter())
            .chain(
                (self.timelines.iter())
                    .filter_map(|t| t.offline_ref.as_ref())
                    .map(|r| r.media),
            )
            .collect()
    }
}

fn sheet_clips(tracks: &Tracks) -> impl Iterator<Item = &Clip> {
    tracks
        .iter()
        .flat_map(TrackView::every_clip)
        .map(|c| c.clip)
}
