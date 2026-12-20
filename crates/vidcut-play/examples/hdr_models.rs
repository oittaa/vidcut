use vidcut_play::hdr_check::{Clip, Model, Row, coding_name, pictures, run, speed};
use vidcut_project::model::{Hdr, Retime, Upscaler};

fn clips() -> Vec<Clip> {
    let media = vidcut_media::testdata::root().join("media");
    [
        ("hdr10plus-croatia-av1", "B_1.mp4", 16.0),
        (
            "dolby-vision-84-hevc",
            "Test Jellyfin 1080p DV P8.4.mp4",
            8.0,
        ),
        ("bbb-1080p30", "bbb_sunflower_1080p_30fps_normal.mp4", 60.0),
    ]
    .into_iter()
    .map(|(name, file, start)| Clip {
        name: name.into(),
        path: media.join(name).join(file),
        start,
    })
    .collect()
}

fn line(r: &Row) {
    let (s, b) = (&r.score, &r.base);
    println!(
        "{:<22} {:<11} {:<4} {:<32} {:>6.2} {:>6.2} {:>6.2} {:>5.3} {:>6.2} | {:<11} {:>6.2} {:>6.2} {:>6.2} {:>5.3} {:>6.2} | {:>3}",
        r.clip,
        r.test,
        r.coding,
        r.model,
        s.de,
        s.low,
        s.mean,
        s.light,
        s.psnr,
        r.baseline,
        b.de,
        b.low,
        b.mean,
        b.light,
        b.psnr,
        r.frames
    );
}

fn models() -> Vec<Model> {
    if cfg!(target_os = "macos") {
        vec![
            Model::Upscaler(Upscaler::Macos),
            Model::Retime(Retime::Macos),
        ]
    } else {
        vec![
            Model::Upscaler(Upscaler::AiFast),
            Model::Upscaler(Upscaler::AiSlow),
            Model::Retime(Retime::AiFast),
            Model::Retime(Retime::AiSlow),
            Model::Retime(Retime::FrameBlend),
        ]
    }
}

fn name(m: Model) -> &'static str {
    match m {
        Model::Upscaler(u) => u.model_name(),
        Model::Retime(r) => r.model_name(),
    }
}

const FORMS: [Option<Hdr>; 2] = [None, Some(Hdr::Pq)];

fn upscalers() -> Vec<Upscaler> {
    models()
        .into_iter()
        .filter_map(|m| match m {
            Model::Upscaler(u) => Some(u),
            Model::Retime(_) => None,
        })
        .collect()
}

fn retimes() -> Vec<Retime> {
    models()
        .into_iter()
        .filter_map(|m| match m {
            Model::Retime(r) if r != Retime::FrameBlend => Some(r),
            _ => None,
        })
        .collect()
}

fn one_speed(k: usize, form: usize) {
    let clip = &clips()[0];
    let model = models()[k];
    let pipe = coding_name(FORMS[form]);
    let dir = vidcut_storage::models::dir();
    let mb = |b: Option<u64>| b.map_or("n/a".into(), |b| format!("{:.0}", b as f64 / 1048576.0));
    match speed(clip, 30, (model, FORMS[form]), &dir) {
        Ok(s) => {
            println!(
                "{:<32} {:<5} {:>8.1} {:>9} {:>9} {:>3}",
                name(model),
                pipe,
                s.per_frame.as_secs_f64() * 1e3,
                mb(s.resident),
                mb(s.peak),
                s.frames
            );
            if !s.flow.is_zero() {
                let flow = s.flow.as_secs_f64() * 1e3;
                println!(
                    "{:<32} {:<5} {flow:>8.1}",
                    "  of it, the optical flow", pipe
                );
            }
        }
        Err(e) => println!("{:<32} {:<5} error: {e}", name(model), pipe),
    }
}

fn speeds() {
    println!();
    println!(
        "Speed and GPU memory: {} from 16 s, each run in its own process",
        clips()[0].name
    );
    println!("ms/frame: one timed pass after a warm-up, until the GPU is idle");
    println!("resident MB: GPU memory the model keeps after a pass, outputs freed");
    println!("peak MB: highest GPU memory during the timed pass, with all its outputs held");
    println!("both above the level before the model first ran; Vulkan and DX12 only");
    println!("of it, the optical flow: the part of ms/frame in the flow session of macOS");
    println!(
        "{:<32} {:<5} {:>8} {:>9} {:>9} {:>3}",
        "model", "pipe", "ms/frame", "resident", "peak", "n"
    );
    let me = std::env::current_exe().expect("this program");
    for k in 0..models().len() {
        for form in 0..FORMS.len() {
            let out = std::process::Command::new(&me)
                .args(["speed", &k.to_string(), &form.to_string()])
                .output()
                .expect("a run of this program");
            print!("{}", String::from_utf8_lossy(&out.stdout));
        }
    }
}

struct StorageDownload(vidcut_storage::models::Download);

impl vidcut_ai::models::DownloadWriter for StorageDownload {
    fn target(&self) -> &std::path::Path {
        self.0.target()
    }

    fn part(&self) -> &std::path::Path {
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

    fn finish(self: Box<Self>) -> std::io::Result<std::path::PathBuf> {
        self.0.finish()
    }
}

struct StorageUpload(vidcut_storage::models::UploadFile);

impl vidcut_ai::models::UploadGuard for StorageUpload {
    fn path(&self) -> &std::path::Path {
        self.0.path()
    }
}

struct StorageModelStore;

impl vidcut_ai::models::ModelStore for StorageModelStore {
    fn dir(&self) -> std::path::PathBuf {
        vidcut_storage::models::dir()
    }

    fn file_path(&self, dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        vidcut_storage::models::file_path(dir, name)
    }

    fn has_file(&self, dir: &std::path::Path, name: &str, bytes: u64) -> bool {
        vidcut_storage::models::has_file(dir, name, bytes)
    }

    fn runtime_home(&self, dir: &std::path::Path, version: &str) -> std::path::PathBuf {
        vidcut_storage::models::runtime_home(dir, version)
    }

    fn runtime_library(
        &self,
        dir: &std::path::Path,
        version: &str,
        library: &str,
    ) -> std::path::PathBuf {
        vidcut_storage::models::runtime_library(dir, version, library)
    }

    fn has_runtime(&self, dir: &std::path::Path, version: &str, library: &str) -> bool {
        vidcut_storage::models::has_runtime(dir, version, library)
    }

    fn begin_download(
        &self,
        dir: &std::path::Path,
        name: &str,
    ) -> std::io::Result<Box<dyn vidcut_ai::models::DownloadWriter>> {
        vidcut_storage::models::begin_download(dir, name)
            .map(|d| Box::new(StorageDownload(d)) as Box<dyn vidcut_ai::models::DownloadWriter>)
    }

    fn unpack_runtime(
        &self,
        dir: &std::path::Path,
        archive: &std::path::Path,
        version: &str,
        library: &str,
    ) -> std::io::Result<()> {
        vidcut_storage::models::unpack_runtime(dir, archive, version, library)
    }

    fn upload_dir(&self) -> std::io::Result<std::path::PathBuf> {
        vidcut_storage::models::upload_dir()
    }

    fn upload_file(
        &self,
        dir: &std::path::Path,
        name: &str,
    ) -> Box<dyn vidcut_ai::models::UploadGuard> {
        Box::new(StorageUpload(vidcut_storage::models::UploadFile::new(
            dir, name,
        )))
    }
}

static MODEL_STORE: StorageModelStore = StorageModelStore;

fn main() {
    vidcut_ai::models::set_store(&MODEL_STORE);
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "speed" {
        return one_speed(
            args[2].parse().expect("a model"),
            args[3].parse().expect("a pipe"),
        );
    }
    if args.get(1).is_some_and(|a| a == "speeds") {
        return speeds();
    }
    if args.len() == 3 && args[1] == "pictures" {
        let out = std::path::Path::new(&args[2]);
        std::fs::create_dir_all(out).expect("a folder for the pictures");
        for clip in &clips()[..2] {
            let made = pictures(clip, 30, 15, &upscalers(), &vidcut_storage::models::dir())
                .expect("pictures");
            for (name, rgb) in made {
                let file = format!(
                    "{}-{}.rgb48",
                    clip.name,
                    name.split(' ').take(2).collect::<Vec<_>>().join("-")
                );
                std::fs::write(out.join(&file), rgb).expect("a picture file");
                println!("{file}: 1920x1080 RGB48LE");
            }
        }
        return;
    }
    if args.get(1).is_some_and(|a| a == "share") {
        if let Err(e) = vidcut_play::hdr_check::check_sharing(&mut std::io::stdout()) {
            println!("FAIL: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).is_some_and(|a| a == "macos") {
        let dir = vidcut_storage::models::dir();
        if let Err(e) =
            vidcut_play::hdr_check::check_macos(&mut std::io::stdout(), &dir, &clips()[0])
        {
            println!("FAIL: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).is_some_and(|a| a == "float") {
        vidcut_play::hdr_check::check_float(&mut std::io::stdout(), &vidcut_storage::models::dir())
            .expect("float check");
        return;
    }
    let only = args.get(1).map(String::as_str);
    let which = args.get(2).map(String::as_str);
    let upscalers = match (only, which) {
        (Some("retime"), _) => Vec::new(),
        (Some("scale"), Some("fast")) => upscalers()
            .into_iter()
            .filter(|&u| u == Upscaler::AiFast)
            .collect(),
        (Some("scale"), Some("slow")) => upscalers()
            .into_iter()
            .filter(|&u| u == Upscaler::AiSlow)
            .collect(),
        _ => upscalers(),
    };
    let retimes = match only {
        Some("scale") => Vec::new(),
        _ => retimes(),
    };
    let dir = vidcut_storage::models::dir();
    println!("pipes: PQ or HLG and SDR, in 32-bit float; references drawn at 1920x1080");
    println!(
        "dE: mean dE ITP (BT.2124), lower is better; PSNR in dB on code values, higher is better"
    );
    println!("low: mean dE ITP of the 40x40 block means; mean: dE ITP of the frame means");
    println!("Y: mean luminance over the mean luminance of the real frame");
    println!(
        "{:<22} {:<11} {:<4} {:<32} {:>6} {:>6} {:>6} {:>5} {:>6} | {:<11} {:>6} {:>6} {:>6} {:>5} {:>6} | {:>3}",
        "clip",
        "test",
        "code",
        "model",
        "dE",
        "low",
        "mean",
        "Y",
        "PSNR",
        "baseline",
        "dE",
        "low",
        "mean",
        "Y",
        "PSNR",
        "n"
    );
    for clip in clips() {
        if !clip.path.exists() {
            eprintln!(
                "{}: missing; get it with scripts/fetch-test-media.sh {}",
                clip.path.display(),
                clip.name
            );
            continue;
        }
        match run(&clip, 30, (&upscalers, &retimes), &dir) {
            Ok(rows) => rows.iter().for_each(line),
            Err(e) => eprintln!("{}: {e}", clip.name),
        }
    }
}
