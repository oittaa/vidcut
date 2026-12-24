use vidcut_commands::{
    AnalyzeDuckingAnswer, AnalyzeLoudnessAnswer, AnalyzeRangesEntry, AnalyzeScenesEntry,
    AnalyzeWordsAnswer, AnalyzedWord, MediaAddFolderAnswer, MediaAnswer, MediaDetailsAnswer,
    MediaItemAnswer, MediaRelinkAnswer, MediaTranscribeAnswer, PoolMode, PoolSort, PoolViewAnswer,
    ProxyGenerateAnswer, ProxyRemoveAnswer, Response, StoryboardRenderAnswer, VoicesListAnswer,
    VoicesRemoveAnswer, VoicesRenameAnswer, VoicesSaveAnswer,
};
use vidcut_project::loudness::INTEGRATED_TOLERANCE;
use vidcut_project::model::{BusOrTrack, ClipId, MediaId, TrackId};

use super::export::print_copies;

pub(super) fn print(method: &str, r: &Response, answer: &MediaAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        MediaAnswer::MediaTranscribe(a) => {
            for n in &a.notes {
                eprintln!("vidcut: {n}");
            }
            media_transcribe(a);
        }
        MediaAnswer::AnalyzeWords(a) => {
            if let AnalyzeWordsAnswer::Mix(mix) = a {
                for n in &mix.notes {
                    eprintln!("vidcut: {n}");
                }
            }
            analyze_words(a, r);
        }
        MediaAnswer::MediaList(items) => media_list(items),
        MediaAnswer::MediaDetails(a) => media_details(a),
        MediaAnswer::BinsList(bins) => {
            for b in bins {
                println!("{b}");
            }
        }
        MediaAnswer::AnalyzeSilence(entries) | MediaAnswer::AnalyzeBlack(entries) => {
            analyze_ranges(entries, r);
        }
        MediaAnswer::AnalyzeScenes(entries) => analyze_scenes(entries, r),
        MediaAnswer::AnalyzeLoudness(a) => analyze_loudness(a, r),
        MediaAnswer::AnalyzeDucking(a) => analyze_ducking(a, r),
        MediaAnswer::StoryboardRender(a) => storyboard_render(a),
        MediaAnswer::ProxyGenerate(a) => proxy_generate(r, a),
        MediaAnswer::ProxyRemove(a) => proxy_remove(r, a),
        MediaAnswer::VoicesList(a) => voices_list(a),
        MediaAnswer::VoicesSave(a) => voices_save(r, a),
        MediaAnswer::VoicesRename(a) => voices_rename(r, a),
        MediaAnswer::VoicesRemove(a) => voices_remove(r, a),
        MediaAnswer::PoolSet(a) => pool_set(a),
        MediaAnswer::MediaAdd(a)
        | MediaAnswer::MediaFlagsAdd(a)
        | MediaAnswer::MediaFlagsClear(a) => {
            mutation_header(method, r);
            print_media_ids(&a.media);
        }
        MediaAnswer::MediaAddFolder(a) => {
            mutation_header(method, r);
            media_add_folder(a);
        }
        MediaAnswer::MediaRelink(a) => {
            mutation_header(method, r);
            media_relink(a);
        }
        MediaAnswer::MediaRemove
        | MediaAnswer::MediaRename
        | MediaAnswer::MediaSubclip(_)
        | MediaAnswer::MediaSubclipSet
        | MediaAnswer::MediaLeaveOut(_)
        | MediaAnswer::MediaTranscriptsMain(_)
        | MediaAnswer::MediaWordsSet(_)
        | MediaAnswer::MediaSet
        | MediaAnswer::MediaMarksSet(_)
        | MediaAnswer::MediaMarksClear
        | MediaAnswer::MediaMove
        | MediaAnswer::BinsAdd
        | MediaAnswer::BinsRemove
        | MediaAnswer::BinsRename
        | MediaAnswer::MediaCompound(_)
        | MediaAnswer::MediaCompoundRemove(_)
        | MediaAnswer::RawSet
        | MediaAnswer::RawReset => {
            mutation_header(method, r);
        }
        MediaAnswer::MediaTranscriptsRemove(a) => {
            mutation_header(method, r);
            println!("  removed  {}", a.removed.join(" "));
        }
        other @ (MediaAnswer::MediaGet(_)
        | MediaAnswer::MediaTranscriptsList(_)
        | MediaAnswer::RawGet(_)
        | MediaAnswer::RawSidecar(_)) => {
            println!(
                "{}",
                vidcut_json::pretty_answer_json(
                    &vidcut_commands::Answer::Media(other.clone()),
                    &r.track_names
                )
            );
        }
    }
}

fn mutation_header(method: &str, r: &Response) {
    super::print_mutation_header(method, r);
}

fn print_media_ids(media: &[MediaId]) {
    let ids: Vec<String> = media.iter().map(ToString::to_string).collect();
    println!("  media    {}", ids.join(" "));
}

fn media_add_folder(a: &MediaAddFolderAnswer) {
    print_media_ids(&a.media);
    println!("  bin      {}", a.bin);
    for s in &a.skipped {
        println!("  skipped  {}: {}", s.path.display(), s.why);
    }
}

fn media_relink(a: &MediaRelinkAnswer) {
    for x in &a.relinked {
        match &x.why {
            Some(why) => println!(
                "  relinked {}  {}  (not the same file: {why})",
                x.media,
                x.path.display()
            ),
            None => println!("  relinked {}  {}", x.media, x.path.display()),
        }
    }
    for x in &a.different {
        println!("  differs  {}  {}: {}", x.media, x.path.display(), x.why);
    }
    for x in &a.not_found {
        println!("  missing  {}  {}", x.media, x.name);
    }
}

fn target_label(
    media: Option<MediaId>,
    clip: Option<ClipId>,
    track: Option<TrackId>,
    r: &Response,
    sep: &str,
) -> String {
    match clip {
        Some(c) => {
            let track = track
                .map(|t| r.track_names.track_name(t))
                .unwrap_or_else(|| {
                    if sep == " (" {
                        "?".into()
                    } else {
                        String::new()
                    }
                });
            if sep == " (" {
                format!("{c} ({track})")
            } else {
                format!("{c} on {track}")
            }
        }
        None => media.map(|m| m.to_string()).unwrap_or_default(),
    }
}

fn analyze_ranges(entries: &[AnalyzeRangesEntry], r: &Response) {
    for target in entries {
        println!(
            "{}",
            target_label(target.media, target.clip, target.track, r, " (")
        );
        if target.ranges.is_empty() {
            println!("  none");
        }
        for i in &target.ranges {
            println!("  {} -> {}  ({})", i.start_tc, i.end_tc, i.duration_tc);
        }
    }
}

fn analyze_scenes(entries: &[AnalyzeScenesEntry], r: &Response) {
    for target in entries {
        println!(
            "{}",
            target_label(target.media, target.clip, target.track, r, " (")
        );
        if target.cuts.is_empty() {
            println!("  none");
        }
        for i in &target.cuts {
            println!("  {}  score {:.1}", i.tc, i.score);
        }
    }
}

fn analyze_loudness(a: &AnalyzeLoudnessAnswer, r: &Response) {
    let db = |x: Option<f64>, unit: &str| match x {
        Some(x) => format!("{x:.1} {unit}"),
        None => "silent".into(),
    };
    println!("target {:.1} LUFS ({} -> {})", a.target, a.from_tc, a.to_tc);
    for b in &a.buses {
        let place = match b.bus {
            BusOrTrack::Bus(id) => id.to_string(),
            BusOrTrack::Track(id) => r.track_names.track_name(id),
        };
        let title = if b.name == place {
            place
        } else {
            format!("{place} {}", b.name)
        };
        if b.sample_peak.is_none() {
            println!("{title}: silent");
            continue;
        }
        let verdict = match b.from_target {
            None => String::new(),
            Some(x) if x > INTEGRATED_TOLERANCE => format!(", {x:.1} LU too loud"),
            Some(x) if x < -INTEGRATED_TOLERANCE => format!(", {:.1} LU too quiet", -x),
            Some(_) => ", on target".into(),
        };
        println!(
            "{title}: {} integrated{verdict}, range {:.1} LU, momentary max {}, short max {}, true peak {}, sample peak {}",
            db(b.integrated, "LUFS"),
            b.range,
            db(b.momentary_max, "LUFS"),
            db(b.short_max, "LUFS"),
            db(b.true_peak, "dBTP"),
            db(b.sample_peak, "dBFS"),
        );
        if let Some(h) = &b.history {
            println!(
                "  history: {} points, {} a second (--json gives them)",
                h.integrated.len(),
                h.per_second
            );
        }
    }
}

fn analyze_ducking(a: &AnalyzeDuckingAnswer, r: &Response) {
    let loudest = a.source_db.iter().copied().flatten().reduce(f64::max);
    let deepest = a.duck_db.iter().copied().fold(0.0, f64::min);
    println!(
        "{}: source peak {}, deepest dip {deepest:.2} dB, ducked {:.2} s ({} -> {})",
        r.track_names.track_name(a.track),
        loudest.map_or("none".into(), |x| format!("{x:.1} dBFS")),
        a.duck_db.iter().filter(|d| **d < 0.0).count() as f64 / f64::from(a.per_second),
        a.from_tc,
        a.to_tc
    );
}

fn storyboard_render(a: &StoryboardRenderAnswer) {
    println!(
        "wrote {} ({} pictures, {}x{})",
        a.path.display(),
        a.cells.len(),
        a.width,
        a.height
    );
}

fn proxy_generate(r: &Response, a: &ProxyGenerateAnswer) {
    let verb = if r.dry_run { "would write" } else { "proxy" };
    if a.proxies.is_empty() {
        println!("no video to proxy (rev {})", r.rev);
    }
    for p in &a.proxies {
        println!(
            "{verb} {}  {}  {}x{} (rev {})",
            p.media,
            p.path.display(),
            p.width,
            p.height,
            r.rev
        );
        if let Some(how) = &p.made_with {
            println!("  {how}");
        }
        if let Some(copies) = &p.copies {
            print_copies(copies);
        }
    }
}

fn proxy_remove(r: &Response, a: &ProxyRemoveAnswer) {
    let ids: Vec<String> = a.cleared.iter().map(ToString::to_string).collect();
    let verb = if r.dry_run { "would remove" } else { "removed" };
    println!(
        "{verb} {} proxy file(s){} (rev {})",
        ids.len(),
        if ids.is_empty() {
            String::new()
        } else {
            format!(": {}", ids.join(" "))
        },
        r.rev
    );
}

fn print_words(words: &[AnalyzedWord]) {
    for w in words {
        println!("  {}f–{}f  {}", w.start, w.end, w.text);
    }
}

fn analyze_words(a: &AnalyzeWordsAnswer, r: &Response) {
    match a {
        AnalyzeWordsAnswer::Targets(each) => {
            for e in each {
                let of = target_label(Some(e.media), e.clip, e.track, r, " on ");
                println!(
                    "{of}: {} word(s), {}, language {}",
                    e.words.len(),
                    e.model,
                    e.language.as_deref().unwrap_or("not told")
                );
                print_words(&e.words);
            }
        }
        AnalyzeWordsAnswer::Mix(v) => {
            for w in &v.warnings {
                eprintln!("vidcut: warning: {w}");
            }
            println!(
                "{} word(s), {} on {}, language {}",
                v.words.len(),
                v.model,
                v.device,
                v.language.as_deref().unwrap_or("not told")
            );
            print_words(&v.words);
        }
    }
}

fn media_transcribe(a: &MediaTranscribeAnswer) {
    for m in &a.media {
        for w in &m.warnings {
            eprintln!("vidcut: warning: {w}");
        }
        let speakers = m
            .speakers_by
            .as_deref()
            .map(|by| format!(", speakers by {by}"))
            .unwrap_or_default();
        println!(
            "{}: {} word(s), {} on {}, language {}{speakers}",
            m.media,
            m.words,
            m.model,
            m.device,
            m.language.as_deref().unwrap_or("not told"),
        );
    }
    let known = a.matched_known.as_ref().map_or(0, Vec::len);
    let clips = a.matched_clips.as_ref().map_or(0, Vec::len);
    if known + clips > 0 {
        println!("  matched {known} known voice(s), {clips} cross-clip speaker(s)");
    }
}

fn voices_list(a: &VoicesListAnswer) {
    if a.voices.is_empty() {
        println!("no known voices");
    } else {
        for v in &a.voices {
            println!(
                "  {:<5} {:<20} {} sample(s), {:.1} s{}",
                v.id,
                v.name,
                v.samples,
                v.secs,
                v.color
                    .as_deref()
                    .map(|c| format!("  {c}"))
                    .unwrap_or_default()
            );
        }
    }
}

fn voices_save(r: &Response, a: &VoicesSaveAnswer) {
    let verb = match (r.dry_run, a.created) {
        (true, true) => "would save new known voice",
        (true, false) => "would update known voice",
        (false, true) => "saved known voice",
        (false, false) => "updated known voice",
    };
    println!(
        "{verb} {} ({}): {} sample(s), {:.1} s",
        a.voice.name, a.voice.id, a.voice.samples, a.voice.secs
    );
}

fn voices_rename(r: &Response, a: &VoicesRenameAnswer) {
    let verb = if r.dry_run { "would update" } else { "updated" };
    println!("{verb} known voice {} ({})", a.voice.name, a.voice.id);
}

fn voices_remove(r: &Response, a: &VoicesRemoveAnswer) {
    let verb = if r.dry_run { "would remove" } else { "removed" };
    println!("{verb} known voice {} ({})", a.removed.name, a.removed.id);
}

fn pool_sort_str(s: PoolSort) -> &'static str {
    match s {
        PoolSort::Added => "added",
        PoolSort::Name => "name",
        PoolSort::Duration => "duration",
        PoolSort::Date => "date",
        PoolSort::Timecode => "timecode",
        PoolSort::Camera => "camera",
        PoolSort::DateTime => "date_time",
        PoolSort::Bin => "bin",
        PoolSort::SceneShot => "scene_shot",
        PoolSort::ClipColor => "clip_color",
        PoolSort::OnlineStatus => "online_status",
    }
}

fn pool_mode_str(m: PoolMode) -> &'static str {
    match m {
        PoolMode::Thumbnail => "thumbnail",
        PoolMode::Filmstrip => "filmstrip",
        PoolMode::List => "list",
        PoolMode::Metadata => "metadata",
    }
}

fn pool_set(a: &PoolViewAnswer) {
    println!(
        "pool: bin {:?}, sorted by {}{}, {} view{}",
        a.bin,
        pool_sort_str(a.sort),
        if a.descending { " (descending)" } else { "" },
        pool_mode_str(a.view),
        if !a.search.is_empty() {
            format!(", search {:?}", a.search)
        } else {
            String::new()
        },
    );
}

fn rate_text(text: &str) -> String {
    text.parse::<vidcut_project::time::Rational>()
        .map_or_else(|_| text.to_string(), |r| r.decimal())
}

fn media_list(items: &[MediaItemAnswer]) {
    if items.is_empty() {
        println!("(no media)");
    }
    for i in items {
        let video = match &i.video {
            None => "audio only".to_string(),
            Some(v) => format!(
                "{}x{}{} {}",
                v.width,
                v.height,
                match &v.fps {
                    None => String::new(),
                    Some(fps) => format!(" {} fps", rate_text(fps)),
                },
                v.codec
            ),
        };
        let bin = if !i.bin.is_empty() {
            format!("  [{}]", i.bin)
        } else {
            String::new()
        };
        let proxy = match i.proxy.as_ref().map(|p| p.stale) {
            Some(false) => "  proxy",
            Some(true) => "  proxy (stale)",
            None => "",
        };
        let missing = if i.missing { "  MISSING" } else { "" };
        println!(
            "{:<5} {:<30} {} ({} frames)  {}, {} audio{bin}{proxy}{missing}",
            i.id, i.name, i.duration_tc, i.frames, video, i.audio_streams
        );
    }
}

fn media_details(a: &MediaDetailsAnswer) {
    let rate =
        |b: Option<u64>| b.map_or(String::new(), |b| format!(", {:.1} Mb/s", b as f64 / 1e6));
    println!("{} ({} bytes)", a.path.display(), a.size);
    println!("  {}{}", a.details.format, rate(a.details.bit_rate));
    for (k, t) in &a.details.tags {
        println!("  {k}: {t}");
    }
    for s in &a.details.streams {
        let mut parts = vec![s.codec.clone()];
        for x in [
            s.profile.as_deref(),
            s.pix_fmt.as_deref(),
            s.chroma.as_deref(),
            s.layout.as_deref(),
            s.sample_format.as_deref(),
            s.language.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            parts.push(x.to_string());
        }
        if let Some(b) = s.bits {
            parts.push(format!("{b} bits"));
        }
        if let Some(r) = s.sample_rate {
            parts.push(format!("{r} Hz"));
        }
        let color: Vec<&str> = [
            s.primaries.as_deref(),
            s.transfer.as_deref(),
            s.matrix.as_deref(),
            s.range.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !color.is_empty() {
            parts.push(format!("color {}", color.join("/")));
        }
        println!(
            "  #{} {}: {}{}",
            s.index,
            s.kind,
            parts.join(", "),
            rate(s.bit_rate)
        );
        for (k, t) in &s.tags {
            println!("    {k}: {t}");
        }
    }
}
