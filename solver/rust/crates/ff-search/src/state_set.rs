//! Port of `StateSet.cs`: the older chained visited set (key arena + sleep sets).

/// The visited set: maps a state key to the cheapest cost it has been reached at.
/// Keys are copied into one growing arena and the table stores offsets.
///
/// Comparison is on the full key, not a hash, so there are no collisions to
/// reason about: a false "already seen" would silently drop the very path a
/// search is looking for.
pub struct StateSet {
    key_size: usize,
    keys: Vec<u8>,
    key_top: usize,

    /// 1-based index into `entries`, 0 = empty
    buckets: Vec<i32>,
    /// `len()` is the capacity (C#'s array length); the first `count` are live.
    entries: Vec<Entry>,
    count: usize,
    mask: usize,
}

/// Same layout as the C# struct (4 ints + a byte = 20 bytes), so `memory_bytes` matches.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Entry {
    hash_code: i32,
    key_offset: i32,
    cost: i32,
    /// 1-based, 0 = end of chain
    next: i32,
    /// The sleep set this state was last expanded under: moves deliberately not
    /// explored from it. Zero means "everything was explored".
    sleep: u8,
}

/// What [`StateSet::try_improve_sleep`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Improve {
    /// Whether the caller should expand this state.
    pub expand: bool,
    /// Where the key's bytes live ([`StateSet::key_at`]); `keyOffset / keySize` is a dense index.
    pub key_offset: usize,
    /// The sleep set the caller should actually expand under: the intersection
    /// of everything seen for this state so far.
    pub expanded_sleep: u8,
}

impl StateSet {
    /// C# `new StateSet(keySize)`: capacity 4,096.
    pub fn new(key_size: usize) -> StateSet {
        StateSet::with_capacity(key_size, 1 << 12)
    }

    pub fn with_capacity(key_size: usize, initial_capacity: usize) -> StateSet {
        let mut capacity = 1usize;
        while capacity < initial_capacity {
            capacity <<= 1;
        }

        StateSet {
            key_size,
            keys: vec![0; capacity * key_size],
            key_top: 0,
            buckets: vec![0; capacity],
            entries: vec![Entry::default(); capacity],
            count: 0,
            mask: capacity - 1,
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// Bytes held by the table's arrays, at their current capacity (growth headroom included).
    pub fn memory_bytes(&self) -> i64 {
        (self.buckets.len() as i64 * 4)
            + (self.entries.len() as i64 * size_of::<Entry>() as i64)
            + self.keys.len() as i64
    }

    pub fn clear(&mut self) {
        self.buckets.fill(0);
        self.count = 0;
        self.key_top = 0;
    }

    /// Records `key` at `cost` if it is new, or cheaper than the cost it was
    /// previously reached at. Returns whether the caller should expand this state.
    pub fn try_improve(&mut self, key: &[u8], cost: i32) -> bool {
        self.try_improve_sleep(key, cost, 0).expand
    }

    /// As [`try_improve`](Self::try_improve), also returning where the key lives
    /// (C# `TryImprove(key, cost, out keyOffset)`).
    pub fn try_improve_at(&mut self, key: &[u8], cost: i32) -> (bool, usize) {
        let r = self.try_improve_sleep(key, cost, 0);
        (r.expand, r.key_offset)
    }

    /// Where this key's bytes live, so a node can reference them instead of holding a second copy.
    pub fn key_at(&self, offset: usize) -> &[u8] {
        &self.keys[offset..offset + self.key_size]
    }

    /// The cheapest cost recorded for the key stored at `key_offset`.
    pub fn cost_at(&self, key_offset: usize) -> i32 {
        self.entries[key_offset / self.key_size].cost
    }

    /// Sleep-set aware: a state expanded under a sleep set is only partially
    /// expanded, so reaching it again by a path that permits more (a sleep set
    /// missing some of the stored one's bits) is not a duplicate, even at the
    /// same cost. The stored sleep set is intersected on every accepted arrival,
    /// so it only ever shrinks.
    pub fn try_improve_sleep(&mut self, key: &[u8], cost: i32, sleep: u8) -> Improve {
        let hash = Self::hash(key);
        let mut bucket = hash as usize & self.mask;
        let ks = self.key_size;

        let mut i = self.buckets[bucket];
        while i != 0 {
            let e = (i - 1) as usize;
            let entry = self.entries[e];
            let offset = entry.key_offset as usize;
            if entry.hash_code == hash && key == &self.keys[offset..offset + ks] {
                let merged = entry.sleep & sleep;
                let found = Improve { expand: false, key_offset: offset, expanded_sleep: merged };
                if cost < entry.cost {
                    self.entries[e].cost = cost;
                    self.entries[e].sleep = merged;
                    return Improve { expand: true, ..found };
                }

                // Same cost but this path forbids less: the moves the stored
                // expansion skipped still have to be tried.
                if cost == entry.cost && merged != entry.sleep {
                    self.entries[e].sleep = merged;
                    return Improve { expand: true, ..found };
                }

                return found;
            }

            i = entry.next;
        }

        if self.count == self.entries.len() {
            self.grow();
            bucket = hash as usize & self.mask;
        }

        if self.key_top + ks > self.keys.len() {
            let size = (self.keys.len() * 2).max(self.key_top + ks);
            self.keys.resize(size, 0);
        }

        let offset = self.key_top;
        self.keys[offset..offset + ks].copy_from_slice(key);
        self.entries[self.count] =
            Entry { hash_code: hash, key_offset: offset as i32, cost, sleep, next: self.buckets[bucket] };
        self.buckets[bucket] = self.count as i32 + 1;
        self.key_top += ks;
        self.count += 1;
        Improve { expand: true, key_offset: offset, expanded_sleep: sleep }
    }

    fn grow(&mut self) {
        let capacity = self.entries.len() * 2;
        self.entries.resize(capacity, Entry::default());
        self.buckets = vec![0; capacity];
        self.mask = capacity - 1;

        for i in 0..self.count {
            let bucket = self.entries[i].hash_code as usize & self.mask;
            self.entries[i].next = self.buckets[bucket];
            self.buckets[bucket] = i as i32 + 1;
        }
    }

    /// FNV-1a. Cheap, and collisions only cost a comparison - never correctness.
    fn hash(key: &[u8]) -> i32 {
        let mut hash: u32 = 2166136261;
        for &b in key {
            hash = (hash ^ b as u32).wrapping_mul(16777619);
        }

        (hash & 0x7FFFFFFF) as i32
    }
}
