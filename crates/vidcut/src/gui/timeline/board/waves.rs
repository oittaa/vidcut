use std::ops::Range;
use std::sync::{Arc, Weak};

use bytemuck::{Pod, Zeroable};
use vidcut_av::waveform::Waveform;
use vidcut_core::lru::Uncapped;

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
pub struct Spot {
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

pub struct Waves {
    pub words: Store<u32>,
    pub spots: Store<Spot>,
    table: Vec<Spot>,
    unused: Vec<u32>,
    lanes: Uncapped<Key, Lane>,
    room: Room,
    most: u64,
    pass: u64,
    sent: usize,
    rough: usize,
    pub moved: u64,
    pub late: bool,
}

impl Waves {
    pub fn new(gpu: &Gpu) -> Self {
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
            rough: 0,
            moved: 0,
            late: false,
        }
    }

    pub fn begin(&mut self) {
        self.pass += 1;
        self.sent = 0;
        self.late = false;
    }

    pub fn coarse(&self) -> bool {
        self.rough > 0
    }

    pub fn want(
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
            if coarse == 0 || self.sent >= PER_FRAME {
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
        self.rough += usize::from(lane.coarse > 0);
        self.lanes.insert(key, lane);
        spot
    }

    fn space(&mut self, gpu: &Gpu, words: u32) -> Option<Range<u32>> {
        loop {
            if let Some(at) = self.room.take(words) {
                return Some(at);
            }
            let had = self.words.capacity();
            let least = (had + u64::from(words) * 4).max(FIRST);
            if least <= self.most {
                let size = (had * 2).clamp(least, self.most);
                self.words.grow(gpu, size);
                self.room.give((had / 4) as u32..(size / 4) as u32);
                continue;
            }
            let old = self.lanes.iter().next().map(|(k, l)| (k.clone(), l.seen));
            let (key, _) = old.filter(|(_, seen)| seen + 1 < self.pass)?;
            self.drop_lane(&key);
            self.moved += 1;
            self.late = true;
        }
    }

    fn drop_lane(&mut self, key: &Key) {
        if let Some((_, lane)) = self.lanes.remove(key) {
            self.rough -= usize::from(lane.coarse > 0);
            self.room.give(lane.words);
            self.unused.push(lane.spot);
        }
    }
}
