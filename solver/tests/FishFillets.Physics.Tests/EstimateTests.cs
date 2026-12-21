using FishFillets.Cli;
using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The A* growth a run records and the time and memory estimates ff1-results.xlsx
/// extrapolates from it (solver/docs/042), plus the window optimiser's deep
/// runs, which now go to window-results only.
/// </summary>
[TestClass]
public sealed class EstimateTests
{
    private const double GB = 1L << 30;

    [TestMethod]
    public void Growth_FromExponentialMarks_IsTheFactorPerMove()
    {
        // 1.1 per move from f=100, one mark per 2 moves (as parity makes it).
        var marks = Enumerable.Range(0, 20).Select(i => (100 + (2 * i), (long)(1e6 * Math.Pow(1.1, 2 * i)))).ToList();
        Assert.AreEqual(1.1, GrowthEstimate.FromMarks(marks), 1e-6);
    }

    [TestMethod]
    public void Growth_UsesTheEndOfTheRun()
    {
        // Fast growth early, slow late: the figure must describe the late part,
        // where an extrapolation starts.
        var marks = new List<(int, long)> { (10, 1), (20, 1_000_000), (30, 4_000_000), (40, 16_000_000) };
        // Last mark 16 M; the nearest earlier mark at most 2 M is f=20 (1 M).
        Assert.AreEqual(Math.Pow(16, 1.0 / 20), GrowthEstimate.FromMarks(marks), 1e-9);
    }

    [TestMethod]
    public void Growth_TooShortToTell_IsZero()
    {
        Assert.AreEqual(0, GrowthEstimate.FromMarks([]));
        Assert.AreEqual(0, GrowthEstimate.FromMarks([(50, 100)]));
        Assert.AreEqual(0, GrowthEstimate.FromMarks([(50, 100), (60, 700)]), "under three doublings");
        Assert.AreEqual(0, GrowthEstimate.FromMarks([(50, 100), (53, 10_000)]), "under four moves");
    }

    [TestMethod]
    public void Solver_RecordsGrowthOnAnUnfinishedRun_AndTheSameCountsAsBefore()
    {
        Level level = TestCorpus.Instance.LoadLevel("steel");
        var reduction = LevelReduction.Verified(level, TestCorpus.Solution("steel"));
        var solver = new Solver(level, reduction);
        SolveResult result = solver.Solve(new SolveOptions { MaxNodes = 300_000, Threads = 1 });

        Assert.IsFalse(result.Solved);
        Assert.IsGreaterThan(1.0, solver.Growth, "a run that reached several f layers measures its growth");
        Assert.AreEqual(result.DeepestF, solver.Layers[^1].F, "the last mark is the bound reported");

        var parallel = new Solver(level, reduction);
        SolveResult again = parallel.Solve(new SolveOptions { MaxNodes = 300_000, Threads = 4 });
        Assert.AreEqual(result.Expanded, again.Expanded);
        CollectionAssert.AreEqual(solver.Layers.ToArray(), parallel.Layers.ToArray(), "serial and parallel mark the same layers");
    }

    private static ResultsRow Row(int bound, double growth, int best = 185, bool proven = false) => new()
    {
        Name = "steel", Best = best, Bundled = best,
        Run = new LevelResult
        {
            Proven = proven, Method = "astar", Bound = bound, Expanded = 250_023_936, Stored = 274_427_256,
            Seconds = 569.7, Growth = growth, BytesPerState = 54.5,
        },
    };

    [TestMethod]
    public void Estimate_SteelFromTodaysRun()
    {
        (double seconds, double bytes) = ResultsEstimate.For(Row(170, 1.1016))!.Value;
        double ratio = Math.Pow(1.1016, 15);
        Assert.AreEqual(569.7 * ratio, seconds, 1e-6);
        Assert.AreEqual(274_427_256 * ratio * 54.5, bytes, 1);
        Assert.AreEqual("41 min", ResultsEstimate.Time(seconds));
        Assert.AreEqual("59 GB", ResultsEstimate.Memory(bytes));
    }

    [TestMethod]
    public void Estimate_NoneWhereThereIsNothingToExtrapolate()
    {
        Assert.IsNull(ResultsEstimate.For(Row(170, 0)), "no growth recorded");
        Assert.IsNull(ResultsEstimate.For(Row(185, 1.1, proven: true)), "proven");
        Assert.IsNull(ResultsEstimate.For(Row(185, 1.1)), "the bound is at the target");
        Assert.IsNull(ResultsEstimate.For(new ResultsRow { Name = "never-run", Best = 100 }));

        ResultsRow shorter = Row(170, 1.1);
        shorter.Bundled = 180; // the target is the shortest known solution
        Assert.AreEqual(Math.Pow(1.1, 10) * 569.7, ResultsEstimate.For(shorter)!.Value.Seconds, 1e-6);
    }

    [TestMethod]
    public void Cells_SolvedShowsWhatItTook_UnsolvedTheEstimateWithATilde()
    {
        ResultsRow unsolved = Row(170, 1.1016);
        Assert.AreEqual("~41 min", ResultsEstimate.TimeCell(unsolved));
        Assert.AreEqual("~59 GB", ResultsEstimate.MemoryCell(unsolved));

        var solved = new ResultsRow
        {
            Name = "stairs", Best = 163, Bundled = 163,
            Run = new LevelResult { Moves = 163, Proven = true, Bound = 163, Stored = 23_552_378, Seconds = 105.2, BytesPerState = 45.6 },
        };
        Assert.AreEqual("1.8 min", ResultsEstimate.TimeCell(solved));
        Assert.AreEqual("1.0 GB", ResultsEstimate.MemoryCell(solved));

        solved.Run.BytesPerState = 0; // solved before bytes per state was recorded
        Assert.IsNull(ResultsEstimate.MemoryCell(solved));
        Assert.IsNull(ResultsEstimate.TimeCell(Row(170, 0)), "unsolved, no growth: blank");
    }

    [TestMethod]
    public void Merge_AnEqualRunThatMeasuredItsMemory_ReplacesOneThatDidNot()
    {
        var runs = new Dictionary<string, LevelResult>
        {
            ["stairs"] = new() { Moves = 163, Proven = true, Bound = 163, Stored = 23_552_378, Seconds = 105.2 },
        };
        ResultsFile.Merge(runs, "stairs", new LevelResult { Moves = 163, Proven = true, Bound = 163, Stored = 20_000_000, Seconds = 30, BytesPerState = 45 });
        Assert.AreEqual(45, runs["stairs"].BytesPerState);
        Assert.AreEqual(20_000_000, runs["stairs"].Stored);

        // Once measured, an equal run does not churn the record.
        ResultsFile.Merge(runs, "stairs", new LevelResult { Moves = 163, Proven = true, Bound = 163, Stored = 1, Seconds = 1, BytesPerState = 50 });
        Assert.AreEqual(45, runs["stairs"].BytesPerState);
    }

    [TestMethod]
    public void Merge_TheSameBoundWithGrowth_ReplacesARunWithout()
    {
        var runs = new Dictionary<string, LevelResult>
        {
            ["computer"] = new() { Method = "astar", Bound = 135, Expanded = 420_000_000, Status = "node limit reached" },
        };
        ResultsFile.Merge(runs, "computer", new LevelResult
        {
            Method = "astar", Bound = 135, Expanded = 433_848_320, Growth = 1.0724, BytesPerState = 36, Status = "memory limit reached (free RAM)",
        });
        Assert.AreEqual(1.0724, runs["computer"].Growth, 1e-9);
        Assert.AreEqual(433_848_320, runs["computer"].Expanded);

        // Already measured: an equal bound does not churn the record.
        ResultsFile.Merge(runs, "computer", new LevelResult { Method = "astar", Bound = 135, Expanded = 1, Growth = 1.5 });
        Assert.AreEqual(1.0724, runs["computer"].Growth, 1e-9);
    }

    [TestMethod]
    public void Merge_ALowerBoundWithGrowth_OnlyFillsTheGrowthIn()
    {
        var runs = new Dictionary<string, LevelResult>
        {
            ["hanoi"] = new() { Method = "astar", Bound = 273, Expanded = 400_000_000, Status = "node limit reached" },
        };
        ResultsFile.Merge(runs, "hanoi", new LevelResult { Method = "astar", Bound = 272, Expanded = 378_826_752, Growth = 1.0302, BytesPerState = 40 });
        Assert.AreEqual(273, runs["hanoi"].Bound);
        Assert.AreEqual(400_000_000, runs["hanoi"].Expanded, "the record stays the higher bound's run");
        Assert.AreEqual(1.0302, runs["hanoi"].Growth, 1e-9);
        Assert.AreEqual(40, runs["hanoi"].BytesPerState);
    }

    [TestMethod]
    public void Estimate_Formats()
    {
        Assert.AreEqual("0.4 s", ResultsEstimate.Time(0.4));
        Assert.AreEqual("30 s", ResultsEstimate.Time(30));
        Assert.AreEqual("5.2 min", ResultsEstimate.Time(5.2 * 60));
        Assert.AreEqual("40 min", ResultsEstimate.Time(40 * 60));
        Assert.AreEqual("5.2 h", ResultsEstimate.Time(5.2 * 3600));
        Assert.AreEqual("3.1 days", ResultsEstimate.Time(3.1 * 86400));
        Assert.AreEqual("12 years", ResultsEstimate.Time(12 * 365.25 * 86400));
        Assert.AreEqual("> 100 years", ResultsEstimate.Time(1e300 * 1e10));

        Assert.AreEqual("850 MB", ResultsEstimate.Memory(850 * 1024 * 1024));
        Assert.AreEqual("5.2 GB", ResultsEstimate.Memory(5.2 * GB));
        Assert.AreEqual("58 GB", ResultsEstimate.Memory(58 * GB));
        Assert.AreEqual("1.4 TB", ResultsEstimate.Memory(1.4 * 1024 * GB));
        Assert.AreEqual("> 1 PB", ResultsEstimate.Memory(double.PositiveInfinity));
    }

    [TestMethod]
    public void ResultsCsv_RoundTripsGrowth_ReadsOldFiles_AndMergeCarriesIt()
    {
        string root = Path.Combine(Path.GetTempPath(), "ffsolve-tests", Guid.NewGuid().ToString("N"));
        string levels = Path.Combine(root, "levels");
        Directory.CreateDirectory(levels);
        Corpus corpus = Corpus.Resolve(levels, Path.Combine(root, "solution"));
        try
        {
            var run = new LevelResult { Method = "astar", Bound = 170, Stored = 10, Growth = 1.1016, BytesPerState = 54.5, Status = "memory limit reached (free RAM)" };
            ResultsFile.Save(corpus, new Dictionary<string, LevelResult> { ["steel"] = run });
            LevelResult back = ResultsFile.Load(corpus.DocsDir)["steel"];
            Assert.AreEqual(1.1016, back.Growth, 1e-9);
            Assert.AreEqual(54.5, back.BytesPerState, 1e-9);

            // A file from before the columns existed still loads, growth unknown.
            string path = ResultsFile.PathFor(corpus.DocsDir);
            File.WriteAllText(path,
                "name;derivedFrom;branch;best;bestAuthor;bundled;our;width;height;items;proven;method;source;bound;expanded;stored;seconds;status;recorded\n" +
                "steel;;UFO;185;x;185;;42;25;23;no;astar;;166;208800067;232194139;1801,3;node limit reached;2026-11-19\n");
            LevelResult old = ResultsFile.Load(corpus.DocsDir)["steel"];
            Assert.AreEqual(166, old.Bound);
            Assert.AreEqual(0, old.Growth);

            // A higher bound brings its growth along.
            var runs = new Dictionary<string, LevelResult> { ["steel"] = old };
            ResultsFile.Merge(runs, "steel", run);
            Assert.AreEqual(170, runs["steel"].Bound);
            Assert.AreEqual(1.1016, runs["steel"].Growth, 1e-9);
            Assert.AreEqual(54.5, runs["steel"].BytesPerState, 1e-9);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    /// <summary>A deep run's row (stride 0) counts for "now" but not for how far the level is covered.</summary>
    [TestMethod]
    public void WindowResults_DeepRow_IsNotCoverage()
    {
        string dir = Path.Combine(Path.GetTempPath(), "ffwg-window-results-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        try
        {
            WindowResults.LevelFacts facts = _ => (1541, 1999);
            WindowResults.Record(dir, facts,
            [
                new WindowRound("map", 40, 4, "full", 1999, 1999, 500, 500, 0, 0, 0, 37, null, null, null, 1000, 10, "", "2026-11-21"),
                new WindowRound("map", 120, 0, "full", 1999, 1997, 30, 27, 1, 2, 0, null, null, null, 8, 5000, 50, "deep", "2026-11-22"),
            ]);

            using var zip = System.IO.Compression.ZipFile.OpenRead(WindowResults.XlsxPath(dir));
            System.Xml.Linq.XNamespace ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
            var cells = System.Xml.Linq.XDocument.Load(zip.GetEntry("xl/worksheets/sheet1.xml")!.Open())
                .Descendants(ns + "c").ToDictionary(c => (string)c.Attribute("r")!);
            Assert.AreEqual("1997", (string?)cells["D2"].Element(ns + "v"), "now: the deep run shortened it");
            Assert.AreEqual("37", (string?)cells["E2"].Element(ns + "v"), "covered: from the full round only");
            Assert.AreEqual("40", (string?)cells["F2"].Element(ns + "v"), "complete up to: not the deep run's 120");
            Assert.AreEqual("40", (string?)cells["G2"].Element(ns + "v"), "largest window: of the full rounds");
            Assert.AreEqual("2", (string?)cells["K2"].Element(ns + "v"), "both rows count as rounds");
        }
        finally
        {
            Directory.Delete(dir, recursive: true);
        }
    }
}
