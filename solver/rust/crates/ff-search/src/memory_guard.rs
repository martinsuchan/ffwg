//! Port of `MemoryGuard.cs`: ends a search when the machine runs out of memory.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use crate::memory_status::{MemorySample, MemoryStatus};
use crate::state_store::GrowthGate;

const GB: i64 = 1 << 30;

/// How a [`MemoryGuard`] sets its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryMode {
    /// Conservative: for a machine still in use. A budget of 3/4 of the memory
    /// free at start, and a floor of free RAM left for everything else.
    Auto,
    /// Aggressive: for a machine left to the solver. No budget; the search runs
    /// until free RAM is down to a small floor, or until the process starts
    /// being trimmed (the first sign of paging).
    Max,
    /// A fixed budget in bytes, with `Max`'s safety checks.
    Fixed,
}

/// A memory reading (C# `Func<MemorySample>`).
pub type Sampler = Box<dyn Fn() -> MemorySample + Send + Sync>;

/// Milliseconds on a monotonic clock (C# `Func<long>`, default `Environment.TickCount64`).
pub type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// Ends a search when the machine runs out of memory instead of at a guessed
/// node count (solver/docs/041). One guard can serve several searches in one
/// process (`solve --all`): each takes a [`Lease`], and when memory runs out
/// only the lease holding the most stops, so the rest run on.
///
/// A reading takes tens of microseconds, so [`Lease::should_stop`] reuses one
/// for [`SAMPLE_INTERVAL`](Self::SAMPLE_INTERVAL); [`Lease::can_grow`], asked
/// only before the visited set's bucket array doubles, always takes a fresh one.
/// Shared between threads as `Arc<MemoryGuard>`; one mutex as C#'s `lock`.
pub struct MemoryGuard {
    mode: MemoryMode,
    budget: i64,
    floor: i64,
    watch_paging: bool,
    sampler: Sampler,
    clock: Clock,
    state: Mutex<State>,
    next_lease: AtomicU64,
}

struct State {
    last: MemorySample,
    last_at: i64,
    cooldown_until: i64,
    min_gap: i64,
    paging_streak: i32,
    /// (lease id, its own bytes at its last check)
    leases: Vec<(u64, i64)>,
}

impl MemoryGuard {
    /// How long a reading is reused by [`Lease::should_stop`], in ms.
    pub const SAMPLE_INTERVAL: i64 = 200;

    /// After a lease is told to stop, how long the others are left alone while
    /// its memory is freed, in ms.
    pub const COOLDOWN: i64 = 3000;

    fn create(
        mode: MemoryMode,
        budget: i64,
        floor: i64,
        watch_paging: bool,
        first: MemorySample,
        sampler: Sampler,
        clock: Clock,
    ) -> Arc<MemoryGuard> {
        let now = clock();
        Arc::new(MemoryGuard {
            mode,
            budget,
            floor,
            watch_paging,
            sampler,
            clock,
            state: Mutex::new(State {
                last: first,
                last_at: now,
                cooldown_until: i64::MIN,
                min_gap: i64::MAX,
                paging_streak: 0,
                leases: Vec::new(),
            }),
            next_lease: AtomicU64::new(0),
        })
    }

    pub fn mode(&self) -> MemoryMode {
        self.mode
    }

    /// The most private bytes this process may hold; `i64::MAX` for none.
    pub fn budget(&self) -> i64 {
        self.budget
    }

    /// Free RAM (and commit) that must be left; below it the search stops.
    pub fn floor(&self) -> i64 {
        self.floor
    }

    /// Whether the process being trimmed stops the search.
    pub fn watch_paging(&self) -> bool {
        self.watch_paging
    }

    /// The latest reading's free RAM, for progress lines; takes no new reading.
    pub fn last_available(&self) -> i64 {
        self.lock().last.available_physical
    }

    /// Conservative: 3/4 of the RAM free now on top of what the process already
    /// holds, and a floor of max(4 GB, 15 % of RAM), capped at a quarter of what
    /// is free.
    pub fn auto() -> Arc<MemoryGuard> {
        Self::auto_with(Box::new(MemoryStatus::sample), Box::new(default_clock))
    }

    /// [`auto`](Self::auto) with an injected sampler and clock (tests).
    pub fn auto_with(sampler: Sampler, clock: Clock) -> Arc<MemoryGuard> {
        let s = sampler();
        let floor = (4 * GB).max(s.total_physical / 100 * 15).min(s.available_physical / 4);
        let budget = s.private_bytes + (s.available_physical / 4 * 3);
        Self::create(MemoryMode::Auto, budget, floor, false, s, sampler, clock)
    }

    /// Aggressive: no budget, a floor of max(1 GB, 3 % of RAM), and stop when paging starts.
    pub fn max() -> Arc<MemoryGuard> {
        Self::max_with(Box::new(MemoryStatus::sample), Box::new(default_clock))
    }

    pub fn max_with(sampler: Sampler, clock: Clock) -> Arc<MemoryGuard> {
        let s = sampler();
        Self::create(MemoryMode::Max, i64::MAX, small_floor(&s), true, s, sampler, clock)
    }

    /// At most `bytes` of private memory, with `max`'s floor and paging check.
    pub fn fixed(bytes: i64) -> Arc<MemoryGuard> {
        Self::fixed_with(bytes, Box::new(MemoryStatus::sample), Box::new(default_clock))
    }

    pub fn fixed_with(bytes: i64, sampler: Sampler, clock: Clock) -> Arc<MemoryGuard> {
        let s = sampler();
        Self::create(MemoryMode::Fixed, bytes, small_floor(&s), true, s, sampler, clock)
    }

    /// One line for a run's header, e.g. `auto: budget 11.2 GB, floor 3.8 GB (free now 15.0 GB)`.
    pub fn describe(&self) -> String {
        let mode = match self.mode {
            MemoryMode::Auto => "auto",
            MemoryMode::Max => "max",
            MemoryMode::Fixed => "fixed",
        };
        let budget =
            if self.budget == i64::MAX { "no budget".to_string() } else { format!("budget {}", Self::gb(self.budget)) };
        format!(
            "{mode}: {budget}, floor {}{} (free now {})",
            Self::gb(self.floor),
            if self.watch_paging { ", stops on paging" } else { "" },
            Self::gb(self.last_available())
        )
    }

    /// Bytes as gigabytes with one decimal, invariant culture (C# `F1`: exact
    /// ties round away from zero).
    pub fn gb(bytes: i64) -> String {
        fixed1(bytes as f64 / GB as f64) + " GB"
    }

    /// Starts watching one search; the lease is released when dropped.
    pub fn register(self: &Arc<Self>) -> Lease {
        let id = self.next_lease.fetch_add(1, Ordering::Relaxed);
        self.lock().leases.push((id, 0));
        Lease { guard: Arc::clone(self), id }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves only plain numbers behind.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn should_stop(&self, lease: u64, own_bytes: i64) -> Option<&'static str> {
        let mut st = self.lock();
        if let Some(entry) = st.leases.iter_mut().find(|(id, _)| *id == lease) {
            entry.1 = own_bytes;
        }

        let now = (self.clock)();
        let fresh = now.wrapping_sub(st.last_at) >= Self::SAMPLE_INTERVAL;
        if fresh {
            st.last = (self.sampler)();
            st.last_at = now;
            let last = st.last;
            self.track_paging(&mut st, &last);
        }

        if now < st.cooldown_until {
            return None;
        }

        let why = self.check(&st.last, 0).or(if st.paging_streak >= 2 { Some("paging") } else { None })?;

        // Several searches share the memory: only the biggest stops, which frees
        // the most and leaves the small ones to finish.
        if st.leases.iter().any(|&(id, bytes)| id != lease && bytes > own_bytes) {
            return None;
        }

        st.cooldown_until = now + Self::COOLDOWN;
        st.paging_streak = 0;
        Some(why)
    }

    fn can_grow(&self, extra_bytes: i64) -> bool {
        let mut st = self.lock();
        st.last = (self.sampler)();
        st.last_at = (self.clock)();
        self.check(&st.last, extra_bytes).is_none()
    }

    /// Bytes that can be allocated before a limit is reached (fresh reading).
    fn room(&self) -> i64 {
        let mut st = self.lock();
        st.last = (self.sampler)();
        st.last_at = (self.clock)();
        let s = st.last;
        let budget = if self.budget == i64::MAX { i64::MAX } else { self.budget - s.private_bytes };
        budget.min(s.available_physical - self.floor).min(s.available_commit - self.floor).max(0)
    }

    /// Which limit a reading breaks with `extra` more bytes allocated, or `None`.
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
    /// not resident; what grows past the lowest gap seen is pages the OS trimmed
    /// (on Linux exactly the process's swap). Two fresh readings in a row over
    /// the threshold count, so one transient does not.
    fn track_paging(&self, st: &mut State, s: &MemorySample) {
        if !self.watch_paging || s.working_set <= 0 {
            return;
        }

        let gap = 0.max(s.private_bytes - s.working_set);
        st.min_gap = st.min_gap.min(gap);
        let threshold = (GB / 2).max(s.private_bytes / 100 * 3);
        st.paging_streak = if gap - st.min_gap > threshold { st.paging_streak + 1 } else { 0 };
    }

    fn release(&self, lease: u64) {
        let mut st = self.lock();
        if let Some(at) = st.leases.iter().position(|&(id, _)| id == lease) {
            st.leases.remove(at);
        }
    }
}

/// One search's hold on a [`MemoryGuard`]; released on drop (C# `Dispose`).
pub struct Lease {
    guard: Arc<MemoryGuard>,
    id: u64,
}

impl Lease {
    pub fn guard(&self) -> &Arc<MemoryGuard> {
        &self.guard
    }

    /// `Some(reason)` when this search should stop now (`budget`, `free RAM`,
    /// `commit` or `paging`). `own_bytes` is the search's own estimate of what
    /// it holds; it only ranks searches sharing the guard.
    pub fn should_stop(&self, own_bytes: i64) -> Option<&'static str> {
        self.guard.should_stop(self.id, own_bytes)
    }

    /// Whether `extra_bytes` more can be allocated without breaking a limit (fresh reading).
    pub fn can_grow(&self, extra_bytes: i64) -> bool {
        self.guard.can_grow(extra_bytes)
    }

    /// Bytes that can be allocated before a limit is reached (fresh reading): what
    /// the layer search sizes its tables by (solver/docs/050).
    pub fn room(&self) -> i64 {
        self.guard.room()
    }

    /// `can_grow` as a store growth gate (C# `store.GrowthGate = lease.CanGrow`).
    pub fn growth_gate(&self) -> GrowthGate {
        let guard = Arc::clone(&self.guard);
        Box::new(move |bytes| guard.can_grow(bytes))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.guard.release(self.id);
    }
}

fn small_floor(s: &MemorySample) -> i64 {
    GB.max(s.total_physical / 100 * 3)
}

/// Milliseconds since the first call (C# `Environment.TickCount64` counts from
/// boot; only differences are used).
fn default_clock() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as i64
}

/// C# `value.ToString("F1", InvariantCulture)`: Rust's `{:.1}` except that an
/// exact tie rounds away from zero (as `ffsolve::format::fixed`).
fn fixed1(value: f64) -> String {
    if value.is_finite() && is_tie1(value) {
        let longer = format!("{value:.2}");
        let kept = &longer[..longer.len() - 1];
        return round_up_last(kept);
    }

    format!("{value:.1}")
}

/// Whether |value| * 10 has a fractional part of exactly one half.
fn is_tie1(value: f64) -> bool {
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mantissa, e) = if exponent == 0 { (fraction, -1074) } else { (fraction | (1u64 << 52), exponent - 1075) };
    if mantissa == 0 {
        return false;
    }

    let k = -(e + 2);
    (0..64).contains(&k) && mantissa.trailing_zeros() as i64 == k
}

/// Adds one unit in the last digit of a plain decimal string, away from zero.
fn round_up_last(text: &str) -> String {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };

    let mut bytes: Vec<u8> = digits.bytes().collect();
    let mut i = bytes.len();
    loop {
        if i == 0 {
            bytes.insert(0, b'1');
            break;
        }

        i -= 1;
        match bytes[i] {
            b'.' => continue,
            b'9' => bytes[i] = b'0',
            d => {
                bytes[i] = d + 1;
                break;
            }
        }
    }

    format!("{sign}{}", String::from_utf8(bytes).expect("ASCII digits"))
}
