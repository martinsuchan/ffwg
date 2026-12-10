using System.Text;

using FishFillets.Physics;

namespace FishFillets.Search;

/// <summary>
/// One state key per prefix of a solution, for lining two solutions up by the states
/// they pass through (<see cref="SolutionSmoother"/>, <see cref="SolutionDiff"/>).
///
/// The keys are <see cref="Room.WriteStateKey(Span{byte})"/> with identical items
/// merged (<see cref="ItemSymmetry"/>, docs/022): the 5-byte fields of a class of
/// identical items are sorted within its slots, so a state in which two of them traded
/// places counts as the same state. The physics cannot tell such states apart (checked
/// by SymmetrySound), so one stands in for the other - as in the A* search. Unlike the
/// web compare view's fingerprint the key keeps facing (and Busy / plug capacity).
/// </summary>
internal sealed class SolutionTrace
{
    private const int F = 5;

    private readonly byte[] _keyBuf;
    private readonly byte[] _fieldBuf = new byte[F];
    private readonly int[][] _classes;

    public SolutionTrace(Level level)
    {
        Room = new Room(level);
        _keyBuf = new byte[Room.StateKeySize];
        _classes = ItemSymmetry.Classes(level, level.MutableModels);
    }

    /// <summary>The room the keys are read from; callers may move it and read <see cref="Key"/> again.</summary>
    public Room Room { get; }

    /// <summary>True when <paramref name="moves"/> solves the level (replays from the start; leaves the room moved).</summary>
    public bool Solves(string moves) => SolutionValidator.Validate(Room, moves) is { Solved: true };

    /// <summary>The twin-canonical key of <see cref="Room"/>'s current (settled) state.</summary>
    public string Key()
    {
        Room.WriteStateKey(_keyBuf);
        foreach (int[] members in _classes)
        {
            Canonicalize(members);
        }

        return Encoding.Latin1.GetString(_keyBuf);
    }

    /// <summary>
    /// Replays <paramref name="moves"/> from the start: keys[i] = the state before move
    /// i (so after move i-1), keys[n] = the final state. Throws on an impossible move.
    /// </summary>
    public string[] Trace(string moves)
    {
        var keys = new string[moves.Length + 1];
        Room.Reset();
        keys[0] = Key();
        for (int i = 0; i < moves.Length; i++)
        {
            if (!Room.ApplyMove(moves[i]))
            {
                throw new InvalidOperationException($"move {i} ('{moves[i]}') is not possible");
            }

            keys[i + 1] = Key();
        }

        return keys;
    }

    /// <summary>Sorts the 5-byte key fields of one class of identical items into its slots.</summary>
    private void Canonicalize(int[] members)
    {
        Span<byte> key = _keyBuf;
        // Insertion sort: classes are small, and usually already in order.
        for (int i = 1; i < members.Length; i++)
        {
            key.Slice(members[i] * F, F).CopyTo(_fieldBuf);
            ReadOnlySpan<byte> v = _fieldBuf;
            int j = i - 1;
            while (j >= 0 && key.Slice(members[j] * F, F).SequenceCompareTo(v) > 0)
            {
                key.Slice(members[j] * F, F).CopyTo(key.Slice(members[j + 1] * F, F));
                j--;
            }

            v.CopyTo(key.Slice(members[j + 1] * F, F));
        }
    }
}
