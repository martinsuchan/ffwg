//! Interned item layouts (solver/docs/047): the A* store keeps each distinct
//! arrangement of the items once, and a state as the layout's id plus the
//! fish. A level has hundreds to tens of thousands of states per layout, so
//! the items' bits, most of a key, are paid once per layout instead of once
//! per state.
//!
//! Shared by the parallel workers: [`LayoutTable::intern`] takes `&self`
//! (64 mutex-guarded index shards; ids from one atomic counter), and
//! [`LayoutTable::get`] reads without a lock. Records sit in chunks that are
//! allocated once and never move, so a record's address is stable from the
//! moment its id is handed out. Ids depend on which worker interns first, so
//! they differ between runs, but equal layouts always get equal ids within
//! one, which is all the store's equality needs.

use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};

use crate::state_store::StateStore;

const SHARDS: usize = 64;
const SHARD_BITS: u32 = 6;
const CHUNK_SHIFT: u32 = 14;
const CHUNK_RECORDS: usize = 1 << CHUNK_SHIFT;
const MAX_CHUNKS: usize = 1 << (32 - CHUNK_SHIFT);

struct Shard {
    /// Open addressing, linear probing: id + 1, 0 = empty.
    slots: Vec<u32>,
    count: usize,
}

pub struct LayoutTable {
    size: usize,
    chunks: Box<[AtomicPtr<u8>]>,
    chunk_lock: Mutex<()>,
    shards: Box<[Mutex<Shard>]>,
    next: AtomicU32,
    slot_bytes: AtomicUsize,
    allocated: AtomicUsize,
}

// SAFETY: the raw chunk pointers are owned by the table, written once under
// `chunk_lock` before any id in them is published, and freed only in Drop.
unsafe impl Send for LayoutTable {}
unsafe impl Sync for LayoutTable {}

impl LayoutTable {
    /// A table of `size`-byte layouts.
    pub fn new(size: usize) -> LayoutTable {
        LayoutTable {
            size,
            chunks: (0..MAX_CHUNKS).map(|_| AtomicPtr::new(std::ptr::null_mut())).collect(),
            chunk_lock: Mutex::new(()),
            shards: (0..SHARDS).map(|_| Mutex::new(Shard { slots: vec![0; 64], count: 0 })).collect(),
            next: AtomicU32::new(0),
            slot_bytes: AtomicUsize::new(SHARDS * 64 * 4),
            allocated: AtomicUsize::new(0),
        }
    }

    pub fn len(&self) -> usize {
        self.next.load(Ordering::Relaxed) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes held: the record chunks and the index.
    pub fn memory_bytes(&self) -> i64 {
        let chunks = self.allocated.load(Ordering::Relaxed);
        (chunks * CHUNK_RECORDS * self.size + self.slot_bytes.load(Ordering::Relaxed)) as i64
    }

    /// Forgets every layout (between solves; `&mut`: no worker is running).
    pub fn clear(&mut self) {
        for shard in self.shards.iter_mut() {
            let shard = shard.get_mut().expect("an unpoisoned shard");
            shard.slots.clear();
            shard.slots.resize(64, 0);
            shard.count = 0;
        }

        *self.next.get_mut() = 0;
        *self.slot_bytes.get_mut() = SHARDS * 64 * 4;
    }

    /// The layout's id, adding it if it is new.
    pub fn intern(&self, layout: &[u8]) -> u32 {
        debug_assert_eq!(layout.len(), self.size);
        let hash = StateStore::hash(layout) as usize;
        let mut shard = self.shards[hash & (SHARDS - 1)].lock().expect("an unpoisoned shard");
        let mut mask = shard.slots.len() - 1;
        let mut i = (hash >> SHARD_BITS) & mask;
        loop {
            let slot = shard.slots[i];
            if slot == 0 {
                break;
            }

            if self.get(slot - 1) == layout {
                return slot - 1;
            }

            i = (i + 1) & mask;
        }

        let id = self.next.fetch_add(1, Ordering::Relaxed);
        assert!(id < u32::MAX - 1, "more than 2^32 item layouts");
        let record = self.record(id);
        // SAFETY: `record` is this id's own `size` bytes in a live chunk, and
        // nobody reads them before the id is published (below, under the lock,
        // or through a key that crosses a thread join).
        unsafe { std::ptr::copy_nonoverlapping(layout.as_ptr(), record, self.size) };
        shard.slots[i] = id + 1;
        shard.count += 1;

        if shard.count * 4 > shard.slots.len() * 3 {
            let old = std::mem::take(&mut shard.slots);
            let mut slots = vec![0u32; old.len() * 2];
            mask = slots.len() - 1;
            for &s in old.iter().filter(|&&s| s != 0) {
                let mut j = (StateStore::hash(self.get(s - 1)) as usize >> SHARD_BITS) & mask;
                while slots[j] != 0 {
                    j = (j + 1) & mask;
                }

                slots[j] = s;
            }

            self.slot_bytes.fetch_add(old.len() * 4, Ordering::Relaxed);
            shard.slots = slots;
        }

        id
    }

    /// The layout of `id`, an id this table handed out.
    #[inline]
    pub fn get(&self, id: u32) -> &[u8] {
        let chunk = self.chunks[(id >> CHUNK_SHIFT) as usize].load(Ordering::Acquire);
        debug_assert!(!chunk.is_null());
        // SAFETY: the id was handed out, so its chunk exists and its record
        // was written before the id became visible to this thread.
        unsafe { std::slice::from_raw_parts(chunk.add((id as usize & (CHUNK_RECORDS - 1)) * self.size), self.size) }
    }

    /// Where `id`'s record goes, allocating its chunk if needed.
    fn record(&self, id: u32) -> *mut u8 {
        let c = (id >> CHUNK_SHIFT) as usize;
        let mut chunk = self.chunks[c].load(Ordering::Acquire);
        if chunk.is_null() {
            let _guard = self.chunk_lock.lock().expect("an unpoisoned chunk lock");
            chunk = self.chunks[c].load(Ordering::Acquire);
            if chunk.is_null() {
                let block = vec![0u8; CHUNK_RECORDS * self.size.max(1)].into_boxed_slice();
                chunk = Box::into_raw(block) as *mut u8;
                self.chunks[c].store(chunk, Ordering::Release);
                self.allocated.fetch_add(1, Ordering::Relaxed);
            }
        }

        // SAFETY: within the chunk's CHUNK_RECORDS * size bytes.
        unsafe { chunk.add((id as usize & (CHUNK_RECORDS - 1)) * self.size) }
    }
}

impl Drop for LayoutTable {
    fn drop(&mut self) {
        let bytes = CHUNK_RECORDS * self.size.max(1);
        for chunk in self.chunks.iter_mut() {
            let p = *chunk.get_mut();
            if !p.is_null() {
                // SAFETY: allocated in `record` as a boxed slice of `bytes`.
                drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, bytes)) });
            }
        }
    }
}
