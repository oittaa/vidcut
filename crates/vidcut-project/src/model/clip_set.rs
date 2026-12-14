use super::ClipNo;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipSet {
    words: Vec<u64>,
    len: usize,
}

impl ClipSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_slots(slots: usize) -> Self {
        Self {
            words: Vec::with_capacity(slots.div_ceil(64)),
            len: 0,
        }
    }

    pub fn insert(&mut self, no: ClipNo) -> bool {
        let idx = no.index();
        let w = idx / 64;
        if w >= self.words.len() {
            self.words.resize(w + 1, 0);
        }
        let bit = 1u64 << (idx % 64);
        let was = (self.words[w] & bit) != 0;
        if !was {
            self.words[w] |= bit;
            self.len += 1;
        }
        !was
    }

    pub fn remove(&mut self, no: ClipNo) -> bool {
        let idx = no.index();
        let w = idx / 64;
        let bit = 1u64 << (idx % 64);
        let Some(word) = self.words.get_mut(w) else {
            return false;
        };
        if (*word & bit) == 0 {
            return false;
        }
        *word &= !bit;
        self.len -= 1;
        while self.words.last() == Some(&0) {
            self.words.pop();
        }
        true
    }

    pub fn contains(&self, no: ClipNo) -> bool {
        let idx = no.index();
        let w = idx / 64;
        let bit = 1u64 << (idx % 64);
        self.words.get(w).is_some_and(|&word| (word & bit) != 0)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.words.clear();
        self.len = 0;
    }

    pub fn iter(&self) -> ClipSetIter<'_> {
        let first = self.words.first().copied().unwrap_or(0);
        ClipSetIter {
            words: &self.words,
            word_idx: 0,
            cur: first,
            left: self.len,
        }
    }
}

pub struct ClipSetIter<'a> {
    words: &'a [u64],
    word_idx: usize,
    cur: u64,
    left: usize,
}

impl Iterator for ClipSetIter<'_> {
    type Item = ClipNo;

    fn next(&mut self) -> Option<ClipNo> {
        while self.cur == 0 {
            self.word_idx += 1;
            self.cur = *self.words.get(self.word_idx)?;
        }
        let tz = self.cur.trailing_zeros() as usize;
        self.cur &= self.cur - 1;
        self.left -= 1;
        Some(ClipNo((self.word_idx * 64 + tz) as u32))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl ExactSizeIterator for ClipSetIter<'_> {}

impl FromIterator<ClipNo> for ClipSet {
    fn from_iter<I: IntoIterator<Item = ClipNo>>(iter: I) -> Self {
        let mut set = Self::new();
        for no in iter {
            set.insert(no);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_set_insert_remove_and_iter_order() {
        let mut a = ClipSet::with_slots(200);
        assert!(a.is_empty());
        assert!(a.insert(ClipNo(65)));
        assert!(a.insert(ClipNo(0)));
        assert!(a.insert(ClipNo(130)));
        assert!(!a.insert(ClipNo(65)));
        assert_eq!(a.len(), 3);
        assert!(a.contains(ClipNo(0)));
        assert!(a.contains(ClipNo(65)));
        assert!(a.contains(ClipNo(130)));
        assert!(!a.contains(ClipNo(64)));

        let seen: Vec<u32> = a.iter().map(|n| n.0).collect();
        assert_eq!(seen, vec![0, 65, 130]);

        assert!(a.remove(ClipNo(130)));
        assert!(!a.remove(ClipNo(130)));
        let b: ClipSet = [ClipNo(0), ClipNo(65)].into_iter().collect();
        assert_eq!(a, b);

        a.clear();
        assert!(a.is_empty());
        assert_eq!(a, ClipSet::default());
        assert_eq!(a.iter().count(), 0);
    }
}
