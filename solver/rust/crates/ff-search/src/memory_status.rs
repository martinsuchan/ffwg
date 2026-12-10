//! Port of `MemoryStatus.cs`: one reading of the machine's and this process's memory.

use crate::linux_memory;

/// One reading of the machine's and this process's memory, for
/// [`MemoryGuard`](crate::memory_guard::MemoryGuard) (solver/docs/041). All
/// figures in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemorySample {
    /// Physical memory available now. On Windows free + zeroed + **standby**
    /// pages (the file cache counts as available).
    pub available_physical: i64,
    /// Physical memory installed (or the container limit).
    pub total_physical: i64,
    /// Commit limit minus commit charge (Windows' "available page file").
    pub available_commit: i64,
    /// Everything this process has committed.
    pub private_bytes: i64,
    /// The part of this process resident in RAM; zero where it cannot be read
    /// (then the paging signal is not used).
    pub working_set: i64,
}

impl MemorySample {
    pub fn new(
        available_physical: i64,
        total_physical: i64,
        available_commit: i64,
        private_bytes: i64,
        working_set: i64,
    ) -> MemorySample {
        MemorySample { available_physical, total_physical, available_commit, private_bytes, working_set }
    }
}

/// The figure a fallback reading reports for what it cannot know (2^62 bytes).
///
/// C# falls back to the GC's view (`GC.GetGCMemoryInfo()`) on other systems or
/// when `/proc` cannot be read. Rust has no GC, so the fallback is "unknown":
/// available, total and commit are this large number and private bytes and
/// working set are 0. A guard on such a reading never stops for free RAM,
/// commit, budget or paging (the search then ends only by its other limits or
/// the store's `try_reserve` out-of-memory net). Large enough that no floor or
/// budget is reached, small enough that the guard's sums cannot overflow.
pub const UNKNOWN: i64 = 1 << 62;

/// The machine's physical memory and this process's use of it: on Windows
/// `GlobalMemoryStatusEx` and `K32GetProcessMemoryInfo`, on Linux `/proc` and
/// the cgroup limits ([`linux_memory`]), elsewhere [`UNKNOWN`].
pub struct MemoryStatus;

impl MemoryStatus {
    /// Physical memory free now, in bytes.
    pub fn available_physical_bytes() -> i64 {
        if let Some(status) = win::query() {
            return status.available_physical;
        }

        linux_memory::try_read().map_or(UNKNOWN, |s| s.available_physical)
    }

    /// Physical memory installed, in bytes.
    pub fn total_physical_bytes() -> i64 {
        if let Some(status) = win::query() {
            return status.total_physical;
        }

        linux_memory::try_read().map_or(UNKNOWN, |s| s.total_physical)
    }

    /// A full reading; tens of microseconds on Windows, a few small /proc files
    /// on Linux, so callers cache it.
    pub fn sample() -> MemorySample {
        if let Some(mut s) = win::query() {
            // C# falls back to Process.PrivateMemorySize64 when the process
            // counters fail; that is the same API, so here they stay 0.
            if let Some((private_bytes, working_set)) = win::query_process() {
                s.private_bytes = private_bytes;
                s.working_set = working_set;
            }

            return s;
        }

        if let Some(linux) = linux_memory::try_read() {
            return linux;
        }

        MemorySample::new(UNKNOWN, UNKNOWN, UNKNOWN, 0, 0)
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::MemorySample;

    /// The machine figures (process fields 0), or `None` if the call fails.
    pub(super) fn query() -> Option<MemorySample> {
        // SAFETY: MEMORYSTATUSEX is plain data; zeroed is a valid value.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: a valid, sized buffer.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        if !ok || status.ullTotalPhys == 0 {
            return None;
        }

        Some(MemorySample::new(
            status.ullAvailPhys as i64,
            status.ullTotalPhys as i64,
            status.ullAvailPageFile as i64,
            0,
            0,
        ))
    }

    /// (private bytes, working set), or `None` if the call fails.
    pub(super) fn query_process() -> Option<(i64, i64)> {
        // SAFETY: plain data; zeroed is a valid value.
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: the EX struct starts with the plain one and cb says how much is there.
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            )
        } != 0;
        if !ok || counters.PrivateUsage == 0 {
            return None;
        }

        Some((counters.PrivateUsage as i64, counters.WorkingSetSize as i64))
    }
}

#[cfg(not(windows))]
mod win {
    use super::MemorySample;

    pub(super) fn query() -> Option<MemorySample> {
        None
    }

    pub(super) fn query_process() -> Option<(i64, i64)> {
        None
    }
}
