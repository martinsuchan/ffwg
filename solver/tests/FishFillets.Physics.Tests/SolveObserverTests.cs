using System.Diagnostics;

using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The live view (<see cref="SolveObserver"/>, <c>ffsolve solve --view</c>) is
/// only worth anything if what it shows is true and watching changes nothing.
/// So: every snapshot's boards must be exactly what replaying its move strings
/// produces, the best node must really be the closest seen, and an observed or
/// paused search must expand the same nodes and return the same answer as an
/// unobserved one - serially and in parallel.
/// </summary>
[TestClass]
public sealed class SolveObserverTests
{
    // About 200k expansions (~1 s): dozens of snapshots at one per 4,096-expansion gate.
    private const string LevelName = "wc";

    private static readonly Lazy<(Level Level, LevelReduction Reduction, SolveResult Plain)> Baseline = new(() =>
    {
        Level level = TestCorpus.Instance.LoadLevel(LevelName);
        LevelReduction reduction = LevelReduction.Verified(level, TestCorpus.Solution(LevelName));
        SolveResult plain = new Solver(level, reduction).Solve(Options(null, threads: 1));
        Assert.IsTrue(plain.Solved, plain.Status);
        return (level, reduction, plain);
    }, isThreadSafe: true);

    private static SolveOptions Options(SolveObserver? observer, int threads) =>
        new() { TimeLimit = TimeSpan.FromMinutes(2), Threads = threads, Observer = observer };

    [TestMethod]
    [DataRow(1)]
    [DataRow(4)]
    public void SnapshotsShowWhatTheirMovesReplayTo(int threads)
    {
        (Level level, LevelReduction reduction, SolveResult plain) = Baseline.Value;
        var snapshots = new List<SolveSnapshot>();
        var observer = new SolveObserver { Seconds = 0, Snapshot = snapshots.Add };

        SolveResult result = new Solver(level, reduction).Solve(Options(observer, threads));

        AssertSameSearch(plain, result);
        Assert.IsGreaterThanOrEqualTo(10, snapshots.Count, "expected a snapshot at every 4,096-expansion gate");

        int[][] classes = ItemSymmetry.Classes(level, reduction.MobileModels)
            .Select(c => c.Select(slot => reduction.MobileModels[slot]).ToArray())
            .ToArray();
        int lowestCurrentH = int.MaxValue;
        long lastExpanded = 0;
        foreach (SolveSnapshot snapshot in snapshots)
        {
            Assert.AreEqual(0, snapshot.Expanded % 4096, "snapshots come on the progress gate");
            Assert.IsGreaterThan(lastExpanded, snapshot.Expanded);
            lastExpanded = snapshot.Expanded;
            Assert.IsFalse(snapshot.Paused);
            Assert.IsGreaterThan(0L, snapshot.MemoryBytes);
            Assert.AreEqual(snapshot.F, snapshot.Current.G + snapshot.Current.H, "at weight 1 the bucket is g + h");

            Assert.IsNotNull(snapshot.Best);
            lowestCurrentH = Math.Min(lowestCurrentH, snapshot.Current.H);
            Assert.IsLessThanOrEqualTo(lowestCurrentH, snapshot.Best.H, "best must be at least as close as anything expanded");

            AssertReplays(level, classes, snapshot.Current);
            AssertReplays(level, classes, snapshot.Best);
        }
    }

    /// <summary>
    /// society declares its snail (item 11) at (7,2); the opening drops it to (7,12),
    /// and the reduction freezes it there. The view must show it where it rests,
    /// not where the level file declares it.
    /// </summary>
    [TestMethod]
    [DataRow(1)]
    [DataRow(4)]
    public void FrozenModelsAreShownWhereTheOpeningSettledThem(int threads)
    {
        Level level = TestCorpus.Instance.LoadLevel("society");
        LevelReduction reduction = LevelReduction.Verified(level, TestCorpus.Solution("society"));
        Assert.IsNotEmpty(reduction.FrozenModels, "society is expected to have a frozen model");
        var snapshots = new List<SolveSnapshot>();
        var observer = new SolveObserver { Seconds = 0, Snapshot = snapshots.Add };

        new Solver(level, reduction).Solve(new SolveOptions { MaxNodes = 40_000, Threads = threads, Observer = observer });

        Assert.IsNotEmpty(snapshots);
        int[][] classes = ItemSymmetry.Classes(level, reduction.MobileModels)
            .Select(c => c.Select(slot => reduction.MobileModels[slot]).ToArray())
            .ToArray();
        foreach (SolveSnapshot snapshot in snapshots)
        {
            AssertReplays(level, classes, snapshot.Current);
            AssertReplays(level, classes, snapshot.Best!);
        }
    }

    [TestMethod]
    public void PauseIsExcludedFromElapsedAndChangesNothing()
    {
        (Level level, LevelReduction reduction, SolveResult plain) = Baseline.Value;
        const int pauseMs = 300;
        Task? resumer = null;
        int count = 0;
        var observer = new SolveObserver { Seconds = 0 };
        observer.Snapshot = snapshot =>
        {
            if (++count == 1)
            {
                observer.Pause();
                resumer = Task.Run(async () =>
                {
                    await Task.Delay(pauseMs);
                    observer.Resume();
                });
            }
        };

        var wall = Stopwatch.StartNew();
        SolveResult result = new Solver(level, reduction).Solve(Options(observer, threads: 1));
        wall.Stop();
        resumer!.Wait();

        AssertSameSearch(plain, result);
        Assert.IsFalse(observer.IsPaused);
        TimeSpan excluded = wall.Elapsed - result.Elapsed;
        Assert.IsGreaterThanOrEqualTo(
            TimeSpan.FromMilliseconds(pauseMs - 50), excluded,
            $"the solve's elapsed ({result.Elapsed}) should exclude the pause; wall {wall.Elapsed}");
    }

    [TestMethod]
    [DataRow(1)]
    [DataRow(4)]
    public void StepLetsExactlyOneSnapshotThrough(int threads)
    {
        (Level level, LevelReduction reduction, SolveResult plain) = Baseline.Value;
        var snapshots = new List<SolveSnapshot>();
        var observer = new SolveObserver { Seconds = 0 };
        observer.Snapshot = snapshot =>
        {
            lock (snapshots)
            {
                snapshots.Add(snapshot);
                Monitor.PulseAll(snapshots);
            }

            if (snapshots.Count == 1)
            {
                observer.Pause();
            }
        };

        Task<SolveResult> solve = Task.Run(() => new Solver(level, reduction).Solve(Options(observer, threads)));

        WaitForCount(snapshots, 1);
        Thread.Sleep(200);
        Assert.HasCount(1, snapshots, "nothing may get through while paused");
        Assert.IsTrue(observer.IsPaused);

        observer.Step();
        WaitForCount(snapshots, 2);
        Thread.Sleep(200);
        Assert.HasCount(2, snapshots, "a step lets exactly one snapshot through");
        Assert.IsTrue(observer.IsPaused, "a step pauses again after its snapshot");
        Assert.IsTrue(snapshots[1].Paused, "the stepped snapshot says the search stops after it");
        Assert.AreEqual(snapshots[0].Expanded + 4096, snapshots[1].Expanded, "a step runs to the next gate");

        observer.Step();
        WaitForCount(snapshots, 3);
        Thread.Sleep(100);
        Assert.HasCount(3, snapshots);

        observer.Resume();
        Assert.IsTrue(solve.Wait(TimeSpan.FromMinutes(2)), "the search should finish once resumed");
        AssertSameSearch(plain, solve.Result);
        Assert.IsGreaterThan(3, snapshots.Count);
        Assert.IsFalse(snapshots[^1].Paused);
    }

    [TestMethod]
    public void ProtocolRoundTripsEveryMessage()
    {
        var node = new SolveNode(12, 30, "lluR", [new ModelPosition(0, 0, false, false, false, false), new ModelPosition(-1000, -1000, false, true, true, true), new ModelPosition(4, 7, true, false, false, true)]);
        var snapshot = new SolveSnapshot(1.5, 4096, 9000, 2730.6, 123456789, 42, node, node with { G = 20, H = 5 }, true);

        ViewMessage hello = RoundTrip(ViewProtocol.HelloMessage("wc", @"C:\git\ffwg\solver\levels", [1, 2, 5], "A*, 4 threads\nweight 1"));
        Assert.AreEqual(ViewProtocol.Hello, hello.Type);
        Assert.AreEqual("wc", hello.Level);
        Assert.AreEqual(@"C:\git\ffwg\solver\levels", hello.LevelsDir);
        CollectionAssert.AreEqual(new[] { 1, 2, 5 }, hello.Mobile);
        Assert.AreEqual("A*, 4 threads\nweight 1", hello.Settings);
        Assert.IsNull(hello.Snapshot);

        ViewMessage tick = RoundTrip(ViewProtocol.TickMessage(snapshot));
        Assert.AreEqual(ViewProtocol.Tick, tick.Type);
        Assert.IsNotNull(tick.Snapshot);
        Assert.AreEqual(snapshot with { Current = null!, Best = null }, tick.Snapshot with { Current = null!, Best = null });
        AssertSameNode(snapshot.Current, tick.Snapshot.Current);
        AssertSameNode(snapshot.Best!, tick.Snapshot.Best!);

        ViewMessage tickNoBest = RoundTrip(ViewProtocol.TickMessage(snapshot with { Best = null }));
        Assert.IsNull(tickNoBest.Snapshot!.Best);

        ViewMessage done = RoundTrip(ViewProtocol.DoneMessage(true, 100, 100, "solved"));
        Assert.AreEqual(new ViewMessage { Type = ViewProtocol.Done, Solved = true, Length = 100, Bound = 100, Status = "solved" }, done);

        ViewMessage limit = RoundTrip(ViewProtocol.DoneMessage(
            new SolveResult(null, false, "node limit reached", 10, 20, 30, 0, TimeSpan.Zero)));
        Assert.AreEqual(new ViewMessage { Type = ViewProtocol.Done, Solved = false, Status = "node limit reached" }, limit);

        foreach (string command in new[] { ViewProtocol.Pause, ViewProtocol.Resume, ViewProtocol.Step })
        {
            Assert.AreEqual(ViewProtocol.Command(command), RoundTrip(ViewProtocol.Command(command)));
        }
    }

    [TestMethod]
    public void ProtocolUsesCamelCaseLinesAndRejectsGarbage()
    {
        var writer = new StringWriter();
        ViewProtocol.Write(writer, ViewProtocol.Command(ViewProtocol.Pause));
        ViewProtocol.Write(writer, ViewProtocol.DoneMessage(true, 54, 54, "solved"));
        string[] lines = writer.ToString().Split(writer.NewLine, StringSplitOptions.RemoveEmptyEntries);
        Assert.HasCount(2, lines);
        Assert.AreEqual("""{"type":"pause"}""", lines[0]);
        Assert.AreEqual("""{"type":"done","solved":true,"length":54,"bound":54,"status":"solved"}""", lines[1]);

        string tick = ViewProtocol.Serialize(ViewProtocol.TickMessage(new SolveSnapshot(
            1, 2, 3, 4, 5, 6, new SolveNode(1, 2, "u", [new ModelPosition(3, 4, true, false, false, true)]), null, false)));
        Assert.Contains("\"models\":[{\"x\":3,\"y\":4,\"alive\":true,\"out\":false,\"lost\":false,\"left\":true}]", tick);
        Assert.Contains("\"memoryBytes\":5", tick);
        Assert.DoesNotContain("\"best\"", tick);

        Assert.IsFalse(ViewProtocol.TryRead(null, out _));
        Assert.IsFalse(ViewProtocol.TryRead("   ", out _));
        Assert.IsFalse(ViewProtocol.TryRead("{not json", out _));
        Assert.IsFalse(ViewProtocol.TryRead("""{"level":"wc"}""", out _), "a message needs a type");
        Assert.IsTrue(ViewProtocol.TryRead("""{"type":"wave","extra":1}""", out ViewMessage? unknown));
        Assert.AreEqual("wave", unknown.Type);

        var observer = new SolveObserver();
        Assert.IsTrue(ViewProtocol.Apply(ViewProtocol.Command(ViewProtocol.Pause), observer));
        Assert.IsTrue(observer.IsPaused);
        Assert.IsTrue(ViewProtocol.Apply(ViewProtocol.Command(ViewProtocol.Resume), observer));
        Assert.IsFalse(observer.IsPaused);
        Assert.IsFalse(ViewProtocol.Apply(unknown, observer));
    }

    private static ViewMessage RoundTrip(ViewMessage message)
    {
        string line = ViewProtocol.Serialize(message);
        Assert.DoesNotContain("\n", line, "one message, one line");
        Assert.IsTrue(ViewProtocol.TryRead(line, out ViewMessage? back), line);
        return back;
    }

    private static void AssertSameNode(SolveNode expected, SolveNode actual)
    {
        Assert.AreEqual(expected.G, actual.G);
        Assert.AreEqual(expected.H, actual.H);
        Assert.AreEqual(expected.Moves, actual.Moves);
        CollectionAssert.AreEqual(expected.Models.ToArray(), actual.Models.ToArray());
    }

    private static void AssertSameSearch(SolveResult expected, SolveResult actual)
    {
        Assert.AreEqual(expected.Status, actual.Status);
        Assert.AreEqual(expected.Moves, actual.Moves);
        Assert.AreEqual(expected.Expanded, actual.Expanded, "observing must not change the search");
        Assert.AreEqual(expected.Generated, actual.Generated);
        Assert.AreEqual(expected.StatesStored, actual.StatesStored);
        Assert.AreEqual(expected.DeepestF, actual.DeepestF);
    }

    /// <summary>
    /// Replays the node's moves from the start and checks the board matches -
    /// identical (merged) items as a multiset per class, since the store keeps
    /// them sorted rather than in the order the replay puts them.
    /// </summary>
    private static void AssertReplays(Level level, int[][] classes, SolveNode node)
    {
        var room = new Room(level);
        foreach (char move in node.Moves)
        {
            Assert.IsTrue(room.ApplyMove(move), $"move '{move}' of {node.Moves} does nothing");
        }

        Assert.HasCount(level.Models.Length, node.Models);
        var merged = classes.SelectMany(c => c).ToHashSet();
        for (int i = 0; i < level.Models.Length; i++)
        {
            if (!merged.Contains(i))
            {
                Assert.AreEqual(Position(room, i), node.Models[i], $"model {i} after {node.Moves}");
            }
        }

        foreach (int[] members in classes)
        {
            CollectionAssert.AreEquivalent(
                members.Select(i => Position(room, i)).ToArray(),
                members.Select(i => node.Models[i]).ToArray(),
                $"identical items {string.Join(",", members)} after {node.Moves}");
        }
    }

    private static ModelPosition Position(Room room, int model)
    {
        ref readonly ModelState m = ref room.State(model);
        return new ModelPosition(m.X, m.Y, m.IsAlive, m.IsOut, m.IsLost, m.IsLeft);
    }

    private static void WaitForCount(List<SolveSnapshot> snapshots, int count)
    {
        var deadline = Stopwatch.StartNew();
        lock (snapshots)
        {
            while (snapshots.Count < count)
            {
                Assert.IsLessThan(TimeSpan.FromSeconds(60), deadline.Elapsed, $"timed out waiting for snapshot {count}");
                Monitor.Wait(snapshots, 100);
            }
        }
    }
}
