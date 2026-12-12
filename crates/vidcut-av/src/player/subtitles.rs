use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use vidcut_core::model::{Cue, Picture, Place, SubtitleStyle};
use vidcut_core::render::Placed;
use vidcut_core::subtitles::Shown as Words;

use super::frame::{TitleOver, TitlePicture};
use super::lock;
use super::plan::Plan;
use super::store::{self, HeldTitles, TitleKey, TitlePictures};

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleView {
    pub style: SubtitleStyle,
    pub cues: Vec<Cue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    size: (u32, u32),
    timeline: u32,
    font_gen: u64,
    cues: Vec<(Words, Place, SubtitleStyle)>,
}

type Drawn = Vec<(Key, Vec<Placed>)>;

#[derive(Default)]
struct Kept {
    font_gen: u64,
    held: HeldTitles,
    last: Option<Drawn>,
}

impl Kept {
    fn overs(&self, drawn: &Drawn) -> Option<Vec<TitleOver>> {
        let mut out = Vec::new();
        for (key, placed) in drawn {
            let pictures = self.held.get(&TitleKey::Cues(key.clone()))?;
            let overs = pictures.iter().flatten();
            out.extend(overs.map(|p| over(p.clone(), placed.clone())));
        }
        Some(out)
    }
}

struct Timed {
    start: i64,
    end: i64,
    text: String,
    times: Vec<i64>,
    styles: Vec<Option<SubtitleStyle>>,
    color: Option<String>,
    style: SubtitleStyle,
    place: Place,
    picture: Option<Picture>,
}

#[derive(Default)]
pub(crate) struct Subtitles {
    view: Mutex<Option<Arc<SubtitleView>>>,
    timed: Mutex<Arc<Vec<Timed>>>,
    burn_font_gen: Mutex<Option<u64>>,
    kept: Mutex<Kept>,
    ahead: Mutex<Option<Arc<Ahead>>>,
}

const BURN_AHEAD: usize = 24;

fn burn_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4))
}

enum SlotState {
    Pending,
    Working,
    Ready {
        pictures: TitlePictures,
        painted: bool,
    },
}

struct Slot {
    id: u64,
    key: Key,
    until: i64,
    state: SlotState,
}

struct AheadState {
    next_frame: i64,
    end: i64,
    next_id: u64,
    queue: VecDeque<Slot>,
    stop: bool,
}

struct AheadShared {
    timed: Arc<Vec<Timed>>,
    fps: f64,
    size: (u32, u32),
    timeline: u32,
    font_gen: u64,
    state: Mutex<AheadState>,
    changed: Condvar,
}

impl AheadShared {
    fn refill(&self, state: &mut AheadState) {
        while state.next_frame < state.end && state.queue.len() < BURN_AHEAD {
            let t = state.next_frame;
            let active_any = self.timed.iter().any(|c| c.start <= t && t < c.end);
            if !active_any {
                let next = self
                    .timed
                    .iter()
                    .filter(|c| c.start > t)
                    .map(|c| c.start)
                    .min()
                    .map_or(state.end, |s| s.min(state.end));
                state.next_frame = next;
                continue;
            }
            let drawn = drawn_at(
                &self.timed,
                self.fps,
                self.size,
                self.timeline,
                self.font_gen,
                t,
            );
            let all_static = self
                .timed
                .iter()
                .filter(|c| c.start <= t && t < c.end)
                .all(|c| c.style.words.is_none() || c.times.is_empty());
            let step_end = if all_static {
                let end_of_active = self
                    .timed
                    .iter()
                    .filter(|c| c.start <= t && t < c.end)
                    .map(|c| c.end)
                    .min()
                    .unwrap_or(state.end);
                let next_start = self
                    .timed
                    .iter()
                    .filter(|c| c.start > t)
                    .map(|c| c.start)
                    .min()
                    .unwrap_or(state.end);
                end_of_active.min(next_start).min(state.end)
            } else {
                (t + 1).min(state.end)
            };
            let until = step_end - 1;
            let mut novel: Vec<Key> = Vec::new();
            for (key, _) in &drawn {
                if !state.queue.iter().any(|s| s.key == *key) && !novel.contains(key) {
                    novel.push(key.clone());
                }
            }
            if !state.queue.is_empty() && state.queue.len() + novel.len() > BURN_AHEAD {
                break;
            }
            for (key, _) in &drawn {
                if let Some(slot) = state.queue.iter_mut().find(|s| s.key == *key) {
                    slot.until = slot.until.max(until);
                }
            }
            for key in novel {
                let slot_state = store::global()
                    .title_pictures(&TitleKey::Cues(key.clone()))
                    .map_or(SlotState::Pending, |pictures| SlotState::Ready {
                        pictures,
                        painted: false,
                    });
                let id = state.next_id;
                state.next_id += 1;
                state.queue.push_back(Slot {
                    id,
                    key,
                    until,
                    state: slot_state,
                });
            }
            state.next_frame = step_end;
        }
    }
}

struct WorkGuard<'a> {
    shared: &'a AheadShared,
    active: Option<u64>,
}

impl WorkGuard<'_> {
    fn finish(mut self, pictures: TitlePictures) {
        if let Some(id) = self.active.take() {
            let mut state = lock(&self.shared.state);
            if let Some(slot) = state
                .queue
                .iter_mut()
                .find(|s| s.id == id && matches!(s.state, SlotState::Working))
            {
                slot.state = SlotState::Ready {
                    pictures,
                    painted: true,
                };
                self.shared.changed.notify_all();
            }
        }
    }
}

impl Drop for WorkGuard<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.active.take() {
            let mut state = lock(&self.shared.state);
            if let Some(slot) = state
                .queue
                .iter_mut()
                .find(|s| s.id == id && matches!(s.state, SlotState::Working))
            {
                slot.state = SlotState::Pending;
                self.shared.changed.notify_all();
            }
        }
    }
}

struct Ahead {
    shared: Arc<AheadShared>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Ahead {
    fn spawn(
        timed: Arc<Vec<Timed>>,
        fps: f64,
        size: (u32, u32),
        timeline: u32,
        font_gen: u64,
        end: i64,
        threads: usize,
    ) -> Self {
        let shared = Arc::new(AheadShared {
            timed,
            fps,
            size,
            timeline,
            font_gen,
            state: Mutex::new(AheadState {
                next_frame: 0,
                end,
                next_id: 0,
                queue: VecDeque::new(),
                stop: false,
            }),
            changed: Condvar::new(),
        });
        {
            let mut state = lock(&shared.state);
            shared.refill(&mut state);
        }
        let job = crate::first::yields();
        let workers = (0..threads)
            .filter_map(|i| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("vidcut-burn-{i}"))
                    .spawn(move || burn_worker(shared, job))
                    .ok()
            })
            .collect();
        Self { shared, workers }
    }

    fn matches(&self, fps: f64, size: (u32, u32), timeline: u32) -> bool {
        self.shared.fps.to_bits() == fps.to_bits()
            && self.shared.size == size
            && self.shared.timeline == timeline
    }

    fn skip_to(&self, t: i64) {
        let mut state = lock(&self.shared.state);
        if state.next_frame < t {
            state.next_frame = t.min(state.end);
        }
        state.queue.retain(|s| s.until >= t);
        self.shared.refill(&mut state);
        self.shared.changed.notify_all();
    }

    fn take(&self, keys: &[Key], t: i64) -> (bool, Vec<(TitleKey, TitlePictures)>) {
        let mut state = lock(&self.shared.state);
        if state.next_frame <= t {
            state.next_frame = (t + 1).min(state.end);
        }
        let mut insert_at = 0usize;
        for key in keys {
            if let Some(slot) = state.queue.iter_mut().find(|s| s.key == *key) {
                slot.until = slot.until.max(t);
            } else {
                let slot_state = store::global()
                    .title_pictures(&TitleKey::Cues(key.clone()))
                    .map_or(SlotState::Pending, |pictures| SlotState::Ready {
                        pictures,
                        painted: false,
                    });
                let id = state.next_id;
                state.next_id += 1;
                state.queue.insert(
                    insert_at,
                    Slot {
                        id,
                        key: key.clone(),
                        until: t,
                        state: slot_state,
                    },
                );
                insert_at += 1;
            }
        }
        state.queue.retain(|s| s.until >= t);
        self.shared.refill(&mut state);
        self.shared.changed.notify_all();
        loop {
            let ready = keys.iter().all(|key| {
                state
                    .queue
                    .iter()
                    .any(|s| s.key == *key && matches!(s.state, SlotState::Ready { .. }))
            });
            if ready {
                let mut painted = false;
                let mut out = Vec::with_capacity(keys.len());
                for key in keys {
                    if let Some(slot) = state.queue.iter_mut().find(|s| s.key == *key)
                        && let SlotState::Ready {
                            pictures,
                            painted: was_painted,
                        } = &mut slot.state
                    {
                        painted |= *was_painted;
                        *was_painted = false;
                        out.push((TitleKey::Cues(key.clone()), pictures.clone()));
                    }
                }
                return (painted, out);
            }
            let stop = state.stop;
            let claim = keys.iter().find_map(|key| {
                let slot = state.queue.iter_mut().find(|s| {
                    s.key == *key
                        && (matches!(s.state, SlotState::Pending)
                            || (stop && matches!(s.state, SlotState::Working)))
                })?;
                slot.state = SlotState::Working;
                Some((slot.id, slot.key.clone()))
            });
            if let Some((id, key)) = claim {
                drop(state);
                let guard = WorkGuard {
                    shared: &self.shared,
                    active: Some(id),
                };
                let pictures = painted_of(&key);
                store::global().keep_titles(TitleKey::Cues(key), pictures.clone());
                guard.finish(pictures);
                state = lock(&self.shared.state);
                continue;
            }
            state = self
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        {
            let mut state = lock(&self.shared.state);
            state.stop = true;
            self.shared.changed.notify_all();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn burn_worker(shared: Arc<AheadShared>, job: bool) {
    if job {
        crate::first::as_job();
    }
    loop {
        let (id, key) = {
            let mut state = lock(&shared.state);
            loop {
                if state.stop {
                    return;
                }
                shared.refill(&mut state);
                if let Some(slot) = state
                    .queue
                    .iter_mut()
                    .find(|s| matches!(s.state, SlotState::Pending))
                {
                    slot.state = SlotState::Working;
                    break (slot.id, slot.key.clone());
                }
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
            }
        };
        let guard = WorkGuard {
            shared: &shared,
            active: Some(id),
        };
        let pictures = painted_of(&key);
        store::global().keep_titles(TitleKey::Cues(key), pictures.clone());
        guard.finish(pictures);
    }
}

fn drawn_at(
    timed: &[Timed],
    fps: f64,
    size: (u32, u32),
    timeline: u32,
    font_gen: u64,
    t: i64,
) -> Drawn {
    let mut plain = Vec::new();
    let mut alone = Vec::new();
    for c in timed.iter().filter(|c| c.start <= t && t < c.end) {
        let words = vidcut_core::subtitles::shown(
            &c.text,
            &c.times,
            &c.styles,
            &c.style,
            t - c.start,
            fps,
            c.color.as_deref(),
        );
        if words.pieces.is_empty() {
            continue;
        }
        let cue = (words, c.place, c.style.clone());
        match &c.picture {
            None => plain.push(cue),
            Some(picture) => alone.push((
                Key {
                    size,
                    timeline,
                    font_gen,
                    cues: vec![cue],
                },
                vec![Placed {
                    clip: String::new(),
                    picture: picture.clone(),
                    mapped: None,
                    run: None,
                    source: t - c.start,
                    frame: t - c.start,
                    start: c.start,
                    ready: true,
                    ramp: None,
                    crossing: false,
                    moving: None,
                    clock: Default::default(),
                    adjustment: false,
                    overlay: None,
                    mattes: Vec::new(),
                    follow: None,
                    effect_follows: Vec::new(),
                }],
            )),
        }
    }
    if !plain.is_empty() {
        let key = Key {
            size,
            timeline,
            font_gen,
            cues: plain,
        };
        alone.insert(0, (key, Vec::new()));
    }
    alone
}

fn over(picture: Arc<TitlePicture>, placed: Vec<Placed>) -> TitleOver {
    TitleOver {
        picture,
        dx: 0,
        dy: 0,
        turn: [0.0, 0.0, 1.0, 0.0],
        alpha: 1.0,
        placed,
        nth: 0,
    }
}

impl Subtitles {
    pub(crate) fn set(&self, view: Option<SubtitleView>) -> bool {
        let mut held = lock(&self.view);
        let font_gen = crate::burn::font_generation();
        if held.as_deref() == view.as_ref() && lock(&self.kept).font_gen == font_gen {
            return false;
        }
        let timed = view.as_ref().map_or_else(Vec::new, |v| {
            v.cues
                .iter()
                .map(|c| Timed {
                    start: c.start,
                    end: c.end(),
                    text: c.text.clone(),
                    times: c.times(),
                    styles: c.words.iter().map(|w| w.style.clone()).collect(),
                    color: c.color.clone(),
                    style: v.style.for_cue(c.style.as_ref()),
                    place: c.place,
                    picture: c.picture.as_deref().cloned(),
                })
                .collect()
        });
        *lock(&self.ahead) = None;
        *lock(&self.kept) = Kept {
            font_gen,
            ..Kept::default()
        };
        *lock(&self.timed) = Arc::new(timed);
        *held = view.map(Arc::new);
        true
    }

    pub(crate) fn burned(&self, cues: &[crate::export::subtitles::Cue], style: &SubtitleStyle) {
        *lock(&self.ahead) = None;
        *lock(&self.burn_font_gen) = Some(crate::burn::font_generation());
        *lock(&self.timed) = Arc::new(timed_from_burn(cues, style));
    }

    fn font_gen(&self) -> u64 {
        lock(&self.burn_font_gen).unwrap_or_else(crate::burn::font_generation)
    }

    pub(crate) fn burn_ahead(
        &self,
        cues: &[crate::export::subtitles::Cue],
        style: &SubtitleStyle,
        fps: f64,
        size: (u32, u32),
        timeline: u32,
        frames: i64,
    ) {
        self.burned(cues, style);
        let timed = lock(&self.timed).clone();
        let end = timed
            .iter()
            .filter(|c| c.end > 0 && c.start < frames)
            .map(|c| c.end)
            .max()
            .unwrap_or(0)
            .min(frames);
        if end <= 0 {
            return;
        }
        let ahead = Ahead::spawn(
            timed,
            fps,
            size,
            timeline,
            self.font_gen(),
            end,
            burn_threads(),
        );
        *lock(&self.ahead) = Some(Arc::new(ahead));
    }

    pub(crate) fn skip_to(&self, t: i64) {
        if let Some(ahead) = lock(&self.ahead).clone() {
            ahead.skip_to(t);
        }
    }

    pub(crate) fn shown(&self, plan: &Plan, t: i64) -> (Vec<TitleOver>, bool) {
        let size = plan.size();
        self.shown_at(plan.fps().as_f64(), size, size.1, t)
    }

    pub(crate) fn shown_at(
        &self,
        fps: f64,
        size: (u32, u32),
        timeline: u32,
        t: i64,
    ) -> (Vec<TitleOver>, bool) {
        let timed = lock(&self.timed).clone();
        let font_gen = self.font_gen();
        let drawn = drawn_at(&timed, fps, size, timeline, font_gen, t);
        if drawn.is_empty() {
            return (Vec::new(), true);
        }
        let mut kept = lock(&self.kept);
        if kept.font_gen != font_gen {
            *kept = Kept {
                font_gen,
                ..Kept::default()
            };
            return (Vec::new(), false);
        }
        if let Some(out) = kept.overs(&drawn) {
            kept.last = Some(drawn);
            return (out, true);
        }
        let stand_in = kept.last.as_ref().and_then(|l| kept.overs(l));
        (stand_in.unwrap_or_default(), false)
    }

    pub(crate) fn draw(&self, plan: &Plan, t: i64) -> bool {
        let size = plan.size();
        let font_gen = self.font_gen();
        self.pictures_at(plan.fps().as_f64(), size, size.1, font_gen, t)
            .0
    }

    pub(crate) fn hold(&self, plan: &Plan, t: i64) -> bool {
        let size = plan.size();
        self.hold_at(plan.fps().as_f64(), size, size.1, t)
    }

    pub(crate) fn hold_at(&self, fps: f64, size: (u32, u32), timeline: u32, t: i64) -> bool {
        let font_gen = self.font_gen();
        let ahead = lock(&self.ahead).clone();
        let (painted, held) = match ahead.filter(|a| a.matches(fps, size, timeline)) {
            Some(ahead) => {
                let timed = lock(&self.timed).clone();
                let keys: Vec<Key> = drawn_at(&timed, fps, size, timeline, font_gen, t)
                    .into_iter()
                    .map(|(k, _)| k)
                    .collect();
                ahead.take(&keys, t)
            }
            None => self.pictures_at(fps, size, timeline, font_gen, t),
        };
        let mut kept = lock(&self.kept);
        kept.held = HeldTitles::new(held);
        kept.font_gen = font_gen;
        painted
    }

    fn pictures_at(
        &self,
        fps: f64,
        size: (u32, u32),
        timeline: u32,
        font_gen: u64,
        t: i64,
    ) -> (bool, Vec<(TitleKey, TitlePictures)>) {
        let timed = lock(&self.timed).clone();
        let mut painted = false;
        let mut out = Vec::new();
        for (key, _) in drawn_at(&timed, fps, size, timeline, font_gen, t) {
            let whole = TitleKey::Cues(key.clone());
            let found = lock(&self.kept).held.get(&whole);
            let pictures = found.unwrap_or_else(|| {
                let pictures = painted_of(&key);
                store::global().keep_titles(whole.clone(), pictures.clone());
                painted = true;
                pictures
            });
            out.push((whole, pictures));
        }
        (painted, out)
    }
}

fn painted_of(key: &Key) -> TitlePictures {
    let (w, h) = key.size;
    let cues: Vec<crate::burn::Painted<'_>> = key
        .cues
        .iter()
        .map(|(shown, place, style)| crate::burn::Painted {
            shown,
            place: *place,
            style,
        })
        .collect();
    crate::burn::paint(&cues, w, h, key.timeline)
        .all()
        .into_iter()
        .map(|s| {
            Some(Arc::new(TitlePicture {
                left: s.x,
                top: s.y,
                width: s.width,
                height: s.height,
                lift: s.lift,
                travel: s.travel,
                frame: (w, h),
                float: s.float,
                rgba: s.premultiplied(),
            }))
        })
        .collect()
}

fn timed_from_burn(cues: &[crate::export::subtitles::Cue], style: &SubtitleStyle) -> Vec<Timed> {
    cues.iter()
        .map(|c| Timed {
            start: c.start,
            end: c.end,
            text: c.text.clone(),
            times: c.words.clone(),
            styles: c.word_styles.clone(),
            color: c.color.clone(),
            style: style.for_cue(c.style.as_ref()),
            place: c.place,
            picture: c.picture.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use vidcut_core::model::{Picture, Place, SubtitleStyle, SubtitleWords, WordsShow};

    use super::{BURN_AHEAD, Subtitles, lock};
    use crate::export::subtitles::Cue;
    use crate::player::frame::TitleOver;

    fn pop_style() -> SubtitleStyle {
        SubtitleStyle {
            words: Some(SubtitleWords {
                show: Some(WordsShow::Highlight),
                pop: Some(1.3),
                ..SubtitleWords::default()
            }),
            ..SubtitleStyle::default()
        }
    }

    fn cue(start: i64, end: i64, text: &str, words: Vec<i64>, picture: Option<Picture>) -> Cue {
        Cue {
            start,
            end,
            text: text.into(),
            place: Place::Bottom,
            words,
            word_styles: Vec::new(),
            color: None,
            style: None,
            picture,
        }
    }

    fn picture_bytes(overs: &[TitleOver]) -> Vec<(i32, i32, u32, u32, usize, Vec<u8>)> {
        overs
            .iter()
            .map(|o| {
                let p = &o.picture;
                (
                    p.left,
                    p.top,
                    p.width,
                    p.height,
                    o.placed.len(),
                    p.rgba.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn burn_ahead_draws_the_same_pop_frames_as_synchronous_burn() {
        let cues = vec![cue(0, 12, "alpha beta", vec![0, 5], None)];
        let style = pop_style();
        let sync = Subtitles::default();
        sync.burned(&cues, &style);
        let ahead = Subtitles::default();
        ahead.burn_ahead(&cues, &style, 30.0, (320, 180), 180, 12);
        for t in 0..12 {
            sync.hold_at(30.0, (320, 180), 180, t);
            ahead.hold_at(30.0, (320, 180), 180, t);
            let a = sync.shown_at(30.0, (320, 180), 180, t).0;
            let b = ahead.shown_at(30.0, (320, 180), 180, t).0;
            assert_eq!(picture_bytes(&b), picture_bytes(&a), "frame {t}");
        }
    }

    #[test]
    fn burn_ahead_leaves_gaps_empty_between_cues() {
        let cues = vec![
            cue(0, 3, "before gap", Vec::new(), None),
            cue(7, 10, "after gap", Vec::new(), None),
        ];
        let style = SubtitleStyle::default();
        let ahead = Subtitles::default();
        ahead.burn_ahead(&cues, &style, 30.0, (320, 180), 180, 10);
        let counts: Vec<usize> = (0..10)
            .map(|t| {
                ahead.hold_at(30.0, (320, 180), 180, t);
                ahead.shown_at(30.0, (320, 180), 180, t).0.len()
            })
            .collect();
        assert_eq!(counts, [1, 1, 1, 0, 0, 0, 0, 1, 1, 1]);
    }

    #[test]
    fn burn_ahead_keeps_placed_frame_offset_for_picture_cues() {
        let cues = vec![cue(4, 8, "gamma", Vec::new(), Some(Picture::default()))];
        let style = SubtitleStyle::default();
        let ahead = Subtitles::default();
        ahead.burn_ahead(&cues, &style, 30.0, (320, 180), 180, 8);
        ahead.hold_at(30.0, (320, 180), 180, 6);
        let overs = ahead.shown_at(30.0, (320, 180), 180, 6).0;
        assert_eq!(overs.len(), 1);
        assert_eq!(overs[0].placed.len(), 1);
        assert_eq!(overs[0].placed[0].source, 2);
    }

    #[test]
    fn burn_ahead_skip_to_jumps_to_later_cues() {
        let cues = vec![
            cue(0, 4, "first line", Vec::new(), None),
            cue(40, 45, "after skip", Vec::new(), None),
        ];
        let style = SubtitleStyle::default();
        let sync = Subtitles::default();
        sync.burned(&cues, &style);
        let ahead = Subtitles::default();
        ahead.burn_ahead(&cues, &style, 30.0, (320, 180), 180, 50);
        ahead.skip_to(40);
        sync.hold_at(30.0, (320, 180), 180, 40);
        ahead.hold_at(30.0, (320, 180), 180, 40);
        let a = sync.shown_at(30.0, (320, 180), 180, 40).0;
        let b = ahead.shown_at(30.0, (320, 180), 180, 40).0;
        assert_eq!(b.len(), 1);
        assert_eq!(picture_bytes(&b), picture_bytes(&a));
    }

    #[test]
    fn burn_ahead_bounds_its_queue_on_many_pop_frames() {
        let words: Vec<i64> = (0..12).map(|i| i * 8).collect();
        let text = "one two three four five six seven eight nine ten eleven twelve";
        let cues = vec![cue(0, 100, text, words, None)];
        let ahead = Subtitles::default();
        ahead.burn_ahead(&cues, &pop_style(), 30.0, (320, 180), 180, 100);
        let worker = lock(&ahead.ahead).clone().expect("workers started");
        assert!(lock(&worker.shared.state).queue.len() <= BURN_AHEAD);
        for t in 0..30 {
            ahead.hold_at(30.0, (320, 180), 180, t);
            assert!(lock(&worker.shared.state).queue.len() <= BURN_AHEAD);
        }
    }

    #[test]
    fn burn_ahead_spawns_no_workers_without_visible_cues() {
        let style = SubtitleStyle::default();
        let empty = Subtitles::default();
        empty.burn_ahead(&[], &style, 30.0, (320, 180), 180, 30);
        assert!(lock(&empty.ahead).is_none());
        let past = Subtitles::default();
        past.burn_ahead(
            &[cue(40, 50, "outside", Vec::new(), None)],
            &style,
            30.0,
            (320, 180),
            180,
            30,
        );
        assert!(lock(&past.ahead).is_none());
    }
}
