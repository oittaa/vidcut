use std::ops::{Index, Range};
use std::sync::Arc;

const BITS: u32 = 6;
const WIDE: usize = 1 << BITS;

#[derive(Debug, Clone)]
enum Page<T> {
    Over(Box<[Option<Arc<Page<T>>>; WIDE]>),
    Held([Option<T>; WIDE]),
}

#[derive(Debug, Clone)]
pub struct Pages<T> {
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

fn slot(at: usize, level: u32) -> usize {
    (at >> (BITS * level)) % WIDE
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
}

impl<T> Pages<T> {
    fn holds(&self, at: usize) -> bool {
        at.checked_shr(BITS * (self.levels + 1))
            .is_none_or(|over| over == 0)
    }

    pub fn get(&self, at: usize) -> Option<&T> {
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

    pub fn len(&self) -> usize {
        let Some(mut page) = self.top.as_deref() else {
            return 0;
        };
        let (mut level, mut last) = (self.levels, 0);
        loop {
            let held = match page {
                Page::Held(items) => items.iter().rposition(Option::is_some),
                Page::Over(pages) => pages.iter().rposition(Option::is_some),
            };
            let k = held.expect("a page holds something");
            last |= k << (BITS * level);
            match page {
                Page::Held(_) => return last + 1,
                Page::Over(pages) => page = pages[k].as_deref().expect("found above"),
            }
            level -= 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.top.is_none()
    }

    pub fn last(&self) -> Option<&T> {
        self.get(self.len().checked_sub(1)?)
    }

    pub fn range(&self, places: Range<usize>) -> impl DoubleEndedIterator<Item = &T> {
        places.filter_map(|at| self.get(at))
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.range(0..self.len())
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        same(self.top.as_ref(), other.top.as_ref())
    }

    pub(crate) fn each_apart<'a>(
        &'a self,
        other: &'a Self,
        mut each: impl FnMut(usize, Option<&'a T>, Option<&'a T>),
    ) {
        let levels = self.levels.max(other.levels);
        let (a, b) = (self.top.as_ref(), other.top.as_ref());
        apart((a, self.levels), (b, other.levels), levels, 0, &mut each);
    }
}

impl<T> Index<usize> for Pages<T> {
    type Output = T;

    fn index(&self, at: usize) -> &T {
        self.get(at).expect("an item at this place")
    }
}

impl<T: PartialEq> PartialEq for Pages<T> {
    fn eq(&self, other: &Self) -> bool {
        let mut places = 0..self.len().max(other.len());
        self.same(other) || places.all(|at| self.get(at) == other.get(at))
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
    first: usize,
    each: &mut impl FnMut(usize, Option<&'a T>, Option<&'a T>),
) {
    if same(a.0, b.0) {
        return;
    }
    let at = |k: usize| first | k << (BITS * level);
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
    pub(crate) fn get_mut(&mut self, at: usize) -> Option<&mut T> {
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

    pub(crate) fn set(&mut self, at: usize, item: T) {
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

    pub fn push(&mut self, item: T) {
        self.set(self.len(), item);
    }

    pub fn split_off(&mut self, at: usize) -> Vec<T> {
        let tail: Vec<T> = self.range(at..self.len()).cloned().collect();
        if !tail.is_empty() {
            Self::cut(&mut self.top, at, self.levels);
        }
        if self.top.is_none() {
            self.levels = 0;
        }
        tail
    }

    fn cut(held: &mut Option<Arc<Page<T>>>, at: usize, level: u32) {
        let Some(page) = held.as_mut().map(Arc::make_mut) else {
            return;
        };
        let k = slot(at, level);
        match page {
            Page::Held(items) => items[k..].fill_with(|| None),
            Page::Over(pages) => {
                pages[k + 1..].fill_with(|| None);
                Self::cut(&mut pages[k], at, level - 1);
            }
        }
        if page.is_empty() {
            *held = None;
        }
    }

    pub(crate) fn take(&mut self, at: usize) -> Option<T> {
        self.get(at)?;
        let item = Self::taken(&mut self.top, at, self.levels);
        if self.top.is_none() {
            self.levels = 0;
        }
        item
    }

    fn taken(held: &mut Option<Arc<Page<T>>>, at: usize, level: u32) -> Option<T> {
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
