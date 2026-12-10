//! Port of `DeepRunTests.cs`: `improve --deep`'s bookkeeping (`DeepRun`):
//! blocked windows, `--sites` parsing and mapping.

use ff_search::solution_diff::DiffSite;
use ff_testkit::{Trial, case, run};
use ffsolve::deep_run::DeepRun;

const CLASS: &str = "DeepRunTests";

/// Trajectory keys k0..k20; a window id is startKey|endKey|length, as the optimiser builds it.
fn keys() -> Vec<String> {
    (0..21).map(|i| format!("k{i}")).collect()
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    trials.push(case(format!("{CLASS}::Ends_SplitsTheIdIntoItsRooms"), || {
        assert_eq!(DeepRun::ends("a|b|12"), ("a".to_string(), "b".to_string()));
    }));

    trials.push(case(format!("{CLASS}::ContainsBlocked_OnlyWindowsAroundTheBlockedOne"), || {
        let run = DeepRun::new();
        let none = run.contains_blocked(&keys());
        assert!(!none(0, 20));

        run.block("k5|k9|4");
        let contains = run.contains_blocked(&keys());
        assert!(contains(5, 9), "the blocked window itself");
        assert!(contains(2, 12));
        assert!(!contains(6, 12), "starts after the blocked window's start");
        assert!(!contains(2, 8), "ends before the blocked window's end");
        assert_eq!(run.blocked(), 1);
    }));

    trials.push(case(format!("{CLASS}::ContainsBlocked_FollowsTheRoomsThroughASplice"), || {
        let run = DeepRun::new();
        run.block("k5|k9|4");

        // Three moves before it were spliced out: the same rooms, now at 2 and 6.
        let shorter: Vec<String> =
            keys().into_iter().enumerate().filter(|(i, _)| !matches!(i, 1..=3)).map(|(_, k)| k).collect();
        let contains = run.contains_blocked(&shorter);
        assert!(contains(2, 6));
        assert!(!contains(3, 10));

        // A splice through it removed its start room: it blocks nothing any more.
        let through: Vec<String> = keys().into_iter().enumerate().filter(|(i, _)| *i != 5).map(|(_, k)| k).collect();
        assert!(!run.contains_blocked(&through)(0, through.len() as i32 - 1));
    }));

    trials.push(case(format!("{CLASS}::ParseSites_ReadsSpansAndRejectsBadOnes"), || {
        assert_eq!(DeepRun::parse_sites("3-10, 40-52", 60).unwrap(), vec![(3, 10), (40, 52)]);
        for bad in ["10-3", "3-61", "3", "-1-4", ","] {
            assert!(DeepRun::parse_sites(bad, 60).is_err(), "{bad}");
        }
    }));

    trials.push(case(format!("{CLASS}::MapSites_ShiftsPastSplicesAndWidensOverThem"), || {
        // The current solution replaced the starting one's moves [20, 30) by 6
        // moves [20, 26): 4 shorter from there on.
        let diff = [DiffSite::new(20, 26, 20, 30, true)];
        assert_eq!(
            DeepRun::map_sites(&diff, &[(5, 10), (40, 50), (20, 30), (15, 25), (25, 40)], 96),
            vec![(5, 10), (36, 46), (20, 26), (15, 26), (20, 36)]
        );
    }));

    trials.push(case(format!("{CLASS}::MapSites_NoDiff_IsTheIdentity"), || {
        assert_eq!(DeepRun::map_sites(&[], &[(3, 9)], 50), vec![(3, 9)]);
    }));

    run(trials);
}
