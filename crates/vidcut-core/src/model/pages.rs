use std::sync::Arc;

const BITS: u32 = 6;
const WIDE: usize = 1 << BITS;

#[derive(Debug, Clone)]
enum Page<T> {
    Over(Box<[Option<Arc<Page<T>>>; WIDE]>),
    Held([Option<T>; WIDE]),
}

#[derive(Debug, Clone)]
pub(super) struct Pages<T> {
    top: Option<Arc<Page<T>>>,
    levels: u32,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self {
            top: None,
            levels: 0,
        }
    }
}

fn slot(at: u32, level: u32) -> usize {
    (at >> (BITS * level)) as usize % WIDE
}

impl<T> Page<T> {
    fn empty(level: u32) -> Self {
        match level {
            0 => Self::Held(std::array::from_fn(|_| None)),
            _ => Self::Over(Box::new(std::array::from_fn(|_| None))),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Over(pages) => pages.iter().all(Option::is_none),
            Self::Held(items) => items.iter().all(Option::is_none),
        }
    }

    fn last(&self, level: u32) -> Option<u32> {
        let (at, below) = match self {
            Self::Held(items) => (items.iter().rposition(Option::is_some)?, 0),
            Self::Over(pages) => {
                let at = pages.iter().rposition(Option::is_some)?;
                (at, pages[at].as_ref()?.last(level - 1)?)
            }
        };
        Some((at as u32) << (BITS * level) | below)
    }
}

impl<T> Pages<T> {
    fn holds(&self, at: u32) -> bool {
        at.checked_shr(BITS * (self.levels + 1))
            .is_none_or(|over| over == 0)
    }

    pub fn get(&self, at: u32) -> Option<&T> {
        if !self.holds(at) {
            return None;
        }
        let mut page = self.top.as_deref()?;
        let mut level = self.levels;
        loop {
            match page {
                Page::Held(items) => return items[slot(at, 0)].as_ref(),
                Page::Over(pages) => page = pages[slot(at, level)].as_deref()?,
            }
            level -= 1;
        }
    }

    pub fn last(&self) -> Option<u32> {
        self.top.as_ref()?.last(self.levels)
    }

    pub fn same(&self, other: &Self) -> bool {
        match (&self.top, &other.top) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl<T: Clone> Pages<T> {
    pub fn get_mut(&mut self, at: u32) -> Option<&mut T> {
        self.get(at)?;
        let mut page = Arc::make_mut(self.top.as_mut()?);
        let mut level = self.levels;
        loop {
            match page {
                Page::Held(items) => return items[slot(at, 0)].as_mut(),
                Page::Over(pages) => page = Arc::make_mut(pages[slot(at, level)].as_mut()?),
            }
            level -= 1;
        }
    }

    pub fn set(&mut self, at: u32, item: T) {
        while !self.holds(at) {
            self.levels += 1;
            if let Some(top) = self.top.take() {
                let mut pages = Box::new(std::array::from_fn(|_| None));
                pages[0] = Some(top);
                self.top = Some(Arc::new(Page::Over(pages)));
            }
        }
        let mut level = self.levels;
        let mut page = (self.top).get_or_insert_with(|| Arc::new(Page::empty(level)));
        loop {
            match Arc::make_mut(page) {
                Page::Held(items) => {
                    items[slot(at, 0)] = Some(item);
                    return;
                }
                Page::Over(pages) => {
                    let below = &mut pages[slot(at, level)];
                    level -= 1;
                    page = below.get_or_insert_with(|| Arc::new(Page::empty(level)));
                }
            }
        }
    }

    pub fn take(&mut self, at: u32) -> Option<T> {
        self.get(at)?;
        let item = Self::taken(&mut self.top, at, self.levels);
        if self.top.is_none() {
            self.levels = 0;
        }
        item
    }

    fn taken(held: &mut Option<Arc<Page<T>>>, at: u32, level: u32) -> Option<T> {
        let page = Arc::make_mut(held.as_mut()?);
        let item = match page {
            Page::Held(items) => items[slot(at, 0)].take(),
            Page::Over(pages) => Self::taken(&mut pages[slot(at, level)], at, level - 1),
        };
        if page.is_empty() {
            *held = None;
        }
        item
    }
}
