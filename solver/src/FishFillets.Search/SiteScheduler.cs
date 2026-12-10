using System.Globalization;
using System.Text;

namespace FishFillets.Search;

/// <summary>
/// One window handed out by <see cref="SiteScheduler"/>: <c>[Start, End]</c> in the
/// current trajectory's indices, around the group of sites <c>[SpanStart, SpanEnd]</c>
/// padded by <see cref="Pad"/> on each side (clamped to the solution). <see cref="Sites"/>
/// counts the sites in the group; <see cref="FirstSite"/>..<see cref="LastSite"/> are their
/// numbers (1-based, by position at the last rebuild), for the console.
/// </summary>
public sealed record SiteJob(int Id, int Start, int End, int SpanStart, int SpanEnd, int Pad, int Sites, int FirstSite, int LastSite)
{
    public int Length => End - Start;

    /// <summary><c>site 3</c> or <c>sites 2-4</c>.</summary>
    public string Label => FirstSite == LastSite
        ? string.Create(CultureInfo.InvariantCulture, $"site {FirstSite}")
        : string.Create(CultureInfo.InvariantCulture, $"sites {FirstSite}-{LastSite}");
}

/// <summary>What the caller knows about a window, by its rooms: see <see cref="SiteScheduler.TryNext"/>.</summary>
public enum SiteWindowStatus
{
    /// <summary>Not searched yet.</summary>
    New,

    /// <summary>Searched before (this run or <c>--state</c>) and holds no shortcut: the group climbs past it at once.</summary>
    Searched,

    /// <summary>It is, or contains, a window that hit a per-window limit: the group grows no further.</summary>
    Blocked,
}

/// <summary>How a job handed out by <see cref="SiteScheduler.TryNext"/> ended.</summary>
public enum SiteOutcome
{
    /// <summary>Searched, no shortcut: the group's next window (one pad step wider) becomes available.</summary>
    NoShortcut,

    /// <summary>Hit a per-window limit: the group is blocked and grows no further.</summary>
    Limit,

    /// <summary>Found a shortcut that was spliced in: the group goes; the caller splices and rebuilds.</summary>
    Shortcut,

    /// <summary>Stopped by the run's time limit, or discarded: the group stays at this window.</summary>
    Stopped,
}

/// <summary>What <see cref="SiteScheduler.TryNext"/> found.</summary>
public enum SiteNext
{
    /// <summary>A job to run.</summary>
    Job,

    /// <summary>Nothing to start now, but a running job may make something available.</summary>
    Wait,

    /// <summary>Nothing running and nothing to start: the climb is over.</summary>
    Done,
}

/// <summary>
/// The decisions of <c>improve --deep</c> (solver/docs/032, "per-site scheduling"),
/// without threads or search, so they can be tested on their own. Each group of
/// sites climbs independently: its window is its span padded by its own pad; a
/// window that holds no shortcut makes the next one (one <c>padStep</c> wider per
/// side) available at once, a window that hits a per-window limit ends the group.
/// The workers never wait for each other to finish a round: whoever is free takes
/// the shortest available window, so cheap windows climb fast while a big one runs.
///
/// <para><b>Rules</b>, applied by <see cref="TryNext"/> until nothing changes:</para>
/// <list type="bullet">
/// <item>An idle group whose window is longer than <c>maxWindow</c> is <i>too long</i>,
/// one whose window is (or contains) a blocked one is <i>blocked</i>; both are final
/// and take no part in merging (a neighbour may overlap their windows).</item>
/// <item>An idle group whose window was already searched climbs at once; a searched
/// window that is the whole solution leaves nothing to grow: <i>done</i>.</item>
/// <item>Idle groups whose windows overlap merge: the union of their spans, at the
/// smaller of their pads. Windows that only touch stay apart, since their shortcuts
/// splice independently.</item>
/// <item>A job is started only if its window overlaps no running job's window, so
/// windows in flight never overlap: a splice of one leaves the others' rooms intact.
/// A group overlapping a running window waits until that job ends.</item>
/// <item>Of the startable groups, the shortest window goes first (then the leftmost).</item>
/// </list>
///
/// <para>Indices are the current solution's. After a splice the caller reports it
/// (<see cref="Splice"/>, which shifts the running windows past it) and rebuilds the
/// groups from the new sites (<see cref="Rebuild"/>): every idle group starts again
/// at the start pad, and the windows it already searched are passed at once.</para>
/// </summary>
public sealed class SiteScheduler
{
    private enum GroupState
    {
        Idle,
        Running,
        Blocked,
        TooLong,
        Done,
    }

    private sealed class Group
    {
        public int SpanStart;
        public int SpanEnd;
        public int Pad;
        public int Sites;
        public int FirstSite;
        public int LastSite;
        public GroupState State;
        public SiteJob? Job;
    }

    private readonly int _startPad;
    private readonly int _padStep;
    private readonly int _maxWindow;
    private List<Group> _groups = [];
    private int _jobs;

    /// <param name="startPad">The pad every group starts at (and starts again at after a splice).</param>
    /// <param name="padStep">Moves added on each side when a group climbs; at least 1.</param>
    /// <param name="maxWindow">Longest window started; 0 or less (or int.MaxValue) for no limit.</param>
    public SiteScheduler(int startPad, int padStep, int maxWindow)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(startPad);
        _startPad = startPad;
        _padStep = Math.Max(1, padStep);
        _maxWindow = maxWindow > 0 ? maxWindow : int.MaxValue;
    }

    /// <summary>The current solution's length in moves.</summary>
    public int Length { get; private set; }

    /// <summary>The jobs running now, in their current indices.</summary>
    public IReadOnlyList<SiteJob> Running => [.. _groups.Where(g => g.State == GroupState.Running).Select(g => g.Job!)];

    /// <summary>The running job with this id, in its current indices, or null.</summary>
    public SiteJob? Current(int id) => _groups.FirstOrDefault(g => g.Job?.Id == id)?.Job;

    /// <summary>
    /// The groups afresh from <paramref name="sites"/> (spans of the current solution,
    /// any order). The running jobs stay; a site inside a running window belongs to
    /// that job's group. Every other site gets its own group at the start pad; they
    /// merge in <see cref="TryNext"/>. Blocked, too-long and done groups are forgotten:
    /// the caller's window knowledge blocks them again if they still are.
    /// </summary>
    public void Rebuild(int length, IReadOnlyList<(int Start, int End)> sites)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(length);
        Length = length;
        List<Group> running = [.. _groups.Where(g => g.State == GroupState.Running)];
        foreach (Group r in running)
        {
            r.Sites = 0;
        }

        var groups = new List<Group>(running);
        var sorted = sites
            .Select(s => (Start: Math.Clamp(Math.Min(s.Start, s.End), 0, length), End: Math.Clamp(Math.Max(s.Start, s.End), 0, length)))
            .OrderBy(s => s.Start).ThenBy(s => s.End).ToList();
        for (int k = 0; k < sorted.Count; k++)
        {
            (int start, int end) = sorted[k];
            int number = k + 1;
            Group? owner = running.FirstOrDefault(r => r.Job!.Start <= start && end <= r.Job.End);
            if (owner is not null)
            {
                if (owner.Sites == 0)
                {
                    owner.FirstSite = number;
                }

                owner.LastSite = number;
                owner.Sites++;
                continue;
            }

            groups.Add(new Group
            {
                SpanStart = start, SpanEnd = end, Pad = _startPad, Sites = 1, FirstSite = number, LastSite = number, State = GroupState.Idle,
            });
        }

        foreach (Group r in running.Where(r => r.Sites == 0))
        {
            r.Sites = r.Job!.Sites; // its sites moved or went: keep the job's own count
        }

        _groups = groups;
    }

    /// <summary>
    /// Moves <c>[start, end)</c> were replaced by <paramref name="replacement"/> moves.
    /// Running windows after it shift by the change; one overlapping it is a bug (the
    /// scheduler never runs overlapping windows, and only a finished job splices).
    /// Call <see cref="Rebuild"/> next.
    /// </summary>
    public void Splice(int start, int end, int replacement)
    {
        int delta = replacement - (end - start);
        Length += delta;
        foreach (Group g in _groups.Where(g => g.State == GroupState.Running))
        {
            SiteJob job = g.Job!;
            if (job.Start >= end)
            {
                g.Job = job with { Start = job.Start + delta, End = job.End + delta, SpanStart = job.SpanStart + delta, SpanEnd = job.SpanEnd + delta };
                g.SpanStart += delta;
                g.SpanEnd += delta;
            }
            else if (job.End > start)
            {
                throw new InvalidOperationException($"running window [{job.Start}..{job.End}] overlaps the splice [{start}..{end}]");
            }
        }
    }

    /// <summary>
    /// Settles the groups (climb past searched windows, block, merge; see the class
    /// remarks) and starts the shortest startable window, if any.
    /// </summary>
    /// <param name="status">What is known about the window <c>[start, end]</c> of the current solution.</param>
    /// <param name="job">The job started, when the result is <see cref="SiteNext.Job"/>.</param>
    public SiteNext TryNext(Func<int, int, SiteWindowStatus> status, out SiteJob? job)
    {
        ArgumentNullException.ThrowIfNull(status);
        Settle(status);

        List<(int Start, int End)> running = [.. _groups.Where(g => g.State == GroupState.Running).Select(g => (g.Job!.Start, g.Job.End))];
        Group? best = null;
        (int Start, int End) bestWindow = default;
        foreach (Group g in _groups.Where(g => g.State == GroupState.Idle))
        {
            (int s, int e) = Window(g);
            if (running.Exists(r => s < r.End && r.Start < e))
            {
                continue;
            }

            if (best is null || e - s < bestWindow.End - bestWindow.Start || (e - s == bestWindow.End - bestWindow.Start && s < bestWindow.Start))
            {
                best = g;
                bestWindow = (s, e);
            }
        }

        if (best is not null)
        {
            job = new SiteJob(++_jobs, bestWindow.Start, bestWindow.End, best.SpanStart, best.SpanEnd, best.Pad, best.Sites, best.FirstSite, best.LastSite);
            best.State = GroupState.Running;
            best.Job = job;
            return SiteNext.Job;
        }

        job = null;
        return running.Count > 0 ? SiteNext.Wait : SiteNext.Done;
    }

    /// <summary>
    /// The job with this id ended so (see <see cref="SiteOutcome"/>). An unknown id
    /// (a job a rebuild could not place) is ignored.
    /// </summary>
    public void Complete(SiteJob job, SiteOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(job);
        Group? g = _groups.FirstOrDefault(x => x.State == GroupState.Running && x.Job!.Id == job.Id);
        if (g is null)
        {
            return;
        }

        SiteJob current = g.Job!;
        g.Job = null;
        switch (outcome)
        {
            case SiteOutcome.NoShortcut:
                if (current.Start == 0 && current.End == Length)
                {
                    g.State = GroupState.Done;
                }
                else
                {
                    g.State = GroupState.Idle;
                    g.Pad = current.Pad + _padStep;
                }

                break;
            case SiteOutcome.Limit:
                g.State = GroupState.Blocked;
                break;
            case SiteOutcome.Shortcut:
                _groups.Remove(g);
                break;
            default:
                g.State = GroupState.Idle;
                break;
        }
    }

    /// <summary>
    /// The groups as one line: <c>4 site(s) -> 3 group(s): 1 running, 1 waiting, 1 blocked,
    /// 0 too long, 0 done: [81..134] 53 (pad 0, running), ...</c>. Call it after
    /// <see cref="TryNext"/>, which settles them.
    /// </summary>
    public string Describe()
    {
        int sites = _groups.Sum(g => g.Sites);
        int Count(GroupState state) => _groups.Count(g => g.State == state);
        var line = new StringBuilder();
        line.Append(CultureInfo.InvariantCulture,
            $"{sites} site(s) -> {_groups.Count} group(s): {Count(GroupState.Running)} running, {Count(GroupState.Idle)} waiting, "
            + $"{Count(GroupState.Blocked)} blocked, {Count(GroupState.TooLong)} too long, {Count(GroupState.Done)} done");
        List<Group> live = [.. _groups.Where(g => g.State is GroupState.Running or GroupState.Idle).OrderBy(g => Window(g).Start)];
        if (live.Count > 0)
        {
            line.Append(": ");
            line.AppendJoin(", ", live.Select(g =>
            {
                (int s, int e) = Window(g);
                return string.Create(CultureInfo.InvariantCulture,
                    $"[{s}..{e}] {e - s} (pad {g.Pad}{(g.State == GroupState.Running ? ", running" : "")})");
            }));
        }

        return line.ToString();
    }

    /// <summary>The counts <see cref="Describe"/> prints: groups running, waiting, blocked, too long, done.</summary>
    public (int Running, int Waiting, int Blocked, int TooLong, int Done) Counts() =>
        (_groups.Count(g => g.State == GroupState.Running), _groups.Count(g => g.State == GroupState.Idle),
         _groups.Count(g => g.State == GroupState.Blocked), _groups.Count(g => g.State == GroupState.TooLong),
         _groups.Count(g => g.State == GroupState.Done));

    private (int Start, int End) Window(Group g) => g.State == GroupState.Running
        ? (g.Job!.Start, g.Job.End)
        : (Math.Max(0, g.SpanStart - g.Pad), Math.Min(Length, g.SpanEnd + g.Pad));

    private void Settle(Func<int, int, SiteWindowStatus> status)
    {
        // Each change climbs a pad (a window only grows, up to the whole solution),
        // ends a group or merges two, so this stops.
        for (bool changed = true; changed;)
        {
            changed = false;
            foreach (Group g in _groups.Where(g => g.State == GroupState.Idle))
            {
                (int s, int e) = Window(g);
                if (e - s > _maxWindow)
                {
                    g.State = GroupState.TooLong;
                    continue;
                }

                // Shorter than 2 moves: nothing to shorten, as if searched.
                SiteWindowStatus known = e - s < 2 ? SiteWindowStatus.Searched : status(s, e);
                if (known == SiteWindowStatus.Blocked)
                {
                    g.State = GroupState.Blocked;
                }
                else if (known == SiteWindowStatus.Searched)
                {
                    if (s == 0 && e == Length)
                    {
                        g.State = GroupState.Done;
                    }
                    else
                    {
                        g.Pad += _padStep;
                        changed = true;
                    }
                }
            }

            // Overlapping idle windows merge, left to right; the merged window may
            // reach the next one too, which the next sweep of this loop catches.
            List<Group> idle = [.. _groups.Where(g => g.State == GroupState.Idle).OrderBy(g => Window(g).Start).ThenBy(g => Window(g).End)];
            for (int k = 1; k < idle.Count; k++)
            {
                Group cur = idle[k - 1], next = idle[k];
                if (Window(next).Start < Window(cur).End)
                {
                    next.SpanStart = Math.Min(cur.SpanStart, next.SpanStart);
                    next.SpanEnd = Math.Max(cur.SpanEnd, next.SpanEnd);
                    next.Pad = Math.Min(cur.Pad, next.Pad);
                    next.Sites += cur.Sites;
                    next.FirstSite = Math.Min(cur.FirstSite, next.FirstSite);
                    next.LastSite = Math.Max(cur.LastSite, next.LastSite);
                    _groups.Remove(cur);
                    changed = true;
                }
            }
        }
    }
}
