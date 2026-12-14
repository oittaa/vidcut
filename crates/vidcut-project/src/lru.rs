use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash};

#[derive(Debug)]
struct Node<K, V> {
    key: K,
    value: V,
    older: Option<usize>,
    newer: Option<usize>,
}

#[derive(Debug)]
pub struct Lru<K, V, const N: usize> {
    at: HashMap<K, usize, BuildHasherDefault<DefaultHasher>>,
    nodes: Vec<Node<K, V>>,
    oldest: Option<usize>,
    newest: Option<usize>,
}

pub type Uncapped<K, V> = Lru<K, V, { usize::MAX }>;

impl<K, V, const N: usize> Default for Lru<K, V, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, const N: usize> Lru<K, V, N> {
    pub const fn new() -> Self {
        Self {
            at: HashMap::with_hasher(BuildHasherDefault::new()),
            nodes: Vec::new(),
            oldest: None,
            newest: None,
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        std::iter::successors(self.oldest, |&i| self.nodes[i].newer).map(|i| {
            let n = &self.nodes[i];
            (&n.key, &n.value)
        })
    }

    fn unlink(&mut self, i: usize) {
        let (older, newer) = (self.nodes[i].older, self.nodes[i].newer);
        match older {
            Some(o) => self.nodes[o].newer = newer,
            None => self.oldest = newer,
        }
        match newer {
            Some(n) => self.nodes[n].older = older,
            None => self.newest = older,
        }
    }

    fn link_newest(&mut self, i: usize) {
        self.nodes[i].older = self.newest;
        self.nodes[i].newer = None;
        match self.newest {
            Some(n) => self.nodes[n].newer = Some(i),
            None => self.oldest = Some(i),
        }
        self.newest = Some(i);
    }
}

impl<K: Hash + Eq + Clone, V, const N: usize> Lru<K, V, N> {
    pub fn contains<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.at.contains_key(key)
    }

    pub fn peek<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.at.get(key).map(|&i| &self.nodes[i].value)
    }

    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get_mut(key).map(|v| &*v)
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let i = *self.at.get(key)?;
        if self.newest != Some(i) {
            self.unlink(i);
            self.link_newest(i);
        }
        Some(&mut self.nodes[i].value)
    }

    pub fn pop_oldest(&mut self) -> Option<(K, V)> {
        let i = self.oldest?;
        self.at.remove(&self.nodes[i].key);
        Some(self.take(i))
    }

    pub fn insert(&mut self, key: K, value: V) {
        if let Some(&i) = self.at.get(&key) {
            self.nodes[i].value = value;
            self.unlink(i);
            self.link_newest(i);
            return;
        }
        if self.nodes.len() >= N {
            self.pop_oldest();
        }
        let i = self.nodes.len();
        self.at.insert(key.clone(), i);
        self.nodes.push(Node {
            key,
            value,
            older: None,
            newer: None,
        });
        self.link_newest(i);
    }

    pub fn clear(&mut self) {
        self.at.clear();
        self.nodes.clear();
        self.oldest = None;
        self.newest = None;
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let drop_keys: Vec<K> = self
            .iter()
            .filter(|&(k, v)| !keep(k, v))
            .map(|(k, _)| k.clone())
            .collect();
        for key in drop_keys {
            self.remove(&key);
        }
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let i = self.at.remove(key)?;
        Some(self.take(i))
    }

    fn take(&mut self, i: usize) -> (K, V) {
        self.unlink(i);
        let last = self.nodes.len() - 1;
        if i != last {
            let (older, newer) = (self.nodes[last].older, self.nodes[last].newer);
            match older {
                Some(o) => self.nodes[o].newer = Some(i),
                None => self.oldest = Some(i),
            }
            match newer {
                Some(n) => self.nodes[n].older = Some(i),
                None => self.newest = Some(i),
            }
            if let Some(at) = self.at.get_mut(&self.nodes[last].key) {
                *at = i;
            }
        }
        let gone = self.nodes.swap_remove(i);
        (gone.key, gone.value)
    }
}

#[derive(Debug)]
pub struct ByBytes<K, V> {
    entries: Uncapped<K, (V, usize)>,
    bytes: usize,
}

impl<K, V> Default for ByBytes<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> ByBytes<K, V> {
    pub const fn new() -> Self {
        Self {
            entries: Uncapped::new(),
            bytes: 0,
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

impl<K: Hash + Eq + Clone, V> ByBytes<K, V> {
    pub fn contains<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.contains(key)
    }

    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.get(key).map(|(value, _)| value)
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if let Some((_, (_, old))) = self.entries.remove(&key) {
            self.bytes -= old;
        }
        self.bytes += bytes;
        self.entries.insert(key, (value, bytes));
    }

    pub fn fit(&mut self, limit: usize) {
        while self.bytes > limit && self.entries.len() > 1 {
            let Some((_, (_, old))) = self.entries.pop_oldest() else {
                break;
            };
            self.bytes -= old;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::Lru;

    #[test]
    fn past_its_size_the_least_recently_used_goes() {
        let mut lru: Lru<u32, (), 2> = Lru::new();
        lru.insert(1, ());
        lru.insert(2, ());
        lru.get(&1);
        lru.insert(3, ());
        assert_eq!(lru.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [1, 3]);
    }

    #[test]
    fn a_cleared_cache_finds_nothing() {
        let mut lru: Lru<u32, (), 2> = Lru::new();
        lru.insert(1, ());
        lru.clear();
        assert_eq!(lru.get(&1), None);
    }

    #[test]
    fn retain_drops_matching_keys_and_preserves_order() {
        let mut lru: Lru<u32, i32, 4> = Lru::new();
        lru.insert(1, 10);
        lru.insert(2, 20);
        lru.insert(3, 30);
        lru.insert(4, 40);
        lru.get(&2);
        lru.retain(|k, _| *k <= 2);
        assert_eq!(lru.len(), 2);
        assert_eq!(
            lru.iter().map(|(k, v)| (*k, *v)).collect::<Vec<_>>(),
            [(1, 10), (2, 20)]
        );
        assert_eq!(lru.get(&3), None);
    }
}
