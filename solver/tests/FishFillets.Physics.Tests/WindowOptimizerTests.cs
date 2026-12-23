using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The window optimiser has two properties worth testing, and they need
/// different setups: that it never breaks a solution (easy to check on real
/// input), and that it actually finds savings (needs input with a known,
/// deliberate detour, because the bundled solutions have none - see
/// solver/docs/003).
/// </summary>
[TestClass]
public sealed class WindowOptimizerTests
{
    /// <summary>
    /// A two-move detour that provably returns to the exact same state: turning
    /// against your facing and back moves the fish nowhere (Unit::goLeft/goRight
    /// only flips the side when you are not already facing that way), so it is a
    /// guaranteed no-op regardless of level or position.
    /// </summary>
    [TestMethod]
    [DataRow("cannons")]
    [DataRow("start")]
    public void RemovesADeliberateDetour(string levelName)
    {
        Level level = TestCorpus.Instance.LoadLevel(levelName);
        string original = TestCorpus.Solution(levelName);

        var room = new Room(level);
        bool facingLeft = room.Position(level.Units[0].Model).IsLeft;
        string detour = facingLeft ? "rl" : "lr";
        if (level.Units[0].Left != 'l')
        {
            detour = facingLeft
                ? $"{level.Units[0].Right}{level.Units[0].Left}"
                : $"{level.Units[0].Left}{level.Units[0].Right}";
        }

        string padded = detour + original;
        Assert.IsTrue(
            SolutionValidator.Validate(new Room(level), padded).Solved,
            "the padded solution should still solve the level - the detour must be a no-op");
        Assert.AreEqual(original.Length + 2, padded.Length);

        OptimizeResult result = new WindowOptimizer(level).Optimize(padded, window: 8);

        Assert.AreEqual(original.Length, result.Moves.Length, "the two wasted moves should have been removed");
        Assert.IsTrue(SolutionValidator.Validate(new Room(level), result.Moves).Solved);
    }

    [TestMethod]
    [DataRow("cannons")]
    [DataRow("gems")]
    public void NeverBreaksASolution(string levelName)
    {
        Level level = TestCorpus.Instance.LoadLevel(levelName);
        string original = TestCorpus.Solution(levelName);

        OptimizeResult result = new WindowOptimizer(level).Optimize(original, window: 10);

        Assert.IsLessThanOrEqualTo(original.Length, result.Moves.Length, "a result can never be longer");
        Assert.IsTrue(
            SolutionValidator.Validate(new Room(level), result.Moves).Solved,
            "the optimised solution must still solve the level");
    }

    [TestMethod]
    public void RejectsAMoveStringThatIsNotAValidSolution()
    {
        Level level = TestCorpus.Instance.LoadLevel("cannons");

        Assert.ThrowsExactly<InvalidOperationException>(
            () => new WindowOptimizer(level).Optimize("uuXuu", window: 4));
    }

    /// <summary>
    /// The <see cref="WindowOptions.Windows"/> hook searches exactly the windows it
    /// lists. redhat's bundled solution is 8 moves shorter than the archive's, by two
    /// local shortcuts of 4. For the second the rooms along the two differ from state 220
    /// to 247 of the original. A window around that finds the shortcut, a window elsewhere finds
    /// nothing. (The move strings differ only in [220, 246], but a window ending
    /// there misses the room the shortcut rejoins at, and saves 2.)
    /// </summary>
    [TestMethod]
    public void WindowProvider_SearchesOnlyTheListedWindows()
    {
        Level level = TestCorpus.Instance.LoadLevel("redhat");
        string original = TestCorpus.Solution("redhat");
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution("redhat", out string best));
        Assert.AreEqual(original.Length - 8, best.Length, "redhat: the bundled solution changed");

        int calls = 0;
        OptimizeResult covering = new WindowOptimizer(level).Optimize(original, new WindowOptions
        {
            Windows = (moves, keys) =>
            {
                calls++;
                Assert.HasCount(moves.Length + 1, keys);
                return moves.Length == original.Length ? [(218, 249)] : [];
            },
        });

        Assert.AreEqual(4, covering.Saved, $"{covering.Saved} moves saved");
        Assert.IsTrue(SolutionValidator.Validate(new Room(level), covering.Moves).Solved, "the result does not replay");
        Assert.AreEqual(2, calls, "re-asked after the pass that spliced");

        OptimizeResult elsewhere = new WindowOptimizer(level).Optimize(original, new WindowOptions
        {
            Windows = (_, _) => [(0, 24), (24, 24), (-1, 10), (0, 24)],
        });

        Assert.AreEqual(0, elsewhere.Saved);
        Assert.AreEqual(1, elsewhere.WindowsSearched, "the invalid and repeated windows are skipped");
    }

    /// <summary>
    /// <see cref="WindowOptimizer.OptimizeSites"/> on redhat's original, the sites being
    /// its diff against the bundled solution: the shorter site's own window (pad 0) finds
    /// its shortcut, it is spliced and reported at once. The other site is over the size limit.
    /// With a tiny node limit the same window hits the limit and its site is blocked.
    /// </summary>
    [TestMethod]
    public void OptimizeSites_SplicesTheSitesShortcut_AndBlocksOnALimit()
    {
        Level level = TestCorpus.Instance.LoadLevel("redhat");
        string original = TestCorpus.Solution("redhat");
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution("redhat", out string best));
        // The spliced path still differs from the bundled one in a few rooms (the
        // [231..237] left after the splice): it climbs there up to the size limit.
        var climb = new SiteClimbOptions { Sites = moves => SolutionDiff.Sites(level, moves, best), PadStep = 2, MaxWindow = 30 };

        var improved = new List<string>();
        var started = new List<SiteJob>();
        OptimizeResult found = new WindowOptimizer(level).OptimizeSites(
            original, new WindowOptions { Threads = 2, Improved = improved.Add }, climb with { Started = started.Add });

        Assert.AreEqual(4, found.Saved, $"{found.Saved} moves saved");
        Assert.IsTrue(SolutionValidator.Validate(new Room(level), found.Moves).Solved, "the result does not replay");
        Assert.AreEqual(1, found.WindowsImproved);
        CollectionAssert.AreEqual(new[] { found.Moves }, improved, "reported as soon as it was spliced");
        Assert.AreEqual((220, 247, 0), (started[0].Start, started[0].End, started[0].Pad), "the first window is the site itself");
        Assert.IsTrue(started.Skip(1).All(j => j.Length <= 30), "nothing over the size limit");

        var reports = new List<WindowReport>();
        OptimizeResult limited = new WindowOptimizer(level).OptimizeSites(
            original, new WindowOptions { NodeLimit = 10, WindowDone = reports.Add }, climb);

        Assert.AreEqual(0, limited.Saved);
        Assert.AreEqual(1, limited.WindowsSearched, "the site grows no further after its first window hit the limit");
        Assert.AreEqual(WindowOutcome.NodeLimit, reports.Single().Outcome);
    }
}
