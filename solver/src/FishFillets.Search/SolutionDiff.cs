using FishFillets.Physics;

namespace FishFillets.Search;

/// <summary>
/// One place where two solutions differ: from a state both pass through, the current
/// solution plays moves [<paramref name="Start"/>, <paramref name="End"/>) and the
/// reference [<paramref name="RefStart"/>, <paramref name="RefEnd"/>) to the next state
/// both share. <paramref name="Closed"/> is false for a tail whose final states differ.
/// </summary>
public readonly record struct DiffSite(int Start, int End, int RefStart, int RefEnd, bool Closed)
{
    /// <summary>Current moves minus reference moves in this site (negative: the current one is shorter here).</summary>
    public int LengthDelta => (End - Start) - (RefEnd - RefStart);
}

/// <summary>
/// Lines two solutions of one level up by the <b>states</b> they pass through, not by
/// their move strings - the solver's twin of the web compare view
/// (web/src/game/SolutionDiff.ts, root docs/086). A longest common subsequence of the
/// two state-key traces (<see cref="SolutionTrace"/>) gives the states both pass
/// through, in order; between two consecutive ones either both play the same single
/// move or they differ. Each difference is a site: a window from one shared state to
/// another, in the current solution's coordinates - exactly what a window
/// [Start, End] means to <see cref="WindowOptimizer"/> (States[Start] to States[End]).
/// Where the reference is longer, the shorter current stretch is the one a deeper
/// window search around it may still shorten.
/// </summary>
public static class SolutionDiff
{
    /// <summary>
    /// The sites where <paramref name="current"/> differs from <paramref name="reference"/>,
    /// both solutions of <paramref name="level"/>, sorted and non-overlapping, in
    /// current coordinates.
    /// </summary>
    public static IReadOnlyList<(int Start, int End)> Sites(Level level, string current, string reference) =>
        Project(Diff(level, current, reference));

    /// <summary>As <see cref="Sites(Level, string, string)"/>, on precomputed state-key traces (n+1 and m+1 keys).</summary>
    public static IReadOnlyList<(int Start, int End)> Sites(IReadOnlyList<string> currentKeys, IReadOnlyList<string> referenceKeys) =>
        Project(Diff(currentKeys, referenceKeys));

    /// <summary>The sites with both solutions' spans. Throws <see cref="ArgumentException"/> unless both solve the level.</summary>
    public static IReadOnlyList<DiffSite> Diff(Level level, string current, string reference)
    {
        var trace = new SolutionTrace(level);
        if (!trace.Solves(current))
        {
            throw new ArgumentException("the current solution does not solve the level", nameof(current));
        }

        if (!trace.Solves(reference))
        {
            throw new ArgumentException("the reference does not solve the level", nameof(reference));
        }

        return Diff(trace.Trace(current), trace.Trace(reference));
    }

    /// <summary>
    /// The sites between two state-key traces (keys[i] = the state before move i, keys[^1]
    /// = the final state). Diffs that meet in one shared state are merged into one: a
    /// lone coinciding state inside a replaced stretch is a sync point, not a stretch
    /// both play alike (as the web view). Unmatched final states give an open last site.
    /// </summary>
    public static IReadOnlyList<DiffSite> Diff(IReadOnlyList<string> currentKeys, IReadOnlyList<string> referenceKeys)
    {
        ArgumentOutOfRangeException.ThrowIfZero(currentKeys.Count, nameof(currentKeys));
        ArgumentOutOfRangeException.ThrowIfZero(referenceKeys.Count, nameof(referenceKeys));
        int n = currentKeys.Count - 1, m = referenceKeys.Count - 1;
        List<(int I, int J)> matches = CommonStates(currentKeys, referenceKeys);

        var sites = new List<DiffSite>();
        void Push(int a0, int a1, int b0, int b1, bool closed)
        {
            if (sites.Count > 0 && sites[^1].End == a0 && sites[^1].RefEnd == b0)
            {
                sites[^1] = sites[^1] with { End = a1, RefEnd = b1, Closed = closed };
            }
            else
            {
                sites.Add(new DiffSite(a0, a1, b0, b1, closed));
            }
        }

        // Both start in the level's initial state, so (0, 0) should match; if not,
        // everything up to the first shared state differs.
        (int pi, int pj) = matches.Count > 0 ? matches[0] : (0, 0);
        if (pi != 0 || pj != 0)
        {
            sites.Add(new DiffSite(0, pi, 0, pj, true));
        }

        for (int k = 1; k < matches.Count; k++)
        {
            (int i, int j) = matches[k];
            if (i != pi + 1 || j != pj + 1)
            {
                Push(pi, i, pj, j, true);
            }

            (pi, pj) = (i, j);
        }

        if (pi < n || pj < m)
        {
            Push(pi, n, pj, m, false);
        }

        return sites;
    }

    private static List<(int Start, int End)> Project(IReadOnlyList<DiffSite> sites) =>
        sites.Select(s => (s.Start, s.End)).ToList();

    /// <summary>
    /// Index pairs (i, j) with a[i] == b[j] forming a longest common subsequence,
    /// ascending in both. The common prefix and suffix are trimmed first (for an
    /// optimised solution that is most of it); the middle is a plain O(n·m) DP over
    /// interned keys with a one-byte direction table - map's 2001×2127 is 4 MB.
    /// </summary>
    internal static List<(int I, int J)> CommonStates(IReadOnlyList<string> a, IReadOnlyList<string> b)
    {
        var ids = new Dictionary<string, int>(StringComparer.Ordinal);
        int[] x = Intern(a), y = Intern(b);
        int lo = 0, aHi = x.Length, bHi = y.Length;
        var head = new List<(int, int)>();
        while (lo < aHi && lo < bHi && x[lo] == y[lo])
        {
            head.Add((lo, lo));
            lo++;
        }

        var tail = new List<(int, int)>();
        while (aHi > lo && bHi > lo && x[aHi - 1] == y[bHi - 1])
        {
            aHi--;
            bHi--;
            tail.Add((aHi, bHi));
        }

        // Middle: L(i, j) = LCS of x[i..aHi) and y[j..bHi), filled from the back so the
        // walk can run forward. Taking a match whenever the keys agree is always
        // optimal; otherwise the direction table says which side to skip.
        int rows = aHi - lo, cols = bHi - lo;
        var dir = new byte[(long)rows * cols];   // 0 = match, 1 = skip a's, 2 = skip b's
        var next = new int[cols + 1];
        var cur = new int[cols + 1];
        for (int i = rows - 1; i >= 0; i--)
        {
            for (int j = cols - 1; j >= 0; j--)
            {
                long cell = (long)i * cols + j;
                if (x[lo + i] == y[lo + j])
                {
                    cur[j] = next[j + 1] + 1;
                    dir[cell] = 0;
                }
                else if (next[j] >= cur[j + 1])
                {
                    cur[j] = next[j];
                    dir[cell] = 1;
                }
                else
                {
                    cur[j] = cur[j + 1];
                    dir[cell] = 2;
                }
            }

            (next, cur) = (cur, next);
        }

        var result = head;
        for (int i = 0, j = 0; i < rows && j < cols;)
        {
            switch (dir[(long)i * cols + j])
            {
                case 0:
                    result.Add((lo + i, lo + j));
                    i++;
                    j++;
                    break;
                case 1:
                    i++;
                    break;
                default:
                    j++;
                    break;
            }
        }

        tail.Reverse();
        result.AddRange(tail);
        return result;

        int[] Intern(IReadOnlyList<string> keys)
        {
            var r = new int[keys.Count];
            for (int i = 0; i < r.Length; i++)
            {
                if (!ids.TryGetValue(keys[i], out int id))
                {
                    ids[keys[i]] = id = ids.Count;
                }

                r[i] = id;
            }

            return r;
        }
    }
}
