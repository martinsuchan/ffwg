using System.Diagnostics;

namespace FishFillets.Search;

/// <summary>
/// Lets something outside the search watch an A* <see cref="Solver"/> run and
/// pause it (<c>ffsolve solve --view</c>). The point is insight: seeing which
/// states the search spends its time on is how new pruning and heuristic
/// ideas turn up, and a progress line of counts cannot show that.
///
/// <para>Set it as <see cref="SolveOptions.Observer"/>. Every
/// <see cref="Seconds"/> of search time the solver hands <see cref="Snapshot"/>
/// a <see cref="SolveSnapshot"/>: the node it just expanded and the best one so
/// far, each with its path and board. It is called on the solver's own thread,
/// at the same point the progress line is written - between expansions, with no
/// parallel workers running - so the search is quiescent while it runs and a
/// slow callback simply slows the search down.</para>
///
/// <para>Pausing works at that same point: <see cref="Pause"/>,
/// <see cref="Resume"/> and <see cref="Step"/> may be called from any thread
/// (the viewer's pipe reader, a UI); a pause takes effect when the next
/// snapshot has been delivered, and the solver then blocks until resumed. The
/// solve's stopwatch is stopped while it blocks, so elapsed time, rate and
/// <see cref="SolveOptions.TimeLimit"/> count search time only. Being
/// observed or paused changes nothing the search does: same expansions, same
/// counts, same answer.</para>
/// </summary>
public sealed class SolveObserver
{
    // Set while the search may run; reset while paused. A ManualResetEventSlim
    // spins briefly and then sleeps on a monitor - it only allocates a kernel
    // handle if WaitHandle is touched, which it never is, so nothing to dispose.
    private readonly ManualResetEventSlim _running = new(initialState: true);
    private readonly Lock _gate = new();
    private bool _paused;
    private bool _stepping;

    /// <summary>
    /// Search time between snapshots, in seconds. The clock is read on the
    /// progress line's gate (every 4,096 expansions), so 0 means a snapshot at
    /// every gate. Has its own timer, independent of
    /// <see cref="SolveOptions.ProgressSeconds"/>.
    /// </summary>
    public double Seconds { get; set; } = 1.0;

    /// <summary>Receives each snapshot, on the solver's thread (see the class remarks).</summary>
    public Action<SolveSnapshot>? Snapshot { get; set; }

    /// <summary>
    /// Whether the search is paused, or will pause when the next snapshot has
    /// been delivered. A <see cref="Step"/> in progress counts as running.
    /// </summary>
    public bool IsPaused
    {
        get
        {
            lock (_gate)
            {
                return _paused;
            }
        }
    }

    /// <summary>Pauses the search once the next snapshot has been delivered (at once if called from <see cref="Snapshot"/>).</summary>
    public void Pause()
    {
        lock (_gate)
        {
            _stepping = false;
            _paused = true;
            _running.Reset();
        }
    }

    /// <summary>Lets the search run freely again.</summary>
    public void Resume()
    {
        lock (_gate)
        {
            _stepping = false;
            _paused = false;
            _running.Set();
        }
    }

    /// <summary>
    /// Lets the search run until the next snapshot has been delivered, then
    /// pauses it again. That snapshot reports <see cref="SolveSnapshot.Paused"/>
    /// true, since the search stops right after it.
    /// </summary>
    public void Step()
    {
        lock (_gate)
        {
            _stepping = true;
            _paused = false;
            _running.Set();
        }
    }

    /// <summary>
    /// Called by the solver just before it builds a snapshot: a step in
    /// progress ends with this one, so it is turned into a pause now and the
    /// snapshot can say so. Returns whether the search will pause after it.
    /// </summary>
    internal bool BeginSnapshot()
    {
        lock (_gate)
        {
            if (_stepping)
            {
                _stepping = false;
                _paused = true;
                _running.Reset();
            }

            return _paused;
        }
    }

    /// <summary>
    /// Called by the solver after delivering a snapshot: blocks while paused,
    /// with <paramref name="clock"/> stopped so the pause is not counted as
    /// search time.
    /// </summary>
    internal void WaitWhilePaused(Stopwatch clock)
    {
        if (_running.IsSet)
        {
            return;
        }

        clock.Stop();
        try
        {
            _running.Wait();
        }
        finally
        {
            clock.Start();
        }
    }
}

/// <summary>
/// What an observed search looks like at one moment - see
/// <see cref="SolveObserver"/>. Plain data, so it crosses the viewer pipe as JSON
/// unchanged (<see cref="ViewProtocol"/>).
/// </summary>
/// <param name="Elapsed">Search time so far, in seconds (pauses excluded).</param>
/// <param name="Expanded">Nodes expanded so far.</param>
/// <param name="Stored">States in the store (visited set) so far.</param>
/// <param name="Rate">Expansions per second of search time.</param>
/// <param name="MemoryBytes">The search's own structures, as <see cref="Solver.MemoryBytes"/>.</param>
/// <param name="F">The f-bucket being expanded: at weight 1, a lower bound on the answer.</param>
/// <param name="Current">The node just expanded.</param>
/// <param name="Best">The expanded node closest to the goal so far - smallest h, ties to the larger g.</param>
/// <param name="Paused">Whether the search pauses after this snapshot.</param>
public sealed record SolveSnapshot(
    double Elapsed,
    long Expanded,
    long Stored,
    double Rate,
    long MemoryBytes,
    int F,
    SolveNode Current,
    SolveNode? Best,
    bool Paused);

/// <summary>
/// One search node made viewable: its cost, its estimate, the moves that reach
/// it from the start, and the board it stands for.
/// </summary>
/// <param name="G">Moves from the start, as the search has it stored.</param>
/// <param name="H">The search's estimate of the moves still needed.</param>
/// <param name="Moves">The move string from the start to this node; replaying it reproduces <paramref name="Models"/>.</param>
/// <param name="Models">
/// Every model's state, indexed like <see cref="Physics.Level.Models"/> (0 is the
/// walls). With <see cref="SolveOptions.MergeIdenticalItems"/> on, identical
/// items may be listed in a different order than a replay of
/// <paramref name="Moves"/> puts them - the store keeps them as one state.
/// </param>
public sealed record SolveNode(int G, int H, string Moves, IReadOnlyList<ModelPosition> Models);

/// <summary>
/// One model's place on the board: what a viewer needs to draw it. A model that
/// has left the room (or been removed) is <paramref name="Lost"/>, and its
/// coordinates are then meaningless.
/// </summary>
/// <param name="X">Anchor column.</param>
/// <param name="Y">Anchor row.</param>
/// <param name="Alive">A fish still alive (always false for items).</param>
/// <param name="Out">Went out through the border.</param>
/// <param name="Lost">Gone from the room - out, or removed.</param>
/// <param name="Left">Facing left (fish).</param>
public readonly record struct ModelPosition(int X, int Y, bool Alive, bool Out, bool Lost, bool Left);
