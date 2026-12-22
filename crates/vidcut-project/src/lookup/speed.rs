use crate::lookup::{linked, main_index};
use crate::model::SheetId;
use crate::model::{Clip, ClipId, Ease, Edge, Media, Project, Timed};
use std::borrow::Borrow;
use vidcut_base::error::{Error, Result};

pub fn paced(p: &Project, c: &Clip) -> bool {
    c.takes_speed() && !p.clip_media(c).is_some_and(Media::is_still)
}

pub fn key_ease(c: &Clip, frame: i64) -> Option<Ease> {
    let map = &c.speed.as_ref()?.sections;
    let i = map.iter().position(|s| s.at == frame).filter(|&i| i > 0)?;
    Some(if map[i].ease.is_some() {
        Ease::EaseInOut
    } else {
        Ease::Linear
    })
}

pub fn changeable(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<Timed> {
    let c = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if !c.takes_speed() {
        return Err(Error::invalid(format!(
            "{id} has no source media: it has no speed keyframes"
        )));
    }
    if p.clip_media(&c).is_some_and(Media::is_still) {
        return Err(Error::invalid(format!(
            "{id} is a still: it has no speed keyframes"
        )));
    }
    Ok(c.cloned())
}

pub struct Stretch {
    pub lead: Timed,
    pub anchor: ClipId,
    pub hold: i64,
    pub at: i64,
}

impl Stretch {
    pub fn of(
        p: &Project,
        sheet_id: &SheetId,
        id: ClipId,
        edge: Edge,
        (alone, ripples): (bool, bool),
    ) -> Result<Self> {
        let c = changeable(p, sheet_id, id)?;
        let lead = match alone {
            true => c.clone(),
            false => changeable(p, sheet_id, speed_leads(p, sheet_id, [c.id])[0])?,
        };
        let anchor = anchor(p, sheet_id, lead.view(), ripples && !alone).cloned();
        let (hold, at) = match edge {
            Edge::Head => (anchor.end(), c.start),
            Edge::Tail => (anchor.start, c.end()),
        };
        let reaches = match edge {
            Edge::Head => at < hold,
            Edge::Tail => at > hold,
        };
        match reaches {
            true => Ok(Self {
                lead,
                anchor: anchor.id,
                hold,
                at,
            }),
            false => Err(Error::invalid(format!(
                "this edge of {id} is past the other end of {}, its linked clip: \
                 stretch {} or turn Linked Selection off",
                anchor.id, anchor.id
            ))),
        }
    }

    pub fn length(&self, to: i64) -> i64 {
        let share = (to - self.hold) as f64 / (self.at - self.hold) as f64;
        (self.lead.duration as f64 * share).round().clamp(1.0, 1e12) as i64
    }

    pub fn place(&self, t: i64, length: i64) -> i64 {
        let share = length as f64 / self.lead.duration as f64;
        self.hold + ((t - self.hold) as f64 * share).round() as i64
    }
}

pub fn speed_lead(p: &Project, sheet_id: &SheetId, id: ClipId) -> Option<Timed> {
    let own = p.clip(sheet_id, id)?;
    let ties = linked::with_ties(p, sheet_id, [id]);
    let mut all = ties.into_iter().filter_map(|id| p.clip(sheet_id, id));
    Some(all.find(|c| paced(p, c)).unwrap_or(own).cloned())
}

pub fn anchor<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    lead: Timed<&'a Clip>,
    ripples: bool,
) -> Timed<&'a Clip> {
    let main = p.tracks(sheet_id).at(main_index(p, sheet_id));
    let ties = match ripples && !lead.video {
        true => p.tied(sheet_id, lead.id),
        false => Vec::new(),
    };
    ties.iter().find_map(|&id| main.clip(id)).unwrap_or(lead)
}

pub fn speed_leads(
    p: &Project,
    sheet_id: &SheetId,
    ids: impl IntoIterator<Item: Borrow<ClipId>>,
) -> Vec<ClipId> {
    let leads = linked::leads(p, sheet_id, ids);
    let lead = |id| speed_lead(p, sheet_id, id).map_or(id, |c| c.id);
    leads.into_iter().map(lead).collect()
}

pub fn changes(
    p: &Project,
    sheet_id: &SheetId,
    ids: impl IntoIterator<Item: Borrow<ClipId>>,
) -> Vec<ClipId> {
    let mut leads = speed_leads(p, sheet_id, ids);
    leads.retain(|&id| p.clip(sheet_id, id).is_some_and(|c| c.takes_speed()));
    leads
}

pub fn rate_stretch_bounds(c: &crate::model::Clip) -> (i64, i64) {
    let mut min_s = f64::INFINITY;
    let mut max_s = 0.0_f64;
    if let Some(speed) = &c.speed {
        for sec in speed.sections.iter() {
            let s = sec.speed.abs();
            if s > 0.0 {
                min_s = min_s.min(s);
                max_s = max_s.max(s);
            }
        }
    } else {
        min_s = 1.0;
        max_s = 1.0;
    }
    if max_s <= 0.0 || !min_s.is_finite() {
        return (1, i64::MAX / 4);
    }
    let min_dur = ((c.duration as f64 * max_s) / *crate::model::Speed::RANGE.end())
        .ceil()
        .max(1.0) as i64;
    let max_dur = ((c.duration as f64 * min_s) / *crate::model::Speed::RANGE.start())
        .floor()
        .clamp(min_dur as f64, (i64::MAX / 4) as f64) as i64;
    (min_dur, max_dur)
}
