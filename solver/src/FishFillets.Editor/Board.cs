using System.Windows.Media;

namespace FishFillets.Editor;

/// <summary>
/// What <see cref="RoomView"/> draws: a grid and the models on it, already
/// resolved to absolute cells.
///
/// <para>The view used to be tied to <see cref="LevelDocument"/>. The live view
/// (<c>ffedit --watch</c>) draws a board that has no document behind it - a
/// <see cref="Physics.Level"/> plus positions streamed from the solver - so the
/// view now takes this small read-only shape instead, and each source turns
/// itself into it. Kept deliberately dumb (no physics, no editing): the view
/// only ever needs "which cells, what colour, which decorations".</para>
/// </summary>
internal interface IBoard
{
    int Width { get; }

    int Height { get; }

    /// <summary>
    /// The models in model-index order, so <see cref="RoomView.SelectedIndex"/>
    /// means the same thing here as in the source. Read once per render; a
    /// source may build a fresh list on every read.
    /// </summary>
    IReadOnlyList<BoardModel> BoardModels { get; }
}

/// <summary>How a model is drawn beyond its kind's colour.</summary>
[Flags]
internal enum BoardFlags
{
    None = 0,

    /// <summary>The room's own shape: drawn in the wall colour whatever its kind.</summary>
    Wall = 1,

    /// <summary>A fish that has died: drawn greyed out.</summary>
    Dead = 2,

    /// <summary>Cannot move in this search (frozen by the level reduction): drawn dimmed and hatched.</summary>
    Frozen = 4,

    /// <summary>A fish looking left: an eye on its left end.</summary>
    FacingLeft = 8,

    /// <summary>A fish looking right: an eye on its right end.</summary>
    FacingRight = 16,
}

/// <summary>One drawable model.</summary>
/// <param name="Kind">The level's kind string (<c>fish_small</c>, <c>item_light</c>, ...), which picks the colour.</param>
/// <param name="Flags">Decorations on top of the colour.</param>
/// <param name="Cells">The absolute cells it covers; cells outside the room are skipped when drawn.</param>
/// <param name="Picture">
/// The game's picture of the model in its current state, for the live view's
/// picture mode (<see cref="RoomView.ShowPictures"/>); null draws it as squares
/// in either mode. The editor never sets it.
/// </param>
/// <param name="At">The model's cell, where the picture's top-left goes.</param>
/// <param name="Uncovered">Absolute cells the picture does not show, drawn as squares on top of it; null for none.</param>
internal sealed record BoardModel(
    string Kind,
    BoardFlags Flags,
    IReadOnlyList<(int X, int Y)> Cells,
    ImageSource? Picture = null,
    (int X, int Y) At = default,
    IReadOnlyList<(int X, int Y)>? Uncovered = null);
