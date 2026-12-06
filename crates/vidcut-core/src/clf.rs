use roxmltree::{Document, Node, ParsingOptions};

use crate::cube::{
    AscCdl, CdlStyle, Cube, Exponent, ExponentStyle, Log, LogChannel, LogStyle, Lut3DInterp,
    Matrix, Range, Step, Table, Table3D,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BitDepth {
    I8,
    I10,
    I12,
    I16,
    F16,
    F32,
}

impl BitDepth {
    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "8i" => Some(Self::I8),
            "10i" => Some(Self::I10),
            "12i" => Some(Self::I12),
            "16i" => Some(Self::I16),
            "16f" => Some(Self::F16),
            "32f" => Some(Self::F32),
            _ => None,
        }
    }

    fn scale(self) -> f64 {
        match self {
            Self::I8 => 255.0,
            Self::I10 => 1023.0,
            Self::I12 => 4095.0,
            Self::I16 => 65535.0,
            Self::F16 | Self::F32 => 1.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::I8 => "8i",
            Self::I10 => "10i",
            Self::I12 => "12i",
            Self::I16 => "16i",
            Self::F16 => "16f",
            Self::F32 => "32f",
        }
    }
}

pub fn parse(bytes: &[u8]) -> Result<Cube, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("invalid UTF-8: {e}"))?;
    let text = text.trim_start_matches('\u{feff}');
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            ..Default::default()
        },
    )
    .map_err(|e| format!("invalid XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ProcessList" {
        return Err(format!(
            "root element is <{}>, expected <ProcessList>",
            root.tag_name().name()
        ));
    }
    let mut steps = Vec::new();
    let mut prev_out: Option<BitDepth> = None;
    for child in root.children().filter(|n| n.is_element()) {
        let name = child.tag_name().name();
        if matches!(
            name,
            "Description" | "InputDescriptor" | "OutputDescriptor" | "Info" | "Id"
        ) {
            continue;
        }
        let step_num = steps.len() + 1;
        let in_bd = bit_depth(child, "inBitDepth", step_num, name)?;
        let out_bd = bit_depth(child, "outBitDepth", step_num, name)?;
        if let Some(prev) = prev_out
            && prev != in_bd
        {
            return Err(format!(
                "step {step_num} ({name}): inBitDepth {} does not match previous outBitDepth {}",
                in_bd.label(),
                prev.label()
            ));
        }
        let step = match name {
            "Matrix" => parse_matrix(child, in_bd, out_bd)?,
            "Range" => parse_range(child, in_bd, out_bd)?,
            "ASC_CDL" => parse_cdl(child)?,
            "LUT1D" => parse_lut1d(child, in_bd, out_bd)?,
            "LUT3D" => parse_lut3d(child, out_bd)?,
            "Log" => parse_log(child)?,
            "Exponent" => parse_exponent(child)?,
            other => {
                return Err(format!("step {step_num}: unsupported CLF node <{other}>"));
            }
        };
        steps.push(step);
        prev_out = Some(out_bd);
    }
    if steps.is_empty() {
        return Err("ProcessList has no operations".into());
    }
    Ok(Cube { steps })
}

fn bit_depth(node: Node, attr: &str, step: usize, name: &str) -> Result<BitDepth, String> {
    let raw = node
        .attribute(attr)
        .ok_or_else(|| format!("step {step} ({name}): missing {attr}"))?;
    BitDepth::parse(raw).ok_or_else(|| format!("step {step} ({name}): unknown {attr} \"{raw}\""))
}

fn child_named<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn parse_f64(word: &str, what: &str) -> Result<f64, String> {
    word.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{what}: invalid number \"{word}\""))
}

fn to_f32(v: f64, what: &str) -> Result<f32, String> {
    let f = v as f32;
    if !f.is_finite() {
        return Err(format!("{what}: value out of 32-bit float range"));
    }
    Ok(f)
}

fn parse_f64_list(text: &str, what: &str) -> Result<Vec<f64>, String> {
    text.split_whitespace()
        .map(|w| parse_f64(w, what))
        .collect()
}

fn parse_dim(node: Node, what: &str) -> Result<Vec<usize>, String> {
    let raw = node
        .attribute("dim")
        .ok_or_else(|| format!("{what}: Array is missing dim"))?;
    let dims: Result<Vec<usize>, _> = raw
        .split_whitespace()
        .map(|w| {
            w.parse::<usize>()
                .map_err(|_| format!("{what}: invalid dim \"{raw}\""))
        })
        .collect();
    dims
}

fn array_text(node: Node) -> String {
    let mut out = String::new();
    for child in node.children() {
        if let Some(t) = child.text() {
            out.push_str(t);
            out.push(' ');
        }
    }
    out
}

fn parse_bool(node: Node, attr: &str, what: &str) -> Result<bool, String> {
    match node.attribute(attr).map(str::trim) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(other) => Err(format!("{what}: invalid {attr} \"{other}\"")),
    }
}

fn parse_matrix(node: Node, in_bd: BitDepth, out_bd: BitDepth) -> Result<Step, String> {
    let arr = child_named(node, "Array").ok_or("Matrix: missing <Array>")?;
    let dims = parse_dim(arr, "Matrix")?;
    let cols = match dims.as_slice() {
        [3, 3] | [3, 3, 3] => 3usize,
        [3, 4] | [3, 4, 3] => 4usize,
        _ => return Err(format!("Matrix: unsupported dim {:?}", dims)),
    };
    let text = array_text(arr);
    let nums = parse_f64_list(&text, "Matrix")?;
    let expected = 3 * cols;
    if nums.len() != expected {
        return Err(format!(
            "Matrix: has {} values, expected {expected}",
            nums.len()
        ));
    }
    let scale = in_bd.scale() / out_bd.scale();
    let out_scale = out_bd.scale();
    let mut rows = [[0.0f32; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            rows[r][c] = to_f32(nums[r * cols + c] * scale, "Matrix")?;
        }
        if cols == 4 {
            rows[r][3] = to_f32(nums[r * cols + 3] / out_scale, "Matrix")?;
        }
    }
    Ok(Step::Matrix(Matrix { rows }))
}

fn child_f64(node: Node, name: &str, what: &str) -> Result<Option<f64>, String> {
    let Some(ch) = child_named(node, name) else {
        return Ok(None);
    };
    let text = array_text(ch);
    let nums = parse_f64_list(&text, what)?;
    if nums.len() != 1 {
        return Err(format!("{what}: <{name}> needs one number"));
    }
    Ok(Some(nums[0]))
}

fn parse_range(node: Node, in_bd: BitDepth, out_bd: BitDepth) -> Result<Step, String> {
    let clamp = match node.attribute("style").map(str::trim) {
        None | Some("Clamp") => true,
        Some("noClamp") => false,
        Some(other) => return Err(format!("Range: unsupported style \"{other}\"")),
    };
    let min_in = child_f64(node, "minInValue", "Range")?;
    let max_in = child_f64(node, "maxInValue", "Range")?;
    let min_out = child_f64(node, "minOutValue", "Range")?;
    let max_out = child_f64(node, "maxOutValue", "Range")?;
    let s_in = in_bd.scale();
    let s_out = out_bd.scale();
    let min_pair = match (min_in, min_out) {
        (Some(i), Some(o)) => Some((i / s_in, o / s_out)),
        (None, None) => None,
        _ => return Err("Range: minInValue and minOutValue must appear together".into()),
    };
    let max_pair = match (max_in, max_out) {
        (Some(i), Some(o)) => Some((i / s_in, o / s_out)),
        (None, None) => None,
        _ => return Err("Range: maxInValue and maxOutValue must appear together".into()),
    };
    if !clamp && (min_pair.is_none() || max_pair.is_none()) {
        return Err("Range: style=\"noClamp\" requires min and max values".into());
    }
    let range = match (min_pair, max_pair) {
        (Some((mi, mo)), Some((xi, xo))) => {
            if xi <= mi {
                return Err("Range: maxInValue must be above minInValue".into());
            }
            if xo < mo {
                return Err("Range: maxOutValue must be at least minOutValue".into());
            }
            let scale_f64 = (xo - mo) / (xi - mi);
            let offset_f64 = mo - mi * scale_f64;
            let lo = to_f32(mo, "Range")?;
            let hi = to_f32(xo, "Range")?;
            Range {
                scale: to_f32(scale_f64, "Range")?,
                offset: to_f32(offset_f64, "Range")?,
                min: clamp.then_some(lo),
                max: clamp.then_some(hi),
            }
        }
        (Some((mi, mo)), None) => Range {
            scale: 1.0,
            offset: to_f32(mo - mi, "Range")?,
            min: Some(to_f32(mo, "Range")?),
            max: None,
        },
        (None, Some((xi, xo))) => Range {
            scale: 1.0,
            offset: to_f32(xo - xi, "Range")?,
            min: None,
            max: Some(to_f32(xo, "Range")?),
        },
        (None, None) => Range {
            scale: 1.0,
            offset: 0.0,
            min: None,
            max: None,
        },
    };
    Ok(Step::Range(range))
}

fn child_vec3(node: Node, name: &str, what: &str) -> Result<Option<[f32; 3]>, String> {
    let Some(ch) = child_named(node, name) else {
        return Ok(None);
    };
    let text = array_text(ch);
    let nums = parse_f64_list(&text, what)?;
    if nums.len() != 3 {
        return Err(format!("{what}: <{name}> needs three numbers"));
    }
    Ok(Some([
        to_f32(nums[0], what)?,
        to_f32(nums[1], what)?,
        to_f32(nums[2], what)?,
    ]))
}

fn parse_cdl(node: Node) -> Result<Step, String> {
    let style = match node.attribute("style").map(str::trim) {
        None | Some("Fwd") => CdlStyle::Fwd,
        Some("Rev") => CdlStyle::Rev,
        Some("FwdNoClamp") => CdlStyle::FwdNoClamp,
        Some("RevNoClamp") => CdlStyle::RevNoClamp,
        Some(other) => return Err(format!("ASC_CDL: unsupported style \"{other}\"")),
    };
    let mut slope = [1.0f32; 3];
    let mut offset = [0.0f32; 3];
    let mut power = [1.0f32; 3];
    let mut saturation = 1.0f32;
    if let Some(sop) = child_named(node, "SOPNode") {
        if let Some(v) = child_vec3(sop, "Slope", "ASC_CDL")? {
            slope = v;
        }
        if let Some(v) = child_vec3(sop, "Offset", "ASC_CDL")? {
            offset = v;
        }
        if let Some(v) = child_vec3(sop, "Power", "ASC_CDL")? {
            power = v;
        }
    }
    if let Some(sat) = child_named(node, "SatNode")
        && let Some(v) = child_f64(sat, "Saturation", "ASC_CDL")?
    {
        saturation = to_f32(v, "ASC_CDL")?;
    }
    let reverse = matches!(style, CdlStyle::Rev | CdlStyle::RevNoClamp);
    for s in slope {
        if s < 0.0 || (reverse && (s == 0.0 || !(1.0f32 / s).is_finite())) {
            return Err("ASC_CDL: Slope must be positive".into());
        }
    }
    for p in power {
        if p <= 0.0 || (reverse && !(1.0f32 / p).is_finite()) {
            return Err("ASC_CDL: Power must be positive".into());
        }
    }
    if saturation < 0.0 || (reverse && (saturation == 0.0 || !(1.0f32 / saturation).is_finite())) {
        return Err("ASC_CDL: Saturation must be positive".into());
    }
    Ok(Step::AscCdl(AscCdl {
        slope,
        offset,
        power,
        saturation,
        style,
    }))
}

fn parse_lut1d(node: Node, in_bd: BitDepth, out_bd: BitDepth) -> Result<Step, String> {
    if child_named(node, "IndexMap").is_some() {
        return Err("LUT1D: IndexMap is not supported".into());
    }
    match node.attribute("interpolation").map(str::trim) {
        None | Some("linear") | Some("cubic") => {}
        Some(other) => return Err(format!("LUT1D: unsupported interpolation \"{other}\"")),
    }
    let half_domain = parse_bool(node, "halfDomain", "LUT1D")?;
    let raw_halfs = parse_bool(node, "rawHalfs", "LUT1D")?;
    if half_domain && in_bd != BitDepth::F16 {
        return Err("LUT1D: halfDomain requires inBitDepth=\"16f\"".into());
    }
    if raw_halfs && out_bd != BitDepth::F16 {
        return Err("LUT1D: rawHalfs requires outBitDepth=\"16f\"".into());
    }
    let arr = child_named(node, "Array").ok_or("LUT1D: missing <Array>")?;
    let dims = parse_dim(arr, "LUT1D")?;
    let (size, channels) = match dims.as_slice() {
        [n, c] if *n >= 2 && (*c == 1 || *c == 3) => (*n, *c),
        _ => return Err(format!("LUT1D: unsupported dim {:?}", dims)),
    };
    if half_domain && size != 65536 {
        return Err(format!(
            "LUT1D: halfDomain requires 65536 entries, got {size}"
        ));
    }
    let text = array_text(arr);
    let expected = size
        .checked_mul(channels)
        .ok_or("LUT1D: array size overflow")?;
    let scale = out_bd.scale();
    let mut rows;
    if raw_halfs {
        let mut vals = Vec::new();
        for w in text.split_whitespace() {
            let bits = w
                .parse::<u16>()
                .map_err(|_| format!("LUT1D: invalid rawHalfs value \"{w}\""))?;
            let f = f16_to_f32(bits);
            vals.push(if f.is_finite() { f } else { 0.0 });
        }
        if vals.len() != expected {
            return Err(format!(
                "LUT1D: has {} values, expected {expected}",
                vals.len()
            ));
        }
        rows = Vec::with_capacity(size);
        if channels == 1 {
            for v in vals {
                rows.push([v, v, v]);
            }
        } else {
            for [r, g, b] in vals.as_chunks::<3>().0 {
                rows.push([*r, *g, *b]);
            }
        }
    } else {
        let vals = parse_f64_list(&text, "LUT1D")?;
        if vals.len() != expected {
            return Err(format!(
                "LUT1D: has {} values, expected {expected}",
                vals.len()
            ));
        }
        rows = Vec::with_capacity(size);
        if channels == 1 {
            for v in vals {
                let f = to_f32(v / scale, "LUT1D")?;
                rows.push([f, f, f]);
            }
        } else {
            for [r, g, b] in vals.as_chunks::<3>().0 {
                rows.push([
                    to_f32(*r / scale, "LUT1D")?,
                    to_f32(*g / scale, "LUT1D")?,
                    to_f32(*b / scale, "LUT1D")?,
                ]);
            }
        }
    }
    if half_domain {
        Ok(Step::Lut1DHalf(rows))
    } else {
        Ok(Step::Lut1D(Table {
            size: u32::try_from(size).map_err(|_| "LUT1D: size too large")?,
            range: [0.0, 1.0],
            rows,
        }))
    }
}

fn parse_lut3d(node: Node, out_bd: BitDepth) -> Result<Step, String> {
    if child_named(node, "IndexMap").is_some() {
        return Err("LUT3D: IndexMap is not supported".into());
    }
    let interp = match node.attribute("interpolation").map(str::trim) {
        None | Some("trilinear") | Some("tricubic") => Lut3DInterp::Trilinear,
        Some("tetrahedral") => Lut3DInterp::Tetrahedral,
        Some(other) => return Err(format!("LUT3D: unsupported interpolation \"{other}\"")),
    };
    let arr = child_named(node, "Array").ok_or("LUT3D: missing <Array>")?;
    let dims = parse_dim(arr, "LUT3D")?;
    let (nr, ng, nb) = match dims.as_slice() {
        [r, g, b, 3] if *r >= 2 && *g >= 2 && *b >= 2 => (*r, *g, *b),
        _ => return Err(format!("LUT3D: unsupported dim {:?}", dims)),
    };
    let count = u128::try_from(nr)
        .unwrap()
        .saturating_mul(ng as u128)
        .saturating_mul(nb as u128);
    let expected = count.saturating_mul(3);
    let text = array_text(arr);
    let vals = parse_f64_list(&text, "LUT3D")?;
    if vals.len() as u128 != expected {
        return Err(format!(
            "LUT3D: has {} values, expected {expected}",
            vals.len()
        ));
    }
    let scale = out_bd.scale();
    let mut rows = vec![[0.0f32; 3]; count as usize];
    for ir in 0..nr {
        for ig in 0..ng {
            for ib in 0..nb {
                let src = ((ir * ng + ig) * nb + ib) * 3;
                let dst = (ib * ng + ig) * nr + ir;
                rows[dst] = [
                    to_f32(vals[src] / scale, "LUT3D")?,
                    to_f32(vals[src + 1] / scale, "LUT3D")?,
                    to_f32(vals[src + 2] / scale, "LUT3D")?,
                ];
            }
        }
    }
    let sizes = [
        u32::try_from(nr).map_err(|_| "LUT3D: size too large")?,
        u32::try_from(ng).map_err(|_| "LUT3D: size too large")?,
        u32::try_from(nb).map_err(|_| "LUT3D: size too large")?,
    ];
    Ok(Step::Lut3D(Table3D {
        sizes,
        range: [0.0, 1.0],
        interp,
        rows,
    }))
}

fn attr_f64(node: Node, attr: &str, default: f64, what: &str) -> Result<f64, String> {
    match node.attribute(attr) {
        None => Ok(default),
        Some(raw) => parse_f64(raw.trim(), what),
    }
}

fn channel_index(node: Node, what: &str) -> Result<Option<usize>, String> {
    match node.attribute("channel").map(str::trim) {
        None => Ok(None),
        Some("R") => Ok(Some(0)),
        Some("G") => Ok(Some(1)),
        Some("B") => Ok(Some(2)),
        Some(other) => Err(format!("{what}: invalid channel \"{other}\"")),
    }
}

fn parse_log_channel(node: Node, camera: bool, reverse: bool) -> Result<LogChannel, String> {
    let base = attr_f64(node, "base", 2.0, "Log")?;
    if base <= 0.0 || (base - 1.0).abs() < 1e-12 {
        return Err("Log: base must be positive and not 1".into());
    }
    let log_side_slope = attr_f64(node, "logSideSlope", 1.0, "Log")?;
    let log_side_offset = attr_f64(node, "logSideOffset", 0.0, "Log")?;
    let lin_side_slope = attr_f64(node, "linSideSlope", 1.0, "Log")?;
    let lin_side_offset = attr_f64(node, "linSideOffset", 0.0, "Log")?;
    if log_side_slope == 0.0 || lin_side_slope == 0.0 {
        return Err("Log: logSideSlope and linSideSlope must be non-zero".into());
    }
    let log_scale = log_side_slope / base.log2();
    let (break_at, linear_slope, linear_offset) = if camera {
        let lin_break = node
            .attribute("linSideBreak")
            .ok_or("Log: camera style requires linSideBreak")?;
        let lin_break = parse_f64(lin_break.trim(), "Log")?;
        let at_break = lin_side_slope * lin_break + lin_side_offset;
        if at_break <= 0.0 {
            return Err("Log: linSideSlope * linSideBreak + linSideOffset must be positive".into());
        }
        let log_break = log_scale * at_break.log2() + log_side_offset;
        let default_slope = (log_side_slope * lin_side_slope) / (base.ln() * at_break);
        let slope = attr_f64(node, "linearSlope", default_slope, "Log")?;
        if slope == 0.0 {
            return Err("Log: linearSlope must be non-zero".into());
        }
        let offset = log_break - slope * lin_break;
        let brk = if reverse { log_break } else { lin_break };
        (brk, slope, offset)
    } else {
        (0.0, 1.0, 0.0)
    };
    let log_scale = to_f32(log_scale, "Log")?;
    let log_offset = to_f32(log_side_offset, "Log")?;
    let lin_scale = to_f32(lin_side_slope, "Log")?;
    let lin_offset = to_f32(lin_side_offset, "Log")?;
    let break_at = to_f32(break_at, "Log")?;
    let linear_slope = to_f32(linear_slope, "Log")?;
    let linear_offset = to_f32(linear_offset, "Log")?;
    if log_scale == 0.0 || !(1.0f32 / log_scale).is_finite() {
        return Err("Log: logSideSlope must be non-zero".into());
    }
    if lin_scale == 0.0 || !(1.0f32 / lin_scale).is_finite() {
        return Err("Log: linSideSlope must be non-zero".into());
    }
    if camera && (linear_slope == 0.0 || !(1.0f32 / linear_slope).is_finite()) {
        return Err("Log: linearSlope must be non-zero".into());
    }
    Ok(LogChannel {
        log_scale,
        log_offset,
        lin_scale,
        lin_offset,
        break_at,
        linear_slope,
        linear_offset,
    })
}

fn parse_log(node: Node) -> Result<Step, String> {
    let style_str = node
        .attribute("style")
        .map(str::trim)
        .ok_or("Log: missing style")?;
    let base_channel = |base: f64| LogChannel {
        log_scale: (1.0 / base.log2()) as f32,
        log_offset: 0.0,
        lin_scale: 1.0,
        lin_offset: 0.0,
        break_at: 0.0,
        linear_slope: 1.0,
        linear_offset: 0.0,
    };
    let (style, simple) = match style_str {
        "log10" => (LogStyle::LinToLog, Some(base_channel(10.0))),
        "antiLog10" => (LogStyle::LogToLin, Some(base_channel(10.0))),
        "log2" => (LogStyle::LinToLog, Some(base_channel(2.0))),
        "antiLog2" => (LogStyle::LogToLin, Some(base_channel(2.0))),
        "linToLog" => (LogStyle::LinToLog, None),
        "logToLin" => (LogStyle::LogToLin, None),
        "cameraLinToLog" => (LogStyle::CameraLinToLog, None),
        "cameraLogToLin" => (LogStyle::CameraLogToLin, None),
        other => return Err(format!("Log: unsupported style \"{other}\"")),
    };
    let params: Vec<Node> = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "LogParams")
        .collect();
    if let Some(ch) = simple {
        if !params.is_empty() {
            return Err(format!("Log: style \"{style_str}\" takes no LogParams"));
        }
        return Ok(Step::Log(Log {
            style,
            channels: [Some(ch); 3],
        }));
    }
    if params.is_empty() || params.len() > 3 {
        return Err("Log: expected 1 to 3 LogParams elements".into());
    }
    let camera = matches!(style, LogStyle::CameraLinToLog | LogStyle::CameraLogToLin);
    let reverse = matches!(style, LogStyle::LogToLin | LogStyle::CameraLogToLin);
    let mut channels = [None; 3];
    let mut saw_unchanneled = false;
    let mut saw_channeled = false;
    for p in params {
        let ch = parse_log_channel(p, camera, reverse)?;
        match channel_index(p, "Log")? {
            None => {
                if saw_unchanneled {
                    return Err("Log: duplicate unchanneled LogParams".into());
                }
                if saw_channeled {
                    return Err("Log: cannot mix channeled and unchanneled LogParams".into());
                }
                saw_unchanneled = true;
                channels = [Some(ch); 3];
            }
            Some(i) => {
                if saw_unchanneled {
                    return Err("Log: cannot mix channeled and unchanneled LogParams".into());
                }
                if channels[i].is_some() {
                    return Err(format!("Log: duplicate channel \"{}\"", ["R", "G", "B"][i]));
                }
                saw_channeled = true;
                channels[i] = Some(ch);
            }
        }
    }
    Ok(Step::Log(Log { style, channels }))
}

fn parse_exponent(node: Node) -> Result<Step, String> {
    let style_str = node
        .attribute("style")
        .map(str::trim)
        .ok_or("Exponent: missing style")?;
    let (style, invert_basic, mon) = match style_str {
        "basicFwd" => (ExponentStyle::Basic, false, false),
        "basicRev" => (ExponentStyle::Basic, true, false),
        "basicMirrorFwd" => (ExponentStyle::Mirror, false, false),
        "basicMirrorRev" => (ExponentStyle::Mirror, true, false),
        "basicPassThruFwd" => (ExponentStyle::PassThru, false, false),
        "basicPassThruRev" => (ExponentStyle::PassThru, true, false),
        "monCurveFwd" => (ExponentStyle::MonCurveFwd, false, true),
        "monCurveRev" => (ExponentStyle::MonCurveRev, false, true),
        "monCurveMirrorFwd" => (ExponentStyle::MonCurveMirrorFwd, false, true),
        "monCurveMirrorRev" => (ExponentStyle::MonCurveMirrorRev, false, true),
        other => return Err(format!("Exponent: unsupported style \"{other}\"")),
    };
    let params: Vec<Node> = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "ExponentParams")
        .collect();
    if params.is_empty() || params.len() > 3 {
        return Err("Exponent: expected 1 to 3 ExponentParams elements".into());
    }
    let mut exponent = [1.0f32; 3];
    let mut offset = [0.0f32; 3];
    let mut mask = 0u8;
    let mut saw_unchanneled = false;
    let mut saw_channeled = false;
    for p in params {
        let raw_exp = p
            .attribute("exponent")
            .ok_or("Exponent: ExponentParams missing exponent")?;
        let exp = parse_f64(raw_exp.trim(), "Exponent")?;
        let off = attr_f64(p, "offset", 0.0, "Exponent")?;
        let (stored_exp, stored_off) = if mon {
            let g = to_f32(exp, "Exponent")?;
            let k = to_f32(off, "Exponent")?;
            if g < 1.0 || off < 0.0 || (off > 0.0 && (k == 0.0 || g <= 1.0)) {
                return Err("Exponent: invalid monCurve exponent or offset".into());
            }
            if k > 0.0 {
                let x_break = k / (g - 1.0);
                let y_break = ((k * g) / ((g - 1.0) * (1.0 + k))).powf(g);
                let s = ((g - 1.0) / k) * y_break;
                if !x_break.is_finite()
                    || !y_break.is_finite()
                    || !s.is_finite()
                    || s <= 0.0
                    || !(1.0f32 / s).is_finite()
                {
                    return Err("Exponent: invalid monCurve exponent or offset".into());
                }
            }
            (g, k)
        } else {
            if exp <= 0.0 {
                return Err("Exponent: exponent must be positive".into());
            }
            if p.attribute("offset").is_some() && off != 0.0 {
                return Err("Exponent: basic style takes no offset".into());
            }
            let e = to_f32(if invert_basic { 1.0 / exp } else { exp }, "Exponent")?;
            if e <= 0.0 {
                return Err("Exponent: exponent must be positive".into());
            }
            (e, 0.0)
        };
        match channel_index(p, "Exponent")? {
            None => {
                if saw_unchanneled {
                    return Err("Exponent: duplicate unchanneled ExponentParams".into());
                }
                if saw_channeled {
                    return Err(
                        "Exponent: cannot mix channeled and unchanneled ExponentParams".into(),
                    );
                }
                saw_unchanneled = true;
                exponent = [stored_exp; 3];
                offset = [stored_off; 3];
                mask = 7;
            }
            Some(i) => {
                if saw_unchanneled {
                    return Err(
                        "Exponent: cannot mix channeled and unchanneled ExponentParams".into(),
                    );
                }
                if (mask & (1 << i)) != 0 {
                    return Err(format!(
                        "Exponent: duplicate channel \"{}\"",
                        ["R", "G", "B"][i]
                    ));
                }
                saw_channeled = true;
                exponent[i] = stored_exp;
                offset[i] = stored_off;
                mask |= 1 << i;
            }
        }
    }
    Ok(Step::Exponent(Exponent {
        style,
        exponent,
        offset,
        mask,
    }))
}

pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1F);
    let mant = u32::from(h & 0x3FF);
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let v = (mant as f32) * (1.0 / 16_777_216.0);
        return if sign != 0 { -v } else { v };
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7F80_0000 | (mant << 13));
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (mant << 13))
}

pub fn f32_to_f16(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x7F_FFFF;
    if exp == 255 {
        return sign
            | 0x7C00
            | if mant != 0 {
                0x0200 | ((mant >> 13) as u16)
            } else {
                0
            };
    }
    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7C00;
    }
    if unbiased < -25 {
        return sign;
    }
    if unbiased < -14 {
        let rshift = (-1 - unbiased) as u32;
        let sig = mant | 0x80_0000;
        let half = 1u32 << (rshift - 1);
        let rem = sig & ((1u32 << rshift) - 1);
        let mut out = sig >> rshift;
        if rem > half || (rem == half && (out & 1) == 1) {
            out += 1;
        }
        return sign | (out as u16);
    }
    let mut h_exp = (unbiased + 15) as u32;
    let rem = mant & 0x1FFF;
    let mut h_mant = mant >> 13;
    if rem > 0x1000 || (rem == 0x1000 && (h_mant & 1) == 1) {
        h_mant += 1;
        if h_mant == 0x0400 {
            h_mant = 0;
            h_exp += 1;
        }
    }
    if h_exp >= 31 {
        return sign | 0x7C00;
    }
    sign | ((h_exp << 10) as u16) | (h_mant as u16)
}

#[cfg(test)]
mod tests {
    use super::{f16_to_f32, f32_to_f16, parse};

    fn assert_rgb(got: [f32; 3], exp: [f32; 3], tol: f32) {
        for i in 0..3 {
            assert!(
                (got[i] - exp[i]).abs() <= tol,
                "ch {i}: got {} expected {} (tol {tol})",
                got[i],
                exp[i]
            );
        }
    }

    fn wrap(body: &str) -> Vec<u8> {
        format!(r#"<ProcessList id="t" compCLFversion="3.0">{body}</ProcessList>"#).into_bytes()
    }

    #[test]
    fn matrix_3x3_reads_v2_dim() {
        let lut = parse(&wrap(
            r#"<Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 3 3">0.5 0.2 0.1 0.05 0.7 0.15 0.1 0.05 0.8</Array>
            </Matrix>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.5, 0.5, 0.5]), [0.4, 0.45, 0.475], 1e-6);
    }

    #[test]
    fn matrix_3x3_reads_v3_dim() {
        let lut = parse(&wrap(
            r#"<Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 3">0.5 0.2 0.1 0.05 0.7 0.15 0.1 0.05 0.8</Array>
            </Matrix>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.25, 0.5, 1.5]), [0.125, 0.5625, 1.2], 1e-6);
    }

    #[test]
    fn matrix_3x4_scales_offset_by_out_bit_depth() {
        let lut = parse(&wrap(
            r#"<Matrix inBitDepth="10i" outBitDepth="10i">
                <Array dim="3 4">
                    0.5 0.2 0.1 102.3
                    0.05 0.7 0.15 -51.15
                    0.1 0.05 0.8 204.6
                </Array>
            </Matrix>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.5, 0.5, 0.5]), [0.5, 0.4, 0.675], 1e-5);
    }

    #[test]
    fn matrix_scales_between_integer_bit_depths() {
        let lut = parse(&wrap(
            r#"<Matrix inBitDepth="8i" outBitDepth="12i">
                <Array dim="3 3">1 0 0 0 1 0 0 0 1</Array>
            </Matrix>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.5, 0.5, 0.5]),
            [0.031135531, 0.031135531, 0.031135531],
            1e-6,
        );
    }

    #[test]
    fn range_clamps_by_default_across_bit_depths() {
        let lut = parse(&wrap(
            r#"<Range inBitDepth="10i" outBitDepth="32f">
                <minInValue>64</minInValue><maxInValue>940</maxInValue>
                <minOutValue>0</minOutValue><maxOutValue>1</maxOutValue>
            </Range>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.25, 0.5, 1.5]), [0.0, 0.51084474, 1.0], 1e-6);
    }

    #[test]
    fn range_noclamp_preserves_values_outside_bounds() {
        let lut = parse(&wrap(
            r#"<Range inBitDepth="32f" outBitDepth="32f" style="noClamp">
                <minInValue>0.1</minInValue><maxInValue>0.9</maxInValue>
                <minOutValue>0.2</minOutValue><maxOutValue>0.8</maxOutValue>
            </Range>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.25, 0.5, 1.5]), [-0.0625, 0.5, 1.25], 1e-6);
    }

    #[test]
    fn range_one_sided_min_clamps_below_min_only() {
        let lut = parse(&wrap(
            r#"<Range inBitDepth="32f" outBitDepth="32f">
                <minInValue>0</minInValue><minOutValue>0</minOutValue>
            </Range>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.25, 0.5, 1.5]), [0.0, 0.5, 1.5], 1e-6);
    }

    #[test]
    fn cdl_fwd_clamps_sop_and_saturation() {
        let lut = parse(&wrap(
            r#"<ASC_CDL inBitDepth="32f" outBitDepth="32f" style="Fwd">
                <SOPNode>
                    <Slope>1.2 0.8 1.5</Slope>
                    <Offset>0.1 -0.1 0.05</Offset>
                    <Power>1.5 0.5 2.0</Power>
                </SOPNode>
                <SatNode><Saturation>0.5</Saturation></SatNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.5, 0.5, 0.5]),
            [0.5740565, 0.5550867, 0.6012255],
            1e-6,
        );
        assert_rgb(
            lut.apply([-0.25, 0.5, 1.5]),
            [0.2319656, 0.5058269, 0.7319656],
            1e-6,
        );
    }

    #[test]
    fn cdl_fwd_noclamp_clamps_negative_luma_to_zero() {
        let lut = parse(&wrap(
            r#"<ASC_CDL inBitDepth="32f" outBitDepth="32f" style="FwdNoClamp">
                <SOPNode>
                    <Slope>1 1 1</Slope>
                    <Offset>0.01 -0.1 0.05</Offset>
                    <Power>0.5 1.0 2.0</Power>
                </SOPNode>
                <SatNode><Saturation>0.5</Saturation></SatNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.0, 0.0, 0.0]), [0.05, -0.05, 0.00125], 1e-6);
    }

    #[test]
    fn cdl_rev_inverts_saturation_then_sop_with_clamp() {
        let lut = parse(&wrap(
            r#"<ASC_CDL inBitDepth="32f" outBitDepth="32f" style="Rev">
                <SOPNode>
                    <Slope>1.2 0.8 1.5</Slope>
                    <Offset>0.1 -0.1 0.05</Offset>
                    <Power>1.5 0.5 2.0</Power>
                </SOPNode>
                <SatNode><Saturation>0.5</Saturation></SatNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.5, 0.5, 0.5]),
            [0.4416338, 0.4375, 0.4380712],
            1e-6,
        );
        assert_rgb(lut.apply([0.0, 0.0, 0.0]), [0.0, 0.125, 0.0], 1e-6);
    }

    #[test]
    fn cdl_rev_noclamp_keeps_out_of_range_values() {
        let lut = parse(&wrap(
            r#"<ASC_CDL inBitDepth="32f" outBitDepth="32f" style="RevNoClamp">
                <SOPNode>
                    <Slope>1.2 0.8 1.5</Slope>
                    <Offset>0.1 -0.1 0.05</Offset>
                    <Power>1.5 0.5 2.0</Power>
                </SOPNode>
                <SatNode><Saturation>0.5</Saturation></SatNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.0, 0.0, 0.0]),
            [-0.0833333, 0.125, -0.0333333],
            1e-6,
        );
        assert_rgb(
            lut.apply([-0.25, 0.5, 1.5]),
            [-0.8439583, 0.5560782, 1.0389954],
            1e-6,
        );
    }

    #[test]
    fn cdl_accepts_sat_only_with_bt709_luma() {
        let lut = parse(&wrap(
            r#"<ASC_CDL inBitDepth="32f" outBitDepth="32f" style="FwdNoClamp">
                <SatNode><Saturation>0</Saturation></SatNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.2, 0.4, 0.8]),
            [0.38636, 0.38636, 0.38636],
            1e-6,
        );
    }

    #[test]
    fn lut1d_single_channel_maps_all_channels() {
        let lut = parse(&wrap(
            r#"<LUT1D inBitDepth="32f" outBitDepth="32f" interpolation="cubic">
                <Array dim="3 1">0.0 0.25 1.0</Array>
            </LUT1D>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.1, 0.25, 0.75]), [0.0, 0.125, 0.625], 1e-6);
    }

    #[test]
    fn lut1d_half_domain_interpolates_half_floats() {
        let mut vals = String::with_capacity(65536 * 8);
        for h in 0..=u16::MAX {
            let v = f16_to_f32(h);
            let y = if v.is_finite() { 0.5 * v + 0.1 } else { 0.0 };
            vals.push_str(&format!("{y} "));
        }
        let lut = parse(&wrap(&format!(
            r#"<LUT1D inBitDepth="16f" outBitDepth="32f" halfDomain="true">
                <Array dim="65536 1">{vals}</Array>
            </LUT1D>"#
        )))
        .unwrap();
        assert_rgb(lut.apply([0.2, -0.25, 70000.0]), [0.2, -0.025, 0.0], 1e-5);
    }

    #[test]
    fn lut1d_raw_halfs_decodes_binary16_entries() {
        let lut = parse(&wrap(
            r#"<LUT1D inBitDepth="32f" outBitDepth="16f" rawHalfs="true">
                <Array dim="3 1">48128 14336 15360</Array>
            </LUT1D>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.0, 0.5, 1.0]), [-1.0, 0.5, 1.0], 1e-6);
    }

    #[test]
    fn f16_to_f32_decodes_binary16_codes() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xBC00), -1.0);
        assert_eq!(f16_to_f32(0x0001), 5.9604645e-8);
        assert_eq!(f16_to_f32(0x7BFF), 65504.0);
        assert_eq!(f16_to_f32(0x7C00), f32::INFINITY);
        assert!(f16_to_f32(0x7E00).is_nan());
    }

    #[test]
    fn f32_to_f16_encodes_binary16_codes() {
        assert_eq!(f32_to_f16(0.0), 0x0000);
        assert_eq!(f32_to_f16(-0.0), 0x8000);
        assert_eq!(f32_to_f16(1.0), 0x3C00);
        assert_eq!(f32_to_f16(-1.0), 0xBC00);
        assert_eq!(f32_to_f16(5.9604645e-8), 0x0001);
        assert_eq!(f32_to_f16(65504.0), 0x7BFF);
        assert_eq!(f32_to_f16(70000.0), 0x7C00);
    }

    fn cube_2x2_xml(interp: &str) -> Vec<u8> {
        wrap(&format!(
            r#"<LUT3D inBitDepth="32f" outBitDepth="32f" interpolation="{interp}">
                <Array dim="2 2 2 3">
                    0.0 0.0 0.0
                    0.05 0.3 0.4
                    0.1 0.7 0.1
                    0.2 0.8 0.6
                    0.6 0.1 0.0
                    0.7 0.2 0.5
                    0.8 0.8 0.2
                    0.9 0.9 0.8
                </Array>
            </LUT3D>"#
        ))
    }

    #[test]
    fn lut3d_uses_blue_fastest_trilinear_order() {
        let lut = parse(&cube_2x2_xml("trilinear")).unwrap();
        assert_rgb(lut.apply([1.0, 0.0, 0.0]), [0.6, 0.1, 0.0], 1e-6);
        assert_rgb(lut.apply([0.0, 0.0, 1.0]), [0.05, 0.3, 0.4], 1e-6);
        assert_rgb(
            lut.apply([0.73, 0.19, 0.41]),
            [0.5073867, 0.2649334, 0.23459],
            1e-6,
        );
    }

    #[test]
    fn lut3d_tetrahedral_interpolates_simplices() {
        let lut = parse(&cube_2x2_xml("tetrahedral")).unwrap();
        assert_rgb(lut.apply([0.73, 0.19, 0.41]), [0.517, 0.247, 0.262], 1e-6);
    }

    #[test]
    fn log10_evaluates_base_10_logarithm() {
        let log10 = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="log10"/>"#,
        ))
        .unwrap();
        assert_rgb(log10.apply([0.25, 1.0, 10.0]), [-0.60206, 0.0, 1.0], 1e-5);
    }

    #[test]
    fn log_camera_lin_to_log_uses_linear_toe_and_log_curve() {
        let lut = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="cameraLinToLog">
                <LogParams base="2" logSideSlope="0.05707762557" logSideOffset="0.5547945205"
                    linSideSlope="1" linSideOffset="0" linSideBreak="0.0078125"/>
            </Log>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([-0.01, 0.005, 0.18]),
            [-0.0324968, 0.1256067, 0.4135884],
            1e-5,
        );
    }

    #[test]
    fn log_camera_log_to_lin_inverts_toe_and_log_curve() {
        let lut = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="cameraLogToLin">
                <LogParams base="2" logSideSlope="0.05707762557" logSideOffset="0.5547945205"
                    linSideSlope="1" linSideOffset="0" linSideBreak="0.0078125"/>
            </Log>"#,
        ))
        .unwrap();
        assert_rgb(
            lut.apply([0.0, 0.15, 0.4135884]),
            [-0.0069169, 0.0073143, 0.18],
            1e-5,
        );
    }

    #[test]
    fn exponent_basic_fwd_clamps_negatives_and_raises_positives() {
        let basic = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="basicFwd">
                <ExponentParams exponent="2.2"/>
            </Exponent>"#,
        ))
        .unwrap();
        assert_rgb(
            basic.apply([-0.25, 0.5, 1.5]),
            [0.0, 0.21763764, 2.4400618],
            1e-5,
        );
    }

    #[test]
    fn exponent_mon_curve_fwd_uses_linear_toe_and_power_segment() {
        let mon = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="monCurveFwd">
                <ExponentParams exponent="2.4" offset="0.055"/>
            </Exponent>"#,
        ))
        .unwrap();
        assert_rgb(
            mon.apply([0.02, 0.5, 1.0]),
            [0.0015476, 0.2140411, 1.0],
            1e-5,
        );
    }

    #[test]
    fn combined_process_list_runs_steps_in_order() {
        let lut = parse(&wrap(
            r#"<Range inBitDepth="32f" outBitDepth="32f" style="Clamp">
                <minInValue>0</minInValue><maxInValue>2</maxInValue>
                <minOutValue>0</minOutValue><maxOutValue>1</maxOutValue>
            </Range>
            <Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 4">1 0 0 0.1 0 1 0 0 0 0 1 0</Array>
            </Matrix>
            <ASC_CDL inBitDepth="32f" outBitDepth="32f" style="FwdNoClamp">
                <SOPNode><Slope>2 1 1</Slope></SOPNode>
            </ASC_CDL>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.5, 1.0, 4.0]), [0.7, 0.5, 1.0], 1e-6);
    }

    #[test]
    fn mismatched_adjacent_bit_depths_are_refused() {
        let why = parse(&wrap(
            r#"<Matrix inBitDepth="10i" outBitDepth="10i"><Array dim="3 3">1 0 0 0 1 0 0 0 1</Array></Matrix>
            <Matrix inBitDepth="12i" outBitDepth="12i"><Array dim="3 3">1 0 0 0 1 0 0 0 1</Array></Matrix>"#,
        ))
        .unwrap_err();
        assert_eq!(
            why,
            "step 2 (Matrix): inBitDepth 12i does not match previous outBitDepth 10i"
        );
    }

    #[test]
    fn empty_process_list_is_refused() {
        let why = parse(&wrap("<Description>empty</Description>")).unwrap_err();
        assert_eq!(why, "ProcessList has no operations");
    }

    #[test]
    fn unsupported_clf_node_is_refused() {
        let why = parse(&wrap(r#"<UnknownOp inBitDepth="32f" outBitDepth="32f"/>"#)).unwrap_err();
        assert_eq!(why, "step 1: unsupported CLF node <UnknownOp>");
    }

    #[test]
    fn range_unpaired_min_bound_is_refused() {
        let why = parse(&wrap(
            r#"<Range inBitDepth="32f" outBitDepth="32f"><minInValue>0</minInValue></Range>"#,
        ))
        .unwrap_err();
        assert_eq!(
            why,
            "Range: minInValue and minOutValue must appear together"
        );
    }

    #[test]
    fn lut1d_index_map_is_refused() {
        let why = parse(&wrap(
            r#"<LUT1D inBitDepth="32f" outBitDepth="32f">
                <IndexMap dim="2">0 1</IndexMap>
                <Array dim="2 1">0 1</Array>
            </LUT1D>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "LUT1D: IndexMap is not supported");
    }

    #[test]
    fn log_partial_channels_leave_omitted_channels_unchanged() {
        let lut = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="cameraLinToLog">
                <LogParams channel="R" base="2" logSideSlope="0.05707762557"
                    logSideOffset="0.5547945205" linSideSlope="1" linSideOffset="0"
                    linSideBreak="0.0078125"/>
            </Log>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([0.18, -0.25, 1.5]), [0.4135884, -0.25, 1.5], 1e-5);
    }

    #[test]
    fn log_refuses_duplicate_channel() {
        let why = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="linToLog">
                <LogParams channel="R" base="2"/>
                <LogParams channel="R" base="10"/>
            </Log>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Log: duplicate channel \"R\"");
    }

    #[test]
    fn log_refuses_mixed_unchanneled_and_channeled_params() {
        let why = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="linToLog">
                <LogParams channel="R" base="2"/>
                <LogParams base="10"/>
            </Log>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Log: cannot mix channeled and unchanneled LogParams");
    }

    #[test]
    fn exponent_partial_channels_leave_omitted_channels_unchanged() {
        let lut = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="basicFwd">
                <ExponentParams channel="G" exponent="2"/>
            </Exponent>"#,
        ))
        .unwrap();
        assert_rgb(lut.apply([-0.25, 0.5, 1.5]), [-0.25, 0.25, 1.5], 1e-6);
    }

    #[test]
    fn exponent_refuses_duplicate_channel() {
        let why = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="basicFwd">
                <ExponentParams channel="B" exponent="2"/>
                <ExponentParams channel="B" exponent="3"/>
            </Exponent>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Exponent: duplicate channel \"B\"");
    }

    #[test]
    fn exponent_refuses_mixed_unchanneled_and_channeled_params() {
        let why = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="basicFwd">
                <ExponentParams exponent="2"/>
                <ExponentParams channel="R" exponent="3"/>
            </Exponent>"#,
        ))
        .unwrap_err();
        assert_eq!(
            why,
            "Exponent: cannot mix channeled and unchanneled ExponentParams"
        );
    }

    #[test]
    fn exponent_mon_curve_refuses_exponent_narrowing_to_one() {
        let why = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="monCurveFwd">
                <ExponentParams exponent="1.00000001" offset="0.055"/>
            </Exponent>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Exponent: invalid monCurve exponent or offset");
    }

    #[test]
    fn exponent_mon_curve_refuses_underflowing_toe_slope() {
        let why = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="monCurveRev">
                <ExponentParams exponent="2.4" offset="1e-20"/>
            </Exponent>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Exponent: invalid monCurve exponent or offset");
    }

    #[test]
    fn exponent_basic_rev_refuses_underflowing_inverse_exponent() {
        let why = parse(&wrap(
            r#"<Exponent inBitDepth="32f" outBitDepth="32f" style="basicRev">
                <ExponentParams exponent="1e50"/>
            </Exponent>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Exponent: exponent must be positive");
    }

    #[test]
    fn matrix_refuses_f32_overflow() {
        let why = parse(&wrap(
            r#"<Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 3">1e300 0 0 0 1 0 0 0 1</Array>
            </Matrix>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Matrix: value out of 32-bit float range");
    }

    #[test]
    fn log_refuses_f32_underflowing_slope() {
        let why = parse(&wrap(
            r#"<Log inBitDepth="32f" outBitDepth="32f" style="linToLog">
                <LogParams base="2" logSideSlope="1e-45"/>
            </Log>"#,
        ))
        .unwrap_err();
        assert_eq!(why, "Log: logSideSlope must be non-zero");
    }
}
