using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The per-site scheduling of <c>improve --deep</c> (<see cref="SiteScheduler"/>): each
/// group climbs on its own, no round boundaries, no overlapping windows in flight.
/// </summary>
[TestClass]
public sealed class SiteSchedulerTests
{
    /// <summary>Window knowledge for the tests: windows searched and windows blocked (exact or contained).</summary>
    private sealed class Knowledge
    {
        public HashSet<(int, int)> Searched { get; } = [];

        public List<(int Start, int End)> Blocked { get; } = [];

        public SiteWindowStatus Status(int start, int end) =>
            Blocked.Exists(b => start <= b.Start && b.End <= end) ? SiteWindowStatus.Blocked
            : Searched.Contains((start, end)) ? SiteWindowStatus.Searched
            : SiteWindowStatus.New;
    }

    private static SiteJob Next(SiteScheduler scheduler, Knowledge known)
    {
        Assert.AreEqual(SiteNext.Job, scheduler.TryNext(known.Status, out SiteJob? job));
        return job!;
    }

    private static void AssertNoOverlap(SiteScheduler scheduler)
    {
        IReadOnlyList<SiteJob> running = scheduler.Running;
        for (int a = 0; a < running.Count; a++)
        {
            for (int b = a + 1; b < running.Count; b++)
            {
                Assert.IsFalse(running[a].Start < running[b].End && running[b].Start < running[a].End,
                    $"[{running[a].Start}..{running[a].End}] and [{running[b].Start}..{running[b].End}] both run");
            }
        }
    }

    [TestMethod]
    public void StartPadZero_WindowIsTheSite_ShortestFirst()
    {
        var scheduler = new SiteScheduler(startPad: 0, padStep: 2, maxWindow: 0);
        scheduler.Rebuild(1000, [(300, 370), (840, 850), (80, 130)]);
        var known = new Knowledge();

        SiteJob first = Next(scheduler, known);
        SiteJob second = Next(scheduler, known);
        SiteJob third = Next(scheduler, known);

        Assert.AreEqual((840, 850, 0), (first.Start, first.End, first.Pad), "the shortest window first");
        Assert.AreEqual((80, 130), (second.Start, second.End));
        Assert.AreEqual((300, 370), (third.Start, third.End));
        Assert.AreEqual((3, 3), (first.FirstSite, first.LastSite), "sites are numbered by position");
    }

    [TestMethod]
    public void CheapJobFinishing_LetsItsSiteClimbWhileAnotherRuns()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(300, 370), (840, 850)]);
        var known = new Knowledge();

        SiteJob small = Next(scheduler, known);
        SiteJob big = Next(scheduler, known);
        Assert.AreEqual((300, 370), (big.Start, big.End));

        // The big one still runs; the small one ends with nothing found and climbs at once.
        for (int pad = 2; pad <= 10; pad += 2)
        {
            known.Searched.Add((small.Start, small.End));
            scheduler.Complete(small, SiteOutcome.NoShortcut);
            small = Next(scheduler, known);
            Assert.AreEqual((840 - pad, 850 + pad, pad), (small.Start, small.End, small.Pad));
            CollectionAssert.Contains(scheduler.Running.Select(j => j.Id).ToList(), big.Id);
        }
    }

    [TestMethod]
    public void LimitOnTheFirstWindow_BlocksTheSite()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(100, 160)]);
        var known = new Knowledge();

        SiteJob job = Next(scheduler, known);
        known.Blocked.Add((job.Start, job.End));
        scheduler.Complete(job, SiteOutcome.Limit);

        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(known.Status, out _));
        Assert.AreEqual((0, 0, 1, 0, 0), scheduler.Counts());

        // After a splice the group is rebuilt at pad 0, and the known limit blocks it again.
        scheduler.Rebuild(1000, [(100, 160)]);
        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(known.Status, out _));
        Assert.AreEqual(1, scheduler.Counts().Blocked);
    }

    [TestMethod]
    public void SearchedWindows_AreClimbedPastAtOnce()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(100, 110)]);
        var known = new Knowledge();
        known.Searched.UnionWith([(100, 110), (98, 112), (96, 114)]);

        SiteJob job = Next(scheduler, known);

        Assert.AreEqual((94, 116, 6), (job.Start, job.End, job.Pad));
    }

    [TestMethod]
    public void NextWindowsOverlapping_Merge_AtTheSmallerPad()
    {
        var scheduler = new SiteScheduler(0, 4, 0);
        scheduler.Rebuild(1000, [(100, 110), (120, 130)]);
        var known = new Knowledge();

        SiteJob a = Next(scheduler, known);
        SiteJob b = Next(scheduler, known);
        known.Searched.Add((a.Start, a.End));
        scheduler.Complete(a, SiteOutcome.NoShortcut);   // a: next [96..114], clear of b's [120..130]
        SiteJob a2 = Next(scheduler, known);
        Assert.AreEqual((96, 114), (a2.Start, a2.End));
        known.Searched.Add((a2.Start, a2.End));
        scheduler.Complete(a2, SiteOutcome.NoShortcut);  // a: next [92..118], still clear of [120..130]
        known.Searched.Add((b.Start, b.End));
        scheduler.Complete(b, SiteOutcome.NoShortcut);   // b: next [116..134] overlaps a's [92..118]

        SiteJob merged = Next(scheduler, known);

        Assert.AreEqual((96, 134, 4, 2), (merged.Start, merged.End, merged.Pad, merged.Sites), "union [100..130] at the smaller pad, 4");
        Assert.AreEqual((1, 2), (merged.FirstSite, merged.LastSite));
        Assert.AreEqual("sites 1-2", merged.Label);
    }

    [TestMethod]
    public void TouchingWindows_DoNotMerge()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(100, 110), (110, 120)]);
        var known = new Knowledge();

        SiteJob a = Next(scheduler, known);
        SiteJob b = Next(scheduler, known);

        Assert.AreEqual((100, 110, 1), (a.Start, a.End, a.Sites));
        Assert.AreEqual((110, 120, 1), (b.Start, b.End, b.Sites));
    }

    [TestMethod]
    public void GroupOverlappingARunningJob_WaitsUntilItEnds()
    {
        var scheduler = new SiteScheduler(0, 10, 0);
        scheduler.Rebuild(1000, [(100, 110), (125, 175)]);
        var known = new Knowledge();

        SiteJob small = Next(scheduler, known);
        SiteJob big = Next(scheduler, known);
        known.Searched.Add((small.Start, small.End));
        scheduler.Complete(small, SiteOutcome.NoShortcut); // next [90..120]: clear
        SiteJob small2 = Next(scheduler, known);
        known.Searched.Add((small2.Start, small2.End));
        scheduler.Complete(small2, SiteOutcome.NoShortcut); // next [80..130] overlaps the running [125..175]

        Assert.AreEqual(SiteNext.Wait, scheduler.TryNext(known.Status, out SiteJob? none));
        Assert.IsNull(none);
        AssertNoOverlap(scheduler);

        // The big one ends: both are idle, their next windows ([80..130], [115..185])
        // overlap, they merge: the union [100..175] at the smaller pad, 10.
        known.Searched.Add((big.Start, big.End));
        scheduler.Complete(big, SiteOutcome.NoShortcut);
        SiteJob merged = Next(scheduler, known);
        Assert.AreEqual((90, 185, 10, 2), (merged.Start, merged.End, merged.Pad, merged.Sites));
    }

    [TestMethod]
    public void BlockedGroup_TakesNoPartInMerging()
    {
        var scheduler = new SiteScheduler(0, 10, 0);
        scheduler.Rebuild(1000, [(100, 110), (115, 125)]);
        var known = new Knowledge();

        SiteJob a = Next(scheduler, known);
        SiteJob b = Next(scheduler, known);
        known.Blocked.Add((b.Start, b.End));
        scheduler.Complete(b, SiteOutcome.Limit);
        known.Searched.Add((a.Start, a.End));
        scheduler.Complete(a, SiteOutcome.NoShortcut); // next [90..120] overlaps the blocked [115..125]: fine

        SiteJob a2 = Next(scheduler, known);

        Assert.AreEqual((90, 120, 1), (a2.Start, a2.End, a2.Sites));
    }

    [TestMethod]
    public void NoTwoRunningWindowsOverlap()
    {
        var scheduler = new SiteScheduler(4, 2, 0);
        scheduler.Rebuild(500, [(10, 20), (26, 30), (40, 60), (63, 64), (100, 140), (141, 150)]);
        var known = new Knowledge();

        for (int step = 0; step < 5000; step++)
        {
            SiteNext next = scheduler.TryNext(known.Status, out SiteJob? job);
            AssertNoOverlap(scheduler);
            if (next == SiteNext.Done)
            {
                break;
            }

            if (next == SiteNext.Wait || scheduler.Running.Count >= 3)
            {
                // Finish the oldest running job with nothing found.
                SiteJob oldest = scheduler.Running.OrderBy(j => j.Id).First();
                known.Searched.Add((oldest.Start, oldest.End));
                scheduler.Complete(oldest, SiteOutcome.NoShortcut);
            }
        }

        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(known.Status, out _), "every site climbed to the whole solution");
        (int running, int waiting, int blocked, int tooLong, int done) = scheduler.Counts();
        Assert.AreEqual((0, 0, 0, 0), (running, waiting, blocked, tooLong));
        Assert.IsGreaterThanOrEqualTo(1, done, "the windows grew to the whole solution");
        Assert.Contains((0, 500), known.Searched);
    }

    [TestMethod]
    public void TooLong_EndsTheGroup()
    {
        var scheduler = new SiteScheduler(0, 5, maxWindow: 30);
        scheduler.Rebuild(1000, [(100, 120), (500, 540)]);
        var known = new Knowledge();

        SiteJob job = Next(scheduler, known);
        Assert.AreEqual((100, 120), (job.Start, job.End), "the 40-move site is over the limit at once");
        known.Searched.Add((job.Start, job.End));
        scheduler.Complete(job, SiteOutcome.NoShortcut);

        job = Next(scheduler, known);
        Assert.AreEqual((95, 125), (job.Start, job.End));
        known.Searched.Add((job.Start, job.End));
        scheduler.Complete(job, SiteOutcome.NoShortcut);

        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(known.Status, out _));
        Assert.AreEqual(2, scheduler.Counts().TooLong);
    }

    [TestMethod]
    public void WholeSolutionSearched_IsDone()
    {
        var scheduler = new SiteScheduler(0, 50, 0);
        scheduler.Rebuild(60, [(20, 40)]);
        var known = new Knowledge();

        SiteJob job = Next(scheduler, known);
        known.Searched.Add((job.Start, job.End));
        scheduler.Complete(job, SiteOutcome.NoShortcut);
        job = Next(scheduler, known);
        Assert.AreEqual((0, 60), (job.Start, job.End), "clamped to the solution");
        known.Searched.Add((job.Start, job.End));
        scheduler.Complete(job, SiteOutcome.NoShortcut);

        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(known.Status, out _));
        Assert.AreEqual(1, scheduler.Counts().Done);
    }

    [TestMethod]
    public void Splice_ShiftsRunningJobs_AndRebuildRestartsTheOthers()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(100, 120), (300, 340), (700, 705)]);
        var known = new Knowledge();

        SiteJob small = Next(scheduler, known);   // [700..705]
        SiteJob mid = Next(scheduler, known);     // [100..120]
        known.Searched.Add((small.Start, small.End));
        scheduler.Complete(small, SiteOutcome.NoShortcut);
        SiteJob small2 = Next(scheduler, known);  // [698..707], pad 2
        Assert.AreEqual(2, small2.Pad);

        // mid found 4 moves shorter: splice, the running [698..707] moves to [694..703].
        scheduler.Complete(mid, SiteOutcome.Shortcut);
        scheduler.Splice(100, 120, 16);
        Assert.AreEqual(996, scheduler.Length);
        Assert.AreEqual((694, 703), (scheduler.Current(small2.Id)!.Start, scheduler.Current(small2.Id)!.End));

        // Rebuilt: the site inside the running window joins it, the others start over at pad 0.
        scheduler.Rebuild(996, [(100, 116), (296, 336), (696, 701)]);
        SiteJob next = Next(scheduler, known);
        Assert.AreEqual((100, 116, 0), (next.Start, next.End, next.Pad));
        Assert.HasCount(2, scheduler.Running);
        StringAssert.Contains(scheduler.Describe(), "3 site(s) -> 3 group(s): 2 running, 1 waiting");
    }

    [TestMethod]
    public void Splice_ThroughARunningWindow_IsABug()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, [(100, 120)]);
        _ = Next(scheduler, new Knowledge());

        Assert.ThrowsExactly<InvalidOperationException>(() => scheduler.Splice(110, 130, 10));
    }

    [TestMethod]
    public void NoSites_Done()
    {
        var scheduler = new SiteScheduler(0, 2, 0);
        scheduler.Rebuild(1000, []);

        Assert.AreEqual(SiteNext.Done, scheduler.TryNext(new Knowledge().Status, out _));
    }
}
