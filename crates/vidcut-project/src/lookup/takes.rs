use crate::error::{Error, Result};
use crate::model::{Clip, Project};

fn pictured(p: &Project, c: &Clip) -> bool {
    !c.video && (p.tied(c.id).into_iter()).any(|x| p.clip(x).is_some_and(|y| y.video))
}

pub fn able(p: &Project, c: &Clip) -> Result<()> {
    if c.generator().is_some() || c.title().is_some() {
        return Err(Error::invalid(format!(
            "{} is a title or a generator: it takes no takes",
            c.id
        )));
    }
    if pictured(p, c) {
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
