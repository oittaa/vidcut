use std::path::Path;

use vidcut_base::error::{Error, ErrorCode, Result};
use vidcut_project::model::{Copied, Grab, StillSidecar};
use vidcut_project::time::Rational;

pub fn parse(bytes: &[u8], fps: Rational) -> std::result::Result<StillSidecar, String> {
    if let Ok(sidecar) = serde_json::from_slice::<StillSidecar>(bytes) {
        return Ok(sidecar);
    }
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('<') {
        let label = xml_tag_text(trimmed, "Label").unwrap_or_default();
        return Ok(StillSidecar {
            schema: String::new(),
            label,
            grab: Copied::new(Grab::default(), fps),
        });
    }
    Err("unrecognized .drx still sidecar".into())
}

pub fn read(path: &Path, fps: Rational) -> Result<StillSidecar> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::not_found(format!("{}: {e}", path.display())),
        _ => Error::usage(format!("{}: {e}", path.display())),
    })?;
    parse(&bytes, fps).map_err(|e| Error::invalid(format!("{}: {e}", path.display())))
}

pub fn write(path: &Path, sidecar: &StillSidecar) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(sidecar)
        .map_err(|e| Error::internal(format!("serializing .drx: {e}")))?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", parent.display())))?;
    }
    vidcut_system::temp::write(path, &bytes)
        .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", path.display())))
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let raw = xml[start..start + end].trim();
    Some(
        raw.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"),
    )
}
