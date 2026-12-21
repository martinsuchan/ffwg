//! When the memory guard ends a search.

use ff2solve::memory::{GB, MemoryGuard, MemorySample};
use std::sync::{Arc, Mutex};

/// Memory reserved but not used yet looks like memory paged out. It is only taken for that when
/// RAM is short.
#[test]
fn paging_counts_only_when_ram_is_short() {
    let now = Arc::new(Mutex::new(MemorySample {
        available_physical: 10 * GB,
        total_physical: 32 * GB,
        available_commit: 12 * GB,
        private_bytes: 8 * GB,
        working_set: 8 * GB,
    }));
    let shared = now.clone();
    let guard = MemoryGuard::fixed_with(18 * GB, Box::new(move || *shared.lock().unwrap()));
    assert_eq!(guard.floor(), GB);
    let read = |private_bytes, working_set, available_physical| {
        let mut s = now.lock().unwrap();
        (s.private_bytes, s.working_set) = (private_bytes, working_set);
        s.available_physical = available_physical;
        drop(s);
        guard.expire_reading();
        guard.should_stop()
    };
    // The queues reserve 1 GB they do not use yet; 9 GB are free.
    for _ in 0..3 {
        assert_eq!(read(9 * GB, 8 * GB, 9 * GB), None);
    }
    // RAM gets short, but the gap is the same.
    for _ in 0..3 {
        assert_eq!(read(15 * GB, 14 * GB, 3 * GB / 2), None);
    }
    // Now Windows takes pages away. One reading could be chance, two are not.
    assert_eq!(read(15 * GB, 13 * GB, 3 * GB / 2), None);
    assert_eq!(read(15 * GB, 13 * GB, 3 * GB / 2), Some("paging"));
}
