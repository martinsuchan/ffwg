using FishFillets.Physics;

namespace FishFillets.Harness;

/// <summary>
/// Breadth-first routing of one fish through the room <b>without disturbing anything</b>:
/// every step must leave every other model exactly where it was (no push, no fall, no
/// death). This is the harness's "Navigator" (Claude Plays Pokémon) / <c>shortest_path</c>
/// (Baba is Agent): it removes cell counting, the thing models get wrong most.
///
/// <para>It is exact, not a geometric approximation: each step is played by
/// <see cref="Room.ApplyMove"/> and accepted only if the rest of the state key is
/// byte-identical afterwards. A step that would let something on the fish's back fall,
/// or that would carry the fish out through the border, is therefore never an inner
/// step - an exit is a terminal node of its own (<see cref="Exits"/>).</para>
///
/// <para>Because only the fish differs between reached states, each one is the
/// starting key with the fish's five bytes patched, so a node costs no snapshot.</para>
/// </summary>
internal sealed class Router
{
    private readonly Game _game;
    private readonly Room _room;
    private readonly int[] _mutable;
    private readonly byte[] _key0;
    private readonly byte[] _scratch;
    private readonly byte[] _probe;
    private readonly int _slot;
    private readonly int _width;
    private readonly int[] _from;
    private readonly char[] _via;
    private readonly int[] _dist;
    private readonly List<int> _order = [];
    private readonly List<(int Placement, char Symbol)> _exits = [];

    public const int Unreached = -1;

    public Router(Game game, GameObject fish)
    {
        if (!fish.IsFish)
        {
            throw new ArgumentException($"{fish.Id} is not a fish");
        }

        _game = game;
        _room = game.Room;
        Fish = fish;
        _mutable = game.Level.MutableModels;
        _slot = Array.IndexOf(_mutable, fish.Model);
        _width = game.Level.Width;
        _key0 = new byte[_room.StateKeySize];
        _scratch = new byte[_key0.Length];
        _probe = new byte[_key0.Length];
        _room.WriteStateKey(_key0);

        int placements = game.Level.Width * game.Level.Height * 2;
        _from = new int[placements];
        _via = new char[placements];
        _dist = new int[placements];
        Array.Fill(_dist, Unreached);
    }

    public GameObject Fish { get; }

    /// <summary>Reached placements in BFS order (nearest first), the start included.</summary>
    public IReadOnlyList<int> Order => _order;

    /// <summary>Steps that carry the fish out of the room from a reached placement, with the symbol.</summary>
    public IReadOnlyList<(int Placement, char Symbol)> Exits => _exits;

    public int Distance(int placement) => _dist[placement];

    public int Placement(int x, int y, bool isLeft) => (((y * _width) + x) * 2) + (isLeft ? 0 : 1);

    public (int X, int Y, bool IsLeft) Decode(int placement) =>
        ((placement / 2) % _width, (placement / 2) / _width, placement % 2 == 0);

    /// <summary>
    /// Floods every placement reachable without disturbing anything. The room is left
    /// exactly as it was found (restored from a full snapshot).
    /// </summary>
    public void Run()
    {
        ref readonly ModelState s = ref _room.State(Fish.Model);
        if (_slot < 0 || !s.IsAlive || s.IsLost || s.IsOut)
        {
            return;
        }

        RoomSnapshot saved = _room.Capture();
        try
        {
            int start = Placement(s.X, s.Y, s.IsLeft);
            _dist[start] = 0;
            _from[start] = -1;
            _order.Add(start);

            UnitDef unit = Fish.Unit!.Value;
            ReadOnlySpan<char> symbols = [unit.Up, unit.Down, unit.Left, unit.Right];
            for (int head = 0; head < _order.Count; head++)
            {
                int node = _order[head];
                foreach (char symbol in symbols)
                {
                    LoadPlacement(node);
                    if (!_room.ApplyMove(symbol))
                    {
                        continue;
                    }

                    _room.WriteStateKey(_probe);
                    if (!OthersUnchanged(_probe))
                    {
                        continue;
                    }

                    ref readonly ModelState n = ref _room.State(Fish.Model);
                    if (!n.IsAlive)
                    {
                        continue;
                    }

                    if (n.IsOut || n.IsLost)
                    {
                        _exits.Add((node, symbol));
                        continue;
                    }

                    int next = Placement(n.X, n.Y, n.IsLeft);
                    if (_dist[next] != Unreached)
                    {
                        continue;
                    }

                    _dist[next] = _dist[node] + 1;
                    _from[next] = node;
                    _via[next] = symbol;
                    _order.Add(next);
                }
            }
        }
        finally
        {
            _room.RestoreFrom(saved);
        }
    }

    /// <summary>The move symbols from the start to a reached placement.</summary>
    public string PathTo(int placement)
    {
        if (_dist[placement] == Unreached)
        {
            throw new InvalidOperationException("placement not reached");
        }

        var symbols = new List<char>();
        for (int p = placement; _from[p] != -1; p = _from[p])
        {
            symbols.Add(_via[p]);
        }

        symbols.Reverse();
        return new string([.. symbols]);
    }

    /// <summary>Puts the room into the state "everything as at the start, the fish at this placement".</summary>
    public void LoadPlacement(int placement)
    {
        _key0.CopyTo(_scratch, 0);
        (int x, int y, bool isLeft) = Decode(placement);
        int offset = _slot * 5;
        _scratch[offset] = (byte)x;
        _scratch[offset + 1] = (byte)(x >> 8);
        _scratch[offset + 2] = (byte)y;
        _scratch[offset + 3] = (byte)(y >> 8);
        _scratch[offset + 4] = (byte)((_scratch[offset + 4] & ~1) | (isLeft ? 1 : 0));
        _room.RestoreFromKey(_scratch);
    }

    private bool OthersUnchanged(ReadOnlySpan<byte> key)
    {
        int offset = _slot * 5;
        return key[..offset].SequenceEqual(_key0.AsSpan(0, offset))
               && key[(offset + 5)..].SequenceEqual(_key0.AsSpan(offset + 5));
    }

    /// <summary>Cell indices (y*W+x) of every reached anchor - for the "reach" overlay.</summary>
    public HashSet<int> ReachedAnchors()
    {
        var cells = new HashSet<int>();
        foreach (int p in _order)
        {
            cells.Add(p / 2);
        }

        return cells;
    }
}
