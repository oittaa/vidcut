use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use vidcut_plan::render::ducking::{self, Measured, Unmeasured};
use vidcut_plan::render::{self, AudioPiece, RenderPlan, Sound, VideoPiece};
use vidcut_play::player;
use vidcut_project::lru::Uncapped;
#[cfg(test)]
use vidcut_project::model::Clip;
use vidcut_project::model::{ClipRef, ColMask, Media, Title, TrackKind, TrackView, Transition};
#[cfg(test)]
use vidcut_project::shared::Shared;
use vidcut_project::shared::SharedVec;
use vidcut_project::transitions;
use vidcut_project::{Project, Result};

use super::render_cache::Kept;
use super::{DUCK_KEPT, shown, trim_duck_kept};
use crate::env::MeasureKey;

pub(super) type DuckKept = Arc<Mutex<Uncapped<MeasureKey, Measured>>>;

pub(super) fn hear(plan: &mut RenderPlan, p: &Project, held: &DuckKept) -> Vec<Unmeasured> {
    let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
    let mut active = HashSet::new();
    let mut missing = Vec::new();
    if ducking::any(plan) {
        let mut kept = |m: &Media, stream: u32, detect| {
            let key = crate::env::measure_key(m, stream, detect);
            let got = held.get(&key).cloned();
            active.insert(key);
            Ok(got)
        };
        match ducking::hear(plan, p, &mut kept) {
            Ok(unmeasured) => missing = unmeasured,
            Err(_) => return Vec::new(),
        }
    }
    trim_duck_kept(&mut held, &active, DUCK_KEPT);
    missing
}

pub(super) fn proxied(mut plan: RenderPlan, p: &Project, proxies: &Path) -> RenderPlan {
    let timeline = plan.colors;
    vidcut_plan::preview::apply_proxies(&mut plan, p, proxies, Path::is_file, |m, s| {
        s.ai() && vidcut_ai::upscale::unfit(m, s.upscaler, timeline).is_some()
    });
    plan
}

fn each_lane(plan: &mut RenderPlan, mut f: impl FnMut(&mut Vec<AudioPiece>)) {
    for lane in &mut plan.audio {
        f(lane);
    }
    for s in &mut plan.strips {
        if let Some(key) = s.key.as_mut() {
            for lane in &mut key.audio {
                f(lane);
            }
        }
    }
    for b in &mut plan.buses {
        if let Some(key) = b.key.as_mut() {
            for lane in &mut key.audio {
                f(lane);
            }
        }
    }
    for d in &mut plan.ducking {
        for lane in &mut d.sources.audio {
            f(lane);
        }
    }
}

fn trim_tail(lane: &mut Vec<AudioPiece>, mut drop_samples: i64) {
    while drop_samples > 0
        && let Some(last) = lane.last_mut()
    {
        let samples = match last {
            AudioPiece::Source { samples, .. } | AudioPiece::Silence { samples } => samples,
        };
        if *samples <= drop_samples {
            drop_samples -= *samples;
            lane.pop();
        } else {
            *samples -= drop_samples;
            break;
        }
    }
}

pub(super) fn lengthen(plan: &mut RenderPlan, frames: i64) {
    if frames <= 0 {
        return;
    }
    let before = plan.samples();
    plan.frames += frames;
    plan.range.1 += frames;
    let silence = plan.samples() - before;
    each_lane(plan, |lane| match lane.last_mut() {
        Some(AudioPiece::Silence { samples }) => *samples += silence,
        _ => lane.push(AudioPiece::Silence { samples: silence }),
    });
}

pub(super) fn shorten(plan: &mut RenderPlan, frames: i64) {
    if frames <= 0 || frames >= plan.frames {
        return;
    }
    let before = plan.samples();
    plan.frames -= frames;
    plan.range.1 -= frames;
    let drop_samples = before - plan.samples();
    each_lane(plan, |lane| trim_tail(lane, drop_samples));
}

pub(super) fn empty_sound(p: &Project, end: i64, tail: i64) -> Arc<Sound> {
    Arc::new(Sound {
        plan: Arc::new(render::framed(p, (0, end + tail))),
        lanes: Vec::new(),
    })
}

pub(super) fn build_sound(
    p: &Project,
    end: i64,
    tail: i64,
    ducks: &DuckKept,
) -> (Arc<Sound>, Vec<Unmeasured>, Option<String>) {
    let mut error = None;
    let (mut plan, lanes) = match render::flatten_sound(p, 0, end) {
        Ok(sound) => (Arc::unwrap_or_clone(sound.plan), sound.lanes),
        Err(e) => {
            error = Some(e.message);
            (render::framed(p, (0, end)), Vec::new())
        }
    };
    let missing = hear(&mut plan, p, ducks);
    lengthen(&mut plan, tail);
    (
        Arc::new(Sound {
            plan: plan.into(),
            lanes,
        }),
        missing,
        error,
    )
}

fn clip_audio_same(w: ClipRef<'_>, n: ClipRef<'_>) -> bool {
    w.start == n.start
        && w.duration == n.duration
        && w.source_in == n.source_in
        && w.phase == n.phase
        && w.media == n.media
        && w.compound == n.compound
        && w.speed == n.speed
        && w.audio == n.audio
        && w.sound_channels == n.sound_channels
        && w.angle == n.angle
        && (w.heard_audio() == n.heard_audio())
        && (w.audio.is_none() || w.enabled == n.enabled)
}

fn track_audio_meta_same(a: TrackView<'_>, b: TrackView<'_>) -> bool {
    let (ah, bh) = (a.head, b.head);
    ah.id == bh.id
        && ah.kind == bh.kind
        && ah.muted == bh.muted
        && ah.solo == bh.solo
        && ah.solo_safe == bh.solo_safe
        && ah.volume_db == bh.volume_db
        && ah.voice_isolation == bh.voice_isolation
        && ah.dialogue_leveler == bh.dialogue_leveler
        && ah.duck == bh.duck
        && ah.inserts == bh.inserts
        && ah.effects_in == bh.effects_in
        && ah.effects_order == bh.effects_order
        && ah.trim_db == bh.trim_db
        && ah.polarity == bh.polarity
        && ah.equalizer == bh.equalizer
        && ah.dynamics == bh.dynamics
        && ah.pan == bh.pan
        && ah.pan_on == bh.pan_on
        && ah.format == bh.format
        && ah.outputs == bh.outputs
        && ah.sends == bh.sends
        && ah.vca == bh.vca
        && ah.automation == bh.automation
        && ah.monitor == bh.monitor
        && ah.adc == bh.adc
}

fn transition_touches_audio(a: TrackView<'_>, b: TrackView<'_>, tr: &Transition) -> bool {
    if transitions::cross_fade(tr).is_none() {
        return false;
    }
    [&tr.from, &tr.to].into_iter().flatten().any(|id| {
        a.clip(id).is_some_and(|c| c.audio.is_some())
            || b.clip(id).is_some_and(|c| c.audio.is_some())
    })
}

fn track_transitions_audio_same(a: TrackView<'_>, b: TrackView<'_>) -> bool {
    if a.head.transitions.same(&b.head.transitions) || a.head.transitions == b.head.transitions {
        return true;
    }
    if a.kind == TrackKind::Audio || b.kind == TrackKind::Audio {
        return false;
    }
    let mut touches = false;
    b.head
        .transitions
        .diff_by_id(&a.head.transitions, |old, new| {
            if !touches {
                touches = old
                    .into_iter()
                    .chain(new)
                    .any(|tr| transition_touches_audio(a, b, tr));
            }
        });
    !touches
}

pub(super) fn audio_unchanged(prev: &Project, now: &Project) -> bool {
    if prev.end() != now.end() || prev.compound_path != now.compound_path {
        return false;
    }
    if (
        prev.settings.fps,
        prev.settings.sample_rate,
        prev.settings.channels,
    ) != (
        now.settings.fps,
        now.settings.sample_rate,
        now.settings.channels,
    ) {
        return false;
    }
    if prev
        .timeline()
        .map(|t| (&t.own, &t.buses, &t.monitor, &t.vcas, t.automation))
        != now
            .timeline()
            .map(|t| (&t.own, &t.buses, &t.monitor, &t.vcas, t.automation))
    {
        return false;
    }
    if !(SharedVec::ptr_eq(&prev.compounds, &now.compounds) || prev.compounds == now.compounds) {
        return false;
    }
    let open = now.checked_out_timeline();
    let nested_same = SharedVec::ptr_eq(&prev.nested, &now.nested)
        || (prev.checked_out_timeline() == open
            && prev.nested.len() == now.nested.len()
            && prev.nested.iter().zip(&now.nested).all(|(a, b)| {
                (open.is_some() && Some(a.id.as_str()) == open && Some(b.id.as_str()) == open)
                    || a == b
            }));
    if !nested_same {
        return false;
    }
    if prev.media != now.media {
        return false;
    }
    if prev.tracks.same(&now.tracks) {
        return true;
    }
    if prev.tracks.len() != now.tracks.len() {
        return false;
    }
    for (a, b) in prev.tracks.iter().zip(&now.tracks) {
        if !track_audio_meta_same(a, b) || !track_transitions_audio_same(a, b) {
            return false;
        }
    }
    if now.tracks.unmoved(&prev.tracks)
        && !now.tracks.changed_columns(&prev.tracks).intersects(
            ColMask::SLOTS | ColMask::CORE | ColMask::FLAGS | ColMask::SOUND | ColMask::EXTRAS,
        )
    {
        return true;
    }
    let diff = now.tracks.row_diff(&prev.tracks);
    if diff.shifted.iter().any(|r| r.has_audio) {
        return false;
    }
    for change in diff.changed {
        let same = match (change.was, change.now) {
            (Some(w), Some(n)) => {
                (w.clip.audio.is_none() && n.clip.audio.is_none())
                    || (w.row == n.row && clip_audio_same(w.clip, n.clip))
            }
            (Some(w), None) => w.clip.audio.is_none(),
            (None, Some(n)) => n.clip.audio.is_none(),
            (None, None) => true,
        };
        if !same {
            return false;
        }
    }
    true
}

pub(super) struct Scrolled {
    pub(super) title: Title,
    pub(super) span: (i64, i64),
    pub(super) off: i64,
}

pub(super) struct Shown {
    pub(super) project: Arc<Project>,
    pub(super) head: RenderPlan,
    pub(super) end: i64,
    pub(super) scrolled: Option<Scrolled>,
    pub(super) upscale: bool,
    pub(super) cache: Option<Kept>,
    pub(super) proxies: Arc<Path>,
    pub(super) sound: Arc<Sound>,
}

impl player::Timeline for Shown {
    fn pictures(&self, frame: i64) -> Result<RenderPlan> {
        let (p, end) = (&*self.project, self.end);
        let near = render::stretch(p, end, frame.min(end - 1))?;
        let frames: i64 = near.pieces.iter().map(VideoPiece::frames).sum();
        let mut plan = RenderPlan {
            frames,
            range: (near.from, near.from + frames),
            video: near.pieces,
            timeline_grade: near.grade,
            ..self.head.clone()
        };
        render::tag_text_clip_colors(&mut plan.video, plan.colors);
        if let Some(Scrolled { title, span, off }) = &self.scrolled {
            let mut from = plan.range.0;
            for piece in &mut plan.video {
                let frames = piece.frames();
                if from < span.1 && from + frames > span.0 {
                    super::scroll_by(piece, title, *off);
                }
                from += frames;
            }
        }
        let mut plan = shown(plan, self.upscale);
        if let Some(cache) = &self.cache {
            cache.apply(&mut plan, p);
        }
        let mut plan = proxied(plan, p, &self.proxies);
        if plan.range.1 == end {
            let tail = self.head.range.1 - end;
            if tail > 0 {
                plan.video.push(VideoPiece::black(tail));
                plan.frames += tail;
                plan.range.1 += tail;
            }
        }
        Ok(plan)
    }

    fn sound(&self) -> Arc<Sound> {
        self.sound.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{ClipAudio, Picture, Settings, Track};

    fn sample_project() -> Project {
        let mut p = Project::new(Settings::default());
        let v = Clip {
            id: "v1_c1".into(),
            media: "m1".into(),
            start: 0,
            duration: 100,
            source_in: 0,
            video: true,
            enabled: true,
            ..Clip::default()
        };
        let a = Clip {
            id: "a1_c1".into(),
            media: "m2".into(),
            start: 0,
            duration: 100,
            source_in: 0,
            video: false,
            enabled: true,
            audio: Some(ClipAudio::default()),
            ..Clip::default()
        };
        p.tracks = vec![
            Track {
                clips: vec![v].into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                clips: vec![a].into(),
                ..Track::new("A1", TrackKind::Audio)
            },
        ]
        .into();
        p
    }

    #[test]
    fn audio_unchanged_skips_video_only_edits() {
        let before = sample_project();
        let mut toggled = before.clone();
        toggled.tracks.clip_mut(0, 0).enabled = false;
        assert!(audio_unchanged(&before, &toggled));

        let mut zoomed = before.clone();
        zoomed.tracks.clip_mut(0, 0).picture = Some(Shared::new(Picture {
            zoom: Some([1.5, 1.5]),
            ..Picture::default()
        }));
        assert!(audio_unchanged(&before, &zoomed));
    }

    #[test]
    fn audio_unchanged_detects_audio_and_end_edits() {
        let before = sample_project();
        let mut audio_muted = before.clone();
        audio_muted.tracks.head_mut(1).muted = true;
        assert!(!audio_unchanged(&before, &audio_muted));

        let mut audio_clip_off = before.clone();
        audio_clip_off.tracks.clip_mut(1, 0).enabled = false;
        assert!(!audio_unchanged(&before, &audio_clip_off));

        let mut extended = before.clone();
        extended.tracks.clip_mut(0, 0).duration = 140;
        assert!(!audio_unchanged(&before, &extended));
    }

    #[test]
    fn shorten_trims_tail_samples_matching_new_frame_count() {
        let p = sample_project();
        let mut plan = render::framed(&p, (0, 100));
        let total = plan.samples();
        let half = total / 2;
        plan.audio.push(vec![
            AudioPiece::Silence { samples: half },
            AudioPiece::Silence {
                samples: total - half,
            },
        ]);
        shorten(&mut plan, 40);
        assert_eq!(plan.frames, 60);
        assert_eq!(plan.range, (0, 60));
        let sum: i64 = plan.audio[0]
            .iter()
            .map(|piece| match piece {
                AudioPiece::Source { samples, .. } | AudioPiece::Silence { samples } => *samples,
            })
            .sum();
        assert_eq!(sum, plan.samples());
    }

    #[test]
    fn audio_unchanged_ignores_open_timeline_nested_mirror() {
        let mut before = Project::new(Settings::default());
        let tl1 = before.new_timeline("TL1".into(), String::new());
        before.add_timeline(tl1);
        let tl2 = before.new_timeline("TL2".into(), String::new());
        before.timelines.push(tl2);
        before.tracks = sample_project().tracks;
        vidcut_project::nesting::synced(&mut before);

        let mut video_only = before.clone();
        video_only.tracks.clip_mut(0, 0).enabled = false;
        vidcut_project::nesting::synced(&mut video_only);
        assert!(audio_unchanged(&before, &video_only));

        let mut audio_off = before.clone();
        audio_off.tracks.clip_mut(1, 0).enabled = false;
        vidcut_project::nesting::synced(&mut audio_off);
        assert!(!audio_unchanged(&before, &audio_off));
    }

    #[test]
    fn audio_unchanged_ignores_middle_video_transition_delete_before_audio_crossfade() {
        use vidcut_project::model::{AudioTransition, FadeGain, Kept};
        let mut before = Project::new(Settings::default());
        let clips: Vec<Clip> = (0..3)
            .map(|i| Clip {
                id: format!("c{i}"),
                media: "m1".into(),
                start: i * 40,
                duration: 40,
                source_in: 40,
                video: true,
                enabled: true,
                audio: Some(ClipAudio::default()),
                ..Clip::default()
            })
            .collect();
        let mut v1 = Track {
            clips: clips.into(),
            ..Track::new("V1", TrackKind::Video)
        };
        v1.transitions.push(Transition {
            id: "x1".into(),
            from: Some("c0".into()),
            to: Some("c1".into()),
            before: 4,
            after: 4,
            otio: Kept::default(),
        });
        v1.transitions.push(Transition {
            id: "x2".into(),
            from: Some("c1".into()),
            to: Some("c2".into()),
            before: 4,
            after: 4,
            otio: transitions::cross_fade_otio(AudioTransition::cross_fade(FadeGain::ZeroDb))
                .into(),
        });
        before.tracks = vec![v1].into();

        let mut after = before.clone();
        after
            .tracks
            .head_mut(0)
            .transitions
            .retain(|x| x.id != "x1");
        assert!(audio_unchanged(&before, &after));
    }
}
