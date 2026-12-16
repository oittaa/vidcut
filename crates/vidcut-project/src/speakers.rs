pub use crate::model::{Assigned, Speakers};
use crate::model::{Cue, MediaId};
use crate::transcript::Word;

pub fn voice(media: MediaId, stream: u32, speaker: u32) -> String {
    format!("{media}/{stream}/{speaker}")
}

pub fn heard_person(run: &str, speaker: u32) -> String {
    format!("{run}/{speaker}")
}

impl Speakers {
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
            && self.links.is_empty()
            && self.assigned.is_empty()
            && self.colors.is_empty()
    }

    pub fn key_for(&self, person: &str) -> String {
        let person = person.trim();
        self.names
            .iter()
            .find(|(_, n)| n.as_str() == person)
            .map_or_else(|| person.to_string(), |(k, _)| k.clone())
    }

    pub fn color_of(&self, cue: &Cue) -> Option<String> {
        cue.color.clone().or_else(|| {
            cue.speaker
                .as_ref()
                .and_then(|k| self.colors.get(k).cloned())
        })
    }

    pub fn assigned_to(&self, media: MediaId, stream: u32, at: f64) -> Option<String> {
        self.assigned
            .iter()
            .rev()
            .find(|a| a.media == media && a.stream == stream && a.start <= at && at < a.end)
            .map(|a| a.person.clone())
    }

    pub fn share(&mut self, media: MediaId, with: MediaId) {
        let start = format!("{media}/");
        let links: Vec<(String, String)> = (self.links.iter())
            .filter_map(|(voice, person)| {
                let rest = voice.strip_prefix(&start)?;
                Some((format!("{with}/{rest}"), person.clone()))
            })
            .collect();
        self.links.extend(links);
        let assigned: Vec<Assigned> = (self.assigned.iter())
            .filter(|a| a.media == media)
            .map(|a| Assigned {
                media: with,
                ..a.clone()
            })
            .collect();
        self.assigned.extend(assigned);
    }

    pub fn word(&self, media: MediaId, stream: u32, run: Option<&str>, w: &Word) -> Option<String> {
        let at = (w.start + w.end) / 2.0;
        match (w.speaker, run) {
            (Some(n), Some(run)) => Some(self.person(media, stream, run, n, at)),
            _ => self.assigned_to(media, stream, at),
        }
    }

    pub fn person(&self, media: MediaId, stream: u32, run: &str, speaker: u32, at: f64) -> String {
        if let Some(a) = self.assigned_to(media, stream, at) {
            return a;
        }
        self.links
            .get(&voice(media, stream, speaker))
            .cloned()
            .unwrap_or_else(|| heard_person(run, speaker))
    }

    pub fn name(&self, person: &str) -> String {
        let number = person
            .rsplit('/')
            .next()
            .filter(|n| n.parse::<u32>().is_ok());
        match (self.names.get(person), number) {
            (Some(n), _) => n.clone(),
            (None, Some(n)) => format!("Speaker {n}"),
            (None, None) => person.to_string(),
        }
    }

    pub fn join(&mut self, from: &str, into: &str, voices: Vec<String>) {
        for v in self.links.values_mut().filter(|v| v.as_str() == from) {
            *v = into.to_string();
        }
        for v in voices {
            self.links.insert(v, into.to_string());
        }
        for a in self.assigned.iter_mut().filter(|a| a.person == from) {
            a.person = into.to_string();
        }
        if let Some(c) = self.colors.remove(from) {
            self.colors.entry(into.to_string()).or_insert(c);
        }
        self.names.remove(from);
    }

    pub fn assign(&mut self, a: Assigned) {
        let mut kept = Vec::new();
        for o in std::mem::take(&mut self.assigned) {
            if o.media != a.media || o.stream != a.stream || o.end <= a.start || o.start >= a.end {
                kept.push(o);
                continue;
            }
            if o.start < a.start {
                kept.push(Assigned {
                    end: a.start,
                    ..o.clone()
                });
            }
            if o.end > a.end {
                kept.push(Assigned { start: a.end, ..o });
            }
        }
        self.assigned = kept;
        if !a.person.is_empty() {
            self.assigned.push(a);
        }
    }
}
