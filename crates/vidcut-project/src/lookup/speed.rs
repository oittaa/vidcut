use crate::error::{Error, Result};
use crate::lookup::{linked, main_index};
use crate::model::{Clip, ClipRef, Ease, Edge, Media, Project};

pub fn paced<'a>(p: &Project, c: impl Into<ClipRef<'a>>) -> bool {
    let c = c.into();
    c.takes_speed() && !p.media(c.media).is_some_and(Media::is_still)
}

pub fn key_ease(c: ClipRef<'_>, frame: i64) -> Option<Ease> {
    let map = &c.speed.as_ref()?.sections;
    let i = map.iter().position(|s| s.at == frame).filter(|&i| i > 0)?;
    Some(if map[i].ease.is_some() {
        Ease::EaseInOut
    } else {
        Ease::Linear
    })
}

pub fn changeable(p: &Project, id: &str) -> Result<Clip> {
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if !c.takes_speed() {
        return Err(Error::invalid(format!(
            "{id} has no source media: it has no speed keyframes"
        )));
    }
    if p.media(c.media).is_some_and(Media::is_still) {
        return Err(Error::invalid(format!(
            "{id} is a still: it has no speed keyframes"
        )));
    }
    Ok(c.to_clip())
}

#[derive(Default)]
pub struct Stretch {
    pub lead: Clip,
    pub anchor: String,
    pub hold: i64,
    pub at: i64,
}

impl Stretch {
    pub fn of(p: &Project, id: &str, edge: Edge, (alone, ripples): (bool, bool)) -> Result<Self> {
        let c = changeable(p, id)?;
        let lead = match alone {
            true => c.clone(),
            false => changeable(p, &speed_leads(p, std::slice::from_ref(&c.id))[0])?,
        };
        let anchor = anchor(p, lead.as_ref(), ripples && !alone).to_clip();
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

pub fn speed_lead(p: &Project, id: &str) -> Option<Clip> {
    let own = p.clip(id)?;
    let ties = linked::with_ties(p, &[id.to_string()]);
    let mut all = ties.iter().filter_map(|id| p.clip(id));
    Some(all.find(|&c| paced(p, c)).unwrap_or(own).to_clip())
}

pub fn anchor<'a>(p: &'a Project, lead: ClipRef<'a>, ripples: bool) -> ClipRef<'a> {
    let main = p.tracks.at(main_index(p));
    let ties = match ripples && !lead.video {
        true => p.tied(lead.id),
        false => Vec::new(),
    };
    ties.iter().find_map(|id| main.clip(id)).unwrap_or(lead)
}

pub fn speed_leads(p: &Project, ids: &[String]) -> Vec<String> {
    let leads = linked::leads(p, ids);
    let lead = |id: String| speed_lead(p, &id).map_or(id, |c| c.id);
    leads.into_iter().map(lead).collect()
}

pub fn changes(p: &Project, ids: &[String]) -> Vec<String> {
    let mut leads = speed_leads(p, ids);
    leads.retain(|id| p.clip(id).is_some_and(ClipRef::takes_speed));
    leads
}
