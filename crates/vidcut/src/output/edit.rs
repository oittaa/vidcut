use vidcut_commands::{Answer, BreadcrumbAnswer, CopiedAnswer, EditAnswer, Response};

pub(super) fn print(method: &str, r: &Response, answer: &EditAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        EditAnswer::CompoundOpen(a) => {
            let names: Vec<&str> = a.path.iter().map(breadcrumb_name).collect();
            let trail = if names.is_empty() {
                a.name.clone()
            } else {
                names.join(" > ")
            };
            println!("ok {method}: {trail} (rev {})", r.rev);
        }
        EditAnswer::CompoundClose(a) => {
            let names: Vec<&str> = a.path.iter().map(breadcrumb_name).collect();
            let trail = if names.is_empty() {
                a.name.as_deref().unwrap_or("none").to_string()
            } else {
                names.join(" > ")
            };
            println!("ok {method}: {trail} (rev {})", r.rev);
        }
        EditAnswer::CompoundSet(a) => {
            println!("ok {method}: {} {} (rev {})", a.name, a.start_tc, r.rev);
        }
        EditAnswer::EditRippleDeleteWords(a) => {
            let verb = if r.dry_run { "would cut" } else { "cut" };
            println!(
                "{verb} {} frame(s) in {} span(s) (rev {})",
                a.frames,
                a.removed.len(),
                r.rev
            );
            for part in &a.removed {
                println!("  {}f–{}f", part.start, part.end);
            }
        }
        EditAnswer::EditCopy(a) => {
            let n = match a.as_ref() {
                CopiedAnswer::Clips(c) => c.clips.len(),
                CopiedAnswer::Cues(_) => 0,
            };
            println!("copied {n} clip(s); paste with `vidcut edit paste` (GUI) or --clips");
        }
        EditAnswer::EditCopyRanges(a) => {
            println!(
                "copied {} clip(s); paste with `vidcut edit paste` (GUI) or --clips",
                a.clips.len()
            );
        }
        EditAnswer::TakeCreate
        | EditAnswer::TakeAdd(_)
        | EditAnswer::TakeSelect
        | EditAnswer::TakeRemove
        | EditAnswer::TakeSlip
        | EditAnswer::TakeRipple
        | EditAnswer::TakeFinalize
        | EditAnswer::InsertAdd
        | EditAnswer::InsertSet
        | EditAnswer::InsertRemove
        | EditAnswer::InsertMove => {
            let value =
                vidcut_json::answer_to_public_json(&Answer::Edit(answer.clone()), &r.track_names);
            println!(
                "{}",
                serde_json::to_string_pretty(&value).unwrap_or_default()
            );
        }
        _ => print_mutation(method, r, answer),
    }
}

fn breadcrumb_name(b: &BreadcrumbAnswer) -> &str {
    match b {
        BreadcrumbAnswer::Timeline { name, .. } | BreadcrumbAnswer::Compound { name, .. } => {
            name.as_str()
        }
    }
}

fn print_mutation(method: &str, r: &Response, answer: &EditAnswer) {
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
    match answer {
        EditAnswer::EditFlattenLayers(a) => {
            let names: Vec<String> = a
                .tracks
                .iter()
                .map(|id| r.track_names.track_name(*id))
                .collect();
            println!("  tracks   {}", names.join(" "));
        }
        EditAnswer::EditPlaceOnTop(a) => {
            if let Some(track) = a.track {
                println!("  on       {}", r.track_names.track_name(track));
            }
        }
        EditAnswer::EditCloseUp(Some(a)) | EditAnswer::EditSourceOverwrite(a) => {
            println!("  on       {}", r.track_names.track_name(a.track));
        }
        EditAnswer::EditRaise(a) => {
            println!("  on       {}", r.track_names.track_name(a.track));
        }
        EditAnswer::AdjustmentAdd(a) => {
            println!("  on       {}", r.track_names.track_name(a.track));
        }
        EditAnswer::EditRemoveTransition(a) => {
            let ids: Vec<String> = a.removed.iter().map(ToString::to_string).collect();
            println!("  removed  {}", ids.join(" "));
        }
        EditAnswer::EditRippleDeleteSilence(a) => {
            println!(
                "  removed  {} frames in {} parts",
                a.frames,
                a.removed.len()
            );
            for part in &a.removed {
                println!("    {} -> {}  {}", part.start_tc, part.end_tc, part.clip);
            }
        }
        EditAnswer::EditDetectSceneCuts(a) => {
            let tcs: Vec<&str> = a.cuts.iter().map(|c| c.tc.as_str()).collect();
            println!(
                "  cuts     {}",
                if tcs.is_empty() {
                    "none".into()
                } else {
                    tcs.join(" ")
                }
            );
        }
        EditAnswer::ClipBatchFades(a) => {
            for s in &a.skipped {
                let end = match s.fade {
                    vidcut_project::sound_sets::FadeEnd::In => "in",
                    vidcut_project::sound_sets::FadeEnd::Out => "out",
                };
                println!("  skipped  {} {end}: {}", s.clip, s.why);
            }
        }
        _ => {}
    }
}
