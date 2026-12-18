use crate::model::{EffectOp, Effects, KeptEffect};

pub fn rounded(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

pub fn cut(effects: &mut Option<Effects>, head: bool, tail: bool) {
    if let Some(e) = effects {
        e.cut(head, tail);
        if e.items.is_empty() {
            *effects = None;
        }
    }
}

pub fn join(first: &Option<Effects>, second: &Option<Effects>) -> Option<Option<Effects>> {
    let has_fade = |e: &Option<Effects>, head: bool| {
        e.as_ref().is_some_and(|e| {
            e.items.iter().any(|it| {
                if head {
                    it.head_fade > 0.0
                } else {
                    it.tail_fade() > 0.0
                }
            })
        })
    };
    if has_fade(first, false) || has_fade(second, true) {
        return None;
    }
    fn non_fade(e: &Option<Effects>) -> Vec<&KeptEffect> {
        let Some(e) = e.as_ref() else {
            return Vec::new();
        };
        let eq_on = e.items.iter().any(|it| it.eq_on);
        e.items
            .iter()
            .filter(|it| it.active_without_fades || (eq_on && it.eq_band))
            .collect()
    }
    let (a_items, b_items) = (non_fade(first), non_fade(second));
    if a_items.is_empty() != b_items.is_empty() {
        return None;
    }
    if !a_items.is_empty() {
        let (Some(a), Some(b)) = (first.as_ref(), second.as_ref()) else {
            return None;
        };
        if a.from != b.from || a_items.len() != b_items.len() {
            return None;
        }
        for (x, y) in a_items.iter().zip(&b_items) {
            if x.without_fades_hash != y.without_fades_hash
                || (x.has_keys && x.stretches != y.stretches)
            {
                return None;
            }
        }
    }
    let Some(second) = second else {
        return Some(first.clone());
    };
    let mut joined = first.clone().unwrap_or_else(|| Effects {
        from: second.from,
        list: Vec::new(),
        items: Vec::new(),
        ops: Vec::new(),
    });
    let mut changed = false;
    for it in &second.items {
        let mut missing = false;
        if it.has_tail_video_param {
            match joined.items.iter_mut().find(|q| q.has_tail_video_param) {
                Some(q) => {
                    q.tail_fade_video = it.tail_fade_video;
                    changed = true;
                }
                None => missing = true,
            }
        }
        if it.has_tail_audio_param {
            match joined.items.iter_mut().find(|q| q.has_tail_audio_param) {
                Some(q) => {
                    q.tail_fade_audio = it.tail_fade_audio;
                    changed = true;
                }
                None => missing = true,
            }
        }
        if missing {
            let mut added = it.clone();
            added.head_fade = 0.0;
            joined.items.push(added);
            changed = true;
        }
    }
    if changed {
        joined.ops.push(EffectOp::Join {
            second: Box::new(second.clone()),
        });
    }
    Some(Some(joined))
}

impl Effects {
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for n in self.items.iter().map(|it| &it.name) {
            if !n.is_empty() && !names.contains(n) {
                names.push(n.clone());
            }
        }
        names
    }

    fn cut(&mut self, head: bool, tail: bool) {
        for it in &mut self.items {
            if head {
                it.head_fade = 0.0;
            }
            if tail {
                it.tail_fade_video = 0.0;
                it.tail_fade_audio = 0.0;
            }
        }
        let eq_on = self.items.iter().any(|it| it.eq_on);
        let before = self.items.len();
        self.items.retain(|it| it.is_active(eq_on));
        if head || tail || self.items.len() != before {
            self.ops.push(EffectOp::Cut { head, tail });
        }
    }

    pub(crate) fn stretch(&mut self, ratio: f64) {
        if ratio != 1.0 {
            for it in &mut self.items {
                it.head_fade = (it.head_fade * ratio).round();
                it.tail_fade_video = (it.tail_fade_video * ratio).round();
                it.tail_fade_audio = (it.tail_fade_audio * ratio).round();
                if it.has_keys {
                    it.stretches.push(ratio);
                }
            }
            self.ops.push(EffectOp::Stretch { ratio });
        }
    }
}
