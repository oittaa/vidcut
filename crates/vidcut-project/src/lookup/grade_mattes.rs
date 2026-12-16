use crate::lookup::locate;
use crate::model::SheetId;
use crate::model::{ClipId, Media, Project};

pub struct Item {
    pub id: String,
    pub name: String,
}

pub struct Choices {
    pub own: Item,
    pub clip: Vec<Item>,
    pub timeline: Vec<Item>,
}

impl Choices {
    pub fn all(&self) -> impl Iterator<Item = &Item> {
        std::iter::once(&self.own)
            .chain(&self.clip)
            .chain(&self.timeline)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Mark(char),
    Number(usize, String, usize),
    Letter(char),
}

fn name_key(name: &str) -> (Vec<Part>, usize, String) {
    let low = name.to_lowercase();
    let mut chars = low.chars().peekable();
    let mut parts = Vec::new();
    while let Some(c) = chars.next() {
        let part = match c {
            '-' => continue,
            c if c.is_ascii_digit() => {
                let mut run = String::from(c);
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    run.push(d);
                }
                let value = run.trim_start_matches('0').to_string();
                Part::Number(value.len(), value, run.len())
            }
            c if c.is_alphanumeric() => Part::Letter(c),
            c => Part::Mark(c),
        };
        parts.push(part);
    }
    (parts, name.matches('-').count(), name.to_string())
}

fn items<'a>(mattes: impl Iterator<Item = &'a Media>) -> Vec<Item> {
    let mut out: Vec<&Media> = mattes.filter(|m| m.info.video.is_some()).collect();
    out.sort_by_cached_key(|m| name_key(&m.name));
    (out.into_iter())
        .map(|m| Item {
            id: m.id.clone(),
            name: m.name.clone(),
        })
        .collect()
}

pub fn choices(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Option<Choices> {
    let (ti, ci) = locate(p, sheet_id, clip).ok()?;
    let c = &p.tracks(sheet_id).at(ti).clips[ci];
    if c.compound().is_some() || c.generator().is_some() {
        return None;
    }
    let own = p.pooled(c.media()?).filter(|m| m.info.video.is_some())?;
    let timeline = (p.pool_media()).filter(|m| m.matte.as_ref().is_some_and(|x| x.of.is_none()));
    Some(Choices {
        own: Item {
            id: own.id.clone(),
            name: own.name.clone(),
        },
        clip: items(p.clip_mattes(&own.id)),
        timeline: items(timeline),
    })
}
