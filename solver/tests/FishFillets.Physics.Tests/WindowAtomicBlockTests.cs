using FishFillets.Search;

namespace FishFillets.Physics.Tests;

/// <summary>
/// <see cref="WindowOptions.Block"/>: windoze's bonus part (the extra couple's
/// moves) played as one move, so a window may span the hand-over and move it.
/// The block starts only where the big fish's blocked push touches the bonus
/// window, as code.lua demands (solver/docs/035).
/// </summary>
[TestClass]
public sealed class WindowAtomicBlockTests
{
    private const int Big = 11, Frame = 4, HandOver = 163, BlockLength = 164;

    private static (Level Level, string Moves, AtomicBlock Block) Windoze()
    {
        Level level = TestCorpus.Instance.LoadLevel("windoze");
        Assert.IsTrue(TestCorpus.Instance.TryReadSolution("windoze", out string moves));
        return (level, moves, new AtomicBlock(moves.Substring(HandOver, BlockLength), '#', Big, Frame));
    }

    [TestMethod]
    public void Compress_AndExpand_RoundTrip()
    {
        (_, string moves, AtomicBlock block) = Windoze();
        string compressed = block.Compress(moves);
        Assert.AreEqual(moves.Length - BlockLength + 1, compressed.Length);
        Assert.AreEqual('#', compressed[HandOver]);
        Assert.AreEqual(moves, block.Expand(compressed));
    }

    /// <summary>
    /// A detour wrapped around the hand-over (one normal-fish move before it,
    /// another after it, that the original does without), chosen so that windows
    /// on either side alone (<c>--symbols</c>) cannot take it out: a window that
    /// spans the block must, and the optimiser gets back to the original length.
    /// </summary>
    [TestMethod]
    public void AWindowAcrossTheHandOver_RemovesADetourAroundIt()
    {
        (Level level, string moves, AtomicBlock block) = Windoze();
        var options = new WindowOptions
        {
            Window = 6,
            Stride = 1,
            NodeLimit = 200_000,
            Threads = 2,
            Symbols = "udlrUDLR",
        };

        string? detoured = null;
        foreach (char there in options.Symbols)
        {
            foreach (char back in options.Symbols)
            {
                string candidate = moves[..HandOver] + there + block.Moves + back + moves[(HandOver + BlockLength)..];
                if (detoured is null && SolutionValidator.Validate(new Room(level), candidate).Solved
                    && new WindowOptimizer(level).Optimize(candidate, options).Moves.Length == candidate.Length)
                {
                    detoured = candidate;
                }
            }
        }

        Assert.IsNotNull(detoured, "no detour around the hand-over that only a window across it removes");
        OptimizeResult atomic = new WindowOptimizer(level).Optimize(detoured, options with { Block = block });
        Assert.AreEqual(moves.Length, atomic.Moves.Length); // (when written: the small fish's l before it, r after)
        Assert.Contains(block.Moves, atomic.Moves);
        Assert.IsTrue(SolutionValidator.Validate(new Room(level), atomic.Moves).Solved);
    }

    /// <summary>The block needs the big fish's touch: one step of it off the window and it does not start.</summary>
    [TestMethod]
    public void TheBlock_StartsOnlyAtTheTouch()
    {
        (Level level, string moves, AtomicBlock block) = Windoze();
        var room = new Room(level);
        foreach (char move in moves.AsSpan(0, HandOver))
        {
            Assert.IsTrue(room.ApplyMove(move));
        }

        RoomSnapshot handOver = room.Capture();
        UnitDef big = level.Units.Single(u => u.Model == Big);
        Assert.IsTrue(block.TryPlay(room, big, () => room.RestoreFrom(handOver)));

        // Moved away from the window (the move before the hand-over, undone).
        room.RestoreFrom(handOver);
        char last = moves[HandOver - 1];
        char away = last == big.Up ? big.Down : last == big.Down ? big.Up : last == big.Left ? big.Right : big.Left;
        Assert.IsTrue(room.ApplyMove(away));
        RoomSnapshot off = room.Capture();
        Assert.IsFalse(block.TryPlay(room, big, () => room.RestoreFrom(off)));
    }

    /// <summary>
    /// Admissible across the block: from any room before the hand-over to one after
    /// it, the bound never exceeds the moves the solution takes there, the block
    /// counted as one.
    /// </summary>
    [TestMethod]
    public void TheBound_NeverExceedsTheMovesAcrossTheBlock()
    {
        (Level level, string moves, AtomicBlock block) = Windoze();
        var room = new Room(level);
        var states = new List<RoomSnapshot> { room.Capture() };
        foreach (char move in moves)
        {
            Assert.IsTrue(room.ApplyMove(move));
            states.Add(room.Capture());
        }

        var optimizer = new WindowOptimizer(level, LevelReduction.Verified(level, moves));
        Func<RoomSnapshot, RoomSnapshot, int> estimate = optimizer.Estimator(new WindowOptions { Block = block });
        int after = HandOver + BlockLength;
        for (int k = 0; k <= HandOver; k += 3)
        {
            for (int j = after; j < states.Count; j += 7)
            {
                int taken = (HandOver - k) + 1 + (j - after);
                int h = estimate(states[k], states[j]);
                Assert.IsLessThanOrEqualTo(taken, h, $"from step {k} to {j} the bound says {h}, the solution takes {taken} (block = 1)");
            }
        }
    }
}
