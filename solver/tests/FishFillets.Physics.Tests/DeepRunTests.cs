using FishFillets.Cli;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary><c>improve --deep</c>'s bookkeeping (<see cref="DeepRun"/>): blocked windows, <c>--sites</c> parsing and mapping.</summary>
[TestClass]
public sealed class DeepRunTests
{
    // Trajectory keys k0..k20; a window id is startKey|endKey|length, as the optimiser builds it.
    private static readonly string[] Keys = [.. Enumerable.Range(0, 21).Select(i => $"k{i}")];

    [TestMethod]
    public void Ends_SplitsTheIdIntoItsRooms()
    {
        Assert.AreEqual(("a", "b"), DeepRun.Ends("a|b|12"));
    }

    [TestMethod]
    public void ContainsBlocked_OnlyWindowsAroundTheBlockedOne()
    {
        var run = new DeepRun();
        Func<int, int, bool> none = run.ContainsBlocked(Keys);
        Assert.IsFalse(none(0, 20));

        run.Block("k5|k9|4");
        Func<int, int, bool> contains = run.ContainsBlocked(Keys);
        Assert.IsTrue(contains(5, 9), "the blocked window itself");
        Assert.IsTrue(contains(2, 12));
        Assert.IsFalse(contains(6, 12), "starts after the blocked window's start");
        Assert.IsFalse(contains(2, 8), "ends before the blocked window's end");
        Assert.AreEqual(1, run.Blocked);
    }

    [TestMethod]
    public void ContainsBlocked_FollowsTheRoomsThroughASplice()
    {
        var run = new DeepRun();
        run.Block("k5|k9|4");

        // Three moves before it were spliced out: the same rooms, now at 2 and 6.
        string[] shorter = [.. Keys.Where((_, i) => i is not (1 or 2 or 3))];
        Func<int, int, bool> contains = run.ContainsBlocked(shorter);
        Assert.IsTrue(contains(2, 6));
        Assert.IsFalse(contains(3, 10));

        // A splice through it removed its start room: it blocks nothing any more.
        string[] through = [.. Keys.Where((_, i) => i != 5)];
        Assert.IsFalse(run.ContainsBlocked(through)(0, through.Length - 1));
    }

    [TestMethod]
    public void ParseSites_ReadsSpansAndRejectsBadOnes()
    {
        CollectionAssert.AreEqual(new[] { (3, 10), (40, 52) }, DeepRun.ParseSites("3-10, 40-52", 60).ToArray());
        Assert.ThrowsExactly<FormatException>(() => DeepRun.ParseSites("10-3", 60));
        Assert.ThrowsExactly<FormatException>(() => DeepRun.ParseSites("3-61", 60));
        Assert.ThrowsExactly<FormatException>(() => DeepRun.ParseSites("3", 60));
        Assert.ThrowsExactly<FormatException>(() => DeepRun.ParseSites("-1-4", 60));
        Assert.ThrowsExactly<FormatException>(() => DeepRun.ParseSites(",", 60));
    }

    [TestMethod]
    public void MapSites_ShiftsPastSplicesAndWidensOverThem()
    {
        // The current solution replaced the starting one's moves [20, 30) by 6
        // moves [20, 26): 4 shorter from there on.
        DiffSite[] diff = [new DiffSite(20, 26, 20, 30, Closed: true)];

        CollectionAssert.AreEqual(
            new[] { (5, 10), (36, 46), (20, 26), (15, 26), (20, 36) },
            DeepRun.MapSites(diff, [(5, 10), (40, 50), (20, 30), (15, 25), (25, 40)], 96).ToArray());
    }

    [TestMethod]
    public void MapSites_NoDiff_IsTheIdentity()
    {
        CollectionAssert.AreEqual(new[] { (3, 9) }, DeepRun.MapSites([], [(3, 9)], 50).ToArray());
    }
}
