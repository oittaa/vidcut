use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use eframe::egui::emath::{Numeric, format_with_decimals_in_range};
use eframe::egui::{
    DragValue, IntoAtoms, Response, Slider, SliderClamping, Ui, ValueFormat, Vec2, Widget,
};

pub(crate) struct Number<'a> {
    value: Box<dyn FnMut(Option<f64>) -> f64 + 'a>,
    range: (f64, f64),
    speed: f64,
    size: Option<Vec2>,
    format: ValueFormat<'a>,
}

impl<'a> Number<'a> {
    pub(crate) fn new<N: Numeric>(value: &'a mut N) -> Self {
        let plain = Self {
            value: Box::new(move |to| {
                if let Some(to) = to {
                    *value = N::from_f64(to);
                }
                value.to_f64()
            }),
            range: (f64::NEG_INFINITY, f64::INFINITY),
            speed: 1.0,
            size: None,
            format: ValueFormat::default(),
        };
        match N::INTEGRAL {
            true => plain.range(N::MIN..=N::MAX).speed(0.25).max_decimals(0),
            false => plain,
        }
    }

    pub(crate) fn range<N: Numeric>(mut self, range: RangeInclusive<N>) -> Self {
        let (a, b) = (range.start().to_f64(), range.end().to_f64());
        self.range = (a.min(b), a.max(b));
        self
    }

    pub(crate) fn speed(mut self, speed: impl Into<f64>) -> Self {
        self.speed = speed.into();
        self
    }

    pub(crate) fn min_size(mut self, size: Vec2) -> Self {
        self.size = Some(size);
        self
    }

    pub(crate) fn prefix(mut self, prefix: impl IntoAtoms<'a>) -> Self {
        self.format = self.format.prefix(prefix);
        self
    }

    pub(crate) fn suffix(mut self, suffix: impl IntoAtoms<'a>) -> Self {
        self.format = self.format.suffix(suffix);
        self
    }

    pub(crate) fn min_decimals(mut self, decimals: usize) -> Self {
        self.format = self.format.min_decimals(decimals);
        self
    }

    pub(crate) fn max_decimals(mut self, decimals: usize) -> Self {
        self.format = self.format.max_decimals(decimals);
        self
    }

    pub(crate) fn fixed_decimals(mut self, decimals: usize) -> Self {
        self.format = self.format.fixed_decimals(decimals);
        self
    }

    pub(crate) fn custom_formatter(
        mut self,
        write: impl Fn(f64, RangeInclusive<usize>) -> String + 'a,
    ) -> Self {
        self.format = self.format.custom_formatter(write);
        self
    }

    pub(crate) fn custom_parser(mut self, read: impl Fn(&str) -> Option<f64> + 'a) -> Self {
        self.format = self.format.custom_parser(read);
        self
    }

    pub(crate) fn update_while_editing(mut self, update: bool) -> Self {
        self.format = self.format.update_while_editing(update);
        self
    }
}

impl Widget for Number<'_> {
    #[allow(clippy::disallowed_types)]
    fn ui(self, ui: &mut Ui) -> Response {
        let (least, most) = self.range;
        let value = RefCell::new(self.value);
        let field =
            DragValue::from_get_set(|to| (value.borrow_mut())(to.map(|to| to.clamp(least, most))))
                .range(least..=most)
                .clamp_existing_to_range(false)
                .speed(self.speed)
                .format(only_typed(self.format, |_| (value.borrow_mut())(None)));
        ui.add(match self.size {
            Some(size) => field.min_size(size),
            None => field,
        })
    }
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn slider<N: Numeric>(value: &mut N, range: RangeInclusive<N>) -> Slider<'_> {
    let format = match N::INTEGRAL {
        true => ValueFormat::default().fixed_decimals(0),
        false => ValueFormat::default(),
    };
    Slider::new(value, range)
        .clamping(SliderClamping::Edits)
        .format(only_typed(format, |shown| shown))
}

fn only_typed<'a>(format: ValueFormat<'a>, now: impl Fn(f64) -> f64 + 'a) -> ValueFormat<'a> {
    let (write, read) = (
        format.custom_formatter.clone(),
        format.custom_parser.clone(),
    );
    let shown = Rc::new(RefCell::new(String::new()));
    let last = shown.clone();
    format
        .custom_formatter(move |v, decimals| {
            let text = match &write {
                Some(write) => write(now(v), decimals),
                None => format_with_decimals_in_range(now(v), decimals),
            };
            text.clone_into(&mut last.borrow_mut());
            text
        })
        .custom_parser(move |text| match &read {
            _ if *shown.borrow() == text => None,
            Some(read) => read(text),
            None => {
                let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                bare.replace('\u{2212}', "-").parse().ok()
            }
        })
}
