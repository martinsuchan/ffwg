//! Port of `SiteSchedulerTests.cs`: the per-site scheduling of `improve --deep`
//! (`SiteScheduler`): each group climbs on its own, no round boundaries, no
//! overlapping windows in flight.

use std::collections::HashSet;

use ff_search::site_scheduler::{SiteCounts, SiteJob, SiteNext, SiteOutcome, SiteScheduler, SiteWindowStatus};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "SiteSchedulerTests";

/// Window knowledge for the tests: windows searched and windows blocked (exact or contained).
#[derive(Default)]
struct Knowledge {
    searched: HashSet<(i32, i32)>,
    blocked: Vec<(i32, i32)>,
}

impl Knowledge {
    fn status(&self, start: i32, end: i32) -> SiteWindowStatus {
        if self.blocked.iter().any(|&(s, e)| start <= s && e <= end) {
            SiteWindowStatus::Blocked
        } else if self.searched.contains(&(start, end)) {
            SiteWindowStatus::Searched
        } else {
            SiteWindowStatus::New
        }
    }
}

fn try_next(scheduler: &mut SiteScheduler, known: &Knowledge) -> (SiteNext, Option<SiteJob>) {
    scheduler.try_next(&mut |s, e| known.status(s, e))
}

fn next(scheduler: &mut SiteScheduler, known: &Knowledge) -> SiteJob {
    let (next, job) = try_next(scheduler, known);
    assert_eq!(SiteNext::Job, next);
    job.unwrap()
}

fn assert_no_overlap(scheduler: &SiteScheduler) {
    let running = scheduler.running();
    for a in 0..running.len() {
        for b in a + 1..running.len() {
            assert!(
                !(running[a].start < running[b].end && running[b].start < running[a].end),
                "[{}..{}] and [{}..{}] both run",
                running[a].start,
                running[a].end,
                running[b].start,
                running[b].end
            );
        }
    }
}

fn main() {
    let tests: Vec<(&str, fn())> = vec![
        ("StartPadZero_WindowIsTheSite_ShortestFirst", start_pad_zero),
        ("CheapJobFinishing_LetsItsSiteClimbWhileAnotherRuns", cheap_job_climbs),
        ("LimitOnTheFirstWindow_BlocksTheSite", limit_blocks),
        ("SearchedWindows_AreClimbedPastAtOnce", searched_climbed_past),
        ("NextWindowsOverlapping_Merge_AtTheSmallerPad", overlapping_merge),
        ("TouchingWindows_DoNotMerge", touching_do_not_merge),
        ("GroupOverlappingARunningJob_WaitsUntilItEnds", waits_for_running),
        ("BlockedGroup_TakesNoPartInMerging", blocked_no_merge),
        ("NoTwoRunningWindowsOverlap", no_two_overlap),
        ("TooLong_EndsTheGroup", too_long),
        ("WholeSolutionSearched_IsDone", whole_solution_done),
        ("Splice_ShiftsRunningJobs_AndRebuildRestartsTheOthers", splice_shifts),
        ("Splice_ThroughARunningWindow_IsABug", splice_through_running),
        ("NoSites_Done", no_sites),
    ];
    let trials: Vec<Trial> = tests.into_iter().map(|(name, body)| case(format!("{CLASS}::{name}"), body)).collect();
    run(trials);
}

fn start_pad_zero() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(300, 370), (840, 850), (80, 130)]);
    let known = Knowledge::default();

    let first = next(&mut scheduler, &known);
    let second = next(&mut scheduler, &known);
    let third = next(&mut scheduler, &known);

    assert_eq!((840, 850, 0), (first.start, first.end, first.pad), "the shortest window first");
    assert_eq!((80, 130), (second.start, second.end));
    assert_eq!((300, 370), (third.start, third.end));
    assert_eq!((3, 3), (first.first_site, first.last_site), "sites are numbered by position");
}

fn cheap_job_climbs() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(300, 370), (840, 850)]);
    let mut known = Knowledge::default();

    let mut small = next(&mut scheduler, &known);
    let big = next(&mut scheduler, &known);
    assert_eq!((300, 370), (big.start, big.end));

    // The big one still runs; the small one ends with nothing found and climbs at once.
    for pad in (2..=10).step_by(2) {
        known.searched.insert((small.start, small.end));
        scheduler.complete(&small, SiteOutcome::NoShortcut);
        small = next(&mut scheduler, &known);
        assert_eq!((840 - pad, 850 + pad, pad), (small.start, small.end, small.pad));
        assert!(scheduler.running().iter().any(|j| j.id == big.id));
    }
}

fn limit_blocks() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(100, 160)]);
    let mut known = Knowledge::default();

    let job = next(&mut scheduler, &known);
    known.blocked.push((job.start, job.end));
    scheduler.complete(&job, SiteOutcome::Limit);

    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &known).0);
    assert_eq!(SiteCounts { running: 0, waiting: 0, blocked: 1, too_long: 0, done: 0 }, scheduler.counts());

    // After a splice the group is rebuilt at pad 0, and the known limit blocks it again.
    scheduler.rebuild(1000, &[(100, 160)]);
    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &known).0);
    assert_eq!(1, scheduler.counts().blocked);
}

fn searched_climbed_past() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(100, 110)]);
    let mut known = Knowledge::default();
    known.searched.extend([(100, 110), (98, 112), (96, 114)]);

    let job = next(&mut scheduler, &known);

    assert_eq!((94, 116, 6), (job.start, job.end, job.pad));
}

fn overlapping_merge() {
    let mut scheduler = SiteScheduler::new(0, 4, 0);
    scheduler.rebuild(1000, &[(100, 110), (120, 130)]);
    let mut known = Knowledge::default();

    let a = next(&mut scheduler, &known);
    let b = next(&mut scheduler, &known);
    known.searched.insert((a.start, a.end));
    scheduler.complete(&a, SiteOutcome::NoShortcut); // a: next [96..114], clear of b's [120..130]
    let a2 = next(&mut scheduler, &known);
    assert_eq!((96, 114), (a2.start, a2.end));
    known.searched.insert((a2.start, a2.end));
    scheduler.complete(&a2, SiteOutcome::NoShortcut); // a: next [92..118], still clear of [120..130]
    known.searched.insert((b.start, b.end));
    scheduler.complete(&b, SiteOutcome::NoShortcut); // b: next [116..134] overlaps a's [92..118]

    let merged = next(&mut scheduler, &known);

    assert_eq!(
        (96, 134, 4, 2),
        (merged.start, merged.end, merged.pad, merged.sites),
        "union [100..130] at the smaller pad, 4"
    );
    assert_eq!((1, 2), (merged.first_site, merged.last_site));
    assert_eq!("sites 1-2", merged.label());
}

fn touching_do_not_merge() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(100, 110), (110, 120)]);
    let known = Knowledge::default();

    let a = next(&mut scheduler, &known);
    let b = next(&mut scheduler, &known);

    assert_eq!((100, 110, 1), (a.start, a.end, a.sites));
    assert_eq!((110, 120, 1), (b.start, b.end, b.sites));
}

fn waits_for_running() {
    let mut scheduler = SiteScheduler::new(0, 10, 0);
    scheduler.rebuild(1000, &[(100, 110), (125, 175)]);
    let mut known = Knowledge::default();

    let small = next(&mut scheduler, &known);
    let big = next(&mut scheduler, &known);
    known.searched.insert((small.start, small.end));
    scheduler.complete(&small, SiteOutcome::NoShortcut); // next [90..120]: clear
    let small2 = next(&mut scheduler, &known);
    known.searched.insert((small2.start, small2.end));
    scheduler.complete(&small2, SiteOutcome::NoShortcut); // next [80..130] overlaps the running [125..175]

    let (wait, none) = try_next(&mut scheduler, &known);
    assert_eq!(SiteNext::Wait, wait);
    assert!(none.is_none());
    assert_no_overlap(&scheduler);

    // The big one ends: both are idle, their next windows ([80..130], [115..185])
    // overlap, they merge: the union [100..175] at the smaller pad, 10.
    known.searched.insert((big.start, big.end));
    scheduler.complete(&big, SiteOutcome::NoShortcut);
    let merged = next(&mut scheduler, &known);
    assert_eq!((90, 185, 10, 2), (merged.start, merged.end, merged.pad, merged.sites));
}

fn blocked_no_merge() {
    let mut scheduler = SiteScheduler::new(0, 10, 0);
    scheduler.rebuild(1000, &[(100, 110), (115, 125)]);
    let mut known = Knowledge::default();

    let a = next(&mut scheduler, &known);
    let b = next(&mut scheduler, &known);
    known.blocked.push((b.start, b.end));
    scheduler.complete(&b, SiteOutcome::Limit);
    known.searched.insert((a.start, a.end));
    scheduler.complete(&a, SiteOutcome::NoShortcut); // next [90..120] overlaps the blocked [115..125]: fine

    let a2 = next(&mut scheduler, &known);

    assert_eq!((90, 120, 1), (a2.start, a2.end, a2.sites));
}

fn no_two_overlap() {
    let mut scheduler = SiteScheduler::new(4, 2, 0);
    scheduler.rebuild(500, &[(10, 20), (26, 30), (40, 60), (63, 64), (100, 140), (141, 150)]);
    let mut known = Knowledge::default();

    for _ in 0..5000 {
        let (next, _) = try_next(&mut scheduler, &known);
        assert_no_overlap(&scheduler);
        if next == SiteNext::Done {
            break;
        }

        if next == SiteNext::Wait || scheduler.running().len() >= 3 {
            // Finish the oldest running job with nothing found.
            let oldest = scheduler.running().into_iter().min_by_key(|j| j.id).unwrap();
            known.searched.insert((oldest.start, oldest.end));
            scheduler.complete(&oldest, SiteOutcome::NoShortcut);
        }
    }

    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &known).0, "every site climbed to the whole solution");
    let c = scheduler.counts();
    assert_eq!((0, 0, 0, 0), (c.running, c.waiting, c.blocked, c.too_long));
    assert!(c.done >= 1, "the windows grew to the whole solution");
    assert!(known.searched.contains(&(0, 500)));
}

fn too_long() {
    let mut scheduler = SiteScheduler::new(0, 5, 30);
    scheduler.rebuild(1000, &[(100, 120), (500, 540)]);
    let mut known = Knowledge::default();

    let job = next(&mut scheduler, &known);
    assert_eq!((100, 120), (job.start, job.end), "the 40-move site is over the limit at once");
    known.searched.insert((job.start, job.end));
    scheduler.complete(&job, SiteOutcome::NoShortcut);

    let job = next(&mut scheduler, &known);
    assert_eq!((95, 125), (job.start, job.end));
    known.searched.insert((job.start, job.end));
    scheduler.complete(&job, SiteOutcome::NoShortcut);

    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &known).0);
    assert_eq!(2, scheduler.counts().too_long);
}

fn whole_solution_done() {
    let mut scheduler = SiteScheduler::new(0, 50, 0);
    scheduler.rebuild(60, &[(20, 40)]);
    let mut known = Knowledge::default();

    let job = next(&mut scheduler, &known);
    known.searched.insert((job.start, job.end));
    scheduler.complete(&job, SiteOutcome::NoShortcut);
    let job = next(&mut scheduler, &known);
    assert_eq!((0, 60), (job.start, job.end), "clamped to the solution");
    known.searched.insert((job.start, job.end));
    scheduler.complete(&job, SiteOutcome::NoShortcut);

    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &known).0);
    assert_eq!(1, scheduler.counts().done);
}

fn splice_shifts() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(100, 120), (300, 340), (700, 705)]);
    let mut known = Knowledge::default();

    let small = next(&mut scheduler, &known); // [700..705]
    let mid = next(&mut scheduler, &known); // [100..120]
    known.searched.insert((small.start, small.end));
    scheduler.complete(&small, SiteOutcome::NoShortcut);
    let small2 = next(&mut scheduler, &known); // [698..707], pad 2
    assert_eq!(2, small2.pad);

    // mid found 4 moves shorter: splice, the running [698..707] moves to [694..703].
    scheduler.complete(&mid, SiteOutcome::Shortcut);
    scheduler.splice(100, 120, 16).unwrap();
    assert_eq!(996, scheduler.length());
    let current = scheduler.current(small2.id).unwrap();
    assert_eq!((694, 703), (current.start, current.end));

    // Rebuilt: the site inside the running window joins it, the others start over at pad 0.
    scheduler.rebuild(996, &[(100, 116), (296, 336), (696, 701)]);
    let next_job = next(&mut scheduler, &known);
    assert_eq!((100, 116, 0), (next_job.start, next_job.end, next_job.pad));
    assert_eq!(2, scheduler.running().len());
    let describe = scheduler.describe();
    assert!(describe.contains("3 site(s) -> 3 group(s): 2 running, 1 waiting"), "{describe}");
}

fn splice_through_running() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[(100, 120)]);
    let _ = next(&mut scheduler, &Knowledge::default());

    // C# throws InvalidOperationException; the Rust port returns Err.
    assert!(scheduler.splice(110, 130, 10).is_err());
}

fn no_sites() {
    let mut scheduler = SiteScheduler::new(0, 2, 0);
    scheduler.rebuild(1000, &[]);

    assert_eq!(SiteNext::Done, try_next(&mut scheduler, &Knowledge::default()).0);
}
