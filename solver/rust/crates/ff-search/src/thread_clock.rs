//! Port of `ThreadClock.cs`: the calling thread's processor time.

/// The processor time the calling thread has used, in 100 ns ticks (C#
/// `TimeSpan` ticks). The per-window time limit is charged in it, not by the
/// wall clock, which keeps running while the machine sleeps or is throttled.
///
/// Windows: `GetThreadTimes` (kernel + user), as C#. Unix: `clock_gettime(
/// CLOCK_THREAD_CPUTIME_ID)`, where C# falls back to the wall clock; real thread
/// time there is an improvement. Only if that call fails (and on other systems)
/// is it the wall clock since the first call, in the same units.
pub struct ThreadClock;

impl ThreadClock {
    pub fn now() -> i64 {
        if let Some(ticks) = sys::thread_ticks() {
            return ticks;
        }

        // Elsewhere, the wall clock, in the same units.
        static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        (EPOCH.get_or_init(std::time::Instant::now).elapsed().as_nanos() / 100) as i64
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

    pub(super) fn thread_ticks() -> Option<i64> {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut creation, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: four valid out-pointers; the pseudo handle needs no closing.
        let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut creation, &mut exit, &mut kernel, &mut user) } != 0;
        ok.then(|| ticks(&kernel) + ticks(&user))
    }

    fn ticks(t: &FILETIME) -> i64 {
        (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as i64
    }
}

#[cfg(unix)]
mod sys {
    pub(super) fn thread_ticks() -> Option<i64> {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a valid out-pointer.
        let ok = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0;
        // time_t and c_long are i64 on 64-bit targets, narrower on some 32-bit ones.
        #[allow(clippy::unnecessary_cast)]
        let ticks = ts.tv_sec as i64 * 10_000_000 + ts.tv_nsec as i64 / 100;
        ok.then_some(ticks)
    }
}

#[cfg(not(any(windows, unix)))]
mod sys {
    pub(super) fn thread_ticks() -> Option<i64> {
        None
    }
}
