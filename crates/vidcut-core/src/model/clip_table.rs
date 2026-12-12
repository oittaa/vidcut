use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use super::Clip;
use super::pages::{Pages, number};

pub fn is_clip_id(id: &str) -> bool {
    number(id, 'c').is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClipNo {
    Own(u32),
    Copy(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowNo(pub u32);

#[derive(Debug, Clone, Default)]
pub struct ClipTable {
    own: Pages<Slot>,
    copies: Pages<Slot>,
    next_copy: u32,
    twins: BTreeMap<u32, Vec<ClipNo>>,
    next_row: u32,
    links: Pages<Group>,
    shared: BTreeMap<(RowNo, RowNo), u32>,
}

#[derive(Debug, Clone, Default)]
struct Group {
    clips: Vec<ClipNo>,
    rows: Vec<(RowNo, u32)>,
}

#[derive(Debug, Clone)]
struct Slot {
    clip: Arc<Clip>,
    row: RowNo,
}

impl ClipTable {
    fn held(&self, no: ClipNo) -> Option<&Slot> {
        match no {
            ClipNo::Own(n) => self.own.get(n),
            ClipNo::Copy(n) => self.copies.get(n),
        }
    }

    fn slot(&mut self, no: ClipNo) -> &mut Option<Slot> {
        match no {
            ClipNo::Own(n) => self.own.slot(n),
            ClipNo::Copy(n) => self.copies.slot(n),
        }
    }

    pub fn new_row(&mut self) -> RowNo {
        self.next_row += 1;
        RowNo(self.next_row)
    }

    pub(super) fn inside(&mut self, no: ClipNo) -> Option<&mut Clip> {
        self.held(no)?;
        let slot = self.slot(no).as_mut()?;
        Some(Arc::make_mut(&mut slot.clip))
    }

    pub fn same(&self, other: &Self) -> bool {
        self.own.same(&other.own) && self.copies.same(&other.copies)
    }

    pub fn drop_clip(&mut self, no: ClipNo) {
        self.out(no);
    }

    pub fn find(&self, id: &str) -> Option<ClipNo> {
        self.all(id).next()
    }

    pub fn find_on(&self, id: &str, row: RowNo) -> Option<ClipNo> {
        self.all(id).find(|&no| self.row_of(no) == Some(row))
    }

    fn all(&self, id: &str) -> impl Iterator<Item = ClipNo> {
        let n = number(id, 'c');
        let own = n.filter(|&n| self.own.get(n).is_some());
        let twins = n.and_then(|n| self.twins.get(&n));
        (own.map(ClipNo::Own).into_iter()).chain(twins.into_iter().flatten().copied())
    }

    pub fn get(&self, no: ClipNo) -> Option<&Clip> {
        self.held(no).map(|s| &*s.clip)
    }

    pub fn row_of(&self, no: ClipNo) -> Option<RowNo> {
        self.held(no).map(|s| s.row)
    }

    pub fn linked(&self, link: u32) -> &[ClipNo] {
        self.links.get(link).map_or(&[], |g| &g.clips)
    }

    pub fn share_links(&self, a: RowNo, b: RowNo) -> bool {
        self.shared.contains_key(&pair(a, b))
    }

    pub fn put(&mut self, clip: Clip, row: RowNo) -> ClipNo {
        let n = number(&clip.id, 'c');
        let no = match n.filter(|&n| self.own.get(n).is_none()) {
            Some(n) => ClipNo::Own(n),
            None => {
                let copy = ClipNo::Copy(self.next_copy);
                self.next_copy += 1;
                if let Some(n) = n {
                    self.twins.entry(n).or_default().push(copy);
                }
                copy
            }
        };
        if let Some(link) = clip.link {
            self.join(no, row, link);
        }
        let clip = Arc::new(clip);
        *self.slot(no) = Some(Slot { clip, row });
        no
    }

    pub fn take(&mut self, no: ClipNo) -> Option<Clip> {
        self.out(no).map(Arc::unwrap_or_clone)
    }

    fn out(&mut self, no: ClipNo) -> Option<Arc<Clip>> {
        self.held(no)?;
        let Slot { clip, row } = self.slot(no).take()?;
        if let (ClipNo::Copy(_), Some(n)) = (no, number(&clip.id, 'c')) {
            let twins = self.twins.entry(n).or_default();
            twins.retain(|&x| x != no);
            if twins.is_empty() {
                self.twins.remove(&n);
            }
        }
        if let Some(link) = clip.link {
            self.leave(no, row, link);
        }
        Some(clip)
    }

    pub fn edit(&mut self, no: ClipNo) -> Option<ClipMut<'_>> {
        let was = self.get(no)?.link;
        Some(ClipMut {
            table: self,
            no,
            was,
        })
    }

    fn join(&mut self, no: ClipNo, row: RowNo, link: u32) {
        let group = self.links.slot(link).get_or_insert_default();
        group.clips.push(no);
        if let Some(r) = group.rows.iter_mut().find(|r| r.0 == row) {
            r.1 += 1;
            return;
        }
        for &(other, _) in &group.rows {
            *self.shared.entry(pair(row, other)).or_default() += 1;
        }
        group.rows.push((row, 1));
    }

    fn leave(&mut self, no: ClipNo, row: RowNo, link: u32) {
        let held = self.links.slot(link);
        let group = held.as_mut().expect("a linked clip is in its group");
        group.clips.retain(|&x| x != no);
        let at = (group.rows.iter()).position(|r| r.0 == row);
        let at = at.expect("a group knows the rows of its clips");
        group.rows[at].1 -= 1;
        if group.rows[at].1 == 0 {
            group.rows.remove(at);
            for &(other, _) in &group.rows {
                let pair = pair(row, other);
                let count = self.shared.get_mut(&pair);
                let count = count.expect("two rows of a group share it");
                *count -= 1;
                if *count == 0 {
                    self.shared.remove(&pair);
                }
            }
        }
        if group.clips.is_empty() {
            *held = None;
        }
    }
}

fn pair(a: RowNo, b: RowNo) -> (RowNo, RowNo) {
    (a.min(b), a.max(b))
}

pub struct ClipMut<'a> {
    table: &'a mut ClipTable,
    no: ClipNo,
    was: Option<u32>,
}

const HELD: &str = "a track holds only clips of its table";

impl Deref for ClipMut<'_> {
    type Target = Clip;

    fn deref(&self) -> &Clip {
        self.table.get(self.no).expect(HELD)
    }
}

impl DerefMut for ClipMut<'_> {
    fn deref_mut(&mut self) -> &mut Clip {
        let slot = self.table.slot(self.no).as_mut();
        Arc::make_mut(&mut slot.expect(HELD).clip)
    }
}

impl Drop for ClipMut<'_> {
    fn drop(&mut self) {
        let Some(Slot { clip, row }) = self.table.held(self.no) else {
            return;
        };
        debug_assert!(match self.no {
            ClipNo::Own(n) => number(&clip.id, 'c') == Some(n),
            ClipNo::Copy(_) => true,
        });
        let (now, row) = (clip.link, *row);
        if now == self.was {
            return;
        }
        if let Some(link) = self.was {
            self.table.leave(self.no, row, link);
        }
        if let Some(link) = now {
            self.table.join(self.no, row, link);
        }
    }
}
