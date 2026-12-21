use vidcut_project::model::{
    Course, EdgeWipe, Motion, PictureTransition, PushPreset, SlidePreset, SmoothMode, SmoothProcess,
};

pub(crate) type Card = (&'static str, PictureTransition);

pub(crate) const GROUPS: [(&str, &[Card]); 3] = [
    (
        "Dissolve",
        &[
            ("Cross Dissolve", PictureTransition::Dissolve),
            (
                "Dip To Color Dissolve",
                PictureTransition::DipToColor { color: [0, 0, 0] },
            ),
            (
                "Smooth Cut",
                PictureTransition::SmoothCut {
                    mode: SmoothMode::Better,
                    process: SmoothProcess::Ai,
                    course: Course::PLAIN,
                },
            ),
        ],
    ),
    (
        "Wipe",
        &[(
            "Edge Wipe",
            PictureTransition::Wipe {
                wipe: EdgeWipe::PLAIN,
            },
        )],
    ),
    (
        "Motion",
        &[
            (
                "Push",
                PictureTransition::Push {
                    preset: PushPreset::Left,
                    motion: Motion::PLAIN,
                },
            ),
            (
                "Slide",
                PictureTransition::Slide {
                    preset: SlidePreset::LeftRight,
                    out: false,
                    motion: Motion::PLAIN,
                },
            ),
        ],
    ),
];
