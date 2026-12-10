using System.Windows.Media.Imaging;

using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Editor;

/// <summary>
/// One search node's board for the live view: the level's shapes placed at
/// the positions a solver snapshot reports (<see cref="SolveNode.Models"/>).
///
/// <para>Built once per displayed tick and then immutable, so the view can read
/// it on any render without locking. Models that are out or lost are left off
/// (their coordinates mean nothing); the border pseudo-model is skipped. That
/// is also why <see cref="BoardModels"/> is not index-aligned with the level -
/// the live view never selects, so nothing needs it to be.</para>
/// </summary>
internal sealed class LiveBoard : IBoard
{
    private readonly int[] _occupant;

    /// <param name="level">The level being solved.</param>
    /// <param name="node">The node to show.</param>
    /// <param name="mobile">
    /// The models the search can move, from <c>hello</c>; everything else that
    /// is not obviously fixed is drawn as frozen. Null means "all of them".
    /// </param>
    /// <param name="pictures">
    /// The level's pictures, to attach each model's current one (the rest or
    /// skeleton frame of its facing, for a fish); null attaches none.
    /// </param>
    public LiveBoard(Level level, SolveNode node, IReadOnlySet<int>? mobile, LevelPictures? pictures = null)
    {
        Width = level.Width;
        Height = level.Height;
        _occupant = new int[Width * Height];

        int wall = Array.FindIndex(level.Models, m => m.Kind == "item_fixed");
        int count = Math.Min(level.ModelCount, node.Models.Count);
        var models = new List<BoardModel>(count);

        for (int i = 0; i < count; i++)
        {
            ModelDef def = level.Models[i];
            ModelPosition position = node.Models[i];
            if (position.Out || position.Lost)
            {
                continue;
            }

            BoardFlags flags = BoardFlags.None;
            if (i == wall)
            {
                flags |= BoardFlags.Wall;
            }
            else if (mobile is not null && !mobile.Contains(i) && def.Kind != "item_fixed")
            {
                // item_fixed scenery is immobile by kind and already wears the
                // wall colour; hatching it too would only add noise. The ones
                // worth seeing are the items the reduction proved immobile.
                flags |= BoardFlags.Frozen;
            }

            if (def.IsAlive)
            {
                flags |= position.Alive ? BoardFlags.None : BoardFlags.Dead;
                flags |= position.Left ? BoardFlags.FacingLeft : BoardFlags.FacingRight;
            }

            // Facing is part of the occupant too: a fish that only turned
            // around is a different state, and should be outlined as one.
            int occupant = ((i + 1) << 1) | (def.IsAlive && position.Left ? 1 : 0);
            var cells = new (int X, int Y)[def.Shape.MarkCount];
            for (int k = 0; k < cells.Length; k++)
            {
                int x = position.X + def.Shape.MarkX[k], y = position.Y + def.Shape.MarkY[k];
                cells[k] = (x, y);
                if ((uint)x < (uint)Width && (uint)y < (uint)Height)
                {
                    _occupant[(y * Width) + x] = occupant;
                }
            }

            ModelPictures? art = pictures?.For(i);
            BitmapSource? picture = art?.Pick(!def.IsAlive || position.Alive, position.Left);
            (int X, int Y)[]? uncovered = art is null || art.Uncovered.Count == 0
                ? null
                : [.. art.Uncovered.Select(c => (position.X + c.X, position.Y + c.Y))];
            models.Add(new BoardModel(def.Kind, flags, cells, picture, (position.X, position.Y), uncovered));
        }

        BoardModels = models;
    }

    public int Width { get; }

    public int Height { get; }

    public IReadOnlyList<BoardModel> BoardModels { get; }

    /// <summary>
    /// The cells whose occupant (which model and facing, or none) differs between
    /// <paramref name="previous"/> and this board - what moved since the last
    /// tick. Empty when there is no previous board of the same size.
    /// </summary>
    public HashSet<(int X, int Y)> ChangedSince(LiveBoard? previous)
    {
        var changed = new HashSet<(int X, int Y)>();
        if (previous is null || previous.Width != Width || previous.Height != Height)
        {
            return changed;
        }

        for (int i = 0; i < _occupant.Length; i++)
        {
            if (_occupant[i] != previous._occupant[i])
            {
                changed.Add((i % Width, i / Width));
            }
        }

        return changed;
    }
}
