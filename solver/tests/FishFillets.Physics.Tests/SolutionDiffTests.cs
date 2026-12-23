using System.Globalization;

using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// <see cref="SolutionDiff"/>: two solutions lined up by the states they pass through;
/// the places they differ, as windows in the current solution's coordinates.
/// </summary>
[TestClass]
public sealed class SolutionDiffTests
{
    public TestContext TestContext { get; set; } = null!;

    /// <summary>Each letter one state key; "abc" = 3 states, 2 moves.</summary>
    private static string[] K(string states) => states.Select(c => c.ToString()).ToArray();

    private static string Show(IReadOnlyList<(int Start, int End)> sites) =>
        string.Join(" ", sites.Select(s => string.Create(CultureInfo.InvariantCulture, $"[{s.Start}..{s.End}]")));

    [TestMethod]
    public void Identical_HasNoSites() =>
        Assert.IsEmpty(SolutionDiff.Sites(K("abcdef"), K("abcdef")));

    [TestMethod]
    public void ReplacedRun_IsOneSiteBetweenTheSharedStates()
    {
        // c,d replaced by x,y,z: shared b (2nd state) and e.
        IReadOnlyList<DiffSite> d = SolutionDiff.Diff(K("abcdef"), K("abxyzef"));
        Assert.HasCount(1, d);
        Assert.AreEqual(new DiffSite(1, 4, 1, 5, true), d[0]);
        Assert.AreEqual(-1, d[0].LengthDelta);
    }

    [TestMethod]
    public void InsertionAndDeletion_AreSites()
    {
        // Current takes a detour through x: one move becomes two.
        Assert.AreEqual("[1..3]", Show(SolutionDiff.Sites(K("abxcd"), K("abcd"))));
        // Current skips c: two moves become one - a site of a single move.
        IReadOnlyList<DiffSite> d = SolutionDiff.Diff(K("abd"), K("abcd"));
        Assert.HasCount(1, d);
        Assert.AreEqual(new DiffSite(1, 2, 1, 3, true), d[0]);
    }

    [TestMethod]
    public void UnmatchedEnd_IsAnOpenSite()
    {
        IReadOnlyList<DiffSite> d = SolutionDiff.Diff(K("abcxy"), K("abcz"));
        Assert.HasCount(1, d);
        Assert.AreEqual(new DiffSite(2, 4, 2, 3, false), d[0]);
    }

    [TestMethod]
    public void DiffsMeetingInOneSharedState_Merge()
    {
        // Two replacements around the lone shared state c.
        Assert.AreEqual("[1..5]", Show(SolutionDiff.Sites(K("abxcyde"), K("abpcqde"))));
    }

    [TestMethod]
    public void DiffsSeparatedBySharedMoves_StaySeparate()
    {
        // c->d is one move both play alike between the two replacements.
        Assert.AreEqual("[1..3] [4..6]", Show(SolutionDiff.Sites(K("abxcdyef"), K("abpcdqef"))));
    }

    /// <summary>The levels whose original a shorter solution replaced (legacy/solution/old).</summary>
    public static IEnumerable<object[]> ImprovedLevels() => SmoothTests.ImprovedLevels();

    /// <summary>
    /// Every shorter solution against the game's original: the sites lie inside it,
    /// sorted and apart; each closed one starts and ends in a state both pass through;
    /// and the sites account for the whole length difference.
    /// </summary>
    [TestMethod]
    [DynamicData(nameof(ImprovedLevels))]
    public void ImprovedSolution_AgainstTheOriginal(string level)
    {
        Corpus c = TestCorpus.Instance;
        Assert.IsTrue(c.TryReadSolution(level, out string current));
        string reference = TestCorpus.Solution(level);
        Level lvl = c.LoadLevel(level);
        var trace = new SolutionTrace(lvl);
        string[] cur = trace.Trace(current), refKeys = trace.Trace(reference);

        IReadOnlyList<DiffSite> sites = SolutionDiff.Diff(lvl, current, reference);
        TestContext.WriteLine($"{level}: {current.Length} vs {reference.Length}: " + string.Join(" ", sites.Select(s =>
            string.Create(CultureInfo.InvariantCulture, $"[{s.Start}..{s.End}] {s.End - s.Start} vs {s.RefEnd - s.RefStart}{(s.Closed ? "" : " open")}"))));

        Assert.IsNotEmpty(sites, $"{level}: no sites");
        int prevEnd = 0;
        foreach (DiffSite s in sites)
        {
            Assert.IsTrue(s.Start >= prevEnd && s.Start <= s.End && s.End <= current.Length, $"{level}: bad site {s}");
            Assert.IsTrue(s.RefStart <= s.RefEnd && s.RefEnd <= reference.Length, $"{level}: bad reference span {s}");
            Assert.AreEqual(cur[s.Start], refKeys[s.RefStart], $"{level}: {s} does not start in a shared state");
            if (s.Closed)
            {
                Assert.AreEqual(cur[s.End], refKeys[s.RefEnd], $"{level}: {s} does not end in a shared state");
            }

            prevEnd = s.End;
        }

        Assert.AreEqual(current.Length - reference.Length, sites.Sum(s => s.LengthDelta), $"{level}: length difference");
        Assert.HasCount(sites.Count, SolutionDiff.Sites(lvl, current, reference));
    }

    /// <summary>redhat's shortcuts are two replaced stretches, each four moves shorter.</summary>
    [TestMethod]
    public void Redhat_IsTwoSites_FourShorterEach()
    {
        Corpus c = TestCorpus.Instance;
        Assert.IsTrue(c.TryReadSolution("redhat", out string current));
        IReadOnlyList<DiffSite> sites = SolutionDiff.Diff(c.LoadLevel("redhat"), current, TestCorpus.Solution("redhat"));
        Assert.HasCount(2, sites);
        Assert.IsTrue(sites.All(s => s.LengthDelta == -4), "each four moves shorter");
    }

    /// <summary>map's solution ends with identical items traded places; merged twins still match the end.</summary>
    [TestMethod]
    public void Map_HasNoOpenSite()
    {
        Corpus c = TestCorpus.Instance;
        Assert.IsTrue(c.TryReadSolution("map", out string current));
        IReadOnlyList<DiffSite> sites = SolutionDiff.Diff(c.LoadLevel("map"), current, TestCorpus.Solution("map"));
        Assert.IsTrue(sites.All(s => s.Closed), "map: open site");
    }
}
