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
        same(self.top.as_ref(), other.top.as_ref())
    }

    pub fn each_apart<'a>(
        &'a self,
        other: &'a Self,
        mut each: impl FnMut(u32, Option<&'a T>, Option<&'a T>),
    ) {
        let levels = self.levels.max(other.levels);
        let (a, b) = (self.top.as_ref(), other.top.as_ref());
        apart((a, self.levels), (b, other.levels), levels, 0, &mut each);
    }
}

fn same<T>(a: Option<&Arc<Page<T>>>, b: Option<&Arc<Page<T>>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

type Tree<'a, T> = (Option<&'a Arc<Page<T>>>, u32);

fn below<T>((page, levels): Tree<'_, T>, level: u32, at: usize) -> Tree<'_, T> {
    if levels < level {
        return (page.filter(|_| at == 0), levels);
    }
    match page.map(Arc::as_ref) {
        Some(Page::Over(pages)) => (pages[at].as_ref(), level - 1),
        _ => (None, level - 1),
    }
}

fn item<T>(tree: Tree<'_, T>, at: usize) -> Option<&T> {
    match tree.0.map(Arc::as_ref) {
        Some(Page::Held(items)) => items[at].as_ref(),
        _ => None,
    }
}

fn apart<'a, T>(
    a: Tree<'a, T>,
    b: Tree<'a, T>,
    level: u32,
    first: u32,
    each: &mut impl FnMut(u32, Option<&'a T>, Option<&'a T>),
) {
    if same(a.0, b.0) {
        return;
    }
    let at = |k: usize| first | (k as u32) << (BITS * level);
    if level > 0 {
        for k in 0..WIDE {
            apart(
                below(a, level, k),
                below(b, level, k),
                level - 1,
                at(k),
                each,
            );
        }
        return;
    }
    for k in 0..WIDE {
        each(at(k), item(a, k), item(b, k));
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
