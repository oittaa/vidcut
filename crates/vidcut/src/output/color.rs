use vidcut_commands::{ColorAnswer, Response};

pub(super) fn print(method: &str, r: &Response, answer: &ColorAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        ColorAnswer::GradeGet(_)
        | ColorAnswer::GradeCopy(_)
        | ColorAnswer::GradeWindowCopy(_)
        | ColorAnswer::ColorGroupGet(_)
        | ColorAnswer::GalleryGet(_)
        | ColorAnswer::GalleryGrab(_)
        | ColorAnswer::GalleryRemove
        | ColorAnswer::GalleryMove { .. }
        | ColorAnswer::GalleryExport { .. }
        | ColorAnswer::GalleryImport { .. }
        | ColorAnswer::GalleryAlbumList(_)
        | ColorAnswer::GalleryAlbumAdd { .. }
        | ColorAnswer::GalleryAlbumRename
        | ColorAnswer::GalleryAlbumRemove
        | ColorAnswer::GalleryApply
        | ColorAnswer::GalleryAppend
        | ColorAnswer::GalleryLabel
        | ColorAnswer::GalleryMemoryList(_)
        | ColorAnswer::GalleryMemoryLoad
        | ColorAnswer::GalleryMemoryApply
        | ColorAnswer::GalleryMemoryCopy
        | ColorAnswer::GalleryMemoryToStill { .. }
        | ColorAnswer::GalleryMemoryClear => {
            println!(
                "{}",
                vidcut_json::pretty_answer_json(
                    &vidcut_commands::Answer::Color(answer.clone()),
                    &vidcut_commands::TrackNames::default(),
                )
            );
        }
        ColorAnswer::GradeAdd { node } => {
            print_mutation_header(method, r);
            println!("  node     {node}");
        }
        _ => print_mutation_header(method, r),
    }
}

fn print_mutation_header(method: &str, r: &Response) {
    if r.dry_run {
        println!(
            "dry run: {method} would make these changes (project stays at rev {})",
            r.rev
        );
    } else {
        println!("ok {method} (rev {})", r.rev);
    }
    for (label, ids) in [
        ("created", &r.changes.created),
        ("modified", &r.changes.modified),
        ("deleted", &r.changes.deleted),
    ] {
        if !ids.is_empty() {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            println!("  {label:<9}{}", ids.join(" "));
        }
    }
}
