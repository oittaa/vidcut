use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub size: u32,
    pub range: [f32; 2],
    pub rows: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cube {
    pub one: Option<Table>,
    pub three: Option<Table>,
}

const USED_KEYWORDS: [&str; 4] = [
    "LUT_1D_SIZE",
    "LUT_3D_SIZE",
    "LUT_1D_INPUT_RANGE",
    "LUT_3D_INPUT_RANGE",
];

const BYTES_IN_A_ROW: usize = 32;

const VLT: &str = "vlt";

pub const EXTENSIONS: [&str; 2] = ["cube", VLT];

const VLT_SIZE: u32 = 17;

const VLT_TOP: f32 = 4095.0;

const VLT_STEP: f32 = 256.0;

const VLT_GRID_ROWS: u32 = 274;

fn number(word: Option<&str>) -> Option<f32> {
    word?.parse().ok().filter(|v: &f32| v.is_finite())
}

fn size_of(key: &str, word: Option<&str>, line: usize) -> Result<u32, String> {
    let Some(size) = word.and_then(|w| w.parse::<u32>().ok()) else {
        return Err(format!("line {line}: {key} needs a whole number"));
    };
    if size < 2 {
        return Err(format!("line {line}: {key} {size}: the least size is 2"));
    }
    Ok(size)
}

fn range_of(key: &str, a: Option<&str>, b: Option<&str>, line: usize) -> Result<[f32; 2], String> {
    let (Some(low), Some(high)) = (number(a), number(b)) else {
        return Err(format!("line {line}: {key} needs two numbers"));
    };
    Ok([low, high])
}

pub fn parse(bytes: &[u8]) -> Result<Cube, String> {
    let mut sizes = [None, None];
    let mut ranges = [[0.0, 1.0]; 2];
    let mut rows: Vec<[f32; 3]> = Vec::with_capacity(bytes.len() / BYTES_IN_A_ROW);
    for (i, whole) in bytes.split(|b| *b == b'\n').enumerate() {
        let line = i + 1;
        for part in whole.split(|b| *b == b'\r') {
            let text = String::from_utf8_lossy(part);
            let mut words = text.trim_start_matches('\u{feff}').split_whitespace();
            let Some(first) = words.next() else {
                continue;
            };
            if first.starts_with('#') {
                continue;
            }
            if let Ok(r) = first.parse::<f32>() {
                let (g, b) = (number(words.next()), number(words.next()));
                let (true, Some(g), Some(b)) = (r.is_finite(), g, b) else {
                    return Err(format!("line {line}: a row needs three finite numbers"));
                };
                rows.push([r, g, b]);
                continue;
            }
            match first {
                "LUT_1D_SIZE" => sizes[0] = Some(size_of(first, words.next(), line)?),
                "LUT_3D_SIZE" => sizes[1] = Some(size_of(first, words.next(), line)?),
                "LUT_1D_INPUT_RANGE" => {
                    ranges[0] = range_of(first, words.next(), words.next(), line)?
                }
                "LUT_3D_INPUT_RANGE" => {
                    ranges[1] = range_of(first, words.next(), words.next(), line)?
                }
                other if USED_KEYWORDS.contains(&other.to_ascii_uppercase().as_str()) => {
                    return Err(format!(
                        "line {line}: {other} must be in upper case, as {}",
                        other.to_ascii_uppercase()
                    ));
                }
                _ => {}
            }
        }
    }
    let [one, three] = sizes;
    if one.is_none() && three.is_none() {
        return Err("it has no LUT_1D_SIZE or LUT_3D_SIZE line".into());
    }
    let first = one.map_or(0, u128::from);
    let due = first + three.map_or(0, |n| u128::from(n).pow(3));
    if (rows.len() as u128) < due {
        return Err(format!("it has {} rows, and {due} are due", rows.len()));
    }
    rows.truncate(due as usize);
    let rest = rows.split_off(first as usize);
    let table = |size: u32, range: [f32; 2], rows: Vec<[f32; 3]>| Table { size, range, rows };
    Ok(Cube {
        one: one.map(|n| table(n, ranges[0], rows)),
        three: three.map(|n| table(n, ranges[1], rest)),
    })
}

fn parse_vlt(bytes: &[u8]) -> Result<Cube, String> {
    let Cube { one, three } = parse(bytes)?;
    if one.is_some() {
        return Err("a .vlt file has no LUT_1D_SIZE".into());
    }
    let Some(mut three) = three else {
        return Err("it has no LUT_3D_SIZE line".into());
    };
    if three.size != VLT_SIZE {
        return Err(format!(
            "LUT_3D_SIZE {}: a .vlt file has LUT_3D_SIZE {VLT_SIZE}",
            three.size
        ));
    }
    if three.range != [0.0, 1.0] {
        return Err("a .vlt file has no LUT_3D_INPUT_RANGE".into());
    }
    for (i, row) in three.rows.iter_mut().enumerate() {
        for v in row.iter_mut() {
            if v.fract() != 0.0 || !(0.0..=VLT_TOP).contains(v) {
                return Err(format!(
                    "row {}: a .vlt value is a whole number from 0 to 4095",
                    i + 1
                ));
            }
            *v /= VLT_TOP;
        }
    }
    Ok(Cube {
        one: Some(vlt_grid()),
        three: Some(three),
    })
}

fn vlt_grid() -> Table {
    let cells = (VLT_SIZE - 1) as f32;
    let last = VLT_STEP * (cells - 1.0);
    let rows = (0..VLT_GRID_ROWS)
        .map(|i| {
            let code = i as f32 * VLT_TOP / (VLT_GRID_ROWS - 1) as f32;
            let place = if code <= last {
                code / VLT_STEP
            } else {
                cells - 1.0 + (code - last) / (VLT_TOP - last)
            };
            [place / cells; 3]
        })
        .collect();
    Table {
        size: VLT_GRID_ROWS,
        range: [0.0, 1.0],
        rows,
    }
}

fn is_vlt(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(VLT))
}

pub fn read(path: &Path, bytes: &[u8]) -> Result<Cube, String> {
    let cube = if is_vlt(path) {
        parse_vlt(bytes)
    } else {
        parse(bytes)
    };
    cube.map_err(|why| format!("{}: {why}", path.display()))
}

pub fn stamp(path: &Path) -> String {
    let (size, time) = crate::store::stamp_of(path).unzip();
    format!("{}|{size:?}|{time:?}", path.display())
}

#[cfg(test)]
mod tests {
    use super::{parse_vlt, read};
    use std::path::Path;

    fn vlt(size: u32, row: &str) -> String {
        let rows = format!("{row}\n").repeat(size.pow(3) as usize);
        let head = "# panasonic vlt file version 1.0\n# source vlt file \"\"\n";
        format!("{head}LUT_3D_SIZE {size}\n\n{rows}")
    }

    #[test]
    fn a_vlt_value_of_4095_is_1() {
        let cube = parse_vlt(vlt(17, "4095 0 4095").as_bytes()).unwrap();
        let three = cube.three.unwrap();
        assert_eq!(three.size, 17);
        assert_eq!(three.rows.len(), 4913);
        assert_eq!(three.rows[4912], [1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_vlt_file_puts_its_grid_points_at_256_steps_and_4095() {
        let one = parse_vlt(vlt(17, "0 0 0").as_bytes()).unwrap().one.unwrap();
        assert_eq!(one.size, 274);
        assert_eq!(one.range, [0.0, 1.0]);
        assert_eq!(one.rows[0], [0.0; 3]);
        assert_eq!(one.rows[1], [0.003_662_109_4; 3]);
        assert_eq!(one.rows[256], [0.9375; 3]);
        assert!((one.rows[257][0] - 0.941_176_5).abs() < 1e-6);
        assert_eq!(one.rows[273], [1.0; 3]);
    }

    #[test]
    fn a_vlt_file_has_17_points() {
        let why = parse_vlt(vlt(2, "0 0 0").as_bytes()).unwrap_err();
        assert_eq!(why, "LUT_3D_SIZE 2: a .vlt file has LUT_3D_SIZE 17");
    }

    #[test]
    fn a_vlt_value_above_4095_is_refused() {
        let why = parse_vlt(vlt(17, "4096 0 0").as_bytes()).unwrap_err();
        assert_eq!(why, "row 1: a .vlt value is a whole number from 0 to 4095");
    }

    #[test]
    fn a_vlt_value_with_a_fraction_is_refused() {
        let why = parse_vlt(vlt(17, "0 0.5 0").as_bytes()).unwrap_err();
        assert_eq!(why, "row 1: a .vlt value is a whole number from 0 to 4095");
    }

    #[test]
    fn the_extension_picks_the_reader() {
        let bytes = vlt(17, "4095 0 0");
        let as_vlt = read(Path::new("look.VLT"), bytes.as_bytes()).unwrap();
        let as_cube = read(Path::new("look.cube"), bytes.as_bytes()).unwrap();
        assert_eq!(as_vlt.three.unwrap().rows[0], [1.0, 0.0, 0.0]);
        assert_eq!(as_cube.three.unwrap().rows[0], [4095.0, 0.0, 0.0]);
    }
}
