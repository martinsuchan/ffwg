using System.Runtime.CompilerServices;

namespace FishFillets.Physics.Tests.Micro;

/// <summary>
/// A hand-drawn micro-level for the regression suite: a few-dozen-cell room in
/// ASCII (<see cref="LvlFormat"/>, which owns the map and legend syntax), with a
/// header saying what it is for and what its optimum is.
///
/// <code>
/// # expect: 4                  optimal length, or "none" for unsolvable
/// # tags:   goal_out, facing
/// # why:    free text - any key that is not one of the below is a comment
/// # detour: lllul              a valid but longer solution, for the window optimiser
/// # known-bug: admissible=C3   checks this level is known to fail, with the bug's id
/// # lesson: free text          what a scenario level teaches (solver/scenarios)
/// # trap: rrd -> dead          a tempting line: legal and still solvable before its last
///                              move; that move kills a fish (dead), leaves no solution
///                              (lost), or is refused by the engine (blocked)
/// # s: fish_small &gt; goal_alive  legend: char, kind, facing (&lt; or &gt;), goal
/// # A: item_light goal_out
/// XXXXXXXXXX
/// X........X
/// X.sssA....
/// XXXXXXXXXX
/// </code>
///
/// <para>'X' is the room's wall (one item_fixed model, index 0), '.' is water,
/// and every legend character is one model whose shape is all the cells drawn
/// with it. Models are numbered wall first, then in legend order. Fish default to
/// goal_escape and everything else to no goal; facing defaults to left.</para>
///
/// <para>The <c>expect</c> value is written by hand and checked against the
/// independent oracle (<see cref="ReferenceBfs"/>) - never against a solver under
/// test.</para>
///
/// <para><c>known-bug</c> entries name a check (<c>admissible</c>,
/// <c>matrix:astar-stuck</c>, or a prefix like <c>matrix</c>) and the id of the
/// finding that breaks it. The check then skips this level in the normal run and
/// runs it instead under <c>[TestCategory("KnownBug")]</c>, where it is expected
/// to fail until the fix lands - at which point the line is deleted and the
/// level rejoins the normal run.</para>
/// </summary>
internal sealed class MicroLevel
{
    public required string Name { get; init; }

    /// <summary>The optimal length, or null when the level has no solution at all.</summary>
    public required int? Expect { get; init; }

    public required IReadOnlyList<string> Tags { get; init; }

    /// <summary>check -&gt; finding id.</summary>
    public required IReadOnlyDictionary<string, string> KnownBugs { get; init; }

    public string? Detour { get; init; }

    /// <summary>What a scenario level teaches, one line; null outside <c>solver/scenarios</c>.</summary>
    public string? Lesson { get; init; }

    /// <summary>Tempting move lines whose last move is the mistake, with what it causes.</summary>
    public IReadOnlyList<(string Moves, TrapOutcome Outcome)> Traps { get; init; } = [];

    public required LevelJson Json { get; init; }

    public Level Build() => Level.Build(Json);

    /// <summary>The finding that breaks <paramref name="check"/> on this level, or null.</summary>
    public string? KnownBug(string check)
    {
        foreach ((string key, string id) in KnownBugs)
        {
            if (check == key || check.StartsWith(key + ":", StringComparison.Ordinal))
            {
                return id;
            }
        }

        return null;
    }

    public override string ToString() => Name;

    public static MicroLevel Parse(string name, string text)
    {
        LvlFile file = LvlFormat.Parse(name, text);
        var tags = new List<string>();
        var bugs = new Dictionary<string, string>();
        var traps = new List<(string, TrapOutcome)>();
        int? expect = null;
        bool expectSeen = false;

        foreach ((string key, string value) in file.Headers)
        {
            switch (key)
            {
                case "expect":
                    expectSeen = true;
                    expect = value == "none" ? null : int.Parse(value, System.Globalization.CultureInfo.InvariantCulture);
                    break;
                case "tags":
                    tags.AddRange(value.Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries));
                    break;
                case "known-bug":
                    foreach (string entry in value.Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries))
                    {
                        string[] parts = entry.Split('=', 2, StringSplitOptions.TrimEntries);
                        if (parts.Length != 2)
                        {
                            throw Error(name, $"known-bug entry must be check=ID: '{entry}'");
                        }

                        bugs[parts[0]] = parts[1];
                    }

                    break;
                case "trap":
                    traps.Add(ParseTrap(name, value));
                    break;
                default:
                    break; // detour and lesson are read below; anything else is a comment (why, note, ...)
            }
        }

        if (!expectSeen)
        {
            throw Error(name, "missing '# expect:' (a number, or 'none')");
        }

        return new MicroLevel
        {
            Name = name,
            Expect = expect,
            Tags = tags,
            KnownBugs = bugs,
            Detour = file.Header("detour"),
            Lesson = file.Header("lesson"),
            Traps = traps,
            Json = file.Json,
        };
    }

    private static (string, TrapOutcome) ParseTrap(string name, string value)
    {
        string[] parts = value.Split("->", 2, StringSplitOptions.TrimEntries);
        if (parts.Length != 2)
        {
            throw Error(name, $"trap must be '<moves> -> dead|lost|blocked': '{value}'");
        }

        string moves = string.Concat(parts[0].Where(c => !char.IsWhiteSpace(c)));
        // The outcome may be followed by a comment: "-> dead   (the bar falls on it)".
        string outcome = parts[1].Split(' ', 2)[0];
        if (moves.Length == 0)
        {
            throw Error(name, $"trap has no moves: '{value}'");
        }

        return outcome switch
        {
            "dead" => (moves, TrapOutcome.Dead),
            "lost" => (moves, TrapOutcome.Lost),
            "blocked" => (moves, TrapOutcome.Blocked),
            _ => throw Error(name, $"trap outcome must be dead, lost or blocked: '{value}'"),
        };
    }

    private static InvalidDataException Error(string name, string message) => LvlFormat.Error(name, message);
}

/// <summary>What a scenario trap's last move causes.</summary>
internal enum TrapOutcome
{
    /// <summary>A fish dies (<see cref="Room.IsSolvable"/> turns false).</summary>
    Dead,

    /// <summary>Everyone is alive, but no sequence of moves solves the level any more.</summary>
    Lost,

    /// <summary>The engine refuses the move (<see cref="Room.ApplyMove"/> returns false): nothing happens.</summary>
    Blocked,
}

/// <summary>The micro-level set, loaded once from the source tree.</summary>
internal static class MicroCorpus
{
    private static readonly Lazy<IReadOnlyList<MicroLevel>> Lazy = new(() => Load(Path.Combine(SourceDir, "Levels")), isThreadSafe: true);

    /// <summary>The test sources' Micro directory - levels and the baseline live beside the code that reads them.</summary>
    public static string SourceDir { get; } = ThisDir();

    public static IReadOnlyList<MicroLevel> All => Lazy.Value;

    public static MicroLevel Get(string name) => All.Single(l => l.Name == name);

    /// <summary>
    /// DynamicData rows for one check: the levels that run it normally, or
    /// (<paramref name="knownBug"/>) the ones it is known to fail on. A sentinel
    /// row stands in for an empty set, since a data-driven test with no data is an
    /// error rather than a pass.
    /// </summary>
    public static IEnumerable<object[]> Rows(string check, bool knownBug, Func<MicroLevel, bool>? applies = null)
    {
        var rows = All
            .Where(l => applies is null || applies(l))
            .Where(l => (l.KnownBug(check) is not null) == knownBug)
            .Select(l => new object[] { l.Name })
            .ToList();

        return rows.Count > 0 ? rows : [[None]];
    }

    public const string None = "(none)";

    /// <summary>Every <c>*.lvl</c> in <paramref name="directory"/>, in name order.</summary>
    public static IReadOnlyList<MicroLevel> Load(string directory) =>
        Directory.EnumerateFiles(directory, "*.lvl")
            .OrderBy(p => p, StringComparer.Ordinal)
            .Select(p => MicroLevel.Parse(Path.GetFileNameWithoutExtension(p), File.ReadAllText(p)))
            .ToList();

    private static string ThisDir([CallerFilePath] string path = "") => Path.GetDirectoryName(path)!;
}

/// <summary>
/// The scenario set (<c>solver/scenarios</c>, which <c>ffgame</c> also plays): one small
/// level per classic item situation -
/// pushing, lifting, setting down, dropping, sliding on, handing over, propping, dodging -
/// each with a lesson and the trap it guards against (solver/docs/039). Kept out of the
/// solver matrix and the node-count baseline on purpose; <see cref="ScenarioTests"/> judges it.
/// </summary>
internal static class ScenarioCorpus
{
    private static readonly Lazy<IReadOnlyList<MicroLevel>> Lazy = new(() => MicroCorpus.Load(Dir), isThreadSafe: true);

    /// <summary><c>solver/scenarios</c>, found from this source file (Micro → test project → tests → solver).</summary>
    public static string Dir { get; } = Path.GetFullPath(Path.Combine(MicroCorpus.SourceDir, "..", "..", "..", "scenarios"));

    public static IReadOnlyList<MicroLevel> All => Lazy.Value;

    public static MicroLevel Get(string name) => All.Single(l => l.Name == name);
}
