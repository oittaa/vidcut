use vidcut_commands::{
    ClipRef, GradeKeysTarget, GradeMaskTarget, GradeTargets, GradeTimelineTarget, OneOrMany,
};
use vidcut_project::lookup::grade::GradeOf;

pub(crate) fn grade_targets(of: &GradeOf) -> GradeTargets {
    match of {
        GradeOf::Clip(id, layer) => GradeTargets {
            clips: Some(OneOrMany::One(ClipRef::Id(*id))),
            layer: (*layer > 1).then_some(*layer),
            group: None,
            timeline: false,
        },
        GradeOf::Group(id, side) => GradeTargets {
            clips: Some(OneOrMany::One(ClipRef::Id(*id))),
            layer: None,
            group: Some(*side),
            timeline: false,
        },
        GradeOf::Timeline => GradeTargets {
            timeline: true,
            ..Default::default()
        },
    }
}

pub(crate) fn grade_timeline_target(of: &GradeOf) -> Option<GradeTimelineTarget> {
    match of {
        GradeOf::Clip(id, layer) => Some(GradeTimelineTarget {
            clip: Some(ClipRef::Id(*id)),
            layer: (*layer > 1).then_some(*layer),
            timeline: false,
        }),
        GradeOf::Group(..) => None,
        GradeOf::Timeline => Some(GradeTimelineTarget {
            timeline: true,
            ..Default::default()
        }),
    }
}

pub(crate) fn grade_keys_target(of: &GradeOf) -> Option<GradeKeysTarget> {
    match of {
        GradeOf::Clip(id, layer) => Some(GradeKeysTarget {
            clip: Some(ClipRef::Id(*id)),
            layer: (*layer > 1).then_some(*layer),
            ..Default::default()
        }),
        GradeOf::Group(..) => None,
        GradeOf::Timeline => Some(GradeKeysTarget {
            timeline: true,
            ..Default::default()
        }),
    }
}

pub(crate) fn grade_mask_target(of: &GradeOf, node: u32) -> Option<GradeMaskTarget> {
    match of {
        GradeOf::Clip(id, layer) => Some(GradeMaskTarget {
            clip: Some(ClipRef::Id(*id)),
            layer: (*layer > 1).then_some(*layer),
            node: Some(node),
        }),
        GradeOf::Group(..) | GradeOf::Timeline => None,
    }
}
