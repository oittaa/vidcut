use std::path::PathBuf;
use std::time::Instant;

use vidcut_export::export;
use vidcut_media::decode::VideoReader;
use vidcut_media::ffmpeg::format::Pixel;
use vidcut_media::ffmpeg::frame;
use vidcut_plan::render::{RenderPlan, VideoPiece};
use vidcut_project::export::{ExportOverride, ExportSettings, apply_overrides};
use vidcut_project::time::Rational;
use vidcut_render::video::{Sizes, VideoFrames};
use vidcut_settings::presets::builtin_presets;

fn psnr_y(a: &frame::Video, b: &frame::Video) -> f64 {
    let (w, h) = (a.width() as usize, a.height() as usize);
    let (da, db) = (a.data(0), b.data(0));
    let (sa, sb) = (a.stride(0), b.stride(0));
    let mut se = 0u64;
    for y in 0..h {
        for x in 0..w {
            let d = i64::from(da[y * sa + x]) - i64::from(db[y * sb + x]);
            se += (d * d) as u64;
        }
    }
    let mse = se as f64 / (w * h) as f64;
    if mse == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, start, secs, codec, encoder, mbps, rest @ ..] = &args[..] else {
        eprintln!("usage: passes FILE START_S SECONDS CODEC ENCODER MBPS [key=value…]");
        std::process::exit(2);
    };
    let path = PathBuf::from(file);
    let info = vidcut_media::probe::probe(&path, None).expect("probe");
    let v = info.video.expect("video");
    let fps = Rational::new(i64::from(v.avg_frame_rate.0), i64::from(v.avg_frame_rate.1)).unwrap();
    let start = (start.parse::<f64>().unwrap() * fps.as_f64()).round() as i64;
    let frames = (secs.parse::<f64>().unwrap() * fps.as_f64()).round() as i64;
    let piece = VideoPiece::Source {
        input_lut: None,
        pace: Default::default(),
        media: Some(vidcut_project::model::NextIds::first().alloc_media()),
        path: path.clone().into(),
        origin: v.first_frame_time.unwrap_or(0.0),
        source_frame: start,
        phase: 0.0,
        per_frame: Rational::ONE,
        media_frames: None,
        frames,
        image: None,
        color_space: Default::default(),
        alpha_mode: Default::default(),
        upscale: Default::default(),
        retime: vidcut_project::model::Retime::Nearest,
        placed: Vec::new(),
        cache: Default::default(),
        excluded: false,
        made: None,
        camera_raw: None,
    };
    let plan = RenderPlan {
        output_lut: None,
        timeline_grade: None,
        fields: false,
        fonts: Vec::new(),
        resize_filter: Default::default(),
        fps,
        width: v.width,
        height: v.height,
        sample_rate: 48_000,
        channels: 2,
        frames,
        video: vec![piece.clone()],
        audio: vec![],
        ducking: vec![],
        strips: vec![],
        buses: Vec::new(),
        bus: 0,
        range: (0, frames),
        lead: 0,
        name: "passes".into(),
        colors: vidcut_project::model::TimelineSpace::Sdr,
        output_colors: None,
    };
    let mut settings: ExportSettings = builtin_presets()
        .into_iter()
        .find(|p| p.name == "h264-master")
        .unwrap()
        .settings;
    settings.container = vidcut_project::export::Container::Mkv;
    settings.audio = None;
    let rate = match mbps.strip_prefix('q') {
        Some(q) => vec![format!("video.quality={q}"), "video.bitrate=null".into()],
        None => vec![
            format!(
                "video.bitrate={}",
                (mbps.parse::<f64>().unwrap() * 1e6) as u64
            ),
            "video.quality=null".into(),
        ],
    };
    let mut sets = vec![
        format!("video.codec={codec}"),
        format!("video.encoder={encoder}"),
        "video.hdr=sdr".into(),
        "video.bit_depth=8".into(),
    ];
    sets.extend(rate);
    sets.extend(rest.iter().map(|s| format!("video.{s}")));
    let sets: Vec<ExportOverride> = sets
        .iter()
        .map(|s| vidcut_json::parse_export_override(s).expect("override"))
        .collect();
    apply_overrides(&mut settings, &sets).expect("settings");
    let dir = std::env::temp_dir().join(format!("vidcut-passes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("out.mkv");
    let available = vidcut_export::export::encode::detect(true);
    let clock = Instant::now();
    let report = export::run(
        &plan,
        &settings,
        &out,
        &available,
        &vidcut_media::control::RenderControl::default(),
        &mut |_| {},
    )
    .expect("export");
    let seconds = clock.elapsed().as_secs_f64();
    let bytes = std::fs::metadata(&out).unwrap().len();
    let got = bytes as f64 * 8.0 / (frames as f64 / fps.as_f64()) / 1e6;
    let target: f64 = mbps.parse().unwrap_or(got);
    let mut source = VideoFrames::new(
        &[piece],
        fps,
        Sizes::whole((v.width, v.height)),
        Pixel::YUV420P,
        vidcut_project::model::TimelineSpace::Sdr,
    );
    let mut reader = VideoReader::open(&out).unwrap();
    let (mut sum, mut worst, mut n) = (0.0, f64::MAX, 0);
    while let Some(f) = reader.next_frame().unwrap() {
        let s = source.next_frame().unwrap().unwrap();
        let p = psnr_y(&s, &f);
        sum += p;
        worst = worst.min(p);
        n += 1;
    }
    println!(
        "{codec} {encoder} {} {}: {got:.3} Mb/s for {target} ({:+.1}%), {seconds:.1} s, \
         PSNR {:.2} dB (worst frame {worst:.2}), passes {:?}",
        report.video_encoder.as_deref().unwrap_or("?"),
        rest.join(" "),
        (got / target - 1.0) * 100.0,
        sum / f64::from(n),
        report.passes,
    );
    let _ = std::fs::remove_dir_all(&dir);
}
