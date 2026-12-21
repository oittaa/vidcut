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
