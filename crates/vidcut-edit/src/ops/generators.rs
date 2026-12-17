use vidcut_base::error::{Error, Result};
use vidcut_commands::GeneratorSettings;
use vidcut_project::generators::{Axis, checked_center, name};
use vidcut_project::keyframes::put_value;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, ClipSource, Generator, GeneratorKind, Gradient, Project, TrackSlot,
};

use super::titles::add_block;
use vidcut_project::lookup::subtitles::checked_color;
use vidcut_project::lookup::{locate, unlocked};

const GRADIENT_TAKES: [&str; 6] = [
    "center_x",
    "center_y",
    "upper_left",
    "upper_right",
    "lower_left",
    "lower_right",
];

fn rgb_of(color: &str) -> Result<[u8; 3]> {
    let shown = checked_color(Some(color), "generator")?.unwrap_or_default();
    vidcut_project::cue_text::rgb(&shown).ok_or_else(|| Error::invalid("a color is #rrggbb"))
}

fn refuse(given: &GeneratorSettings, kind: &str, takes: &[&str]) -> Result<()> {
    for (name, there) in given.named() {
        if there && !takes.contains(&name) {
            return Err(Error::invalid(format!("{kind} has no `{name}`")));
        }
    }
    Ok(())
}

fn put_color(slot: &mut [u8; 3], color: Option<&str>) -> Result<()> {
    if let Some(color) = color {
        *slot = rgb_of(color)?;
    }
    Ok(())
}

fn put_center(g: &mut Gradient, axis: Axis, value: f64, frame: Option<i64>) -> Result<()> {
    let value = checked_center(value)?;
    if g.keys(axis).is_empty() {
        *g.plain_mut(axis) = value;
        return Ok(());
    }
    let frame = frame
        .ok_or_else(|| Error::usage("the center has keyframes: give `at` for the keyframe"))?;
    put_value(g.keys_mut(axis), frame, value);
    Ok(())
}

fn put_gradient(g: &mut Gradient, s: &GeneratorSettings, frame: Option<i64>) -> Result<()> {
    refuse(s, Generator::FOUR_COLOR_GRADIENT, &GRADIENT_TAKES)?;
    put_color(&mut g.upper_left, s.upper_left.as_deref())?;
    put_color(&mut g.upper_right, s.upper_right.as_deref())?;
    put_color(&mut g.lower_left, s.lower_left.as_deref())?;
    put_color(&mut g.lower_right, s.lower_right.as_deref())?;
    for (axis, value) in [(Axis::X, s.center_x), (Axis::Y, s.center_y)] {
        if let Some(v) = value {
            put_center(g, axis, v, frame)?;
        }
    }
    Ok(())
}

pub fn made(kind: GeneratorKind, s: &GeneratorSettings) -> Result<Generator> {
    let plain = |g: Generator| {
        refuse(s, name(&g), &[])?;
        Ok(g)
    };
    match kind {
        GeneratorKind::SolidColor => {
            refuse(s, Generator::SOLID_COLOR, &["color"])?;
            Ok(Generator::SolidColor {
                color: s.color.as_deref().map_or(Ok([0, 0, 0]), rgb_of)?,
            })
        }
        GeneratorKind::FourColorGradient => {
            let mut g = Gradient::default();
            put_gradient(&mut g, s, None)?;
            Ok(Generator::FourColorGradient(g))
        }
        GeneratorKind::TenStep => plain(Generator::TenStep),
        GeneratorKind::HundredMvSteps => plain(Generator::HundredMvSteps),
        GeneratorKind::GreyScale => plain(Generator::GreyScale),
        GeneratorKind::YcbcrRamp => plain(Generator::YcbcrRamp),
        GeneratorKind::EbuColorBar => {
            refuse(s, Generator::EBU_COLOR_BAR, &["level"])?;
            Ok(Generator::EbuColorBar {
                level: s.level.unwrap_or_default(),
            })
        }
        GeneratorKind::SmpteColorBar => plain(Generator::SmpteColorBar),
        GeneratorKind::Bt2111HlgNarrow => plain(Generator::Bt2111HlgNarrow),
        GeneratorKind::Bt2111PqFull => plain(Generator::Bt2111PqFull),
        GeneratorKind::Bt2111PqNarrow => plain(Generator::Bt2111PqNarrow),
        GeneratorKind::Window => plain(Generator::Window),
    }
}

pub fn source_of(kind: Option<GeneratorKind>, s: &GeneratorSettings) -> Result<Option<Generator>> {
    match kind {
        Some(kind) => made(kind, s).map(Some),
        None => match s.named().into_iter().find(|(_, there)| *there) {
            Some((name, _)) => Err(Error::usage(format!("`{name}` goes with `generator`"))),
            None => Ok(None),
        },
    }
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    track: Option<TrackSlot>,
    start: i64,
    duration: i64,
    generator: Generator,
    gap: bool,
) -> Result<(ClipId, String)> {
    add_block(
        p,
        sheet_id,
        "a generator",
        track,
        (start, duration, gap),
        ClipSource::Generator(generator),
    )
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    s: &GeneratorSettings,
    at: Option<i64>,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let frame = at.map(|t| c.view().content_at(t));
    match &mut c.source {
        ClipSource::Generator(Generator::SolidColor { color }) => {
            refuse(s, Generator::SOLID_COLOR, &["color"])?;
            put_color(color, s.color.as_deref())
        }
        ClipSource::Generator(Generator::FourColorGradient(g)) => {
            let mut next = g.clone();
            put_gradient(&mut next, s, frame)?;
            *g = next;
            Ok(())
        }
        ClipSource::Generator(Generator::EbuColorBar { level }) => {
            refuse(s, Generator::EBU_COLOR_BAR, &["level"])?;
            if let Some(given) = s.level {
                *level = given;
            }
            Ok(())
        }
        ClipSource::Generator(Generator::Carried { .. }) => Err(Error::invalid(format!(
            "{id} is a block from another editor's file, which plays as a gap"
        ))),
        ClipSource::Generator(other) => refuse(s, name(other), &[]),
        _ => Err(Error::invalid(format!("{id} is not a generator"))),
    }
}
