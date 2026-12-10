using System.Globalization;

using FishFillets.Search;

namespace FishFillets.Cli;

/// <summary>
/// The bookkeeping of <c>improve --deep</c> (solver/docs/032) that is not the search:
/// the windows that hit a per-window limit, and the manual <c>--sites</c> and how they
/// follow the solution through splices.
///
/// <para>A blocked window is kept by its two rooms (the first two parts of its id,
/// <c>startKey|endKey|length</c>), not by its indices, so it stays blocked when a
/// splice before it moves it along the solution. A window that contains it would
/// need at least as much memory, time or nodes, so <see cref="SiteScheduler"/> starts
/// no such window: that is how one site stops growing while the others go on.</para>
///
/// <para>Thread-safe: the workers report limits concurrently.</para>
/// </summary>
public sealed class DeepRun
{
    private readonly HashSet<(string Start, string End)> _blocked = [];
    private readonly object _gate = new();

    /// <summary>Windows blocked so far.</summary>
    public int Blocked
    {
        get
        {
            lock (_gate)
            {
                return _blocked.Count;
            }
        }
    }

    /// <summary>The window's two rooms: the parts of its id before the length.</summary>
    public static (string Start, string End) Ends(string id)
    {
        int first = id.IndexOf('|', StringComparison.Ordinal);
        int last = id.LastIndexOf('|');
        return first < 0 || last <= first ? (id, id) : (id[..first], id[(first + 1)..last]);
    }

    /// <summary>Remembers the window with this id as blocked: it hit a per-window limit.</summary>
    public void Block(string id)
    {
        lock (_gate)
        {
            _blocked.Add(Ends(id));
        }
    }

    /// <summary>
    /// The test <see cref="SiteClimbOptions.ContainsBlocked"/> asks for, for the trajectory with these state
    /// keys (one per prefix, as the optimiser's): whether <c>[i, j]</c> contains a
    /// blocked window, i.e. one whose start room lies at or after <c>i</c> and whose
    /// end room at or before <c>j</c>. The blocked windows are located once, here:
    /// a start at its first occurrence, an end at its first occurrence after the
    /// start. One whose rooms no longer both appear (a splice went through it) is
    /// gone, and blocks nothing.
    /// </summary>
    public Func<int, int, bool> ContainsBlocked(IReadOnlyList<string> keys)
    {
        (string Start, string End)[] blocked;
        lock (_gate)
        {
            blocked = [.. _blocked];
        }

        if (blocked.Length == 0)
        {
            return static (_, _) => false;
        }

        var positions = new Dictionary<string, List<int>>(StringComparer.Ordinal);
        for (int i = 0; i < keys.Count; i++)
        {
            if (!positions.TryGetValue(keys[i], out List<int>? at))
            {
                positions[keys[i]] = at = [];
            }

            at.Add(i);
        }

        var spans = new List<(int Start, int End)>();
        foreach ((string start, string end) in blocked)
        {
            if (positions.TryGetValue(start, out List<int>? starts) && positions.TryGetValue(end, out List<int>? ends))
            {
                int s = starts[0];
                int e = ends.FirstOrDefault(x => x > s, -1);
                if (e > s)
                {
                    spans.Add((s, e));
                }
            }
        }

        return (i, j) => spans.Exists(b => i <= b.Start && b.End <= j);
    }

    /// <summary>
    /// Parses <c>--sites a-b,c-d</c>: spans of trajectory indices, each <c>0 ≤ a &lt; b ≤ length</c>.
    /// Throws <see cref="FormatException"/> with a message fit for the console.
    /// </summary>
    public static IReadOnlyList<(int Start, int End)> ParseSites(string text, int length)
    {
        var sites = new List<(int Start, int End)>();
        foreach (string part in text.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            string[] ends = part.Split('-');
            if (ends.Length != 2
                || !int.TryParse(ends[0], NumberStyles.None, CultureInfo.InvariantCulture, out int a)
                || !int.TryParse(ends[1], NumberStyles.None, CultureInfo.InvariantCulture, out int b))
            {
                throw new FormatException($"--sites: '{part}' is not a span a-b");
            }

            if (a >= b || b > length)
            {
                throw new FormatException($"--sites: {part} must have start < end <= {length} (the solution's length)");
            }

            sites.Add((a, b));
        }

        if (sites.Count == 0)
        {
            throw new FormatException("--sites: no spans given (expected a-b,c-d)");
        }

        return sites;
    }

    /// <summary>
    /// Carries spans of the <b>starting</b> solution over to the current one, given
    /// <paramref name="diff"/> = <see cref="SolutionDiff.Diff(FishFillets.Physics.Level, string, string)"/>
    /// of the current solution against the starting one. Between the diff's sites
    /// the two play the same moves, so an index there only shifts by the length the
    /// sites before it gained or lost. An index inside a site (a stretch a splice
    /// replaced) widens to that site's ends: a span's start goes to its start, a
    /// span's end to its end, so a site that was itself shortened stays covered by
    /// the new moves instead of being lost.
    /// </summary>
    public static IReadOnlyList<(int Start, int End)> MapSites(
        IReadOnlyList<DiffSite> diff, IReadOnlyList<(int Start, int End)> sites, int length)
    {
        int Map(int x, bool end)
        {
            int offset = 0;
            foreach (DiffSite d in diff)
            {
                if (x <= d.RefStart)
                {
                    break;
                }

                if (x < d.RefEnd)
                {
                    return end ? d.End : d.Start;
                }

                offset += d.LengthDelta;
            }

            return Math.Clamp(x + offset, 0, length);
        }

        return [.. sites.Select(s => (Map(s.Start, end: false), Map(s.End, end: true)))];
    }
}
