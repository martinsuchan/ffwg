using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The memory limit that replaces a guessed <c>--nodes</c> (solver/docs/041):
/// the guard's limits on a fake machine, the visited set running on past a
/// refused doubling, and a solver stopping on it.
/// </summary>
[TestClass]
public sealed class MemoryGuardTests
{
    private const long GB = 1L << 30;

    /// <summary>A machine whose readings the test sets, and a clock it moves.</summary>
    private sealed class FakeMachine
    {
        public MemorySample Now { get; set; }

        public long Clock { get; set; }

        public int Samples { get; private set; }

        public MemorySample Sample()
        {
            Samples++;
            return Now;
        }

        public long Tick() => Clock;

        /// <summary>Moves the clock past the guard's reuse interval, so the next check reads again.</summary>
        public void Later() => Clock += MemoryGuard.SampleInterval;
    }

    private static FakeMachine Machine(long avail = 16 * GB, long priv = 1 * GB, long ws = 1 * GB) => new()
    {
        Now = new MemorySample(avail, 32 * GB, 40 * GB, priv, ws),
    };

    [TestMethod]
    public void Auto_BudgetIsThreeQuartersOfFree_FloorAtMostAQuarter()
    {
        FakeMachine m = Machine();
        var guard = MemoryGuard.Auto(m.Sample, m.Tick);

        // max(4 GB, 15 % of 32 GB = 4.8 GB), capped at 16 GB / 4.
        Assert.AreEqual(4 * GB, guard.Floor);
        Assert.AreEqual((1 + 12) * GB, guard.Budget);
        Assert.IsFalse(guard.WatchPaging);
    }

    [TestMethod]
    public void Auto_StopsOnBudget_FreeRam_Commit()
    {
        FakeMachine m = Machine();
        var guard = MemoryGuard.Auto(m.Sample, m.Tick);
        using MemoryGuard.Lease lease = guard.Register();
        Assert.IsFalse(lease.ShouldStop(0, out _));

        m.Later();
        m.Now = m.Now with { PrivateBytes = 13 * GB + 1, AvailablePhysical = 10 * GB };
        Assert.IsTrue(lease.ShouldStop(0, out string why));
        Assert.AreEqual("budget", why);

        m.Clock += MemoryGuard.Cooldown;
        m.Now = m.Now with { PrivateBytes = 2 * GB, AvailablePhysical = 4 * GB - 1 };
        Assert.IsTrue(lease.ShouldStop(0, out why));
        Assert.AreEqual("free RAM", why);

        m.Clock += MemoryGuard.Cooldown;
        m.Now = m.Now with { AvailablePhysical = 10 * GB, AvailableCommit = 1 * GB };
        Assert.IsTrue(lease.ShouldStop(0, out why));
        Assert.AreEqual("commit", why);
    }

    [TestMethod]
    public void ShouldStop_ReusesAReadingWithinTheInterval()
    {
        FakeMachine m = Machine();
        var guard = MemoryGuard.Auto(m.Sample, m.Tick);
        using MemoryGuard.Lease lease = guard.Register();

        m.Now = m.Now with { AvailablePhysical = 1 * GB };
        Assert.IsFalse(lease.ShouldStop(0, out _), "a reading younger than the interval is reused");
        Assert.AreEqual(1, m.Samples);

        m.Later();
        Assert.IsTrue(lease.ShouldStop(0, out _));
        Assert.AreEqual(2, m.Samples);
    }

    [TestMethod]
    public void Max_NoBudget_SmallFloor_StopsOnPagingAfterTwoReadings()
    {
        FakeMachine m = Machine(priv: 10 * GB, ws: 10 * GB - (GB / 4)); // a steady quarter-GB gap
        var guard = MemoryGuard.Max(m.Sample, m.Tick);
        using MemoryGuard.Lease lease = guard.Register();

        Assert.AreEqual(long.MaxValue, guard.Budget);
        Assert.AreEqual(1 * GB, guard.Floor); // max(1 GB, 3 % of 32 GB = 0.96 GB)

        m.Later();
        Assert.IsFalse(lease.ShouldStop(0, out _)); // the steady gap is the baseline

        m.Now = m.Now with { PrivateBytes = 20 * GB, WorkingSet = 18 * GB }; // 1.75 GB not resident
        m.Later();
        Assert.IsFalse(lease.ShouldStop(0, out _), "one reading over the threshold is not enough");
        Assert.IsFalse(lease.ShouldStop(0, out _), "a reused reading does not count twice");

        m.Later();
        Assert.IsTrue(lease.ShouldStop(0, out string why));
        Assert.AreEqual("paging", why);
    }

    [TestMethod]
    public void Shared_OnlyTheBiggestStops_ThenTheOthersAreLeftAloneForTheCooldown()
    {
        FakeMachine m = Machine();
        var guard = MemoryGuard.Max(m.Sample, m.Tick);
        MemoryGuard.Lease big = guard.Register();
        using MemoryGuard.Lease small = guard.Register();
        Assert.IsFalse(big.ShouldStop(100, out _));
        Assert.IsFalse(small.ShouldStop(50, out _));

        m.Later();
        m.Now = m.Now with { AvailablePhysical = GB / 2 };
        Assert.IsFalse(small.ShouldStop(50, out _), "a bigger search shares the guard");
        Assert.IsTrue(big.ShouldStop(100, out _));
        big.Dispose();

        m.Later();
        Assert.IsFalse(small.ShouldStop(50, out _), "the cooldown waits for the stopped search's memory");

        m.Clock += MemoryGuard.Cooldown;
        Assert.IsTrue(small.ShouldStop(50, out _), "memory still short after the cooldown");
    }

    [TestMethod]
    public void CanGrow_TakesAFreshReading_AndCountsTheNewArray()
    {
        FakeMachine m = Machine(avail: 3 * GB);
        var guard = MemoryGuard.Max(m.Sample, m.Tick);
        using MemoryGuard.Lease lease = guard.Register();

        Assert.IsTrue(lease.CanGrow(2 * GB)); // leaves exactly the 1 GB floor
        Assert.IsFalse(lease.CanGrow(2 * GB + 1));

        m.Now = m.Now with { AvailablePhysical = 10 * GB };
        Assert.IsTrue(lease.CanGrow(8 * GB), "no reuse: the gate reads the machine every time");

        var fixedGuard = MemoryGuard.Fixed(4 * GB, m.Sample, m.Tick); // private is 1 GB
        using MemoryGuard.Lease fixedLease = fixedGuard.Register();
        Assert.IsTrue(fixedLease.CanGrow(3 * GB));
        Assert.IsFalse(fixedLease.CanGrow(3 * GB + 1));
    }

    /// <summary>
    /// A refused doubling leaves the buckets as they are: every state still goes
    /// in and is found again at a load factor far above one, and the gate is
    /// asked again only each time the count doubles.
    /// </summary>
    [TestMethod]
    public void StateStore_RefusedGrowth_RunsOnWithLongerChains()
    {
        var store = new StateStore(keySize: 4, initialBuckets: 16);
        byte[] Key(int i) => BitConverter.GetBytes(i);
        var asked = new List<long>();
        store.GrowthGate = bytes =>
        {
            asked.Add(bytes);
            return false;
        };

        for (int i = 0; i < 1024; i++)
        {
            Assert.AreEqual(i, store.FindOrAdd(Key(i), out bool added));
            Assert.IsTrue(added);
        }

        Assert.AreEqual(16, store.BucketCount);
        Assert.AreEqual(1024, store.Count);
        CollectionAssert.AreEqual(new long[] { 128, 128, 128, 128, 128, 128 }, asked, "asked at 16, 32 ... 512");

        for (int i = 0; i < 1024; i++)
        {
            Assert.AreEqual(i, store.FindOrAdd(Key(i), out bool added));
            Assert.IsFalse(added, $"key {i} lost at load factor 64");
        }

        // Cleared, the store offers a doubling at the table's size again.
        store.Clear();
        store.GrowthGate = null;
        for (int i = 0; i < 100; i++)
        {
            store.FindOrAdd(Key(i), out _);
        }

        Assert.AreEqual(128, store.BucketCount);
    }

    /// <summary>A guard that is never short of memory changes nothing: same answer, same counts.</summary>
    [TestMethod]
    [DataRow(1)]
    [DataRow(4)]
    public void Solver_AmpleMemory_SameSearch(int threads)
    {
        Level level = TestCorpus.Instance.LoadLevel("noground");
        var reduction = LevelReduction.Verified(level, TestCorpus.Solution("noground"));
        SolveResult plain = new Solver(level, reduction).Solve(new SolveOptions { Threads = threads });

        FakeMachine m = Machine(avail: 1000 * GB);
        SolveResult guarded = new Solver(level, reduction).Solve(new SolveOptions
        {
            Threads = threads,
            Memory = MemoryGuard.Max(m.Sample, m.Tick),
        });

        Assert.IsTrue(guarded.Solved, guarded.Status);
        Assert.AreEqual(plain.Moves, guarded.Moves);
        Assert.AreEqual(plain.Expanded, guarded.Expanded);
        Assert.AreEqual(plain.StatesStored, guarded.StatesStored);
    }

    /// <summary>Out of budget from the start: the first check, at 4096 expansions, ends the search with its bound.</summary>
    [TestMethod]
    [DataRow(1)]
    [DataRow(4)]
    public void Solver_StopsAtTheFirstCheck_KeepingTheBound(int threads)
    {
        Level level = TestCorpus.Instance.LoadLevel("wc");
        FakeMachine m = Machine(priv: 3 * GB);
        SolveResult result = new Solver(level, LevelReduction.Verified(level, TestCorpus.Solution("wc"))).Solve(new SolveOptions
        {
            Threads = threads,
            Memory = MemoryGuard.Fixed(2 * GB, m.Sample, m.Tick),
        });

        Assert.IsFalse(result.Solved);
        Assert.AreEqual("memory limit reached (budget)", result.Status);
        Assert.AreEqual(4096, result.Expanded);
        Assert.IsGreaterThan(0, result.DeepestF, "the bound reached is still reported");
    }
}
