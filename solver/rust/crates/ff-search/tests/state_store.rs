//! Wave 2a checks of the search's containers (not a C# test file): StateStore
//! (find-or-add, fields, growth, a refusing growth gate, clear, hash),
//! BucketQueue order and accounting, StateSet with sleep sets, StateKeyEdit,
//! GrowthEstimate.

use std::sync::{Arc, Mutex};

use ff_search::bucket_queue::BucketQueue;
use ff_search::growth_estimate::GrowthEstimate;
use ff_search::memory_guard::MemoryGuard;
use ff_search::memory_status::{MemorySample, MemoryStatus};
use ff_search::state_key_edit::StateKeyEdit;
use ff_search::state_set::StateSet;
use ff_search::state_store::StateStore;
use ff_search::thread_clock::ThreadClock;
use ff_testkit::{Trial, XorShift, case, run};

fn key4(i: i32) -> [u8; 4] {
    i.to_le_bytes()
}

fn main() {
    let trials: Vec<Trial> = vec![
        case("StateStore::find_or_add_and_fields_survive_growth", find_or_add_and_fields),
        case("StateStore::key_sizes_compare_exactly", key_sizes_compare_exactly),
        case("StateStore::refused_growth_runs_on_with_longer_chains", refused_growth),
        case("StateStore::clear_keeps_capacity_and_forgets_keys", clear_small_and_large),
        case("StateStore::memory_bytes_counts_capacity", memory_bytes),
        case("StateStore::hash_is_pinned", hash_pinned),
        case("StateStore::is_send_and_sync", || {
            fn check<T: Send + Sync>() {}
            check::<StateStore>();
            check::<ff_search::state_key_codec::StateKeyCodec>();
            check::<ff_search::memory_guard::MemoryGuard>();
            check::<ff_search::memory_guard::Lease>();
        }),
        case("BucketQueue::fifo_per_bucket_lowest_first", bucket_fifo),
        case("BucketQueue::push_below_cursor_pulls_it_back", bucket_pull_back),
        case("BucketQueue::try_pop_from_only_the_current_bucket", bucket_pop_from),
        case("BucketQueue::blocks_are_recycled", bucket_recycles),
        case("BucketQueue::rejects_out_of_range_priorities", || {
            for bad in [-1, 1 << 24] {
                let r = std::panic::catch_unwind(|| BucketQueue::new().push(0, bad));
                assert!(r.is_err(), "priority {bad}");
            }
        }),
        case("StateSet::improves_and_tracks_sleep_sets", state_set_sleep),
        case("StateSet::grows_and_keeps_offsets", state_set_grow),
        case("StateKeyEdit::placement_round_trip", || {
            let mut key = [0u8, 0, 0, 0, 0b0110, 7, 7, 7, 7, 7];
            StateKeyEdit::set_placement(&mut key, 0, -3, 300, true);
            assert_eq!((-3, 300, true), StateKeyEdit::get_placement(&key, 0));
            assert_eq!(0b0111, key[4], "other flag bits kept");
            StateKeyEdit::set_placement(&mut key, 0, -1000, -1000, false);
            assert_eq!((-1000, -1000, false), StateKeyEdit::get_placement(&key, 0));
            assert_eq!(0b0110, key[4]);
            assert_eq!([7u8; 5], key[5..], "the next slot is untouched");
        }),
        case("GrowthEstimate::from_marks", || {
            assert_eq!(0.0, GrowthEstimate::from_marks(&[]));
            assert_eq!(0.0, GrowthEstimate::from_marks(&[(10, 100)]));
            // 100 -> 1600 over 4 moves: x2 per move.
            let g = GrowthEstimate::from_marks(&[(10, 100), (12, 400), (14, 1600)]);
            assert!((g - 2.0).abs() < 1e-12, "{g}");
            // Too short a span (3 moves) is no estimate.
            assert_eq!(0.0, GrowthEstimate::from_marks(&[(10, 100), (13, 1600)]));
            // Ratio below 8 back to the first mark is no estimate.
            assert_eq!(0.0, GrowthEstimate::from_marks(&[(10, 100), (20, 700)]));
            // The nearest qualifying mark from the end is used, not the first.
            let g = GrowthEstimate::from_marks(&[(0, 1), (10, 100), (14, 1600)]);
            assert!((g - 2.0).abs() < 1e-12, "{g}");
        }),
        case("MemoryGuardSmoke::lease_gates_the_store", lease_gates_the_store),
        case("MemoryGuardSmoke::gb_and_describe", || {
            const GB: i64 = 1 << 30;
            assert_eq!("0.0 GB", MemoryGuard::gb(0));
            assert_eq!("1.5 GB", MemoryGuard::gb(GB * 3 / 2));
            assert_eq!("0.3 GB", MemoryGuard::gb(GB / 4), "an exact tie rounds away from zero, as .NET");
            assert_eq!("0.4 GB", MemoryGuard::gb(GB * 3 / 8));
            let fake = MemorySample::new(16 * GB, 32 * GB, 40 * GB, GB, GB);
            let guard = MemoryGuard::auto_with(Box::new(move || fake), Box::new(|| 0));
            assert_eq!("auto: budget 13.0 GB, floor 4.0 GB (free now 16.0 GB)", guard.describe());
            let guard = MemoryGuard::max_with(Box::new(move || fake), Box::new(|| 0));
            assert_eq!("max: no budget, floor 1.0 GB, stops on paging (free now 16.0 GB)", guard.describe());
        }),
        case("ThreadClock::counts_this_threads_work", || {
            let start = ThreadClock::now();
            let mut x = 1u64;
            let mut i = 0u64;
            while ThreadClock::now() - start < 200_000 && i < 2_000_000_000 {
                x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
                i += 1;
            }
            assert!(ThreadClock::now() - start >= 200_000, "20 ms of work shows on the thread clock");
        }),
        case("MemoryStatus::sample_is_sane", || {
            let s = MemoryStatus::sample();
            assert!(s.total_physical > 0 && s.available_physical > 0);
            assert!(MemoryStatus::total_physical_bytes() > 0);
            assert!(MemoryStatus::available_physical_bytes() > 0);
        }),
    ];

    run(trials);
}

fn find_or_add_and_fields() {
    let mut store = StateStore::with_buckets(4, 16);
    let n = 40_000; // past two chunks of 16,384 and many bucket doublings
    for i in 0..n {
        let (index, added) = store.find_or_add(&key4(i)).unwrap();
        assert_eq!(i as usize, index);
        assert!(added);
        store.set_parent(index, i - 1);
        store.set_cost(index, (i % 60000) as u16);
        store.set_estimate(index, (i * 7 % 65536) as u16);
        store.set_move_code(index, (i % 251) as u8);
    }

    assert_eq!(n as usize, store.count());
    assert_eq!(65536, store.bucket_count(), "doubled at 16, 32 ... 32768");
    for i in (0..n).rev() {
        let (index, added) = store.find_or_add(&key4(i)).unwrap();
        assert_eq!((i as usize, false), (index, added));
        assert_eq!(key4(i), store.key(index));
        assert_eq!(i - 1, store.parent(index));
        assert_eq!((i % 60000) as u16, store.cost(index));
        assert_eq!((i * 7 % 65536) as u16, store.estimate(index));
        assert_eq!((i % 251) as u8, store.move_code(index));
    }

    // Update in place.
    let (index, _) = store.find_or_add(&key4(123)).unwrap();
    store.set_cost(index, 5);
    let (again, _) = store.find_or_add(&key4(123)).unwrap();
    assert_eq!(5, store.cost(again));
}

fn key_sizes_compare_exactly() {
    // 1..=7 (slice compare), 8..=16 (two overlapping u64 loads), above (slice compare).
    for size in [1usize, 3, 7, 8, 9, 12, 15, 16, 17, 33, 115] {
        let mut store = StateStore::with_buckets(size, 16);
        let mut rng = XorShift::new(size as u64);
        let mut keys = Vec::new();
        for _ in 0..3000 {
            let key: Vec<u8> = (0..size).map(|_| rng.next(0, 4) as u8).collect();
            keys.push(key);
        }

        let mut seen: Vec<Vec<u8>> = Vec::new();
        for key in &keys {
            let (index, added) = store.find_or_add(key).unwrap();
            match seen.iter().position(|k| k == key) {
                Some(at) => assert_eq!((at, false), (index, added), "size {size}"),
                None => {
                    assert_eq!((seen.len(), true), (index, added), "size {size}");
                    seen.push(key.clone());
                }
            }
        }

        // Keys differing only in the first or last byte are distinct.
        let mut a = vec![9u8; size];
        let (ia, _) = store.find_or_add(&a).unwrap();
        a[size - 1] = 10;
        let (ib, added) = store.find_or_add(&a).unwrap();
        assert!(added && ia != ib, "size {size}: last byte");
        if size > 1 {
            a[0] = 10;
            let (_, added) = store.find_or_add(&a).unwrap();
            assert!(added, "size {size}: first byte");
        }
    }

    let r = std::panic::catch_unwind(|| StateStore::new(4).find_or_add(&[1, 2, 3]).map(|_| ()));
    assert!(r.is_err(), "a key of the wrong size panics");
}

/// Port of MemoryGuardTests.StateStore_RefusedGrowth_RunsOnWithLongerChains:
/// a refused doubling leaves the buckets as they are, every state still goes in
/// and is found again, and the gate is asked again only each time the count doubles.
fn refused_growth() {
    let mut store = StateStore::with_buckets(4, 16);
    let asked = Arc::new(Mutex::new(Vec::<i64>::new()));
    let log = Arc::clone(&asked);
    store.set_growth_gate(Some(Box::new(move |bytes| {
        log.lock().unwrap().push(bytes);
        false
    })));

    for i in 0..1024 {
        let (index, added) = store.find_or_add(&key4(i)).unwrap();
        assert_eq!(i as usize, index);
        assert!(added);
    }

    assert_eq!(16, store.bucket_count());
    assert_eq!(1024, store.count());
    assert_eq!(vec![128i64; 6], *asked.lock().unwrap(), "asked at 16, 32 ... 512");

    for i in 0..1024 {
        let (index, added) = store.find_or_add(&key4(i)).unwrap();
        assert_eq!(i as usize, index);
        assert!(!added, "key {i} lost at load factor 64");
    }

    // Cleared, the store offers a doubling at the table's size again.
    store.clear();
    store.set_growth_gate(None);
    for i in 0..100 {
        store.find_or_add(&key4(i)).unwrap();
    }

    assert_eq!(128, store.bucket_count());

    // A gate that allows grows as without one.
    let mut store = StateStore::with_buckets(4, 16);
    store.set_growth_gate(Some(Box::new(|_| true)));
    for i in 0..100 {
        store.find_or_add(&key4(i)).unwrap();
    }
    assert_eq!(128, store.bucket_count());
}

fn clear_small_and_large() {
    // Small clear: few states in a big table zero only their own chains.
    let mut store = StateStore::with_buckets(4, 1024);
    for i in 0..10 {
        store.find_or_add(&key4(i)).unwrap();
    }
    store.clear();
    assert_eq!(0, store.count());
    for i in 0..10 {
        assert_eq!((i as usize, true), store.find_or_add(&key4(i + 100)).unwrap());
    }
    for i in 0..10 {
        assert!(store.find_or_add(&key4(i)).unwrap().1, "key {i} forgotten");
    }

    // Large clear: the whole array.
    let mut store = StateStore::with_buckets(4, 16);
    for i in 0..5000 {
        store.find_or_add(&key4(i)).unwrap();
    }
    let buckets = store.bucket_count();
    let bytes = store.memory_bytes();
    store.clear();
    assert_eq!(buckets, store.bucket_count(), "clear keeps the buckets");
    assert_eq!(bytes, store.memory_bytes(), "and the chunks");
    for i in 0..5000 {
        assert_eq!((i as usize, true), store.find_or_add(&key4(5000 - i)).unwrap());
    }
}

fn memory_bytes() {
    let mut store = StateStore::new(16);
    assert_eq!(4096 * 4, store.memory_bytes(), "buckets only, no chunk yet");
    store.find_or_add(&[0u8; 16]).unwrap();
    assert_eq!(4096 * 4 + 16384 * (4 * 2 + 2 * 2 + 1 + 16), store.memory_bytes());
}

fn hash_pinned() {
    // Values from the C# StateStore.Hash (scratch console, see the wave 2a report).
    for (key, expected) in hash_vectors() {
        assert_eq!(expected, StateStore::hash(&key), "key {key:?}");
    }
}

/// (key, C# hash) pairs; the keys are 0, 1, ..., len-1 for a range of lengths.
fn hash_vectors() -> Vec<(Vec<u8>, u32)> {
    HASHES.iter().enumerate().map(|(len, &h)| ((0..len as u8).collect(), h)).collect()
}

/// C# `StateStore.Hash(new byte[] { 0, 1, ..., n-1 })` for n = 0..=20.
const HASHES: [u32; 21] = include!("data/csharp_hashes.in");

fn bucket_fifo() {
    let mut q = BucketQueue::new();
    let pushes = [(1u32, 5), (2, 3), (3, 5), (4, 3), (5, 9), (6, 3)];
    for (item, p) in pushes {
        q.push(item, p);
    }

    let mut out = Vec::new();
    while let Some(x) = q.try_pop() {
        out.push(x);
    }
    assert_eq!(vec![(2, 3), (4, 3), (6, 3), (1, 5), (3, 5), (5, 9)], out);
    assert_eq!(None, q.try_pop());

    // Thousands in one bucket stay in order across block boundaries.
    for i in 0..5000 {
        q.push(i, 7);
    }
    for i in 0..5000 {
        assert_eq!(Some((i, 7)), q.try_pop());
    }
}

fn bucket_pull_back() {
    let mut q = BucketQueue::new();
    q.push(1, 10);
    q.push(2, 10);
    assert_eq!(Some((1, 10)), q.try_pop());
    q.push(3, 4); // below the cursor (weighted A*)
    assert_eq!(Some((3, 4)), q.try_pop());
    assert_eq!(Some((2, 10)), q.try_pop());
    assert_eq!(None, q.try_pop());

    // A drained bucket pushed into again works from scratch.
    q.push(4, 4);
    q.push(5, 4);
    assert_eq!(Some((4, 4)), q.try_pop());
    assert_eq!(Some((5, 4)), q.try_pop());

    q.push(6, 2);
    q.clear();
    assert_eq!(None, q.try_pop(), "clear empties every bucket");
}

fn bucket_pop_from() {
    let mut q = BucketQueue::new();
    q.push(1, 3);
    q.push(2, 3);
    q.push(3, 4);
    assert_eq!(None, q.try_pop_from(3), "the cursor is not on 3 before a pop");
    assert_eq!(Some((1, 3)), q.try_pop());
    assert_eq!(None, q.try_pop_from(4), "not the current bucket");
    assert_eq!(Some(2), q.try_pop_from(3));
    assert_eq!(None, q.try_pop_from(3), "drained");
    assert_eq!(None, q.try_pop_from(-1));
    assert_eq!(Some((3, 4)), q.try_pop());
}

fn bucket_recycles() {
    let mut q = BucketQueue::new();
    assert_eq!(0, q.memory_bytes());
    q.push(0, 0);
    assert_eq!(4096 + 64 * 16, q.memory_bytes(), "one block, 64 buckets");

    // Fill and drain bucket after bucket: blocks go back to the pool.
    for p in 1..50 {
        for i in 0..3000 {
            q.push(i, p);
        }
        if p == 1 {
            assert_eq!(Some((0, 0)), q.try_pop());
        }
        for i in 0..3000 {
            assert_eq!(Some((i, p)), q.try_pop());
        }
    }

    // 3000 entries need 3 blocks; with the first bucket's block recycled, at
    // most 4 were ever allocated.
    assert!(q.memory_bytes() <= 4 * 4096 + 64 * 16, "{}", q.memory_bytes());
    q.push(1, 100);
    assert_eq!(128 * 16, q.memory_bytes() % 4096, "buckets doubled to 128");
}

fn state_set_sleep() {
    let mut set = StateSet::with_capacity(3, 4);
    assert!(set.try_improve(&[1, 2, 3], 10));
    assert!(!set.try_improve(&[1, 2, 3], 10), "same cost, no sleep set");
    assert!(!set.try_improve(&[1, 2, 3], 11));
    assert!(set.try_improve(&[1, 2, 3], 9), "cheaper");
    assert_eq!(9, set.cost_at(0));

    let r = set.try_improve_sleep(&[4, 5, 6], 5, 0b1110);
    assert!(r.expand);
    assert_eq!((3, 0b1110), (r.key_offset, r.expanded_sleep));
    let r = set.try_improve_sleep(&[4, 5, 6], 5, 0b1110);
    assert!(!r.expand, "same cost, same sleep set");
    let r = set.try_improve_sleep(&[4, 5, 6], 5, 0b0111);
    assert!(r.expand, "permits move 3: expand again");
    assert_eq!(0b0110, r.expanded_sleep);
    let r = set.try_improve_sleep(&[4, 5, 6], 6, 0);
    assert!(!r.expand, "dearer");
    assert_eq!(0, r.expanded_sleep, "still reports the intersection");
    assert_eq!(&[4, 5, 6], set.key_at(3));
    assert_eq!(2, set.count());
}

fn state_set_grow() {
    let mut set = StateSet::with_capacity(4, 4);
    for i in 0..1000 {
        let (expand, offset) = set.try_improve_at(&key4(i), i);
        assert!(expand);
        assert_eq!(i as usize * 4, offset);
    }
    assert_eq!(1000, set.count());
    assert_eq!(1024 * 4 + 1024 * 20 + 4096, set.memory_bytes(), "4-byte buckets, 20-byte entries, keys");
    for i in 0..1000 {
        assert_eq!((false, i as usize * 4), set.try_improve_at(&key4(i), i));
        assert_eq!(i, set.cost_at(i as usize * 4));
    }
    set.clear();
    assert_eq!(0, set.count());
    assert!(set.try_improve(&key4(5), 0));
}

/// A lease's growth gate on a store: the store asks the guard before each
/// doubling, the guard takes a fresh reading and counts the new array.
fn lease_gates_the_store() {
    const GB: i64 = 1 << 30;
    let available = Arc::new(Mutex::new(16 * GB));
    let samples = Arc::new(Mutex::new(0));
    let (a, n) = (Arc::clone(&available), Arc::clone(&samples));
    let guard = MemoryGuard::max_with(
        Box::new(move || {
            *n.lock().unwrap() += 1;
            MemorySample::new(*a.lock().unwrap(), 32 * GB, 40 * GB, GB, GB)
        }),
        Box::new(|| 0),
    );
    assert_eq!(1, *samples.lock().unwrap(), "one reading at creation");
    let lease = guard.register();
    let mut store = StateStore::with_buckets(4, 16);
    store.set_growth_gate(Some(lease.growth_gate()));
    for i in 0..65 {
        store.find_or_add(&key4(i)).unwrap();
    }
    assert_eq!(128, store.bucket_count());
    assert_eq!(1 + 3, *samples.lock().unwrap(), "asked at 16, 32, 64 (the 65th state)");

    // The floor is 1 GB (max(1 GB, 3 % of 32 GB)); 1 GB + 1023 bytes free
    // cannot take the next 1024-byte array.
    *available.lock().unwrap() = GB + 1023;
    for i in 65..200 {
        store.find_or_add(&key4(i)).unwrap();
    }
    assert_eq!(128, store.bucket_count(), "refused at 128");
    assert_eq!(None, lease.should_stop(0), "the reading is reused within 200 ms");
    drop(lease);
    assert_eq!(2, Arc::strong_count(&guard), "the lease is gone; the gate still holds the guard");
    store.set_growth_gate(None);
    assert_eq!(1, Arc::strong_count(&guard));
}
