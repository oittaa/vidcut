use serde::Serialize;

use super::{HdrMetadata, HdrValues, ManualHdr, MasteringPrimaries, VideoCodec, VideoSettings};
use crate::color_spaces::{BT709, BT2020, D65, P3};
use crate::error::{Error, Result};
use crate::model::{DolbyVision, Hdr, LightLevel, MasteringDisplay};
use crate::render::VideoPiece;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PieceMeta {
    pub hdr: Option<Hdr>,
    pub mastering: Option<MasteringDisplay>,
    pub light: Option<LightLevel>,
    pub hdr10plus: bool,
    pub dolby_vision: Option<DolbyVision>,
    pub measured: Measured,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Measured {
    #[default]
    No,
    Pending,
    Known(LightLevel),
    Failed,
}

enum Unknown {
    Pending,
    Missing(&'static str),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MetadataChoice {
    pub mode: HdrMetadata,
    pub mastering: Option<MasteringDisplay>,
    pub light: Option<LightLevel>,
    pub asked: HdrMetadata,
    pub values: HdrValues,
    pub why: Vec<String>,
}

const SDR_WHITE: u32 = 203;

pub const GRADED: &str = "Nothing from the sources: a grade or a LUT changes the light";

pub const GRADED_DROPS: [&str; 2] = [
    "No HDR10+: a grade or a LUT changes the light",
    "No Dolby Vision: a grade or a LUT changes the light",
];

pub const FROM_OUTPUT: &str = "MaxCLL and MaxFALL: measured on the output frames during the export";

pub const NOT_EMBEDDED: &str = "None: Embed HDR10 Metadata is off";

const SCENE_REFERRED: &str = "No mastering display or light levels: HLG is scene-referred";

fn output_primaries(out: Hdr) -> [[f64; 2]; 3] {
    match out {
        Hdr::Pq | Hdr::Hlg => BT2020,
    }
}

pub fn manual_mastering(m: &ManualHdr, out: Hdr) -> MasteringDisplay {
    MasteringDisplay {
        primaries: match m.primaries() {
            MasteringPrimaries::Output => output_primaries(out),
            MasteringPrimaries::P3 => P3,
        },
        white: D65,
        min_nits: m.min_nits(),
        max_nits: f64::from(m.max_nits()),
    }
}

pub fn manual_light(m: &ManualHdr) -> LightLevel {
    LightLevel {
        max_cll: m.max_cll(),
        max_fall: m.max_fall(),
    }
}

pub fn choose_manual(v: &VideoSettings) -> MetadataChoice {
    let mut choice = MetadataChoice {
        mode: HdrMetadata::None,
        mastering: None,
        light: None,
        asked: v.hdr_metadata,
        values: HdrValues::Manual,
        why: Vec::new(),
    };
    let Some(out) = v.hdr.transfer() else {
        choice.why.push("None: SDR carries no HDR metadata".into());
        return choice;
    };
    if !v.manual_hdr.embed {
        choice.why.push(NOT_EMBEDDED.into());
        return choice;
    }
    if out != Hdr::Pq {
        choice.why.push(SCENE_REFERRED.into());
        return choice;
    }
    let m = manual_mastering(&v.manual_hdr, out);
    let l = manual_light(&v.manual_hdr);
    let from = match v.manual_hdr.dolby_vision_display {
        Some(d) => d.label(),
        None => "manual",
    };
    choice.why.push(format!(
        "Mastering display: {} ({from})",
        describe_mastering(&m)
    ));
    choice.why.push(format!(
        "MaxCLL {}, MaxFALL {}: manual",
        l.max_cll, l.max_fall
    ));
    choice.mastering = Some(m);
    choice.light = Some(l);
    if v.manual_hdr.hdr10plus {
        if matches!(v.codec, VideoCodec::Hevc | VideoCodec::Av1) {
            choice.mode = HdrMetadata::Hdr10plus;
            choice
                .why
                .push("HDR10+: analyzed per shot on the output frames".into());
        } else {
            choice.mode = HdrMetadata::Static;
            choice.why.push("No HDR10+: it needs HEVC or AV1".into());
        }
    } else {
        choice.mode = HdrMetadata::Static;
    }
    choice
}

fn volume(m: &PieceMeta) -> (MasteringDisplay, bool) {
    let assumed = |primaries, min_nits, max_nits| MasteringDisplay {
        primaries,
        white: D65,
        min_nits,
        max_nits,
    };
    match (m.hdr, m.mastering) {
        (Some(Hdr::Pq), Some(given)) => (given, true),
        (Some(Hdr::Pq), None) => (assumed(BT2020, 0.0001, 1000.0), false),
        (Some(Hdr::Hlg), _) => (assumed(BT2020, 0.005, 1000.0), false),
        (None, _) => (assumed(BT709, 0.1, f64::from(SDR_WHITE)), false),
    }
}

fn same_xy(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
}

fn same_primaries(a: &[[f64; 2]; 3], b: &[[f64; 2]; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| same_xy(*x, *y))
}

fn area(p: &[[f64; 2]; 3]) -> f64 {
    let [a, b, c] = p;
    ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
}

fn inside(t: &[[f64; 2]; 3], q: [f64; 2]) -> bool {
    let sign =
        |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]) * (q[1] - a[1]) - (q[0] - a[0]) * (b[1] - a[1]);
    let d = [sign(t[0], t[1]), sign(t[1], t[2]), sign(t[2], t[0])];
    let eps = 1e-4;
    d.iter().all(|&x| x >= -eps) || d.iter().all(|&x| x <= eps)
}

fn widest(volumes: &[MasteringDisplay]) -> MasteringDisplay {
    let first = volumes[0];
    let primaries = if volumes
        .iter()
        .all(|v| same_primaries(&v.primaries, &first.primaries))
    {
        first.primaries
    } else {
        let biggest = volumes
            .iter()
            .max_by(|a, b| area(&a.primaries).total_cmp(&area(&b.primaries)))
            .expect("some");
        if volumes
            .iter()
            .flat_map(|v| v.primaries)
            .all(|q| inside(&biggest.primaries, q))
        {
            biggest.primaries
        } else {
            BT2020
        }
    };
    let white = if volumes.iter().all(|v| same_xy(v.white, first.white)) {
        first.white
    } else {
        D65
    };
    MasteringDisplay {
        primaries,
        white,
        min_nits: volumes
            .iter()
            .map(|v| v.min_nits)
            .fold(f64::INFINITY, f64::min),
        max_nits: volumes.iter().map(|v| v.max_nits).fold(0.0, f64::max),
    }
}

fn light_levels(
    metas: &[PieceMeta],
    measure_all: bool,
) -> std::result::Result<LightLevel, Unknown> {
    let mut out = LightLevel {
        max_cll: 0,
        max_fall: 0,
    };
    for m in metas {
        let measured = |none| match m.measured {
            Measured::Known(l) => Ok(l),
            Measured::Pending => Err(Unknown::Pending),
            Measured::No => Err(Unknown::Missing(none)),
            Measured::Failed => Err(Unknown::Missing("a picture couldn't be measured")),
        };
        let l = match (m.hdr, m.light) {
            _ if measure_all => measured("a picture wasn't measured")?,
            (Some(Hdr::Pq), Some(l)) => l,
            (Some(Hdr::Pq), None) => measured("a PQ source has none")?,
            (Some(Hdr::Hlg), _) => measured("HLG pictures have none")?,
            (None, _) => LightLevel {
                max_cll: SDR_WHITE,
                max_fall: SDR_WHITE,
            },
        };
        out.max_cll = out.max_cll.max(l.max_cll);
        out.max_fall = out.max_fall.max(l.max_fall);
    }
    Ok(out)
}

pub fn describe_mastering(m: &MasteringDisplay) -> String {
    let gamut = [(BT709, "BT.709"), (P3, "P3"), (BT2020, "BT.2020")]
        .iter()
        .find(|(p, _)| same_primaries(p, &m.primaries))
        .map_or("other primaries", |(_, n)| n);
    let white = if same_xy(m.white, D65) { " D65" } else { "" };
    format!(
        "{gamut}{white}, {}–{} cd/m²",
        trim(m.min_nits),
        trim(m.max_nits)
    )
}

fn trim(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn format_mastering(m: &MasteringDisplay) -> String {
    let c = |v: f64| (v * 50_000.0).round() as u64;
    let l = |v: f64| (v * 10_000.0).round() as u64;
    let [r, g, b] = m.primaries;
    format!(
        "G({},{})B({},{})R({},{})WP({},{})L({},{})",
        c(g[0]),
        c(g[1]),
        c(b[0]),
        c(b[1]),
        c(r[0]),
        c(r[1]),
        c(m.white[0]),
        c(m.white[1]),
        l(m.max_nits),
        l(m.min_nits)
    )
}

pub fn parse_mastering(s: &str) -> Result<MasteringDisplay> {
    let bad = || {
        Error::usage(format!(
            "mastering display {s:?}: write G(x,y)B(x,y)R(x,y)WP(x,y)L(max,min), \
             chromaticity in 1/50000 and luminance in 1/10000 cd/m²"
        ))
    };
    let mut rest = s.trim();
    let mut pair = |name: &str| -> Result<(f64, f64)> {
        let r = rest.strip_prefix(name).ok_or_else(bad)?;
        let r = r.strip_prefix('(').ok_or_else(bad)?;
        let (inner, after) = r.split_once(')').ok_or_else(bad)?;
        let (a, b) = inner.split_once(',').ok_or_else(bad)?;
        let n = |t: &str| t.trim().parse::<u64>().map_err(|_| bad());
        rest = after;
        Ok((n(a)? as f64, n(b)? as f64))
    };
    let g = pair("G")?;
    let b = pair("B")?;
    let r = pair("R")?;
    let wp = pair("WP")?;
    let l = pair("L")?;
    if !rest.trim().is_empty() || l.0 <= l.1 {
        return Err(bad());
    }
    let xy = |p: (f64, f64)| [p.0 / 50_000.0, p.1 / 50_000.0];
    Ok(MasteringDisplay {
        primaries: [xy(r), xy(g), xy(b)],
        white: xy(wp),
        min_nits: l.1 / 10_000.0,
        max_nits: l.0 / 10_000.0,
    })
}

pub const MEASURE: &str = "measure";

pub fn format_light(l: &LightLevel) -> String {
    format!("{},{}", l.max_cll, l.max_fall)
}

pub fn parse_light(s: &str) -> Result<LightLevel> {
    let bad = || {
        Error::usage(format!(
            "max_cll {s:?}: write MaxCLL,MaxFALL in cd/m², like 1000,400"
        ))
    };
    let (a, b) = s.split_once(',').ok_or_else(bad)?;
    let n = |t: &str| t.trim().parse::<u32>().map_err(|_| bad());
    let l = LightLevel {
        max_cll: n(a)?,
        max_fall: n(b)?,
    };
    if l.max_cll == 0 || l.max_fall > l.max_cll {
        return Err(bad());
    }
    Ok(l)
}

fn percent(n: i64, total: i64) -> String {
    let p = n as f64 * 100.0 / total.max(1) as f64;
    match p {
        p if p > 0.0 && p < 1.0 => "under 1%".into(),
        p if p < 100.0 && p > 99.0 => "over 99%".into(),
        p => format!("{p:.0}%"),
    }
}

const NO_METADATA: &str = "None: TIFF and OpenEXR hold no HDR metadata";

pub fn choose(
    v: &VideoSettings,
    video: &[VideoPiece],
    mut meta: impl FnMut(&VideoPiece) -> PieceMeta,
    dv_writer: bool,
) -> MetadataChoice {
    let asked = v.hdr_metadata;
    let out = v.hdr.transfer();
    let mut choice = MetadataChoice {
        mode: HdrMetadata::None,
        mastering: None,
        light: None,
        asked,
        values: HdrValues::Automatic,
        why: Vec::new(),
    };
    if asked == HdrMetadata::None {
        choice.why.push("None: asked for".into());
        return choice;
    }
    let Some(out) = out else {
        choice.why.push("None: SDR carries no HDR metadata".into());
        return choice;
    };
    if v.image_bits().is_some() {
        choice.why.push(NO_METADATA.into());
        return choice;
    }
    let shown: Vec<(i64, PieceMeta)> = video
        .iter()
        .flat_map(VideoPiece::layers)
        .filter_map(|(p, _)| match p {
            VideoPiece::Source { frames, .. } if *frames > 0 => Some((*frames, meta(p))),
            _ => None,
        })
        .collect();
    let total: i64 = shown.iter().map(|(n, _)| n).sum();
    let metas: Vec<PieceMeta> = shown.iter().map(|(_, m)| *m).collect();
    let black = video
        .iter()
        .map(|p| match p {
            VideoPiece::Black { frames, .. } | VideoPiece::Generated { frames, .. } => *frames,
            _ => 0,
        })
        .sum::<i64>();

    if out == Hdr::Pq {
        choice.mastering = match &v.mastering_display {
            Some(s) => {
                choice.why.push("Mastering display: given".into());
                parse_mastering(s).ok()
            }
            None if metas.is_empty() => None,
            None => {
                let volumes: Vec<(MasteringDisplay, bool)> = metas.iter().map(volume).collect();
                let all: Vec<MasteringDisplay> = volumes.iter().map(|(v, _)| *v).collect();
                let m = widest(&all);
                let assumed = volumes.iter().filter(|(_, given)| !given).count();
                let from = if assumed == 0 {
                    "from the sources".to_string()
                } else if metas
                    .iter()
                    .all(|m| m.hdr == Some(Hdr::Pq) && m.mastering.is_none())
                {
                    "the PQ sources say none: BT.2020 at 1000 cd/m², the peak vidcut's tone \
                     mapping assumes"
                        .to_string()
                } else {
                    "the widest of the sources (SDR at 203 cd/m², PQ without values at 1000)"
                        .to_string()
                };
                choice.why.push(format!(
                    "Mastering display: {} ({from})",
                    describe_mastering(&m)
                ));
                Some(m)
            }
        };
        let measure_all = v.max_cll.as_deref() == Some(MEASURE);
        choice.light = match &v.max_cll {
            Some(s) if !measure_all => {
                choice.why.push("Light levels: given".into());
                parse_light(s).ok()
            }
            _ if metas.is_empty() => None,
            _ => match light_levels(&metas, measure_all) {
                Ok(l) => {
                    let measured = |m: &PieceMeta| matches!(m.measured, Measured::Known(_));
                    let from = if metas.iter().all(measured) {
                        "measured"
                    } else if metas.iter().any(measured) {
                        "the highest of the sources, measured where they say none"
                    } else {
                        "the highest of the sources"
                    };
                    choice.why.push(format!(
                        "MaxCLL {}, MaxFALL {}: {from}",
                        l.max_cll, l.max_fall
                    ));
                    Some(l)
                }
                Err(Unknown::Pending) => {
                    choice
                        .why
                        .push("MaxCLL and MaxFALL: measured when the export starts".into());
                    None
                }
                Err(Unknown::Missing(why)) => {
                    choice.why.push(format!("No light levels: {why}"));
                    None
                }
            },
        };
    } else {
        choice.why.push(SCENE_REFERRED.into());
    }

    let auto = asked == HdrMetadata::Auto;
    let kept_as_is = |m: &PieceMeta| m.hdr == Some(out);
    let mut hdr10plus = false;
    if auto || asked.hdr10plus() {
        let with: i64 = shown
            .iter()
            .filter(|(_, m)| m.hdr10plus && kept_as_is(m))
            .map(|(n, _)| n)
            .sum();
        if out != Hdr::Pq {
            if asked.hdr10plus() || with > 0 {
                choice.why.push("No HDR10+: it needs PQ".into());
            }
        } else if with > 0 || asked.hdr10plus() {
            hdr10plus = true;
            let all = total + black;
            choice.why.push(if with == 0 {
                "HDR10+: made from each frame's measured light".into()
            } else if with < all {
                format!(
                    "HDR10+: kept, and made from the measured light of the {} without it",
                    percent(all - with, all)
                )
            } else {
                "HDR10+: kept, every source has it".into()
            });
        }
    }
    let mut dolby_vision = false;
    if auto || asked.dolby_vision() {
        let usable = |d: DolbyVision| {
            matches!(
                (d.profile, d.compatibility, out),
                (5, 0, Hdr::Pq) | (7, 6, Hdr::Pq) | (8 | 10, 1, Hdr::Pq) | (8 | 10, 4, Hdr::Hlg)
            )
        };
        let has_usable = |m: &PieceMeta| {
            m.dolby_vision
                .is_some_and(|d| usable(d) && (d.profile == 5 || kept_as_is(m)))
        };
        let with: i64 = shown
            .iter()
            .filter(|(_, m)| has_usable(m))
            .map(|(n, _)| n)
            .sum();
        let any_dv = metas.iter().find_map(|m| m.dolby_vision);
        let all = total + black;
        let out_profile = if v.codec == VideoCodec::Av1 { 10 } else { 8 };
        let out_compat = if out == Hdr::Hlg { 4 } else { 1 };
        let why = if !matches!(v.codec, VideoCodec::Hevc | VideoCodec::Av1) {
            (asked.dolby_vision() || any_dv.is_some()).then(|| "it needs HEVC or AV1".to_string())
        } else if !dv_writer {
            (asked.dolby_vision() || with > 0).then(|| "the encoder writes none".to_string())
        } else if with > 0 || asked.dolby_vision() {
            dolby_vision = true;
            choice.why.push(if with == 0 {
                format!(
                    "Dolby Vision: made (profile {out_profile}.{out_compat}) from each frame's \
                     measured light"
                )
            } else if with < all {
                format!(
                    "Dolby Vision: kept (profile {out_profile}.{out_compat}), and made from the \
                     measured light of the {} without it",
                    percent(all - with, all)
                )
            } else {
                format!(
                    "Dolby Vision: kept (profile {out_profile}.{out_compat}), every picture has it"
                )
            });
            None
        } else {
            any_dv.map(|d| {
                format!(
                    "profile {}.{} can't be kept in {} output",
                    d.profile,
                    d.compatibility,
                    if out == Hdr::Pq { "PQ" } else { "HLG" }
                )
            })
        };
        if let Some(why) = why {
            choice.why.push(format!("No Dolby Vision: {why}"));
        }
    }

    let has_static = choice.mastering.is_some() || choice.light.is_some();
    choice.mode = match (hdr10plus, dolby_vision) {
        (true, true) => HdrMetadata::All,
        (true, false) => HdrMetadata::Hdr10plus,
        (false, true) => HdrMetadata::DolbyVision,
        (false, false) if has_static => HdrMetadata::Static,
        (false, false) => HdrMetadata::None,
    };
    choice
}

pub fn choose_graded(v: &VideoSettings) -> MetadataChoice {
    let asked = v.hdr_metadata;
    let mut choice = MetadataChoice {
        mode: HdrMetadata::None,
        mastering: None,
        light: None,
        asked,
        values: HdrValues::Automatic,
        why: Vec::new(),
    };
    if asked == HdrMetadata::None {
        choice.why.push("None: asked for".into());
        return choice;
    }
    let Some(out) = v.hdr.transfer() else {
        choice.why.push("None: SDR carries no HDR metadata".into());
        return choice;
    };
    if v.image_bits().is_some() {
        choice.why.push(NO_METADATA.into());
        return choice;
    }
    choice.why.push(GRADED.into());
    for (asked, line) in [asked.hdr10plus(), asked.dolby_vision()]
        .into_iter()
        .zip(GRADED_DROPS)
    {
        if asked {
            choice.why.push(line.into());
        }
    }
    let mut measured = false;
    if out == Hdr::Pq {
        if let Some(s) = &v.mastering_display {
            choice.why.push("Mastering display: given".into());
            choice.mastering = parse_mastering(s).ok();
        }
        match v.max_cll.as_deref().filter(|s| *s != MEASURE) {
            Some(s) => {
                choice.why.push("Light levels: given".into());
                choice.light = parse_light(s).ok();
            }
            None => {
                choice.why.push(FROM_OUTPUT.into());
                measured = true;
            }
        }
    }
    if measured || choice.mastering.is_some() || choice.light.is_some() {
        choice.mode = HdrMetadata::Static;
    }
    choice
}

impl MetadataChoice {
    pub fn measured(&mut self, light: Option<LightLevel>) {
        let said = match light {
            Some(l) => format!(
                "MaxCLL {}, MaxFALL {}: measured on the output frames",
                l.max_cll, l.max_fall
            ),
            None => "No light levels: the output frames couldn't be measured".into(),
        };
        match self.why.iter_mut().find(|w| *w == FROM_OUTPUT) {
            Some(w) => *w = said,
            None => self.why.push(said),
        }
        self.light = light;
        if self.mastering.is_none() && light.is_none() {
            self.mode = HdrMetadata::None;
        }
    }

    pub fn apply(&self, v: &mut VideoSettings) {
        v.hdr_metadata = self.mode;
        v.mastering_display = self.mastering.as_ref().map(format_mastering);
        v.max_cll = self.light.as_ref().map(format_light);
        v.hdr_values = HdrValues::Automatic;
        v.manual_hdr = ManualHdr::default();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::export::{HdrMode, builtin_presets};

    fn piece(frames: i64, media: &str) -> VideoPiece {
        VideoPiece::Source {
            pace: Default::default(),
            media: media.into(),
            path: PathBuf::from(format!("/{media}.mkv")),
            origin: 0.0,
            source_frame: 0,
            phase: 0.0,
            per_frame: crate::time::Rational::ONE,
            frames,
            image: None,
            color_space: Default::default(),
            alpha_mode: Default::default(),
            upscale: Default::default(),
            retime: crate::model::Retime::Nearest,
            placed: Vec::new(),
            cache: Default::default(),
            excluded: false,
            made: None,
            input_lut: None,
            camera_raw: None,
        }
    }

    fn settings(hdr: HdrMode, asked: HdrMetadata) -> VideoSettings {
        let mut v = builtin_presets()
            .into_iter()
            .find(|p| p.name == "h265-master")
            .unwrap()
            .settings
            .video
            .unwrap();
        v.hdr = hdr;
        v.hdr_metadata = asked;
        v
    }

    fn pq(max: f64, light: Option<(u32, u32)>) -> PieceMeta {
        PieceMeta {
            hdr: Some(Hdr::Pq),
            mastering: Some(MasteringDisplay {
                primaries: P3,
                white: D65,
                min_nits: 0.0001,
                max_nits: max,
            }),
            light: light.map(|(max_cll, max_fall)| LightLevel { max_cll, max_fall }),
            ..PieceMeta::default()
        }
    }

    fn run(v: &VideoSettings, pieces: &[(i64, PieceMeta)], dv_writer: bool) -> MetadataChoice {
        let video: Vec<VideoPiece> = pieces
            .iter()
            .enumerate()
            .map(|(i, (n, _))| piece(*n, &format!("m{i}")))
            .collect();
        choose(
            v,
            &video,
            |p| {
                let VideoPiece::Source { media, .. } = p else {
                    unreachable!()
                };
                pieces[media[1..].parse::<usize>().unwrap()].1
            },
            dv_writer,
        )
    }

    #[test]
    fn sparse_and_leading_black_frames_synthesize_dolby_vision() {
        let v = settings(HdrMode::Pq, HdrMetadata::Auto);
        let mut dv = pq(1000.0, Some((1000, 400)));
        dv.dolby_vision = Some(DolbyVision {
            profile: 8,
            compatibility: 1,
        });
        dv.hdr10plus = true;
        let video = vec![piece(30, "m0"), VideoPiece::black(10)];
        let c = choose(&v, &video, |_| dv, true);
        assert_eq!(c.mode, HdrMetadata::All, "{:?}", c.why);
        let video = vec![VideoPiece::black(10), piece(30, "m0")];
        let c = choose(&v, &video, |_| dv, true);
        assert_eq!(c.mode, HdrMetadata::All, "{:?}", c.why);
        assert!(
            c.why.iter().any(|w| w
                == "Dolby Vision: kept (profile 8.1), and made from the measured light of the \
                    25% without it"),
            "{:?}",
            c.why
        );
        let plain = pq(1000.0, Some((1000, 400)));
        let mixed = run(&v, &[(10, dv), (30, plain)], true);
        assert_eq!(mixed.mode, HdrMetadata::All, "{:?}", mixed.why);
        assert!(
            mixed.why.iter().any(|w| w.contains("75% without it")),
            "{:?}",
            mixed.why
        );
    }

    #[test]
    fn profiles_five_and_seven_are_usable_in_pq_output() {
        let v = settings(HdrMode::Pq, HdrMetadata::Auto);
        let p5 = PieceMeta {
            dolby_vision: Some(DolbyVision {
                profile: 5,
                compatibility: 0,
            }),
            ..pq(1000.0, Some((1000, 400)))
        };
        let c5 = run(&v, &[(10, p5)], true);
        assert_eq!(c5.mode, HdrMetadata::DolbyVision, "{:?}", c5.why);
        let p7 = PieceMeta {
            dolby_vision: Some(DolbyVision {
                profile: 7,
                compatibility: 6,
            }),
            ..pq(1000.0, Some((1000, 400)))
        };
        let c7 = run(&v, &[(10, p7)], true);
        assert_eq!(c7.mode, HdrMetadata::DolbyVision, "{:?}", c7.why);
    }

    #[test]
    fn manual_dolby_vision_display_and_hdr10plus_presets_apply() {
        use crate::export::DolbyVisionDisplay as D;

        let mut v = manual(true, None);
        v.manual_hdr.dolby_vision_display = Some(D::P3_4000);
        v.manual_hdr.hdr10plus = true;
        let c = choose_manual(&v);
        assert_eq!(c.mode, HdrMetadata::Hdr10plus, "{:?}", c.why);
        let m = c.mastering.unwrap();
        assert_eq!((m.primaries, m.max_nits, m.min_nits), (P3, 4000.0, 0.005));

        v.manual_hdr.dolby_vision_display = Some(D::Bt2020_1000);
        v.codec = VideoCodec::Prores;
        let c = choose_manual(&v);
        assert_eq!(c.mode, HdrMetadata::Static, "{:?}", c.why);
        let m = c.mastering.unwrap();
        assert_eq!(
            (m.primaries, m.max_nits, m.min_nits),
            (BT2020, 1000.0, 0.0001)
        );
    }

    #[test]
    fn mixed_sources_give_the_widest_volume() {
        let v = settings(HdrMode::Pq, HdrMetadata::Auto);
        let mut wide = pq(4000.0, Some((3000, 500)));
        wide.mastering.as_mut().unwrap().primaries = BT2020;
        let sdr = PieceMeta::default();
        let c = run(
            &v,
            &[(10, pq(1000.0, Some((900, 300)))), (10, wide), (10, sdr)],
            false,
        );
        let m = c.mastering.unwrap();
        assert_eq!(m.primaries, BT2020, "BT.2020 holds P3 and BT.709");
        assert_eq!((m.min_nits, m.max_nits), (0.0001, 4000.0));
        assert_eq!(
            c.light,
            Some(LightLevel {
                max_cll: 3000,
                max_fall: 500
            })
        );
        let c = run(&v, &[(10, pq(1000.0, Some((150, 100)))), (10, sdr)], false);
        assert_eq!(c.mastering.unwrap().primaries, P3);
        assert_eq!(
            c.light,
            Some(LightLevel {
                max_cll: 203,
                max_fall: 203
            })
        );
    }

    #[test]
    fn unknown_values_are_assumed_or_left_out() {
        let v = settings(HdrMode::Pq, HdrMetadata::Auto);
        let bare = PieceMeta {
            hdr: Some(Hdr::Pq),
            ..PieceMeta::default()
        };
        let c = run(&v, &[(10, bare)], false);
        let m = c.mastering.unwrap();
        assert_eq!((m.primaries, m.max_nits), (BT2020, 1000.0));
        assert_eq!(c.light, None, "{:?}", c.why);
        assert!(c.why[1].contains("a PQ source has none"), "{:?}", c.why);
        let mut given = v.clone();
        given.max_cll = Some("500,100".into());
        let c = run(&given, &[(10, bare)], false);
        assert_eq!(
            c.light,
            Some(LightLevel {
                max_cll: 500,
                max_fall: 100
            })
        );
    }

    fn manual(embed: bool, primaries: Option<MasteringPrimaries>) -> VideoSettings {
        let mut v = settings(HdrMode::Pq, HdrMetadata::Auto);
        v.hdr_values = HdrValues::Manual;
        v.manual_hdr = ManualHdr {
            embed,
            primaries,
            ..ManualHdr::default()
        };
        v
    }

    #[test]
    fn manual_values_default_to_a_4000_nit_display_and_1000_400() {
        let mut v = manual(true, None);
        let c = choose_manual(&v);
        assert_eq!(c.mode, HdrMetadata::Static);
        c.apply(&mut v);
        assert_eq!(
            v.mastering_display.as_deref(),
            Some("G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(40000000,1)")
        );
        assert_eq!(v.max_cll.as_deref(), Some("1000,400"));
    }

    #[test]
    fn manual_primaries_follow_the_output_colors() {
        let output = choose_manual(&manual(true, None)).mastering.unwrap();
        assert_eq!(output.primaries, BT2020);
        let p3 = choose_manual(&manual(true, Some(MasteringPrimaries::P3)));
        assert_eq!(
            format_mastering(&p3.mastering.unwrap()),
            "G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(40000000,1)"
        );
    }

    #[test]
    fn manual_values_write_nothing_with_embed_off() {
        let mut v = manual(false, None);
        let c = choose_manual(&v);
        assert_eq!(c.why, [NOT_EMBEDDED]);
        c.apply(&mut v);
        assert_eq!(
            (v.hdr_metadata, v.mastering_display, v.max_cll),
            (HdrMetadata::None, None, None)
        );
    }

    #[test]
    fn hlg_sdr_and_none_get_no_static_values() {
        let hlg = PieceMeta {
            hdr: Some(Hdr::Hlg),
            ..PieceMeta::default()
        };
        let c = run(
            &settings(HdrMode::Hlg, HdrMetadata::Auto),
            &[(10, hlg)],
            false,
        );
        assert_eq!(
            (c.mode, c.mastering, c.light),
            (HdrMetadata::None, None, None)
        );
        let c = run(
            &settings(HdrMode::Sdr, HdrMetadata::Auto),
            &[(10, pq(1000.0, None))],
            false,
        );
        assert_eq!(c.mode, HdrMetadata::None);
        let c = run(
            &settings(HdrMode::Pq, HdrMetadata::None),
            &[(10, pq(1000.0, None))],
            false,
        );
        assert_eq!((c.mode, c.mastering), (HdrMetadata::None, None));
    }
}
