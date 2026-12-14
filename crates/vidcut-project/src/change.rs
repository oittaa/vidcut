use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::RangeInclusive;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Change {
    #[serde(rename = "set")]
    Set {
        #[serde(
            rename = "was",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        before: Option<Value>,
        #[serde(
            rename = "is",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        after: Option<Value>,
    },
    #[serde(rename = "fields")]
    Fields(BTreeMap<String, Change>),
    #[serde(rename = "items")]
    Items(Box<Items>),
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Items {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed: Vec<(usize, Value)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    added: Vec<(usize, Value)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<(Vec<String>, Vec<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runs: Vec<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sets: Vec<SetRun>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    changed: BTreeMap<String, Change>,
}

impl Items {
    pub fn map_items(
        &mut self,
        mut on_val: impl FnMut(&mut Value),
        mut on_change: impl FnMut(&mut Change),
    ) {
        for (_, v) in &mut self.removed {
            on_val(v);
        }
        for (_, v) in &mut self.added {
            on_val(v);
        }
        for s in &mut self.sets {
            if let Some(v) = &mut s.before {
                on_val(v);
            }
            if let Some(v) = &mut s.after {
                on_val(v);
            }
        }
        for c in self.changed.values_mut() {
            on_change(c);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Run {
    first: String,
    last: String,
    field: String,
    by: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SetRun {
    first: String,
    last: String,
    field: String,
    #[serde(
        rename = "was",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    before: Option<Value>,
    #[serde(
        rename = "is",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    after: Option<Value>,
}

pub enum ItemEdit<'a> {
    Shift {
        field: &'a str,
        was: i64,
        by: i64,
    },
    Set {
        field: &'a str,
        before: Option<Value>,
        after: Option<Value>,
    },
    Change(Change),
}

impl Change {
    pub fn between(before: &Value, after: &Value) -> Option<Self> {
        if before == after {
            return None;
        }
        Some(match (before, after) {
            (Value::Object(a), Value::Object(b)) => {
                let mut fields = BTreeMap::new();
                for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
                    let change = match (a.get(k), b.get(k)) {
                        (Some(x), Some(y)) => Self::between(x, y),
                        (x, y) => Some(Self::Set {
                            before: x.cloned(),
                            after: y.cloned(),
                        }),
                    };
                    if let Some(c) = change {
                        fields.insert(k.clone(), c);
                    }
                }
                Self::Fields(fields)
            }
            (Value::Array(a), Value::Array(b)) => match (ids(a), ids(b)) {
                (Some(x), Some(y)) => Self::Items(Box::new(Items::between(a, &x, b, &y))),
                _ => Self::replaced(before, after),
            },
            _ => Self::replaced(before, after),
        })
    }

    pub fn of_items<T: Serialize + PartialEq>(
        a: &[T],
        b: &[T],
        id: impl Fn(&T) -> &str,
        mut each: impl FnMut(&T, &T) -> Option<Self>,
    ) -> Option<Self> {
        if a == b {
            return None;
        }
        let json = |x: &T| serde_json::to_value(x).expect("a project is JSON");
        let ids = |list: &[T]| -> Vec<String> { list.iter().map(|x| id(x).to_string()).collect() };
        let (ia, ib) = (ids(a), ids(b));
        Self::of_lists(
            &ia.iter().map(String::as_str).collect::<Vec<_>>(),
            &ib.iter().map(String::as_str).collect::<Vec<_>>(),
            |i| json(&a[i]),
            |i| json(&b[i]),
            |i, j| each(&a[i], &b[j]),
        )
    }

    pub fn of_lists(
        ia: &[&str],
        ib: &[&str],
        json_a: impl Fn(usize) -> Value,
        json_b: impl Fn(usize) -> Value,
        mut each: impl FnMut(usize, usize) -> Option<Self>,
    ) -> Option<Self> {
        let at_a: HashMap<&str, usize> = ia.iter().copied().zip(0..).collect();
        let at_b: HashMap<&str, usize> = ib.iter().copied().zip(0..).collect();
        if at_a.len() != ia.len() || at_b.len() != ib.len() {
            let before = Value::Array((0..ia.len()).map(json_a).collect());
            let after = Value::Array((0..ib.len()).map(json_b).collect());
            return Some(Self::replaced(&before, &after));
        }
        let only = |ids: &[&str], other: &HashMap<&str, usize>, json: &dyn Fn(usize) -> Value| {
            (ids.iter().enumerate())
                .filter(|(_, id)| !other.contains_key(*id))
                .map(|(i, _)| (i, json(i)))
                .collect()
        };
        let (removed, added) = (only(ia, &at_b, &json_a), only(ib, &at_a, &json_b));
        let items = Items::build(ia, ib, removed, added, |id| each(at_a[id], at_b[id]));
        (items != Items::default()).then(|| Self::Items(Box::new(items)))
    }

    pub fn of_edits(
        removed: Vec<(usize, Value)>,
        added: Vec<(usize, Value)>,
        order: Option<(Vec<String>, Vec<String>)>,
        changed: Vec<(usize, &str, Self)>,
    ) -> Option<Self> {
        let edits = changed
            .into_iter()
            .map(|(at, id, c)| (at, id, ItemEdit::Change(c)))
            .collect();
        Self::of_field_edits(removed, added, order, edits)
    }

    pub fn of_field_edits<'a>(
        removed: Vec<(usize, Value)>,
        added: Vec<(usize, Value)>,
        order: Option<(Vec<String>, Vec<String>)>,
        changed: Vec<(usize, &'a str, ItemEdit<'a>)>,
    ) -> Option<Self> {
        let mut items = Items {
            removed,
            added,
            order,
            ..Items::default()
        };
        items.fold_edits(changed);
        (items != Items::default()).then(|| Self::Items(Box::new(items)))
    }

    pub fn apply_to_items<T: Serialize + DeserializeOwned>(
        &self,
        list: &mut Vec<T>,
        forward: bool,
        id: impl Fn(&T) -> &str,
        each: impl FnMut(&mut T, &Change, bool) -> Result<(), String>,
        shift: impl FnMut(&mut T, &str, i64) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut list = Plain {
            list,
            id,
            each,
            shift,
        };
        self.apply_to_list(&mut list, forward)
    }

    pub fn apply_to_list(&self, list: &mut impl ItemList, forward: bool) -> Result<(), String> {
        let items = match self {
            Self::Items(items) => items,
            Self::Set { before, after } => {
                let all = if forward { after } else { before };
                return list.set(all.clone().unwrap_or_else(|| Value::Array(Vec::new())));
            }
            Self::Fields(_) => return Err("not a list".into()),
        };
        let (gone, come) = if forward {
            (&items.removed, &items.added)
        } else {
            (&items.added, &items.removed)
        };
        let order = items
            .order
            .as_ref()
            .map(|(a, b)| if forward { b } else { a });
        let mut at: Option<HashMap<String, usize>> = None;
        let ids_snapshot = if order.is_some() {
            let ids = list.ids();
            let map: HashMap<String, usize> = ids.iter().cloned().zip(0..).collect();
            at = Some(map);
            Some(ids)
        } else {
            None
        };
        let place = |pos_in: Option<usize>, k: &str| -> Result<usize, String> {
            match &at {
                Some(map) => map.get(k).copied(),
                None => pos_in,
            }
            .ok_or_else(|| format!("no {k}"))
        };
        for (k, change) in &items.changed {
            let pos = place(at.is_none().then(|| list.position(k)).flatten(), k)?;
            list.change(pos, change, forward)?;
        }
        let moving: HashSet<&str> = gone.iter().chain(come).map(|(_, v)| id(v)).collect();
        for run in &items.runs {
            let first = place(
                at.is_none().then(|| list.position(&run.first)).flatten(),
                &run.first,
            )?;
            let last = place(
                at.is_none().then(|| list.position(&run.last)).flatten(),
                &run.last,
            )?;
            let (span, by) = run.span(first, last, forward)?;
            if moving.is_empty() {
                list.shift_range(span, &run.field, by)?;
            } else {
                for i in span {
                    if moving.contains(list.id_at(i)) {
                        continue;
                    }
                    list.shift(i, &run.field, by)?;
                }
            }
        }
        for set in &items.sets {
            let first = place(
                at.is_none().then(|| list.position(&set.first)).flatten(),
                &set.first,
            )?;
            let last = place(
                at.is_none().then(|| list.position(&set.last)).flatten(),
                &set.last,
            )?;
            if first > last {
                return Err(format!("{} comes after {}", set.first, set.last));
            }
            if moving.is_empty() {
                list.set_field_range(
                    first..=last,
                    &set.field,
                    set.before.as_ref(),
                    set.after.as_ref(),
                    forward,
                )?;
            } else {
                for i in first..=last {
                    if moving.contains(list.id_at(i)) {
                        continue;
                    }
                    list.set_field(
                        i,
                        &set.field,
                        set.before.as_ref(),
                        set.after.as_ref(),
                        forward,
                    )?;
                }
            }
        }
        let mut ids = ids_snapshot;
        if !gone.is_empty() {
            let going: HashSet<&str> = gone.iter().map(|(_, v)| id(v)).collect();
            list.keep(|id| !going.contains(id));
            if let Some(ids) = &mut ids {
                ids.retain(|id| !going.contains(id.as_str()));
            }
        }
        if let Some(order) = order {
            let ids = ids.expect("ids built when order is set");
            list.arrange(&arrangement(&ids, order));
        }
        for (len, (i, v)) in (list.len()..).zip(come) {
            if *i > len {
                return Err(format!("no place {i} for {}", id(v)));
            }
        }
        list.insert(come.clone())
    }

    pub fn touched(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        self.touch(&mut Vec::new(), &mut out);
        out
    }

    fn touch(&self, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        let below = |at: &[String], key: &str| {
            let mut path = at.to_vec();
            path.push(key.to_string());
            path
        };
        match self {
            Self::Set { .. } => out.push(at.clone()),
            Self::Fields(fields) => {
                for (k, c) in fields {
                    at.push(k.clone());
                    c.touch(at, out);
                    at.pop();
                }
            }
            Self::Items(items) => {
                for (_, v) in items.removed.iter().chain(&items.added) {
                    out.push(below(at, id(v)));
                }
                if items.order.is_some() {
                    out.push(below(at, "#order"));
                }
                if !items.runs.is_empty() || !items.sets.is_empty() {
                    out.push(at.clone());
                }
                for (k, c) in &items.changed {
                    at.push(k.clone());
                    c.touch(at, out);
                    at.pop();
                }
            }
        }
    }

    fn replaced(before: &Value, after: &Value) -> Self {
        Self::Set {
            before: Some(before.clone()),
            after: Some(after.clone()),
        }
    }

    pub fn apply(&self, value: &mut Value, forward: bool) -> Result<(), String> {
        match self {
            Self::Set { before, after } => {
                let to = if forward { after } else { before };
                *value = to.clone().ok_or("a value that isn't there")?;
            }
            Self::Fields(fields) => {
                let object = value.as_object_mut().ok_or("not an object")?;
                for (k, change) in fields {
                    match change {
                        Self::Set { before, after } => {
                            match if forward { after } else { before } {
                                Some(v) => object.insert(k.clone(), v.clone()),
                                None => object.remove(k),
                            };
                        }
                        c => c.apply(object.get_mut(k).ok_or(format!("no {k}"))?, forward)?,
                    }
                }
            }
            Self::Items(items) => {
                items.apply(value.as_array_mut().ok_or("not a list")?, forward)?;
            }
        }
        Ok(())
    }
}

pub fn overlap<'a>(a: &'a [Vec<String>], b: &'a [Vec<String>]) -> Option<&'a [String]> {
    for x in a {
        for y in b {
            let n = x.len().min(y.len());
            if x[..n] == y[..n] {
                return Some(if x.len() >= y.len() { x } else { y });
            }
        }
    }
    None
}

pub trait ItemList {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn id_at(&self, at: usize) -> &str;
    fn position(&self, id: &str) -> Option<usize>;
    fn ids(&self) -> Vec<String>;
    fn set(&mut self, all: Value) -> Result<(), String>;
    fn change(&mut self, at: usize, change: &Change, forward: bool) -> Result<(), String>;
    fn shift(&mut self, at: usize, field: &str, by: i64) -> Result<(), String>;
    fn set_field(
        &mut self,
        at: usize,
        field: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        forward: bool,
    ) -> Result<(), String> {
        let change = Change::Fields(
            [(
                field.to_string(),
                Change::Set {
                    before: before.cloned(),
                    after: after.cloned(),
                },
            )]
            .into(),
        );
        self.change(at, &change, forward)
    }
    fn shift_range(
        &mut self,
        range: RangeInclusive<usize>,
        field: &str,
        by: i64,
    ) -> Result<(), String> {
        for i in range {
            self.shift(i, field, by)?;
        }
        Ok(())
    }
    fn set_field_range(
        &mut self,
        range: RangeInclusive<usize>,
        field: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        forward: bool,
    ) -> Result<(), String> {
        for i in range {
            self.set_field(i, field, before, after, forward)?;
        }
        Ok(())
    }
    fn keep(&mut self, keep: impl Fn(&str) -> bool);
    fn arrange(&mut self, from: &[usize]);
    fn insert(&mut self, items: Vec<(usize, Value)>) -> Result<(), String>;
}

struct Plain<'a, T, I, E, S> {
    list: &'a mut Vec<T>,
    id: I,
    each: E,
    shift: S,
}

impl<T, I, E, S> ItemList for Plain<'_, T, I, E, S>
where
    T: Serialize + DeserializeOwned,
    I: Fn(&T) -> &str,
    E: FnMut(&mut T, &Change, bool) -> Result<(), String>,
    S: FnMut(&mut T, &str, i64) -> Result<(), String>,
{
    fn len(&self) -> usize {
        self.list.len()
    }

    fn id_at(&self, at: usize) -> &str {
        (self.id)(&self.list[at])
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|x| (self.id)(x) == id)
    }

    fn ids(&self) -> Vec<String> {
        self.list.iter().map(|x| (self.id)(x).to_string()).collect()
    }

    fn set(&mut self, all: Value) -> Result<(), String> {
        *self.list = from_json(all)?;
        Ok(())
    }

    fn change(&mut self, at: usize, change: &Change, forward: bool) -> Result<(), String> {
        (self.each)(&mut self.list[at], change, forward)
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> Result<(), String> {
        (self.shift)(&mut self.list[at], field, by)
    }

    fn keep(&mut self, keep: impl Fn(&str) -> bool) {
        self.list.retain(|x| keep((self.id)(x)));
    }

    fn arrange(&mut self, from: &[usize]) {
        arrange(self.list, from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> Result<(), String> {
        let items = (items.into_iter())
            .map(|(at, item)| Ok((at, from_json(item)?)))
            .collect::<Result<_, String>>()?;
        *self.list = placed(std::mem::take(self.list), items);
        Ok(())
    }
}

pub(crate) fn placed<T>(list: Vec<T>, items: Vec<(usize, T)>) -> Vec<T> {
    let mut out = Vec::with_capacity(list.len() + items.len());
    let mut items = items.into_iter().peekable();
    for x in list {
        while let Some((_, item)) = items.next_if(|(at, _)| *at <= out.len()) {
            out.push(item);
        }
        out.push(x);
    }
    out.extend(items.map(|(_, item)| item));
    out
}

fn arrangement(ids: &[String], order: &[String]) -> Vec<usize> {
    let at: HashMap<&str, usize> = ids.iter().map(String::as_str).zip(0..).collect();
    let wanted: Vec<usize> = (order.iter())
        .filter_map(|k| at.get(k.as_str()).copied())
        .collect();
    let mut slots = wanted.clone();
    slots.sort_unstable();
    let mut from: Vec<usize> = (0..ids.len()).collect();
    for (slot, i) in slots.into_iter().zip(wanted) {
        from[slot] = i;
    }
    from
}

fn arrange<T>(list: &mut Vec<T>, from: &[usize]) {
    let mut items: Vec<Option<T>> = list.drain(..).map(Some).collect();
    list.extend(from.iter().filter_map(|&i| items[i].take()));
}

fn ids(list: &[Value]) -> Option<Vec<&str>> {
    let ids: Vec<&str> = list
        .iter()
        .map(|v| v.get("id").and_then(Value::as_str))
        .collect::<Option<_>>()?;
    let unique: HashSet<&str> = ids.iter().copied().collect();
    (unique.len() == ids.len()).then_some(ids)
}

fn id(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or_default()
}

impl Items {
    fn between(a: &[Value], ia: &[&str], b: &[Value], ib: &[&str]) -> Self {
        let (in_a, in_b): (HashSet<&str>, HashSet<&str>) =
            (ia.iter().copied().collect(), ib.iter().copied().collect());
        let only = |list: &[Value], ids: &[&str], other: &HashSet<&str>| {
            list.iter()
                .zip(ids)
                .enumerate()
                .filter(|(_, (_, id))| !other.contains(*id))
                .map(|(i, (v, _))| (i, v.clone()))
                .collect()
        };
        let (removed, added) = (only(a, ia, &in_b), only(b, ib, &in_a));
        let before: HashMap<&str, &Value> = ia.iter().copied().zip(a).collect();
        let after: HashMap<&str, &Value> = ib.iter().copied().zip(b).collect();
        Self::build(ia, ib, removed, added, |id| {
            Change::between(before[id], after[id])
        })
    }

    fn build(
        ia: &[&str],
        ib: &[&str],
        removed: Vec<(usize, Value)>,
        added: Vec<(usize, Value)>,
        mut change: impl FnMut(&str) -> Option<Change>,
    ) -> Self {
        let (in_a, in_b): (HashSet<&str>, HashSet<&str>) =
            (ia.iter().copied().collect(), ib.iter().copied().collect());
        let kept_a: Vec<&str> = ia.iter().copied().filter(|i| in_b.contains(i)).collect();
        let kept_b: Vec<&str> = ib.iter().copied().filter(|i| in_a.contains(i)).collect();
        let mut items = Self {
            removed,
            added,
            order: (kept_a != kept_b).then(|| {
                let owned = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect();
                (owned(&kept_a), owned(&kept_b))
            }),
            ..Self::default()
        };
        let changed = kept_b.into_iter().enumerate();
        items.fold(changed.filter_map(|(at, id)| Some((at, id, change(id)?))));
        items
    }

    fn fold<'a>(&mut self, changed: impl IntoIterator<Item = (usize, &'a str, Change)>) {
        self.fold_edits(
            changed
                .into_iter()
                .map(|(at, id, c)| (at, id, ItemEdit::Change(c))),
        );
    }

    fn fold_edits<'a>(
        &mut self,
        changed: impl IntoIterator<Item = (usize, &'a str, ItemEdit<'a>)>,
    ) {
        let in_order = self.order.is_none();
        let mut active: Option<ActiveKind> = None;
        for (at, id, edit) in changed {
            match edit {
                ItemEdit::Shift { field, was, by } if in_order => {
                    if let Some(ActiveKind::Shift {
                        run,
                        count,
                        last_at,
                        ..
                    }) = &mut active
                        && *last_at + 1 == at
                        && run.field == field
                        && run.by == by
                    {
                        run.last = id.to_string();
                        *count += 1;
                        *last_at = at;
                        continue;
                    }
                    self.close_active(active.take());
                    let run = Run {
                        first: id.to_string(),
                        last: id.to_string(),
                        field: field.to_string(),
                        by,
                    };
                    active = Some(ActiveKind::Shift {
                        run,
                        change: SingleShift::Was(was),
                        count: 1,
                        last_at: at,
                    });
                }
                ItemEdit::Set {
                    field,
                    before,
                    after,
                } if in_order => {
                    if let Some(ActiveKind::Set {
                        run,
                        count,
                        last_at,
                    }) = &mut active
                        && *last_at + 1 == at
                        && run.field == field
                        && run.before == before
                        && run.after == after
                    {
                        run.last = id.to_string();
                        *count += 1;
                        *last_at = at;
                        continue;
                    }
                    self.close_active(active.take());
                    let run = SetRun {
                        first: id.to_string(),
                        last: id.to_string(),
                        field: field.to_string(),
                        before,
                        after,
                    };
                    active = Some(ActiveKind::Set {
                        run,
                        count: 1,
                        last_at: at,
                    });
                }
                ItemEdit::Shift { field, was, by } => {
                    let c = Change::Fields(
                        [(
                            field.to_string(),
                            Change::Set {
                                before: Some(was.into()),
                                after: Some((was + by).into()),
                            },
                        )]
                        .into(),
                    );
                    self.close_active(active.take());
                    self.changed.insert(id.to_string(), c);
                }
                ItemEdit::Set {
                    field,
                    before,
                    after,
                } => {
                    let c =
                        Change::Fields([(field.to_string(), Change::Set { before, after })].into());
                    self.close_active(active.take());
                    self.changed.insert(id.to_string(), c);
                }
                ItemEdit::Change(change) => {
                    let shift = moved(&change).filter(|_| in_order);
                    if let Some((field, by)) = &shift {
                        if let Some(ActiveKind::Shift {
                            run,
                            count,
                            last_at,
                            ..
                        }) = &mut active
                            && *last_at + 1 == at
                            && run.field == *field
                            && run.by == *by
                        {
                            run.last = id.to_string();
                            *count += 1;
                            *last_at = at;
                            continue;
                        }
                        self.close_active(active.take());
                        let run = Run {
                            first: id.to_string(),
                            last: id.to_string(),
                            field: field.clone(),
                            by: *by,
                        };
                        active = Some(ActiveKind::Shift {
                            run,
                            change: SingleShift::Built(change),
                            count: 1,
                            last_at: at,
                        });
                        continue;
                    }
                    let set = set_run(&change).filter(|_| in_order);
                    if let Some((field, before, after)) = set {
                        if let Some(ActiveKind::Set {
                            run,
                            count,
                            last_at,
                        }) = &mut active
                            && *last_at + 1 == at
                            && run.field == field
                            && run.before == before
                            && run.after == after
                        {
                            run.last = id.to_string();
                            *count += 1;
                            *last_at = at;
                            continue;
                        }
                        self.close_active(active.take());
                        let run = SetRun {
                            first: id.to_string(),
                            last: id.to_string(),
                            field,
                            before,
                            after,
                        };
                        active = Some(ActiveKind::Set {
                            run,
                            count: 1,
                            last_at: at,
                        });
                        continue;
                    }
                    self.close_active(active.take());
                    self.changed.insert(id.to_string(), change);
                }
            }
        }
        self.close_active(active);
    }

    fn close_active(&mut self, active: Option<ActiveKind>) {
        match active {
            Some(ActiveKind::Shift { run, count, .. }) if count > 1 => self.runs.push(run),
            Some(ActiveKind::Shift { run, change, .. }) => {
                let c = match change {
                    SingleShift::Was(was) => Change::Fields(
                        [(
                            run.field,
                            Change::Set {
                                before: Some(was.into()),
                                after: Some((was + run.by).into()),
                            },
                        )]
                        .into(),
                    ),
                    SingleShift::Built(c) => c,
                };
                self.changed.insert(run.first, c);
            }
            Some(ActiveKind::Set { run, count, .. }) if count > 1 => self.sets.push(run),
            Some(ActiveKind::Set { run, .. }) => {
                let c = Change::Fields(
                    [(
                        run.field,
                        Change::Set {
                            before: run.before,
                            after: run.after,
                        },
                    )]
                    .into(),
                );
                self.changed.insert(run.first, c);
            }
            None => {}
        }
    }

    fn apply(&self, list: &mut Vec<Value>, forward: bool) -> Result<(), String> {
        let (gone, come) = if forward {
            (&self.removed, &self.added)
        } else {
            (&self.added, &self.removed)
        };
        let order = self
            .order
            .as_ref()
            .map(|(a, b)| if forward { b } else { a });
        let at: HashMap<String, usize> = list
            .iter()
            .enumerate()
            .map(|(i, v)| (id(v).to_string(), i))
            .collect();
        for (id, change) in &self.changed {
            let i = at.get(id).ok_or(format!("no {id}"))?;
            change.apply(&mut list[*i], forward)?;
        }
        let moving: HashSet<&str> = gone.iter().chain(come).map(|(_, v)| id(v)).collect();
        for run in &self.runs {
            run.apply(list, &moving, forward)?;
        }
        for set in &self.sets {
            set.apply(list, &moving, forward)?;
        }
        let going: HashSet<&str> = gone.iter().map(|(_, v)| id(v)).collect();
        list.retain(|v| !going.contains(id(v)));
        if let Some(order) = order {
            let ids: Vec<String> = list.iter().map(|v| id(v).to_string()).collect();
            arrange(list, &arrangement(&ids, order));
        }
        for (i, v) in come {
            if *i > list.len() {
                return Err(format!("no place {i} for {}", id(v)));
            }
            list.insert(*i, v.clone());
        }
        Ok(())
    }
}

pub fn apply_json<T: Serialize + DeserializeOwned>(
    x: &mut T,
    change: &Change,
    forward: bool,
) -> Result<(), String> {
    let mut v = serde_json::to_value(&*x).map_err(|e| e.to_string())?;
    change.apply(&mut v, forward)?;
    *x = from_json(v)?;
    Ok(())
}

pub fn shift_json<T: Serialize + DeserializeOwned>(
    x: &mut T,
    field: &str,
    by: i64,
) -> Result<(), String> {
    let mut v = serde_json::to_value(&*x).map_err(|e| e.to_string())?;
    let n = v
        .get(field)
        .and_then(Value::as_i64)
        .ok_or(format!("no whole number {field} in {}", id(&v)))?;
    let shifted = n
        .checked_add(by)
        .ok_or(format!("{field} of {} goes out of range", id(&v)))?;
    v[field] = shifted.into();
    *x = from_json(v)?;
    Ok(())
}

fn from_json<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

fn moved(change: &Change) -> Option<(String, i64)> {
    let Change::Fields(fields) = change else {
        return None;
    };
    let (k, c) = fields.iter().next().filter(|_| fields.len() == 1)?;
    let Change::Set {
        before: Some(a),
        after: Some(b),
    } = c
    else {
        return None;
    };
    Some((k.clone(), b.as_i64()?.checked_sub(a.as_i64()?)?))
}

fn set_run(change: &Change) -> Option<(String, Option<Value>, Option<Value>)> {
    let Change::Fields(fields) = change else {
        return None;
    };
    let (k, c) = fields.iter().next().filter(|_| fields.len() == 1)?;
    let Change::Set { before, after } = c else {
        return None;
    };
    Some((k.clone(), before.clone(), after.clone()))
}

enum SingleShift {
    Was(i64),
    Built(Change),
}

enum ActiveKind {
    Shift {
        run: Run,
        change: SingleShift,
        count: usize,
        last_at: usize,
    },
    Set {
        run: SetRun,
        count: usize,
        last_at: usize,
    },
}

impl SetRun {
    fn apply(
        &self,
        list: &mut [Value],
        moving: &HashSet<&str>,
        forward: bool,
    ) -> Result<(), String> {
        let at = |id: &str| list.iter().position(|v| self::id(v) == id);
        let first = at(&self.first).ok_or(format!("no {}", self.first))?;
        let last = at(&self.last).ok_or(format!("no {}", self.last))?;
        if first > last {
            return Err(format!("{} comes after {}", self.first, self.last));
        }
        let to = if forward { &self.after } else { &self.before };
        for v in &mut list[first..=last] {
            if moving.contains(id(v)) {
                continue;
            }
            let obj = v.as_object_mut().ok_or("not an object")?;
            match to {
                Some(val) => obj.insert(self.field.clone(), val.clone()),
                None => obj.remove(&self.field),
            };
        }
        Ok(())
    }
}

impl Run {
    fn span(
        &self,
        first: usize,
        last: usize,
        forward: bool,
    ) -> Result<(RangeInclusive<usize>, i64), String> {
        if first > last {
            return Err(format!("{} comes after {}", self.first, self.last));
        }
        let by = match forward {
            true => Some(self.by),
            false => self.by.checked_neg(),
        };
        let by = by.ok_or(format!("a shift by {} can't be undone", self.by))?;
        Ok((first..=last, by))
    }

    fn apply(
        &self,
        list: &mut [Value],
        moving: &HashSet<&str>,
        forward: bool,
    ) -> Result<(), String> {
        let at = |id: &str| list.iter().position(|v| self::id(v) == id);
        let first = at(&self.first).ok_or(format!("no {}", self.first))?;
        let last = at(&self.last).ok_or(format!("no {}", self.last))?;
        let (span, by) = self.span(first, last, forward)?;
        for v in &mut list[span] {
            if moving.contains(id(v)) {
                continue;
            }
            let n = v.get(&self.field).and_then(Value::as_i64).ok_or(format!(
                "no whole number {} in {}",
                self.field,
                id(v)
            ))?;
            let shifted = n.checked_add(by).ok_or(format!(
                "{} of {} goes out of range",
                self.field,
                id(v)
            ))?;
            v[&self.field] = shifted.into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn change(before: Value, after: Value) -> Value {
        serde_json::to_value(Change::between(&before, &after).unwrap()).unwrap()
    }

    #[test]
    fn a_changed_field_is_all_that_is_kept() {
        assert_eq!(
            change(json!({"a": 1, "b": 2}), json!({"a": 1, "b": 3})),
            json!({"fields": {"b": {"set": {"was": 2, "is": 3}}}})
        );
    }

    #[test]
    fn an_inserted_item_is_one_entry() {
        let a = json!([{"id": "c1"}, {"id": "c2"}]);
        let b = json!([{"id": "c1"}, {"id": "c3"}, {"id": "c2"}]);
        assert_eq!(
            change(a, b),
            json!({"items": {"added": [[1, {"id": "c3"}]]}})
        );
    }

    #[test]
    fn things_as_they_are_change_as_their_json_does() {
        #[derive(Serialize, PartialEq)]
        struct Thing {
            id: &'static str,
            start: i64,
        }
        let thing = |id, start| Thing { id, start };
        let a = [thing("c1", 0), thing("c2", 50), thing("c3", 90)];
        let b = [thing("c1", 0), thing("c3", 80), thing("c4", 0)];
        let each = |x: &Thing, y: &Thing| {
            Change::between(
                &serde_json::to_value(x).unwrap(),
                &serde_json::to_value(y).unwrap(),
            )
        };
        let found = Change::of_items(&a, &b, |t| t.id, each).unwrap();
        assert_eq!(
            serde_json::to_value(found).unwrap(),
            json!({"items": {
                "removed": [[1, {"id": "c2", "start": 50}]],
                "added": [[2, {"id": "c4", "start": 0}]],
                "changed": {"c3": {"fields": {"start": {"set": {"was": 90, "is": 80}}}}}
            }})
        );
    }

    #[test]
    fn a_change_is_made_in_things_as_they_are() {
        #[derive(Debug, Serialize, Deserialize, PartialEq)]
        struct Thing {
            id: String,
            start: i64,
        }
        let thing = |id: &str, start| Thing {
            id: id.into(),
            start,
        };
        let a =
            json!([{"id": "c1", "start": 0}, {"id": "c2", "start": 50}, {"id": "c3", "start": 90}]);
        let b = json!([{"id": "c2", "start": 40}, {"id": "c3", "start": 80}]);
        let ripple = Change::between(&a, &b).unwrap();
        let mut list = vec![thing("c1", 0), thing("c2", 50), thing("c3", 90)];
        ripple
            .apply_to_items(&mut list, true, |t| t.id.as_str(), apply_json, shift_json)
            .unwrap();
        assert_eq!(list, [thing("c2", 40), thing("c3", 80)]);
    }

    #[test]
    fn things_moved_by_the_same_frames_are_one_run() {
        let a =
            json!([{"id": "c1", "start": 0}, {"id": "c2", "start": 50}, {"id": "c3", "start": 90}]);
        let b = json!([{"id": "c2", "start": 40}, {"id": "c3", "start": 80}]);
        assert_eq!(
            change(a, b),
            json!({"items": {
                "removed": [[0, {"id": "c1", "start": 0}]],
                "runs": [{"first": "c2", "last": "c3", "field": "start", "by": -10}]
            }})
        );
    }

    #[test]
    fn a_missing_field_is_told_from_null() {
        assert_eq!(
            change(json!({"a": null}), json!({})),
            json!({"fields": {"a": {"set": {"was": null}}}})
        );
    }

    #[test]
    fn a_change_touches_the_fields_it_sets() {
        let c = Change::between(
            &json!({"t": [{"id": "c1", "d": 5}, {"id": "c2", "d": 9}]}),
            &json!({"t": [{"id": "c1", "d": 4}, {"id": "c2", "d": 9}]}),
        )
        .unwrap();
        assert_eq!(c.touched(), [vec!["t", "c1", "d"]]);
    }

    #[test]
    fn a_field_and_its_item_overlap() {
        let a = [vec!["t".to_string(), "c1".into(), "d".into()]];
        let b = [vec!["t".to_string(), "c1".into()]];
        assert_eq!(overlap(&a, &b), Some(&a[0][..]));
    }

    #[test]
    fn a_change_goes_there_and_back() {
        let a = json!({"t": [{"id": "c1", "s": 0}, {"id": "c2", "s": 5, "n": "x"}, {"id": "c3", "s": 9}]});
        let b = json!({"t": [{"id": "c3", "s": 4}, {"id": "c4", "s": 7}, {"id": "c2", "s": 0}], "u": 1});
        let c = Change::between(&a, &b).unwrap();
        let mut v = a.clone();
        c.apply(&mut v, true).unwrap();
        assert_eq!(v, b);
        c.apply(&mut v, false).unwrap();
        assert_eq!(v, a);
    }

    #[test]
    fn constant_field_changes_fold_into_a_set_run() {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
        struct Flagged {
            id: String,
            enabled: bool,
        }
        let item = |id: &str, enabled| Flagged {
            id: id.into(),
            enabled,
        };
        let a = json!([
            {"id": "c1", "enabled": true},
            {"id": "c2", "enabled": true},
            {"id": "c3", "enabled": true}
        ]);
        let b = json!([
            {"id": "c1", "enabled": false},
            {"id": "c2", "enabled": false},
            {"id": "c3", "enabled": false}
        ]);
        let delta = Change::between(&a, &b).unwrap();
        assert_eq!(
            serde_json::to_value(&delta).unwrap(),
            json!({"items": {
                "sets": [{"first": "c1", "last": "c3", "field": "enabled", "was": true, "is": false}]
            }})
        );
        assert_eq!(delta.touched(), [Vec::<String>::new()]);

        let mut v = a.clone();
        delta.apply(&mut v, true).unwrap();
        assert_eq!(v, b);
        delta.apply(&mut v, false).unwrap();
        assert_eq!(v, a);

        let mut list = vec![item("c1", true), item("c2", true), item("c3", true)];
        delta
            .apply_to_items(&mut list, true, |x| x.id.as_str(), apply_json, shift_json)
            .unwrap();
        assert_eq!(
            list,
            [item("c1", false), item("c2", false), item("c3", false)]
        );
        delta
            .apply_to_items(&mut list, false, |x| x.id.as_str(), apply_json, shift_json)
            .unwrap();
        assert_eq!(list, [item("c1", true), item("c2", true), item("c3", true)]);
    }

    struct FakeList {
        starts: Vec<i64>,
        enabled: Vec<bool>,
        range_shifts: usize,
        range_sets: usize,
    }

    impl ItemList for FakeList {
        fn len(&self) -> usize {
            self.starts.len()
        }
        fn id_at(&self, at: usize) -> &str {
            ["c1", "c2", "c3", "c4"][at]
        }
        fn position(&self, id: &str) -> Option<usize> {
            ["c1", "c2", "c3", "c4"].iter().position(|&x| x == id)
        }
        fn ids(&self) -> Vec<String> {
            vec!["c1".into(), "c2".into(), "c3".into(), "c4".into()]
        }
        fn set(&mut self, _: Value) -> Result<(), String> {
            unreachable!()
        }
        fn change(&mut self, _: usize, _: &Change, _: bool) -> Result<(), String> {
            unreachable!()
        }
        fn shift(&mut self, _: usize, _: &str, _: i64) -> Result<(), String> {
            unreachable!()
        }
        fn shift_range(
            &mut self,
            range: RangeInclusive<usize>,
            _: &str,
            by: i64,
        ) -> Result<(), String> {
            self.range_shifts += 1;
            for i in range {
                self.starts[i] += by;
            }
            Ok(())
        }
        fn set_field_range(
            &mut self,
            range: RangeInclusive<usize>,
            _: &str,
            before: Option<&Value>,
            after: Option<&Value>,
            forward: bool,
        ) -> Result<(), String> {
            self.range_sets += 1;
            let v = if forward { after } else { before }
                .and_then(Value::as_bool)
                .unwrap();
            for i in range {
                self.enabled[i] = v;
            }
            Ok(())
        }
        fn keep(&mut self, _: impl Fn(&str) -> bool) {}
        fn arrange(&mut self, _: &[usize]) {}
        fn insert(&mut self, _: Vec<(usize, Value)>) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn of_field_edits_folds_ranges_and_applies_via_range_methods() {
        let delta = Change::of_field_edits(
            Vec::new(),
            Vec::new(),
            None,
            vec![
                (
                    0,
                    "c1",
                    ItemEdit::Shift {
                        field: "start",
                        was: 10,
                        by: 5,
                    },
                ),
                (
                    1,
                    "c2",
                    ItemEdit::Shift {
                        field: "start",
                        was: 30,
                        by: 5,
                    },
                ),
                (
                    2,
                    "c3",
                    ItemEdit::Set {
                        field: "enabled",
                        before: Some(true.into()),
                        after: Some(false.into()),
                    },
                ),
                (
                    3,
                    "c4",
                    ItemEdit::Set {
                        field: "enabled",
                        before: Some(true.into()),
                        after: Some(false.into()),
                    },
                ),
            ],
        )
        .unwrap();

        let mut list = FakeList {
            starts: vec![10, 30, 50, 70],
            enabled: vec![true; 4],
            range_shifts: 0,
            range_sets: 0,
        };
        delta.apply_to_list(&mut list, true).unwrap();
        assert_eq!(
            (
                list.starts.clone(),
                list.enabled.clone(),
                list.range_shifts,
                list.range_sets
            ),
            (vec![15, 35, 50, 70], vec![true, true, false, false], 1, 1)
        );
        delta.apply_to_list(&mut list, false).unwrap();
        assert_eq!(
            (
                list.starts,
                list.enabled,
                list.range_shifts,
                list.range_sets
            ),
            (vec![10, 30, 50, 70], vec![true; 4], 2, 2)
        );
    }
}
