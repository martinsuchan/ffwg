using System.Collections.Concurrent;
using System.Text.RegularExpressions;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// <see cref="WindowOptions.Symbols"/>: windows only where just the given fish
/// move, searched with only their moves. On windoze (one couple at a time, by the
/// level script) <c>udlrUDLR</c> must leave the extra couple's part and every
/// window across a hand-over alone, so whatever it splices stays playable.
/// </summary>
[TestClass]
public sealed class WindowSymbolsTests
{
    [TestMethod]
    public void Windoze_NormalFishOnly_NeverTouchesTheBonusPart()
    {
        Level level = TestCorpus.Instance.LoadLevel("windoze");
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution("windoze", out string original));
        const string normal = "udlrUDLR";

        var windows = new ConcurrentBag<WindowReport>();
        OptimizeResult result = new WindowOptimizer(level).Optimize(original, new WindowOptions
        {
            Window = 12,
            Stride = 12,
            NodeLimit = 100_000,
            Threads = 2,
            Symbols = normal,
            WindowDone = windows.Add,
        });

        // Only windows of normal-fish moves were searched (the original's 163-326
        // are the extra couple's, so windows overlapping them are skipped).
        Assert.IsNotEmpty(windows);
        foreach (WindowReport w in windows.Where(w => w.Pass == 1))
        {
            Assert.IsTrue(w.End <= 163 || w.Start >= 327, $"window [{w.Start}..{w.End}] overlaps the bonus part");
        }

        int all = (original.Length - 12) / 12 + 1 + ((original.Length - 12) % 12 != 0 ? 1 : 0);
        Assert.IsLessThan(all, windows.Count(w => w.Pass == 1), "windows with extra-fish moves are skipped");

        // The extra couple's moves are still one block, unchanged, and it solves.
        MatchCollection extra = Regex.Matches(result.Moves, "[wxyzWXYZ]+");
        Assert.HasCount(1, extra);
        Assert.AreEqual(original.Substring(163, 164), extra[0].Value);
        Assert.IsTrue(SolutionValidator.Validate(new Room(level), result.Moves).Solved);
    }
}
