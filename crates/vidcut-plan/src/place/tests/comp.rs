use vidcut_project::model::*;

use super::super::comp::{UNMOVED, map_point};
use super::super::*;
use super::effects::whole;

fn merge_chain_comp(
    mut a: serde_json::Value,
    mut b: serde_json::Value,
) -> vidcut_project::model::Composition {
    a["place"] = serde_json::json!([1.0, 0.0]);
    b["place"] = serde_json::json!([2.0, 0.0]);
    serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            a,
            b,
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
        ]
    }))
    .unwrap()
}

#[test]
fn flattened_merge_keeps_out_of_frame_pixels_in_shifted_register() {
    let comp = merge_chain_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "center": [0.5 + 200.0 / 512.0, 0.5],
            "filter_method": "nearest_neighbor",
            "flatten_transform": true
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 - 200.0 / 512.0, 0.5],
            "filter_method": "nearest_neighbor"
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let merges: Vec<&Stage> = program
        .stages
        .iter()
        .filter(|s| matches!(s.op, Op::Merge(_)))
        .collect();
    assert_eq!(merges.len(), 3);
    let Op::Merge(inner) = &merges[1].op else {
        panic!("inner merge");
    };
    let Op::Merge(outer) = &merges[2].op else {
        panic!("outer merge");
    };
    let r = merges[1].to;
    assert_eq!(merges[2].from[1], r);
    let (rw, rh) = program.register_sizes((512, 256))[r - 1];
    assert!(rw >= 512 && rh >= 256);
    let p_r = map_point(outer.back.unwrap().flat().unwrap(), [400.5, 128.5]);
    assert!(p_r[0] >= 0.0 && p_r[0] < f64::from(rw));
    assert!(p_r[1] >= 0.0 && p_r[1] < f64::from(rh));
    let p_src = map_point(inner.back.unwrap().flat().unwrap(), p_r);
    assert_eq!(whole(p_src), [400.5, 128.5]);
}

#[test]
fn unflattened_merge_concatenates_into_single_read_without_custom_register() {
    let comp = merge_chain_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "center": [0.5 + 200.0 / 512.0, 0.5],
            "filter_method": "nearest_neighbor",
            "flatten_transform": false
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 - 200.0 / 512.0, 0.5],
            "filter_method": "nearest_neighbor"
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    assert!(
        program
            .register_sizes((512, 256))
            .into_iter()
            .all(|s| s == (512, 256))
    );
    let merges: Vec<&Merging> = program
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Merge(m) => Some(m),
            _ => None,
        })
        .collect();
    let outer = merges.last().unwrap();
    assert_eq!(outer.back.unwrap().flat(), Some(UNMOVED));
}

#[test]
fn flattened_merge_size_0_1_then_10_breaks_concatenation_inside_frame() {
    let comp = merge_chain_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "size": 0.1,
            "flatten_transform": true
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "size": 10.0
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    assert!(
        program
            .register_sizes((512, 256))
            .into_iter()
            .all(|s| s == (512, 256))
    );
    let merges: Vec<&Merging> = program
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Merge(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(merges.len(), 2);
    assert_eq!(
        (merges[0].back.unwrap().flat().unwrap()[0] * 10.0).round(),
        100.0
    );
    assert_eq!(
        (merges[1].back.unwrap().flat().unwrap()[0] * 10.0).round(),
        1.0
    );
}

#[test]
fn flattened_tracker_match_move_keeps_out_of_frame_pixels_for_merge() {
    let comp: vidcut_project::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {
                "name": "Tracker1",
                "tool": "tracker",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "operation": "match_move",
                "merge": "fg_only",
                "filter_method": "nearest_neighbor",
                "flatten_transform": true,
                "patterns": [{
                    "name": "Pattern 1",
                    "enabled": true,
                    "path": {
                        "samples": [
                            {"frame": 0, "center": [0.5, 0.5], "size": [0.1, 0.1]},
                            {"frame": 1, "center": [0.5 + 200.0 / 512.0, 0.5], "size": [0.1, 0.1]}
                        ]
                    }
                }]
            },
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Tracker1",
                "center": [0.5 - 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge1"}
        ]
    }))
    .unwrap();
    let program = composed(&comp, (512.0, 256.0), (1, 1.0), &[]);
    let merges: Vec<&Stage> = program
        .stages
        .iter()
        .filter(|s| matches!(s.op, Op::Merge(_)))
        .collect();
    assert_eq!(merges.len(), 2);
    let Op::Merge(inner) = &merges[0].op else {
        panic!("tracker merge");
    };
    let Op::Merge(outer) = &merges[1].op else {
        panic!("outer merge");
    };
    let r = merges[0].to;
    let (rw, rh) = program.register_sizes((512, 256))[r - 1];
    let p_r = map_point(outer.back.unwrap().flat().unwrap(), [450.5, 128.5]);
    assert!(p_r[0] >= 0.0 && p_r[0] < f64::from(rw));
    assert!(p_r[1] >= 0.0 && p_r[1] < f64::from(rh));
    let p_src = map_point(inner.back.unwrap().flat().unwrap(), p_r);
    assert_eq!(whole(p_src), [450.5, 128.5]);
}

#[test]
fn flattened_merge_disjoint_from_downstream_read_skips_inner_render() {
    let comp = merge_chain_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "center": [0.5 + 2000.0 / 512.0, 0.5],
            "flatten_transform": true
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 + 4000.0 / 512.0, 0.5]
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let merges: Vec<&Merging> = program
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Merge(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0].back, None);
}

#[test]
fn unflattened_inner_under_flattened_custom_register_resamples_back_and_mask() {
    let comp: vidcut_project::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {"name": "Rectangle1", "tool": "rectangle", "place": [0.0, 2.0]},
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "effect_mask": "Rectangle1",
                "filter_method": "nearest_neighbor"
            },
            {
                "name": "Merge2",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 + 196.0 / 512.0, 0.5 + 4.0 / 256.0],
                "filter_method": "nearest_neighbor",
                "flatten_transform": true
            },
            {
                "name": "Merge3",
                "tool": "merge",
                "place": [3.0, 0.0],
                "input": "Background1",
                "foreground": "Merge2",
                "center": [0.5 - 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [4.0, 0.0], "input": "Merge3"}
        ]
    }))
    .unwrap();
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let sizes = program.register_sizes((512, 256));
    let masked_stage = program
        .stages
        .iter()
        .find(|s| matches!(&s.op, Op::Merge(m) if !m.masks.is_empty()))
        .expect("masked Merge1 stage");
    let Op::Merge(m1) = &masked_stage.op else {
        panic!("merge");
    };
    assert_eq!(m1.mask_map, Some(UNMOVED));
    let dst_size = sizes[masked_stage.to - 1];
    assert_ne!(dst_size, (512, 256));
    let back_reg = masked_stage.from[0];
    assert_eq!(sizes[back_reg - 1], dst_size);
}

fn three_merge_comp(
    mut a: serde_json::Value,
    mut b: serde_json::Value,
    mut c: serde_json::Value,
) -> vidcut_project::model::Composition {
    a["place"] = serde_json::json!([1.0, 0.0]);
    b["place"] = serde_json::json!([2.0, 0.0]);
    c["place"] = serde_json::json!([3.0, 0.0]);
    serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            a,
            b,
            c,
            {"name": "MediaOut1", "tool": "media_out", "place": [4.0, 0.0], "input": "Merge3"}
        ]
    }))
    .unwrap()
}

#[test]
fn three_merge_edges_chain_concatenates_into_two_fold_steps() {
    let comp = three_merge_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "center": [0.5 - 100.0 / 512.0, 0.5],
            "edges": "canvas",
            "filter_method": "nearest_neighbor"
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 - 100.0 / 512.0, 0.5],
            "edges": "wrap",
            "filter_method": "nearest_neighbor"
        }),
        serde_json::json!({
            "name": "Merge3",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge2",
            "center": [0.5 - 100.0 / 512.0, 0.5],
            "edges": "duplicate",
            "filter_method": "nearest_neighbor"
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let reads_media: Vec<&Merging> = program
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Merge(m) if s.from[1] == 0 => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(reads_media.len(), 1);
    let fold = reads_media[0].fold_map().expect("two-step fold");
    assert_eq!(
        (reads_media[0].edges, fold.frame, fold.after),
        (
            MergeEdges::Canvas,
            [512.0, 256.0],
            [1.0, 0.0, 100.0, 0.0, 1.0, 0.0]
        )
    );
    assert_eq!(
        fold.steps,
        vec![
            FoldStep {
                place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                edges: MergeEdges::Duplicate,
            },
            FoldStep {
                place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                edges: MergeEdges::Wrap,
            },
        ]
    );
}

#[test]
fn canceling_shifts_in_three_merge_edges_chain_keep_folds_and_back_resample() {
    let comp = three_merge_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "edges": "canvas",
            "filter_method": "nearest_neighbor"
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 + 100.0 / 512.0, 0.5],
            "edges": "wrap",
            "filter_method": "nearest_neighbor"
        }),
        serde_json::json!({
            "name": "Merge3",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge2",
            "center": [0.5 - 100.0 / 512.0, 0.5],
            "edges": "duplicate",
            "filter_method": "nearest_neighbor"
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let reads_media: Vec<&Merging> = program
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Merge(m) if s.from[1] == 0 => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(reads_media.len(), 1);
    assert_eq!(
        reads_media[0].fold_map().expect("fg fold").steps,
        vec![
            FoldStep {
                place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                edges: MergeEdges::Duplicate,
            },
            FoldStep {
                place: [1.0, 0.0, -100.0, 0.0, 1.0, 0.0],
                edges: MergeEdges::Wrap,
            },
        ]
    );
    let back_folds = program
        .stages
        .iter()
        .filter(|s| matches!(&s.op, Op::Merge(m) if m.replaces && m.fold.as_ref().is_some_and(|f| f.steps.len() == 2)))
        .count();
    assert_eq!(back_folds, 1);
}

#[test]
fn flattened_outer_merge_with_inner_edges_chain_keeps_folds_on_custom_register() {
    let comp = three_merge_comp(
        serde_json::json!({
            "name": "Merge1",
            "tool": "merge",
            "input": "Background1",
            "foreground": "MediaIn1",
            "center": [0.5 + 100.0 / 512.0, 0.5],
            "edges": "canvas",
            "filter_method": "nearest_neighbor"
        }),
        serde_json::json!({
            "name": "Merge2",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge1",
            "center": [0.5 + 100.0 / 512.0, 0.5],
            "edges": "wrap",
            "filter_method": "nearest_neighbor",
            "flatten_transform": true
        }),
        serde_json::json!({
            "name": "Merge3",
            "tool": "merge",
            "input": "Background1",
            "foreground": "Merge2",
            "center": [0.5 - 200.0 / 512.0, 0.5],
            "edges": "canvas",
            "filter_method": "nearest_neighbor"
        }),
    );
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let sizes = program.register_sizes((512, 256));
    let fg_stage = program
        .stages
        .iter()
        .find(|s| matches!(&s.op, Op::Merge(_) if s.from[1] == 0))
        .expect("inner fg stage");
    let Op::Merge(inner) = &fg_stage.op else {
        panic!("merge");
    };
    let fold = inner.fold_map().expect("custom register fold");
    assert_eq!(fold.frame, [512.0, 256.0]);
    assert_eq!(fold.steps.len(), 1);
    assert_eq!(fold.steps[0].edges, MergeEdges::Wrap);
    assert_ne!(sizes[fg_stage.to - 1], (512, 256));
}

#[test]
fn custom_size_generator_in_merge_centers_foreground_and_keeps_background_size() {
    let comp: Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "Bg", "tool": "background", "place": [0.0, 0.0]},
            {
                "name": "Fg",
                "tool": "background",
                "place": [0.0, 1.0],
                "image": {"auto_resolution": false, "width": 64, "height": 32}
            },
            {"name": "Merge1", "tool": "merge", "place": [1.0, 0.0], "input": "Bg", "foreground": "Fg"},
            {"name": "MediaOut1", "tool": "media_out", "place": [2.0, 0.0], "input": "Merge1"}
        ]
    }))
    .unwrap();
    let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
    let sizes = program.register_sizes((512, 256));
    let merge = program
        .stages
        .iter()
        .find(|s| matches!(&s.op, Op::Merge(_)))
        .expect("merge stage");
    let Op::Merge(m) = &merge.op else {
        panic!("not merge");
    };
    assert_eq!(sizes[merge.from[1] - 1], (64, 32));
    assert_eq!(sizes[merge.to - 1], (512, 256));
    assert_eq!(
        m.back,
        Some(crate::place::Lookup::affine([
            1.0, 0.0, -224.0, 0.0, 1.0, -112.0
        ]))
    );
}

#[test]
fn generator_global_in_out_omits_stage_outside_active_frames() {
    let comp: Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {
                "name": "Bg",
                "tool": "background",
                "place": [0.0, 0.0],
                "image": {"global_in": 5, "global_out": 10}
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [1.0, 0.0], "input": "Bg"}
        ]
    }))
    .unwrap();
    assert_eq!(
        composed(&comp, (64.0, 64.0), (4, 4.0), &[]),
        crate::place::Program::clear()
    );
    assert_eq!(
        composed(&comp, (64.0, 64.0), (11, 11.0), &[]),
        crate::place::Program::clear()
    );
    for frame in [5, 10] {
        let p = composed(&comp, (64.0, 64.0), (frame, frame as f64), &[]);
        assert!(p.stages.iter().any(|s| matches!(s.op, Op::Make(_, _))));
    }
}

#[test]
fn bitmap_mask_orders_input_picture_before_consumer_and_passes_register() {
    let comp: Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "Src", "tool": "background", "place": [0.0, 1.0], "top_left": [0.7, 0.0, 0.0, 1.0]},
            {"name": "Bm", "tool": "bitmap", "place": [1.0, 1.0], "input": "Src", "channel": "red"},
            {"name": "Noise", "tool": "fast_noise", "place": [2.0, 0.0], "detail_map": "Bm"},
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Noise"}
        ]
    }))
    .unwrap();
    let program = composed(&comp, (64.0, 64.0), (0, 0.0), &[]);
    let src_stage = program
        .stages
        .iter()
        .position(|s| matches!(s.op, Op::Make(ref m, _) if matches!(**m, crate::place::Making::Background(_))))
        .expect("src bg");
    let map_merge = program
        .stages
        .iter()
        .position(|s| matches!(&s.op, Op::Merge(m) if m.masks.shapes.iter().any(|sh| sh.bitmap.is_some())))
        .expect("bitmap merge");
    let noise_stage = program
        .stages
        .iter()
        .position(
            |s| matches!(s.op, Op::Make(ref m, _) if matches!(**m, crate::place::Making::Noise(_))),
        )
        .expect("noise");
    assert!(src_stage < map_merge && map_merge < noise_stage);
    let Op::Merge(m) = &program.stages[map_merge].op else {
        panic!("merge");
    };
    assert_eq!(
        m.masks.shapes[0].bitmap.unwrap().from,
        Some(program.stages[src_stage].to)
    );
}
