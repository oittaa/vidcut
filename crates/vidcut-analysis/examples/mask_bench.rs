use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use vidcut_analysis::mask::{Click, Found, Size, Track, get_ready, needed};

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
    frame_ms: f64,
    mask_pct: f64,
    min_obj: f32,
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
    let avg = |s: &[f64]| s.iter().sum::<f64>() / s.len().max(1) as f64;
    let frame_ms = if step_ms.len() >= 7 {
        avg(&step_ms[6..])
    } else {
        avg(&step_ms)
    };
    let mask_pct = 100.0 * pos as f64 / total.max(1) as f64;
    if non_finite || min_obj <= 0.0 {
        eprintln!(
            "warning: {} {} subj check failed (min_obj={min_obj:.3}, non_finite={non_finite})",
            size_name(size),
            subjects.len()
        );
    }
    BenchStats {
        frame0_ms,
        frame_ms,
        mask_pct,
        min_obj,
    }
}

fn print_banner() {
    let on = vidcut_media::card::offscreen().unwrap_or_else(|e| {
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
    let overrides: Vec<String> = ["VIDCUT_GPU_MATH", "VIDCUT_GPU_COOP", "VIDCUT_GPU_CONV"]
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
    println!("STATS {:.4}", st.frame_ms);
}

fn parse_frame_ms(stdout: &str) -> f64 {
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("STATS ") {
            return rest.trim().parse().unwrap();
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
) -> f64 {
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
        cmd.env("VIDCUT_GPU_MATH", "ref");
    } else {
        cmd.env_remove("VIDCUT_GPU_MATH");
    }
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    for line in stderr.lines() {
        if line.starts_with("warning:") {
            eprintln!("{line}");
        }
    }
    if !out.status.success() {
        eprintln!("child benchmark failed ({}):\n{stderr}", out.status);
        std::process::exit(1);
    }
    parse_frame_ms(&String::from_utf8_lossy(&out.stdout))
}

fn run_bench(args: &[String]) {
    let mut want_size: Option<Vec<Size>> = None;
    let mut download = false;
    let mut frames_n = 16usize;
    let mut subjects_list = vec![1usize, 2usize];
    let mut models_dir = vidcut_storage::models::dir();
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
            "{:<7} {:>4} {:>10} {:>8} {:>9} {:>9}",
            "model", "subj", "ms/frame", "fps", "mean_iou", "worst_iou"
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
                let frame_ms = spawn_child(size, frames_n, subj, &models_dir, &p_fast, false);
                let _ = spawn_child(size, frames_n, subj, &models_dir, &p_ref, true);
                let a = read_logits(&p_fast);
                let b = read_logits(&p_ref);
                let _ = std::fs::remove_file(&p_fast);
                let _ = std::fs::remove_file(&p_ref);
                let (mean_iou, worst_iou) = logits_iou(&a, &b, frames_n, subj);
                println!(
                    "{:<7} {:>4} {:>8.2}ms {:>8.2} {:>9.4} {:>9.4}",
                    size_name(size),
                    subj,
                    frame_ms,
                    1000.0 / frame_ms,
                    mean_iou,
                    worst_iou
                );
            }
        }
        return;
    }

    println!(
        "{:<7} {:>4} {:>10} {:>10} {:>8} {:>7} {:>8}",
        "model", "subj", "frame0", "ms/frame", "fps", "mask%", "min_obj"
    );
    let scene1 = synthetic_frames(frames_n, false);
    let scene2 = synthetic_frames(frames_n, true);
    for &size in &sizes {
        for &subj in &subjects_list {
            let (frames, subjects) = if subj == 1 { &scene1 } else { &scene2 };
            let st = measure_one(&models_dir, size, frames, subjects, None);
            println!(
                "{:<7} {:>4} {:>8.2}ms {:>8.2}ms {:>8.2} {:>6.2}% {:>8.2}",
                size_name(size),
                subj,
                st.frame0_ms,
                st.frame_ms,
                1000.0 / st.frame_ms,
                st.mask_pct,
                st.min_obj
            );
        }
    }
}

struct StorageDownload(vidcut_storage::models::Download);

impl vidcut_ai::models::DownloadWriter for StorageDownload {
    fn target(&self) -> &Path {
        self.0.target()
    }

    fn part(&self) -> &Path {
        self.0.part()
    }

    fn already_present(&self) -> bool {
        self.0.already_present()
    }

    fn open_writer(&self, append: bool) -> std::io::Result<std::fs::File> {
        self.0.open_writer(append)
    }

    fn discard_part(&self) {
        self.0.discard_part();
    }

    fn finish(self: Box<Self>) -> std::io::Result<PathBuf> {
        self.0.finish()
    }
}

struct StorageUpload(vidcut_storage::models::UploadFile);

impl vidcut_ai::models::UploadGuard for StorageUpload {
    fn path(&self) -> &Path {
        self.0.path()
    }
}

struct StorageModelStore;

impl vidcut_ai::models::ModelStore for StorageModelStore {
    fn dir(&self) -> PathBuf {
        vidcut_storage::models::dir()
    }

    fn file_path(&self, dir: &Path, name: &str) -> PathBuf {
        vidcut_storage::models::file_path(dir, name)
    }

    fn has_file(&self, dir: &Path, name: &str, bytes: u64) -> bool {
        vidcut_storage::models::has_file(dir, name, bytes)
    }

    fn runtime_home(&self, dir: &Path, version: &str) -> PathBuf {
        vidcut_storage::models::runtime_home(dir, version)
    }

    fn runtime_library(&self, dir: &Path, version: &str, library: &str) -> PathBuf {
        vidcut_storage::models::runtime_library(dir, version, library)
    }

    fn has_runtime(&self, dir: &Path, version: &str, library: &str) -> bool {
        vidcut_storage::models::has_runtime(dir, version, library)
    }

    fn begin_download(
        &self,
        dir: &Path,
        name: &str,
    ) -> std::io::Result<Box<dyn vidcut_ai::models::DownloadWriter>> {
        vidcut_storage::models::begin_download(dir, name)
            .map(|d| Box::new(StorageDownload(d)) as Box<dyn vidcut_ai::models::DownloadWriter>)
    }

    fn unpack_runtime(
        &self,
        dir: &Path,
        archive: &Path,
        version: &str,
        library: &str,
    ) -> std::io::Result<()> {
        vidcut_storage::models::unpack_runtime(dir, archive, version, library)
    }

    fn upload_dir(&self) -> std::io::Result<PathBuf> {
        vidcut_storage::models::upload_dir()
    }

    fn upload_file(&self, dir: &Path, name: &str) -> Box<dyn vidcut_ai::models::UploadGuard> {
        Box::new(StorageUpload(vidcut_storage::models::UploadFile::new(
            dir, name,
        )))
    }
}

static MODEL_STORE: StorageModelStore = StorageModelStore;

fn main() {
    vidcut_ai::models::set_store(&MODEL_STORE);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bench-dump") => run_bench_dump(&args[1..]),
        _ => run_bench(&args),
    }
}
