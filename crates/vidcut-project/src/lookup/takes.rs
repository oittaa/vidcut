use crate::model::SheetId;
use crate::model::{Clip, Project};
use vidcut_base::error::{Error, Result};

fn pictured(p: &Project, sheet_id: &SheetId, c: &Clip) -> bool {
    !c.video
        && (p.tied(sheet_id, c.id).into_iter())
            .any(|x| p.clip(sheet_id, x).is_some_and(|y| y.video))
}

pub fn able(p: &Project, sheet_id: &SheetId, c: &Clip) -> Result<()> {
    if c.generator().is_some() || c.title().is_some() {
        return Err(Error::invalid(format!(
            "{} is a title or a generator: it takes no takes",
            c.id
        )));
    }
    if pictured(p, sheet_id, c) {
        return Err(Error::invalid(format!(
            "{} is the sound of a linked clip: give its picture the takes",
            c.id
        )));
    }
    if c.speed.is_some() {
        return Err(Error::invalid(format!(
            "{} has a speed change: it takes no takes",
            c.id
        )));
    }
    Ok(())
}

pub fn list_problem(c: &Clip) -> Option<String> {
    let takes = c.takes.as_ref()?;
    if !(1..=takes.list.len()).contains(&takes.current) {
        return Some(format!(
            "{}: take {} is not in its list",
            c.id, takes.current
        ));
    }
    if takes.length < 1 {
        return Some(format!("{}: the take selector has no length", c.id));
    }
    for (i, t) in takes.list.iter().enumerate() {
        let n = i + 1;
        match (&t.source, n == takes.current) {
            (Some(_), true) => {
                return Some(format!("{}: take {n} is in use and has frames", c.id));
            }
            (None, false) => return Some(format!("{}: take {n} has no frames", c.id)),
            (Some(_), false) | (None, true) => {}
        }
    }
    None
}
