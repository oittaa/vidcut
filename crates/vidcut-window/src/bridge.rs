pub(crate) use vidcut_bridge::*;

#[cfg(test)]
pub(crate) fn ask() -> &'static dyn Ask {
    vidcut_engine::answers::ready();
    vidcut_bridge::ask()
}

#[cfg(test)]
pub(crate) fn given(p: &mut vidcut_project::model::Project, commands: serde_json::Value) {
    let commands: Vec<vidcut_commands::Request> = serde_json::from_value(commands).unwrap();
    ask().preview(p, &commands).unwrap();
}
