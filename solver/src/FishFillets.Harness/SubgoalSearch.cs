using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using FishFillets.Physics;

namespace FishFillets.Harness;

/// <summary>
/// One clause of a sub-goal: "<c>a.x&gt;=10</c>", "<c>small=4,7</c>", "<c>B.out</c>",
/// "<c>solved</c>". A goal is a conjunction of clauses.
/// </summary>
public sealed partial class Condition
{
    private readonly Func<Room, bool> _test;

    private Condition(string text, Func<Room, bool> test)
    {
        Text = text;
        _test = test;
    }

    public string Text { get; }

    public bool Holds(Room room) => _test(room);

    public const string Syntax =
        "solved | <id>.out | <id>.in | <id>.alive | <id>.dead | <id>.left | <id>.right | " +
        "<id>.x<op><n> | <id>.y<op><n> | <id>=<x>,<y>   (op: = != < > <= >=; id: small, big, or an item letter)";

    public static Condition Parse(Game game, string text)
    {
        string t = text.Trim();
        if (t.Equals("solved", StringComparison.OrdinalIgnoreCase))
        {
            return new Condition(t, room => room.IsSolved());
        }

        Match pos = PositionPattern().Match(t);
        if (pos.Success)
        {
            int model = Model(game, pos.Groups[1].Value, t);
            int x = int.Parse(pos.Groups[2].Value, CultureInfo.InvariantCulture);
            int y = int.Parse(pos.Groups[3].Value, CultureInfo.InvariantCulture);
            return new Condition(t, room => InRoom(room, model) && room.State(model).X == x && room.State(model).Y == y);
        }

        Match cmp = ComparePattern().Match(t);
        if (cmp.Success)
        {
            int model = Model(game, cmp.Groups[1].Value, t);
            bool isX = cmp.Groups[2].Value.Equals("x", StringComparison.OrdinalIgnoreCase);
            string op = cmp.Groups[3].Value;
            int n = int.Parse(cmp.Groups[4].Value, CultureInfo.InvariantCulture);
            Func<int, bool> compare = op switch
            {
                "=" or "==" => v => v == n,
                "!=" => v => v != n,
                "<" => v => v < n,
                ">" => v => v > n,
                "<=" => v => v <= n,
                ">=" => v => v >= n,
                _ => throw new HarnessException($"bad operator in '{t}'"),
            };
            return new Condition(t, room => InRoom(room, model) && compare(isX ? room.State(model).X : room.State(model).Y));
        }

        Match flag = FlagPattern().Match(t);
        if (flag.Success)
        {
            int model = Model(game, flag.Groups[1].Value, t);
            return flag.Groups[2].Value.ToLowerInvariant() switch
            {
                "out" => new Condition(t, room => room.State(model).IsOut),
                "in" => new Condition(t, room => InRoom(room, model)),
                "alive" => new Condition(t, room => room.State(model).IsAlive),
                "dead" => new Condition(t, room => !room.State(model).IsAlive),
                "left" => new Condition(t, room => InRoom(room, model) && room.State(model).IsLeft),
                "right" => new Condition(t, room => InRoom(room, model) && !room.State(model).IsLeft),
                _ => throw new HarnessException($"cannot read condition '{t}'. Syntax: {Syntax}"),
            };
        }

        throw new HarnessException($"cannot read condition '{t}'. Syntax: {Syntax}");
    }

    private static bool InRoom(Room room, int model) => !room.State(model).IsOut && !room.State(model).IsLost;

    private static int Model(Game game, string id, string text) =>
        (game.Find(id) ?? throw new HarnessException($"unknown object '{id}' in condition '{text}'")).Model;

    [GeneratedRegex(@"^([A-Za-z][A-Za-z0-9]*)\s*[=@]\s*(\d+)\s*,\s*(\d+)$")]
    private static partial Regex PositionPattern();

    [GeneratedRegex(@"^([A-Za-z][A-Za-z0-9]*)\.([xyXY])\s*(==|!=|<=|>=|=|<|>)\s*(-?\d+)$")]
    private static partial Regex ComparePattern();

    [GeneratedRegex(@"^([A-Za-z][A-Za-z0-9]*)\.([A-Za-z]+)$")]
    private static partial Regex FlagPattern();
}

public sealed record SearchOptions
{
    public long MaxNodes { get; init; } = 300_000;

    public TimeSpan? TimeLimit { get; init; } = TimeSpan.FromSeconds(60);

    /// <summary>Items that must not move: any state where one has moved is dropped.</summary>
    public IReadOnlyList<GameObject> Frozen { get; init; } = [];

    /// <summary>Only these fish move (empty = every fish).</summary>
    public IReadOnlyList<GameObject> Movers { get; init; } = [];
}

public enum SearchStatus
{
    Found,
    AlreadyTrue,
    /// <summary>Every reachable state was visited: the goal is impossible (under the restrictions).</summary>
    Impossible,
    BudgetExhausted,
}

public sealed record SearchResult(SearchStatus Status, string Moves, long Expanded, long Stored, int DepthReached, TimeSpan Elapsed);

/// <summary>
/// Breadth-first search for the <b>shortest</b> move string that makes every
/// <see cref="Condition"/> true, starting from the current position. The LLM-Modulo
/// pattern (SokoBench, solver/docs/036): the agent states a sub-goal ("item a in column
/// 12, small fish still inside"), the search proves or finds it exactly.
///
/// <para>Uniform cost, states keyed by the engine's canonical state key over
/// <see cref="Level.MutableModels"/>, so the result is optimal and "impossible" is a
/// proof (within the --freeze/--only restrictions). States where a fish died are never
/// expanded. No heuristic: sub-goals are meant to be local; a whole level is
/// <c>ffgame solve</c>'s job.</para>
/// </summary>
public static class SubgoalSearch
{
    public static SearchResult Run(Game game, IReadOnlyList<Condition> goal, SearchOptions options)
    {
        var watch = Stopwatch.StartNew();
        Room room = game.Room;
        if (goal.All(c => c.Holds(room)))
        {
            return new SearchResult(SearchStatus.AlreadyTrue, "", 0, 1, 0, watch.Elapsed);
        }

        int[] mutable = game.Level.MutableModels;
        int keySize = room.StateKeySize;
        RoomSnapshot saved = room.Capture();

        var frozen = options.Frozen.Select(o => (o.Model, room.State(o.Model).X, room.State(o.Model).Y)).ToArray();
        var symbols = new List<char>();
        foreach (GameObject fish in options.Movers.Count > 0 ? options.Movers : game.Fish)
        {
            UnitDef u = fish.Unit!.Value;
            symbols.AddRange([u.Up, u.Down, u.Left, u.Right]);
        }

        var index = new Dictionary<byte[], int>(ByteArrayComparer.Instance);
        var keys = new List<byte[]>();
        var parent = new List<int>();
        var via = new List<char>();
        var depth = new List<int>();

        byte[] start = new byte[keySize];
        room.WriteStateKey(start);
        index[start] = 0;
        keys.Add(start);
        parent.Add(-1);
        via.Add('\0');
        depth.Add(0);

        long expanded = 0;
        int head = 0;
        SearchStatus status = SearchStatus.Impossible;
        int found = -1;
        var probe = new byte[keySize];
        try
        {
            while (head < keys.Count)
            {
                if (keys.Count >= options.MaxNodes || (options.TimeLimit is { } limit && watch.Elapsed > limit))
                {
                    status = SearchStatus.BudgetExhausted;
                    break;
                }

                int node = head++;
                expanded++;
                foreach (char symbol in symbols)
                {
                    room.RestoreMobile(keys[node], mutable);
                    if (!room.ApplyMove(symbol) || !room.IsSolvable())
                    {
                        continue;
                    }

                    bool moved = false;
                    foreach ((int model, short x, short y) in frozen)
                    {
                        ref readonly ModelState s = ref room.State(model);
                        if (s.X != x || s.Y != y || s.IsOut || s.IsLost)
                        {
                            moved = true;
                            break;
                        }
                    }

                    if (moved)
                    {
                        continue;
                    }

                    room.WriteStateKey(probe);
                    ref int slot = ref CollectionsMarshal.GetValueRefOrAddDefault(index, probe, out bool exists);
                    if (exists)
                    {
                        continue;
                    }

                    byte[] key = probe;
                    probe = new byte[keySize];
                    slot = keys.Count;

                    // The dictionary now holds `key` itself; store it, never reuse it.
                    keys.Add(key);
                    parent.Add(node);
                    via.Add(symbol);
                    depth.Add(depth[node] + 1);

                    if (goal.All(c => c.Holds(room)))
                    {
                        found = slot;
                        break;
                    }
                }

                if (found >= 0)
                {
                    status = SearchStatus.Found;
                    break;
                }
            }
        }
        finally
        {
            room.RestoreFrom(saved);
        }

        string moves = "";
        if (found >= 0)
        {
            var path = new List<char>();
            for (int n = found; parent[n] != -1; n = parent[n])
            {
                path.Add(via[n]);
            }

            path.Reverse();
            moves = new string([.. path]);
        }

        int reached = head < depth.Count ? depth[Math.Min(head, depth.Count - 1)] : depth[^1];
        return new SearchResult(status, moves, expanded, keys.Count, reached, watch.Elapsed);
    }

    private sealed class ByteArrayComparer : IEqualityComparer<byte[]>
    {
        public static readonly ByteArrayComparer Instance = new();

        public bool Equals(byte[]? x, byte[]? y) => x.AsSpan().SequenceEqual(y);

        public int GetHashCode(byte[] obj)
        {
            var hash = new HashCode();
            hash.AddBytes(obj);
            return hash.ToHashCode();
        }
    }
}
