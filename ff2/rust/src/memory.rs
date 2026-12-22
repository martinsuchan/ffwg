//! Memory limit for long searches, after the Fish Fillets solver's `MemoryGuard`
//! (`c:\git\ffwg\solver`, its docs/041): a search runs until the machine runs out
//! of memory, not to a guessed state count.
//!
//! - `auto` (default, a PC still in use): a budget of the private bytes held at
//!   start plus 3/4 of the RAM free at start, and a floor of free RAM of
//!   max(4 GB, 15 % of RAM), at most 1/4 of what is free.
//! - `max` (a PC left to the solver): no budget, a floor of max(1 GB, 3 % of RAM),
//!   and stop when Windows starts paging the process out.
//! - `GB`: that many GB of private bytes, with `max`'s floor and paging check.

use std::sync::Mutex;
use std::time::Instant;

pub const GB: i64 = 1 << 30;

/// One reading of the machine's and this process's memory, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemorySample {
    /// RAM available now; on Windows this includes the standby list (file cache).
    pub available_physical: i64,
    pub total_physical: i64,
    /// Commit limit minus commit charge.
    pub available_commit: i64,
    /// Everything this process has committed.
    pub private_bytes: i64,
    /// The part of this process resident in RAM; 0 if unknown (no paging check).
    pub working_set: i64,
}

/// What a reading reports for figures it cannot know: large enough that no
/// floor or budget is reached, small enough that sums cannot overflow.
pub const UNKNOWN: i64 = 1 << 62;

/// Reads the current figures (Windows: `GlobalMemoryStatusEx` and
/// `K32GetProcessMemoryInfo`; Linux: `/proc`; elsewhere unknown).
pub fn sample() -> MemorySample {
    os::sample().unwrap_or(MemorySample {
        available_physical: UNKNOWN,
        total_physical: UNKNOWN,
        available_commit: UNKNOWN,
        private_bytes: 0,
        working_set: 0,
    })
}

#[cfg(windows)]
mod os {
    use super::MemorySample;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    pub fn sample() -> Option<MemorySample> {
        // SAFETY: MEMORYSTATUSEX is plain data; zeroed is valid, and dwLength is set.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.ullTotalPhys == 0 {
            return None;
        }
        let mut s = MemorySample {
            available_physical: status.ullAvailPhys as i64,
            total_physical: status.ullTotalPhys as i64,
            available_commit: status.ullAvailPageFile as i64,
            private_bytes: 0,
            working_set: 0,
        };
        // SAFETY: plain data; the EX struct starts with the plain one and cb says how much is there.
        let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut c as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
                c.cb,
            )
        } != 0;
        if ok {
            s.private_bytes = c.PrivateUsage as i64;
            s.working_set = c.WorkingSetSize as i64;
        }
        Some(s)
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::MemorySample;

    fn kb(text: &str, key: &str) -> Option<i64> {
        let line = text
            .lines()
            .find(|l| l.starts_with(key) && l[key.len()..].starts_with(':'))?;
        line[key.len() + 1..]
            .split_whitespace()
            .next()?
            .parse::<i64>()
            .ok()
            .map(|v| v * 1024)
    }

    /// `MemAvailable`/`MemTotal`; commit = available + swap free (Linux usually
    /// overcommits); private = `RssAnon + VmSwap`, so the paging check sees swap.
    pub fn sample() -> Option<MemorySample> {
        let mem = std::fs::read_to_string("/proc/meminfo").ok()?;
        let me = std::fs::read_to_string("/proc/self/status").ok()?;
        let available = kb(&mem, "MemAvailable")?;
        let rss = kb(&me, "RssAnon").unwrap_or(0);
        Some(MemorySample {
            available_physical: available,
            total_physical: kb(&mem, "MemTotal")?,
            available_commit: available + kb(&mem, "SwapFree").unwrap_or(0),
            private_bytes: rss + kb(&me, "VmSwap").unwrap_or(0),
            working_set: rss,
        })
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod os {
    pub fn sample() -> Option<super::MemorySample> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryMode {
    Auto,
    Max,
    Fixed,
}

pub type Sampler = Box<dyn Fn() -> MemorySample + Send + Sync>;

/// Ends a search when memory runs out. `should_stop` reuses a reading for
/// `SAMPLE_INTERVAL_MS`; `can_grow`, asked before a big allocation, always
/// takes a fresh one.
pub struct MemoryGuard {
    mode: MemoryMode,
    budget: i64,
    floor: i64,
    watch_paging: bool,
    sampler: Sampler,
    state: Mutex<GuardState>,
}

struct GuardState {
    last: MemorySample,
    last_at: Option<Instant>,
    min_gap: i64,
    paging_streak: u32,
}

impl MemoryGuard {
    pub const SAMPLE_INTERVAL_MS: u128 = 200;

    fn create(
        mode: MemoryMode,
        budget: i64,
        floor: i64,
        watch_paging: bool,
        first: MemorySample,
        sampler: Sampler,
    ) -> MemoryGuard {
        MemoryGuard {
            mode,
            budget,
            floor,
            watch_paging,
            sampler,
            state: Mutex::new(GuardState {
                last: first,
                last_at: Some(Instant::now()),
                min_gap: i64::MAX,
                paging_streak: 0,
            }),
        }
    }

    pub fn auto() -> MemoryGuard {
        Self::auto_with(Box::new(sample))
    }

    pub fn auto_with(sampler: Sampler) -> MemoryGuard {
        let s = sampler();
        let floor = (4 * GB)
            .max(s.total_physical / 100 * 15)
            .min(s.available_physical / 4);
        let budget = s.private_bytes + s.available_physical / 4 * 3;
        Self::create(MemoryMode::Auto, budget, floor, false, s, sampler)
    }

    pub fn max() -> MemoryGuard {
        Self::max_with(Box::new(sample))
    }

    pub fn max_with(sampler: Sampler) -> MemoryGuard {
        let s = sampler();
        Self::create(MemoryMode::Max, i64::MAX, small_floor(&s), true, s, sampler)
    }

    pub fn fixed(bytes: i64) -> MemoryGuard {
        Self::fixed_with(bytes, Box::new(sample))
    }

    pub fn fixed_with(bytes: i64, sampler: Sampler) -> MemoryGuard {
        let s = sampler();
        Self::create(MemoryMode::Fixed, bytes, small_floor(&s), true, s, sampler)
    }

    /// `auto`, `max`, `off` (None) or a number of GB.
    pub fn parse(text: &str) -> Result<Option<MemoryGuard>, String> {
        match text.to_ascii_lowercase().as_str() {
            "auto" => Ok(Some(Self::auto())),
            "max" => Ok(Some(Self::max())),
            "off" => Ok(None),
            n => {
                let gb: f64 = n.parse().map_err(|_| {
                    format!("bad --memory {text}: auto, max, off or a number of GB")
                })?;
                if gb.is_nan() || gb <= 0.0 {
                    return Err(format!("bad --memory {text}: must be positive"));
                }
                Ok(Some(Self::fixed((gb * GB as f64) as i64)))
            }
        }
    }

    pub fn mode(&self) -> MemoryMode {
        self.mode
    }

    pub fn budget(&self) -> i64 {
        self.budget
    }

    pub fn floor(&self) -> i64 {
        self.floor
    }

    /// The latest reading's free RAM, for progress lines; takes no new reading.
    pub fn last_available(&self) -> i64 {
        self.lock().last.available_physical
    }

    /// One line for a run's header, e.g. `auto: budget 11.2 GB, floor 3.8 GB (free now 15.0 GB)`.
    pub fn describe(&self) -> String {
        let mode = match self.mode {
            MemoryMode::Auto => "auto",
            MemoryMode::Max => "max",
            MemoryMode::Fixed => "fixed",
        };
        let budget = if self.budget == i64::MAX {
            "no budget".to_string()
        } else {
            format!("budget {}", gb(self.budget))
        };
        format!(
            "{mode}: {budget}, floor {}{} (free now {})",
            gb(self.floor),
            if self.watch_paging {
                ", stops on paging"
            } else {
                ""
            },
            gb(self.last_available())
        )
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GuardState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `Some(reason)` (`budget`, `free RAM`, `commit`, `paging`) when the search should stop now.
    pub fn should_stop(&self) -> Option<&'static str> {
        let mut st = self.lock();
        let fresh = st
            .last_at
            .is_none_or(|t| t.elapsed().as_millis() >= Self::SAMPLE_INTERVAL_MS);
        if fresh {
            st.last = (self.sampler)();
            st.last_at = Some(Instant::now());
            let last = st.last;
            self.track_paging(&mut st, &last);
        }
        let why = self.check(&st.last, 0).or(if st.paging_streak >= 2 {
            Some("paging")
        } else {
            None
        })?;
        st.paging_streak = 0;
        Some(why)
    }

    /// Whether `extra` more bytes can be allocated without breaking a limit (fresh reading).
    pub fn can_grow(&self, extra: i64) -> bool {
        let mut st = self.lock();
        st.last = (self.sampler)();
        st.last_at = Some(Instant::now());
        self.check(&st.last, extra).is_none()
    }

    /// Bytes that can be allocated before a limit is reached (fresh reading).
    pub fn room(&self) -> i64 {
        let mut st = self.lock();
        st.last = (self.sampler)();
        st.last_at = Some(Instant::now());
        let s = &st.last;
        let budget = if self.budget == i64::MAX {
            i64::MAX
        } else {
            self.budget - s.private_bytes
        };
        budget
            .min(s.available_physical - self.floor)
            .min(s.available_commit - self.floor)
    }

    /// Forces the next `should_stop` to take a fresh reading (tests).
    pub fn expire_reading(&self) {
        self.lock().last_at = None;
    }

    fn check(&self, s: &MemorySample, extra: i64) -> Option<&'static str> {
        if self.budget != i64::MAX && s.private_bytes + extra > self.budget {
            return Some("budget");
        }
        if s.available_physical - extra < self.floor {
            return Some("free RAM");
        }
        if s.available_commit - extra < self.floor {
            return Some("commit");
        }
        None
    }

    /// Private bytes minus working set is what the process has committed but is
    /// not resident: memory reserved and not used yet, such as the spare half of a
    /// queue that has just doubled, or pages the OS has taken away. It takes them
    /// only when RAM is short, so while twice the floor is free the gap is the
    /// first kind; that stopped Three Pack (70) with 9.5 GB free. Below that, growth
    /// of the gap means trimming. Two fresh readings in a row over the threshold
    /// count.
    fn track_paging(&self, st: &mut GuardState, s: &MemorySample) {
        if !self.watch_paging || s.working_set <= 0 {
            return;
        }
        let gap = 0.max(s.private_bytes - s.working_set);
        if s.available_physical > 2 * self.floor {
            (st.min_gap, st.paging_streak) = (gap, 0);
            return;
        }
        st.min_gap = st.min_gap.min(gap);
        let threshold = (GB / 2).max(s.private_bytes / 100 * 3);
        st.paging_streak = if gap - st.min_gap > threshold {
            st.paging_streak + 1
        } else {
            0
        };
    }
}

fn small_floor(s: &MemorySample) -> i64 {
    GB.max(s.total_physical / 100 * 3)
}

/// Bytes as GB with one decimal.
pub fn gb(bytes: i64) -> String {
    format!("{:.1} GB", bytes as f64 / GB as f64)
}

/// Thousands separated by commas.
pub fn group(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
