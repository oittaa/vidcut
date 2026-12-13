use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::Speakers;
use crate::speakers;
use crate::transcript::Said;

pub const MODEL: &str = "wespeaker";
pub const MATCH_THRESHOLD: f32 = 0.65;
pub const MAX_SAMPLES: usize = 16;
pub const VOICE_PREFIX: &str = "voice:";
const TURN_GAP_SECS: f64 = 0.35;
const OVERLAP_MARGIN_SECS: f64 = 0.05;
const MIN_CLEAN_SPAN_SECS: f64 = 0.25;

pub fn known_person(id: &str) -> String {
    format!("{VOICE_PREFIX}{id}")
}

pub fn known_id(person: &str) -> Option<&str> {
    person.strip_prefix(VOICE_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Signature {
    pub model: String,
    pub secs: f64,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiceSample {
    pub secs: f64,
    pub vector: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KnownVoice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub model: String,
    pub samples: Vec<VoiceSample>,
}

impl KnownVoice {
    pub fn centroid(&self) -> Option<Vec<f32>> {
        let items: Vec<(f64, &[f32])> = self
            .samples
            .iter()
            .map(|s| (s.secs, s.vector.as_slice()))
            .collect();
        centroid(&items)
    }

    pub fn total_secs(&self) -> f64 {
        self.samples.iter().map(|s| s.secs.max(0.0)).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Library {
    #[serde(default)]
    pub voices: Vec<KnownVoice>,
}

pub fn path() -> PathBuf {
    crate::dirs::config().join("voices.json")
}

pub fn read(path: &Path) -> Result<Library> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Library::default()),
        Err(e) => return Err(Error::internal(format!("{}: {e}", path.display()))),
    };
    serde_json::from_str(&text).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
}

pub fn change<T>(
    path: &Path,
    dry_run: bool,
    edit: impl FnOnce(&mut Library) -> Result<T>,
) -> Result<T> {
    if dry_run {
        return edit(&mut read(path)?);
    }
    let failed = |e: std::io::Error| Error::internal(format!("{}: {e}", path.display()));
    let _held = crate::temp::lock(path).map_err(failed)?;
    let mut lib = read(path)?;
    let done = edit(&mut lib)?;
    let text = serde_json::to_string_pretty(&lib).map_err(|e| Error::internal(e.to_string()))?;
    crate::temp::write(path, text.as_bytes()).map_err(failed)?;
    Ok(done)
}

impl Library {
    pub fn find(&self, query: &str) -> Option<&KnownVoice> {
        let q = query.trim();
        self.voices
            .iter()
            .find(|v| v.id == q)
            .or_else(|| self.voices.iter().find(|v| v.name.eq_ignore_ascii_case(q)))
    }

    pub fn find_mut(&mut self, query: &str) -> Option<&mut KnownVoice> {
        let q = query.trim();
        let idx = self.voices.iter().position(|v| v.id == q).or_else(|| {
            self.voices
                .iter()
                .position(|v| v.name.eq_ignore_ascii_case(q))
        })?;
        self.voices.get_mut(idx)
    }

    pub fn next_id(&self) -> String {
        let max = self
            .voices
            .iter()
            .filter_map(|v| v.id.strip_prefix('v')?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        format!("v{}", max + 1)
    }

    pub fn enroll(
        &mut self,
        voice: Option<&str>,
        name: Option<&str>,
        color: Option<String>,
        sample: VoiceSample,
        model: &str,
    ) -> Result<(KnownVoice, bool)> {
        let vector = normalize(&sample.vector)
            .ok_or_else(|| Error::invalid("voice signature vector is empty or non-finite"))?;
        let sample = VoiceSample { vector, ..sample };
        if let Some(q) = voice.map(str::trim).filter(|s| !s.is_empty()) {
            let idx = self
                .voices
                .iter()
                .position(|v| v.id == q)
                .or_else(|| {
                    self.voices
                        .iter()
                        .position(|v| v.name.eq_ignore_ascii_case(q))
                })
                .ok_or_else(|| Error::not_found(format!("no known voice {q:?}")))?;
            if self.voices[idx].model != model {
                return Err(Error::invalid(format!(
                    "known voice {:?} uses model {}, not {model}",
                    self.voices[idx].name, self.voices[idx].model
                )));
            }
            if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
                if self
                    .voices
                    .iter()
                    .enumerate()
                    .any(|(i, v)| i != idx && v.name.eq_ignore_ascii_case(n))
                {
                    return Err(Error::conflict(format!(
                        "a known voice named {n:?} already exists"
                    )));
                }
                self.voices[idx].name = n.to_string();
            }
            if let Some(c) = color {
                self.voices[idx].color = (!c.is_empty()).then_some(c);
            }
            push_sample(&mut self.voices[idx].samples, sample);
            return Ok((self.voices[idx].clone(), false));
        }
        let name = name.map(str::trim).unwrap_or_default();
        if name.is_empty() {
            return Err(Error::usage("name: give a name for the known voice"));
        }
        if let Some(existing) = self
            .voices
            .iter_mut()
            .find(|v| v.name.eq_ignore_ascii_case(name))
        {
            if existing.model != model {
                return Err(Error::invalid(format!(
                    "known voice {:?} uses model {}, not {model}",
                    existing.name, existing.model
                )));
            }
            if let Some(c) = color {
                existing.color = (!c.is_empty()).then_some(c);
            }
            push_sample(&mut existing.samples, sample);
            return Ok((existing.clone(), false));
        }
        let id = self.next_id();
        let entry = KnownVoice {
            id,
            name: name.to_string(),
            color: color.filter(|c| !c.is_empty()),
            model: model.to_string(),
            samples: vec![sample],
        };
        self.voices.push(entry.clone());
        Ok((entry, true))
    }

    pub fn rename(
        &mut self,
        voice: &str,
        name: Option<&str>,
        color: Option<Option<String>>,
    ) -> Result<KnownVoice> {
        let q = voice.trim();
        let idx = self
            .voices
            .iter()
            .position(|v| v.id == q)
            .or_else(|| {
                self.voices
                    .iter()
                    .position(|v| v.name.eq_ignore_ascii_case(q))
            })
            .ok_or_else(|| Error::not_found(format!("no known voice {q:?}")))?;
        if let Some(n) = name.map(str::trim) {
            if n.is_empty() {
                return Err(Error::usage("name: give a non-empty name"));
            }
            if self
                .voices
                .iter()
                .enumerate()
                .any(|(i, v)| i != idx && v.name.eq_ignore_ascii_case(n))
            {
                return Err(Error::conflict(format!(
                    "a known voice named {n:?} already exists"
                )));
            }
            self.voices[idx].name = n.to_string();
        }
        if let Some(c) = color {
            self.voices[idx].color = c;
        }
        Ok(self.voices[idx].clone())
    }

    pub fn remove(&mut self, voice: &str) -> Result<KnownVoice> {
        let q = voice.trim();
        let idx = self
            .voices
            .iter()
            .position(|v| v.id == q)
            .or_else(|| {
                self.voices
                    .iter()
                    .position(|v| v.name.eq_ignore_ascii_case(q))
            })
            .ok_or_else(|| Error::not_found(format!("no known voice {q:?}")))?;
        Ok(self.voices.remove(idx))
    }
}

fn push_sample(samples: &mut Vec<VoiceSample>, sample: VoiceSample) {
    samples.push(sample);
    while samples.len() > MAX_SAMPLES {
        if let Some((drop_idx, _)) = samples
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.secs.total_cmp(&b.secs))
        {
            samples.remove(drop_idx);
        }
    }
}

pub fn normalize(v: &[f32]) -> Option<Vec<f32>> {
    if v.is_empty() || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let norm = v
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm <= 1e-12 {
        return None;
    }
    Some(v.iter().map(|&x| (f64::from(x) / norm) as f32).collect())
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| f64::from(x) * f64::from(y))
        .sum();
    dot.clamp(-1.0, 1.0) as f32
}

pub fn centroid(items: &[(f64, &[f32])]) -> Option<Vec<f32>> {
    let dim = items.first()?.1.len();
    if dim == 0 {
        return None;
    }
    let mut sum = vec![0.0f64; dim];
    let mut any = false;
    for &(secs, vec) in items {
        if vec.len() != dim {
            continue;
        }
        let Some(unit) = normalize(vec) else {
            continue;
        };
        let w = if secs.is_finite() && secs > 0.0 {
            secs
        } else {
            1.0
        };
        for (s, x) in sum.iter_mut().zip(unit) {
            *s += w * f64::from(x);
        }
        any = true;
    }
    if !any {
        return None;
    }
    let raw: Vec<f32> = sum.into_iter().map(|x| x as f32).collect();
    normalize(&raw)
}

pub fn best_assignment(scores: &[Vec<f32>], threshold: f32) -> Vec<(usize, usize, f32)> {
    let rows = scores.len();
    let cols = scores.first().map_or(0, Vec::len);
    if rows == 0 || cols == 0 {
        return Vec::new();
    }
    let n = rows.max(cols);
    let mut max_w = 0.0f64;
    let mut weights = vec![vec![0.0f64; n]; n];
    for r in 0..rows {
        for c in 0..cols.min(scores[r].len()) {
            let s = scores[r][c];
            if s.is_finite() && s >= threshold {
                let w = f64::from(s).max(0.0);
                weights[r][c] = w;
                if w > max_w {
                    max_w = w;
                }
            }
        }
    }
    if max_w <= 0.0 {
        return Vec::new();
    }
    let mut u = vec![0.0f64; n + 1];
    let mut v = vec![0.0f64; n + 1];
    let mut p = vec![0usize; n + 1];
    let mut way = vec![0usize; n + 1];
    for i in 1..=n {
        p[0] = i;
        let mut j0 = 0usize;
        let mut minv = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[j0] = true;
            let i0 = p[j0];
            let mut delta = f64::INFINITY;
            let mut j1 = 0usize;
            for j in 1..=n {
                if used[j] {
                    continue;
                }
                let cost = max_w - weights[i0 - 1][j - 1];
                let cur = cost - u[i0] - v[j];
                if cur < minv[j] {
                    minv[j] = cur;
                    way[j] = j0;
                }
                if minv[j] < delta {
                    delta = minv[j];
                    j1 = j;
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[p[j]] += delta;
                    v[j] -= delta;
                } else {
                    minv[j] -= delta;
                }
            }
            j0 = j1;
            if p[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            p[j0] = p[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }
    let mut out = Vec::new();
    for (j, &row_one) in p.iter().enumerate().take(n + 1).skip(1) {
        let r = row_one.saturating_sub(1);
        let c = j - 1;
        if r < rows && c < cols && scores[r][c].is_finite() && scores[r][c] >= threshold {
            out.push((r, c, scores[r][c]));
        }
    }
    out.sort_by_key(|&(r, _, _)| r);
    out
}

pub fn speaker_spans(said: &[Said]) -> BTreeMap<u32, Vec<(f64, f64)>> {
    let mut words: Vec<(f64, f64, u32)> = said
        .iter()
        .flat_map(|s| s.words.iter())
        .filter_map(|w| {
            let s = w.speaker?;
            (w.end > w.start && w.start.is_finite() && w.end.is_finite())
                .then_some((w.start, w.end, s))
        })
        .collect();
    words.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut turns: BTreeMap<u32, Vec<(f64, f64)>> = BTreeMap::new();
    for &(start, end, spk) in &words {
        let list = turns.entry(spk).or_default();
        let can_merge = list.last().is_some_and(|&(_, prev_end)| {
            start - prev_end <= TURN_GAP_SECS
                && !words
                    .iter()
                    .any(|&(os, oe, ospk)| ospk != spk && os < end && oe > prev_end)
        });
        if can_merge {
            if let Some(last) = list.last_mut() {
                last.1 = last.1.max(end);
            }
        } else {
            list.push((start, end));
        }
    }
    let all_turns: Vec<(f64, f64, u32)> = turns
        .iter()
        .flat_map(|(&spk, spans)| spans.iter().map(move |&(s, e)| (s, e, spk)))
        .collect();
    let mut clean: BTreeMap<u32, Vec<(f64, f64)>> = BTreeMap::new();
    for (spk, spans) in turns {
        let others: Vec<(f64, f64)> = all_turns
            .iter()
            .filter(|&&(_, _, o)| o != spk)
            .map(|&(s, e, _)| ((s - OVERLAP_MARGIN_SECS).max(0.0), e + OVERLAP_MARGIN_SECS))
            .collect();
        let mut kept = Vec::new();
        for span in spans {
            for part in subtract_spans(span, &others) {
                if part.1 - part.0 >= MIN_CLEAN_SPAN_SECS {
                    kept.push(part);
                }
            }
        }
        if !kept.is_empty() {
            clean.insert(spk, kept);
        }
    }
    clean
}

fn subtract_spans(span: (f64, f64), cut: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut pieces = vec![span];
    for &(cs, ce) in cut {
        let mut next = Vec::new();
        for (a, b) in pieces {
            if ce <= a || cs >= b {
                next.push((a, b));
                continue;
            }
            if cs > a {
                next.push((a, cs));
            }
            if ce < b {
                next.push((ce, b));
            }
        }
        pieces = next;
    }
    pieces
}

#[derive(Debug, Clone)]
pub struct ClipVoice {
    pub media: String,
    pub stream: u32,
    pub speaker: u32,
    pub run: String,
    pub signature: Signature,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceMatch {
    pub media: String,
    pub stream: u32,
    pub speaker: u32,
    pub old_person: String,
    pub person: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    pub score: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchReport {
    pub known: Vec<VoiceMatch>,
    pub matched: Vec<VoiceMatch>,
    pub relinked: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchConfig {
    pub threshold: f32,
    pub known: bool,
    pub clips: bool,
    pub replace: bool,
}

impl Default for MatchConfig {
    fn default() -> Self {
        Self {
            threshold: MATCH_THRESHOLD,
            known: true,
            clips: true,
            replace: false,
        }
    }
}

pub fn match_speakers(
    project_speakers: &mut Speakers,
    clips: &[ClipVoice],
    target_media: Option<&BTreeSet<String>>,
    library: &Library,
    config: MatchConfig,
) -> MatchReport {
    let mut by_clip: BTreeMap<(String, u32), Vec<&ClipVoice>> = BTreeMap::new();
    for cv in clips {
        by_clip
            .entry((cv.media.clone(), cv.stream))
            .or_default()
            .push(cv);
    }
    for list in by_clip.values_mut() {
        list.sort_by_key(|v| v.speaker);
    }
    let is_target = |media: &str| target_media.is_none_or(|t| t.contains(media));
    let mut people_sigs: BTreeMap<String, Vec<(f64, Vec<f32>)>> = BTreeMap::new();
    let mut report = MatchReport::default();

    for ((media, stream), list) in &by_clip {
        if is_target(media) {
            continue;
        }
        for cv in list {
            let key = speakers::voice(media, *stream, cv.speaker);
            let person = project_speakers
                .links
                .get(&key)
                .cloned()
                .unwrap_or_else(|| speakers::heard_person(&cv.run, cv.speaker));
            people_sigs
                .entry(person)
                .or_default()
                .push((cv.signature.secs, cv.signature.vector.clone()));
        }
    }

    let known_entries: Vec<(&KnownVoice, Vec<f32>)> = library
        .voices
        .iter()
        .filter_map(|kv| Some((kv, kv.centroid()?)))
        .collect();

    for ((media, stream), list) in &by_clip {
        if !is_target(media) {
            continue;
        }
        let mut prev_person: BTreeMap<String, String> = BTreeMap::new();
        for cv in list {
            let key = speakers::voice(media, *stream, cv.speaker);
            let prior = project_speakers
                .links
                .get(&key)
                .cloned()
                .unwrap_or_else(|| speakers::heard_person(&cv.run, cv.speaker));
            prev_person.insert(key, prior);
        }
        if config.replace {
            for cv in list {
                let key = speakers::voice(media, *stream, cv.speaker);
                project_speakers.links.remove(&key);
            }
        }
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut pending: Vec<&ClipVoice> = Vec::new();
        for cv in list {
            let key = speakers::voice(media, *stream, cv.speaker);
            if let Some(existing) = project_speakers.links.get(&key) {
                taken.insert(existing.clone());
            } else {
                pending.push(cv);
            }
        }

        if config.known && !pending.is_empty() && !known_entries.is_empty() {
            let candidates: Vec<(&KnownVoice, &[f32], String)> = known_entries
                .iter()
                .filter_map(|(kv, vec)| {
                    let existing_same_name = project_speakers
                        .names
                        .iter()
                        .find(|(_, n)| n.eq_ignore_ascii_case(&kv.name))
                        .map(|(k, _)| k.clone());
                    let person = existing_same_name.unwrap_or_else(|| known_person(&kv.id));
                    (!taken.contains(&person)).then_some((*kv, vec.as_slice(), person))
                })
                .collect();
            if !candidates.is_empty() {
                let mut scores = vec![vec![0.0f32; candidates.len()]; pending.len()];
                for (r, cv) in pending.iter().enumerate() {
                    for (c, (kv, vec, _)) in candidates.iter().enumerate() {
                        if cv.signature.model == kv.model {
                            scores[r][c] = cosine(&cv.signature.vector, vec);
                        }
                    }
                }
                let matched = best_assignment(&scores, config.threshold);
                let mut matched_rows = BTreeSet::new();
                for (r, c, score) in matched {
                    let cv = pending[r];
                    let (kv, _, ref person) = candidates[c];
                    let voice_key = speakers::voice(media, *stream, cv.speaker);
                    let old_person = prev_person
                        .get(&voice_key)
                        .cloned()
                        .unwrap_or_else(|| speakers::heard_person(&cv.run, cv.speaker));
                    let native = speakers::heard_person(&cv.run, cv.speaker);
                    if native != *person {
                        project_speakers.links.insert(voice_key, person.clone());
                    }
                    project_speakers
                        .names
                        .entry(person.clone())
                        .or_insert_with(|| kv.name.clone());
                    if let Some(color) = &kv.color {
                        project_speakers
                            .colors
                            .entry(person.clone())
                            .or_insert_with(|| color.clone());
                    }
                    taken.insert(person.clone());
                    if old_person != *person {
                        report.relinked.push((old_person.clone(), person.clone()));
                    }
                    report.known.push(VoiceMatch {
                        media: media.clone(),
                        stream: *stream,
                        speaker: cv.speaker,
                        old_person,
                        person: person.clone(),
                        name: project_speakers.name(person),
                        voice: Some(kv.id.clone()),
                        score,
                    });
                    matched_rows.insert(r);
                }
                let mut remaining = Vec::new();
                for (i, cv) in pending.into_iter().enumerate() {
                    if !matched_rows.contains(&i) {
                        remaining.push(cv);
                    }
                }
                pending = remaining;
            }
        }

        if config.clips && !pending.is_empty() && !people_sigs.is_empty() {
            let candidates: Vec<(String, Vec<f32>)> = people_sigs
                .iter()
                .filter(|(person, _)| !taken.contains(*person))
                .filter_map(|(person, sigs)| {
                    let items: Vec<(f64, &[f32])> =
                        sigs.iter().map(|(s, v)| (*s, v.as_slice())).collect();
                    Some((person.clone(), centroid(&items)?))
                })
                .collect();
            if !candidates.is_empty() {
                let mut scores = vec![vec![0.0f32; candidates.len()]; pending.len()];
                for (r, cv) in pending.iter().enumerate() {
                    for (c, (_, vec)) in candidates.iter().enumerate() {
                        scores[r][c] = cosine(&cv.signature.vector, vec);
                    }
                }
                let matched = best_assignment(&scores, config.threshold);
                for (r, c, score) in matched {
                    let cv = pending[r];
                    let (ref person, _) = candidates[c];
                    let voice_key = speakers::voice(media, *stream, cv.speaker);
                    let old_person = prev_person
                        .get(&voice_key)
                        .cloned()
                        .unwrap_or_else(|| speakers::heard_person(&cv.run, cv.speaker));
                    let native = speakers::heard_person(&cv.run, cv.speaker);
                    if native == *person {
                        taken.insert(person.clone());
                        if old_person != *person {
                            report.relinked.push((old_person, person.clone()));
                        }
                        continue;
                    }
                    project_speakers.links.insert(voice_key, person.clone());
                    taken.insert(person.clone());
                    if old_person != *person {
                        report.relinked.push((old_person.clone(), person.clone()));
                    }
                    report.matched.push(VoiceMatch {
                        media: media.clone(),
                        stream: *stream,
                        speaker: cv.speaker,
                        old_person,
                        person: person.clone(),
                        name: project_speakers.name(person),
                        voice: known_id(person).map(String::from),
                        score,
                    });
                }
            }
        }

        for cv in list {
            let key = speakers::voice(media, *stream, cv.speaker);
            let person = project_speakers
                .links
                .get(&key)
                .cloned()
                .unwrap_or_else(|| speakers::heard_person(&cv.run, cv.speaker));
            people_sigs
                .entry(person)
                .or_default()
                .push((cv.signature.secs, cv.signature.vector.clone()));
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Word;

    fn sig(v: [f32; 4], secs: f64) -> Signature {
        Signature {
            model: MODEL.into(),
            secs,
            vector: normalize(&v).unwrap(),
        }
    }

    #[test]
    fn best_assignment_picks_global_one_to_one_optimum() {
        let scores = vec![vec![0.90, 0.85], vec![0.88, 0.20]];
        let got = best_assignment(&scores, 0.50);
        assert_eq!(got, vec![(0, 1, 0.85), (1, 0, 0.88)]);
    }

    #[test]
    fn best_assignment_rejects_scores_below_threshold() {
        let scores = vec![vec![0.49, 0.30], vec![0.20, 0.72]];
        let got = best_assignment(&scores, 0.50);
        assert_eq!(got, vec![(1, 1, 0.72)]);
    }

    #[test]
    fn speaker_spans_removes_overlapping_crosstalk() {
        let said = vec![Said {
            start: 0.0,
            end: 5.0,
            text: String::new(),
            speech: Vec::new(),
            words: vec![
                Word {
                    start: 0.0,
                    end: 2.0,
                    text: "hello".into(),
                    joined: false,
                    speaker: Some(1),
                },
                Word {
                    start: 1.5,
                    end: 3.5,
                    text: "yes".into(),
                    joined: false,
                    speaker: Some(2),
                },
            ],
        }];
        let clean = speaker_spans(&said);
        assert_eq!(clean[&1], vec![(0.0, 1.45)]);
        assert_eq!(clean[&2], vec![(2.05, 3.5)]);
    }

    #[test]
    fn match_speakers_links_known_voices_and_cross_clip_one_to_one() {
        let mut lib = Library::default();
        let (alice, created) = lib
            .enroll(
                None,
                Some("Alice"),
                Some("#ffaa00".into()),
                VoiceSample {
                    secs: 5.0,
                    vector: vec![1.0, 0.0, 0.0, 0.0],
                    source: None,
                },
                MODEL,
            )
            .unwrap();
        assert!(created);
        assert_eq!(alice.id, "v1");

        let clips = vec![
            ClipVoice {
                media: "m1".into(),
                stream: 0,
                speaker: 1,
                run: "r1".into(),
                signature: sig([0.99, 0.10, 0.0, 0.0], 4.0),
            },
            ClipVoice {
                media: "m1".into(),
                stream: 0,
                speaker: 2,
                run: "r1".into(),
                signature: sig([0.0, 1.0, 0.0, 0.0], 4.0),
            },
            ClipVoice {
                media: "m2".into(),
                stream: 0,
                speaker: 1,
                run: "r2".into(),
                signature: sig([0.05, 0.99, 0.0, 0.0], 4.0),
            },
            ClipVoice {
                media: "m2".into(),
                stream: 0,
                speaker: 2,
                run: "r2".into(),
                signature: sig([0.0, 0.0, 1.0, 0.0], 4.0),
            },
        ];
        let mut sp = Speakers::default();
        let report = match_speakers(&mut sp, &clips, None, &lib, MatchConfig::default());
        assert_eq!(report.known.len(), 1);
        assert_eq!(sp.links.get("m1/0/1").map(String::as_str), Some("voice:v1"));
        assert_eq!(sp.names.get("voice:v1").map(String::as_str), Some("Alice"));
        assert_eq!(
            sp.colors.get("voice:v1").map(String::as_str),
            Some("#ffaa00")
        );
        assert_eq!(report.matched.len(), 1);
        assert_eq!(sp.links.get("m2/0/1").map(String::as_str), Some("r1/2"));
        assert_eq!(sp.links.get("m2/0/2"), None);
    }

    #[test]
    fn library_enroll_rename_and_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("voices.json");
        let mut lib = read(&file).unwrap();
        assert!(lib.voices.is_empty());
        let (v, created) = lib
            .enroll(
                None,
                Some("Alice"),
                None,
                VoiceSample {
                    secs: 3.0,
                    vector: vec![3.0, 4.0],
                    source: Some("clip1".into()),
                },
                MODEL,
            )
            .unwrap();
        assert!(created);
        assert_eq!(v.id, "v1");
        let renamed = lib
            .rename("v1", Some("Alice Smith"), Some(Some("#00ff00".into())))
            .unwrap();
        assert_eq!(renamed.name, "Alice Smith");
        assert_eq!(renamed.color.as_deref(), Some("#00ff00"));
        change(&file, false, |saved| {
            *saved = lib;
            Ok(())
        })
        .unwrap();
        let back = read(&file).unwrap();
        assert_eq!(back.voices.len(), 1);
        assert_eq!(back.voices[0].name, "Alice Smith");
        let mut back = back;
        let removed = back.remove("alice smith").unwrap();
        assert_eq!(removed.id, "v1");
        assert!(back.voices.is_empty());
    }

    #[test]
    fn match_speakers_replace_relinks_from_prior_link_and_skips_same_run_self_link() {
        let mut lib = Library::default();
        lib.enroll(
            None,
            Some("Alice"),
            None,
            VoiceSample {
                secs: 4.0,
                vector: vec![1.0, 0.0, 0.0, 0.0],
                source: None,
            },
            MODEL,
        )
        .unwrap();
        let clips = vec![
            ClipVoice {
                media: "m1".into(),
                stream: 0,
                speaker: 1,
                run: "shared".into(),
                signature: sig([1.0, 0.0, 0.0, 0.0], 4.0),
            },
            ClipVoice {
                media: "m1".into(),
                stream: 0,
                speaker: 2,
                run: "shared".into(),
                signature: sig([0.0, 1.0, 0.0, 0.0], 4.0),
            },
            ClipVoice {
                media: "m2".into(),
                stream: 0,
                speaker: 2,
                run: "shared".into(),
                signature: sig([0.0, 1.0, 0.0, 0.0], 4.0),
            },
        ];
        let mut sp = Speakers::default();
        sp.links.insert("m1/0/1".into(), "old_person".into());
        let report = match_speakers(
            &mut sp,
            &clips,
            None,
            &lib,
            MatchConfig {
                replace: true,
                ..MatchConfig::default()
            },
        );
        assert_eq!(report.known.len(), 1);
        assert_eq!(report.known[0].old_person, "old_person");
        assert_eq!(
            report.relinked,
            vec![("old_person".to_string(), "voice:v1".to_string())]
        );
        assert!(report.matched.is_empty());
        assert!(!sp.links.contains_key("m2/0/2"));
    }
}
