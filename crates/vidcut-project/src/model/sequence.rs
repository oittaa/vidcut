use std::ops::Range;
use std::sync::Arc;

use crate::shared::SharedVec;

const MOST: usize = 128;
const FEW: usize = MOST / 4;

#[derive(Debug, Clone)]
struct Chunk<T> {
    before: usize,
    held: Arc<Vec<T>>,
}

impl<T> Chunk<T> {
    fn end(&self) -> usize {
        self.before + self.held.len()
    }
}

#[derive(Debug, Clone)]
pub(super) struct Sequence<T>(SharedVec<Chunk<T>>);

impl<T> Default for Sequence<T> {
    fn default() -> Self {
        Self(SharedVec::new())
    }
}

impl<T: Copy> FromIterator<T> for Sequence<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let items: Vec<T> = items.into_iter().collect();
        let chunks = items.chunks(MOST / 2).enumerate().map(|(k, held)| Chunk {
            before: k * (MOST / 2),
            held: Arc::new(held.to_vec()),
        });
        Self(chunks.collect())
    }
}

impl<T: Copy> Sequence<T> {
    pub(crate) fn len(&self) -> usize {
        self.0.last().map_or(0, Chunk::end)
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn chunk(&self, at: usize) -> usize {
        self.0.partition_point(|c| c.end() <= at)
    }

    pub(crate) fn get(&self, at: usize) -> Option<T> {
        let chunk = self.0.get(self.chunk(at))?;
        chunk.held.get(at - chunk.before).copied()
    }

    pub(crate) fn partition_point(&self, mut before: impl FnMut(&T) -> bool) -> usize {
        let after = self.0.partition_point(|c| before(&c.held[0]));
        let Some(chunk) = after.checked_sub(1).map(|k| &self.0[k]) else {
            return 0;
        };
        chunk.before + chunk.held.partition_point(before)
    }

    pub(crate) fn iter(&self, range: Range<usize>) -> Iter<'_, T> {
        let none = Iter {
            front: [].iter(),
            chunks: &[],
            back: [].iter(),
        };
        if range.is_empty() {
            return none;
        }
        let (first, last) = (self.chunk(range.start), self.chunk(range.end - 1));
        let part = |k: usize| {
            let c = &self.0[k];
            let from = range.start.max(c.before) - c.before;
            c.held[from..range.end.min(c.end()) - c.before].iter()
        };
        match first == last {
            true => Iter {
                front: part(first),
                ..none
            },
            false => Iter {
                front: part(first),
                chunks: &self.0[first + 1..last],
                back: part(last),
            },
        }
    }

    pub(crate) fn set(&mut self, at: usize, item: T) {
        let k = self.chunk(at);
        let chunk = &mut self.0[k];
        let at = at - chunk.before;
        Arc::make_mut(&mut chunk.held)[at] = item;
    }

    pub(crate) fn change(&mut self, range: Range<usize>, mut change: impl FnMut(&mut T)) {
        if range.is_empty() {
            return;
        }
        let (first, last) = (self.chunk(range.start), self.chunk(range.end - 1));
        for chunk in &mut self.0[first..=last] {
            let from = range.start.max(chunk.before) - chunk.before;
            let to = range.end.min(chunk.end()) - chunk.before;
            Arc::make_mut(&mut chunk.held)[from..to]
                .iter_mut()
                .for_each(&mut change);
        }
    }

    pub(crate) fn insert(&mut self, at: usize, item: T) {
        if self.is_empty() {
            *self = Self::from_iter([item]);
            return;
        }
        let k = self.chunk(at.saturating_sub(1));
        let chunk = &mut self.0[k];
        let at = at - chunk.before;
        let held = Arc::make_mut(&mut chunk.held);
        held.insert(at, item);
        if held.len() > MOST {
            let held = Arc::new(held.split_off(MOST / 2));
            self.0.insert(k + 1, Chunk { before: 0, held });
        }
        self.number(k);
    }

    pub(crate) fn remove(&mut self, at: usize) -> T {
        self.drain(at..at + 1)[0]
    }

    pub(crate) fn drain(&mut self, range: Range<usize>) -> Vec<T> {
        let mut out = Vec::with_capacity(range.len());
        if range.is_empty() {
            return out;
        }
        let (first, last) = (self.chunk(range.start), self.chunk(range.end - 1));
        for chunk in &mut self.0[first..=last] {
            let from = range.start.max(chunk.before) - chunk.before;
            let to = range.end.min(chunk.end()) - chunk.before;
            out.extend(Arc::make_mut(&mut chunk.held).drain(from..to));
        }
        self.join();
        out
    }

    pub(crate) fn take(&mut self, mut at: &[usize]) -> Vec<T> {
        let mut out = Vec::with_capacity(at.len());
        while let Some(&next) = at.first() {
            let k = self.chunk(next);
            let chunk = &mut self.0[k];
            let (now, later) = at.split_at(at.partition_point(|&x| x < chunk.end()));
            let mut gone = now.iter().map(|x| x - chunk.before).peekable();
            let mut here = 0..;
            Arc::make_mut(&mut chunk.held).retain(|item| {
                let goes = gone.next_if(|&x| Some(x) == here.next()).is_some();
                out.extend(goes.then_some(*item));
                !goes
            });
            at = later;
        }
        self.join();
        out
    }

    fn join(&mut self) {
        let mut joined: Vec<Chunk<T>> = Vec::with_capacity(self.0.len());
        for chunk in std::mem::take(&mut self.0) {
            let (few, all) = joined.last().map_or((MOST, MOST), |last| {
                let (a, b) = (last.held.len(), chunk.held.len());
                (a.min(b), a + b)
            });
            match joined.last_mut().filter(|_| few < FEW && all <= MOST) {
                Some(last) => Arc::make_mut(&mut last.held).extend_from_slice(&chunk.held),
                None if chunk.held.is_empty() => {}
                None => joined.push(chunk),
            }
        }
        self.0 = joined.into();
        self.number(0);
    }

    fn number(&mut self, from: usize) {
        let mut before = from.checked_sub(1).map_or(0, |k| self.0[k].end());
        for chunk in self.0.iter_mut().skip(from) {
            chunk.before = before;
            before = chunk.end();
        }
    }
}

#[derive(Debug)]
pub(super) struct Iter<'a, T> {
    front: std::slice::Iter<'a, T>,
    chunks: &'a [Chunk<T>],
    back: std::slice::Iter<'a, T>,
}

impl<T> Clone for Iter<'_, T> {
    fn clone(&self) -> Self {
        Self {
            front: self.front.clone(),
            chunks: self.chunks,
            back: self.back.clone(),
        }
    }
}

impl<T: Copy> Iterator for Iter<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        loop {
            if let Some(&x) = self.front.next() {
                return Some(x);
            }
            let Some((next, rest)) = self.chunks.split_first() else {
                return self.back.next().copied();
            };
            (self.front, self.chunks) = (next.held.iter(), rest);
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let whole = match self.chunks {
            [] => 0,
            [first, .., last] => last.end() - first.before,
            [one] => one.held.len(),
        };
        let len = self.front.len() + whole + self.back.len();
        (len, Some(len))
    }
}

impl<T: Copy> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<T> {
        loop {
            if let Some(&x) = self.back.next_back() {
                return Some(x);
            }
            let Some((next, rest)) = self.chunks.split_last() else {
                return self.front.next_back().copied();
            };
            (self.back, self.chunks) = (next.held.iter(), rest);
        }
    }
}

impl<T: Copy> ExactSizeIterator for Iter<'_, T> {}
