//! Port of `SolutionDiffTests.cs`: [`SolutionDiff`], two solutions lined up by the
//! states they pass through; the places they differ, as windows in the current
//! solution's coordinates.

use std::sync::Arc;

use ff_physics::{Corpus, Level};
use ff_search::solution_diff::{DiffSite, SolutionDiff};
use ff_search::solution_trace::SolutionTrace;
use ff_testkit::{Trial, case, corpus, run};

fn main() {
    let mut trials: Vec<Trial> = vec![
        case("SolutionDiffTests::Identical_HasNoSites", identical_has_no_sites),
        case(
            "SolutionDiffTests::ReplacedRun_IsOneSiteBetweenTheSharedStates",
            replaced_run_is_one_site_between_the_shared_states,
        ),
        case("SolutionDiffTests::InsertionAndDeletion_AreSites", insertion_and_deletion_are_sites),
        case("SolutionDiffTests::UnmatchedEnd_IsAnOpenSite", unmatched_end_is_an_open_site),
        case("SolutionDiffTests::DiffsMeetingInOneSharedState_Merge", diffs_meeting_in_one_shared_state_merge),
        case(
            "SolutionDiffTests::DiffsSeparatedBySharedMoves_StaySeparate",
            diffs_separated_by_shared_moves_stay_separate,
        ),
    ];
    for level in improved_levels() {
        trials.push(case(format!("SolutionDiffTests::ImprovedSolution_AgainstTheOriginal::{level}"), move || {
            improved_solution_against_the_original(&level)
        }));
    }

    trials.push(case("SolutionDiffTests::Redhat_IsTwoSites_FourShorterEach", redhat_is_two_sites_four_shorter_each));
    trials.push(case("SolutionDiffTests::Map_HasNoOpenSite", map_has_no_open_site));
    run(trials);
}

/// Each letter one state key; "abc" = 3 states, 2 moves.
fn k(states: &str) -> Vec<char> {
    states.chars().collect()
}

fn show(sites: &[(usize, usize)]) -> String {
    sites.iter().map(|(s, e)| format!("[{s}..{e}]")).collect::<Vec<_>>().join(" ")
}

fn identical_has_no_sites() {
    assert!(SolutionDiff::sites_of_keys(&k("abcdef"), &k("abcdef")).is_empty());
}

fn replaced_run_is_one_site_between_the_shared_states() {
    // c,d replaced by x,y,z: shared b (2nd state) and e.
    let d = SolutionDiff::diff_keys(&k("abcdef"), &k("abxyzef"));
    assert_eq!(1, d.len());
    assert_eq!(DiffSite::new(1, 4, 1, 5, true), d[0]);
    assert_eq!(-1, d[0].length_delta());
}

fn insertion_and_deletion_are_sites() {
    // Current takes a detour through x: one move becomes two.
    assert_eq!("[1..3]", show(&SolutionDiff::sites_of_keys(&k("abxcd"), &k("abcd"))));
    // Current skips c: two moves become one - a site of a single move.
    let d = SolutionDiff::diff_keys(&k("abd"), &k("abcd"));
    assert_eq!(1, d.len());
    assert_eq!(DiffSite::new(1, 2, 1, 3, true), d[0]);
}

fn unmatched_end_is_an_open_site() {
    let d = SolutionDiff::diff_keys(&k("abcxy"), &k("abcz"));
    assert_eq!(1, d.len());
    assert_eq!(DiffSite::new(2, 4, 2, 3, false), d[0]);
}

fn diffs_meeting_in_one_shared_state_merge() {
    // Two replacements around the lone shared state c.
    assert_eq!("[1..5]", show(&SolutionDiff::sites_of_keys(&k("abxcyde"), &k("abpcqde"))));
}

fn diffs_separated_by_shared_moves_stay_separate() {
    // c->d is one move both play alike between the two replacements.
    assert_eq!("[1..3] [4..6]", show(&SolutionDiff::sites_of_keys(&k("abxcdyef"), &k("abpcdqef"))));
}

/// The levels whose original a shorter solution replaced (legacy/solution/old).
fn improved_levels() -> Vec<String> {
    let c = corpus();
    let old_dir = c.solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER);
    c.level_names().unwrap().iter().filter(|l| old_dir.join(format!("{l}.lua")).is_file()).cloned().collect()
}

fn level(name: &str) -> Arc<Level> {
    Arc::new(corpus().load_level(name).unwrap())
}

/// C# `TestCorpus.Solution`: the game's own solution (old/ where a shorter one replaced it).
fn original(name: &str) -> String {
    corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

/// Every shorter solution against the game's original: the sites lie inside it,
/// sorted and apart; each closed one starts and ends in a state both pass through;
/// and the sites account for the whole length difference.
fn improved_solution_against_the_original(name: &str) {
    let current = corpus().try_read_solution(name).unwrap();
    let reference = original(name);
    let lvl = level(name);
    let mut trace = SolutionTrace::new(&lvl).unwrap();
    let cur = trace.trace(&current).unwrap();
    let ref_keys = trace.trace(&reference).unwrap();

    let sites = SolutionDiff::diff(&lvl, &current, &reference).unwrap();
    let shown: Vec<String> = sites
        .iter()
        .map(|s| {
            format!(
                "[{}..{}] {} vs {}{}",
                s.start,
                s.end,
                s.end - s.start,
                s.ref_end - s.ref_start,
                if s.closed { "" } else { " open" }
            )
        })
        .collect();
    println!("{name}: {} vs {}: {}", current.len(), reference.len(), shown.join(" "));

    assert!(!sites.is_empty(), "{name}: no sites");
    let mut prev_end = 0;
    for s in &sites {
        assert!(s.start >= prev_end && s.start <= s.end && s.end <= current.len(), "{name}: bad site {s}");
        assert!(s.ref_start <= s.ref_end && s.ref_end <= reference.len(), "{name}: bad reference span {s}");
        assert_eq!(cur[s.start], ref_keys[s.ref_start], "{name}: {s} does not start in a shared state");
        if s.closed {
            assert_eq!(cur[s.end], ref_keys[s.ref_end], "{name}: {s} does not end in a shared state");
        }

        prev_end = s.end;
    }

    assert_eq!(
        current.len() as isize - reference.len() as isize,
        sites.iter().map(DiffSite::length_delta).sum::<isize>(),
        "{name}: length difference"
    );
    assert_eq!(sites.len(), SolutionDiff::sites(&lvl, &current, &reference).unwrap().len());
}

/// redhat's shortcuts are two replaced stretches, each four moves shorter.
fn redhat_is_two_sites_four_shorter_each() {
    let current = corpus().try_read_solution("redhat").unwrap();
    let sites = SolutionDiff::diff(&level("redhat"), &current, &original("redhat")).unwrap();
    assert_eq!(vec![-4, -4], sites.iter().map(|s| s.length_delta()).collect::<Vec<_>>());
}

/// map's solution ends with identical items traded places; merged twins still match the end.
fn map_has_no_open_site() {
    let current = corpus().try_read_solution("map").unwrap();
    let sites = SolutionDiff::diff(&level("map"), &current, &original("map")).unwrap();
    assert!(sites.iter().all(|s| s.closed), "map: open site");
}
