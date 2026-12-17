use std::borrow::Cow;
use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::automation::CopiedLine;
use crate::conform::{self, Rates};
use crate::model::CopiedKey;
use crate::model::{Grade, GradeNode, GradeVersion, Project, StillSource, TrackClip, TrackCue};
use crate::time::Rational;

pub trait Conform: Clone {
    fn conform(&mut self, r: Rates, file: Option<Rational>);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Copied<T> {
    /// The frame rate that the copy counts its frames at.
    fps: Rational,
    #[serde(flatten)]
    of: T,
}

impl<T> Copied<T> {
    pub fn new(of: T, fps: Rational) -> Self {
        Self { fps, of }
    }

    pub fn sent(of: T, fps: Option<Rational>, p: &Project) -> Self {
        Self::new(of, fps.unwrap_or_else(|| p.fps()))
    }

    pub fn fps(&self) -> Rational {
        self.fps
    }

    pub fn raw(&self) -> &T {
        &self.of
    }

    pub fn raw_mut(&mut self) -> &mut T {
        &mut self.of
    }

    pub fn map<U>(self, to: impl FnOnce(T) -> U) -> Copied<U> {
        Copied::new(to(self.of), self.fps)
    }
}

impl<T: Clone> Copied<T> {
    pub fn parts(&self) -> (Option<T>, Option<Rational>) {
        (Some(self.of.clone()), Some(self.fps))
    }
}

impl<T: Serialize> Copied<T> {
    pub fn reply(&self, name: &str) -> Value {
        json!({ name: self.of, "fps": self.fps })
    }
}

impl<T: DeserializeOwned> Copied<T> {
    pub fn read(reply: &Value, name: &str) -> Option<Self> {
        let of = T::deserialize(reply.get(name)?).ok()?;
        let fps = Rational::deserialize(reply.get("fps")?).ok()?;
        Some(Self::new(of, fps))
    }
}

impl<T: Conform> Copied<T> {
    pub fn at(&self, fps: Rational, file: Option<Rational>) -> Cow<'_, T> {
        match Rates::new(self.fps, fps) {
            None => Cow::Borrowed(&self.of),
            Some(r) => {
                let mut of = self.of.clone();
                of.conform(r, file);
                Cow::Owned(of)
            }
        }
    }

    pub fn onto(&self, p: &Project, file: Option<Rational>) -> Cow<'_, T> {
        self.at(p.fps(), file)
    }
}

impl Copied<Vec<TrackClip>> {
    pub fn laid(self, p: &Project) -> Vec<TrackClip> {
        let mut clips = self.of;
        if let Some(r) = Rates::new(self.fps, p.fps()) {
            conform::clips(p, &mut clips, r);
            clips.retain(|c| c.clip.duration > 0);
        }
        clips
    }
}

impl Conform for Vec<TrackCue> {
    fn conform(&mut self, r: Rates, _: Option<Rational>) {
        conform::cues(self, r);
    }
}

impl Conform for Vec<CopiedKey> {
    fn conform(&mut self, r: Rates, _: Option<Rational>) {
        for k in self.iter_mut() {
            k.renumber(&r);
        }
        let mut taken = BTreeSet::new();
        self.retain(|k| taken.insert((k.param, k.offset)));
    }
}

impl Conform for CopiedLine {
    fn conform(&mut self, r: Rates, _: Option<Rational>) {
        self.retimed(|f| r.frame(f));
    }
}

impl Conform for CopiedNode {
    fn conform(&mut self, r: Rates, file: Option<Rational>) {
        self.renumber(&r.on(file));
    }
}

impl Conform for GradeNode {
    fn conform(&mut self, r: Rates, file: Option<Rational>) {
        self.renumber(&r.on(file));
    }
}

impl Conform for Grade {
    fn conform(&mut self, r: Rates, file: Option<Rational>) {
        self.renumber(&r.on(file));
    }
}

impl Conform for StillSource {
    fn conform(&mut self, r: Rates, _: Option<Rational>) {
        self.first = r.frame(self.first);
        self.last = (r.frame(self.last + 1) - 1).max(self.first);
        self.at = r.frame(self.at).clamp(self.first, self.last);
    }
}

impl<A: Conform, B: Conform> Conform for (A, B) {
    fn conform(&mut self, r: Rates, file: Option<Rational>) {
        self.0.conform(r, file);
        self.1.conform(r, file);
    }
}

impl Conform for GradeVersion {
    fn conform(&mut self, r: Rates, file: Option<Rational>) {
        if let Some(g) = &mut self.grade {
            g.conform(r, file);
        }
    }
}

/// The settings of a corrector: what `grade.copy` returns and
/// `grade.paste` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedNode {
    /// Its values before its first keyframe.
    pub values: crate::model::Corrector,
    /// Its keyframes, each on its frame from the start of the clip. Left
    /// out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<crate::model::GradeKey>,
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub on: bool,
    /// As `animated` of a grade node. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    /// As `key` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyOutput::is_usual")]
    pub key: crate::model::KeyOutput,
    /// As `key_input` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyInput::is_usual")]
    pub key_input: crate::model::KeyInput,
    /// As `qualifier` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::Qualifier::is_usual")]
    pub qualifier: crate::model::Qualifier,
    /// As `windows` of a grade node. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<crate::model::GradeWindow>,
    /// The effect in the corrector, with its keyframes shifted from the clip's
    /// start. Left out when the node has no effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<crate::model::Effect>,
    /// The shared node that the node is a copy of. A paste makes the
    /// target node a copy of it too. Left out when the node is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<u64>,
}
