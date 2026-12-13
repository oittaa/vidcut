use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::model::{Copied, CopiedNode, Corrector, KeyInput, KeyOutput, Project, Qualifier};

use super::grade::{self, GradeOf};

const KEPT: [&str; 2] = ["label", "on"];
const WHOLE: [&str; 1] = ["keys"];
const KEYED: [&str; 4] = ["values", "key", "key_input", "qualifier"];
const UNKEYED: [&str; 4] = ["track", "moves", "keys", "auto_key"];
const WHOLE_LISTS: [&str; 1] = ["curves"];
const WHOLE_CURVES: [&str; 6] = [
    "hue_vs_hue",
    "hue_vs_sat",
    "hue_vs_lum",
    "lum_vs_sat",
    "sat_vs_sat",
    "sat_vs_lum",
];

#[derive(Debug, Clone)]
enum Step {
    Key(String),
    At(usize),
}

impl Step {
    fn of<'a>(&self, v: &'a Value) -> Option<&'a Value> {
        match self {
            Step::Key(k) => v.get(k),
            Step::At(i) => v.get(i),
        }
    }

    fn of_mut<'a>(&self, v: &'a mut Value) -> Option<&'a mut Value> {
        match self {
            Step::Key(k) => v.get_mut(k),
            Step::At(i) => v.get_mut(i),
        }
    }
}

fn json<T: Serialize>(c: &T) -> Result<Value> {
    serde_json::to_value(c).map_err(|e| Error::internal(e.to_string()))
}

fn part(path: &[Step]) -> Option<&str> {
    match path.first() {
        Some(Step::Key(k)) => Some(k.as_str()),
        _ => None,
    }
}

fn on_keys(target: &mut Value, now: &Value, paths: &[Vec<Step>]) -> Result<()> {
    let paths: Vec<&Vec<Step>> = (paths.iter())
        .filter(|p| part(p).is_some_and(|k| KEYED.contains(&k)))
        .collect();
    let Some(keys) = target.get_mut("keys").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    if paths.is_empty() {
        return Ok(());
    }
    let usual = [
        ("values", json(&Corrector::default())?),
        ("key", json(&KeyOutput::default())?),
        ("key_input", json(&KeyInput::default())?),
        ("qualifier", json(&Qualifier::default())?),
    ];
    for key in keys {
        if let Some(o) = key.as_object_mut() {
            for (name, value) in &usual {
                o.entry(*name).or_insert_with(|| value.clone());
            }
        }
        for path in &paths {
            took(key, now, path);
        }
    }
    Ok(())
}

fn window_keys(path: &[Step]) -> Option<usize> {
    match path {
        [Step::Key(w), Step::At(i), Step::Key(k)] if w == "windows" && k == "keys" => Some(*i),
        _ => None,
    }
}

fn on_window_keys(target: &mut Value, now: &Value, paths: &[Vec<Step>]) {
    let whole: BTreeSet<usize> = paths.iter().filter_map(|p| window_keys(p)).collect();
    for path in paths {
        let [Step::Key(w), Step::At(i), Step::Key(f), ..] = path.as_slice() else {
            continue;
        };
        if w != "windows" || UNKEYED.contains(&f.as_str()) || whole.contains(i) {
            continue;
        }
        let Some(source) = now.get("windows").and_then(|v| v.get(i)) else {
            continue;
        };
        let keys = (target.get_mut("windows").and_then(|v| v.get_mut(i)))
            .and_then(|v| v.get_mut("keys"))
            .and_then(Value::as_array_mut);
        for key in keys.into_iter().flatten() {
            if let Some(window) = key.get_mut("window") {
                took(window, source, &path[2..]);
            }
        }
    }
}

fn effect_type(v: &Value) -> Option<&str> {
    v.get("effect")?.get("kind")?.as_str()
}

fn effect_keys_path(path: &[Step]) -> bool {
    matches!(path, [Step::Key(e), Step::Key(k)] if e == "effect" && k == "keys")
}

fn whole(at: &[Step]) -> bool {
    window_keys(at).is_some()
        || effect_keys_path(at)
        || match at {
            [.., Step::Key(k), Step::At(_)] => WHOLE_LISTS.contains(&k.as_str()),
            [.., Step::Key(k)] => WHOLE_CURVES.contains(&k.as_str()),
            _ => false,
        }
}

fn changes(was: Option<&Value>, now: Option<&Value>, at: &[Step], out: &mut Vec<Vec<Step>>) {
    let deeper = |step: Step| [at, &[step]].concat();
    match (was, now) {
        (a, b) if whole(at) => {
            if a != b {
                out.push(at.to_vec());
            }
        }
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            for k in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                changes(a.get(k), b.get(k), &deeper(Step::Key(k.clone())), out);
            }
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                changes(Some(x), Some(y), &deeper(Step::At(i)), out);
            }
        }
        (a, b) if a != b => out.push(at.to_vec()),
        _ => {}
    }
}

fn changed(was: &Value, now: &Value) -> Vec<Vec<Step>> {
    let mut out = Vec::new();
    let (Some(a), Some(b)) = (was.as_object(), now.as_object()) else {
        return out;
    };
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for k in keys.into_iter().filter(|k| !KEPT.contains(&k.as_str())) {
        let at = [Step::Key(k.clone())];
        if k == "effect" && effect_type(was) != effect_type(now) {
            out.push(at.to_vec());
            continue;
        }
        match WHOLE.contains(&k.as_str()) {
            true if a.get(k) != b.get(k) => out.push(at.to_vec()),
            true => {}
            false => changes(a.get(k), b.get(k), &at, &mut out),
        }
    }
    out
}

fn took(target: &mut Value, now: &Value, path: &[Step]) {
    let Some((step, rest)) = path.split_first() else {
        target.clone_from(now);
        return;
    };
    let source = step.of(now);
    if let Some(n) = source
        && let Some(t) = step.of_mut(target)
    {
        took(t, n, rest);
        return;
    }
    match (step, source) {
        (Step::Key(k), Some(n)) => {
            if let Some(o) = target.as_object_mut() {
                o.insert(k.clone(), n.clone());
            }
        }
        (Step::Key(k), None) => {
            if let Some(o) = target.as_object_mut() {
                o.remove(k);
            }
        }
        (Step::At(_), _) => target.clone_from(now),
    }
}

pub fn ripple(
    p: &mut Project,
    from: &GradeOf,
    n: u32,
    before: &Copied<CopiedNode>,
    to: &[GradeOf],
) -> Result<Vec<String>> {
    let timeline = |o: &GradeOf| matches!(o, GradeOf::Timeline);
    if timeline(from) || to.iter().any(timeline) {
        return Err(Error::invalid(
            "a ripple goes from a clip grade to clip grades",
        ));
    }
    let now = json(grade::copy(p, from, n)?.raw())?;
    let paths = changed(&json(&*before.onto(p, grade::shown_file(p, from)))?, &now);
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let keys_whole = (paths.iter()).any(|p| part(p).is_some_and(|k| WHOLE.contains(&k)));
    let src_effect = effect_type(&now);
    let effect_whole = paths
        .iter()
        .any(|p| matches!(p.as_slice(), [Step::Key(k)] if k == "effect"));
    let mut rippled = Vec::new();
    for one in to.iter().filter(|o| *o != from) {
        let GradeOf::Clip(id, _) = one else {
            continue;
        };
        let g = grade::stored(p, one)?;
        if g.corrector(n).is_none() || g.node(n).is_some_and(|d| d.locked) {
            continue;
        }
        let mut v = json(grade::copy(p, one, n)?.raw())?;
        let skip_effect = !effect_whole && effect_type(&v) != src_effect;
        for path in &paths {
            if skip_effect && part(path) == Some("effect") {
                continue;
            }
            took(&mut v, &now, path);
        }
        if !keys_whole {
            on_keys(&mut v, &now, &paths)?;
        }
        on_window_keys(&mut v, &now, &paths);
        let settings: CopiedNode = serde_json::from_value(v).map_err(|e| {
            Error::invalid(format!("node {n} of {id} does not take the changes: {e}"))
        })?;
        let settings = Copied::new(settings, p.fps());
        grade::paste(p, std::slice::from_ref(one), n, &settings)?;
        rippled.push(id.clone());
    }
    Ok(rippled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect_keys::Keyed;
    use crate::model::{EffectKind, EffectType, EffectValue};
    use crate::test_support::Fixture;

    #[test]
    fn ripple_respects_effect_kind_and_replaces_effect_keys_atomically() {
        let mut f = Fixture::new(&[(4.0, false)]);
        let c1 = f.append("m1", 0, 24);
        let c2 = f.append("m1", 0, 24);
        let c3 = f.append("m1", 0, 24);
        let mut p = f.editor.project().clone();
        let g1 = GradeOf::Clip(c1.clone(), 1);
        let g2 = GradeOf::Clip(c2.clone(), 1);
        let g3 = GradeOf::Clip(c3.clone(), 1);
        grade::effect_add(&mut p, &g1, 1, EffectType::GaussianBlur).unwrap();
        grade::effect_add(&mut p, &g2, 1, EffectType::GaussianBlur).unwrap();
        grade::effect_add(&mut p, &g3, 1, EffectType::Vignette).unwrap();
        let before = grade::copy(&p, &g1, 1).unwrap();
        let mut blur_change = crate::request::EffectChange::default();
        blur_change.values.strength = Some(0.8);
        grade::effect_set(
            &mut p,
            &g1,
            1,
            &blur_change,
            None,
            crate::model::TimelineSpace::Sdr,
        )
        .unwrap();
        ripple(&mut p, &g1, 1, &before, &[g2.clone(), g3.clone()]).unwrap();
        let e2 = grade::stored(&p, &g2)
            .unwrap()
            .node(1)
            .unwrap()
            .effect
            .as_ref()
            .unwrap()
            .clone();
        let e3 = grade::stored(&p, &g3)
            .unwrap()
            .node(1)
            .unwrap()
            .effect
            .as_ref()
            .unwrap()
            .clone();
        assert!(matches!(e2.kind, EffectKind::GaussianBlur(b) if b.strength == Some(0.8)));
        assert!(matches!(e3.kind, EffectKind::Vignette(_)));
        let before_swap = grade::copy(&p, &g1, 1).unwrap();
        let (ti, ci) = p.find_clip(&c2).unwrap();
        p.tracks
            .content_mut(ti, ci)
            .picture
            .as_mut()
            .unwrap()
            .grade
            .as_mut()
            .unwrap()
            .nodes[0]
            .effect
            .as_mut()
            .unwrap()
            .put_point(EffectValue::Strength, 5, [0.4, 0.0]);
        grade::effect_add(&mut p, &g1, 1, EffectType::Glow).unwrap();
        ripple(&mut p, &g1, 1, &before_swap, std::slice::from_ref(&g2)).unwrap();
        let e2_after = grade::stored(&p, &g2)
            .unwrap()
            .node(1)
            .unwrap()
            .effect
            .as_ref()
            .unwrap()
            .clone();
        assert!(matches!(e2_after.kind, EffectKind::Glow(_)));
        assert!(e2_after.keys.is_empty());
    }
}
