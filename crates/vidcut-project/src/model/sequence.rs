use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use crate::shared::SharedVec;

const MOST: usize = 128;
const FEW: usize = MOST / 4;
const NONE: u32 = u32::MAX;

pub(super) trait Lands<T> {
    fn landed(&mut self, item: &T, chunk: u32);
}

#[derive(Debug, Clone)]
struct Chunk<T> {
    before: usize,
    id: u32,
    held: Arc<Vec<T>>,
}

impl<T> Chunk<T> {
    fn end(&self) -> usize {
        self.before + self.held.len()
    }
}

#[derive(Debug, Clone)]
pub(super) struct Sequence<T> {
    chunks: SharedVec<Chunk<T>>,
    places: SharedVec<u32>,
}

impl<T> Default for Sequence<T> {
    fn default() -> Self {
        Self {
            chunks: SharedVec::new(),
            places: SharedVec::new(),
        }
    }
}

fn id(k: usize) -> u32 {
    u32::try_from(k).expect("fewer chunks than u32::MAX")
}

impl<T: Copy> Sequence<T> {
    pub(crate) fn filled(items: impl IntoIterator<Item = T>, lands: &mut impl Lands<T>) -> Self {
        let items: Vec<T> = items.into_iter().collect();
        let chunks = items.chunks(MOST / 2).enumerate().map(|(k, held)| Chunk {
            before: k * (MOST / 2),
            id: id(k),
            held: Arc::new(held.to_vec()),
        });
        let mut out = Self {
            chunks: chunks.collect(),
            places: SharedVec::new(),
        };
        out.place(lands, true);
        out
    }

    fn place(&mut self, lands: &mut impl Lands<T>, again: bool) {
        let size = |s: &Self| s.chunks.iter().map(|c| c.id as usize + 1).max();
        if again || size(self).unwrap_or(0) > 2 * self.chunks.len() + MOST {
            for (k, chunk) in self.chunks.iter_mut().enumerate() {
                chunk.id = id(k);
                chunk
                    .held
                    .iter()
                    .for_each(|item| lands.landed(item, chunk.id));
            }
        }
        let mut places = vec![NONE; size(self).unwrap_or(0)];
        for (k, chunk) in self.chunks.iter().enumerate() {
            places[chunk.id as usize] = id(k);
        }
        self.places = places.into();
    }

    pub(crate) fn len(&self) -> usize {
        self.chunks.last().map_or(0, Chunk::end)
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.chunks, &other.chunks)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    fn chunk(&self, at: usize) -> usize {
        self.chunks.partition_point(|c| c.end() <= at)
    }

    pub(crate) fn get(&self, at: usize) -> Option<T> {
        let chunk = self.chunks.get(self.chunk(at))?;
        chunk.held.get(at - chunk.before).copied()
    }

    pub(crate) fn find(&self, chunk: u32, is: impl FnMut(&T) -> bool) -> Option<usize> {
        let k = *self.places.get(chunk as usize).filter(|&&k| k != NONE)?;
        let chunk = &self.chunks[k as usize];
        chunk.held.iter().position(is).map(|at| chunk.before + at)
    }

    pub(crate) fn fresh(&self, was: &Self) -> impl Iterator<Item = T> {
        let shared: HashSet<*const Vec<T>> =
            was.chunks.iter().map(|c| Arc::as_ptr(&c.held)).collect();
        let fresh = self.chunks.iter();
        let fresh = fresh.filter(move |c| !shared.contains(&Arc::as_ptr(&c.held)));
        fresh.flat_map(|c| c.held.iter().copied())
    }

    pub(crate) fn partition_point(&self, mut before: impl FnMut(&T) -> bool) -> usize {
        let after = self.chunks.partition_point(|c| before(&c.held[0]));
        let Some(chunk) = after.checked_sub(1).map(|k| &self.chunks[k]) else {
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
            let c = &self.chunks[k];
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
                chunks: &self.chunks[first + 1..last],
                back: part(last),
            },
        }
    }

    pub(crate) fn set(&mut self, at: usize, item: T) {
        let k = self.chunk(at);
        let chunk = &mut self.chunks[k];
        let at = at - chunk.before;
        Arc::make_mut(&mut chunk.held)[at] = item;
    }

    pub(crate) fn change(&mut self, range: Range<usize>, mut change: impl FnMut(&mut T)) {
        if range.is_empty() {
            return;
        }
        let (first, last) = (self.chunk(range.start), self.chunk(range.end - 1));
        for chunk in &mut self.chunks[first..=last] {
            let from = range.start.max(chunk.before) - chunk.before;
            let to = range.end.min(chunk.end()) - chunk.before;
            Arc::make_mut(&mut chunk.held)[from..to]
                .iter_mut()
                .for_each(&mut change);
        }
    }

    pub(crate) fn insert(&mut self, at: usize, item: T, lands: &mut impl Lands<T>) {
        if self.is_empty() {
            *self = Self::filled([item], lands);
            return;
        }
        let k = self.chunk(at.saturating_sub(1));
        let fresh = id(self.places.len());
        let chunk = &mut self.chunks[k];
        let at = at - chunk.before;
        let held = Arc::make_mut(&mut chunk.held);
        held.insert(at, item);
        lands.landed(&item, chunk.id);
        let split = held.len() > MOST;
        if split {
            let held = Arc::new(held.split_off(MOST / 2));
            held.iter().for_each(|item| lands.landed(item, fresh));
            let chunk = Chunk {
                before: 0,
                id: fresh,
                held,
            };
            self.chunks.insert(k + 1, chunk);
        }
        self.number(k);
        if split {
            self.place(lands, false);
        }
    }

    pub(crate) fn remove(&mut self, at: usize, lands: &mut impl Lands<T>) -> T {
        self.drain(at..at + 1, lands)[0]
    }

    pub(crate) fn drain(&mut self, range: Range<usize>, lands: &mut impl Lands<T>) -> Vec<T> {
        let mut out = Vec::with_capacity(range.len());
        if range.is_empty() {
            return out;
        }
        let (first, last) = (self.chunk(range.start), self.chunk(range.end - 1));
        for chunk in &mut self.chunks[first..=last] {
            let from = range.start.max(chunk.before) - chunk.before;
            let to = range.end.min(chunk.end()) - chunk.before;
            out.extend(Arc::make_mut(&mut chunk.held).drain(from..to));
        }
        self.join(lands);
        out
    }

    pub(crate) fn take(&mut self, mut at: &[usize], lands: &mut impl Lands<T>) -> Vec<T> {
        let mut out = Vec::with_capacity(at.len());
        while let Some(&next) = at.first() {
            let k = self.chunk(next);
            let chunk = &mut self.chunks[k];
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
        self.join(lands);
        out
    }

    fn join(&mut self, lands: &mut impl Lands<T>) {
        let mut joined: Vec<Chunk<T>> = Vec::with_capacity(self.chunks.len());
        for chunk in std::mem::take(&mut self.chunks) {
            let (few, all) = joined.last().map_or((MOST, MOST), |last| {
                let (a, b) = (last.held.len(), chunk.held.len());
                (a.min(b), a + b)
            });
            match joined.last_mut().filter(|_| few < FEW && all <= MOST) {
                Some(last) => {
                    chunk
                        .held
                        .iter()
                        .for_each(|item| lands.landed(item, last.id));
                    Arc::make_mut(&mut last.held).extend_from_slice(&chunk.held);
                }
                None if chunk.held.is_empty() => {}
                None => joined.push(chunk),
            }
        }
        self.chunks = joined.into();
        self.number(0);
        self.place(lands, false);
    }

    fn number(&mut self, from: usize) {
        let mut before = from.checked_sub(1).map_or(0, |k| self.chunks[k].end());
        for chunk in self.chunks.iter_mut().skip(from) {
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
