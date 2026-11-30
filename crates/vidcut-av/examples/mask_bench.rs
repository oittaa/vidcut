use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use vidcut_av::decode::VideoReader;
use vidcut_av::ffmpeg::format::Pixel;
use vidcut_av::mask::{self, Click, Found, Size, Track};
use vidcut_core::render::VideoPiece;
use vidcut_core::time::Rational;

const USAGE: &str = "\
Magic Mask benchmark on DAVIS 2017 val 480p: quality (J, F, J&F) and speed.

Usage: mask_bench [options]

  --data DIR          the DAVIS folder (default $VIDCUT_TEST_DATA/media/davis-2017-480p/DAVIS)
  --models DIR        the models folder (default: vidcut's)
  --model NAME        tiny, large or both (default both)
  --clips A,B         the clips of the quality pass (default: all of ImageSets/2017/val.txt)
  --speed-clips A,B   the clips of the speed runs (default blackswan,bike-packing,dance-twirl)
  --runs N            speed runs on each speed clip (default 3)
  --speed-only        only the speed runs
  --quality-only      only the quality pass
  --clicks            also list the click of each object
  --download          download a missing model, checked against its SHA-256
  --score DIR         score the label PNGs in DIR/<clip>/ of another run, with no tracking

docs/tools.md (Magic Mask benchmark) tells what each number means.";

const SPEED_CLIPS: &str = "blackswan,bike-packing,dance-twirl";
const LOW: usize = 256;
const BOUNDARY: f64 = 0.008;
const HV: u32 = 65536;
const DIAG: u32 = 91750;
const LONG: u32 = 143976;
const FAR: u32 = i32::MAX as u32;
const DIST_MAX: u32 = (i32::MAX >> 2) as u32;

struct Options {
    data: PathBuf,
    models: PathBuf,
    sizes: Vec<Size>,
    clips: Option<Vec<String>>,
    speed: Vec<String>,
    runs: usize,
    speed_runs: bool,
    quality_pass: bool,
    clicks: bool,
    download: bool,
    score: Option<PathBuf>,
}

struct Clip {
    name: String,
    width: usize,
    height: usize,
    truth: Vec<Vec<u8>>,
    ids: Vec<u8>,
    points: Vec<(usize, usize)>,
}

struct Scored {
    clip: String,
    frames: usize,
    objects: Vec<(f64, f64)>,
    per_frame: Option<f64>,
}

fn fail(message: &str) -> ! {
    eprintln!("mask_bench: {message}");
    std::process::exit(2)
}

fn list(text: &str) -> Vec<String> {
    (text.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn options() -> Options {
    let mut o = Options {
        data: (vidcut_av::testdata::root())
            .join("media")
            .join("davis-2017-480p")
            .join("DAVIS"),
        models: vidcut_core::dirs::models(),
        sizes: vec![Size::Tiny, Size::Large],
        clips: None,
        speed: list(SPEED_CLIPS),
        runs: 3,
        speed_runs: true,
        quality_pass: true,
        clicks: false,
        download: false,
        score: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || {
            args.next()
                .unwrap_or_else(|| fail(&format!("{a} needs a value")))
        };
        match a.as_str() {
            "--data" => o.data = value().into(),
            "--models" => o.models = value().into(),
            "--model" => {
                o.sizes = match value().as_str() {
                    "tiny" => vec![Size::Tiny],
                    "large" => vec![Size::Large],
                    "both" => vec![Size::Tiny, Size::Large],
                    v => fail(&format!("--model takes tiny, large or both, not {v}")),
                }
            }
            "--clips" => o.clips = Some(list(&value())),
            "--speed-clips" => o.speed = list(&value()),
            "--runs" => {
                o.runs = (value().parse()).unwrap_or_else(|_| fail("--runs takes a count"));
            }
            "--speed-only" => o.quality_pass = false,
            "--quality-only" => o.speed_runs = false,
            "--clicks" => o.clicks = true,
            "--download" => o.download = true,
            "--score" => o.score = Some(value().into()),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0)
            }
            _ => fail(&format!("unknown argument {a}; see --help")),
        }
    }
    if !o.speed_runs && !o.quality_pass {
        fail("--speed-only and --quality-only leave nothing to run");
    }
    o
}

fn named(size: Size) -> &'static str {
    match size {
        Size::Tiny => vidcut_core::catalog::SAM21_TINY.title,
        Size::Large => vidcut_core::catalog::SAM21_LARGE.title,
    }
}

fn said(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn os_name() -> String {
    let version = match std::env::consts::OS {
        "windows" => said("cmd", &["/C", "ver"]),
        "macos" => said("sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}")),
        _ => std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| {
                t.lines().find_map(|l| {
                    (l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string())
                })
            }),
    };
    let os = version.unwrap_or_else(|| std::env::consts::OS.to_string());
    format!("{os}, {}", std::env::consts::ARCH)
}

fn commit() -> String {
    let Some(head) = said("git", &["rev-parse", "--short=12", "HEAD"]) else {
        return "unknown (not a git checkout)".into();
    };
    match said("git", &["status", "--porcelain", "--untracked-files=no"]) {
        Some(_) => format!("{head} with changed files"),
        None => head,
    }
}

fn machine() {
    println!("machine: {}", os_name());
    match vidcut_av::screen::offscreen() {
        Ok(on) => {
            let a = &on.adapter;
            println!(
                "GPU: {} ({:?}, driver {} {})",
                a.name, a.backend, a.driver, a.driver_info
            );
        }
        Err(e) => println!("GPU: none ({e})"),
    }
    println!("FFmpeg: {}", vidcut_av::ffmpeg_version());
    println!("vidcut: {}", commit());
}

fn clock() -> String {
    let s = (SystemTime::now().duration_since(UNIX_EPOCH)).map_or(0, |d| d.as_secs());
    format!("{:02}:{:02}:{:02} UTC", s / 3600 % 24, s / 60 % 60, s % 60)
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let read = std::fs::read_dir(dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
    let mut found: Vec<PathBuf> = (read.filter_map(|e| e.ok()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)))
        .collect();
    found.sort();
    found
}

fn val_clips(data: &Path) -> Vec<String> {
    let path = data.join("ImageSets").join("2017").join("val.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        fail(&format!(
            "{}: {e}; get the data with scripts/fetch-test-media.sh davis-2017-480p",
            path.display()
        ))
    });
    text.split_whitespace().map(String::from).collect()
}

fn indices(path: &Path) -> (usize, usize, Vec<u8>) {
    let fault = |e: &dyn std::fmt::Display| -> ! { fail(&format!("{}: {e}", path.display())) };
    let mut reader = VideoReader::open(path).unwrap_or_else(|e| fault(&e));
    let frame = (reader.next_frame())
        .unwrap_or_else(|e| fault(&e))
        .unwrap_or_else(|| fault(&"no picture"));
    if !matches!(frame.format(), Pixel::PAL8 | Pixel::GRAY8) {
        fault(&format!("{:?} is not a label picture", frame.format()));
    }
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let (stride, data) = (frame.stride(0), frame.data(0));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        out.extend_from_slice(&data[y * stride..y * stride + w]);
    }
    (w, h, out)
}

fn picture(path: &Path, (w, h): (usize, usize)) -> Vec<[f32; 3]> {
    let piece: VideoPiece = serde_json::from_value(serde_json::json!({
        "kind": "source",
        "media": "",
        "path": path,
        "origin": 0.0,
        "source_frame": 0,
        "frames": 1,
        "image": "still",
    }))
    .unwrap_or_else(|e| fail(&format!("a still piece: {e}")));
    let fps = Rational::new(24, 1).unwrap_or_else(|e| fail(&e.to_string()));
    let size = (w as u32, h as u32);
    let (_, _, pixels) =
        vidcut_av::export::still::floats_sized(&piece, fps, size, (None, None, None), None)
            .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
    pixels
}

fn farthest(first: &[u8], (w, h): (usize, usize), id: u8) -> (usize, usize) {
    let (pw, ph) = (w + 2, h + 2);
    let sw = pw + 4;
    let inside = |x: usize, y: usize| {
        (1..=w).contains(&x) && (1..=h).contains(&y) && first[(y - 1) * w + x - 1] == id
    };
    let at = |x: usize, y: usize| (y + 2) * sw + x + 2;
    let mut t = vec![FAR; sw * (ph + 4)];
    for y in 0..ph {
        for x in 0..pw {
            let i = at(x, y);
            if !inside(x, y) {
                t[i] = 0;
                continue;
            }
            let near = [
                t[i - 2 * sw - 1] + LONG,
                t[i - 2 * sw + 1] + LONG,
                t[i - sw - 2] + LONG,
                t[i - sw - 1] + DIAG,
                t[i - sw] + HV,
                t[i - sw + 1] + DIAG,
                t[i - sw + 2] + LONG,
                t[i - 1] + HV,
            ];
            t[i] = near.into_iter().fold(u32::MAX, u32::min);
        }
    }
    for y in (0..ph).rev() {
        for x in (0..pw).rev() {
            let i = at(x, y);
            if t[i] > HV {
                let near = [
                    t[i],
                    t[i + 2 * sw + 1] + LONG,
                    t[i + 2 * sw - 1] + LONG,
                    t[i + sw + 2] + LONG,
                    t[i + sw + 1] + DIAG,
                    t[i + sw] + HV,
                    t[i + sw - 1] + DIAG,
                    t[i + sw - 2] + LONG,
                    t[i + 1] + HV,
                ];
                t[i] = near.into_iter().fold(u32::MAX, u32::min);
            }
        }
    }
    let mut best = (0, 0, f32::NEG_INFINITY);
    for y in 1..=h {
        for x in 1..=w {
            let d = t[at(x, y)].min(DIST_MAX) as f32;
            if d > best.2 {
                best = (x - 1, y - 1, d);
            }
        }
    }
    (best.0, best.1)
}

fn clip(data: &Path, name: &str) -> Clip {
    let dir = data.join("Annotations").join("480p").join(name);
    let read: Vec<(usize, usize, Vec<u8>)> =
        files(&dir, "png").iter().map(|p| indices(p)).collect();
    let Some(&(width, height, _)) = read.first() else {
        fail(&format!("{}: no annotations", dir.display()))
    };
    if read.iter().any(|(w, h, _)| (*w, *h) != (width, height)) {
        fail(&format!(
            "{}: annotations of more than one size",
            dir.display()
        ));
    }
    let truth: Vec<Vec<u8>> = read.into_iter().map(|(_, _, v)| v).collect();
    let ids: Vec<u8> = (truth[0].iter().copied().filter(|&v| v != 0))
        .collect::<BTreeSet<u8>>()
        .into_iter()
        .collect();
    let points = (ids.iter())
        .map(|&id| farthest(&truth[0], (width, height), id))
        .collect();
    Clip {
        name: name.to_string(),
        width,
        height,
        truth,
        ids,
        points,
    }
}

fn frames(data: &Path, c: &Clip) -> Vec<PathBuf> {
    let dir = data.join("JPEGImages").join("480p").join(&c.name);
    let found = files(&dir, "jpg");
    if found.len() != c.truth.len() {
        fail(&format!(
            "{}: {} pictures for {} annotations",
            dir.display(),
            found.len(),
            c.truth.len()
        ));
    }
    found
}

fn scaled(logits: &[f32], (w, h): (usize, usize)) -> Vec<f32> {
    let taps = |out: usize| {
        let scale = LOW as f32 / out as f32;
        (0..out)
            .map(|i| {
                let src = (scale * (i as f32 + 0.5) - 0.5).max(0.0);
                let i0 = (src.floor() as usize).min(LOW - 1);
                let l1 = (src - i0 as f32).clamp(0.0, 1.0);
                let i1 = i0 + usize::from(i0 < LOW - 1);
                (i0, i1, 1.0 - l1, l1)
            })
            .collect::<Vec<_>>()
    };
    let (xs, ys) = (taps(w), taps(h));
    let mut out = Vec::with_capacity(w * h);
    for &(y0, y1, wy0, wy1) in &ys {
        for &(x0, x1, wx0, wx1) in &xs {
            let row = |y: usize| logits[y * LOW + x0] * wx0 + logits[y * LOW + x1] * wx1;
            out.push(row(y0) * wy0 + row(y1) * wy1);
        }
    }
    out
}

fn labeled(c: &Clip, found: &[Found]) -> Vec<u8> {
    let size = (c.width, c.height);
    let full: Vec<Vec<f32>> = (found.iter())
        .map(|f| {
            if f.logits.len() != LOW * LOW {
                fail(&format!("a map of {} values", f.logits.len()));
            }
            scaled(&f.logits, size)
        })
        .collect();
    (0..c.width * c.height)
        .map(|p| {
            let mut best = (0, f32::NEG_INFINITY);
            for (k, v) in full.iter().enumerate() {
                if v[p] > best.1 {
                    best = (k, v[p]);
                }
            }
            match best.1 > 0.0 {
                true => c.ids[best.0],
                false => 0,
            }
        })
        .collect()
}

fn subjects(c: &Clip) -> Vec<Vec<Click>> {
    (c.points.iter())
        .map(|&(x, y)| {
            vec![Click {
                at: [x as f64 / c.width as f64, y as f64 / c.height as f64],
                positive: true,
            }]
        })
        .collect()
}

fn clicked(o: &Options, clips: &[String]) {
    println!();
    println!("clicks on frame 0, x and y in pixels from the top left:");
    for name in clips {
        let c = clip(&o.data, name);
        let at: Vec<String> = (c.ids.iter().zip(&c.points))
            .map(|(id, (x, y))| format!("object {id} at {x},{y}"))
            .collect();
        println!("  {name}: {}", at.join("; "));
    }
}

struct Ran {
    first: f64,
    times: Vec<f64>,
    labels: Vec<Vec<u8>>,
}

fn tracked(o: &Options, size: Size, c: &Clip, paths: &[PathBuf], label: bool) -> Ran {
    let (w, h) = (c.width as u32, c.height as u32);
    let fault = |e: vidcut_av::Error| -> ! { fail(&format!("{}: {e}", c.name)) };
    let picture0 = picture(&paths[0], (c.width, c.height));
    let start = Instant::now();
    let (mut track, found) = Track::start(
        &o.models,
        size,
        (w, h, &picture0),
        &subjects(c),
        paths.len(),
    )
    .unwrap_or_else(|e| fault(e));
    let first = start.elapsed().as_secs_f64();
    let mut ran = Ran {
        first,
        times: Vec::new(),
        labels: Vec::new(),
    };
    if label {
        ran.labels.push(labeled(c, &found));
    }
    for p in &paths[1..] {
        let pixels = picture(p, (c.width, c.height));
        let at = Instant::now();
        let found = (track.next((w, h, &pixels))).unwrap_or_else(|e| fault(e));
        ran.times.push(at.elapsed().as_secs_f64());
        if label {
            ran.labels.push(labeled(c, &found));
        }
    }
    ran
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    match n % 2 {
        1 => values[n / 2],
        _ => (values[n / 2 - 1] + values[n / 2]) / 2.0,
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn boundary(seg: &[bool], (w, h): (usize, usize)) -> Vec<bool> {
    let at = |x: usize, y: usize| x < w && y < h && seg[y * w + x];
    let mut b = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let s = seg[y * w + x];
            let (e, south, se) = (at(x + 1, y), at(x, y + 1), at(x + 1, y + 1));
            b[y * w + x] = match (x + 1 == w, y + 1 == h) {
                (true, true) => false,
                (true, false) => s ^ south,
                (false, true) => s ^ e,
                (false, false) => (s ^ e) | (s ^ south) | (s ^ se),
            };
        }
    }
    b
}

fn disk(radius: i64) -> Vec<(i64, i64)> {
    let r = -radius..=radius;
    (r.clone())
        .flat_map(|y| r.clone().map(move |x| (x, y)))
        .filter(|(x, y)| x * x + y * y <= radius * radius)
        .collect()
}

fn dilated(b: &[bool], (w, h): (usize, usize), disk: &[(i64, i64)]) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for (i, _) in b.iter().enumerate().filter(|(_, on)| **on) {
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for &(dx, dy) in disk {
            let (u, v) = (x + dx, y + dy);
            if (0..w as i64).contains(&u) && (0..h as i64).contains(&v) {
                out[v as usize * w + u as usize] = true;
            }
        }
    }
    out
}

fn count(a: &[bool], b: &[bool]) -> usize {
    a.iter().zip(b).filter(|(x, y)| **x && **y).count()
}

fn jaccard(fg: &[bool], gt: &[bool]) -> f64 {
    let inter = count(fg, gt);
    let sum = fg.iter().filter(|v| **v).count() + gt.iter().filter(|v| **v).count();
    match inter == sum {
        true => 1.0,
        false => inter as f64 / (sum - inter) as f64,
    }
}

fn boundary_f(fg: &[bool], gt: &[bool], size: (usize, usize), disk: &[(i64, i64)]) -> f64 {
    let (fb, gb) = (boundary(fg, size), boundary(gt, size));
    let (fd, gd) = (dilated(&fb, size, disk), dilated(&gb, size, disk));
    let n_fg = fb.iter().filter(|v| **v).count();
    let n_gt = gb.iter().filter(|v| **v).count();
    let (precision, recall) = match (n_fg, n_gt) {
        (0, 0) => (1.0, 1.0),
        (0, _) => (1.0, 0.0),
        (_, 0) => (0.0, 1.0),
        _ => (
            count(&fb, &gd) as f64 / n_fg as f64,
            count(&gb, &fd) as f64 / n_gt as f64,
        ),
    };
    match precision + recall == 0.0 {
        true => 0.0,
        false => 2.0 * precision * recall / (precision + recall),
    }
}

fn scored(c: &Clip, labels: &[Vec<u8>]) -> Vec<(f64, f64)> {
    let size = (c.width, c.height);
    let diagonal = ((c.width * c.width + c.height * c.height) as f64).sqrt();
    let disk = disk((BOUNDARY * diagonal).ceil() as i64);
    let mut in_truth = BTreeSet::new();
    let mut in_labels = BTreeSet::new();
    let mut iou: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
    let mut bf: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
    for k in 1..c.truth.len().saturating_sub(1) {
        let (gt, pr) = (&c.truth[k], &labels[k]);
        in_truth.extend(gt.iter().copied().filter(|&v| v != 0));
        in_labels.extend(pr.iter().copied().filter(|&v| v != 0));
        for &id in in_truth.union(&in_labels) {
            let a: Vec<bool> = pr.iter().map(|&v| v == id).collect();
            let b: Vec<bool> = gt.iter().map(|&v| v == id).collect();
            iou.entry(id).or_default().push(jaccard(&a, &b));
            bf.entry(id)
                .or_default()
                .push(boundary_f(&a, &b, size, &disk));
        }
    }
    (in_truth.iter())
        .map(|id| (mean(&iou[id]) * 100.0, mean(&bf[id]) * 100.0))
        .collect()
}

fn table(title: &str, rows: &[Scored]) {
    println!();
    println!("{title}");
    println!(
        "{:<20} {:>7} {:>6} {:>6} {:>6} {:>6} {:>9}",
        "clip", "objects", "frames", "J&F", "J", "F", "s/frame"
    );
    let row = |name: &str, objects: &[(f64, f64)], frames: usize, per: Option<f64>| {
        let j = mean(&objects.iter().map(|o| o.0).collect::<Vec<_>>());
        let f = mean(&objects.iter().map(|o| o.1).collect::<Vec<_>>());
        let per = per.map_or(String::new(), |s| format!("{s:.3}"));
        println!(
            "{name:<20} {:>7} {frames:>6} {:>6.1} {j:>6.1} {f:>6.1} {per:>9}",
            objects.len(),
            (j + f) / 2.0
        );
    };
    for r in rows {
        row(&r.clip, &r.objects, r.frames, r.per_frame);
    }
    let all: Vec<(f64, f64)> = rows.iter().flat_map(|r| r.objects.clone()).collect();
    let frames = rows.iter().map(|r| r.frames).sum();
    row("total", &all, frames, None);
}

fn quality(o: &Options, size: Size, clips: &[String]) {
    let mut rows = Vec::new();
    for name in clips {
        let c = clip(&o.data, name);
        let mut ran = tracked(o, size, &c, &frames(&o.data, &c), true);
        rows.push(Scored {
            clip: c.name.clone(),
            frames: c.truth.len(),
            objects: scored(&c, &ran.labels),
            per_frame: Some(median(&mut ran.times)),
        });
    }
    table(
        &format!(
            "{}: quality, one pass (s/frame: median time of a tracked frame)",
            named(size)
        ),
        &rows,
    );
}

fn speed(o: &Options, size: Size) {
    if o.runs == 0 || o.speed.is_empty() {
        return;
    }
    println!();
    println!(
        "{}: speed, runs on each clip: {}; each run loads the model again",
        named(size),
        o.runs
    );
    println!(
        "{:<14} {:>3} {:>12} {:>6} {:>13} {:>11} {:>8} {:>8} {:>13}",
        "clip",
        "run",
        "started",
        "frames",
        "load+first s",
        "s/frame",
        "wall s",
        "CPU s",
        "peak RAM GB"
    );
    for name in &o.speed {
        let c = clip(&o.data, name);
        let paths = frames(&o.data, &c);
        let mut firsts = Vec::new();
        let mut pers = Vec::new();
        for run in 1..=o.runs {
            mask::unload();
            let started = clock();
            let cpu = vidcut_av::cpu_seconds();
            let start = Instant::now();
            let mut ran = tracked(o, size, &c, &paths, false);
            let wall = start.elapsed().as_secs_f64();
            let cpu = vidcut_av::cpu_seconds() - cpu;
            let per = median(&mut ran.times);
            println!(
                "{name:<14} {run:>3} {started:>12} {:>6} {:>13.2} {per:>11.3} {wall:>8.1} {cpu:>8.1} {:>13}",
                paths.len(),
                ran.first,
                gigabytes(vidcut_av::peak_memory())
            );
            firsts.push(ran.first);
            pers.push(per);
        }
        println!(
            "{name:<14} median of {} runs: load and first frame {:.2} s, {:.3} s per frame",
            o.runs,
            median(&mut firsts),
            median(&mut pers)
        );
    }
}

fn gigabytes(bytes: Option<u64>) -> String {
    bytes.map_or("unknown".into(), |b| {
        format!("{:.2}", b as f64 / f64::from(1u32 << 30))
    })
}

fn score_only(o: &Options, clips: &[String], dir: &Path) {
    let rows: Vec<Scored> = (clips.iter())
        .map(|name| {
            let c = clip(&o.data, name);
            let labels: Vec<Vec<u8>> = (files(&dir.join(name), "png").iter())
                .map(|p| indices(p))
                .map(|(w, h, v)| match (w, h) == (c.width, c.height) {
                    true => v,
                    false => fail(&format!("{name}: labels of {w}x{h}")),
                })
                .collect();
            if labels.len() != c.truth.len() {
                fail(&format!(
                    "{name}: {} labels for {} annotations",
                    labels.len(),
                    c.truth.len()
                ));
            }
            Scored {
                clip: c.name.clone(),
                frames: c.truth.len(),
                objects: scored(&c, &labels),
                per_frame: None,
            }
        })
        .collect();
    table(&format!("labels of {}", dir.display()), &rows);
}

fn main() {
    let o = options();
    vidcut_av::init();
    let clips = o.clips.clone().unwrap_or_else(|| val_clips(&o.data));
    let given: Vec<String> = std::env::args().skip(1).collect();
    println!("Magic Mask benchmark (mask_bench)");
    machine();
    println!(
        "options: {}",
        match given.is_empty() {
            true => "none".to_string(),
            false => given.join(" "),
        }
    );
    match &o.clips {
        None => println!("data: DAVIS 2017 val 480p, {} clips", clips.len()),
        Some(_) => println!("data: DAVIS 2017 480p, clips {}", clips.join(",")),
    }
    println!("what each number means: docs/tools.md, Magic Mask benchmark");
    if o.clicks {
        clicked(&o, &clips);
    }
    if let Some(dir) = &o.score {
        score_only(&o, &clips, dir);
        return;
    }
    if let Err(e) = mask::gpu_checked(true) {
        fail(&e.to_string());
    }
    for &size in &o.sizes {
        if let Err(e) = mask::get_ready(&o.models, size, o.download) {
            fail(&e.to_string());
        }
        if o.speed_runs {
            speed(&o, size);
        }
        if o.quality_pass {
            quality(&o, size, &clips);
        }
        println!();
        println!(
            "{}: peak RAM of the process so far {} GB",
            named(size),
            gigabytes(vidcut_av::peak_memory())
        );
    }
}
