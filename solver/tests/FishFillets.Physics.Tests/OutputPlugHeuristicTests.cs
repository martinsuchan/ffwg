using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// windoze's output plug (<c>spuntik</c>): the hole in the bonus window's left
/// wall holds an invisible <c>output_left</c> model, and a fish that pushes left
/// into it leaves the room (Rules::touchSpec); spent after two fish, it becomes a
/// normal item. In <c>windoze-bonus</c> (the bonus window cut out as its own room,
/// the frame a wall) it is the only way out. The search used to freeze it (it
/// never moves while it has capacity), which left its capacity out of the state
/// key and walled the room shut: the start was "unsolvable", and with the bound
/// fixed the search still ran out ("no solution exists") because one branch's
/// exits spent the plug for all the others.
/// </summary>
[TestClass]
public sealed class OutputPlugHeuristicTests
{
    private static string WindozeSolution()
    {
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution("windoze", out string moves));
        return moves;
    }

    private static int PlugModel(Level level) =>
        Enumerable.Range(0, level.ModelCount).Single(i => level.Models[i].OutDir != Dir.No);

    [TestMethod]
    [DataRow("windoze-bonus")]
    [DataRow("windoze")]
    public void Plug_IsNeverFrozen(string levelName)
    {
        Level level = TestCorpus.Instance.LoadLevel(levelName);
        LevelReduction reduction = LevelReduction.Compute(level);
        int plug = PlugModel(level);

        Assert.IsFalse(reduction.IsFrozen(plug), "a plug with capacity left must stay in the state key");
        Assert.Contains(plug, reduction.MobileModels);
        Assert.IsFalse(reduction.Walls.Where((solid, cell) => solid && IsPlugCell(level, plug, cell)).Any(),
            "a plug's cells are not wall");
    }

    [TestMethod]
    public void BonusRoom_ExitBound_IsFiniteAndNeverAboveTheMovesLeft()
    {
        Level level = TestCorpus.Instance.LoadLevel("windoze-bonus");
        var heuristic = new ExitHeuristic(level, LevelReduction.Compute(level));

        // Moves 163-326 of windoze's own solution: the extra couple's part.
        string moves = WindozeSolution().Substring(163, 164);
        AssertAdmissibleAlong(level, heuristic, moves, expectSolved: true);
        Assert.IsGreaterThan(0, heuristic.Estimate(new Room(level)));
    }

    [TestMethod]
    public void FullWindoze_ExitBound_NeverAboveTheMovesLeft()
    {
        Level level = TestCorpus.Instance.LoadLevel("windoze");
        var heuristic = new ExitHeuristic(level, LevelReduction.Compute(level));
        AssertAdmissibleAlong(level, heuristic, WindozeSolution(), expectSolved: true);
    }

    private static void AssertAdmissibleAlong(Level level, ExitHeuristic heuristic, string moves, bool expectSolved)
    {
        var room = new Room(level);
        for (int i = 0; i < moves.Length; i++)
        {
            int h = heuristic.Estimate(room);
            Assert.IsLessThanOrEqualTo(moves.Length - i, h, $"bound {h} at move {i} exceeds the {moves.Length - i} moves left");
            Assert.IsTrue(room.ApplyMove(moves[i]), $"move {i} '{moves[i]}' failed");
        }

        Assert.AreEqual(expectSolved, room.IsSolved());
        Assert.AreEqual(0, heuristic.Estimate(room));
    }

    private static bool IsPlugCell(Level level, int plug, int cell)
    {
        ModelDef def = level.Models[plug];
        for (int m = 0; m < def.Shape.MarkX.Length; m++)
        {
            if ((def.Y + def.Shape.MarkY[m]) * level.Width + def.X + def.Shape.MarkX[m] == cell)
            {
                return true;
            }
        }

        return false;
    }
}
