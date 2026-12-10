//! Port of `StateStore.cs`: the solver's visited set and node store in one.

use std::collections::TryReserveError;
use std::fmt;

const SHIFT: u32 = 14; // 16,384 states per chunk
const CHUNK_SIZE: usize = 1 << SHIFT;
const MASK: usize = CHUNK_SIZE - 1;

// C#: past 2^30 slots the doubled array would exceed .NET's array length limit.
const MAX_BUCKETS: usize = 1 << 30;

/// An allocation the store needed failed (C# `OutOfMemoryException`, which the
/// solver catches and reports as status `out of memory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfMemory;

impl fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("out of memory")
    }
}

impl std::error::Error for OutOfMemory {}

impl From<TryReserveError> for OutOfMemory {
    fn from(_: TryReserveError) -> OutOfMemory {
        OutOfMemory
    }
}

/// Asked before the bucket array doubles, with the bytes the new array takes
/// (C# `Func<long, bool>`). `Send + Sync` so the store can be shared read-only
/// with the parallel workers.
pub type GrowthGate = Box<dyn FnMut(i64) -> bool + Send + Sync>;

/// The solver's visited set and node store in one: each distinct state is one
/// index, holding its key, its best known cost and how it was reached (review P1).
///
/// - one index serves as the node too: no key offset (it is `index * key_size`),
///   no stored hash (recomputed from the key when the buckets grow), cost and
///   estimate in 16 bits each, the move as a symbol index;
/// - storage is **chunked** (16,384 states, structure of arrays): growing
///   allocates one more chunk and copies nothing. Only the bucket array (4 bytes
///   a slot) is reallocated and rehashed when it doubles.
///
/// Comparison is on the full key: collisions only ever cost a comparison.
///
/// Reads take `&self` (the parallel expansion's phase 1 reads keys, costs and
/// moves from several threads); `find_or_add` and the setters take `&mut self`.
/// Allocations are fallible (`try_reserve`): `find_or_add` returns
/// [`OutOfMemory`] where C# would throw.
pub struct StateStore {
    key_size: usize,

    /// 1-based chain link into the same index space, 0 = end
    next: Vec<Box<[u32; CHUNK_SIZE]>>,
    parent: Vec<Box<[i32; CHUNK_SIZE]>>,
    cost: Vec<Box<[u16; CHUNK_SIZE]>>,
    estimate: Vec<Box<[u16; CHUNK_SIZE]>>,
    moves: Vec<Box<[u8; CHUNK_SIZE]>>,
    /// CHUNK_SIZE * key_size bytes each
    keys: Vec<Box<[u8]>>,

    /// 1-based index of the first state in each chain, 0 = empty
    buckets: Box<[u32]>,
    mask: usize,
    count: usize,
    /// count at which the buckets are next offered a doubling
    next_grow_at: usize,

    growth_gate: Option<GrowthGate>,
}

impl StateStore {
    /// C# `new StateStore(keySize)`: 4,096 buckets.
    pub fn new(key_size: usize) -> StateStore {
        StateStore::with_buckets(key_size, 1 << 12)
    }

    /// `initial_buckets` must be a power of two.
    pub fn with_buckets(key_size: usize, initial_buckets: usize) -> StateStore {
        StateStore {
            key_size,
            next: Vec::new(),
            parent: Vec::new(),
            cost: Vec::new(),
            estimate: Vec::new(),
            moves: Vec::new(),
            keys: Vec::new(),
            buckets: vec![0u32; initial_buckets].into_boxed_slice(),
            mask: initial_buckets.wrapping_sub(1),
            count: 0,
            next_grow_at: initial_buckets,
            growth_gate: None,
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn key_size(&self) -> usize {
        self.key_size
    }

    /// Asked before the bucket array doubles, with the bytes the new array takes
    /// (the old one is still held while it is filled). None always grows. On
    /// false the table stays as it is and keeps filling at a load factor above
    /// one, and the gate is asked again only once the count doubles again
    /// (`Lease::can_grow`, solver/docs/041).
    pub fn set_growth_gate(&mut self, gate: Option<GrowthGate>) {
        self.growth_gate = gate;
    }

    pub fn has_growth_gate(&self) -> bool {
        self.growth_gate.is_some()
    }

    /// Bucket slots; below [`count`](Self::count) once a growth gate has refused a doubling.
    pub fn bucket_count(&self) -> usize {
        self.buckets.len()
    }

    pub fn clear(&mut self) {
        // A nearly empty table zeroes just the chains it used instead of the
        // whole array (the window optimiser clears one store per window).
        if self.count < self.buckets.len() >> 4 {
            for i in 0..self.count {
                let b = Self::hash(self.key(i)) as usize & self.mask;
                self.buckets[b] = 0;
            }
        } else {
            self.buckets.fill(0);
        }

        self.count = 0;
        self.next_grow_at = self.buckets.len();
    }

    /// The index of `key`, adding it if it is new (its fields are then the
    /// caller's to set): `(index, added)`. Panics if the key has the wrong size.
    pub fn find_or_add(&mut self, key: &[u8]) -> Result<(usize, bool), OutOfMemory> {
        self.find_or_add_hashed(key, Self::hash(key))
    }

    /// As [`find_or_add`](Self::find_or_add), with the key's [`hash`](Self::hash)
    /// already computed (in parallel, by the solver's workers).
    pub fn find_or_add_hashed(&mut self, key: &[u8], hash: u32) -> Result<(usize, bool), OutOfMemory> {
        if key.len() != self.key_size {
            panic!("key has the wrong size");
        }

        let mut i = self.buckets[hash as usize & self.mask] as usize;
        while i != 0 {
            // SAFETY: every chain link is a 1-based index below count.
            if unsafe { self.key_equals(key, i - 1) } {
                return Ok((i - 1, false));
            }

            // SAFETY: as above.
            i = unsafe { self.next_unchecked(i - 1) } as usize;
        }

        if self.count >= self.next_grow_at {
            self.try_grow_buckets()?;
        }

        let index = self.count;
        if (index >> SHIFT) >= self.keys.len() {
            self.add_chunk()?;
        }

        let ks = self.key_size;
        let offset = (index & MASK) * ks;
        self.keys[index >> SHIFT][offset..offset + ks].copy_from_slice(key);
        let b = hash as usize & self.mask;
        self.next[index >> SHIFT][index & MASK] = self.buckets[b];
        self.buckets[b] = (index + 1) as u32;
        self.count += 1;

        Ok((index, true))
    }

    #[inline]
    pub fn key(&self, index: usize) -> &[u8] {
        let ks = self.key_size;
        let offset = (index & MASK) * ks;
        &self.keys[index >> SHIFT][offset..offset + ks]
    }

    #[inline]
    pub fn parent(&self, index: usize) -> i32 {
        self.parent[index >> SHIFT][index & MASK]
    }

    #[inline]
    pub fn set_parent(&mut self, index: usize, value: i32) {
        self.parent[index >> SHIFT][index & MASK] = value;
    }

    #[inline]
    pub fn cost(&self, index: usize) -> u16 {
        self.cost[index >> SHIFT][index & MASK]
    }

    #[inline]
    pub fn set_cost(&mut self, index: usize, value: u16) {
        self.cost[index >> SHIFT][index & MASK] = value;
    }

    #[inline]
    pub fn estimate(&self, index: usize) -> u16 {
        self.estimate[index >> SHIFT][index & MASK]
    }

    #[inline]
    pub fn set_estimate(&mut self, index: usize, value: u16) {
        self.estimate[index >> SHIFT][index & MASK] = value;
    }

    /// C# `Move(index)`: the move as a symbol code.
    #[inline]
    pub fn move_code(&self, index: usize) -> u8 {
        self.moves[index >> SHIFT][index & MASK]
    }

    #[inline]
    pub fn set_move_code(&mut self, index: usize, value: u8) {
        self.moves[index >> SHIFT][index & MASK] = value;
    }

    /// Bytes held at current capacity, growth headroom included (exactly C#'s figure).
    pub fn memory_bytes(&self) -> i64 {
        (self.buckets.len() as i64 * 4)
            + (self.keys.len() as i64 * CHUNK_SIZE as i64 * ((4 * 2) + (2 * 2) + 1 + self.key_size as i64))
    }

    /// # Safety
    /// `index < count`.
    #[inline(always)]
    unsafe fn next_unchecked(&self, index: usize) -> u32 {
        debug_assert!(index < self.count);
        // SAFETY: index < count, so its chunk exists; the chunk is CHUNK_SIZE long.
        unsafe { *self.next.get_unchecked(index >> SHIFT).get_unchecked(index & MASK) }
    }

    /// Key comparison. Up to 16 bytes (most levels) it is two overlapping
    /// 8-byte loads per side.
    ///
    /// # Safety
    /// `index < count` and `probe.len() == key_size`.
    #[inline(always)]
    unsafe fn key_equals(&self, probe: &[u8], index: usize) -> bool {
        debug_assert!(index < self.count && probe.len() == self.key_size);
        let size = self.key_size;
        // SAFETY: index < count, so its chunk exists and holds CHUNK_SIZE keys.
        let stored = unsafe { self.keys.get_unchecked(index >> SHIFT).as_ptr().add((index & MASK) * size) };
        let a = probe.as_ptr();
        if (8..=16).contains(&size) {
            // SAFETY: both sides hold `size` >= 8 bytes.
            unsafe {
                return std::ptr::read_unaligned(a as *const u64) == std::ptr::read_unaligned(stored as *const u64)
                    && std::ptr::read_unaligned(a.add(size - 8) as *const u64)
                        == std::ptr::read_unaligned(stored.add(size - 8) as *const u64);
            }
        }

        // SAFETY: as above, `size` bytes.
        probe == unsafe { std::slice::from_raw_parts(stored, size) }
    }

    fn add_chunk(&mut self) -> Result<(), OutOfMemory> {
        let chunks = self.keys.len() + 1;
        self.next.try_reserve(1)?;
        self.parent.try_reserve(1)?;
        self.cost.try_reserve(1)?;
        self.estimate.try_reserve(1)?;
        self.moves.try_reserve(1)?;
        self.keys.try_reserve(1)?;

        let next = zeroed_chunk::<u32>()?;
        let parent = zeroed_chunk::<i32>()?;
        let cost = zeroed_chunk::<u16>()?;
        let estimate = zeroed_chunk::<u16>()?;
        let moves = zeroed_chunk::<u8>()?;
        let keys = zeroed(CHUNK_SIZE * self.key_size)?;
        self.next.push(next);
        self.parent.push(parent);
        self.cost.push(cost);
        self.estimate.push(estimate);
        self.moves.push(moves);
        self.keys.push(keys);
        debug_assert_eq!(self.keys.len(), chunks);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn try_grow_buckets(&mut self) -> Result<(), OutOfMemory> {
        let len = self.buckets.len();
        let allowed = len < MAX_BUCKETS
            && match self.growth_gate.as_mut() {
                None => true,
                Some(gate) => gate(len as i64 * 2 * 4),
            };
        if allowed {
            self.grow_buckets()?;
            self.next_grow_at = self.buckets.len();
        } else {
            self.next_grow_at = (self.next_grow_at as i64 * 2).min(i32::MAX as i64) as usize;
        }

        Ok(())
    }

    fn grow_buckets(&mut self) -> Result<(), OutOfMemory> {
        self.buckets = zeroed::<u32>(self.buckets.len() * 2)?;
        self.mask = self.buckets.len() - 1;

        for i in 0..self.count {
            let b = Self::hash(self.key(i)) as usize & self.mask;
            self.next[i >> SHIFT][i & MASK] = self.buckets[b];
            self.buckets[b] = (i + 1) as u32;
        }

        Ok(())
    }

    /// Eight bytes at a time, finished with MurmurHash3's 64-bit avalanche so the
    /// low bits the buckets use depend on every input bit. Non-negative (C#
    /// returns `int`, masked with `0x7FFFFFFF`).
    pub fn hash(key: &[u8]) -> u32 {
        let length = key.len();
        let mut hash: u64 = 0x9E3779B97F4A7C15u64 ^ length as u64;
        let mut i = 0;
        while i + 8 <= length {
            let word = u64::from_le_bytes(key[i..i + 8].try_into().expect("8 bytes"));
            hash = (hash ^ word.wrapping_mul(0x87C37B91114253D5)).rotate_left(31).wrapping_mul(0x4CF5AD432745937F);
            i += 8;
        }

        if i < length {
            let mut tail: u64 = 0;
            let mut shift = 0;
            while i < length {
                tail |= (key[i] as u64) << shift;
                i += 1;
                shift += 8;
            }

            hash ^= tail.wrapping_mul(0x87C37B91114253D5);
        }

        hash ^= hash >> 33;
        hash = hash.wrapping_mul(0xFF51AFD7ED558CCD);
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(0xC4CEB9FE1A85EC53);
        hash ^= hash >> 33;
        (hash & 0x7FFFFFFF) as u32
    }
}

/// A zeroed boxed slice, or `OutOfMemory` instead of aborting.
fn zeroed<T: Copy + Default>(len: usize) -> Result<Box<[T]>, OutOfMemory> {
    let mut v: Vec<T> = Vec::new();
    v.try_reserve_exact(len)?;
    v.resize(len, T::default());
    Ok(v.into_boxed_slice())
}

fn zeroed_chunk<T: Copy + Default>() -> Result<Box<[T; CHUNK_SIZE]>, OutOfMemory> {
    Ok(zeroed::<T>(CHUNK_SIZE)?.try_into().unwrap_or_else(|_| unreachable!("CHUNK_SIZE entries")))
}
