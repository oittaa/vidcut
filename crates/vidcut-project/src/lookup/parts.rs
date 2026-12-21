use crate::model::{MarkPair, MarkPart, Media, Project};

pub type Split = ((i64, i64), (i64, i64));

pub fn marked(
    p: &Project,
    media: &Media,
    video_only: bool,
    audio_only: bool,
) -> ((i64, i64), Option<Split>) {
    let len = p.clip_frames(media);
    let pair = |m: MarkPair| (m.mark_in.unwrap_or(0), m.mark_out.unwrap_or(len));
    let (v, a) = (pair(media.marks.video()), pair(media.marks.audio()));
    let picture = media.info.video.is_some() && !audio_only;
    let sound = !media.info.audio.is_empty() && !video_only;
    match (picture, sound) {
        (true, true) if v != a => ((v.0.min(a.0), v.1.max(a.1)), Some((v, a))),
        (false, true) => (a, None),
        _ => (v, None),
    }
}

pub fn lead(p: &Project, media: &Media, part: MarkPart, video_only: bool, audio_only: bool) -> i64 {
    let (span, Some((v, a))) = marked(p, media, video_only, audio_only) else {
        return 0;
    };
    let start = match part {
        MarkPart::Video => v.0,
        MarkPart::Audio => a.0,
    };
    let on = |f: i64| p.on_timeline(media, (f, f + 1)).0.0;
    on(start) - on(span.0)
}

pub fn eligible_offline_media(p: &Project) -> Vec<&crate::model::Media> {
    p.media
        .iter()
        .filter(|m| !m.removed && m.matte.is_none() && m.info.video.is_some())
        .collect()
}
