namespace FishFillets.Search;

/// <summary>How a <see cref="MemoryGuard"/> sets its limits.</summary>
public enum MemoryMode
{
    /// <summary>
    /// Conservative: for a machine still in use. A budget of 3/4 of the memory
    /// free at start, and a floor of free RAM left for everything else.
    /// </summary>
    Auto,

    /// <summary>
    /// Aggressive: for a machine left to the solver. No budget; the search runs
    /// until free RAM (file cache included) is down to a small floor, or until
    /// Windows starts trimming the process - the first sign of paging.
    /// </summary>
    Max,

    /// <summary>A fixed budget in bytes, with <see cref="Max"/>'s safety checks.</summary>
    Fixed,
}

/// <summary>
/// Ends a search when the machine runs out of memory instead of at a guessed node
/// count (solver/docs/041). One guard can serve several searches in one process
/// (<c>solve --all</c>): each takes a <see cref="Lease"/>, and when memory runs
/// out only the lease holding the most stops, so the rest run on.
///
/// <para>Every figure comes from a <see cref="MemorySample"/>, which takes tens
/// of microseconds, so <see cref="Lease.ShouldStop"/> reuses one for
/// <see cref="SampleInterval"/>; <see cref="Lease.CanGrow"/> - asked only before
/// the visited set's bucket array doubles - always takes a fresh one.</para>
/// </summary>
public sealed class MemoryGuard
{
    private const long GB = 1L << 30;

    /// <summary>How long a reading is reused by <see cref="Lease.ShouldStop"/>.</summary>
    public const long SampleInterval = 200;

    /// <summary>After a lease is told to stop, how long the others are left alone while its memory is freed.</summary>
    public const long Cooldown = 3000;

    private readonly Func<MemorySample> _sampler;
    private readonly Func<long> _clock;
    private readonly object _lock = new();
    private readonly List<Lease> _leases = [];

    private MemorySample _last;
    private long _lastAt = long.MinValue;
    private long _cooldownUntil = long.MinValue;
    private long _minGap = long.MaxValue;
    private int _pagingStreak;

    private MemoryGuard(MemoryMode mode, long budget, long floor, bool watchPaging, MemorySample first, Func<MemorySample> sampler, Func<long> clock)
    {
        Mode = mode;
        Budget = budget;
        Floor = floor;
        WatchPaging = watchPaging;
        _sampler = sampler;
        _clock = clock;
        _last = first;
        _lastAt = clock();
    }

    public MemoryMode Mode { get; }

    /// <summary>The most private bytes this process may hold; <see cref="long.MaxValue"/> for none.</summary>
    public long Budget { get; }

    /// <summary>Free RAM (and commit) that must be left; below it the search stops.</summary>
    public long Floor { get; }

    /// <summary>Whether the process being trimmed - private bytes pulling away from the working set - stops the search.</summary>
    public bool WatchPaging { get; }

    /// <summary>The latest reading's free RAM, for progress lines; takes no new reading.</summary>
    public long LastAvailable
    {
        get
        {
            lock (_lock)
            {
                return _last.AvailablePhysical;
            }
        }
    }

    /// <summary>
    /// Conservative: 3/4 of the RAM free now on top of what the process already
    /// holds, and a floor of max(4 GB, 15 % of RAM) - capped at a quarter of what
    /// is free, so the floor is never above what the budget leaves.
    /// </summary>
    public static MemoryGuard Auto(Func<MemorySample>? sampler = null, Func<long>? clock = null)
    {
        sampler ??= MemoryStatus.Sample;
        MemorySample s = sampler();
        long floor = Math.Min(Math.Max(4 * GB, s.TotalPhysical / 100 * 15), s.AvailablePhysical / 4);
        long budget = s.PrivateBytes + (s.AvailablePhysical / 4 * 3);
        return new MemoryGuard(MemoryMode.Auto, budget, floor, watchPaging: false, s, sampler, clock ?? DefaultClock);
    }

    /// <summary>Aggressive: no budget, a floor of max(1 GB, 3 % of RAM), and stop when paging starts.</summary>
    public static MemoryGuard Max(Func<MemorySample>? sampler = null, Func<long>? clock = null)
    {
        sampler ??= MemoryStatus.Sample;
        MemorySample s = sampler();
        return new MemoryGuard(MemoryMode.Max, long.MaxValue, SmallFloor(s), watchPaging: true, s, sampler, clock ?? DefaultClock);
    }

    /// <summary>At most <paramref name="bytes"/> of private memory, with <see cref="Max"/>'s floor and paging check.</summary>
    public static MemoryGuard Fixed(long bytes, Func<MemorySample>? sampler = null, Func<long>? clock = null)
    {
        sampler ??= MemoryStatus.Sample;
        MemorySample s = sampler();
        return new MemoryGuard(MemoryMode.Fixed, bytes, SmallFloor(s), watchPaging: true, s, sampler, clock ?? DefaultClock);
    }

    /// <summary>One line for a run's header, e.g. <c>auto: budget 11.2 GB, floor 3.8 GB (free now 15.0 GB)</c>.</summary>
    public string Describe()
    {
        string mode = Mode switch { MemoryMode.Auto => "auto", MemoryMode.Max => "max", _ => "fixed" };
        string budget = Budget == long.MaxValue ? "no budget" : $"budget {Gb(Budget)}";
        return $"{mode}: {budget}, floor {Gb(Floor)}{(WatchPaging ? ", stops on paging" : "")} (free now {Gb(LastAvailable)})";
    }

    /// <summary>Bytes as gigabytes with one decimal, invariant culture.</summary>
    public static string Gb(long bytes) =>
        (bytes / (double)GB).ToString("F1", System.Globalization.CultureInfo.InvariantCulture) + " GB";

    /// <summary>Starts watching one search; dispose the lease when the search ends.</summary>
    public Lease Register()
    {
        var lease = new Lease(this);
        lock (_lock)
        {
            _leases.Add(lease);
        }

        return lease;
    }

    private static long SmallFloor(MemorySample s) => Math.Max(GB, s.TotalPhysical / 100 * 3);

    private static long DefaultClock() => Environment.TickCount64;

    private bool ShouldStop(Lease lease, long ownBytes, out string reason)
    {
        lock (_lock)
        {
            lease.OwnBytes = ownBytes;
            long now = _clock();
            bool fresh = now - _lastAt >= SampleInterval;
            if (fresh)
            {
                _last = _sampler();
                _lastAt = now;
                TrackPaging(_last);
            }

            if (now < _cooldownUntil)
            {
                reason = "";
                return false;
            }

            string? why = Check(_last, 0) ?? (_pagingStreak >= 2 ? "paging" : null);
            if (why is null)
            {
                reason = "";
                return false;
            }

            // Several searches share the memory: only the biggest stops, which
            // frees the most and leaves the small ones to finish.
            foreach (Lease other in _leases)
            {
                if (other != lease && other.OwnBytes > ownBytes)
                {
                    reason = "";
                    return false;
                }
            }

            _cooldownUntil = now + Cooldown;
            _pagingStreak = 0;
            reason = why;
            return true;
        }
    }

    private bool CanGrow(long extraBytes)
    {
        lock (_lock)
        {
            _last = _sampler();
            _lastAt = _clock();
            return Check(_last, extraBytes) is null;
        }
    }

    /// <summary>Which limit a reading breaks with <paramref name="extra"/> more bytes allocated, or null.</summary>
    private string? Check(MemorySample s, long extra)
    {
        if (Budget != long.MaxValue && s.PrivateBytes + extra > Budget)
        {
            return "budget";
        }

        if (s.AvailablePhysical - extra < Floor)
        {
            return "free RAM";
        }

        if (s.AvailableCommit - extra < Floor)
        {
            return "commit";
        }

        return null;
    }

    /// <summary>
    /// Private bytes minus working set is what the process has committed but is
    /// not resident: some is the GC's untouched headroom, and stays about level;
    /// what grows past the lowest gap seen is pages Windows trimmed. (On Linux
    /// the gap is exactly the process's swap, <see cref="LinuxMemory"/>.) Two fresh
    /// readings in a row over the threshold count, so one transient does not.
    /// </summary>
    private void TrackPaging(MemorySample s)
    {
        if (!WatchPaging || s.WorkingSet <= 0)
        {
            return;
        }

        long gap = Math.Max(0, s.PrivateBytes - s.WorkingSet);
        _minGap = Math.Min(_minGap, gap);
        long threshold = Math.Max(GB / 2, s.PrivateBytes / 100 * 3);
        _pagingStreak = gap - _minGap > threshold ? _pagingStreak + 1 : 0;
    }

    private void Release(Lease lease)
    {
        lock (_lock)
        {
            _leases.Remove(lease);
        }
    }

    /// <summary>One search's hold on a <see cref="MemoryGuard"/>.</summary>
    public sealed class Lease : IDisposable
    {
        private readonly MemoryGuard _guard;

        internal Lease(MemoryGuard guard) => _guard = guard;

        /// <summary>The search's own bytes at its last check; decides which of several searches stops.</summary>
        internal long OwnBytes { get; set; }

        public MemoryGuard Guard => _guard;

        /// <summary>
        /// Whether this search should stop now, and why (<c>budget</c>,
        /// <c>free RAM</c>, <c>commit</c> or <c>paging</c>).
        /// <paramref name="ownBytes"/> is the search's own estimate of what it
        /// holds; it only ranks searches sharing the guard.
        /// </summary>
        public bool ShouldStop(long ownBytes, out string reason) => _guard.ShouldStop(this, ownBytes, out reason);

        /// <summary>Whether <paramref name="extraBytes"/> more can be allocated without breaking a limit (fresh reading).</summary>
        public bool CanGrow(long extraBytes) => _guard.CanGrow(extraBytes);

        public void Dispose() => _guard.Release(this);
    }
}
