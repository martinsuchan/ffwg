namespace FishFillets.Physics;

/// <summary>A level's place on the world map: its branch, and its play order.</summary>
/// <param name="Branch">The game's own section name, in English ("Ship Wrecks").</param>
/// <param name="Order">Position in worldmap.lua's declaration order.</param>
public readonly record struct LevelPlace(string Branch, int Order);

/// <summary>
/// Locates and reads the level corpus: the exported levels in
/// <c>solver/levels</c> and the game's own recorded solutions in
/// <c>legacy/solution</c>.
///
/// File-system concerns rather than physics, but they live in this assembly
/// because both the CLI and the test project need them, and
/// <see cref="LevelLoader"/> already reads levels off disk here.
/// </summary>
public sealed class Corpus
{
    private readonly Lazy<IReadOnlyList<string>> _levelNames;

    private Corpus(string levelsDir, string solutionsDir, string docsDir)
    {
        LevelsDir = levelsDir;
        SolutionsDir = solutionsDir;
        DocsDir = docsDir;
        ScenariosDir = Path.Combine(Path.GetDirectoryName(levelsDir) ?? ".", "scenarios");
        ScriptDir = Path.Combine(Path.GetDirectoryName(solutionsDir) ?? ".", "script");
        _levelNames = new Lazy<IReadOnlyList<string>>(() => LevelLoader.LoadIndex(LevelsDir));
        _hallOfFame = new Lazy<IReadOnlyDictionary<string, (int, string)>>(LoadHallOfFame);
        _hallOfFameNumbers = new Lazy<IReadOnlyDictionary<string, int>>(LoadHallOfFameNumbers);
        _worldMap = new Lazy<IReadOnlyDictionary<string, LevelPlace>>(LoadWorldMap);
    }

    /// <summary>Where the solver's own reference data lives (the hall of fame, results).</summary>
    public string DocsDir { get; }

    public string LevelsDir { get; }

    /// <summary>
    /// The hand-written item scenarios (<c>solver/scenarios/*.lvl</c>, <see cref="LvlFormat"/>,
    /// solver/docs/039), beside the levels directory.
    /// </summary>
    public string ScenariosDir { get; }

    /// <summary>Scenario names (file names without .lvl), sorted; empty if the directory is missing.</summary>
    public IReadOnlyList<string> ScenarioNames => Directory.Exists(ScenariosDir)
        ? Directory.EnumerateFiles(ScenariosDir, "*.lvl").Select(p => Path.GetFileNameWithoutExtension(p)!).Order(StringComparer.Ordinal).ToList()
        : [];

    public bool HasScenario(string name) => File.Exists(ScenarioPath(name));

    public string ScenarioPath(string name) => Path.Combine(ScenariosDir, name + ".lvl");

    public string SolutionsDir { get; }

    /// <summary>The game's own Lua tree (legacy/script), read only for level metadata.</summary>
    public string ScriptDir { get; }

    /// <summary>Level codenames from the export's index.json, in export order.</summary>
    public IReadOnlyList<string> LevelNames => _levelNames.Value;

    /// <summary>
    /// Finds the corpus by walking up from the running assembly (and the working
    /// directory) for an ancestor holding both directories - the CLI and the
    /// tests both run from wherever the build put them, not from the repo root.
    /// </summary>
    /// <exception cref="DirectoryNotFoundException">
    /// If neither an override nor a repository root resolves.
    /// </exception>
    public static Corpus Resolve(string? levelsDir = null, string? solutionsDir = null)
    {
        string? root = (levelsDir is null || solutionsDir is null) ? FindRepoRoot() : null;

        levelsDir ??= root is null ? null : Path.Combine(root, "solver", "levels");
        solutionsDir ??= root is null ? null : Path.Combine(root, "legacy", "solution");

        if (levelsDir is null || solutionsDir is null)
        {
            throw new DirectoryNotFoundException(
                "could not locate the repository root (looked for a directory holding both " +
                "solver/levels and legacy/solution). Run scripts\\export-levels.ps1, or pass " +
                "the directories explicitly.");
        }

        return new Corpus(levelsDir, solutionsDir, Path.Combine(Path.GetDirectoryName(levelsDir) ?? ".", "docs"));
    }

    public bool HasLevel(string name) => File.Exists(LevelPath(name));

    public string LevelPath(string name) => Path.Combine(LevelsDir, name + ".json");

    public Level LoadLevel(string name) => Level.Build(LevelLoader.LoadFile(LevelPath(name)));

    /// <summary>
    /// Reads a reference solution out of <c>legacy/solution/&lt;name&gt;.lua</c>.
    /// The whole file is one assignment:
    /// <code>saved_moves = 'uuuuuulllDDDRRR...'</code>
    /// which is the same flat symbol string the browser port records and replays
    /// (docs/021), so no Lua interpreter is involved.
    ///
    /// This is the best solution known, which the web sandbox replays. Where the
    /// solver found a shorter one, it replaced the game's own, and the game's own
    /// moved to <c>legacy/solution/old/</c>: see <see cref="TryReadOriginalSolution"/>.
    /// </summary>
    public bool TryReadSolution(string name, out string moves) =>
        TryReadMoves(Path.Combine(SolutionsDir, name + ".lua"), out moves);

    /// <summary>
    /// The solution the game shipped with: <c>legacy/solution/old/&lt;name&gt;.lua</c>
    /// where a shorter one has replaced it, else the same file as
    /// <see cref="TryReadSolution"/>. The tests pinned to the original move
    /// strings read this one. The results' "bundled" column does not: it shows
    /// what legacy/solution holds now.
    /// </summary>
    public bool TryReadOriginalSolution(string name, out string moves)
    {
        string old = Path.Combine(SolutionsDir, OriginalSolutionsFolder, name + ".lua");
        return File.Exists(old) ? TryReadMoves(old, out moves) : TryReadSolution(name, out moves);
    }

    /// <summary>The subfolder of <see cref="SolutionsDir"/> holding the game's own solutions that a shorter one replaced.</summary>
    public const string OriginalSolutionsFolder = "old";

    private static bool TryReadMoves(string path, out string moves)
    {
        moves = "";
        if (!File.Exists(path))
        {
            return false;
        }

        string text = File.ReadAllText(path);
        int assignment = text.IndexOf("saved_moves", StringComparison.Ordinal);
        if (assignment < 0)
        {
            return false;
        }

        int open = text.IndexOf('\'', assignment);
        if (open < 0)
        {
            return false;
        }

        int close = text.IndexOf('\'', open + 1);
        if (close < 0)
        {
            return false;
        }

        moves = text[(open + 1)..close];
        return true;
    }

    /// <summary>
    /// The hall of fame: the best move count known for each level, and who set
    /// it. Parsed from solver/docs/worldfame.lua, which is the game's own format:
    /// <code>node_bestSolution("start", 54, "Pavel Danihelka")</code>
    /// These are the numbers the solver is measured against - the bundled
    /// solutions in legacy/solution are by various authors and are not always the
    /// best known (12 of 80 are longer - see docs/003).
    /// </summary>
    public IReadOnlyDictionary<string, (int Steps, string Author)> HallOfFame => _hallOfFame.Value;

    private readonly Lazy<IReadOnlyDictionary<string, (int, string)>> _hallOfFame;

    private IReadOnlyDictionary<string, (int, string)> LoadHallOfFame()
    {
        var best = new Dictionary<string, (int, string)>(StringComparer.Ordinal);

        foreach (string[] args in LuaCalls(Path.Combine(DocsDir, "worldfame.lua"), "node_bestSolution"))
        {
            if (args.Length >= 3 && int.TryParse(args[1], out int steps))
            {
                best[args[0]] = (steps, args[2]);
            }
        }

        return best;
    }

    /// <summary>
    /// The level numbers of the hall of fame (fillets.sourceforge.net/halloffame.php),
    /// 1 to 81: the position of a level's first line in solver/docs/worldfame.lua,
    /// which lists the levels in that order. The reference order of the levels.
    /// </summary>
    public IReadOnlyDictionary<string, int> HallOfFameNumbers => _hallOfFameNumbers.Value;

    private readonly Lazy<IReadOnlyDictionary<string, int>> _hallOfFameNumbers;

    private IReadOnlyDictionary<string, int> LoadHallOfFameNumbers()
    {
        var numbers = new Dictionary<string, int>(StringComparer.Ordinal);
        foreach (string[] args in LuaCalls(Path.Combine(DocsDir, "worldfame.lua"), "node_bestSolution"))
        {
            if (args.Length >= 1)
            {
                numbers.TryAdd(args[0], numbers.Count + 1);
            }
        }

        return numbers;
    }

    /// <summary>
    /// Where a level sits on the world map: which branch (the game's own section
    /// name) and how far along the map it is. Purely descriptive - the solver
    /// never navigates the map - but it is what turns the results table from an
    /// alphabetical list into the order the game is actually played in.
    /// </summary>
    public IReadOnlyDictionary<string, LevelPlace> WorldMap => _worldMap.Value;

    private readonly Lazy<IReadOnlyDictionary<string, LevelPlace>> _worldMap;

    private IReadOnlyDictionary<string, LevelPlace> LoadWorldMap()
    {
        // Branch names come from worlddesc.lua's 4th argument (the section a
        // level belongs to), read in English so the table does not change
        // meaning with the port's language setting:
        //   worldmap_addDesc("start", "en", "How It All Started", "Fish House")
        var branches = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (string[] args in LuaCalls(Path.Combine(ScriptDir, "worlddesc.lua"), "worldmap_addDesc"))
        {
            if (args.Length >= 4 && args[1] == "en")
            {
                branches[args[0]] = args[3];
            }
        }

        // Play order is the order the nodes are declared in worldmap.lua:
        //   branch_addNode(parent, codename, datafile, x, y, hidden, poster)
        var places = new Dictionary<string, LevelPlace>(StringComparer.Ordinal);
        int order = 0;
        foreach (string[] args in LuaCalls(Path.Combine(ScriptDir, "worldmap.lua"), "branch_addNode"))
        {
            if (args.Length >= 2)
            {
                places[args[1]] = new LevelPlace(branches.GetValueOrDefault(args[1], ""), order++);
            }
        }

        return places;
    }

    /// <summary>
    /// Yields the arguments of every <paramref name="call"/> in a Lua file, with
    /// quotes stripped.
    ///
    /// Not a Lua parser: these files are flat lists of one call per line with
    /// literal arguments, and reading them this way keeps the solver free of a
    /// Lua runtime (the browser port needs one; this does not). Commas inside
    /// string literals are respected, since a level name may well contain one.
    /// </summary>
    private static IEnumerable<string[]> LuaCalls(string path, string call)
    {
        if (!File.Exists(path))
        {
            yield break;
        }

        foreach (string line in File.ReadLines(path))
        {
            int open = line.IndexOf(call + "(", StringComparison.Ordinal);

            // Both files open with a commented-out signature line
            // ("-- branch_addNode(parent, codename, ...)"), which otherwise reads
            // as a real call declaring a level named "codename".
            if (open < 0 || line.AsSpan().TrimStart().StartsWith("--"))
            {
                continue;
            }

            var args = new List<string>(4);
            var current = new System.Text.StringBuilder();
            bool quoted = false;

            for (int i = open + call.Length + 1; i < line.Length; i++)
            {
                char c = line[i];
                if (c == '"')
                {
                    quoted = !quoted;
                }
                else if (!quoted && (c == ',' || c == ')'))
                {
                    args.Add(current.ToString().Trim());
                    current.Clear();
                    if (c == ')')
                    {
                        break;
                    }
                }
                else
                {
                    current.Append(c);
                }
            }

            // A call continued on the next line (worldmap.lua wraps the long ones)
            // still yields every argument up to the break, which is all any caller
            // here reads.
            if (current.Length > 0)
            {
                args.Add(current.ToString().Trim());
            }

            yield return args.ToArray();
        }
    }

    /// <summary>Levels that have both exported geometry and a recorded solution.</summary>
    public IEnumerable<string> LevelsWithSolutions()
    {
        foreach (string name in LevelNames)
        {
            if (HasLevel(name) && TryReadSolution(name, out _))
            {
                yield return name;
            }
        }
    }

    private static string? FindRepoRoot()
    {
        foreach (string start in new[] { AppContext.BaseDirectory, Directory.GetCurrentDirectory() })
        {
            var dir = new DirectoryInfo(start);
            while (dir is not null)
            {
                if (Directory.Exists(Path.Combine(dir.FullName, "solver", "levels"))
                    && Directory.Exists(Path.Combine(dir.FullName, "legacy", "solution")))
                {
                    return dir.FullName;
                }

                dir = dir.Parent;
            }
        }

        return null;
    }
}
