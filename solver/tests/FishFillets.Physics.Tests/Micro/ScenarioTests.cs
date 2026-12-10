using FishFillets.Search;

namespace FishFillets.Physics.Tests.Micro;

/// <summary>
/// The scenario set (<c>solver/scenarios/*.lvl</c>, <see cref="ScenarioCorpus"/>): one small
/// level per classic item situation - pushing, lifting, dropping, propping, handing over -
/// each with a one-line lesson and the traps it guards against (solver/docs/039).
///
/// <para>Every claim a file makes is judged against the independent oracle
/// (<see cref="ReferenceBfs"/>), never against a solver under test: the optimum, and for
/// each trap that its prefix is still solvable and its last move kills a fish, leaves no
/// solution, or is refused. The default A* then has to match the optimum.</para>
///
/// <para>Unlike <c>Micro/Levels</c>, these levels are not in the solver matrix or the
/// node-count baseline: they pin the rules a player has to learn, not search internals.</para>
/// </summary>
[TestClass]
public sealed class ScenarioTests
{
    public static IEnumerable<object[]> AllScenarios => ScenarioCorpus.All.Select(l => new object[] { l.Name });

    [TestMethod]
    public void Corpus_IsThereAndSharesNoNameWithTheMicroLevels()
    {
        Assert.IsGreaterThanOrEqualTo(12, ScenarioCorpus.All.Count, "the scenario set went missing");

        // ReferenceBfs caches graphs by level name, so the two sets must not collide.
        var clash = ScenarioCorpus.All.Select(l => l.Name).Intersect(MicroCorpus.All.Select(l => l.Name)).ToList();
        Assert.IsEmpty(clash, $"scenario names also used in Micro/Levels: {string.Join(", ", clash)}");
    }

    /// <summary><c>ffgame</c> finds scenarios through <see cref="Corpus"/>; it must see the same set.</summary>
    [TestMethod]
    public void Corpus_FindsTheSameScenarios()
    {
        CollectionAssert.AreEqual(
            ScenarioCorpus.All.Select(l => l.Name).ToList(),
            Corpus.Resolve().ScenarioNames.ToList());
    }

    /// <summary>The set's own contract: 10-20 moves, a lesson, at least one trap.</summary>
    [TestMethod]
    [DynamicData(nameof(AllScenarios))]
    public void Scenario_HasTenToTwentyMovesALessonAndATrap(string name)
    {
        MicroLevel micro = ScenarioCorpus.Get(name);
        Assert.IsNotNull(micro.Expect, $"{name}: a scenario must be solvable");
        Assert.IsTrue(micro.Expect is >= 10 and <= 20, $"{name}: expect {micro.Expect} is outside 10-20");
        Assert.IsFalse(string.IsNullOrWhiteSpace(micro.Lesson), $"{name}: missing '# lesson:'");
        Assert.IsNotEmpty(micro.Traps, $"{name}: missing '# trap:'");
    }

    [TestMethod]
    [DynamicData(nameof(AllScenarios))]
    public void Oracle_ConfirmsExpectedOptimum(string name)
    {
        MicroLevel micro = ScenarioCorpus.Get(name);
        StateGraph graph = ReferenceBfs.For(micro);

        Assert.AreEqual(
            micro.Expect, graph.Optimum,
            $"{name}: the file says {micro.Expect}, the oracle finds {graph.Optimum?.ToString() ?? "none"} " +
            $"over {graph.Count:N0} states (one optimum: {graph.OptimalMoves() ?? "-"})");

        string moves = graph.OptimalMoves()!;
        Assert.IsTrue(SolutionValidator.Validate(new Room(micro.Build()), moves).Solved, $"{name}: oracle path does not replay");
    }

    /// <summary>
    /// Each trap is a line of legal moves whose prefix can still be solved and whose last
    /// move is the mistake. The walk follows the oracle's own edges, so "legal" means the
    /// engine accepted the move.
    /// </summary>
    [TestMethod]
    [DynamicData(nameof(AllScenarios))]
    public void Traps_FailTheWayTheySay(string name)
    {
        MicroLevel micro = ScenarioCorpus.Get(name);
        StateGraph graph = ReferenceBfs.For(micro);

        foreach ((string moves, TrapOutcome outcome) in micro.Traps)
        {
            string label = $"{name}: trap '{moves}' -> {outcome}";
            int state = 0;
            for (int i = 0; i < moves.Length - 1; i++)
            {
                state = Follow(graph, state, moves[i]) ?? throw new AssertFailedException(
                    $"{label}: move {i + 1} ('{moves[i]}') is refused by the engine");
            }

            Assert.AreNotEqual(StateGraph.Infinite, graph.DistanceToGoal[state], $"{label}: already lost before its last move");
            Assert.IsFalse(graph.Solved[state], $"{label}: already solved before its last move");

            int? end = Follow(graph, state, moves[^1]);
            switch (outcome)
            {
                case TrapOutcome.Blocked:
                    Assert.IsNull(end, $"{label}: the last move is accepted");
                    break;
                case TrapOutcome.Dead:
                    Assert.IsNotNull(end, $"{label}: the last move is refused");
                    Assert.IsFalse(graph.Solvable[end.Value], $"{label}: no fish dies");
                    break;
                case TrapOutcome.Lost:
                    Assert.IsNotNull(end, $"{label}: the last move is refused");
                    Assert.IsTrue(graph.Solvable[end.Value], $"{label}: a fish dies - that is 'dead', not 'lost'");
                    Assert.AreEqual(StateGraph.Infinite, graph.DistanceToGoal[end.Value], $"{label}: still solvable afterwards");
                    break;
            }
        }
    }

    /// <summary>The production A* (default options) finds a solution of exactly the oracle's length.</summary>
    [TestMethod]
    [DynamicData(nameof(AllScenarios))]
    public void Solver_FindsTheOptimum(string name)
    {
        MicroLevel micro = ScenarioCorpus.Get(name);
        SolveResult result = new Solver(micro.Build()).Solve(new SolveOptions
        {
            MaxNodes = MicroVariants.NodeLimit,
            TimeLimit = TimeSpan.FromSeconds(60),
        });

        Assert.IsTrue(result.Solved, $"{name}: {result.Status}");
        Assert.AreEqual(micro.Expect, result.Moves!.Length, $"{name}: A* found {result.Moves}");
        Assert.IsTrue(SolutionValidator.Validate(new Room(micro.Build()), result.Moves).Solved, $"{name}: A* path does not replay");
    }

    private static int? Follow(StateGraph graph, int state, char symbol)
    {
        foreach ((char s, int target) in graph.Edges[state])
        {
            if (s == symbol)
            {
                return target;
            }
        }

        return null;
    }
}
