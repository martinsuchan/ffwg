//! Port of `MemoryGuardTests.cs`: the memory limit that replaces a guessed
//! `--nodes` (solver/docs/041): the guard's limits on a fake machine, the
//! visited set running on past a refused doubling, and a solver stopping on it.

use std::sync::{Arc, Mutex};

use ff_physics::Level;
use ff_search::level_reduction::LevelReduction;
use ff_search::memory_guard::{Clock, MemoryGuard, Sampler};
use ff_search::memory_status::MemorySample;
use ff_search::solver::{SolveOptions, Solver};
use ff_search::state_store::StateStore;
use ff_testkit::{Trial, case, run};

const CLASS: &str = "MemoryGuardTests";
const GB: i64 = 1 << 30;

/// A machine whose readings the test sets, and a clock it moves.
struct Machine {
    now: MemorySample,
    clock: i64,
    samples: i32,
}

/// Shared between the test and the guard's sampler / clock closures.
#[derive(Clone)]
struct FakeMachine(Arc<Mutex<Machine>>);

impl FakeMachine {
    fn new(avail: i64, private: i64, ws: i64) -> FakeMachine {
        FakeMachine(Arc::new(Mutex::new(Machine {
            now: MemorySample::new(avail, 32 * GB, 40 * GB, private, ws),
            clock: 0,
            samples: 0,
        })))
    }

    fn with(&self, edit: impl FnOnce(&mut MemorySample)) {
        edit(&mut self.0.lock().unwrap().now);
    }

    fn advance(&self, ms: i64) {
        self.0.lock().unwrap().clock += ms;
    }

    /// Moves the clock past the guard's reuse interval, so the next check reads again.
    fn later(&self) {
        self.advance(MemoryGuard::SAMPLE_INTERVAL);
    }

    fn samples(&self) -> i32 {
        self.0.lock().unwrap().samples
    }

    fn sampler(&self) -> Sampler {
        let m = self.clone();
        Box::new(move || {
            let mut m = m.0.lock().unwrap();
            m.samples += 1;
            m.now
        })
    }

    fn clock(&self) -> Clock {
        let m = self.clone();
        Box::new(move || m.0.lock().unwrap().clock)
    }

    fn auto(&self) -> Arc<MemoryGuard> {
        MemoryGuard::auto_with(self.sampler(), self.clock())
    }

    fn max(&self) -> Arc<MemoryGuard> {
        MemoryGuard::max_with(self.sampler(), self.clock())
    }

    fn fixed(&self, bytes: i64) -> Arc<MemoryGuard> {
        MemoryGuard::fixed_with(bytes, self.sampler(), self.clock())
    }
}

/// C# `Machine(avail = 16 GB, priv = 1 GB, ws = 1 GB)`.
fn machine() -> FakeMachine {
    FakeMachine::new(16 * GB, GB, GB)
}

fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

fn verified(level: &Arc<Level>, name: &str) -> LevelReduction {
    let solution =
        ff_testkit::corpus().try_read_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"));
    LevelReduction::verified(level, Some(&solution)).unwrap()
}

fn auto_budget_is_three_quarters_of_free_floor_at_most_a_quarter() {
    let m = machine();
    let guard = m.auto();

    // max(4 GB, 15 % of 32 GB = 4.8 GB), capped at 16 GB / 4.
    assert_eq!(guard.floor(), 4 * GB);
    assert_eq!(guard.budget(), (1 + 12) * GB);
    assert!(!guard.watch_paging());
}

fn auto_stops_on_budget_free_ram_commit() {
    let m = machine();
    let guard = m.auto();
    let lease = guard.register();
    assert_eq!(lease.should_stop(0), None);

    m.later();
    m.with(|s| {
        s.private_bytes = 13 * GB + 1;
        s.available_physical = 10 * GB;
    });
    assert_eq!(lease.should_stop(0), Some("budget"));

    m.advance(MemoryGuard::COOLDOWN);
    m.with(|s| {
        s.private_bytes = 2 * GB;
        s.available_physical = 4 * GB - 1;
    });
    assert_eq!(lease.should_stop(0), Some("free RAM"));

    m.advance(MemoryGuard::COOLDOWN);
    m.with(|s| {
        s.available_physical = 10 * GB;
        s.available_commit = GB;
    });
    assert_eq!(lease.should_stop(0), Some("commit"));
}

fn should_stop_reuses_a_reading_within_the_interval() {
    let m = machine();
    let guard = m.auto();
    let lease = guard.register();

    m.with(|s| s.available_physical = GB);
    assert_eq!(lease.should_stop(0), None, "a reading younger than the interval is reused");
    assert_eq!(m.samples(), 1);

    m.later();
    assert!(lease.should_stop(0).is_some());
    assert_eq!(m.samples(), 2);
}

fn max_no_budget_small_floor_stops_on_paging_after_two_readings() {
    let m = FakeMachine::new(16 * GB, 10 * GB, 10 * GB - (GB / 4)); // a steady quarter-GB gap
    let guard = m.max();
    let lease = guard.register();

    assert_eq!(guard.budget(), i64::MAX);
    assert_eq!(guard.floor(), GB); // max(1 GB, 3 % of 32 GB = 0.96 GB)

    m.later();
    assert_eq!(lease.should_stop(0), None); // the steady gap is the baseline

    m.with(|s| {
        s.private_bytes = 20 * GB;
        s.working_set = 18 * GB; // 1.75 GB not resident
    });
    m.later();
    assert_eq!(lease.should_stop(0), None, "one reading over the threshold is not enough");
    assert_eq!(lease.should_stop(0), None, "a reused reading does not count twice");

    m.later();
    assert_eq!(lease.should_stop(0), Some("paging"));
}

fn shared_only_the_biggest_stops_then_the_others_are_left_alone_for_the_cooldown() {
    let m = machine();
    let guard = m.max();
    let big = guard.register();
    let small = guard.register();
    assert_eq!(big.should_stop(100), None);
    assert_eq!(small.should_stop(50), None);

    m.later();
    m.with(|s| s.available_physical = GB / 2);
    assert_eq!(small.should_stop(50), None, "a bigger search shares the guard");
    assert!(big.should_stop(100).is_some());
    drop(big);

    m.later();
    assert_eq!(small.should_stop(50), None, "the cooldown waits for the stopped search's memory");

    m.advance(MemoryGuard::COOLDOWN);
    assert!(small.should_stop(50).is_some(), "memory still short after the cooldown");
}

fn can_grow_takes_a_fresh_reading_and_counts_the_new_array() {
    let m = FakeMachine::new(3 * GB, GB, GB);
    let guard = m.max();
    let lease = guard.register();

    assert!(lease.can_grow(2 * GB)); // leaves exactly the 1 GB floor
    assert!(!lease.can_grow(2 * GB + 1));

    m.with(|s| s.available_physical = 10 * GB);
    assert!(lease.can_grow(8 * GB), "no reuse: the gate reads the machine every time");

    let fixed_guard = m.fixed(4 * GB); // private is 1 GB
    let fixed_lease = fixed_guard.register();
    assert!(fixed_lease.can_grow(3 * GB));
    assert!(!fixed_lease.can_grow(3 * GB + 1));
}

/// A refused doubling leaves the buckets as they are: every state still goes
/// in and is found again at a load factor far above one, and the gate is
/// asked again only each time the count doubles.
fn state_store_refused_growth_runs_on_with_longer_chains() {
    let mut store = StateStore::with_buckets(4, 16);
    let key = |i: i32| i.to_le_bytes();
    let asked = Arc::new(Mutex::new(Vec::<i64>::new()));
    let log = Arc::clone(&asked);
    store.set_growth_gate(Some(Box::new(move |bytes| {
        log.lock().unwrap().push(bytes);
        false
    })));

    for i in 0..1024 {
        assert_eq!(store.find_or_add(&key(i)).unwrap(), (i as usize, true));
    }

    assert_eq!(store.bucket_count(), 16);
    assert_eq!(store.count(), 1024);
    // At 16 the gate is also asked for room to fill the doubled table to load
    // 0.75: 8 more states of 17 bytes (4 link + 4 key + parent, cost,
    // estimate, move); past that the reserve is 0 (solver/docs/047).
    assert_eq!(*asked.lock().unwrap(), [128 + 8 * 17, 128, 128, 128, 128, 128], "asked at 16, 32 ... 512");

    for i in 0..1024 {
        let (index, added) = store.find_or_add(&key(i)).unwrap();
        assert_eq!(index, i as usize);
        assert!(!added, "key {i} lost at load factor 64");
    }

    // Cleared, the store offers a doubling at the table's size again.
    store.clear();
    store.set_growth_gate(None);
    for i in 0..100 {
        store.find_or_add(&key(i)).unwrap();
    }

    assert_eq!(store.bucket_count(), 128);
}

/// A guard that is never short of memory changes nothing: same answer, same counts.
fn solver_ample_memory_same_search(threads: i32) {
    let level = load("noground");
    let reduction = verified(&level, "noground");
    let plain = Solver::new(&level, Some(reduction.clone()))
        .unwrap()
        .solve(&SolveOptions { threads, ..SolveOptions::default() });

    let m = FakeMachine::new(1000 * GB, GB, GB);
    let guarded = Solver::new(&level, Some(reduction)).unwrap().solve(&SolveOptions {
        threads,
        memory: Some(m.max()),
        ..SolveOptions::default()
    });

    assert!(guarded.solved(), "{}", guarded.status);
    assert_eq!(plain.moves, guarded.moves);
    assert_eq!(plain.expanded, guarded.expanded);
    assert_eq!(plain.states_stored, guarded.states_stored);
}

/// Out of budget from the start: the first check, at 4096 expansions, ends the search with its bound.
fn solver_stops_at_the_first_check_keeping_the_bound(threads: i32) {
    let level = load("wc");
    let m = FakeMachine::new(16 * GB, 3 * GB, GB);
    let result = Solver::new(&level, Some(verified(&level, "wc"))).unwrap().solve(&SolveOptions {
        threads,
        memory: Some(m.fixed(2 * GB)),
        ..SolveOptions::default()
    });

    assert!(!result.solved());
    assert_eq!(result.status, "memory limit reached (budget)");
    assert_eq!(result.expanded, 4096);
    assert!(result.deepest_f > 0, "the bound reached is still reported");
}

fn main() {
    let named = |method: &str, body: fn()| case(format!("{CLASS}::{method}"), body);
    let mut trials: Vec<Trial> = vec![
        named(
            "Auto_BudgetIsThreeQuartersOfFree_FloorAtMostAQuarter",
            auto_budget_is_three_quarters_of_free_floor_at_most_a_quarter,
        ),
        named("Auto_StopsOnBudget_FreeRam_Commit", auto_stops_on_budget_free_ram_commit),
        named("ShouldStop_ReusesAReadingWithinTheInterval", should_stop_reuses_a_reading_within_the_interval),
        named(
            "Max_NoBudget_SmallFloor_StopsOnPagingAfterTwoReadings",
            max_no_budget_small_floor_stops_on_paging_after_two_readings,
        ),
        named(
            "Shared_OnlyTheBiggestStops_ThenTheOthersAreLeftAloneForTheCooldown",
            shared_only_the_biggest_stops_then_the_others_are_left_alone_for_the_cooldown,
        ),
        named(
            "CanGrow_TakesAFreshReading_AndCountsTheNewArray",
            can_grow_takes_a_fresh_reading_and_counts_the_new_array,
        ),
        named("StateStore_RefusedGrowth_RunsOnWithLongerChains", state_store_refused_growth_runs_on_with_longer_chains),
    ];

    for threads in [1, 4] {
        trials.push(case(format!("{CLASS}::Solver_AmpleMemory_SameSearch::{threads}"), move || {
            solver_ample_memory_same_search(threads)
        }));
        trials.push(case(format!("{CLASS}::Solver_StopsAtTheFirstCheck_KeepingTheBound::{threads}"), move || {
            solver_stops_at_the_first_check_keeping_the_bound(threads)
        }));
    }

    run(trials);
}
