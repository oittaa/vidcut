use vidcut_commands::{ClipRef, EditCommand, InsertSet, OneOrMany, Request, TrackOrBusRef};
use vidcut_project::model::{
    AudioPlugin, BusOrTrack, ClipId, Insert, NoiseReduction, Project, Reverb, SheetId,
};
use vidcut_project::sound_sets::{NoiseReductionSet, ReverbSet};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Applies {
    Clips(Vec<ClipId>),
    Insert {
        track: BusOrTrack,
        n: usize,
        was: Vec<Insert>,
    },
}

impl Applies {
    pub(crate) fn noise_reduction(&self, set: NoiseReductionSet) -> Request {
        self.apply_set(
            set,
            |c, set| c.noise_reduction = Some(Some(set)),
            |i, set| i.noise_reduction = Some(set),
        )
    }

    pub(crate) fn reverb(&self, set: ReverbSet) -> Request {
        self.apply_set(
            set,
            |c, set| c.reverb = Some(Some(set)),
            |i, set| i.reverb = Some(set),
        )
    }

    fn apply_set<T>(
        &self,
        val: T,
        for_clips: impl FnOnce(&mut vidcut_commands::ClipSet, T),
        for_insert: impl FnOnce(&mut InsertSet, T),
    ) -> Request {
        match self {
            Self::Clips(clips) => {
                let mut cmd = vidcut_commands::ClipSet::new(OneOrMany::Many(
                    clips.iter().copied().map(ClipRef::Id).collect(),
                ));
                for_clips(&mut cmd, val);
                Request::Edit(EditCommand::ClipSet(cmd))
            }
            Self::Insert { track, n, .. } => {
                let mut cmd = InsertSet::new(TrackOrBusRef::Id(*track), *n);
                for_insert(&mut cmd, val);
                Request::Edit(EditCommand::InsertSet(cmd))
            }
        }
    }

    pub(crate) fn gone(&self, sheet_id: &SheetId, p: Option<&Project>) -> bool {
        let Self::Insert { track, n, was } = self else {
            return false;
        };
        let Some(now) = p.and_then(|p| match track {
            BusOrTrack::Track(id) => p.tracks(sheet_id).by_id(*id).map(|t| t.inserts.clone()),
            BusOrTrack::Bus(id) => p.bus(*id).map(|b| b.inserts),
        }) else {
            return true;
        };
        let kinds = |l: &[Insert]| l.iter().map(Insert::effect).collect::<Vec<_>>();
        kinds(&now) != kinds(was) || now.get(n - 1) != was.get(n - 1)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CopiedEffect {
    NoiseReduction(NoiseReduction),
    Reverb(Reverb),
    Plugin(AudioPlugin),
}
