pub(crate) fn alone(request: &mut vidcut_commands::Request) {
    use vidcut_commands::{EditCommand, ProjectCommand, Request};
    match request {
        Request::Edit(
            EditCommand::EditCompound(vidcut_commands::EditCompound { alone, .. })
            | EditCommand::EditMove(vidcut_commands::EditMove { alone, .. })
            | EditCommand::EditNudge { alone, .. }
            | EditCommand::EditChangeTrack { alone, .. }
            | EditCommand::EditTrim(vidcut_commands::EditTrim { alone, .. })
            | EditCommand::EditRateStretch(vidcut_commands::EditRateStretch { alone, .. })
            | EditCommand::EditRoll { alone, .. }
            | EditCommand::EditRollToPlayhead { alone, .. }
            | EditCommand::EditSlip { alone, .. }
            | EditCommand::EditSlide { alone, .. }
            | EditCommand::EditDelete { alone, .. }
            | EditCommand::EditSplit { alone, .. },
        ) => *alone = true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            commands.iter_mut().for_each(alone);
        }
        _ => {}
    }
}
