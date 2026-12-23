//! Port of `WindowOptimizerTests.cs`: the window optimiser never breaks a
//! solution, and it actually finds savings (on input with a known, deliberate
//! detour, because the bundled solutions have none - see solver/docs/003).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ff_physics::{Level, Room, SolutionValidator};
use ff_search::site_scheduler::SiteJob;
use ff_search::solution_diff::SolutionDiff;
use ff_search::window_optimizer::{
    KnownLength, SiteClimbOptions, WindowError, WindowOptimizer, WindowOptions, WindowOutcome, WindowReport,
};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "WindowOptimizerTests";

fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

fn solution(name: &str) -> String {
    ff_testkit::corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

fn solves(level: &Arc<Level>, moves: &str) -> bool {
    SolutionValidator::validate(&mut Room::new(level.clone()).unwrap(), moves).solved
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for name in ["cannons", "start"] {
        trials.push(case(format!("{CLASS}::RemovesADeliberateDetour::{name}"), move || {
            removes_a_deliberate_detour(name)
        }));
    }

    for name in ["cannons", "gems"] {
        trials.push(case(format!("{CLASS}::NeverBreaksASolution::{name}"), move || never_breaks_a_solution(name)));
    }

    trials.push(case(format!("{CLASS}::RejectsAMoveStringThatIsNotAValidSolution"), rejects_invalid));
    trials.push(case(format!("{CLASS}::WindowProvider_SearchesOnlyTheListedWindows"), window_provider));
    trials.push(case(format!("{CLASS}::OptimizeSites_SplicesTheSitesShortcut_AndBlocksOnALimit"), optimize_sites));
    for name in ["cannons", "start"] {
        trials.push(case(format!("{CLASS}::OwnLength_RemovesADetour_AndProvesTheRest::{name}"), move || {
            own_length_removes_a_detour(name)
        }));
    }
    trials.push(case(format!("{CLASS}::OwnLength_DoesNotDependOnTheThreads"), own_length_threads));
    trials.push(case(format!("{CLASS}::OwnLength_SkipsWhatIsKnown"), own_length_known));
    trials.push(case(format!("{CLASS}::OwnLength_RefusesWhatItCannotDo"), own_length_refuses));
    run(trials);
}

/// A two-move detour that provably returns to the exact same state: turning
/// against your facing and back moves the fish nowhere.
fn removes_a_deliberate_detour(name: &str) {
    let level = load(name);
    let original = solution(name);
    let padded = with_detour(&level, &original);
    let result = WindowOptimizer::new(level.clone(), None).optimize_with(&padded, 8, 1, 2_000_000, None).unwrap();

    assert_eq!(original.len(), result.moves.len(), "the two wasted moves should have been removed");
    assert!(solves(&level, &result.moves));
}

fn with_detour(level: &Arc<Level>, original: &str) -> String {
    let room = Room::new(level.clone()).unwrap();
    let unit = &level.units[0];
    let facing_left = room.position(unit.model).2;
    let mut detour = if facing_left { "rl".to_string() } else { "lr".to_string() };
    if unit.left != 'l' {
        detour =
            if facing_left { format!("{}{}", unit.right, unit.left) } else { format!("{}{}", unit.left, unit.right) };
    }

    let padded = format!("{detour}{original}");
    assert!(solves(level, &padded), "the padded solution should still solve the level - the detour must be a no-op");
    assert_eq!(original.len() + 2, padded.len());
    padded
}

fn never_breaks_a_solution(name: &str) {
    let level = load(name);
    let original = solution(name);

    let result = WindowOptimizer::new(level.clone(), None).optimize_with(&original, 10, 1, 2_000_000, None).unwrap();

    assert!(result.moves.len() <= original.len(), "a result can never be longer");
    assert!(solves(&level, &result.moves), "the optimised solution must still solve the level");
}

fn rejects_invalid() {
    let level = load("cannons");
    let result = WindowOptimizer::new(level, None).optimize_with("uuXuu", 4, 1, 2_000_000, None);
    assert!(matches!(result, Err(WindowError::InvalidOperation(_))), "{result:?}");
}

/// The `windows` hook searches exactly the windows it lists. redhat's bundled
/// solution is 8 moves shorter than the archive's, by two local shortcuts of 4. For the
/// second the rooms along the two differ from state 220 to 247 of the original.
fn window_provider() {
    let level = load("redhat");
    let original = solution("redhat");
    let best = ff_testkit::corpus().try_read_solution("redhat").unwrap();
    assert_eq!(original.len() - 8, best.len(), "redhat: the bundled solution changed");

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let length = original.len();
    let covering = WindowOptimizer::new(level.clone(), None)
        .optimize(
            &original,
            &WindowOptions {
                windows: Some(Arc::new(move |moves: &str, keys: &[String]| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(moves.len() + 1, keys.len());
                    if moves.len() == length { vec![(218, 249)] } else { vec![] }
                })),
                ..WindowOptions::default()
            },
        )
        .unwrap();

    assert_eq!(4, covering.saved(), "{} moves saved", covering.saved());
    assert!(solves(&level, &covering.moves), "the result does not replay");
    assert_eq!(2, calls.load(Ordering::SeqCst), "re-asked after the pass that spliced");

    let elsewhere = WindowOptimizer::new(level, None)
        .optimize(
            &original,
            &WindowOptions {
                windows: Some(Arc::new(|_: &str, _: &[String]| vec![(0, 24), (24, 24), (-1, 10), (0, 24)])),
                ..WindowOptions::default()
            },
        )
        .unwrap();

    assert_eq!(0, elsewhere.saved());
    assert_eq!(1, elsewhere.windows_searched, "the invalid and repeated windows are skipped");
}

/// `optimize_sites` on redhat's original, the sites being its diff against the
/// bundled solution: the shorter site's own window (pad 0) finds its shortcut, it is
/// spliced and reported at once. With a tiny node limit the same window hits
/// the limit and its site is blocked.
fn optimize_sites() {
    let level = load("redhat");
    let original = solution("redhat");
    let best = ff_testkit::corpus().try_read_solution("redhat").unwrap();
    // The spliced path still differs from the bundled one in a few rooms (the
    // [231..237] left after the splice): it climbs there up to the size limit. The other
    // site, 63 moves long, is over that limit from the start.
    let diff_level = level.clone();
    let mut climb = SiteClimbOptions::new(Arc::new(move |moves: &str| {
        SolutionDiff::sites(&diff_level, moves, &best).unwrap().into_iter().map(|(s, e)| (s as i32, e as i32)).collect()
    }));
    climb.pad_step = 2;
    climb.max_window = 30;

    let improved: Arc<Mutex<Vec<String>>> = Arc::default();
    let started: Arc<Mutex<Vec<SiteJob>>> = Arc::default();
    let (improved_sink, started_sink) = (improved.clone(), started.clone());
    let found = WindowOptimizer::new(level.clone(), None)
        .optimize_sites(
            &original,
            &WindowOptions {
                threads: 2,
                improved: Some(Arc::new(move |m: &str| improved_sink.lock().unwrap().push(m.to_string()))),
                ..WindowOptions::default()
            },
            &SiteClimbOptions {
                started: Some(Arc::new(move |j: &SiteJob| started_sink.lock().unwrap().push(j.clone()))),
                ..climb.clone()
            },
        )
        .unwrap();

    assert_eq!(4, found.saved(), "{} moves saved", found.saved());
    assert!(solves(&level, &found.moves), "the result does not replay");
    assert_eq!(1, found.windows_improved);
    assert_eq!(vec![found.moves.clone()], *improved.lock().unwrap(), "reported as soon as it was spliced");
    let started = started.lock().unwrap();
    assert_eq!(
        (220, 247, 0),
        (started[0].start, started[0].end, started[0].pad),
        "the first window is the site itself"
    );
    assert!(started.iter().skip(1).all(|j| j.length() <= 30), "nothing over the size limit");

    let reports: Arc<Mutex<Vec<WindowReport>>> = Arc::default();
    let sink = reports.clone();
    let limited = WindowOptimizer::new(level, None)
        .optimize_sites(
            &original,
            &WindowOptions {
                node_limit: 10,
                window_done: Some(Arc::new(move |r: &WindowReport| sink.lock().unwrap().push(r.clone()))),
                ..WindowOptions::default()
            },
            &climb,
        )
        .unwrap();

    assert_eq!(0, limited.saved());
    assert_eq!(1, limited.windows_searched, "the site grows no further after its first window hit the limit");
    let reports = reports.lock().unwrap();
    assert_eq!(1, reports.len());
    assert_eq!(WindowOutcome::NodeLimit, reports[0].outcome);
}

/// What every search of a run reported, as the next run takes it.
type Searched = Arc<Mutex<Vec<KnownLength>>>;

fn own_length_options(threads: i32, node_limit: i64) -> (WindowOptions, Searched) {
    let searched: Searched = Arc::default();
    let sink = searched.clone();
    let done = move |r: &WindowReport| {
        let spent = match r.outcome {
            WindowOutcome::NoShortcut => None,
            WindowOutcome::NodeLimit => Some(r.nodes),
            _ => return,
        };
        sink.lock().unwrap().push(KnownLength { id: r.id.clone(), spent });
    };
    (WindowOptions { threads, node_limit, window_done: Some(Arc::new(done)), ..WindowOptions::default() }, searched)
}

/// The windows grow until one covers the whole solution, which is then a shortest one.
fn own_length_removes_a_detour(name: &str) {
    let level = load(name);
    let original = solution(name);
    let padded = with_detour(&level, &original);
    // No limit: the budget must still get there.
    let (options, searched) = own_length_options(2, i64::MAX);
    let optimizer = WindowOptimizer::new(level.clone(), None);
    let result = optimizer.optimize_own_length(&padded, &options, []).unwrap();

    assert!(result.moves.len() <= original.len(), "the two wasted moves should have been removed");
    assert!(solves(&level, &result.moves));
    let whole = format!("|{}", result.moves.len());
    let searched = searched.lock().unwrap();
    assert!(searched.iter().any(|k| k.spent.is_none() && k.id.ends_with(&whole)), "no window over the whole solution");
}

/// redhat's original has shortcuts of windows of several lengths. Each gain is
/// reported as soon as it is known, and solves the level.
fn own_length_threads() {
    let level = load("redhat");
    let original = solution("redhat");
    let run = |threads| {
        let (mut options, searched) = own_length_options(threads, 50_000);
        let reported: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = reported.clone();
        options.improved = Some(Arc::new(move |m: &str| sink.lock().unwrap().push(m.to_string())));
        let optimizer = WindowOptimizer::new(level.clone(), None);
        let result = optimizer.optimize_own_length(&original, &options, []).unwrap();
        let reported = std::mem::take(&mut *reported.lock().unwrap());
        assert!(reported.iter().all(|m| solves(&level, m)));
        assert_eq!(Some(&result.moves), reported.last());
        assert!(searched.lock().unwrap().iter().all(|k| k.spent.is_none_or(|nodes| nodes <= 50_000)));
        result
    };
    let (one, four) = (run(1), run(4));

    assert!(one.saved() >= 2, "{} moves saved", one.saved());
    assert_eq!(one.moves, four.moves);
    assert_eq!(
        (one.passes, one.windows_searched, one.nodes_explored),
        (four.passes, four.windows_searched, four.nodes_explored)
    );
}

/// With the whole solution ruled out before, nothing is left to do. Without it, the next run
/// goes on with the budget reached, and searches no window again.
fn own_length_known() {
    let level = load("start");
    let (options, searched) = own_length_options(2, 2_000_000);
    let optimizer = WindowOptimizer::new(level, None);
    let best = optimizer.optimize_own_length(&solution("start"), &options, []).unwrap().moves;
    let earlier = searched.lock().unwrap().clone();
    let again = optimizer.optimize_own_length(&best, &options, earlier).unwrap();
    assert_eq!((0, 0), (again.passes, again.windows_searched));
    assert_eq!(best, again.moves);

    let optimizer = WindowOptimizer::new(load("redhat"), None);
    let best = ff_testkit::corpus().try_read_solution("redhat").unwrap();
    let (options, searched) = own_length_options(4, 50_000);
    let first = optimizer.optimize_own_length(&best, &options, []).unwrap();
    assert_eq!(best, first.moves, "a shorter redhat: promote it, see solver/solutions/README.md");
    let earlier: Vec<_> = std::mem::take(&mut *searched.lock().unwrap());
    let again = optimizer.optimize_own_length(&best, &options, earlier.clone()).unwrap();
    assert_eq!(best, again.moves);
    assert_eq!((2, 1), (first.passes, again.passes));
    let twice = searched.lock().unwrap().iter().filter(|k| earlier.contains(k)).count();
    assert_eq!(0, twice, "windows searched twice");
}

fn own_length_refuses() {
    let options = WindowOptions { symbols: Some("udlr".into()), ..WindowOptions::default() };
    let result = WindowOptimizer::new(load("start"), None).optimize_own_length(&solution("start"), &options, []);
    assert!(matches!(result, Err(WindowError::Argument(_))), "{result:?}");
}
