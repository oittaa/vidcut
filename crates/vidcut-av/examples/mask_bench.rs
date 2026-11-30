use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use vidcut_av::decode::VideoReader;
use vidcut_av::ffmpeg::format::Pixel;
use vidcut_av::ffmpeg::frame;
use vidcut_av::ffmpeg::software::scaling::{Context, Flags};
use vidcut_av::mask::{Click, Found, Size, Track, get_ready, needed};

const SYNTH_W: u32 = 1280;
const SYNTH_H: u32 = 720;
const MASK_SIDE: usize = 256;
const MASK_PIXELS: usize = MASK_SIDE * MASK_SIDE;

fn parse_size(s: &str) -> Size {
    match s {
        "tiny" => Size::Tiny,
        _ => Size::Large,
    }
}

fn size_name(s: Size) -> &'static str {
    match s {
        Size::Tiny => "tiny",
        Size::Large => "large",
    }
}

fn parse_subjects(args: &[String]) -> Vec<Vec<Click>> {
    args.iter()
        .map(|s| {
            s.split(';')
                .map(|c| {
                    let p: Vec<&str> = c.split(',').collect();
                    Click {
                        at: [p[0].parse().unwrap(), p[1].parse().unwrap()],
                        positive: p[2] == "+",
                    }
                })
                .collect()
        })
        .collect()
}

fn load_image(path: &Path) -> (u32, u32, Vec<[f32; 3]>) {
    let mut reader = VideoReader::open(path).unwrap();
    let src = reader.next_frame().unwrap().unwrap();
    let (w, h) = (src.width(), src.height());
    let mut sws =
        Context::get(src.format(), w, h, Pixel::GBRPF32LE, w, h, Flags::BILINEAR).unwrap();
    let mut dst = frame::Video::empty();
    sws.run(&src, &mut dst).unwrap();
    let (w_u, h_u) = (w as usize, h as usize);
    let val = |plane: usize, x: usize, y: usize| {
        let at = y * dst.stride(plane) + 4 * x;
        let b = &dst.data(plane)[at..at + 4];
        f32::from_le_bytes([b[0], b[1], b[2], b[3]])
    };
    let mut pixels = Vec::with_capacity(w_u * h_u);
    for y in 0..h_u {
        for x in 0..w_u {
            pixels.push([val(2, x, y), val(0, x, y), val(1, x, y)]);
        }
    }
    (w, h, pixels)
}

fn load_davis(dir: &Path, count: usize) -> (u32, u32, Vec<Vec<[f32; 3]>>) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("png"))
        })
        .collect();
    paths.sort();
    paths.truncate(count);
    let mut size = (0, 0);
    let frames = paths
        .iter()
        .map(|p| {
            let (w, h, px) = load_image(p);
            size = (w, h);
            px
        })
        .collect();
    (size.0, size.1, frames)
}

fn run_track(args: &[String]) {
    let dir = PathBuf::from(&args[0]);
    let size = parse_size(&args[1]);
    let raw = std::fs::read(&args[2]).unwrap();
    let w: u32 = args[3].parse().unwrap();
    let h: u32 = args[4].parse().unwrap();
    let n: usize = args[5].parse().unwrap();
    let out = PathBuf::from(&args[6]);
    let rest = match args.get(7).map(String::as_str) {
        Some("gpu" | "cpu") => &args[8..],
        _ => &args[7..],
    };
    let subjects = parse_subjects(rest);
    let f = |c: &[u8], i: usize| f32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]);
    let px: Vec<[f32; 3]> = raw
        .as_chunks::<12>()
        .0
        .iter()
        .map(|c| [f(c, 0), f(c, 4), f(c, 8)])
        .collect();
    let per = (w * h) as usize;
    std::fs::create_dir_all(&out).unwrap();
    let write = |frame: usize, found: &[Found]| {
        for (i, s) in found.iter().enumerate() {
            let b: Vec<u8> = s.logits.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(out.join(format!("{frame:05}-{i}.f32")), b).unwrap();
        }
    };
    let t = Instant::now();
    let (mut track, found) = Track::start(&dir, size, (w, h, &px[..per]), &subjects, n).unwrap();
    write(0, &found);
    for frame in 1..n {
        let found = track
            .next((w, h, &px[frame * per..(frame + 1) * per]))
            .unwrap();
        write(frame, &found);
    }
    eprintln!(
        "{n} frames, {} subjects: {:.3} s per frame",
        subjects.len(),
        t.elapsed().as_secs_f64() / n as f64
    );
}

fn run_profile(args: &[String]) {
    let dir = PathBuf::from(&args[0]);
    let size = parse_size(&args[1]);
    let davis = PathBuf::from(&args[2]);
    let n: usize = args[3].parse().unwrap();
    let subjects = parse_subjects(&args[4..]);
    let (w, h, frames) = load_davis(&davis, n);
    let t0 = Instant::now();
    let (mut track, _) = Track::start(&dir, size, (w, h, &frames[0]), &subjects, n).unwrap();
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = Instant::now();
    for frame in frames.iter().skip(1) {
        let _ = track.next((w, h, frame)).unwrap();
    }
    let steady_total_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let steady_frames = (frames.len() - 1).max(1) as f64;
    let steady_ms = steady_total_ms / steady_frames;
    let fps = 1000.0 / steady_ms;
    println!(
        "{} ({w}x{h}, {} frames, {} subjects): frame0={first_ms:.2}ms steady={steady_ms:.2}ms/frame ({fps:.2} fps)",
        args[1],
        frames.len(),
        subjects.len()
    );
}

fn synthetic_frames(count: usize, two_subjects: bool) -> (Vec<Vec<[f32; 3]>>, Vec<Vec<Click>>) {
    let (w, h) = (SYNTH_W as usize, SYNTH_H as usize);
    let wf = w as f32;
    let hf = h as f32;
    let rx1 = 0.095 * wf;
    let ry1 = 0.16 * hf;
    let hx2 = 0.085 * wf;
    let hy2 = 0.14 * hf;
    let mut frames = Vec::with_capacity(count);
    for step in 0..count {
        let t = step as f32;
        let cx1 = (0.28 + 0.14 * (t * 0.10).sin()) * wf;
        let cy1 = (0.36 + 0.04 * (t * 0.25).sin()) * hf;
        let cx2 = (0.72 - 0.14 * (t * 0.10).sin()) * wf;
        let cy2 = (0.66 - 0.04 * (t * 0.25).sin()) * hf;
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let yf = y as f32 + 0.5;
            let u = yf / hf;
            let gx = (y % 48) < 2;
            for x in 0..w {
                let xf = x as f32 + 0.5;
                let s = xf / wf;
                let grid = if gx || (x % 48) < 2 { 0.05 } else { 0.0 };
                let base = 0.08 + 0.07 * s + 0.07 * u + grid;
                let mut rgb = [base, base + 0.01, base + 0.03];
                let dx1 = (xf - cx1) / rx1;
                let dy1 = (yf - cy1) / ry1;
                let r1 = dx1 * dx1 + dy1 * dy1;
                if r1 <= 1.0 {
                    let stripe = ((((xf - cx1) + (yf - cy1)) / 18.0).sin()) * 0.08;
                    let rim = if r1 > 0.78 { -0.06 } else { 0.0 };
                    rgb = [
                        (0.84 + stripe + rim).clamp(0.0, 1.0),
                        (0.32 + 0.5 * stripe + rim).clamp(0.0, 1.0),
                        (0.14 + 0.3 * stripe).clamp(0.0, 1.0),
                    ];
                }
                if two_subjects {
                    let dx2 = (xf - cx2).abs() / hx2;
                    let dy2 = (yf - cy2).abs() / hy2;
                    if dx2 <= 1.0 && dy2 <= 1.0 {
                        let corner = (dx2 - 0.78).max(0.0).powi(2) + (dy2 - 0.78).max(0.0).powi(2);
                        if corner <= 0.22 * 0.22 {
                            let shade = 0.08 * (dx2 - dy2);
                            rgb = [
                                (0.14 + 0.04 * (1.0 - dy2)).clamp(0.0, 1.0),
                                (0.72 + shade).clamp(0.0, 1.0),
                                (0.90 + 0.5 * shade).clamp(0.0, 1.0),
                            ];
                        }
                    }
                }
                px.push(rgb);
            }
        }
        frames.push(px);
    }
    let mut subjects = vec![vec![Click {
        at: [0.28, 0.36],
        positive: true,
    }]];
    if two_subjects {
        subjects.push(vec![Click {
            at: [0.72, 0.66],
            positive: true,
        }]);
    }
    (frames, subjects)
}

struct BenchStats {
    frame0_ms: f64,
    steady_ms: f64,
    fullbank_ms: f64,
    cov_pct: f64,
    min_obj: f32,
    non_finite: bool,
}

fn eval_found(found: &[Found], logits_out: Option<&mut Vec<u8>>) -> (usize, usize, f32, bool) {
    let mut pos = 0usize;
    let mut total = 0usize;
    let mut min_obj = f32::INFINITY;
    let mut non_finite = false;
    let mut out = logits_out;
    for s in found {
        if !s.object.is_finite() {
            non_finite = true;
        } else {
            min_obj = min_obj.min(s.object);
        }
        for &v in &s.logits {
            if !v.is_finite() {
                non_finite = true;
            } else if v > 0.0 {
                pos += 1;
            }
            if let Some(buf) = out.as_deref_mut() {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        total += s.logits.len();
    }
    (pos, total, min_obj, non_finite)
}

fn measure_one(
    dir: &Path,
    size: Size,
    frames: &[Vec<[f32; 3]>],
    subjects: &[Vec<Click>],
    dump_path: Option<&Path>,
) -> BenchStats {
    let n = frames.len();
    let mut raw = dump_path.map(|_| Vec::with_capacity(n * subjects.len() * MASK_PIXELS * 4));
    let t0 = Instant::now();
    let (mut track, first) =
        Track::start(dir, size, (SYNTH_W, SYNTH_H, &frames[0]), subjects, n).unwrap();
    let frame0_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (mut pos, mut total, mut min_obj, mut non_finite) = eval_found(&first, raw.as_mut());
    let mut step_ms = Vec::with_capacity(n.saturating_sub(1));
    for frame in frames.iter().skip(1) {
        let t = Instant::now();
        let found = track.next((SYNTH_W, SYNTH_H, frame)).unwrap();
        step_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        let (p, tot, mo, nf) = eval_found(&found, raw.as_mut());
        pos += p;
        total += tot;
        min_obj = min_obj.min(mo);
        non_finite |= nf;
    }
    if let (Some(path), Some(bytes)) = (dump_path, raw) {
        std::fs::write(path, bytes).unwrap();
    }
    let steady_ms = step_ms.iter().sum::<f64>() / step_ms.len().max(1) as f64;
    let fullbank_ms = if step_ms.len() >= 7 {
        let tail = &step_ms[6..];
        tail.iter().sum::<f64>() / tail.len() as f64
    } else {
        steady_ms
    };
    let cov_pct = 100.0 * pos as f64 / total.max(1) as f64;
    if non_finite || min_obj <= 0.0 {
        eprintln!(
            "warning: {} {} subj check failed (min_obj={min_obj:.3}, non_finite={non_finite})",
            size_name(size),
            subjects.len()
        );
    }
    BenchStats {
        frame0_ms,
        steady_ms,
        fullbank_ms,
        cov_pct,
        min_obj,
        non_finite,
    }
}

fn print_banner() {
    let on = vidcut_av::screen::offscreen().unwrap_or_else(|e| {
        eprintln!("no offscreen GPU: {e}");
        std::process::exit(1);
    });
    let (feats, shared, coop) = on.compute_info();
    let ref_math = std::env::var("VIDCUT_GPU_MATH").is_ok_and(|v| v == "ref");
    let no_coop = std::env::var("VIDCUT_GPU_COOP").is_ok_and(|v| v == "0");
    let f16 = !ref_math && feats.contains(wgpu::Features::SHADER_F16);
    let subgroup = !ref_math && feats.contains(wgpu::Features::SUBGROUP);
    let coop_str = match coop {
        Some(t) if !ref_math && !no_coop => format!("{t}x{t}"),
        _ => "none".into(),
    };
    println!(
        "system: {}/{} | adapter: {} ({:?})",
        std::env::consts::OS,
        std::env::consts::ARCH,
        on.adapter.name,
        on.adapter.backend
    );
    println!("compute: f16={f16} subgroup={subgroup} coop={coop_str} shared={shared}");
    let overrides: Vec<String> = [
        "VIDCUT_GPU_MATH",
        "VIDCUT_GPU_COOP",
        "VIDCUT_GPU_CONV",
        "VIDCUT_GPU_CHECKED",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
    .collect();
    if !overrides.is_empty() {
        println!("env: {}", overrides.join(" "));
    }
}

fn run_bench_dump(args: &[String]) {
    let size = parse_size(&args[0]);
    let frames_n: usize = args[1].parse().unwrap();
    let subjects_n: usize = args[2].parse().unwrap();
    let dir = PathBuf::from(&args[3]);
    let out = PathBuf::from(&args[4]);
    let (frames, subjects) = synthetic_frames(frames_n, subjects_n > 1);
    let st = measure_one(&dir, size, &frames, &subjects, Some(&out));
    println!(
        "STATS {:.4} {:.4} {:.4} {:.4} {:.4} {}",
        st.frame0_ms, st.steady_ms, st.fullbank_ms, st.cov_pct, st.min_obj, st.non_finite
    );
}

fn parse_stats_line(stdout: &str) -> BenchStats {
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("STATS ") {
            let p: Vec<&str> = rest.split_whitespace().collect();
            return BenchStats {
                frame0_ms: p[0].parse().unwrap(),
                steady_ms: p[1].parse().unwrap(),
                fullbank_ms: p[2].parse().unwrap(),
                cov_pct: p[3].parse().unwrap(),
                min_obj: p[4].parse().unwrap(),
                non_finite: p[5].parse().unwrap(),
            };
        }
    }
    panic!("missing STATS line in child output:\n{stdout}");
}

fn read_logits(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn logits_iou(a: &[f32], b: &[f32], frames: usize, subjects: usize) -> (f64, f64) {
    let mut sum = 0.0;
    let mut worst = 1.0f64;
    let total = frames * subjects;
    for i in 0..total {
        let s = i * MASK_PIXELS;
        let e = s + MASK_PIXELS;
        let (mut inter, mut uni) = (0usize, 0usize);
        for (&x, &y) in a[s..e].iter().zip(&b[s..e]) {
            let px = x > 0.0;
            let py = y > 0.0;
            if px && py {
                inter += 1;
            }
            if px || py {
                uni += 1;
            }
        }
        let iou = if uni == 0 {
            1.0
        } else {
            inter as f64 / uni as f64
        };
        sum += iou;
        worst = worst.min(iou);
    }
    (sum / total.max(1) as f64, worst)
}

fn spawn_child(
    size: Size,
    frames: usize,
    subjects: usize,
    dir: &Path,
    out: &Path,
    ref_mode: bool,
) -> BenchStats {
    let exe = std::env::current_exe().unwrap();
    let mut cmd = Command::new(exe);
    cmd.args([
        "bench-dump",
        size_name(size),
        &frames.to_string(),
        &subjects.to_string(),
        &dir.to_string_lossy(),
        &out.to_string_lossy(),
    ]);
    if ref_mode {
        cmd.env("VIDCUT_GPU_MATH", "ref")
            .env("VIDCUT_GPU_CHECKED", "1");
    } else {
        cmd.env_remove("VIDCUT_GPU_MATH")
            .env_remove("VIDCUT_GPU_CHECKED");
    }
    let out = cmd.output().unwrap();
    if !out.status.success() {
        eprintln!(
            "child benchmark failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        std::process::exit(1);
    }
    parse_stats_line(&String::from_utf8_lossy(&out.stdout))
}

fn run_bench(args: &[String]) {
    let mut want_size: Option<Vec<Size>> = None;
    let mut download = false;
    let mut frames_n = 16usize;
    let mut subjects_list = vec![1usize, 2usize];
    let mut models_dir = vidcut_core::dirs::models();
    let mut compare = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "tiny" => want_size = Some(vec![Size::Tiny]),
            "large" => want_size = Some(vec![Size::Large]),
            "all" => want_size = Some(vec![Size::Tiny, Size::Large]),
            "--download" => download = true,
            "--compare" => compare = true,
            "--frames" => {
                i += 1;
                frames_n = args
                    .get(i)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(16)
                    .max(2);
            }
            "--subjects" => {
                i += 1;
                let s: usize = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(1);
                subjects_list = vec![s.clamp(1, 2)];
            }
            "--models" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    models_dir = PathBuf::from(p);
                }
            }
            other => {
                eprintln!("unknown option: {other}");
                eprintln!(
                    "usage: mask_bench [tiny|large|all] [--download] [--frames N] [--subjects 1|2] [--models DIR] [--compare]"
                );
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let sizes = match want_size {
        Some(list) => list,
        None => {
            let have: Vec<Size> = [Size::Tiny, Size::Large]
                .into_iter()
                .filter(|&s| needed(&models_dir, s).is_empty())
                .collect();
            if !have.is_empty() {
                have
            } else if download {
                vec![Size::Tiny]
            } else {
                eprintln!(
                    "no SAM 2.1 model found in {}; pass --download to fetch tiny, or --models DIR",
                    models_dir.display()
                );
                std::process::exit(2);
            }
        }
    };

    for &size in &sizes {
        if let Err(e) = get_ready(&models_dir, size, download) {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }

    print_banner();
    println!("scene: {SYNTH_W}x{SYNTH_H} synthetic, {frames_n} frames");

    if compare {
        println!(
            "{:<7} {:>4} {:>9} {:>9} {:>8} {:>9} {:>9} {:>9}",
            "model", "subj", "ref_ms", "fast_ms", "speedup", "fast_fps", "mean_iou", "worst_iou"
        );
        let pid = std::process::id();
        for &size in &sizes {
            for &subj in &subjects_list {
                let p_fast = std::env::temp_dir().join(format!(
                    "vidcut-mb-fast-{pid}-{}-{subj}.f32",
                    size_name(size)
                ));
                let p_ref = std::env::temp_dir().join(format!(
                    "vidcut-mb-ref-{pid}-{}-{subj}.f32",
                    size_name(size)
                ));
                let fast = spawn_child(size, frames_n, subj, &models_dir, &p_fast, false);
                let ref_s = spawn_child(size, frames_n, subj, &models_dir, &p_ref, true);
                let a = read_logits(&p_fast);
                let b = read_logits(&p_ref);
                let _ = std::fs::remove_file(&p_fast);
                let _ = std::fs::remove_file(&p_ref);
                let (mean_iou, worst_iou) = logits_iou(&a, &b, frames_n, subj);
                println!(
                    "{:<7} {:>4} {:>9.2} {:>9.2} {:>7.2}x {:>9.2} {:>9.4} {:>9.4}",
                    size_name(size),
                    subj,
                    ref_s.fullbank_ms,
                    fast.fullbank_ms,
                    ref_s.fullbank_ms / fast.fullbank_ms,
                    1000.0 / fast.fullbank_ms,
                    mean_iou,
                    worst_iou
                );
            }
        }
        return;
    }

    println!(
        "{:<7} {:>4} {:>9} {:>10} {:>10} {:>8} {:>7} {:>8}",
        "model", "subj", "frame0", "steady", "fullbank", "fps", "cov%", "min_obj"
    );
    let scene1 = synthetic_frames(frames_n, false);
    let scene2 = synthetic_frames(frames_n, true);
    for &size in &sizes {
        for &subj in &subjects_list {
            let (frames, subjects) = if subj == 1 { &scene1 } else { &scene2 };
            let st = measure_one(&models_dir, size, frames, subjects, None);
            println!(
                "{:<7} {:>4} {:>7.2}ms {:>8.2}ms {:>8.2}ms {:>8.2} {:>6.2}% {:>8.2}",
                size_name(size),
                subj,
                st.frame0_ms,
                st.steady_ms,
                st.fullbank_ms,
                1000.0 / st.fullbank_ms,
                st.cov_pct,
                st.min_obj
            );
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("track") => run_track(&args[1..]),
        Some("profile") => run_profile(&args[1..]),
        Some("bench-dump") => run_bench_dump(&args[1..]),
        Some(_) if args.len() >= 8 && !args.iter().any(|a| a.starts_with("--")) => run_track(&args),
        _ => run_bench(&args),
    }
}
