//! Port of `BucketQueue.cs`: the open list.

const MAX_PRIORITY: u32 = 1 << 24;

// Each bucket is a FIFO of fixed 4 KB blocks, recycled through a pool as buckets
// drain, so a long search allocates almost nothing after its first few buckets.
const BLOCK_SHIFT: u32 = 10;
const BLOCK_SIZE: usize = 1 << BLOCK_SHIFT;

type Block<T> = Box<[T; BLOCK_SIZE]>;

/// The open list shared by every A*-style search here: one FIFO bucket per
/// integer priority, always popping from the lowest non-empty bucket (solver/docs/013).
///
/// A push below the cursor pulls the cursor back (above weight 1 children can
/// land in buckets already passed). At weight 1 nothing is pushed below the
/// cursor and each bucket drains front to back.
///
/// Items are `u32` by default (C# `int`; the searches push state indices); the
/// A* solver pushes a small record instead (`solver::Open`, solver/docs/047).
/// Priorities are `i32` and must lie in `0..2^24`.
pub struct BucketQueue<T: Copy + Default = u32> {
    buckets: Vec<Bucket<T>>,
    pool: Vec<Block<T>>,
    blocks: usize,
    current: usize,
}

impl<T: Copy + Default> Default for BucketQueue<T> {
    fn default() -> Self {
        BucketQueue { buckets: Vec::new(), pool: Vec::new(), blocks: 0, current: 0 }
    }
}

struct Bucket<T> {
    blocks: Vec<Option<Block<T>>>,
    /// entries already popped
    head: usize,
    /// entries pushed
    count: usize,
}

impl<T> Default for Bucket<T> {
    fn default() -> Self {
        Bucket { blocks: Vec::new(), head: 0, count: 0 }
    }
}

impl BucketQueue {
    pub fn new() -> BucketQueue {
        BucketQueue::default()
    }
}

impl<T: Copy + Default> BucketQueue<T> {
    /// An empty queue of `T` items.
    pub fn of() -> BucketQueue<T> {
        BucketQueue::default()
    }

    pub fn clear(&mut self) {
        for i in 0..self.buckets.len() {
            Self::release(&mut self.pool, &mut self.buckets[i]);
        }

        self.current = 0;
    }

    /// Panics (C# `InvalidOperationException`) on a priority outside `0..2^24`.
    pub fn push(&mut self, item: T, priority: i32) {
        if priority as u32 >= MAX_PRIORITY {
            panic!("open-list priority {priority} is out of range - an unreachable estimate reached the queue");
        }

        let priority = priority as usize;
        if priority >= self.buckets.len() {
            self.grow(priority);
        }

        let bucket = &mut self.buckets[priority];
        let slot = bucket.count & (BLOCK_SIZE - 1);
        if slot == 0 {
            let block = match self.pool.pop() {
                Some(block) => block,
                None => {
                    self.blocks += 1;
                    new_block()
                }
            };
            bucket.blocks.push(Some(block));
        }

        let last = bucket.blocks.len() - 1;
        bucket.blocks[last].as_mut().expect("the tail block is live")[slot] = item;
        bucket.count += 1;
        if priority < self.current {
            self.current = priority;
        }
    }

    /// C# `TryPop(out item, out priority)`: the oldest item of the lowest bucket.
    pub fn try_pop(&mut self) -> Option<(T, i32)> {
        while self.current < self.buckets.len() && self.buckets[self.current].head >= self.buckets[self.current].count {
            // Nothing will be popped from it again unless something is pushed
            // into it, so give the storage back.
            Self::release(&mut self.pool, &mut self.buckets[self.current]);
            self.current += 1;
        }

        if self.current >= self.buckets.len() {
            return None;
        }

        let priority = self.current;
        let item = Self::take(&mut self.pool, &mut self.buckets[priority]);
        Some((item, priority as i32))
    }

    /// C# `TryPopFrom`: the next item of `priority`'s bucket, only while it is the current one.
    pub fn try_pop_from(&mut self, priority: i32) -> Option<T> {
        let p = priority as usize;
        if priority >= 0 && self.current == p && p < self.buckets.len() && self.buckets[p].head < self.buckets[p].count
        {
            return Some(Self::take(&mut self.pool, &mut self.buckets[p]));
        }

        None
    }

    /// As C# for `u32` items: the item size per entry of every block ever
    /// allocated, plus 16 bytes per bucket.
    pub fn memory_bytes(&self) -> i64 {
        (self.blocks as i64 * BLOCK_SIZE as i64 * size_of::<T>() as i64) + (self.buckets.len() as i64 * 16)
    }

    fn take(pool: &mut Vec<Block<T>>, bucket: &mut Bucket<T>) -> T {
        // Entry i lives in block i >> BLOCK_SHIFT; a block goes back to the pool
        // the moment its last entry is taken, leaving a None behind so later
        // indices stay put.
        let index = bucket.head >> BLOCK_SHIFT;
        let slot = bucket.head & (BLOCK_SIZE - 1);
        let item = bucket.blocks[index].as_ref().expect("a block not yet drained")[slot];
        bucket.head += 1;
        if slot == BLOCK_SIZE - 1 {
            pool.push(bucket.blocks[index].take().expect("a block not yet drained"));
        }

        item
    }

    fn release(pool: &mut Vec<Block<T>>, bucket: &mut Bucket<T>) {
        for block in bucket.blocks.drain(..).flatten() {
            pool.push(block);
        }

        bucket.head = 0;
        bucket.count = 0;
    }

    fn grow(&mut self, priority: usize) {
        let size = (priority + 1).max(64.max(self.buckets.len() * 2));
        self.buckets.resize_with(size, Bucket::default);
    }
}

fn new_block<T: Copy + Default>() -> Block<T> {
    vec![T::default(); BLOCK_SIZE].into_boxed_slice().try_into().unwrap_or_else(|_| unreachable!("BLOCK_SIZE entries"))
}
