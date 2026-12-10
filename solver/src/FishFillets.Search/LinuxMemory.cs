using System.Globalization;

namespace FishFillets.Search;

/// <summary>
/// <see cref="MemorySample"/> on Linux, from <c>/proc</c> and the cgroup memory
/// limits (solver/docs/041). Each figure matches its Windows counterpart:
///
/// <list type="bullet">
/// <item><b>available</b>: <c>MemAvailable</c> from <c>/proc/meminfo</c>. Like
///   Windows' available memory, it counts the page cache the kernel can
///   reclaim, not just free pages. Inside a cgroup with a memory limit (a
///   container, a systemd slice), it is also capped by that limit minus the
///   group's usage, with the group's reclaimable <c>inactive_file</c> cache added
///   back. Every limited level from the process's own group up to the root is
///   counted, and the tightest wins;</item>
/// <item><b>total</b>: <c>MemTotal</c>, or the tightest cgroup limit below it;</item>
/// <item><b>commit</b>: <c>CommitLimit − Committed_AS</c> when the kernel enforces
///   commit (<c>vm.overcommit_memory = 2</c>). Otherwise nothing fails at
///   allocation time, and running out means the OOM killer, so the headroom is
///   what RAM and swap can still take: available + <c>SwapFree</c> (just
///   available inside a cgroup limit, whose swap allowance is separate);</item>
/// <item><b>private bytes</b>: <c>RssAnon + VmSwap</c> from <c>/proc/self/status</c>.
///   This is the anonymous memory the process uses, resident or swapped out.
///   Linux overcommits, so pages reserved but never touched are not counted
///   anywhere;</item>
/// <item><b>working set</b>: <c>RssAnon</c>. Private bytes minus working set is
///   then exactly <c>VmSwap</c>, so <see cref="MemoryGuard"/>'s paging check needs
///   nothing Linux-specific to see the process being swapped out.</item>
/// </list>
///
/// <para>The parsing is split from the file reads so the tests can feed it text
/// on any OS.</para>
/// </summary>
internal static class LinuxMemory
{
    private const string CgroupRoot = "/sys/fs/cgroup";

    /// <summary>One cgroup level's memory limit, usage and reclaimable cache, in bytes.</summary>
    internal readonly record struct CgroupLimit(long Max, long Current, long InactiveFile);

    public static bool TryRead(out MemorySample sample)
    {
        sample = default;
        if (!OperatingSystem.IsLinux())
        {
            return false;
        }

        try
        {
            string? meminfo = TryReadText("/proc/meminfo");
            string? status = TryReadText("/proc/self/status");
            if (meminfo is null || status is null)
            {
                return false;
            }

            return Compose(meminfo, status, TryReadText("/proc/sys/vm/overcommit_memory"), ReadCgroupLimits(), out sample);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    /// <summary>Builds a reading from the files' text; false if <c>/proc/meminfo</c> has no <c>MemTotal</c>.</summary>
    internal static bool Compose(
        string meminfo, string status, string? overcommit, IReadOnlyList<CgroupLimit> limits, out MemorySample sample)
    {
        sample = default;
        Dictionary<string, long> mem = ParseKeyValues(meminfo, kib: true);
        if (!mem.TryGetValue("MemTotal", out long total) || total <= 0)
        {
            return false;
        }

        // MemAvailable is there since Linux 3.14; before it, free + buffers + cache
        // is the usual estimate.
        long available = mem.TryGetValue("MemAvailable", out long a)
            ? a
            : mem.GetValueOrDefault("MemFree") + mem.GetValueOrDefault("Buffers") + mem.GetValueOrDefault("Cached");

        foreach (CgroupLimit limit in limits)
        {
            total = Math.Min(total, limit.Max);
            available = Math.Min(available, Math.Max(0, limit.Max - limit.Current + limit.InactiveFile));
        }

        long commit = overcommit?.Trim() == "2"
            ? mem.GetValueOrDefault("CommitLimit") - mem.GetValueOrDefault("Committed_AS")
            : limits.Count > 0 ? available : available + mem.GetValueOrDefault("SwapFree");

        Dictionary<string, long> self = ParseKeyValues(status, kib: true);
        long resident = self.TryGetValue("RssAnon", out long anon) ? anon : self.GetValueOrDefault("VmRSS");
        long swapped = self.GetValueOrDefault("VmSwap");

        sample = new MemorySample(available, total, Math.Max(0, commit), resident + swapped, resident);
        return true;
    }

    /// <summary>
    /// <c>Key: value [kB]</c> lines (meminfo, status) or <c>key value</c> lines
    /// (cgroup memory.stat). Values in kB are converted to bytes when
    /// <paramref name="kib"/> is set; lines that are not a number are skipped.
    /// </summary>
    internal static Dictionary<string, long> ParseKeyValues(string text, bool kib)
    {
        var values = new Dictionary<string, long>(StringComparer.Ordinal);
        foreach (string raw in text.Split('\n'))
        {
            string line = raw.Trim();
            int split = line.IndexOfAny([':', ' ', '\t']);
            if (split <= 0)
            {
                continue;
            }

            string key = line[..split];
            string rest = line[(split + 1)..].Trim();
            int end = rest.IndexOfAny([' ', '\t']);
            string number = end < 0 ? rest : rest[..end];
            if (long.TryParse(number, NumberStyles.None, CultureInfo.InvariantCulture, out long value))
            {
                values[key] = kib && rest.EndsWith("kB", StringComparison.Ordinal) ? value * 1024 : value;
            }
        }

        return values;
    }

    /// <summary>
    /// One level's limit from its files' text, or null when it has none: cgroup v2
    /// writes <c>max</c>, and cgroup v1 a number near 2^63.
    /// </summary>
    internal static CgroupLimit? ParseLimit(string? max, string? current, string? stat, bool v1)
    {
        if (max is null
            || !long.TryParse(max.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out long limit)
            || limit >= long.MaxValue / 2)
        {
            return null;
        }

        long used = long.TryParse(current?.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out long c) ? c : 0;
        Dictionary<string, long> s = stat is null ? [] : ParseKeyValues(stat, kib: false);
        long inactive = s.GetValueOrDefault(v1 ? "total_inactive_file" : "inactive_file");
        return new CgroupLimit(limit, used, inactive);
    }

    /// <summary>
    /// The limits that apply to this process. With cgroup v2 these are every limited
    /// level from its own group (<c>0::/path</c> in <c>/proc/self/cgroup</c>) up to
    /// the root. With v1 it is the memory controller's own group.
    /// </summary>
    private static List<CgroupLimit> ReadCgroupLimits()
    {
        var limits = new List<CgroupLimit>();
        string? membership = TryReadText("/proc/self/cgroup");
        string? unified = membership?.Split('\n').FirstOrDefault(l => l.StartsWith("0::", StringComparison.Ordinal))?[3..].Trim();

        if (unified is not null && File.Exists(Path.Combine(CgroupRoot, "cgroup.controllers")))
        {
            string dir = unified.Length > 1 ? CgroupRoot + unified : CgroupRoot;
            while (dir.StartsWith(CgroupRoot, StringComparison.Ordinal))
            {
                if (ParseLimit(
                        TryReadText(dir + "/memory.max"), TryReadText(dir + "/memory.current"),
                        TryReadText(dir + "/memory.stat"), v1: false) is { } limit)
                {
                    limits.Add(limit);
                }

                if (dir == CgroupRoot)
                {
                    break;
                }

                dir = dir[..dir.LastIndexOf('/')];
            }

            return limits;
        }

        const string v1Dir = CgroupRoot + "/memory";
        if (ParseLimit(
                TryReadText(v1Dir + "/memory.limit_in_bytes"), TryReadText(v1Dir + "/memory.usage_in_bytes"),
                TryReadText(v1Dir + "/memory.stat"), v1: true) is { } v1Limit)
        {
            limits.Add(v1Limit);
        }

        return limits;
    }

    private static string? TryReadText(string path)
    {
        try
        {
            return File.Exists(path) ? File.ReadAllText(path) : null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }
}
