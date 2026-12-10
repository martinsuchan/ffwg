using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The Linux reading behind <see cref="MemoryStatus"/> (solver/docs/041), fed
/// the text of <c>/proc</c> and cgroup files so it runs on any OS.
/// </summary>
[TestClass]
public sealed class LinuxMemoryTests
{
    private const long KiB = 1024;
    private const long GB = 1L << 30;

    // Trimmed from a real 32 GB machine; the tabs and padding are as the kernel writes them.
    private const string Meminfo =
        "MemTotal:       33554432 kB\n" +
        "MemFree:         2097152 kB\n" +
        "MemAvailable:   16777216 kB\n" +
        "Buffers:          524288 kB\n" +
        "Cached:         12582912 kB\n" +
        "SwapTotal:       8388608 kB\n" +
        "SwapFree:        6291456 kB\n" +
        "CommitLimit:    25165824 kB\n" +
        "Committed_AS:   20971520 kB\n" +
        "HugePages_Total:       0\n";

    private const string Status =
        "Name:\tffsolve\n" +
        "Uid:\t1000\t1000\t1000\t1000\n" +
        "VmRSS:\t 5242880 kB\n" +
        "RssAnon:\t 4194304 kB\n" +
        "RssFile:\t 1048576 kB\n" +
        "VmSwap:\t  524288 kB\n" +
        "Threads:\t12\n";

    [TestMethod]
    public void Compose_NoCgroupLimit_MatchesTheWindowsFigures()
    {
        Assert.IsTrue(LinuxMemory.Compose(Meminfo, Status, "0\n", [], out MemorySample s));

        Assert.AreEqual(32 * GB, s.TotalPhysical);
        Assert.AreEqual(16 * GB, s.AvailablePhysical, "MemAvailable, page cache included");
        Assert.AreEqual((16 + 6) * GB, s.AvailableCommit, "heuristic overcommit: what RAM and swap can still take");
        Assert.AreEqual(4 * GB + (512 * 1024 * KiB), s.PrivateBytes, "RssAnon + VmSwap");
        Assert.AreEqual(4 * GB, s.WorkingSet, "RssAnon, so private - working set = VmSwap");
    }

    [TestMethod]
    public void Compose_StrictOvercommit_UsesTheCommitLimit()
    {
        Assert.IsTrue(LinuxMemory.Compose(Meminfo, Status, "2", [], out MemorySample s));
        Assert.AreEqual(4 * GB, s.AvailableCommit, "CommitLimit - Committed_AS");
    }

    [TestMethod]
    public void Compose_TightestCgroupLimitWins_WithItsReclaimableCacheAddedBack()
    {
        LinuxMemory.CgroupLimit[] limits =
        [
            new(Max: 8 * GB, Current: 6 * GB, InactiveFile: 1 * GB),   // the container: 3 GB left
            new(Max: 24 * GB, Current: 10 * GB, InactiveFile: 0),      // a parent slice: 14 GB left
        ];

        Assert.IsTrue(LinuxMemory.Compose(Meminfo, Status, "0", limits, out MemorySample s));

        Assert.AreEqual(8 * GB, s.TotalPhysical);
        Assert.AreEqual(3 * GB, s.AvailablePhysical);
        Assert.AreEqual(3 * GB, s.AvailableCommit, "inside a limit, no swap is counted on");
    }

    [TestMethod]
    public void Compose_OldKernel_EstimatesAvailable_AndOldStatusFallsBackToVmRss()
    {
        string meminfo = "MemTotal: 1048576 kB\nMemFree: 262144 kB\nBuffers: 65536 kB\nCached: 131072 kB\n";
        Assert.IsTrue(LinuxMemory.Compose(meminfo, "VmRSS:\t 102400 kB\n", null, [], out MemorySample s));

        Assert.AreEqual((262144 + 65536 + 131072) * KiB, s.AvailablePhysical);
        Assert.AreEqual(102400 * KiB, s.WorkingSet);
        Assert.AreEqual(102400 * KiB, s.PrivateBytes);
    }

    [TestMethod]
    public void Compose_NoMemTotal_IsNotAReading()
    {
        Assert.IsFalse(LinuxMemory.Compose("garbage\n", Status, null, [], out _));
    }

    [TestMethod]
    public void ParseLimit_V2AndV1_UnlimitedIsNone()
    {
        Assert.IsNull(LinuxMemory.ParseLimit("max\n", "123", null, v1: false));
        Assert.IsNull(LinuxMemory.ParseLimit("9223372036854771712\n", "123", null, v1: true));
        Assert.IsNull(LinuxMemory.ParseLimit(null, null, null, v1: false));

        Assert.AreEqual(
            new LinuxMemory.CgroupLimit(4 * GB, 3 * GB, 512),
            LinuxMemory.ParseLimit($"{4 * GB}\n", $"{3 * GB}\n", "anon 100\ninactive_file 512\nactive_file 9\n", v1: false));
        Assert.AreEqual(
            new LinuxMemory.CgroupLimit(2 * GB, GB, 64),
            LinuxMemory.ParseLimit($"{2 * GB}", $"{GB}", "inactive_file 1\ntotal_inactive_file 64\n", v1: true));
    }

    [TestMethod]
    public void Sample_OnThisMachine_IsSane()
    {
        // Whichever path this OS takes (Windows API, /proc, or the GC), the
        // reading must be usable by the guard.
        MemorySample s = MemoryStatus.Sample();
        Assert.IsGreaterThan(0, s.TotalPhysical);
        Assert.IsGreaterThan(0, s.AvailablePhysical);
        Assert.IsLessThanOrEqualTo(s.TotalPhysical, s.AvailablePhysical);
        Assert.IsGreaterThan(0, s.PrivateBytes);
    }
}
