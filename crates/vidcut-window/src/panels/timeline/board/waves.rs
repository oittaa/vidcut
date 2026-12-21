use std::ops::Range;
use std::sync::{Arc, Weak};

use bytemuck::{Pod, Zeroable};
use vidcut_base::lru::Uncapped;
use vidcut_project::waveform::Waveform;

use super::gpu::{Gpu, Store};

const MOST: u64 = 512 << 20;
const FIRST: u64 = 8 << 20;
const PER_FRAME: usize = 32 << 20;
const COARSEST: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    wave: usize,
    stream: u32,
    channels: Vec<u32>,
}

#[derive(Debug)]
struct Lane {
    _wave: Weak<Waveform>,
    spot: u32,
    words: Range<u32>,
    coarse: u32,
    seen: u64,
}

#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub(in crate::panels::timeline) struct Spot {
    at: u32,
    len: u32,
    coarse: u32,
    spare: u32,
}

#[derive(Debug, Default)]
struct Room {
    free: Vec<Range<u32>>,
}

impl Room {
    fn take(&mut self, len: u32) -> Option<Range<u32>> {
        let k = self.free.iter().position(|r| r.end - r.start >= len)?;
        let at = self.free[k].start;
        self.free[k].start += len;
        if self.free[k].is_empty() {
            self.free.remove(k);
        }
        Some(at..at + len)
    }

    fn give(&mut self, back: Range<u32>) {
        if back.is_empty() {
            return;
        }
        let k = self.free.partition_point(|r| r.start < back.start);
        self.free.insert(k, back);
        if self.free.get(k + 1).map(|r| r.start) == Some(self.free[k].end) {
            self.free[k].end = self.free.remove(k + 1).end;
        }
        if k > 0 && self.free[k - 1].end == self.free[k].start {
            self.free[k - 1].end = self.free.remove(k).end;
        }
    }
}

pub(in crate::panels::timeline) struct Waves {
    pub(in crate::panels::timeline) words: Store<u32>,
    pub(in crate::panels::timeline) spots: Store<Spot>,
    table: Vec<Spot>,
    unused: Vec<u32>,
    lanes: Uncapped<Key, Lane>,
    room: Room,
    most: u64,
    pass: u64,
    sent: usize,
    full: bool,
    marking: Option<u64>,
    pub(in crate::panels::timeline) moved: u64,
    pub(in crate::panels::timeline) late: bool,
}

impl Waves {
    pub(in crate::panels::timeline) fn new(gpu: &Gpu) -> Self {
        let most = MOST
            .min(gpu.device.limits().max_storage_buffer_binding_size)
            .min(gpu.device.limits().max_buffer_size);
        Self {
            words: Store::new(gpu, "timeline waveforms"),
            spots: Store::new(gpu, "timeline waveform places"),
            table: Vec::new(),
            unused: Vec::new(),
            lanes: Uncapped::new(),
            room: Room::default(),
            most,
            pass: 1,
            sent: 0,
            full: false,
            marking: None,
            moved: 0,
            late: false,
        }
    }

    pub(in crate::panels::timeline) fn begin(&mut self) {
        self.pass += 1;
        let more = self.sent >= PER_FRAME;
        self.sent = 0;
        self.late = false;
        let full = std::mem::take(&mut self.full);
        if let Some(marked) = self.marking.take() {
            let old = self.lanes.iter().take_while(|(_, x)| x.seen < marked);
            let old: Vec<Key> = old.map(|(key, _)| key.clone()).collect();
            old.iter().for_each(|key| self.drop_lane(key));
            self.moved += u64::from(more || !old.is_empty());
        } else if full {
            self.marking = Some(self.pass);
            self.moved += 1;
        }
    }

    pub(in crate::panels::timeline) fn unsettled(&self) -> bool {
        self.late || self.full
    }

    pub(in crate::panels::timeline) fn coarse(&self, spot: u32) -> bool {
        self.table[spot as usize].coarse > 0
    }

    pub(in crate::panels::timeline) fn want(
        &mut self,
        gpu: &Gpu,
        wave: &Arc<Waveform>,
        stream: u32,
        channels: &[u32],
    ) -> Option<u32> {
        let key = Key {
            wave: Arc::as_ptr(wave) as usize,
            stream,
            channels: channels.to_vec(),
        };
        let pass = self.pass;
        if let Some(lane) = self.lanes.get_mut(&key) {
            lane.seen = pass;
            let (spot, coarse) = (lane.spot, lane.coarse);
            if coarse == 0 {
                return Some(spot);
            }
            if self.sent >= PER_FRAME {
                self.full = true;
                return Some(spot);
            }
            let source = wave.sources.get(stream as usize)?;
            let words = source.packed_size(0).div_ceil(4) as u32 + 1;
            let Some(at) = self.space(gpu, words) else {
                return Some(spot);
            };
            self.drop_lane(&key);
            return Some(self.put(gpu, key, wave, at, 0));
        }
        let source = wave.sources.get(stream as usize)?;
        if self.sent >= PER_FRAME {
            self.late = true;
            return None;
        }
        for coarse in 0..=COARSEST {
            let words = source.packed_size(coarse).div_ceil(4) as u32 + 1;
            if let Some(at) = self.space(gpu, words) {
                return Some(self.put(gpu, key, wave, at, coarse));
            }
        }
        None
    }

    fn put(
        &mut self,
        gpu: &Gpu,
        key: Key,
        wave: &Arc<Waveform>,
        words: Range<u32>,
        coarse: u32,
    ) -> u32 {
        let packed = wave.sources[key.stream as usize].packed(&key.channels, coarse);
        let mut bytes = packed.bytes;
        self.sent += bytes.len();
        bytes.resize(words.len() * 4, 0);
        self.words
            .write_bytes(gpu, u64::from(words.start) * 4, &bytes);
        let place = Spot {
            at: words.start * 4,
            len: packed.len,
            coarse: packed.coarse,
            spare: 0,
        };
        let spot = match self.unused.pop() {
            Some(spot) => {
                self.table[spot as usize] = place;
                spot
            }
            None => {
                self.table.push(place);
                self.table.len() as u32 - 1
            }
        };
        let at = spot as usize;
        self.spots.write(gpu, &self.table, at..at + 1);
        let lane = Lane {
            _wave: Arc::downgrade(wave),
            spot,
            words,
            coarse,
            seen: self.pass,
        };
        self.lanes.insert(key, lane);
        spot
    }

    fn space(&mut self, gpu: &Gpu, words: u32) -> Option<Range<u32>> {
        if let Some(at) = self.room.take(words) {
            return Some(at);
        }
        let had = self.words.capacity();
        let more = had.max(u64::from(words) * 4).max(FIRST);
        let size = (had + more).min(self.most);
        if had < size {
            self.words.grow(gpu, size);
            self.room.give((had / 4) as u32..(size / 4) as u32);
        }
        let at = self.room.take(words);
        self.full |= at.is_none();
        at
    }

    fn drop_lane(&mut self, key: &Key) {
        if let Some((_, lane)) = self.lanes.remove(key) {
            self.room.give(lane.words);
            self.unused.push(lane.spot);
        }
    }
}
