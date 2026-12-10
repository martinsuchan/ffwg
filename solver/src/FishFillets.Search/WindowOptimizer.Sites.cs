using System.Diagnostics;
using System.Globalization;
using System.Runtime.ExceptionServices;

using FishFillets.Physics;

namespace FishFillets.Search;

/// <summary>How <see cref="WindowOptimizer.OptimizeSites"/> climbs around the sites.</summary>
public sealed record SiteClimbOptions
{
    /// <summary>
    /// The sites of a solution: spans <c>(Start, End)</c> of its trajectory (as a window's).
    /// Asked once at the start and again after every splice.
    /// </summary>
    public required Func<string, IReadOnlyList<(int Start, int End)>> Sites { get; init; }

    /// <summary>The pad every group starts at, and starts again at after a splice. 0: the window is the site itself.</summary>
    public int StartPad { get; init; }

    /// <summary>Moves added on each side when a group climbs after a window that held no shortcut; at least 1.</summary>
    public int PadStep { get; init; } = 2;

    /// <summary>Longest window started; 0 or less (or int.MaxValue) for no limit.</summary>
    public int MaxWindow { get; init; } = int.MaxValue;

    /// <summary>
    /// Given the current trajectory's state keys, a test of whether the window
    /// <c>[start, end]</c> contains a blocked window (one that hit a per-window limit, now or
    /// in an earlier run): <c>improve --deep</c> passes <c>DeepRun.ContainsBlocked</c>. It is
    /// asked again after every limit, splice and window <see cref="WindowOptions.IsKnownBarren"/>
    /// knew. Without it only a group whose own window hit a limit stops, until the next splice.
    /// </summary>
    public Func<IReadOnlyList<string>, Func<int, int, bool>>? ContainsBlocked { get; init; }

    /// <summary>Called with each job as it starts, in the solution's indices at that moment.</summary>
    public Action<SiteJob>? Started { get; init; }

    /// <summary>Called with the plan after the start and after every splice, and with the reason the climb ended.</summary>
    public Action<string>? Log { get; init; }
}

public sealed partial class WindowOptimizer
{
    /// <summary>
    /// <c>improve --deep</c> (solver/docs/032): windows only around the <b>sites</b>, each
    /// group of sites climbing on its own (<see cref="SiteScheduler"/>). There are no
    /// rounds: a worker that is free takes the shortest window available, so a cheap
    /// site keeps climbing while a big window runs (barrel, pad 12: its 28-move window
    /// took 0.1 s, the 73-move one minutes, and the round-based version left the second
    /// thread idle until that one ended).
    ///
    /// <para>A shortcut is spliced in as soon as its window ends, after a replay that
    /// must end like the current path (as in <see cref="Optimize(string, WindowOptions)"/>),
    /// then the sites are asked again and the groups rebuilt; <see cref="WindowOptions.Improved"/>
    /// hears of it at once. The windows still running were started on older moves; they
    /// never overlap one another, so the splice left each intact, and each is found again
    /// by its two rooms when it ends (a job whose rooms are gone is discarded).</para>
    ///
    /// <para>From <paramref name="options"/> it takes the per-window limits,
    /// <see cref="WindowOptions.Threads"/>, <see cref="WindowOptions.Heuristic"/>,
    /// <see cref="WindowOptions.MergeIdenticalItems"/>, <see cref="WindowOptions.SkipReversals"/>,
    /// <see cref="WindowOptions.IsKnownBarren"/>, <see cref="WindowOptions.TimeLimit"/> and the
    /// callbacks (<see cref="WindowReport.Pass"/> is the job's number); not the tiling.
    /// Window ids are built as in <c>Optimize</c>, so <c>--state</c> files carry over.</para>
    /// </summary>
    public OptimizeResult OptimizeSites(string moves, WindowOptions options, SiteClimbOptions climb)
    {
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(climb);
        ArgumentOutOfRangeException.ThrowIfLessThan(options.Threads, 1);
        if (options.Block is not null)
        {
            throw new ArgumentException("an atomic block is not supported by the site climb", nameof(options));
        }

        var stopwatch = Stopwatch.StartNew();
        LevelReduction reduction = _reduction ?? LevelReduction.Verified(_level, moves);
        var shared = new Shared(_level, reduction, options);
        var replay = new Replayer(shared);
        Func<bool>? outOfTime = options.TimeLimit is { } timeLimit ? () => stopwatch.Elapsed > timeLimit : null;

        // What the searches poll: the time limit, or a worker that failed.
        using var abort = new CancellationTokenSource();
        Func<bool> stop = () => abort.IsCancellationRequested || (outOfTime is not null && outOfTime());

        Trajectory path = replay.Run(moves)
            ?? throw new InvalidOperationException($"{_level.Name}: the input is not a valid move string for this level");

        int original = moves.Length;
        var scheduler = new SiteScheduler(climb.StartPad, climb.PadStep, climb.MaxWindow);
        var barren = new HashSet<string>(StringComparer.Ordinal);
        var limited = new HashSet<string>(StringComparer.Ordinal); // ids that hit a limit, for a caller without ContainsBlocked
        var jobKeys = new Dictionary<int, (string Start, string End)>();
        Func<int, int, bool>? blocked = null; // rebuilt lazily from climb.ContainsBlocked
        var gate = new object();
        long totalNodes = 0;
        int searched = 0, spliced = 0;
        bool stopping = false, timedOut = false, planPending = true;
        Exception? failure = null;

        string Id(int i, int j) => path.Keys[i] + "|" + path.Keys[j] + "|" + (j - i).ToString(CultureInfo.InvariantCulture);

        bool ContainsBlocked(int i, int j)
        {
            blocked ??= climb.ContainsBlocked?.Invoke(path.Keys) ?? (static (_, _) => false);
            return blocked(i, j);
        }

        SiteWindowStatus Status(int i, int j)
        {
            if (ContainsBlocked(i, j))
            {
                return SiteWindowStatus.Blocked;
            }

            string id = Id(i, j);
            if (limited.Contains(id))
            {
                return SiteWindowStatus.Blocked;
            }

            if (barren.Contains(id))
            {
                return SiteWindowStatus.Searched;
            }

            if (options.IsKnownBarren?.Invoke(id) != true)
            {
                return SiteWindowStatus.New;
            }

            // Known: barren, or a limit the caller now blocks (DeepRun does, in IsKnownBarren).
            blocked = null;
            if (ContainsBlocked(i, j))
            {
                return SiteWindowStatus.Blocked;
            }

            barren.Add(id);
            return SiteWindowStatus.Searched;
        }

        void Rebuild()
        {
            scheduler.Rebuild(moves.Length, moves.Length >= 2 ? climb.Sites(moves) : []);
            planPending = true;
        }

        // Where the job's window is now: where the scheduler moved it, if its rooms
        // are still there, else wherever those two rooms are the job's length apart.
        (int I, int J)? Locate(SiteJob job)
        {
            (string startKey, string endKey) = jobKeys[job.Id];
            SiteJob? tracked = scheduler.Current(job.Id);
            if (tracked is { } t && t.End < path.Keys.Count && path.Keys[t.Start] == startKey && path.Keys[t.End] == endKey)
            {
                return (t.Start, t.End);
            }

            for (int i = 0; i + job.Length < path.Keys.Count; i++)
            {
                if (path.Keys[i] == startKey && path.Keys[i + job.Length] == endKey)
                {
                    return (i, i + job.Length);
                }
            }

            return null;
        }

        void Work()
        {
            var search = new WindowSearch(shared);
            while (true)
            {
                SiteJob job;
                RoomSnapshot from, to;
                lock (gate)
                {
                    while (true)
                    {
                        if (stopping || failure is not null)
                        {
                            return;
                        }

                        if (outOfTime is not null && outOfTime())
                        {
                            timedOut = true;
                            stopping = true;
                            Monitor.PulseAll(gate);
                            return;
                        }

                        SiteNext next = scheduler.TryNext(Status, out SiteJob? started);
                        if (planPending)
                        {
                            planPending = false;
                            climb.Log?.Invoke(string.Create(CultureInfo.InvariantCulture,
                                $"--- plan ({moves.Length} moves, {stopwatch.Elapsed.TotalSeconds:F0} s so far): {scheduler.Describe()}"));
                        }

                        if (next == SiteNext.Job)
                        {
                            job = started!;
                            break;
                        }

                        if (next == SiteNext.Done)
                        {
                            (int r, int w, int b, int tl, int d) = scheduler.Counts();
                            climb.Log?.Invoke(string.Create(CultureInfo.InvariantCulture,
                                $"--- nothing left to search ({stopwatch.Elapsed.TotalSeconds:F0} s): {b} group(s) blocked by a window that hit a limit, {tl} over the size limit, {d} covering the whole solution"));
                            stopping = true;
                            Monitor.PulseAll(gate);
                            return;
                        }

                        Monitor.Wait(gate);
                    }

                    jobKeys[job.Id] = (path.Keys[job.Start], path.Keys[job.End]);
                    from = path.States[job.Start];
                    to = path.States[job.End];
                    climb.Started?.Invoke(job);
                }

                long began = Stopwatch.GetTimestamp();
                string? shortcut = search.Search(from, to, job.Length - 1, options.NodeLimit, stop, out long nodes, out bool stopped);
                lock (gate)
                {
                    Finish(job, search, shortcut, nodes, stopped, Stopwatch.GetElapsedTime(began).TotalSeconds);
                    jobKeys.Remove(job.Id);
                    Monitor.PulseAll(gate);
                    if (stopped)
                    {
                        return;
                    }
                }
            }
        }

        // A worker that fails stops the others (their searches poll the abort) and
        // the exception is rethrown once they are all done.
        void Guarded()
        {
            try
            {
                Work();
            }
            catch (Exception ex)
            {
                lock (gate)
                {
                    failure ??= ex;
                    stopping = true;
                    abort.Cancel();
                    Monitor.PulseAll(gate);
                }
            }
        }

        // Under the gate: report the window and act on how it ended.
        void Finish(SiteJob job, WindowSearch search, string? shortcut, long nodes, bool stopped, double seconds)
        {
            (string startKey, string endKey) = jobKeys[job.Id];
            string id = startKey + "|" + endKey + "|" + job.Length.ToString(CultureInfo.InvariantCulture);
            (int I, int J)? at = Locate(job);
            (int i, int j) = at ?? (job.Start, job.End);
            options.WindowDone?.Invoke(new WindowReport(
                job.Id, i, j, search.LastOutcome, search.LastBound, nodes, search.LastStored, seconds, id));

            if (stopped)
            {
                timedOut |= failure is null;
                stopping = true;
                scheduler.Complete(job, SiteOutcome.Stopped);
                return;
            }

            searched++;
            totalNodes += nodes;
            if (at is null)
            {
                // Its rooms are gone (cannot happen while windows in flight never
                // overlap): drop the result and plan afresh.
                options.Progress?.Invoke($"  [{job.Start}..{job.End}] lost its rooms in a splice; result discarded");
                scheduler.Complete(job, SiteOutcome.Shortcut);
                Rebuild();
                return;
            }

            if (search.LastOutcome is WindowOutcome.NodeLimit or WindowOutcome.MemoryLimit or WindowOutcome.WindowTimeLimit)
            {
                limited.Add(id);
                blocked = null; // the caller blocked it in WindowDone
                scheduler.Complete(job, SiteOutcome.Limit);
                return;
            }

            if (shortcut is not null)
            {
                string candidate = string.Concat(moves.AsSpan(0, i), shortcut, moves.AsSpan(j));
                if (replay.Run(candidate) is { } replayed && replayed.EndsLike(path))
                {
                    options.Progress?.Invoke($"  [{i}..{j}] {j - i} -> {shortcut.Length} moves ({candidate.Length} total)");
                    moves = candidate;
                    path = replayed;
                    blocked = null;
                    spliced++;
                    scheduler.Complete(job, SiteOutcome.Shortcut);
                    scheduler.Splice(i, j, shortcut.Length);
                    Rebuild();
                    options.Improved?.Invoke(moves);
                    return;
                }
            }

            barren.Add(id);
            scheduler.Complete(job, SiteOutcome.NoShortcut);
        }

        Rebuild();
        int workers = Math.Max(1, options.Threads);
        if (workers == 1)
        {
            Guarded();
        }
        else
        {
            var threads = new Thread[workers];
            for (int t = 0; t < workers; t++)
            {
                threads[t] = new Thread(Guarded) { IsBackground = true, Name = $"site worker {t}" };
                threads[t].Start();
            }

            foreach (Thread thread in threads)
            {
                thread.Join();
            }
        }

        if (failure is not null)
        {
            ExceptionDispatchInfo.Capture(failure).Throw();
        }

        return new OptimizeResult(moves, original, spliced + 1, totalNodes, spliced)
        {
            WindowsSearched = searched,
            TimedOut = timedOut,
        };
    }
}
