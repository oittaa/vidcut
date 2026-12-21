use serde_json::Value;

pub(crate) fn vidcut_command(
    project: Option<&std::path::Path>,
    method: &str,
    params: &Value,
) -> String {
    let params = shell_quote(&params.to_string());
    match project {
        Some(p) => format!(
            "vidcut -p {} rpc {method} {params}",
            shell_quote(&p.display().to_string())
        ),
        None => format!("vidcut rpc {method} {params}"),
    }
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:=@,".contains(c))
        && !s.is_empty()
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(crate) fn alone(request: &mut vidcut_commands::Request) {
    use vidcut_commands::{EditCommand, ProjectCommand, Request};
    match request {
        Request::Edit(
            EditCommand::EditCompound(vidcut_commands::EditCompound { alone, .. })
            | EditCommand::EditMove(vidcut_commands::EditMove { alone, .. })
            | EditCommand::EditNudge { alone, .. }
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
