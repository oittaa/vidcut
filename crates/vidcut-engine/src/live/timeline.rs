use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use vidcut_project::model::SheetId;

use vidcut_base::Result;
use vidcut_base::lru::Uncapped;
use vidcut_plan::render::ducking::{self, Measured, Unmeasured};
use vidcut_plan::render::{self, AudioPiece, RenderPlan, Sound, VideoPiece};
use vidcut_play::player;
use vidcut_project::Project;
use vidcut_project::model::{Media, Title};

use super::owners::playback::render_cache::Kept;
use super::{DUCK_KEPT, Msg, shown, trim_duck_kept};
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
    vidcut_plan::preview::apply_proxies(
        &mut plan,
        p,
        |proxy| vidcut_storage::cache::use_proxy(proxies, proxy),
        |m, s| s.ai() && vidcut_render::upscale_sizes::unfit(m, s.upscaler, timeline).is_some(),
    );
    plan
}

pub(super) fn lengthen(plan: &mut RenderPlan, frames: i64) {
    let before = plan.samples();
    plan.frames += frames;
    plan.range.1 += frames;
    let silence = plan.samples() - before;
    let strips = plan.strips.iter_mut().filter_map(|s| s.key.as_mut());
    let buses = plan.buses.iter_mut().filter_map(|b| b.key.as_mut());
    let keys = strips.chain(buses).flat_map(|key| &mut key.audio);
    for lane in plan.audio.iter_mut().chain(keys) {
        match lane.last_mut() {
            Some(AudioPiece::Silence { samples }) => *samples += silence,
            _ => lane.push(AudioPiece::Silence { samples: silence }),
        }
    }
}

pub(super) struct Heard {
    pub(super) project: Project,
    pub(super) sheet: SheetId,
    pub(super) end: i64,
    pub(super) tail: i64,
    ducks: DuckKept,
    tx: Sender<Msg>,
    made: OnceLock<Arc<Sound>>,
}

impl Heard {
    pub(super) fn of(
        sheet_id: &SheetId,
        project: Project,
        tail: i64,
        ducks: DuckKept,
        tx: Sender<Msg>,
    ) -> Self {
        Self {
            end: project.end(sheet_id),
            project,
            sheet: *sheet_id,
            tail,
            ducks,
            tx,
            made: OnceLock::new(),
        }
    }

    fn make(&self) -> Arc<Sound> {
        let (p, sheet_id) = (&self.project, &self.sheet);
        let (mut plan, lanes) = match render::flatten_sound(p, sheet_id, 0, self.end) {
            Ok(sound) => (Arc::unwrap_or_clone(sound.plan), sound.lanes),
            Err(e) => {
                let _ = self.tx.send(Msg::SoundFailed(e.message));
                (render::framed(p, (0, self.end)), Vec::new())
            }
        };
        plan.fonts = crate::present_fonts(p);
        let missing = hear(&mut plan, p, &self.ducks);
        if !missing.is_empty() {
            let _ = self.tx.send(Msg::DuckWanted(missing));
        }
        lengthen(&mut plan, self.tail);
        Arc::new(Sound {
            plan: plan.into(),
            lanes,
        })
    }
}

pub(super) struct Scrolled {
    pub(super) title: Title,
    pub(super) span: (i64, i64),
    pub(super) off: i64,
}

pub(super) struct Shown {
    pub(super) project: Project,
    pub(super) head: RenderPlan,
    pub(super) end: i64,
    pub(super) scrolled: Option<Scrolled>,
    pub(super) upscale: bool,
    pub(super) cache: Option<Kept>,
    pub(super) proxies: Arc<Path>,
    pub(super) heard: Arc<Heard>,
}

impl player::Timeline for Shown {
    fn pictures(&self, frame: i64) -> Result<RenderPlan> {
        let (p, end) = (&self.project, self.end);
        let near = render::stretch(p, &self.heard.sheet, end, frame.min(end - 1))?;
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
            plan.video.push(VideoPiece::black(tail));
            plan.frames += tail;
            plan.range.1 += tail;
        }
        Ok(plan)
    }

    fn sound(&self) -> Arc<Sound> {
        self.heard.made.get_or_init(|| self.heard.make()).clone()
    }

    fn sheet(&self) -> SheetId {
        self.heard.sheet
    }
}
