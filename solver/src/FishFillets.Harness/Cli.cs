using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Harness;

/// <summary>
/// The <c>ffgame</c> command line. Every invocation is stateless: it loads the session,
/// rebuilds the room by replaying the recorded moves, runs one command, saves, and logs.
/// That is what lets any shell-capable agent (Claude Code, Codex, Gemini CLI) play
/// without a server, and makes a session impossible to corrupt by killing a process.
/// </summary>
public sealed class Cli
{
    private readonly TextWriter _out;
    private SessionStore _store = SessionStore.Resolve(null);
    private bool _forceMap;
    private bool _quiet;
    private string? _levelsDir;
    private long _started = Stopwatch.GetTimestamp();

    public Cli(TextWriter output)
    {
        _out = output;
    }

    public int Run(string[] argv)
    {
        _started = Stopwatch.GetTimestamp();
        var args = new List<string>(argv);
        string? sessionOption = TakeOption(args, "--session");
        _levelsDir = TakeOption(args, "--levels");
        _forceMap = TakeFlag(args, "--map");
        _quiet = TakeFlag(args, "--quiet");
        _store = SessionStore.Resolve(sessionOption);

        if (args.Count == 0 || args[0] is "help" or "--help" or "-h" or "/?")
        {
            Track track = _store.Exists ? SafeTrack() : Track.Full;
            _out.Write(RulesText.Commands(track));
            if (track >= Track.Full)
            {
                WriteSolverLimits();
            }

            if (!_store.Exists)
            {
                _out.WriteLine("No session yet in " + _store.Dir + ". Start with: ffgame new <level>   (ffgame levels lists them)");
            }

            return 0;
        }

        string verb = args[0].ToLowerInvariant();
        args.RemoveAt(0);
        string commandText = verb + (args.Count > 0 ? " " + string.Join(' ', args) : "");
        try
        {
            return verb switch
            {
                "new" => New(args),
                "levels" => Levels(),
                "rules" => Print(RulesText.Rules),
                _ => WithSession(verb, args, commandText),
            };
        }
        catch (HarnessException e)
        {
            _out.WriteLine("ERROR: " + e.Message);
            TryLog(commandText, verb, ok: false, added: 0, total: -1, status: "error: " + e.Message);
            return 2;
        }
    }

    private Track SafeTrack()
    {
        try
        {
            return _store.Load().ParsedTrack();
        }
        catch (Exception e) when (e is HarnessException or JsonException or IOException or ArgumentException)
        {
            return Track.Full;
        }
    }

    // ------------------------------------------------------------ session --

    private sealed class Context
    {
        public required SessionData Data { get; init; }

        public required Game Game { get; init; }

        public required Track Track { get; init; }

        public string? Name => Data.Anonymous ? null : Data.Level;
    }

    private Context Load()
    {
        SessionData data = _store.Load();
        if (!File.Exists(data.LevelFile))
        {
            throw new HarnessException($"the session's level file is missing: {data.LevelFile}");
        }

        var game = new Game(LoadLevelFile(data.LevelFile));
        try
        {
            game.ReplayFromStart(data.Moves());
        }
        catch (InvalidDataException e)
        {
            throw new HarnessException($"the session's moves no longer replay on this level ({e.Message}). Start over with: ffgame new {data.Level} --force");
        }

        return new Context { Data = data, Game = game, Track = data.ParsedTrack() };
    }

    private int WithSession(string verb, List<string> args, string commandText)
    {
        Context ctx = Load();
        Require(ctx, verb);
        int before = ctx.Data.Moves().Length;
        int code = verb switch
        {
            "state" => State(ctx, args),
            "move" or "m" => Move(ctx, args, commandText),
            "simulate" or "sim" => Simulate(ctx, args),
            "undo" => Undo(ctx, args),
            "restart" => Restart(ctx),
            "history" => History(ctx),
            "checkpoint" or "cp" => Checkpoint(ctx, args),
            "note" => Note(ctx, args),
            "notes" => Notes(),
            "report" => Report(ctx, args),
            "export" => Export(ctx, args),
            "goto" => Goto(ctx, args, commandText),
            "reach" => Reach(ctx, args),
            "push" => Push(ctx, args, commandText),
            "exit" => Exit(ctx, args, commandText),
            "search" => Search(ctx, args, commandText),
            "solve" => Solve(ctx, args, commandText),
            _ => throw new HarnessException($"unknown command '{verb}'. Run: ffgame help"),
        };

        // Count committed moves, not the room: a simulation leaves the room in its imagined
        // end position, and must not show up as played moves or as a real death.
        int after = ctx.Data.Moves().Length;
        string status = Renderer.Status(ctx.Game);
        Log(commandText, verb, true, after - before, after, verb is "simulate" or "sim" ? "simulated: " + status : status);
        return code;
    }

    private static readonly Dictionary<string, Track> MinimumTrack = new()
    {
        ["goto"] = Track.Macro,
        ["reach"] = Track.Macro,
        ["push"] = Track.Macro,
        ["exit"] = Track.Macro,
        ["search"] = Track.Full,
        ["solve"] = Track.Full,
    };

    private static void Require(Context ctx, string verb)
    {
        if (MinimumTrack.TryGetValue(verb, out Track needed) && ctx.Track < needed)
        {
            throw new HarnessException(
                $"'{verb}' is not available in this session (track: {ctx.Track.ToString().ToLowerInvariant()}). Run: ffgame help");
        }
    }

    private void Commit(Context ctx, string commandText, string moves)
    {
        if (moves.Length == 0)
        {
            return;
        }

        ctx.Data.Steps.Add(new StepRecord { Command = commandText, Moves = moves });
        if (ctx.Game.IsSolved)
        {
            string all = ctx.Data.Moves();
            if (ctx.Data.Solution is null || all.Length < ctx.Data.Solution.Length)
            {
                ctx.Data.Solution = all;
            }

            SessionStore.WriteSolutionLua(_store.SolutionFile, all);
        }

        _store.Save(ctx.Data);
    }

    // ---------------------------------------------------------------- new --

    private int New(List<string> args)
    {
        string trackText = TakeOption(args, "--track") ?? "full";
        bool anonymous = TakeFlag(args, "--anonymous");
        bool force = TakeFlag(args, "--force");
        bool noMap = TakeFlag(args, "--no-auto-map");
        double? solverMax = ParseLimit(TakeOption(args, "--solver-max"), "--solver-max");
        double? solverBudget = ParseLimit(TakeOption(args, "--solver-budget"), "--solver-budget");
        if (args.Count != 1)
        {
            throw new HarnessException("usage: ffgame new <level|scenario|file.json|file.lvl> [--track raw|macro|full] [--anonymous] [--force] [--no-auto-map] [--solver-max S] [--solver-budget S]");
        }

        if (!Enum.TryParse(trackText, ignoreCase: true, out Track track) || !Enum.IsDefined(track))
        {
            throw new HarnessException($"unknown track '{trackText}' (raw, macro or full)");
        }

        (string name, string file) = ResolveLevel(args[0]);
        if (_store.Exists && !force)
        {
            throw new HarnessException($"a session already exists in {_store.Dir}. Add --force to replace it, or use --session <dir>.");
        }

        foreach (string stale in new[] { _store.LogFile, _store.NotesFile, _store.SolutionFile })
        {
            if (File.Exists(stale))
            {
                File.Delete(stale);
            }
        }

        var data = new SessionData
        {
            Level = name,
            LevelFile = Path.GetFullPath(file),
            Track = track.ToString().ToLowerInvariant(),
            Anonymous = anonymous,
            AutoMap = !noMap,
            Created = DateTime.UtcNow,
            SolverMaxSeconds = solverMax,
            SolverBudgetSeconds = solverBudget,
        };
        var game = new Game(LoadLevelFile(data.LevelFile));
        _store.Save(data);
        Log("new " + string.Join(' ', args), "new", true, 0, 0, Renderer.Status(game));

        _out.WriteLine($"New game{(anonymous ? "" : " on level " + name)} (track: {data.Track}). Session: {_store.Dir}");
        _out.WriteLine("Read the rules once with `ffgame rules`; list the commands with `ffgame help`.");
        if (!_quiet)
        {
            _out.WriteLine();
            _out.Write(Renderer.FullState(game, anonymous ? null : name));
        }

        PrintWarnings(game);
        return 0;
    }

    /// <summary>A level name from the corpus, a scenario name, or a .json / .lvl file.</summary>
    private (string Name, string File) ResolveLevel(string level)
    {
        if ((level.EndsWith(".json", StringComparison.OrdinalIgnoreCase) || IsLvl(level)) && File.Exists(level))
        {
            return (Path.GetFileNameWithoutExtension(level), level);
        }

        Corpus corpus = Corpus.Resolve(_levelsDir);
        if (corpus.HasLevel(level))
        {
            return (level, corpus.LevelPath(level));
        }

        if (corpus.HasScenario(level))
        {
            return (level, corpus.ScenarioPath(level));
        }

        throw new HarnessException($"unknown level '{level}'. Run: ffgame levels");
    }

    private static bool IsLvl(string path) => path.EndsWith(".lvl", StringComparison.OrdinalIgnoreCase);

    /// <summary>A level file of either kind: exported JSON, or a hand-drawn .lvl (scenarios).</summary>
    private static LevelJson LoadLevelFile(string path)
    {
        try
        {
            return IsLvl(path) ? LvlFormat.LoadFile(path).Json : LevelLoader.LoadFile(path);
        }
        catch (Exception e) when (e is InvalidDataException or JsonException)
        {
            throw new HarnessException($"cannot read the level file: {e.Message}");
        }
    }

    private int Levels()
    {
        Corpus corpus = Corpus.Resolve(_levelsDir);
        _out.WriteLine("level            size    fish  items  heavy  best known");
        foreach (string name in corpus.LevelNames)
        {
            if (!corpus.HasLevel(name))
            {
                continue;
            }

            LevelJson json = LevelLoader.LoadFile(corpus.LevelPath(name));
            int fish = json.Models.Count(m => m.Kind.StartsWith("fish", StringComparison.Ordinal));
            int light = json.Models.Count(m => m.Kind == "item_light");
            int heavy = json.Models.Count(m => m.Kind == "item_heavy");
            int? best = BestKnown(corpus, name);
            _out.WriteLine($"{name,-16} {json.Width,2}x{json.Height,-4} {fish,4}  {light + heavy,5}  {heavy,5}  {(best is int b ? b.ToString(CultureInfo.InvariantCulture) : "-"),10}");
        }

        IReadOnlyList<string> scenarios = corpus.ScenarioNames;
        if (scenarios.Count > 0)
        {
            _out.WriteLine();
            _out.WriteLine("SCENARIOS - small rooms, one item situation each (solver/scenarios; the lesson is shown once solved)");
            _out.WriteLine("scenario               size    fish  items  heavy  optimum  tags");
            foreach (string name in scenarios)
            {
                LvlFile file = LvlFormat.LoadFile(corpus.ScenarioPath(name));
                LevelJson json = file.Json;
                int fish = json.Models.Count(m => m.Kind.StartsWith("fish", StringComparison.Ordinal));
                int light = json.Models.Count(m => m.Kind == "item_light");
                int heavy = json.Models.Count(m => m.Kind == "item_heavy");
                string optimum = file.Expect is int o ? o.ToString(CultureInfo.InvariantCulture) : "-";
                _out.WriteLine($"{name,-22} {json.Width,2}x{json.Height,-4} {fish,4}  {light + heavy,5}  {heavy,5}  {optimum,7}  {file.Header("tags")}");
            }
        }

        return 0;
    }

    private static int? BestKnown(Corpus corpus, string name)
    {
        int? best = null;
        if (corpus.TryReadSolution(name, out string moves) && moves.Length > 0)
        {
            best = moves.Length;
        }

        if (corpus.HallOfFame.TryGetValue(name, out (int Steps, string Author) fame) && fame.Steps > 0)
        {
            best = best is int b ? Math.Min(b, fame.Steps) : fame.Steps;
        }

        return best;
    }

    // -------------------------------------------------------------- views --

    private int State(Context ctx, List<string> args)
    {
        bool brief = TakeFlag(args, "--brief");
        _out.Write(Renderer.FullState(ctx.Game, ctx.Name, map: true, objects: !brief));
        PrintWarnings(ctx.Game);
        return 0;
    }

    private int History(Context ctx)
    {
        if (ctx.Data.Steps.Count == 0)
        {
            _out.WriteLine("No moves yet.");
            return 0;
        }

        int total = 0;
        for (int i = 0; i < ctx.Data.Steps.Count; i++)
        {
            StepRecord step = ctx.Data.Steps[i];
            total += step.Moves.Length;
            _out.WriteLine($"{i + 1,3}. {step.Command,-40} +{step.Moves.Length,-4} (total {total})  {Abbreviate(step.Moves)}");
        }

        _out.WriteLine($"All moves ({total}): {ctx.Data.Moves()}");
        return 0;
    }

    private static string Abbreviate(string moves) => moves.Length <= 40 ? moves : moves[..37] + "...";

    // -------------------------------------------------------------- moves --

    private sealed class ExecResult
    {
        public int Requested;
        public int Played;
        public string? Stop;
        public readonly List<string> Events = [];
    }

    /// <summary>
    /// Plays symbols one at a time: stops at the first one that cannot be played (and
    /// says why), at a death, or once the level is solved.
    /// </summary>
    private static ExecResult Execute(Game game, string symbols)
    {
        var result = new ExecResult { Requested = symbols.Length };
        ModelSnap[] prev = game.Snapshot();
        for (int i = 0; i < symbols.Length; i++)
        {
            char symbol = symbols[i];
            GameObject? fish = game.FishForSymbol(symbol);
            StepResult step = game.Step(symbol);
            if (step != StepResult.Applied)
            {
                result.Stop = step switch
                {
                    StepResult.Blocked => $"move {i + 1} '{symbol}' is blocked: {WhyBlocked(game, fish!, Game.DirOf(fish!, symbol))}. Nothing after it was played.",
                    StepResult.FishGone => $"move {i + 1} '{symbol}': the {fish!.Id} fish has left the room or is dead. Nothing after it was played.",
                    _ => $"move {i + 1} '{symbol}' is not a move letter of this level.",
                };
                break;
            }

            result.Played++;
            ModelSnap[] now = game.Snapshot();
            foreach (GameObject obj in game.Objects)
            {
                ModelSnap a = prev[obj.Model], b = now[obj.Model];
                if (a.IsAlive && !b.IsAlive && obj.IsFish)
                {
                    result.Events.Add($"move {i + 1} '{symbol}': the {obj.Id} fish DIED");
                }

                if (!a.IsOut && b.IsOut)
                {
                    result.Events.Add($"move {i + 1} '{symbol}': {obj.Id} left the room");
                }
            }

            prev = now;
            if (game.IsLost)
            {
                if (i + 1 < symbols.Length)
                {
                    result.Stop = $"stopped after move {i + 1}: a fish died.";
                }

                break;
            }

            if (game.IsSolved)
            {
                if (i + 1 < symbols.Length)
                {
                    result.Stop = $"the level was solved by move {i + 1}; the remaining {symbols.Length - i - 1} moves were not needed.";
                }

                break;
            }
        }

        return result;
    }

    /// <summary>A plain-English reason a move did nothing - what is in front of the fish.</summary>
    private static string WhyBlocked(Game game, GameObject fish, Dir dir)
    {
        ref readonly ModelState s = ref game.State(fish);
        Shape shape = fish.Def.Shape;
        int dx = dir == Dir.Left ? -1 : dir == Dir.Right ? 1 : 0;
        int dy = dir == Dir.Up ? -1 : dir == Dir.Down ? 1 : 0;
        var walls = new List<(int, int)>();
        var objects = new List<GameObject>();
        bool edge = false;
        for (int m = 0; m < shape.MarkCount; m++)
        {
            int x = s.X + shape.MarkX[m] + dx, y = s.Y + shape.MarkY[m] + dy;
            int model = game.Room.GetModel(x, y);
            if (model == Room.Empty || model == fish.Model)
            {
                continue;
            }

            if (model == game.Level.BorderIndex)
            {
                edge = true;
                continue;
            }

            GameObject? obj = game.ObjectAt(model);
            if (obj is null)
            {
                walls.Add((x, y));
            }
            else if (!objects.Contains(obj))
            {
                objects.Add(obj);
            }
        }

        if (walls.Count > 0)
        {
            return $"wall at ({walls[0].Item1},{walls[0].Item2})";
        }

        GameObject? otherFish = objects.FirstOrDefault(o => o.IsFish);
        if (otherFish is not null)
        {
            return $"the {otherFish.Id} fish is in the way (fish cannot be pushed)";
        }

        GameObject? tooHeavy = objects.FirstOrDefault(o => o.Def.Weight > fish.Def.Power);
        if (tooHeavy is not null)
        {
            return $"{tooHeavy.Id} is HEAVY - only the big fish can push it";
        }

        if (objects.Count > 0)
        {
            return $"{string.Join(", ", objects.Select(o => o.Id))} cannot move {dir.ToString().ToLowerInvariant()} (something behind it is in the way or too heavy)";
        }

        return edge ? "the edge of the map" : "something is in the way";
    }

    /// <summary>Move letters with optional repeat counts ("R3u2" = "RRRuu"); spaces and commas ignored.</summary>
    private static string ParseMoves(Game game, IEnumerable<string> args)
    {
        string text = string.Concat(args).Replace(",", "", StringComparison.Ordinal);
        var sb = new StringBuilder();
        int i = 0;
        while (i < text.Length)
        {
            char c = text[i];
            if (char.IsWhiteSpace(c))
            {
                i++;
                continue;
            }

            if (char.IsDigit(c))
            {
                throw new HarnessException($"a number must follow a move letter (at '{text[i..]}')");
            }

            if (game.FishForSymbol(c) is null)
            {
                string letters = string.Join(" ", game.Fish.Select(f => $"{f.Unit!.Value.Up}{f.Unit.Value.Down}{f.Unit.Value.Left}{f.Unit.Value.Right}"));
                throw new HarnessException($"'{c}' is not a move letter of this level (letters: {letters}; e.g. move R3u)");
            }

            i++;
            int start = i;
            while (i < text.Length && char.IsDigit(text[i]))
            {
                i++;
            }

            int count = start == i ? 1 : int.Parse(text[start..i], CultureInfo.InvariantCulture);
            if (count is < 1 or > 500)
            {
                throw new HarnessException($"repeat count {count} out of range (1-500)");
            }

            sb.Append(c, count);
        }

        if (sb.Length == 0)
        {
            throw new HarnessException("no moves given. Example: ffgame move RRRu   (or R3u)");
        }

        return sb.ToString();
    }

    private int Move(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        string symbols = ParseMoves(ctx.Game, args);
        ModelSnap[] before = ctx.Game.Snapshot();
        ExecResult result = Execute(ctx.Game, symbols);
        Commit(ctx, commandText, ctx.Game.Moves[(ctx.Game.MoveCount - result.Played)..]);
        Answer(ctx, $"played {result.Played} of {result.Requested} moves", before, result, mutated: result.Played > 0);
        return 0;
    }

    private int Simulate(Context ctx, List<string> args)
    {
        RefuseIfOver(ctx.Game);
        string symbols = ParseMoves(ctx.Game, args);
        ModelSnap[] before = ctx.Game.Snapshot();
        ExecResult result = Execute(ctx.Game, symbols);
        _out.WriteLine($"SIMULATION ONLY - nothing was played. {result.Played} of {result.Requested} moves would be played.");
        Answer(ctx, null, before, result, mutated: true, simulated: true);
        return 0;
    }

    private static void RefuseIfOver(Game game)
    {
        if (game.IsLost)
        {
            throw new HarnessException("a fish is dead - this attempt is lost. Use `undo` or `restart`.");
        }

        if (game.IsSolved)
        {
            throw new HarnessException("the level is already solved. `report` shows the result; `undo` to keep improving.");
        }
    }

    /// <summary>The common answer to anything that played moves: what changed, what happened, where things stand.</summary>
    private void Answer(Context ctx, string? headline, ModelSnap[] before, ExecResult? result, bool mutated, bool simulated = false)
    {
        Game game = ctx.Game;
        if (headline is not null)
        {
            _out.WriteLine($"OK: {headline} (total moves: {game.MoveCount}).");
        }

        List<string> diff = Renderer.Diff(game, before, game.Snapshot());
        if (diff.Count > 0)
        {
            _out.WriteLine("Changed:");
            foreach (string line in diff)
            {
                _out.WriteLine("  " + line);
            }
        }
        else if (mutated)
        {
            _out.WriteLine("Nothing moved.");
        }

        if (result is not null)
        {
            foreach (string e in result.Events)
            {
                _out.WriteLine("Event: " + e);
            }

            if (result.Stop is not null)
            {
                _out.WriteLine("Stopped: " + result.Stop);
            }
        }

        bool showMap = _forceMap || (!_quiet && ctx.Data.AutoMap && mutated);
        if (showMap)
        {
            _out.Write(Renderer.Map(game));
        }

        _out.WriteLine($"Status: {Renderer.Status(game)}   Goals: {Renderer.GoalSummary(game)}");
        if (game.IsSolved && !simulated)
        {
            AnnounceSolved(ctx);
        }

        PrintWarnings(game);
    }

    private void AnnounceSolved(Context ctx)
    {
        string moves = ctx.Game.Moves;
        var room = new Room(ctx.Game.Level);
        SolutionResult check = SolutionValidator.Validate(room, moves);
        _out.WriteLine($"*** SOLVED in {moves.Length} moves{(check.Solved ? " (confirmed by an independent replay)" : " - WARNING: independent replay disagrees!")}. ***");
        _out.WriteLine($"Solution saved to {_store.SolutionFile}");
        if (!ctx.Data.Anonymous)
        {
            int? best = TryBestKnown(ctx.Data);
            if (best is int b)
            {
                _out.WriteLine(IsLvl(ctx.Data.LevelFile) ? $"Shortest possible: {b} moves." : $"Best known solution: {b} moves.");
            }
        }

        if (IsLvl(ctx.Data.LevelFile) && TryReadLvl(ctx.Data.LevelFile)?.Header("lesson") is { Length: > 0 } lesson)
        {
            _out.WriteLine("Lesson: " + lesson);
        }
    }

    /// <summary>
    /// The length to compare against: for a .lvl its proven optimum (<c># expect</c>), for a
    /// corpus level the best recorded solution; null when unknown.
    /// </summary>
    private int? TryBestKnown(SessionData data)
    {
        if (IsLvl(data.LevelFile))
        {
            return TryReadLvl(data.LevelFile)?.Expect;
        }

        try
        {
            Corpus corpus = Corpus.Resolve(_levelsDir);
            return corpus.HasLevel(data.Level) ? BestKnown(corpus, data.Level) : null;
        }
        catch (Exception e) when (e is DirectoryNotFoundException or IOException or JsonException)
        {
            return null;
        }
    }

    private static LvlFile? TryReadLvl(string path)
    {
        try
        {
            return LvlFormat.LoadFile(path);
        }
        catch (Exception e) when (e is IOException or InvalidDataException)
        {
            return null;
        }
    }

    private void PrintWarnings(Game game)
    {
        foreach (string w in Analysis.Warnings(game))
        {
            _out.WriteLine("WARNING: " + w);
        }
    }

    // ------------------------------------------------------ undo & co. --

    private int Undo(Context ctx, List<string> args)
    {
        int n = args.Count == 0 ? 1 : ParseInt(args[0], "undo count");
        if (ctx.Data.Steps.Count == 0)
        {
            throw new HarnessException("nothing to undo.");
        }

        n = Math.Clamp(n, 1, ctx.Data.Steps.Count);
        ModelSnap[] before = ctx.Game.Snapshot();
        var undone = ctx.Data.Steps.GetRange(ctx.Data.Steps.Count - n, n);
        ctx.Data.Steps.RemoveRange(ctx.Data.Steps.Count - n, n);
        ctx.Game.ReplayFromStart(ctx.Data.Moves());
        _store.Save(ctx.Data);
        foreach (StepRecord step in undone.AsEnumerable().Reverse())
        {
            _out.WriteLine($"Undid: {step.Command}  (-{step.Moves.Length} moves)");
        }

        Answer(ctx, $"undid {n} command(s)", before, null, mutated: true);
        return 0;
    }

    private int Restart(Context ctx)
    {
        ModelSnap[] before = ctx.Game.Snapshot();
        ctx.Data.Steps.Clear();
        ctx.Game.Reset();
        _store.Save(ctx.Data);
        Answer(ctx, "back to the start", before, null, mutated: true);
        return 0;
    }

    private int Checkpoint(Context ctx, List<string> args)
    {
        string sub = args.Count > 0 ? args[0].ToLowerInvariant() : "list";
        string? name = args.Count > 1 ? args[1] : null;
        switch (sub)
        {
            case "list":
                if (ctx.Data.Checkpoints.Count == 0)
                {
                    _out.WriteLine("No checkpoints. Save one with: ffgame checkpoint save <name>");
                }

                foreach ((string key, List<StepRecord> steps) in ctx.Data.Checkpoints.OrderBy(k => k.Key, StringComparer.Ordinal))
                {
                    _out.WriteLine($"  {key,-20} {steps.Sum(s => s.Moves.Length)} moves");
                }

                return 0;
            case "save":
                if (name is null)
                {
                    throw new HarnessException("usage: ffgame checkpoint save <name>");
                }

                ctx.Data.Checkpoints[name] = ctx.Data.Steps.Select(s => new StepRecord { Command = s.Command, Moves = s.Moves }).ToList();
                _store.Save(ctx.Data);
                _out.WriteLine($"Checkpoint '{name}' saved at {ctx.Game.MoveCount} moves.");
                return 0;
            case "load":
                if (name is null)
                {
                    throw new HarnessException("usage: ffgame checkpoint load <name>");
                }

                if (!ctx.Data.Checkpoints.TryGetValue(name, out List<StepRecord>? saved))
                {
                    throw new HarnessException($"no checkpoint '{name}'. ffgame checkpoint list");
                }

                ModelSnap[] before = ctx.Game.Snapshot();
                ctx.Data.Steps = saved.Select(s => new StepRecord { Command = s.Command, Moves = s.Moves }).ToList();
                ctx.Game.ReplayFromStart(ctx.Data.Moves());
                _store.Save(ctx.Data);
                Answer(ctx, $"loaded checkpoint '{name}'", before, null, mutated: true);
                return 0;
            case "delete":
                if (name is null)
                {
                    throw new HarnessException("usage: ffgame checkpoint delete <name>");
                }

                if (!ctx.Data.Checkpoints.Remove(name))
                {
                    throw new HarnessException($"no checkpoint '{name}'.");
                }

                _store.Save(ctx.Data);
                _out.WriteLine($"Checkpoint '{name}' deleted.");
                return 0;
            default:
                throw new HarnessException("usage: ffgame checkpoint save|load|delete <name>   |   ffgame checkpoint list");
        }
    }

    private int Note(Context ctx, List<string> args)
    {
        if (args.Count == 0)
        {
            throw new HarnessException("usage: ffgame note <text>");
        }

        Directory.CreateDirectory(_store.Dir);
        File.AppendAllText(_store.NotesFile, $"- [at move {ctx.Game.MoveCount}] {string.Join(' ', args)}\n", Encoding.UTF8);
        _out.WriteLine("Noted.");
        return 0;
    }

    private int Notes()
    {
        _out.Write(File.Exists(_store.NotesFile) ? File.ReadAllText(_store.NotesFile) : "No notes yet. Add one with: ffgame note <text>\n");
        return 0;
    }

    private int Export(Context ctx, List<string> args)
    {
        string path = args.Count > 0 ? args[0] : Path.Combine(_store.Dir, "export.lua");
        SessionStore.WriteSolutionLua(path, ctx.Game.Moves);
        _out.WriteLine($"Wrote {ctx.Game.MoveCount} moves to {Path.GetFullPath(path)}{(ctx.Game.IsSolved ? " (solves the level)" : " (does NOT solve the level yet)")}.");
        return 0;
    }

    // ------------------------------------------------------------- macros --

    private GameObject FishArg(Game game, string id)
    {
        GameObject obj = game.Find(id) ?? throw new HarnessException($"unknown fish '{id}' (small or big)");
        if (!obj.IsFish)
        {
            throw new HarnessException($"'{id}' is an item, not a fish");
        }

        if (!game.IsInRoom(obj) || !game.State(obj).IsAlive)
        {
            throw new HarnessException($"the {obj.Id} fish is no longer in play");
        }

        return obj;
    }

    private int Goto(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        if (args.Count is < 3 or > 4)
        {
            throw new HarnessException("usage: ffgame goto <fish> <x> <y> [left|right]");
        }

        Game game = ctx.Game;
        GameObject fish = FishArg(game, args[0]);
        int x = ParseInt(args[1], "x"), y = ParseInt(args[2], "y");
        bool? left = args.Count == 4 ? ParseFacing(args[3]) : null;

        var router = new Router(game, fish);
        router.Run();
        int target = -1;
        foreach (bool facing in left is bool l ? [l] : new[] { true, false })
        {
            if (x < 0 || y < 0 || x >= game.Level.Width || y >= game.Level.Height)
            {
                break;
            }

            int p = router.Placement(x, y, facing);
            if (router.Distance(p) != Router.Unreached && (target < 0 || router.Distance(p) < router.Distance(target)))
            {
                target = p;
            }
        }

        if (target < 0)
        {
            (int bx, int by, int d) = Nearest(router, x, y);
            throw new HarnessException(
                $"the {fish.Id} fish cannot get to ({x},{y}){(left is null ? "" : " facing " + (left.Value ? "left" : "right"))} without disturbing something. " +
                $"Nearest reachable position: ({bx},{by}), {d} cells from it. (`reach {fish.Id}` shows them all.)");
        }

        string path = router.PathTo(target);
        if (path.Length == 0)
        {
            _out.WriteLine($"The {fish.Id} fish is already there.");
            return 0;
        }

        return PlayMacro(ctx, commandText, path, $"{fish.Id} fish swam to ({x},{y}) in {path.Length} moves");
    }

    private static (int X, int Y, int Distance) Nearest(Router router, int x, int y)
    {
        (int, int, int) best = (-1, -1, int.MaxValue);
        foreach (int p in router.Order)
        {
            (int px, int py, _) = router.Decode(p);
            int d = Math.Abs(px - x) + Math.Abs(py - y);
            if (d < best.Item3)
            {
                best = (px, py, d);
            }
        }

        return best;
    }

    private int Reach(Context ctx, List<string> args)
    {
        if (args.Count != 1)
        {
            throw new HarnessException("usage: ffgame reach <fish>");
        }

        Game game = ctx.Game;
        GameObject fish = FishArg(game, args[0]);
        var router = new Router(game, fish);
        router.Run();
        HashSet<int> anchors = router.ReachedAnchors();
        _out.WriteLine($"+ = top-left positions the {fish.Id} fish can reach without disturbing anything ({anchors.Count} positions; its own cells are drawn as usual).");
        _out.Write(Renderer.Map(game, anchors));
        _out.WriteLine(router.Exits.Count > 0
            ? $"It can swim out of the room from here without disturbing anything (`exit {fish.Id}`)."
            : "It cannot leave the room from here without disturbing something.");
        return 0;
    }

    private int Exit(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        if (args.Count != 1)
        {
            throw new HarnessException("usage: ffgame exit <fish>");
        }

        GameObject fish = FishArg(ctx.Game, args[0]);
        if (!fish.MustLeave)
        {
            throw new HarnessException($"the {fish.Id} fish does not need to leave (goal: {Renderer.GoalText(fish)}).");
        }

        var router = new Router(ctx.Game, fish);
        router.Run();
        if (router.Exits.Count == 0)
        {
            throw new HarnessException($"the {fish.Id} fish cannot reach the edge without disturbing something. (`reach {fish.Id}` shows where it can go.)");
        }

        (int placement, char symbol) = router.Exits.MinBy(e => router.Distance(e.Placement));
        string path = router.PathTo(placement) + symbol;
        return PlayMacro(ctx, commandText, path, $"{fish.Id} fish swam out in {path.Length} moves");
    }

    private int Push(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        string? fishOption = TakeOption(args, "--fish");
        if (args.Count is < 2 or > 3)
        {
            throw new HarnessException("usage: ffgame push <item> <up|down|left|right> [n] [--fish small|big]");
        }

        Game game = ctx.Game;
        GameObject item = game.Find(args[0]) ?? throw new HarnessException($"unknown item '{args[0]}'");
        if (item.IsFish)
        {
            throw new HarnessException("fish cannot be pushed");
        }

        Dir dir = ParseDir(args[1]);
        int n = args.Count == 3 ? ParseInt(args[2], "push count") : 1;
        if (n is < 1 or > 100)
        {
            throw new HarnessException("push count must be 1-100");
        }

        var candidates = fishOption is null
            ? game.Fish.Where(f => game.IsInRoom(f) && game.State(f).IsAlive && f.Def.Power >= game.State(item).Weight).ToList()
            : [FishArg(game, fishOption)];
        if (candidates.Count == 0)
        {
            throw new HarnessException($"{item.Id} is HEAVY - only the big fish can push it, and it is not in play.");
        }

        if (candidates.All(f => f.Def.Power < game.State(item).Weight))
        {
            throw new HarnessException($"{item.Id} is HEAVY - the {candidates[0].Id} fish cannot push it.");
        }

        string startMoves = game.Moves;
        ModelSnap[] before = game.Snapshot();
        var played = new StringBuilder();
        for (int k = 1; k <= n; k++)
        {
            string? plan = PlanPush(game, item, dir, candidates, out string why);
            if (plan is null)
            {
                game.ReplayFromStart(startMoves);
                throw new HarnessException($"push {k} of {n} is not possible: {why} Nothing was played.");
            }

            ExecResult step = Execute(game, plan);
            played.Append(plan[..step.Played]);
            if (step.Played != plan.Length || game.IsLost)
            {
                game.ReplayFromStart(startMoves);
                throw new HarnessException($"push {k} of {n} went wrong while playing it ({step.Stop ?? "a fish died"}). Nothing was played.");
            }

            if (game.IsSolved || !game.IsInRoom(item))
            {
                break;
            }
        }

        Commit(ctx, commandText, played.ToString());
        var result = new ExecResult { Requested = played.Length, Played = played.Length };
        Answer(ctx, $"pushed {item.Id} {dir.ToString().ToLowerInvariant()} ({played.Length} moves: {Abbreviate(played.ToString())})", before, result, mutated: true);
        return 0;
    }

    /// <summary>
    /// The shortest "swim undisturbed into position, then push once" for any candidate
    /// fish, checked by actually playing the push: the item must move one cell the right
    /// way (a fall afterwards is fine) and no fish may die or leave.
    /// </summary>
    private static string? PlanPush(Game game, GameObject item, Dir dir, List<GameObject> candidates, out string why)
    {
        why = "no fish can get into a pushing position without disturbing something, or the push is blocked " +
              "(something behind the item, too heavy, or a fish would die). Try `reach <fish>`, or push manually with `move`.";
        Room room = game.Room;
        RoomSnapshot saved = room.Capture();
        ref readonly ModelState start = ref room.State(item.Model);
        short x0 = start.X, y0 = start.Y;
        string? best = null;
        try
        {
            foreach (GameObject fish in candidates)
            {
                var router = new Router(game, fish);
                router.Run();
                char symbol = Game.Symbol(fish, dir);
                foreach (int p in router.Order)
                {
                    if (best is not null && router.Distance(p) + 1 >= best.Length)
                    {
                        break;
                    }

                    router.LoadPlacement(p);
                    if (!room.ApplyMove(symbol) || !room.IsSolvable())
                    {
                        continue;
                    }

                    ref readonly ModelState f = ref room.State(fish.Model);
                    if (f.IsOut || f.IsLost)
                    {
                        continue;
                    }

                    ref readonly ModelState it = ref room.State(item.Model);
                    bool pushed = it.IsOut
                        ? item.MustLeave
                        : dir switch
                        {
                            Dir.Left => it.X == x0 - 1,
                            Dir.Right => it.X == x0 + 1,
                            Dir.Up => it.Y == y0 - 1 && it.X == x0,
                            _ => it.Y >= y0 + 1 && it.X == x0,
                        };
                    if (pushed)
                    {
                        best = router.PathTo(p) + symbol;
                        break;
                    }
                }
            }
        }
        finally
        {
            room.RestoreFrom(saved);
        }

        return best;
    }

    private int PlayMacro(Context ctx, string commandText, string path, string headline)
    {
        Game game = ctx.Game;
        string startMoves = game.Moves;
        ModelSnap[] before = game.Snapshot();
        ExecResult result = Execute(game, path);
        if (result.Played != path.Length && !game.IsSolved)
        {
            game.ReplayFromStart(startMoves);
            throw new HarnessException($"internal: the planned route did not replay ({result.Stop}). Nothing was played.");
        }

        Commit(ctx, commandText, game.Moves[startMoves.Length..]);
        Answer(ctx, $"{headline}: {Abbreviate(path)}", before, result, mutated: true);
        return 0;
    }

    // ------------------------------------------------------ solver tools --

    private int Search(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        Game game = ctx.Game;
        long nodes = ParseLong(TakeOption(args, "--nodes") ?? "300000", "--nodes");
        double requested = ParseDouble(TakeOption(args, "--seconds") ?? "60", "--seconds");
        string? freeze = TakeOption(args, "--freeze");
        string? only = TakeOption(args, "--only");
        bool apply = TakeFlag(args, "--apply");
        if (args.Count == 0)
        {
            throw new HarnessException("usage: ffgame search <condition>... [--nodes N] [--freeze a,b] [--only small|big] [--apply]\n  conditions: " + Condition.Syntax);
        }

        if (nodes is < 1 or > 20_000_000)
        {
            throw new HarnessException("--nodes must be 1-20000000");
        }

        var goal = args.Select(a => Condition.Parse(game, a)).ToList();
        var frozen = freeze is null
            ? new List<GameObject>()
            : freeze.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                .Select(id => game.Find(id) ?? throw new HarnessException($"unknown item '{id}' in --freeze")).ToList();
        var movers = only is null ? new List<GameObject>() : [FishArg(game, only)];
        double seconds = SolverSeconds(ctx, requested);

        SearchResult result = SubgoalSearch.Run(game, goal, new SearchOptions
        {
            MaxNodes = nodes,
            TimeLimit = TimeSpan.FromSeconds(seconds),
            Frozen = frozen,
            Movers = movers,
        });

        string restrictions = (frozen.Count > 0 ? $" with {string.Join(",", frozen.Select(f => f.Id))} frozen" : "") +
                              (movers.Count > 0 ? $" moving only the {movers[0].Id} fish" : "");
        string stats = $"{result.Stored:N0} states, {result.Elapsed.TotalSeconds:0.0} s";
        WriteBudgetLeft(ctx, result.Elapsed);
        switch (result.Status)
        {
            case SearchStatus.AlreadyTrue:
                _out.WriteLine("The goal already holds - nothing to do.");
                return 0;
            case SearchStatus.Impossible:
                _out.WriteLine($"IMPOSSIBLE: no position reachable from here{restrictions} satisfies {string.Join(" and ", goal.Select(g => g.Text))} (searched all {stats}).");
                return 0;
            case SearchStatus.BudgetExhausted:
                _out.WriteLine($"NOT FOUND within the budget ({stats}). Every solution needs more than {result.DepthReached} moves{restrictions}. " +
                               "Try a nearer sub-goal, --freeze items that should stay, or a larger --nodes.");
                return 0;
        }

        _out.WriteLine($"FOUND: {result.Moves.Length} moves (shortest possible{restrictions}; {stats}): {result.Moves}");
        if (!apply)
        {
            _out.WriteLine("Not played. Play it with `ffgame move <moves>`, or repeat the search with --apply.");
            return 0;
        }

        return PlayMacro(ctx, commandText, result.Moves, $"played the {result.Moves.Length}-move search result");
    }

    private int Solve(Context ctx, List<string> args, string commandText)
    {
        RefuseIfOver(ctx.Game);
        double requested = ParseDouble(TakeOption(args, "--seconds") ?? "30", "--seconds");
        long maxNodes = ParseLong(TakeOption(args, "--nodes") ?? "5000000", "--nodes");
        double weight = ParseDouble(TakeOption(args, "--weight") ?? "1", "--weight");
        int work = (int)ParseLong(TakeOption(args, "--work") ?? "0", "--work");
        int threads = (int)ParseLong(TakeOption(args, "--threads") ?? "1", "--threads");
        bool safe = TakeFlag(args, "--safe");
        bool apply = TakeFlag(args, "--apply");
        if (args.Count > 0)
        {
            throw new HarnessException("usage: ffgame solve [--seconds S] [--nodes N] [--weight W] [--work N] [--threads T] [--safe] [--apply]");
        }

        var options = new SolveFromHereOptions
        {
            TimeLimit = TimeSpan.FromSeconds(SolverSeconds(ctx, requested)),
            MaxNodes = maxNodes,
            Weight = weight,
            Work = work,
            Threads = threads,
            SafeReduction = safe,
        };
        var clock = Stopwatch.StartNew();
        SolveFromHereResult result = SolveFromHere.Run(ctx.Game, options);
        WriteBudgetLeft(ctx, clock.Elapsed);
        if (result.Refusal is not null)
        {
            throw new HarnessException("cannot solve from here: " + result.Refusal);
        }

        SolveResult search = result.Search;
        string stats = $"{search.Expanded:N0} expanded, {search.Elapsed.TotalSeconds:0.0} s";
        if (result.Moves is null)
        {
            _out.WriteLine($"NO SOLUTION FOUND ({search.Status}; {stats}).");
            if (search.Status.StartsWith("unsolvable", StringComparison.Ordinal) ||
                search.Status.StartsWith("exhausted", StringComparison.Ordinal))
            {
                _out.WriteLine(options.SafeReduction
                    ? "The position is lost: no sequence of moves from here solves the level. Undo to an earlier position."
                    : "The position looks lost - undo to an earlier position. (The default search simplifies the level; " +
                      "--safe repeats it without that simplification if you doubt the verdict.)");
            }

            return 0;
        }

        if (!result.Verified)
        {
            throw new HarnessException($"internal: the solver's answer did not replay on the real level ({stats}).");
        }

        _out.WriteLine($"SOLUTION from here: {result.Moves.Length} moves{(search.Optimal ? " (shortest possible)" : "")} ({stats}): {result.Moves}");
        if (!apply)
        {
            _out.WriteLine("Not played. Play it with `ffgame move <moves>`, or repeat with --apply.");
            return 0;
        }

        return PlayMacro(ctx, commandText, result.Moves, $"played the solver's {result.Moves.Length} moves");
    }

    // ------------------------------------------------------------- report --

    private int Report(Context ctx, List<string> args)
    {
        bool json = TakeFlag(args, "--json");
        ReportData report = BuildReport(ctx);
        if (json)
        {
            _out.WriteLine(JsonSerializer.Serialize(report, SessionJsonContext.Default.ReportData));
            return 0;
        }

        _out.WriteLine($"Level: {(ctx.Data.Anonymous ? "(hidden)" : report.Level)}   track: {report.Track}");
        _out.WriteLine($"Solved: {(report.Solved ? "yes" : "no")}" +
                       (report.SolutionMoves is int s ? $" - best solution this session: {s} moves" : "") +
                       (report.BestKnown is int b ? $"   best known: {b}" : "") +
                       (report.Efficiency is double e ? $"   efficiency: {e:P0}" : ""));
        _out.WriteLine($"Current moves: {report.CurrentMoves}   commands: {report.Commands} (moves {report.MoveCommands}, macros {report.MacroCommands}, solver {report.SolverCommands})");
        _out.WriteLine($"Undos: {report.Undos}   restarts: {report.Restarts}   deaths: {report.Deaths}   errors: {report.Errors}" +
                       $"   simulations: {report.Simulations} ({report.SimulatedDeaths} would have killed a fish)");
        _out.WriteLine($"Time: {report.ElapsedSeconds:0} s = agent {report.AgentSeconds:0} s + commands {report.ToolSeconds:0} s (of which solver {report.SolverSeconds:0} s)");
        return 0;
    }

    private ReportData BuildReport(Context ctx)
    {
        List<LogEntry> log = _store.ReadLog();
        double elapsed = log.Count >= 2 ? (log[^1].Time - log[0].Time).TotalSeconds : 0;
        double tool = log.Skip(1).Sum(l => l.Ms) / 1000.0;
        int? best = ctx.Data.Anonymous ? null : TryBestKnown(ctx.Data);
        int? solved = ctx.Data.Solution?.Length;
        return new ReportData
        {
            Level = ctx.Data.Level,
            Track = ctx.Data.Track,
            Solved = solved is not null,
            SolutionMoves = solved,
            BestKnown = best,
            Efficiency = solved is int s && best is int b && s > 0 ? (double)b / s : null,
            CurrentMoves = ctx.Game.MoveCount,
            Commands = log.Count(l => l.Verb != "new"),
            MoveCommands = log.Count(l => l.Ok && l.Verb is "move" or "m"),
            MacroCommands = log.Count(l => l.Ok && l.Verb is "goto" or "push" or "exit"),
            SolverCommands = log.Count(l => l.Ok && l.Verb is "search" or "solve"),
            Undos = log.Count(l => l.Verb == "undo"),
            Restarts = log.Count(l => l.Verb == "restart"),
            Deaths = log.Count(l => l.Ok && l.Added > 0 && l.Status.StartsWith("LOST", StringComparison.Ordinal)),
            Simulations = log.Count(l => l.Ok && l.Verb is "simulate" or "sim"),
            SimulatedDeaths = log.Count(l => l.Ok && l.Verb is "simulate" or "sim" && l.Status.Contains("LOST", StringComparison.Ordinal)),
            Errors = log.Count(l => !l.Ok),
            ElapsedSeconds = elapsed,
            ToolSeconds = tool,
            SolverSeconds = SolverSecondsUsed(log),
            AgentSeconds = Math.Max(0, elapsed - tool),
        };
    }

    // -------------------------------------------------------- solver budget --

    private static bool IsSolverVerb(string verb) => verb is "search" or "solve";

    /// <summary>Wall-clock seconds the session's search/solve calls have taken so far (from log.jsonl).</summary>
    private static double SolverSecondsUsed(List<LogEntry> log) =>
        log.Where(l => IsSolverVerb(l.Verb)).Sum(l => l.Ms) / 1000.0;

    /// <summary>
    /// The time limit a search/solve call actually gets: the requested --seconds, cut to the
    /// session's per-call limit and to what is left of its budget. Refuses once the budget is used up.
    /// </summary>
    private double SolverSeconds(Context ctx, double requested)
    {
        double allowed = requested;
        string? why = null;
        if (ctx.Data.SolverMaxSeconds is double max && max < allowed)
        {
            allowed = max;
            why = $"at most {max:0} s per call";
        }

        if (ctx.Data.SolverBudgetSeconds is double budget)
        {
            double left = budget - SolverSecondsUsed(_store.ReadLog());
            if (left < 1)
            {
                throw new HarnessException(
                    $"the solver time budget of this session ({budget:0} s) is used up. Go on with your own moves and plans.");
            }

            if (left < allowed)
            {
                allowed = left;
                why = $"{left:0} s of the solver budget left";
            }
        }

        if (why is not null)
        {
            _out.WriteLine($"Note: --seconds cut to {allowed:0} s ({why}).");
        }

        return allowed;
    }

    private void WriteBudgetLeft(Context ctx, TimeSpan thisCall)
    {
        if (ctx.Data.SolverBudgetSeconds is double budget)
        {
            double left = Math.Max(0, budget - SolverSecondsUsed(_store.ReadLog()) - thisCall.TotalSeconds);
            _out.WriteLine($"Solver budget left: {left:0} of {budget:0} s.");
        }
    }

    private void WriteSolverLimits()
    {
        SessionData data;
        try
        {
            data = _store.Load();
        }
        catch (Exception e) when (e is HarnessException or JsonException or IOException)
        {
            return;
        }

        if (data.SolverMaxSeconds is null && data.SolverBudgetSeconds is null)
        {
            return;
        }

        var parts = new List<string>();
        if (data.SolverMaxSeconds is double max)
        {
            parts.Add($"at most {max:0} s per search/solve call");
        }

        if (data.SolverBudgetSeconds is double budget)
        {
            double left = Math.Max(0, budget - SolverSecondsUsed(_store.ReadLog()));
            parts.Add($"{budget:0} s for all of them together ({left:0} s left)");
        }

        _out.WriteLine("SOLVER LIMITS  " + string.Join("; ", parts) + ". The solver helps with sub-goals; the plan is yours.");
    }

    // ------------------------------------------------------------ helpers --

    private int Print(string text)
    {
        _out.WriteLine(text);
        return 0;
    }

    private void Log(string command, string verb, bool ok, int added, int total, string status) =>
        _store.AppendLog(new LogEntry
        {
            Time = DateTime.UtcNow,
            Command = command,
            Verb = verb,
            Ok = ok,
            Added = added,
            Total = total,
            Status = status,
            Ms = (long)Stopwatch.GetElapsedTime(_started).TotalMilliseconds,
        });

    private void TryLog(string command, string verb, bool ok, int added, int total, string status)
    {
        if (_store.Exists)
        {
            try
            {
                Log(command, verb, ok, added, total, status);
            }
            catch (IOException)
            {
                // Logging must never turn an agent's mistake into a crash.
            }
        }
    }

    private static string? TakeOption(List<string> args, string name)
    {
        int i = args.FindIndex(a => a.Equals(name, StringComparison.OrdinalIgnoreCase));
        if (i < 0)
        {
            return null;
        }

        if (i + 1 >= args.Count)
        {
            throw new HarnessException($"{name} needs a value");
        }

        string value = args[i + 1];
        args.RemoveRange(i, 2);
        return value;
    }

    private static bool TakeFlag(List<string> args, string name)
    {
        int i = args.FindIndex(a => a.Equals(name, StringComparison.OrdinalIgnoreCase));
        if (i < 0)
        {
            return false;
        }

        args.RemoveAt(i);
        return true;
    }

    private static int ParseInt(string text, string what) =>
        int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out int v)
            ? v
            : throw new HarnessException($"{what} must be a whole number, got '{text}'");

    private static long ParseLong(string text, string what) =>
        long.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out long v)
            ? v
            : throw new HarnessException($"{what} must be a whole number, got '{text}'");

    /// <summary>A --solver-max / --solver-budget value in seconds; 0 or absent = no limit.</summary>
    private static double? ParseLimit(string? text, string what)
    {
        if (text is null)
        {
            return null;
        }

        return double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out double v) && v >= 0
            ? (v == 0 ? null : v)
            : throw new HarnessException($"{what} must be a number of seconds (0 = no limit), got '{text}'");
    }

    private static double ParseDouble(string text, string what) =>
        double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out double v) && v > 0
            ? v
            : throw new HarnessException($"{what} must be a positive number, got '{text}'");

    private static bool ParseFacing(string text) => text.ToLowerInvariant() switch
    {
        "left" or "l" => true,
        "right" or "r" => false,
        _ => throw new HarnessException($"facing must be left or right, got '{text}'"),
    };

    private static Dir ParseDir(string text) => text.ToLowerInvariant() switch
    {
        "up" or "u" => Dir.Up,
        "down" or "d" => Dir.Down,
        "left" or "l" => Dir.Left,
        "right" or "r" => Dir.Right,
        _ => throw new HarnessException($"direction must be up, down, left or right, got '{text}'"),
    };
}

/// <summary>The <c>report</c> numbers - the FF-Bench metrics for one session.</summary>
public sealed class ReportData
{
    public string Level { get; set; } = "";

    public string Track { get; set; } = "";

    public bool Solved { get; set; }

    public int? SolutionMoves { get; set; }

    public int? BestKnown { get; set; }

    /// <summary>Best known / this session's solution: 1.0 = matches the best known.</summary>
    public double? Efficiency { get; set; }

    public int CurrentMoves { get; set; }

    public int Commands { get; set; }

    public int MoveCommands { get; set; }

    public int MacroCommands { get; set; }

    public int SolverCommands { get; set; }

    public int Undos { get; set; }

    public int Restarts { get; set; }

    public int Deaths { get; set; }

    /// <summary>Simulate commands - tries that were not played.</summary>
    public int Simulations { get; set; }

    /// <summary>Simulations that ended with a dead fish (not counted in <see cref="Deaths"/>).</summary>
    public int SimulatedDeaths { get; set; }

    public int Errors { get; set; }

    /// <summary>From the first to the last logged command (the end of <c>new</c> to the end of the last).</summary>
    public double ElapsedSeconds { get; set; }

    /// <summary>Time the commands themselves ran (sum of log.jsonl's ms, after <c>new</c>).</summary>
    public double ToolSeconds { get; set; }

    /// <summary>Of <see cref="ToolSeconds"/>, the time in search and solve.</summary>
    public double SolverSeconds { get; set; }

    /// <summary>Elapsed minus command time: the agent reading, thinking and waiting for its model.</summary>
    public double AgentSeconds { get; set; }
}
