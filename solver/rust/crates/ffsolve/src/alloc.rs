//! A counting global allocator: the Rust side of C#'s
//! `GC.GetAllocatedBytesForCurrentThread()`, which `bench <level>` reports.
//!
//! The `ffsolve-rs` binary installs [`CountingAlloc`] as its global allocator
//! (main.rs). It wraps the system allocator and adds each allocation's size to
//! a per-thread counter - one thread-local add per allocation, with no atomics,
//! so it costs nothing measurable even in a search (whose steady state does not
//! allocate). `realloc` counts the new size, as a fresh .NET array would.
//! Frees are not subtracted: like the .NET counter, this is bytes allocated,
//! not bytes live. In a process without it (the unit tests) the counter stays 0.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    // const-initialised and without a destructor: plain TLS, never "destroyed",
    // and touching it never allocates.
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

#[inline(always)]
fn count(bytes: usize) {
    let _ = ALLOCATED.try_with(|a| a.set(a.get().wrapping_add(bytes as u64)));
}

/// Bytes allocated on this thread so far (0 unless [`CountingAlloc`] is the
/// global allocator).
pub fn allocated_bytes_for_current_thread() -> u64 {
    ALLOCATED.try_with(Cell::get).unwrap_or(0)
}

/// The system allocator plus a per-thread byte counter.
#[derive(Debug)]
pub struct CountingAlloc;

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s guarantees carry over; the counter has no effect on
// the returned memory.
unsafe impl GlobalAlloc for CountingAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: forwarded unchanged (see the impl's safety comment).
        unsafe { System.alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: forwarded unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(ptr, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: forwarded unchanged.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
