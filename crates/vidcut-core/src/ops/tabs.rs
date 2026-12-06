use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::model::{Project, TabStack};

pub const STACKS_MOST: usize = 4;

fn one(id: &str) -> TabStack {
    TabStack {
        tabs: vec![Some(id.to_string())],
        shown: Some(0),
    }
}

pub fn stacks(p: &Project) -> Vec<TabStack> {
    match (p.stacks.is_empty(), p.open_id()) {
        (true, Some(open)) => vec![one(open)],
        _ => p.stacks.clone(),
    }
}

pub fn selected(p: &Project) -> Option<usize> {
    let open = p.open_id()?;
    stacks(p)
        .iter()
        .position(|s| s.shown.and_then(|i| s.tabs[i].as_deref()) == Some(open))
}

fn place(stacks: &[TabStack], id: &str) -> Option<(usize, usize)> {
    stacks.iter().enumerate().find_map(|(s, st)| {
        (st.tabs.iter())
            .position(|t| t.as_deref() == Some(id))
            .map(|i| (s, i))
    })
}

fn near(s: &TabStack, at: usize) -> Option<usize> {
    (at..s.tabs.len())
        .find(|&i| s.tabs[i].is_some())
        .or_else(|| {
            (0..at.min(s.tabs.len()))
                .rev()
                .find(|&i| s.tabs[i].is_some())
        })
}

fn made(p: &mut Project) {
    if p.stacks.is_empty() {
        p.stacks = stacks(p);
    }
}

fn stack_at(p: &Project, stack: usize) -> Result<usize> {
    match stack < p.stacks.len() {
        true => Ok(stack),
        false => Err(Error::invalid(format!(
            "no stack {stack}: there are {}",
            p.stacks.len()
        ))),
    }
}

fn tab_at(p: &Project, stack: usize, tab: usize) -> Result<(usize, usize)> {
    let s = stack_at(p, stack)?;
    match tab < p.stacks[s].tabs.len() {
        true => Ok((s, tab)),
        false => Err(Error::invalid(format!(
            "no tab {tab} in stack {s}: it has {}",
            p.stacks[s].tabs.len()
        ))),
    }
}

pub fn follow(p: &mut Project, before: Option<&str>, tab: bool) {
    if p.stacks.is_empty() && !tab {
        return;
    }
    let ids: HashSet<String> = p.timelines.iter().map(|t| t.id.clone()).collect();
    if p.stacks.is_empty()
        && let Some(b) = before.filter(|b| ids.contains(*b))
    {
        p.stacks = vec![one(b)];
    }
    let from = before.and_then(|b| place(&p.stacks, b)).map(|(s, _)| s);
    for s in &mut p.stacks {
        let shown = s.shown.and_then(|i| s.tabs[i].clone());
        let at = s.shown.unwrap_or(0);
        s.tabs
            .retain(|t| t.as_ref().is_none_or(|id| ids.contains(id)));
        if s.tabs.is_empty() {
            s.tabs.push(None);
        }
        s.shown = match shown {
            Some(id) if ids.contains(&id) => s.tabs.iter().position(|t| t.as_ref() == Some(&id)),
            _ => near(s, at),
        };
    }
    let Some(open) = p.open_id().map(str::to_string) else {
        p.stacks.clear();
        return;
    };
    if let Some((s, i)) = place(&p.stacks, &open) {
        p.stacks[s].shown = Some(i);
        return;
    }
    if p.stacks.is_empty() {
        p.stacks.push(one(&open));
        return;
    }
    let keep = !tab && before.is_some_and(|b| ids.contains(b));
    let st = &mut p.stacks[from.unwrap_or(0)];
    match (keep, st.shown) {
        (true, Some(i)) => st.tabs[i] = Some(open),
        (_, Some(i)) => {
            st.tabs.insert(i + 1, Some(open));
            st.shown = Some(i + 1);
        }
        (_, None) => {
            let i = st
                .tabs
                .iter()
                .position(Option::is_none)
                .unwrap_or(st.tabs.len());
            match i < st.tabs.len() {
                true => st.tabs[i] = Some(open),
                false => st.tabs.push(Some(open)),
            }
            st.shown = Some(i);
        }
    }
}

fn show(p: &mut Project, id: &str) -> Result<()> {
    super::timelines::open(p, id)?;
    if let Some((s, i)) = place(&p.stacks, id) {
        p.stacks[s].shown = Some(i);
    }
    Ok(())
}

pub fn add_tab(p: &mut Project, stack: Option<usize>) -> Result<usize> {
    made(p);
    if p.stacks.is_empty() {
        return Err(Error::invalid("there is no timeline"));
    }
    let s = match stack {
        Some(s) => stack_at(p, s)?,
        None => selected(p).unwrap_or(0),
    };
    p.stacks[s].tabs.push(None);
    Ok(p.stacks[s].tabs.len() - 1)
}

pub fn set_tab(p: &mut Project, stack: usize, tab: usize, timeline: &str) -> Result<String> {
    made(p);
    let (s, i) = tab_at(p, stack, tab)?;
    let id = super::timelines::find(p, timeline)?;
    if place(&p.stacks, &id).is_some_and(|at| at != (s, i)) {
        return Err(Error::invalid(format!(
            "timeline {id} is open in another tab"
        )));
    }
    p.stacks[s].tabs[i] = Some(id.clone());
    show(p, &id)?;
    Ok(id)
}

fn next_open(p: &Project, s: usize, i: usize) -> Option<String> {
    let st = &p.stacks[s];
    let right = (i + 1..st.tabs.len()).find_map(|k| st.tabs[k].clone());
    let left = (0..i).rev().find_map(|k| st.tabs[k].clone());
    right.or(left).or_else(|| {
        (p.stacks.iter().enumerate())
            .filter(|&(k, _)| k != s)
            .find_map(|(_, o)| o.shown.and_then(|k| o.tabs[k].clone()))
    })
}

pub fn close_tab(p: &mut Project, stack: usize, tab: usize, others: bool) -> Result<()> {
    made(p);
    let (s, i) = tab_at(p, stack, tab)?;
    let open = p.open_id().map(str::to_string);
    if others {
        let Some(id) = p.stacks[s].tabs[i].clone() else {
            return Err(Error::invalid("that tab has no timeline"));
        };
        p.stacks = vec![one(&id)];
        return show(p, &id);
    }
    let gone = p.stacks[s].tabs[i].clone();
    let next = match gone.is_some() && gone == open {
        true => Some(
            next_open(p, s, i)
                .ok_or_else(|| Error::invalid("the open timeline is the only timeline in a tab"))?,
        ),
        false => None,
    };
    let st = &mut p.stacks[s];
    let shown = st.shown.and_then(|k| st.tabs[k].clone());
    st.tabs.remove(i);
    st.shown = match shown {
        Some(id) if gone.as_ref() != Some(&id) => {
            st.tabs.iter().position(|t| t.as_ref() == Some(&id))
        }
        _ => near(st, i),
    };
    if st.tabs.is_empty() {
        p.stacks.remove(s);
    }
    match next {
        Some(id) => show(p, &id),
        None => Ok(()),
    }
}

pub fn move_tab(p: &mut Project, stack: usize, tab: usize, to: usize) -> Result<()> {
    made(p);
    let (s, i) = tab_at(p, stack, tab)?;
    let st = &mut p.stacks[s];
    let shown = st.shown.and_then(|k| st.tabs[k].clone());
    let t = st.tabs.remove(i);
    st.tabs.insert(to.min(st.tabs.len()), t);
    st.shown = shown.and_then(|id| st.tabs.iter().position(|t| t.as_ref() == Some(&id)));
    Ok(())
}

pub fn add_stack(p: &mut Project) -> Result<usize> {
    made(p);
    if p.stacks.is_empty() {
        return Err(Error::invalid("there is no timeline"));
    }
    if p.stacks.len() >= STACKS_MOST {
        return Err(Error::invalid(format!("{STACKS_MOST} stacks at most")));
    }
    p.stacks.push(TabStack {
        tabs: vec![None],
        shown: None,
    });
    Ok(p.stacks.len() - 1)
}

pub fn close_stack(p: &mut Project, stack: usize) -> Result<()> {
    made(p);
    let s = stack_at(p, stack)?;
    let next = match selected(p) == Some(s) {
        true => Some(
            (p.stacks.iter().enumerate())
                .filter(|&(k, _)| k != s)
                .find_map(|(_, o)| o.shown.and_then(|k| o.tabs[k].clone()))
                .ok_or_else(|| Error::invalid("no other stack shows a timeline"))?,
        ),
        false => None,
    };
    p.stacks.remove(s);
    match next {
        Some(id) => show(p, &id),
        None => Ok(()),
    }
}
