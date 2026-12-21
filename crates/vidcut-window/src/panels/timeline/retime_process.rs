use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::model::{ClipId, ClipRetime};

pub(crate) fn retime_request(clips: &[ClipId], retime: ClipRetime) -> Request {
    let clips = clips.iter().copied().map(ClipRef::Id).collect();
    Request::Edit(EditCommand::ClipSet(ClipSet {
        retime: Some(retime),
        ..ClipSet::new(OneOrMany::Many(clips))
    }))
}
