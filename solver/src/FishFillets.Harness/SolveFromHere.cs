using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Harness;

public sealed record SolveFromHereOptions
{
    public long MaxNodes { get; init; } = 5_000_000;

    public TimeSpan TimeLimit { get; init; } = TimeSpan.FromSeconds(30);

    public double Weight { get; init; } = 1.0;

    public int Work { get; init; }

    public int Threads { get; init; } = 1;

    /// <summary>Use only the type-level reduction (always sound, slower) instead of the full analysis.</summary>
    public bool SafeReduction { get; init; }
}

public sealed record SolveFromHereResult(SolveResult Search, string? Moves, bool Verified, string? Refusal);

/// <summary>
/// Runs the solver's A* (solver/docs/011, 013) from the <b>current</b> position rather
/// than the level's start.
///
/// <para>The solver always starts from a level's opening, so this builds a level whose
/// opening <i>is</i> the current position: every model at its current place and facing,
/// models that have already left the room dropped. That is exact because a settled,
/// solvable state is fully described by positions, facing and the alive/out flags
/// (<see cref="Room.RestoreFromKey(ReadOnlySpan{byte})"/>'s argument), and settling an
/// already-settled room is a no-op. The answer is then replayed on the real game and
/// only reported as a solution if it really solves it.</para>
///
/// <para>Not offered on windoze, whose output plug capacity and scripted "busy" fish are
/// state the level file cannot express.</para>
/// </summary>
public static class SolveFromHere
{
    public static SolveFromHereResult Run(Game game, SolveFromHereOptions options)
    {
        if (game.IsLost)
        {
            return Refuse("a fish is dead - undo first");
        }

        if (game.IsSolved)
        {
            return Refuse("the level is already solved");
        }

        LevelJson derived;
        try
        {
            derived = Derive(game);
        }
        catch (HarnessException e)
        {
            return Refuse(e.Message);
        }

        Level level = Level.Build(derived);
        var solver = new Solver(level, options.SafeReduction ? LevelReduction.Safe(level) : LevelReduction.Compute(level));
        SolveResult result = solver.Solve(new SolveOptions
        {
            MaxNodes = options.MaxNodes,
            TimeLimit = options.TimeLimit,
            Weight = options.Weight,
            WorkPenalty = options.Work,
            Threads = Math.Max(1, options.Threads),
        });

        if (result.Moves is null)
        {
            return new SolveFromHereResult(result, null, false, null);
        }

        // Replay on a copy of the real game: the answer counts only if it solves the original.
        var check = new Game(game.Json);
        check.ReplayFromStart(game.Moves);
        foreach (char symbol in result.Moves)
        {
            if (check.Step(symbol) != StepResult.Applied)
            {
                return new SolveFromHereResult(result, result.Moves, false, null);
            }
        }

        return new SolveFromHereResult(result, result.Moves, check.IsSolved, null);
    }

    private static SolveFromHereResult Refuse(string why) =>
        new(new SolveResult(null, false, why, 0, 0, 0, 0, TimeSpan.Zero), null, false, why);

    /// <summary>A level whose opening position is the game's current position.</summary>
    public static LevelJson Derive(Game game)
    {
        var models = new List<ModelJson>();
        for (int i = 0; i < game.Level.ModelCount; i++)
        {
            ModelDef def = game.Level.Models[i];
            ref readonly ModelState s = ref game.Room.State(i);
            if (def.OutDir != Dir.No || s.Busy)
            {
                throw new HarnessException("solving from a mid-game position is not supported on this level (scripted exit plug / busy fish)");
            }

            if (s.IsOut || s.IsLost)
            {
                continue;
            }

            if (def.IsAlive && !s.IsAlive)
            {
                throw new HarnessException("a fish is dead");
            }

            ModelJson source = game.Json.Models[i];
            models.Add(new ModelJson
            {
                Kind = source.Kind,
                X = s.X,
                Y = s.Y,
                Shape = source.Shape,
                Goal = source.Goal,
                IsLeft = s.IsLeft,
            });
        }

        return new LevelJson
        {
            Name = game.Json.Name + "@" + game.MoveCount,
            Width = game.Json.Width,
            Height = game.Json.Height,
            Models = models,
            SourceLevel = game.Json.Name,
        };
    }
}
