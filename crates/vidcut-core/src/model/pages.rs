use std::sync::Arc;

use crate::shared::SharedVec;

const PAGE: usize = 64;
const MOST: u32 = 1 << 28;

type Page<T> = [Option<T>; PAGE];

#[derive(Debug, Clone)]
pub(super) struct Pages<T>(SharedVec<Option<Arc<Page<T>>>>);

fn split(at: u32) -> (usize, usize) {
    (at as usize / PAGE, at as usize % PAGE)
}

pub(super) fn number(id: &str, kind: char) -> Option<u32> {
    let digits = id.strip_prefix(kind)?;
    let plain =
        digits.bytes().all(|b| b.is_ascii_digit()) && (digits == "0" || !digits.starts_with('0'));
    let n = plain.then(|| digits.parse().ok()).flatten();
    n.filter(|&n| n < MOST)
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self(SharedVec::new())
    }
}

impl<T> Pages<T> {
    pub fn get(&self, at: u32) -> Option<&T> {
        let (page, slot) = split(at);
        self.0.get(page)?.as_ref()?[slot].as_ref()
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.0, &other.0)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (u32, &T)> + Clone {
        self.0.iter().enumerate().flat_map(|(page, held)| {
            let slots = held.iter().flat_map(|held| held.iter().enumerate());
            slots.filter_map(move |(slot, x)| Some(((page * PAGE + slot) as u32, x.as_ref()?)))
        })
    }
}

impl<T: Clone> Pages<T> {
    pub fn slot(&mut self, at: u32) -> &mut Option<T> {
        let (page, slot) = split(at);
        if page >= self.0.len() {
            self.0.resize(page + 1, None);
        }
        let page = self.0[page].get_or_insert_with(|| Arc::new(std::array::from_fn(|_| None)));
        &mut Arc::make_mut(page)[slot]
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        let pages = self.0.iter_mut().flatten();
        pages.flat_map(|page| Arc::make_mut(page).iter_mut().flatten())
    }
}
