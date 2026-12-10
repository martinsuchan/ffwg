using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace FishFillets.Harness;

/// <summary>Which commands a session allows - the FF-Bench tracks (solver/docs/038).</summary>
public enum Track
{
    /// <summary>Only state, moves, undo, checkpoints: the model plans every step itself.</summary>
    Raw,
    /// <summary>Raw plus the routing macros (goto, reach, push, exit).</summary>
    Macro,
    /// <summary>Macro plus the solver tools (search for a sub-goal, solve from here).</summary>
    Full,
}

/// <summary>One command's worth of moves - the unit <c>undo</c> takes back.</summary>
public sealed class StepRecord
{
    public string Command { get; set; } = "";

    public string Moves { get; set; } = "";
}

/// <summary>
/// Everything a session remembers between two invocations of <c>ffgame</c>. The room is
/// never stored: it is rebuilt by replaying <see cref="Steps"/> on the level, which takes
/// milliseconds and makes the file impossible to get out of step with the physics.
/// </summary>
public sealed class SessionData
{
    public int Version { get; set; } = 1;

    public string Level { get; set; } = "";

    /// <summary>Absolute path of the level JSON the session plays.</summary>
    public string LevelFile { get; set; } = "";

    public string Track { get; set; } = "full";

    /// <summary>Hide the level's name in every output (the agent should solve, not remember).</summary>
    public bool Anonymous { get; set; }

    /// <summary>Print the map after every command that changes the room.</summary>
    public bool AutoMap { get; set; } = true;

    public DateTime Created { get; set; }

    /// <summary>Longest wall-clock time one <c>search</c> or <c>solve</c> may take; null = no limit.</summary>
    public double? SolverMaxSeconds { get; set; }

    /// <summary>Wall-clock time all <c>search</c> and <c>solve</c> calls of the session may take together; null = no limit.</summary>
    public double? SolverBudgetSeconds { get; set; }

    public List<StepRecord> Steps { get; set; } = [];

    public Dictionary<string, List<StepRecord>> Checkpoints { get; set; } = [];

    /// <summary>The solved move string, once the level has been solved (kept if later undone).</summary>
    public string? Solution { get; set; }

    public string Moves() => string.Concat(Steps.Select(s => s.Moves));

    public Track ParsedTrack() => Enum.Parse<Track>(Track, ignoreCase: true);
}

/// <summary>One line of <c>log.jsonl</c>: what was asked and what came of it.</summary>
public sealed class LogEntry
{
    public DateTime Time { get; set; }

    public string Command { get; set; } = "";

    public string Verb { get; set; } = "";

    public bool Ok { get; set; }

    /// <summary>Moves this command committed (0 for queries and simulations, negative for undo).</summary>
    public int Added { get; set; }

    /// <summary>Committed moves after the command (-1 when it failed).</summary>
    public int Total { get; set; }

    /// <summary>Status of the committed position; a simulation logs its imagined outcome as "simulated: ...".</summary>
    public string Status { get; set; } = "";

    /// <summary>How long the command ran, in milliseconds (the agent's thinking is the gap between commands).</summary>
    public long Ms { get; set; }
}

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase, WriteIndented = true)]
[JsonSerializable(typeof(SessionData))]
[JsonSerializable(typeof(LogEntry))]
[JsonSerializable(typeof(ReportData))]
internal partial class SessionJsonContext : JsonSerializerContext
{
}

/// <summary>Reads and writes a session directory: session.json, log.jsonl, notes.md, solution.lua.</summary>
public sealed class SessionStore
{
    public const string DefaultDirName = ".ffgame";
    public const string EnvironmentVariable = "FFGAME_SESSION";

    public SessionStore(string dir)
    {
        Dir = Path.GetFullPath(dir);
    }

    public string Dir { get; }

    public string SessionFile => Path.Combine(Dir, "session.json");

    public string LogFile => Path.Combine(Dir, "log.jsonl");

    public string NotesFile => Path.Combine(Dir, "notes.md");

    public string SolutionFile => Path.Combine(Dir, "solution.lua");

    public bool Exists => File.Exists(SessionFile);

    /// <summary>The session directory: --session, else $FFGAME_SESSION, else ./.ffgame.</summary>
    public static SessionStore Resolve(string? option)
    {
        string? dir = option ?? Environment.GetEnvironmentVariable(EnvironmentVariable);
        return new SessionStore(string.IsNullOrWhiteSpace(dir) ? DefaultDirName : dir);
    }

    public SessionData Load()
    {
        if (!Exists)
        {
            throw new HarnessException(
                $"no game session in {Dir}. Start one with: ffgame new <level>   (list levels with: ffgame levels)");
        }

        string text = File.ReadAllText(SessionFile);
        return JsonSerializer.Deserialize(text, SessionJsonContext.Default.SessionData)
               ?? throw new HarnessException($"empty session file: {SessionFile}");
    }

    /// <summary>Writes atomically (temp file + rename), so a killed process never leaves half a file.</summary>
    public void Save(SessionData data)
    {
        Directory.CreateDirectory(Dir);
        string temp = SessionFile + ".tmp";
        File.WriteAllText(temp, JsonSerializer.Serialize(data, SessionJsonContext.Default.SessionData), Encoding.UTF8);
        File.Move(temp, SessionFile, overwrite: true);
    }

    public void AppendLog(LogEntry entry)
    {
        Directory.CreateDirectory(Dir);
        var options = new JsonSerializerOptions(SessionJsonContext.Default.Options) { WriteIndented = false };
        var context = new SessionJsonContext(options);
        File.AppendAllText(LogFile, JsonSerializer.Serialize(entry, context.LogEntry) + "\n", Encoding.UTF8);
    }

    public List<LogEntry> ReadLog()
    {
        var entries = new List<LogEntry>();
        if (!File.Exists(LogFile))
        {
            return entries;
        }

        foreach (string line in File.ReadLines(LogFile))
        {
            if (string.IsNullOrWhiteSpace(line))
            {
                continue;
            }

            LogEntry? entry = JsonSerializer.Deserialize(line, SessionJsonContext.Default.LogEntry);
            if (entry is not null)
            {
                entries.Add(entry);
            }
        }

        return entries;
    }

    /// <summary>Writes a move string in legacy/solution's format, replayable by /sandbox and `ffsolve verify`.</summary>
    public static void WriteSolutionLua(string path, string moves)
    {
        string? dir = Path.GetDirectoryName(Path.GetFullPath(path));
        if (dir is not null)
        {
            Directory.CreateDirectory(dir);
        }

        File.WriteAllText(path, $"\nsaved_moves = '{moves}'\n", Encoding.ASCII);
    }
}

/// <summary>An error the agent caused (bad argument, wrong track...): printed, not thrown as a crash.</summary>
public sealed class HarnessException(string message) : Exception(message);
