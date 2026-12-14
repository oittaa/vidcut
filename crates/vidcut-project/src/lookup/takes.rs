use crate::error::{Error, Result};
use crate::model::{ClipRef, Project};

fn pictured(p: &Project, c: ClipRef<'_>) -> bool {
    !c.video && (p.tied(c.id).iter()).any(|x| p.clip(x).is_some_and(|y| y.video))
}

pub fn able<'a>(p: &Project, c: impl Into<ClipRef<'a>>) -> Result<()> {
    let c = c.into();
    if c.generator.is_some() || c.title.is_some() {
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
