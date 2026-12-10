using System.Diagnostics.CodeAnalysis;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace FishFillets.Search;

/// <summary>
/// One line of the live-view pipe between <c>ffsolve solve --view</c> and the
/// viewer (<c>ffedit --watch</c>). A single flat envelope with a
/// <see cref="Type"/> discriminator rather than a polymorphic hierarchy: it is
/// the simplest shape the source-generated (Native AOT) serializer handles with
/// no custom converter, and each line stays readable on its own. Fields that do
/// not belong to a message's type are null and left out of the JSON.
///
/// <list type="bullet">
/// <item>ffsolve → viewer: <c>hello</c> (once, first), <c>tick</c> (one per
///   snapshot), <c>done</c> (once, last).</item>
/// <item>viewer → ffsolve: <c>pause</c>, <c>resume</c>, <c>step</c> - the
///   <see cref="SolveObserver"/> commands (see
///   <see cref="ViewProtocol.Apply"/>).</item>
/// </list>
/// </summary>
public sealed record ViewMessage
{
    /// <summary>One of the <see cref="ViewProtocol"/> type names, e.g. <see cref="ViewProtocol.Tick"/>.</summary>
    public required string Type { get; init; }

    // --- hello ---

    /// <summary>hello: the level's name, as <c>levels/&lt;name&gt;.json</c>.</summary>
    public string? Level { get; init; }

    /// <summary>hello: the directory holding <c>&lt;name&gt;.json</c>, so the viewer loads the very file ffsolve solves.</summary>
    public string? LevelsDir { get; init; }

    /// <summary>
    /// hello: the models the search can move (<see cref="LevelReduction.MobileModels"/>),
    /// as indices into <see cref="Physics.Level.Models"/>; everything else is
    /// provably frozen, which the viewer shows dimmed.
    /// </summary>
    public int[]? Mobile { get; init; }

    /// <summary>hello: the solver settings in words, for the window's caption.</summary>
    public string? Settings { get; init; }

    // --- tick ---

    /// <summary>tick: the snapshot.</summary>
    public SolveSnapshot? Snapshot { get; init; }

    // --- done ---

    /// <summary>done: whether a solution was found.</summary>
    public bool? Solved { get; init; }

    /// <summary>done: the solution's length, when solved.</summary>
    public int? Length { get; init; }

    /// <summary>done: the proven lower bound (<see cref="SolveResult.DeepestF"/>), when there is one.</summary>
    public int? Bound { get; init; }

    /// <summary>done: the solver's status text (<see cref="SolveResult.Status"/>).</summary>
    public string? Status { get; init; }
}

/// <summary>
/// The live-view wire format: JSON lines, one <see cref="ViewMessage"/> per
/// line, camel-case names. Shared by ffsolve and the viewer so the two cannot
/// drift apart. Examples:
/// <code>
/// {"type":"hello","level":"wc","levelsDir":"C:\\git\\ffwg\\solver\\levels","mobile":[1,2,5],"settings":"A*, 4 threads"}
/// {"type":"tick","snapshot":{"elapsed":1.02,"expanded":135168,...,"current":{"g":41,"h":38,"moves":"lll...","models":[{"x":0,"y":0,"alive":false,"out":false,"lost":false,"left":false},...]},"best":{...},"paused":false}}
/// {"type":"done","solved":true,"length":100,"bound":100,"status":"solved"}
/// {"type":"pause"}
/// </code>
/// </summary>
public static class ViewProtocol
{
    public const string Hello = "hello";
    public const string Tick = "tick";
    public const string Done = "done";
    public const string Pause = "pause";
    public const string Resume = "resume";
    public const string Step = "step";

    public static ViewMessage HelloMessage(string level, string levelsDir, int[] mobile, string settings) =>
        new() { Type = Hello, Level = level, LevelsDir = levelsDir, Mobile = mobile, Settings = settings };

    public static ViewMessage TickMessage(SolveSnapshot snapshot) => new() { Type = Tick, Snapshot = snapshot };

    /// <summary>The closing message for a finished search; a bound of 0 (none proven) is sent as absent.</summary>
    public static ViewMessage DoneMessage(SolveResult result) => new()
    {
        Type = Done,
        Solved = result.Solved,
        Length = result.Moves?.Length,
        Bound = result.DeepestF > 0 ? result.DeepestF : null,
        Status = result.Status,
    };

    public static ViewMessage DoneMessage(bool solved, int? length, int? bound, string status) =>
        new() { Type = Done, Solved = solved, Length = length, Bound = bound, Status = status };

    public static ViewMessage Command(string type) => new() { Type = type };

    /// <summary>Writes <paramref name="message"/> as one line and flushes, so the other side sees it at once.</summary>
    public static void Write(TextWriter writer, ViewMessage message)
    {
        writer.WriteLine(Serialize(message));
        writer.Flush();
    }

    /// <summary>The message as a single line of JSON (no line break inside: strings escape theirs).</summary>
    public static string Serialize(ViewMessage message) =>
        JsonSerializer.Serialize(message, ViewProtocolContext.Default.ViewMessage);

    /// <summary>
    /// Parses one line. False for a blank line, malformed JSON or a message
    /// without a type - a pipe peer must never be able to crash the other side.
    /// Unknown types parse; callers ignore what they do not understand.
    /// </summary>
    public static bool TryRead(string? line, [NotNullWhen(true)] out ViewMessage? message)
    {
        message = null;
        if (string.IsNullOrWhiteSpace(line))
        {
            return false;
        }

        try
        {
            message = JsonSerializer.Deserialize(line, ViewProtocolContext.Default.ViewMessage);
        }
        catch (JsonException)
        {
            return false;
        }

        if (message is null || string.IsNullOrEmpty(message.Type))
        {
            message = null;
            return false;
        }

        return true;
    }

    /// <summary>
    /// Carries out a viewer command on <paramref name="observer"/>. Returns
    /// false (and does nothing) for any other message type.
    /// </summary>
    public static bool Apply(ViewMessage message, SolveObserver observer)
    {
        switch (message.Type)
        {
            case Pause:
                observer.Pause();
                return true;
            case Resume:
                observer.Resume();
                return true;
            case Step:
                observer.Step();
                return true;
            default:
                return false;
        }
    }
}

/// <summary>
/// Source-generated JSON contract for <see cref="ViewMessage"/>: ffsolve is
/// published Native AOT, which trims the reflection-based serializer away (see
/// <see cref="Physics.LevelJsonContext"/>).
/// </summary>
[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
[JsonSerializable(typeof(ViewMessage))]
internal sealed partial class ViewProtocolContext : JsonSerializerContext
{
}
