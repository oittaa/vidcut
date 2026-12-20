use vidcut_media::fixture::{self, Container, FixtureSpec, Picture, VideoCodec};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: make_fixture CODEC CONTAINER WIDTHxHEIGHT FPS FRAMES [no-audio] [busy] [tc=HH:MM:SS:FF] [g=GOP] [b=BFRAMES] [tff|bff]";
    let [codec, container, size, fps, frames, rest @ ..] = args.as_slice() else {
        panic!("{usage}")
    };
    let codec = match codec.as_str() {
        "h264" => VideoCodec::H264,
        "hevc10" => VideoCodec::Hevc10,
        "prores" => VideoCodec::ProRes422Hq,
        "prores4444" => VideoCodec::ProRes4444,
        "prores4444a" => VideoCodec::ProRes4444Alpha,
        "dnxhr" => VideoCodec::DnxHrHq,
        "vp9" => VideoCodec::Vp9,
        "ffv1" => VideoCodec::Ffv1,
        "av1" => VideoCodec::Av1,
        other => panic!("unknown codec {other}; {usage}"),
    };
    let container = match container.as_str() {
        "mp4" => Container::Mp4,
        "mov" => Container::Mov,
        "mkv" => Container::Mkv,
        "ts" => Container::MpegTs,
        "webm" => Container::Webm,
        other => panic!("unknown container {other}; {usage}"),
    };
    let (w, h) = size.split_once('x').expect(usage);
    let (num, den) = fps.split_once('/').unwrap_or((fps, "1"));
    let mut spec = FixtureSpec::new(
        codec,
        container,
        w.parse().expect(usage),
        h.parse().expect(usage),
        (num.parse().expect(usage), den.parse().expect(usage)),
        frames.parse().expect(usage),
    );
    if rest.iter().any(|a| a == "no-audio") {
        spec = spec.no_audio();
    }
    if rest.iter().any(|a| a == "busy") {
        spec = spec.picture(Picture::Busy);
    }
    if let Some(tc) = rest.iter().find_map(|a| a.strip_prefix("tc=")) {
        spec = spec.timecode(tc);
    }
    if let Some(g) = rest.iter().find_map(|a| a.strip_prefix("g=")) {
        spec = spec.gop(g.parse().expect(usage));
    }
    if let Some(b) = rest.iter().find_map(|a| a.strip_prefix("b=")) {
        spec = spec.bframes(b.parse().expect(usage));
    }
    if rest.iter().any(|a| a == "tff") {
        spec = spec.interlaced(true);
    }
    if rest.iter().any(|a| a == "bff") {
        spec = spec.interlaced(false);
    }
    let started = std::time::Instant::now();
    let dir = vidcut_media::testdata::root().join("fixtures");
    std::fs::create_dir_all(&dir).expect("creating fixture folder");
    let path = dir.join(spec.file_name());
    if !path.exists() {
        let (tmp, file) = vidcut_system::temp::file(&path).expect("creating temp fixture");
        drop(file);
        fixture::generate(&spec, tmp.path()).expect("generating fixture");
        match tmp.keep(&path) {
            Ok(()) => {}
            Err(_) if path.exists() => {}
            Err(e) => panic!("saving fixture: {e}"),
        }
    }
    eprintln!("ready in {:.1} s", started.elapsed().as_secs_f64());
    println!("{}", path.display());
}
