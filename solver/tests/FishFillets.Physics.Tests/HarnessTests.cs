using System.Text.Json;
using FishFillets.Harness;
using FishFillets.Physics;

namespace FishFillets.Physics.Tests;

/// <summary>
/// The agent harness (`ffgame`, solver/docs/038): the game wrapper must play exactly like
/// the engine, every macro must be exact (the router never disturbs anything; a push
/// moves what it says), the solver tools must return real continuations, and a session
/// must survive being driven one process at a time.
/// </summary>
[TestClass]
public sealed class HarnessTests
{
    public static IEnumerable<object[]> SolvableLevels =>
        TestCorpus.Instance.LevelsWithSolutions().Select(name => new object[] { name });

    public static IEnumerable<object[]> AllLevels =>
        TestCorpus.Instance.LevelNames.Where(TestCorpus.Instance.HasLevel).Select(name => new object[] { name });

    private static Game NewGame(string level) =>
        new(LevelLoader.LoadFile(TestCorpus.Instance.LevelPath(level)));

    private static string BestSolution(string level)
    {
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution(level, out string moves));
        return moves;
    }

    // ---------------------------------------------------------------- game --

    [TestMethod]
    [DynamicData(nameof(SolvableLevels))]
    public void Game_ReplaysEveryReferenceSolution(string level)
    {
        Game game = NewGame(level);
        string moves = BestSolution(level);
        game.ReplayFromStart(moves);
        Assert.IsTrue(game.IsSolved, $"{level}: not solved");
        Assert.AreEqual(moves, game.Moves);
        Assert.IsEmpty(Analysis.Warnings(game), $"{level}: a solved room raised warnings");
    }

    [TestMethod]
    [DynamicData(nameof(AllLevels))]
    public void Map_HasEveryRowAndShowsEveryObject(string level)
    {
        Game game = NewGame(level);
        string map = Renderer.Map(game);
        string[] lines = map.Split(Environment.NewLine, StringSplitOptions.RemoveEmptyEntries);
        Assert.HasCount(game.Level.Height + 2, lines, "two label rows + one per grid row");

        int cw = game.SingleCharMap ? 1 : 2;
        int rowWidth = 4 + (game.Level.Width * cw) + 4;
        for (int y = 0; y < game.Level.Height; y++)
        {
            Assert.AreEqual(rowWidth, lines[y + 2].Length, $"{level}: row {y} width");
        }

        string grid = string.Concat(lines.Skip(2).Select(l => l.Substring(4, game.Level.Width * cw)));
        foreach (GameObject obj in game.Objects.Where(o => !o.IsFish && o.Kind != ObjectKind.Plug && game.IsInRoom(o)))
        {
            string token = cw == 1 ? obj.Id : (obj.Id.Length == 1 ? obj.Id + obj.Id : obj.Id);
            bool found = Enumerable.Range(0, grid.Length / cw).Any(i => grid.Substring(i * cw, cw) == token);
            Assert.IsTrue(found, $"{level}: {obj.Id} not on the map");
        }

        // The full state view must render on every level without throwing.
        StringAssert.Contains(Renderer.FullState(game, level), "Goals:");
    }

    [TestMethod]
    public void Labels_LowercaseLightUppercaseHeavy_AndOverflowGetsSuffixes()
    {
        Game start = NewGame("start");
        Assert.IsTrue(start.SingleCharMap);
        Assert.AreEqual(ObjectKind.Heavy, start.Find("A")!.Kind);
        Assert.AreEqual(ObjectKind.Light, start.Find("a")!.Kind);
        Assert.AreEqual("small", start.Find("S")!.Id);

        Game gems = NewGame("gems");
        Assert.IsFalse(gems.SingleCharMap, "gems has more than 26 light items");
        Assert.IsNotNull(gems.Find("a1"));
        Assert.AreEqual(gems.Objects.Count, gems.Objects.Select(o => o.Id).Distinct().Count());
    }

    // -------------------------------------------------------------- router --

    [TestMethod]
    [DynamicData(nameof(AllLevels))]
    public void Router_PathsMoveOnlyTheFish(string level)
    {
        Game game = NewGame(level);
        foreach (GameObject fish in game.Fish)
        {
            var router = new Router(game, fish);
            router.Run();
            ModelSnap[] start = game.Snapshot();

            // The farthest placement exercises the longest path; check a spread of them.
            var sample = router.Order.Where((_, i) => i % Math.Max(1, router.Order.Count / 8) == 0).Append(router.Order[^1]);
            foreach (int placement in sample)
            {
                Game replay = NewGame(level);
                string path = router.PathTo(placement);
                foreach (char c in path)
                {
                    Assert.AreEqual(StepResult.Applied, replay.Step(c), $"{level}: {fish.Id} path {path}");
                }

                ModelSnap[] end = replay.Snapshot();
                (int x, int y, bool left) = router.Decode(placement);
                Assert.AreEqual((short)x, end[fish.Model].X);
                Assert.AreEqual((short)y, end[fish.Model].Y);
                Assert.AreEqual(left, end[fish.Model].IsLeft);
                for (int m = 0; m < start.Length; m++)
                {
                    if (m != fish.Model)
                    {
                        Assert.AreEqual(start[m], end[m], $"{level}: routing {fish.Id} disturbed model {m}");
                    }
                }
            }

            // The room is left exactly as found.
            CollectionAssert.AreEqual(start, game.Snapshot());

            foreach ((int placement, char symbol) in router.Exits)
            {
                Game replay = NewGame(level);
                foreach (char c in router.PathTo(placement) + symbol)
                {
                    Assert.AreEqual(StepResult.Applied, replay.Step(c));
                }

                Assert.IsTrue(replay.State(fish).IsOut, $"{level}: exit route does not take {fish.Id} out");
            }
        }
    }

    // -------------------------------------------------------------- search --

    [TestMethod]
    public void Conditions_ParseTheDocumentedSyntax()
    {
        Game game = NewGame("start");
        foreach (string ok in new[] { "solved", "small.out", "big.in", "A.x=10", "a.y>=3", "a.x != 4", "small=8,17", "big@19,17", "B.dead", "small.left" })
        {
            _ = Condition.Parse(game, ok);
        }

        Assert.IsTrue(Condition.Parse(game, "small=8,17").Holds(game.Room));
        Assert.IsTrue(Condition.Parse(game, "A.y<11").Holds(game.Room));
        Assert.IsFalse(Condition.Parse(game, "small.out").Holds(game.Room));
        foreach (string bad in new[] { "", "nonsense", "zz.x=1", "a.q=1", "a.x~1" })
        {
            Assert.ThrowsExactly<HarnessException>(() => Condition.Parse(game, bad), bad);
        }
    }

    [TestMethod]
    public void Search_FindsTheShortestPathToASubgoal()
    {
        Game game = NewGame("start");
        var goal = new[] { Condition.Parse(game, "small=8,15") };
        SearchResult result = SubgoalSearch.Run(game, goal, new SearchOptions());
        Assert.AreEqual(SearchStatus.Found, result.Status);
        Assert.AreEqual("uu", result.Moves);
        Assert.AreEqual(0, game.MoveCount, "search must not play anything");

        foreach (char c in result.Moves)
        {
            game.Step(c);
        }

        Assert.IsTrue(goal[0].Holds(game.Room));
    }

    [TestMethod]
    public void Search_ProvesImpossibility_WhenTheSpaceIsExhausted()
    {
        // The small fish alone can never move the heavy column.
        Game game = NewGame("start");
        var goal = new[] { Condition.Parse(game, "A.x!=15") };
        SearchResult result = SubgoalSearch.Run(game, goal, new SearchOptions { Movers = [game.Find("small")!], MaxNodes = 5_000_000 });
        Assert.AreEqual(SearchStatus.Impossible, result.Status);
    }

    // ------------------------------------------------------- solve from here --

    [TestMethod]
    public void SolveFromHere_MidSolution_FindsTheOptimalRemainder()
    {
        // start's bundled solution is proven optimal (54), so from any state on it the
        // optimal remainder is exactly what is left of it.
        string best = BestSolution("start");
        Assert.AreEqual(54, best.Length);
        Game game = NewGame("start");
        game.ReplayFromStart(best[..20]);

        SolveFromHereResult result = SolveFromHere.Run(game, new SolveFromHereOptions());
        Assert.IsTrue(result.Verified);
        Assert.AreEqual(34, result.Moves!.Length);
        Assert.IsTrue(result.Search.Optimal);
        Assert.IsTrue(SolutionValidator.Validate(new Room(game.Level), best[..20] + result.Moves).Solved);
    }

    [TestMethod]
    public void SolveFromHere_AfterOneFishLeft_StillSolves()
    {
        string best = BestSolution("start");
        Game game = NewGame("start");
        int i = 0;
        while (game.Fish.All(game.IsInRoom))
        {
            Assert.AreEqual(StepResult.Applied, game.Step(best[i++]));
        }

        Assert.IsFalse(game.IsSolved);
        SolveFromHereResult result = SolveFromHere.Run(game, new SolveFromHereOptions());
        Assert.IsTrue(result.Verified, result.Search.Status);
        Assert.AreEqual(best.Length - i, result.Moves!.Length);
    }

    [TestMethod]
    public void SolveFromHere_RefusesALostPosition()
    {
        (Game game, _) = FindDeath("briefcase");
        SolveFromHereResult result = SolveFromHere.Run(game, new SolveFromHereOptions());
        Assert.IsNotNull(result.Refusal);
    }

    /// <summary>A state on the reference solution plus one move that kills a fish.</summary>
    private static (Game Game, string Moves) FindDeath(string level)
    {
        string best = BestSolution(level);
        for (int prefix = 0; prefix <= best.Length; prefix++)
        {
            Game probe = NewGame(level);
            probe.ReplayFromStart(best[..prefix]);
            foreach (GameObject fish in probe.Fish)
            {
                foreach (Dir dir in new[] { Dir.Up, Dir.Down, Dir.Left, Dir.Right })
                {
                    Game game = NewGame(level);
                    game.ReplayFromStart(best[..prefix]);
                    if (game.IsInRoom(fish) && game.Step(Game.Symbol(fish, dir)) == StepResult.Applied && game.IsLost)
                    {
                        return (game, game.Moves);
                    }
                }
            }
        }

        Assert.Fail($"no one-move death found along {level}'s solution");
        return default;
    }

    // ----------------------------------------------------------------- CLI --

    private sealed class TempSession : IDisposable
    {
        public string Dir { get; } = Path.Combine(Path.GetTempPath(), "ffgame-test-" + Guid.NewGuid().ToString("N"));

        public (int Code, string Output) Run(params string[] args)
        {
            var writer = new StringWriter();
            int code = new FishFillets.Harness.Cli(writer).Run([.. args, "--session", Dir]);
            return (code, writer.ToString());
        }

        public void Dispose()
        {
            if (Directory.Exists(Dir))
            {
                Directory.Delete(Dir, recursive: true);
            }
        }
    }

    [TestMethod]
    public void Cli_PlaysAWholeLevelAcrossInvocations()
    {
        using var s = new TempSession();
        string best = BestSolution("start");

        (int code, string output) = s.Run("new", "start", "--track", "raw");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "Level start");

        // Three separate processes' worth of state: move, move, undo, move.
        Assert.AreEqual(0, s.Run("move", best[..10]).Code);
        Assert.AreEqual(0, s.Run("move", best[10..11]).Code);
        (code, output) = s.Run("undo");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "Undid:");

        Assert.AreEqual(0, s.Run("checkpoint", "save", "ten").Code);
        Assert.AreEqual(0, s.Run("restart").Code);
        (code, output) = s.Run("checkpoint", "load", "ten");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "total moves: 10");

        (code, output) = s.Run("move", best[10..]);
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "*** SOLVED in 54 moves (confirmed by an independent replay)");

        string solution = File.ReadAllText(Path.Combine(s.Dir, "solution.lua"));
        StringAssert.Contains(solution, $"saved_moves = '{best}'");

        (code, output) = s.Run("report", "--json");
        Assert.AreEqual(0, code, output);
        using JsonDocument report = JsonDocument.Parse(output);
        Assert.IsTrue(report.RootElement.GetProperty("solved").GetBoolean());
        Assert.AreEqual(54, report.RootElement.GetProperty("solutionMoves").GetInt32());
        Assert.AreEqual(1.0, report.RootElement.GetProperty("efficiency").GetDouble(), 1e-9);
    }

    [TestMethod]
    public void Cli_RepeatCountsAndBlockedMovesAreExplained()
    {
        using var s = new TempSession();
        s.Run("new", "start");
        (int code, string output) = s.Run("move", "u2");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "played 2 of 2");
        StringAssert.Contains(output, "small: (8,17) -> (8,15)");

        // Straight down the big fish would push b into the floor.
        (code, output) = s.Run("move", "D");
        StringAssert.Contains(output, "is blocked");
        Assert.AreEqual(0, code);

        (code, output) = s.Run("move", "x");
        Assert.AreEqual(2, code);
        StringAssert.Contains(output, "not a move letter");
    }

    [TestMethod]
    public void Cli_TracksGateTheTools()
    {
        using var s = new TempSession();
        s.Run("new", "start", "--track", "raw");
        Assert.AreEqual(2, s.Run("goto", "small", "8", "15").Code);
        Assert.AreEqual(2, s.Run("solve").Code);

        s.Run("new", "start", "--track", "macro", "--force");
        Assert.AreEqual(0, s.Run("goto", "small", "8", "15").Code);
        Assert.AreEqual(2, s.Run("search", "small.out").Code);
    }

    [TestMethod]
    public void Cli_PushMacro_MovesTheItemOrPlaysNothing()
    {
        using var s = new TempSession();
        s.Run("new", "start", "--track", "macro");
        (int code, string output) = s.Run("push", "A", "left", "4");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "A: (15,10) -> (11,14)");

        // A fifth push is blocked: all-or-nothing, nothing is added.
        (code, output) = s.Run("push", "A", "left", "1");
        Assert.AreEqual(2, code, output);
        StringAssert.Contains(output, "Nothing was played");
        StringAssert.Contains(s.Run("history").Output, "All moves (8)");
    }

    [TestMethod]
    public void Cli_ADeathIsReportedAndOnlyUndoHelps()
    {
        (Game dead, string moves) = FindDeath("briefcase");
        Assert.IsTrue(dead.IsLost);

        using var s = new TempSession();
        s.Run("new", "briefcase");
        Assert.AreEqual(0, s.Run("move", moves[..^1]).Code);
        (int code, string output) = s.Run("move", moves[^1..]);
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "DIED");
        StringAssert.Contains(output, "Status: LOST");

        Assert.AreEqual(2, s.Run("move", "u").Code);
        (code, output) = s.Run("undo");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "Status: playing");
        StringAssert.Contains(s.Run("report").Output, "deaths: 1");
    }

    [TestMethod]
    public void Cli_ASimulatedDeathIsNeitherPlayedNorCountedAsADeath()
    {
        (_, string moves) = FindDeath("briefcase");

        using var s = new TempSession();
        s.Run("new", "briefcase");
        Assert.AreEqual(0, s.Run("move", moves[..^1]).Code);
        (int code, string output) = s.Run("simulate", moves[^1..]);
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "SIMULATION ONLY");

        string last = File.ReadLines(Path.Combine(s.Dir, "log.jsonl")).Last();
        using (JsonDocument entry = JsonDocument.Parse(last))
        {
            Assert.AreEqual(0, entry.RootElement.GetProperty("added").GetInt32(), last);
            Assert.AreEqual(moves.Length - 1, entry.RootElement.GetProperty("total").GetInt32(), last);
            StringAssert.StartsWith(entry.RootElement.GetProperty("status").GetString(), "simulated: LOST");
            Assert.IsGreaterThanOrEqualTo(0L, entry.RootElement.GetProperty("ms").GetInt64());
        }

        (code, output) = s.Run("report", "--json");
        Assert.AreEqual(0, code, output);
        using JsonDocument report = JsonDocument.Parse(output);
        Assert.AreEqual(0, report.RootElement.GetProperty("deaths").GetInt32());
        Assert.AreEqual(1, report.RootElement.GetProperty("simulations").GetInt32());
        Assert.AreEqual(1, report.RootElement.GetProperty("simulatedDeaths").GetInt32());
        Assert.AreEqual(moves.Length - 1, report.RootElement.GetProperty("currentMoves").GetInt32());
        Assert.IsTrue(report.RootElement.TryGetProperty("agentSeconds", out _));
        Assert.IsTrue(report.RootElement.TryGetProperty("solverSeconds", out _));
    }

    [TestMethod]
    public void Cli_SolverLimitsCutAndRefuse()
    {
        using var s = new TempSession();
        s.Run("new", "start", "--solver-max", "2");
        StringAssert.Contains(s.Run("help").Output, "at most 2 s per search/solve call");
        (int code, string output) = s.Run("search", "small.out", "--seconds", "500");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "--seconds cut to 2 s (at most 2 s per call)");

        using var t = new TempSession();
        t.Run("new", "start", "--solver-budget", "0.5");
        (code, output) = t.Run("solve");
        Assert.AreEqual(2, code, output);
        StringAssert.Contains(output, "solver time budget of this session");
        Assert.AreEqual(0, t.Run("move", "u").Code, "the budget limits only the solver");
    }

    [TestMethod]
    public void Cli_AnonymousSessionsHideTheLevelName()
    {
        using var s = new TempSession();
        (_, string output) = s.Run("new", "start", "--anonymous");
        Assert.IsFalse(output.Contains("start", StringComparison.Ordinal), output);
        StringAssert.Contains(s.Run("state").Output, "Level (hidden)");
    }

    [TestMethod]
    public void Cli_SolveSaysWhenThePositionIsLost()
    {
        // wc: the big fish pushing b two cells right (instead of one) holds A in a dead end;
        // found by playtesting the harness (solver/docs/038).
        using var s = new TempSession();
        s.Run("new", "wc", "--track", "full", "--quiet");
        Assert.AreEqual(0, s.Run("move", "URRURRRRR").Code);
        (int code, string output) = s.Run("solve");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "NO SOLUTION FOUND");
        StringAssert.Contains(output, "looks lost");

        s.Run("restart");
        (code, output) = s.Run("solve");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "SOLUTION from here: 100 moves (shortest possible)");
    }

    [TestMethod]
    public void Cli_PlaysAScenarioByNameAndShowsItsLessonOnceSolved()
    {
        Micro.MicroLevel scenario = Micro.ScenarioCorpus.Get("lift-light-lid");
        string optimal = Micro.ReferenceBfs.For(scenario).OptimalMoves()!;

        using var s = new TempSession();
        (int code, string output) = s.Run("new", "lift-light-lid", "--track", "macro");
        Assert.AreEqual(0, code, output);
        Assert.IsFalse(output.Contains("Lesson", StringComparison.Ordinal), "the lesson is a spoiler before solving");

        (code, output) = s.Run("move", optimal);
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, $"*** SOLVED in {scenario.Expect} moves");
        StringAssert.Contains(output, $"Shortest possible: {scenario.Expect} moves.");
        StringAssert.Contains(output, "Lesson: " + scenario.Lesson);

        (code, output) = s.Run("report", "--json");
        Assert.AreEqual(0, code, output);
        using JsonDocument report = JsonDocument.Parse(output);
        Assert.AreEqual(scenario.Expect, report.RootElement.GetProperty("bestKnown").GetInt32());
        Assert.AreEqual(1.0, report.RootElement.GetProperty("efficiency").GetDouble(), 1e-9);
    }

    [TestMethod]
    public void Cli_LevelsListsEveryScenario()
    {
        using var s = new TempSession();
        (int code, string output) = s.Run("levels");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "SCENARIOS");
        foreach (Micro.MicroLevel scenario in Micro.ScenarioCorpus.All)
        {
            StringAssert.Contains(output, scenario.Name);
        }
    }

    [TestMethod]
    public void Cli_PlaysALvlFileByPathAndRejectsABrokenOne()
    {
        using var s = new TempSession();
        string path = Path.Combine(Micro.ScenarioCorpus.Dir, "push-off-back.lvl");
        (int code, string output) = s.Run("new", path);
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "Level push-off-back");

        // The scenario's trap, through the harness: pushing the block off the big fish's back.
        (code, output) = s.Run("move", "rr");
        Assert.AreEqual(0, code, output);
        StringAssert.Contains(output, "the big fish DIED");

        string broken = Path.Combine(s.Dir, "broken.lvl");
        Directory.CreateDirectory(s.Dir);
        File.WriteAllText(broken, "# s: fish_small >\nXXXXX\nXsssQ\nXXXXX\n");
        (code, output) = s.Run("new", broken, "--force");
        Assert.AreEqual(2, code, output);
        StringAssert.Contains(output, "broken.lvl: map character 'Q'");
    }
}
