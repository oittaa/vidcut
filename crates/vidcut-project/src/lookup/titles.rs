use crate::lookup::subtitles::checked_color;
use crate::model::{Picture, Project, TitleShadow};
use vidcut_base::error::{Error, Result};

const DEFAULT_SECS: f64 = 5.0;

pub fn checked_shadow(s: &TitleShadow) -> Result<TitleShadow> {
    let opacity = match s.opacity {
        Some(o) if o.is_finite() && (0.0..=1.0).contains(&o) => Some(o),
        Some(_) => return Err(Error::invalid("a shadow's opacity is from 0 to 1")),
        None => None,
    };
    let offset = match s.offset {
        Some(at) if at.iter().all(|v| v.abs() <= Picture::REACH) => Some(at),
        Some(_) => {
            return Err(Error::invalid(
                "a shadow's offset is two fractions of the picture, each from -4 to 4",
            ));
        }
        None => None,
    };
    let blur = match s.blur {
        Some(b) if (1.0..=100.0).contains(&b) => Some(b),
        Some(_) => return Err(Error::invalid("a shadow's blur is from 1 to 100")),
        None => None,
    };
    Ok(TitleShadow {
        color: checked_color(s.color.as_deref(), "shadow")?,
        opacity,
        offset,
        blur,
        off: s.off.filter(|&o| o),
    })
}

pub fn default_length(p: &Project) -> i64 {
    p.fps().secs_to_frames(DEFAULT_SECS).max(1)
}
