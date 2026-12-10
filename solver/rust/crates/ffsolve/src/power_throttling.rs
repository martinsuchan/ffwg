//! Port of `PowerThrottling.cs`: opts the process out of Windows power
//! throttling (EcoQoS).
//!
//! Windows 11 treats a process with no visible window and a lowered priority as
//! background work. It runs that work at a low clock, and Task Manager shows it
//! as "efficiency mode". A detached long search is exactly that. On a
//! Snapdragon X Elite it got about 0.3 of a core per worker: 12 threads showed
//! as "Ready" but shared about 3 cores, with the rest of the machine idle. The
//! cost is the search's own time, so the search turns this off. The lowered
//! priority stays, so the machine still answers to its user first. It also
//! keeps benchmarks against the C# solver fair: both opt out the same way.

/// Turns throttling off for this process; true if Windows accepted it. A no-op
/// (false) elsewhere. C# also checks for Windows 10 1709+ first; on older
/// Windows the call simply fails, with the same result.
#[cfg(windows)]
pub fn disable() -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        SetProcessInformation,
    };

    // Control the two bits, and clear both: never throttle, keep timer resolution.
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };

    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing;
    // SetProcessInformation reads `size` bytes from a pointer to a live,
    // properly initialised PROCESS_POWER_THROTTLING_STATE.
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        ) != 0
    }
}

#[cfg(not(windows))]
pub fn disable() -> bool {
    false
}
