use serde_json::Value;

use vidcut_commands::{ColorCommand, Request};
use vidcut_edit::ops;
use vidcut_project::error::Result;
use vidcut_project::model::{PowerGrades, Project};

use super::Env;

pub(super) fn try_edit(
    p: &mut Project,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    dry_run: bool,
) -> Option<Result<Value>> {
    match request {
        Request::Color(ColorCommand::GalleryImport {
            paths,
            album,
            with_output_lut,
            output_lut,
        }) => {
            let paths = paths.to_vec();
            Some(ops::gallery::import_stills(
                p,
                pg,
                env,
                ops::gallery::StillImportParams {
                    paths: &paths,
                    album: album.as_deref(),
                    with_output_lut: *with_output_lut,
                    output_lut: output_lut.as_deref(),
                },
                dry_run,
            ))
        }
        _ => None,
    }
}
