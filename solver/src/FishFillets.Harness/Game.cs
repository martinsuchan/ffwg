using FishFillets.Physics;

namespace FishFillets.Harness;

/// <summary>What an object on the map is, for labels, rules and macros.</summary>
public enum ObjectKind
{
    SmallFish,
    BigFish,
    /// <summary>windoze's second pair: a small-power fish with its own symbols.</summary>
    ExtraSmallFish,
    /// <summary>windoze's second pair: a heavy-power fish with its own symbols.</summary>
    ExtraBigFish,
    Light,
    Heavy,
    /// <summary>windoze's output plug: a one-way exit that turns into a light item once spent.</summary>
    Plug,
}

/// <summary>
/// One labelled object: a fish or an item an agent can talk about. The room's own
/// walls and every model that can provably never change are not objects - they are
/// drawn as <c>#</c>.
/// </summary>
public sealed class GameObject
{
    public required int Model { get; init; }

    /// <summary>The name commands use: "small", "big", "small2", "big2", or an item letter ("a", "B", "a1").</summary>
    public required string Id { get; init; }

    public required ObjectKind Kind { get; init; }

    public required ModelDef Def { get; init; }

    /// <summary>The fish's unit (move symbols), for fish only.</summary>
    public UnitDef? Unit { get; init; }

    public bool IsFish => Unit is not null;

    public bool MustLeave => Def.Goal is GoalKind.Out or GoalKind.Escape;

    public bool MustSurvive => Def.Goal is GoalKind.Escape or GoalKind.Alive;
}

/// <summary>One model's visible state: enough to say what changed between two moments.</summary>
public readonly record struct ModelSnap(short X, short Y, bool IsLeft, bool IsAlive, bool IsOut, bool IsLost);

/// <summary>The result of trying one move symbol.</summary>
public enum StepResult
{
    /// <summary>The move happened (a step, a push or a turn) and the room settled.</summary>
    Applied,
    /// <summary>Nothing moved: something in the way, or too heavy.</summary>
    Blocked,
    /// <summary>The symbol belongs to no fish of this level.</summary>
    UnknownSymbol,
    /// <summary>The fish that owns the symbol has left the room or is dead.</summary>
    FishGone,
}

/// <summary>
/// The playable game an agent sees: a <see cref="Room"/> from the solver's verified
/// engine, plus stable object labels and a record of the moves applied.
///
/// <para>The engine is <see cref="Room.ApplyMove"/> unchanged - one symbol, fully
/// settled - so a move string played here is exactly a <c>saved_moves</c> string:
/// it replays in the browser port and passes <c>ffsolve verify</c> (solver/docs/001,
/// root docs/021). A blocked move is never recorded, so the string stays valid.</para>
/// </summary>
public sealed class Game
{
    private readonly List<char> _moves = [];
    private readonly Dictionary<string, GameObject> _byId = new(StringComparer.Ordinal);
    private readonly GameObject?[] _byModel;

    public Game(LevelJson json)
    {
        Json = json;
        Level = Level.Build(json);
        Room = new Room(Level);
        _byModel = new GameObject?[Level.ModelCount];

        var mutable = new HashSet<int>(Level.MutableModels);
        var objects = new List<GameObject>();
        int light = 0, heavy = 0;
        for (int i = 0; i < Level.ModelCount; i++)
        {
            ModelDef def = Level.Models[i];
            UnitDef? unit = null;
            foreach (UnitDef u in Level.Units)
            {
                if (u.Model == i)
                {
                    unit = u;
                }
            }

            GameObject? obj;
            if (unit is UnitDef fish)
            {
                obj = new GameObject { Model = i, Id = FishId(def.Kind), Kind = FishKind(def.Kind), Def = def, Unit = fish };
            }
            else if (!mutable.Contains(i))
            {
                obj = null; // scenery: drawn as wall
            }
            else if (def.OutDir != Dir.No)
            {
                obj = new GameObject { Model = i, Id = "plug", Kind = ObjectKind.Plug, Def = def };
            }
            else if (def.Weight == Weight.Light)
            {
                obj = new GameObject { Model = i, Id = ItemId('a', light++), Kind = ObjectKind.Light, Def = def };
            }
            else
            {
                // Heavy, or a fixed model that is mutable only because it has a goal to leave by.
                obj = new GameObject { Model = i, Id = ItemId('A', heavy++), Kind = ObjectKind.Heavy, Def = def };
            }

            if (obj is not null)
            {
                if (!_byId.TryAdd(obj.Id, obj))
                {
                    throw new InvalidDataException($"{Level.Name}: duplicate object id {obj.Id}");
                }

                objects.Add(obj);
                _byModel[i] = obj;
            }
        }

        Fish = objects.Where(o => o.IsFish).ToArray();
        Objects = [.. Fish, .. objects.Where(o => !o.IsFish)];
        SingleCharMap = objects.All(o => o.IsFish || o.Kind == ObjectKind.Plug || o.Id.Length == 1);
    }

    public LevelJson Json { get; }

    public Level Level { get; }

    public Room Room { get; }

    /// <summary>Every labelled object, fish first in declaration order, then items.</summary>
    public IReadOnlyList<GameObject> Objects { get; }

    public IReadOnlyList<GameObject> Fish { get; }

    /// <summary>Whether every object fits one map character (otherwise the map uses two per cell).</summary>
    public bool SingleCharMap { get; }

    /// <summary>The moves applied since the last reset - a valid <c>saved_moves</c> string.</summary>
    public string Moves => new(_moves.ToArray());

    public int MoveCount => _moves.Count;

    public GameObject? ObjectAt(int model) => model >= 0 && model < _byModel.Length ? _byModel[model] : null;

    /// <summary>Finds an object by id. Fish also answer to "s"/"b" and any letter case; items are case-sensitive (a ≠ A).</summary>
    public GameObject? Find(string id)
    {
        if (_byId.TryGetValue(id, out GameObject? obj))
        {
            return obj;
        }

        string lower = id.ToLowerInvariant();
        string? alias = lower switch
        {
            "small" or "s" or "small_fish" or "smallfish" or "fish_small" => "small",
            "big" or "b" or "big_fish" or "bigfish" or "fish_big" => "big",
            "small2" => "small2",
            "big2" => "big2",
            _ => null,
        };

        return alias is not null && _byId.TryGetValue(alias, out obj) ? obj : null;
    }

    public ref readonly ModelState State(GameObject obj) => ref Room.State(obj.Model);

    public void Reset()
    {
        Room.Reset();
        _moves.Clear();
    }

    /// <summary>Resets and replays a move string; throws if any symbol fails (a corrupted session).</summary>
    public void ReplayFromStart(string moves)
    {
        Reset();
        for (int i = 0; i < moves.Length; i++)
        {
            StepResult result = Step(moves[i]);
            if (result != StepResult.Applied)
            {
                throw new InvalidDataException($"replay failed at move {i} ('{moves[i]}'): {result}");
            }
        }
    }

    /// <summary>Applies one move symbol. Only an applied move is recorded.</summary>
    public StepResult Step(char symbol)
    {
        GameObject? fish = FishForSymbol(symbol);
        if (fish is null)
        {
            return StepResult.UnknownSymbol;
        }

        ref readonly ModelState s = ref Room.State(fish.Model);
        if (!s.IsAlive || s.IsLost)
        {
            return StepResult.FishGone;
        }

        if (!Room.ApplyMove(symbol))
        {
            return StepResult.Blocked;
        }

        _moves.Add(symbol);
        return StepResult.Applied;
    }

    public GameObject? FishForSymbol(char symbol)
    {
        foreach (GameObject fish in Fish)
        {
            UnitDef u = fish.Unit!.Value;
            if (symbol == u.Up || symbol == u.Down || symbol == u.Left || symbol == u.Right)
            {
                return fish;
            }
        }

        return null;
    }

    public static char Symbol(GameObject fish, Dir dir)
    {
        UnitDef u = fish.Unit ?? throw new ArgumentException($"{fish.Id} is not a fish");
        return dir switch
        {
            Dir.Up => u.Up,
            Dir.Down => u.Down,
            Dir.Left => u.Left,
            Dir.Right => u.Right,
            _ => throw new ArgumentOutOfRangeException(nameof(dir)),
        };
    }

    public static Dir DirOf(GameObject fish, char symbol)
    {
        UnitDef u = fish.Unit!.Value;
        if (symbol == u.Up) return Dir.Up;
        if (symbol == u.Down) return Dir.Down;
        if (symbol == u.Left) return Dir.Left;
        if (symbol == u.Right) return Dir.Right;
        return Dir.No;
    }

    // ------------------------------------------------------------ outcome --

    public bool IsSolved => Room.IsSolved();

    /// <summary>A goal can never be met again (a fish that had to survive died).</summary>
    public bool IsLost => !Room.IsSolvable();

    /// <summary>Not solved, not lost, but no fish can ever move again (e.g. both left with an item still inside).</summary>
    public bool IsStalled => !IsSolved && !IsLost && Room.CannotMove();

    public bool IsInRoom(GameObject obj)
    {
        ref readonly ModelState s = ref Room.State(obj.Model);
        return !s.IsOut && !s.IsLost;
    }

    // ---------------------------------------------------------- snapshots --

    public ModelSnap[] Snapshot()
    {
        var snap = new ModelSnap[Level.ModelCount];
        for (int i = 0; i < snap.Length; i++)
        {
            ref readonly ModelState s = ref Room.State(i);
            snap[i] = new ModelSnap(s.X, s.Y, s.IsLeft, s.IsAlive, s.IsOut, s.IsLost);
        }

        return snap;
    }

    /// <summary>Objects directly on top of a fish (touching its upper edge) - what it is carrying.</summary>
    public List<GameObject> Carried(GameObject fish)
    {
        var result = new List<GameObject>();
        ref readonly ModelState s = ref Room.State(fish.Model);
        if (s.IsLost || s.IsOut)
        {
            return result;
        }

        Shape shape = fish.Def.Shape;
        for (int m = 0; m < shape.MarkCount; m++)
        {
            int x = s.X + shape.MarkX[m], y = s.Y + shape.MarkY[m] - 1;
            int above = Room.GetModel(x, y);
            if (above == Room.Empty || above == fish.Model || above == Level.BorderIndex)
            {
                continue;
            }

            GameObject? obj = ObjectAt(above);
            if (obj is not null && !result.Contains(obj))
            {
                result.Add(obj);
            }
        }

        return result;
    }

    // ------------------------------------------------------------- labels --

    private static string ItemId(char first, int index) =>
        index < 26 ? ((char)(first + index)).ToString() : $"{(char)(first + (index % 26))}{index / 26}";

    private static string FishId(string kind) => kind switch
    {
        "fish_small" => "small",
        "fish_big" => "big",
        _ when kind.StartsWith("fish_extra", StringComparison.Ordinal) => "small2",
        _ => "big2",
    };

    private static ObjectKind FishKind(string kind) => kind switch
    {
        "fish_small" => ObjectKind.SmallFish,
        "fish_big" => ObjectKind.BigFish,
        _ when kind.StartsWith("fish_extra", StringComparison.Ordinal) => ObjectKind.ExtraSmallFish,
        _ => ObjectKind.ExtraBigFish,
    };
}
