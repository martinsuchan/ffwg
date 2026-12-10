using System.Globalization;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace FishFillets.Editor;

/// <summary>
/// Draws the room grid and turns mouse positions into cells.
///
/// Custom-drawn rather than a Canvas of Rectangles: a room is up to 57x40 cells
/// with a thousand-cell wall shape, and one OnRender pass over the models is both
/// faster and far less code than keeping a few thousand elements in sync with an
/// edit (or, in the live view, with a new board every second).
///
/// <para>It draws any <see cref="IBoard"/>: the editor's
/// <see cref="LevelDocument"/>, or the live view's <see cref="LiveBoard"/>.
/// The decorations only the live view uses (dimmed frozen and dead models,
/// facing eyes, the changed-cell outline) are driven by flags and
/// <see cref="Highlight"/>, which a document never sets, so the editor draws
/// exactly as it always did.</para>
///
/// <para>Picture mode (<see cref="ShowPictures"/>, live view only) draws the
/// game's own art instead of squares: <see cref="BackgroundPicture"/>, then each
/// model's <see cref="BoardModel.Picture"/> with its top-left at the model's
/// cell, both scaled by <c>CellSize / PictureCell</c> - the same cell size and
/// origin as the squares, so the overlays line up. A model without a picture
/// is still drawn as squares; frozen models get a translucent hatch on top.</para>
/// </summary>
internal sealed class RoomView : FrameworkElement
{
    private static readonly Color BackgroundColor = Color.FromRgb(24, 32, 48);
    private static readonly Brush Background = Frozen(new SolidColorBrush(BackgroundColor));
    private static readonly Brush WallBrush = Frozen(new SolidColorBrush(Color.FromRgb(70, 80, 96)));
    private static readonly Brush GridPen = Frozen(new SolidColorBrush(Color.FromRgb(38, 48, 66)));
    private static readonly Pen Grid = Frozen(new Pen(GridPen, 1));
    private static readonly Pen SelectionPen = Frozen(new Pen(new SolidColorBrush(Colors.White), 2));
    private static readonly Pen HighlightPen = Frozen(new Pen(new SolidColorBrush(Color.FromRgb(255, 236, 96)), 2));
    private static readonly Pen HatchPen = Frozen(new Pen(new SolidColorBrush(Color.FromArgb(150, 16, 20, 28)), 1.5));
    private static readonly Brush EyeBrush = Frozen(new SolidColorBrush(Color.FromRgb(16, 20, 28)));
    private static readonly Brush FrozenTint = Frozen(new SolidColorBrush(Color.FromArgb(96, 16, 20, 28)));
    private static readonly Pen FrozenHatchPen = Frozen(new Pen(new SolidColorBrush(Color.FromArgb(170, 220, 228, 240)), 1));

    /// <summary>One frozen brush per colour: a live board redraws every model every tick.</summary>
    private static readonly Dictionary<Color, Brush> BrushCache = [];

    private IBoard? _board;

    public RoomView()
    {
        // Pictures are drawn at the cell size, about 1-2x the art's own: Fant
        // resampling keeps the 15 px art smooth at those odd ratios, where
        // nearest-neighbour doubles every few pixel rows unevenly.
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
    }

    /// <summary>What to draw; null shows <see cref="EmptyHint"/>.</summary>
    public IBoard? Board
    {
        get => _board;
        set
        {
            _board = value;
            InvalidateVisual();
        }
    }

    /// <summary>The editor's view of <see cref="Board"/>: null when it is not a document.</summary>
    public LevelDocument? Document
    {
        get => _board as LevelDocument;
        set => Board = value;
    }

    public int SelectedIndex { get; set; } = -1;

    /// <summary>
    /// Cells to outline (the live view: cells whose occupant changed since the
    /// previous board). Null or empty draws nothing.
    /// </summary>
    public IReadOnlySet<(int X, int Y)>? Highlight { get; set; }

    /// <summary>
    /// Draw the game's pictures (<see cref="BackgroundPicture"/>,
    /// <see cref="BoardModel.Picture"/>) instead of coloured squares. Models
    /// without a picture are drawn as squares either way.
    /// </summary>
    public bool ShowPictures { get; set; }

    /// <summary>The room's picture for <see cref="ShowPictures"/>; its top-left is the room's.</summary>
    public ImageSource? BackgroundPicture { get; set; }

    /// <summary>Picture pixels per cell in the original art (legacy View::SCALE).</summary>
    public int PictureCell { get; set; } = 15;

    /// <summary>The text shown while there is no board.</summary>
    public string EmptyHint { get; set; } = "File > Open a level from solver/levels";

    /// <summary>Cell size in device pixels, recomputed to fit on every render.</summary>
    public double CellSize { get; private set; } = 12;

    public double OriginX { get; private set; }

    public double OriginY { get; private set; }

    /// <summary>Maps a mouse position to a grid cell, or (-1,-1) outside the room.</summary>
    public (int X, int Y) CellAt(Point point)
    {
        if (_board is null || CellSize <= 0)
        {
            return (-1, -1);
        }

        int x = (int)Math.Floor((point.X - OriginX) / CellSize);
        int y = (int)Math.Floor((point.Y - OriginY) / CellSize);
        return (uint)x < (uint)_board.Width && (uint)y < (uint)_board.Height ? (x, y) : (-1, -1);
    }

    protected override void OnRender(DrawingContext context)
    {
        context.DrawRectangle(Background, null, new Rect(RenderSize));

        IBoard? board = _board;
        if (board is null || board.Width == 0 || board.Height == 0)
        {
            DrawHint(context, EmptyHint);
            return;
        }

        CellSize = Math.Max(2, Math.Min(RenderSize.Width / board.Width, RenderSize.Height / board.Height));
        OriginX = (RenderSize.Width - (CellSize * board.Width)) / 2;
        OriginY = (RenderSize.Height - (CellSize * board.Height)) / 2;

        IReadOnlyList<BoardModel> models = board.BoardModels;
        if (ShowPictures)
        {
            DrawPictures(context, board, models);
        }
        else
        {
            DrawModels(context, board, models);
            DrawGrid(context, board);
        }

        DrawHighlight(context, board);
        DrawSelection(context, models);
    }

    private void DrawModels(DrawingContext context, IBoard board, IReadOnlyList<BoardModel> models)
    {
        foreach (BoardModel model in models)
        {
            DrawSquares(context, board, model, model.Cells);
            DrawEye(context, board, model);
        }
    }

    private void DrawSquares(DrawingContext context, IBoard board, BoardModel model, IReadOnlyList<(int X, int Y)> cells)
    {
        Brush brush = (model.Flags & BoardFlags.Wall) != 0 ? WallBrush : BrushFor(model.Kind, model.Flags);
        bool frozen = CellSize >= 6 && (model.Flags & (BoardFlags.Wall | BoardFlags.Frozen)) == BoardFlags.Frozen;

        foreach ((int cx, int cy) in cells)
        {
            if ((uint)cx >= (uint)board.Width || (uint)cy >= (uint)board.Height)
            {
                continue;
            }

            Rect cell = CellRect(cx, cy);
            context.DrawRectangle(brush, null, cell);
            if (frozen)
            {
                // One diagonal per cell: across a whole item they line up
                // into stripes, which reads as "scenery" at any zoom.
                context.DrawLine(HatchPen, cell.BottomLeft, cell.TopRight);
            }
        }
    }

    /// <summary>
    /// Picture mode: the background, then every model in model order (the
    /// game's draw order too), each picture at its natural size times
    /// <c>CellSize / PictureCell</c>, clipped to the room as the game's screen
    /// clips it. Frozen models get a light tint and hatch over their cells, so
    /// what the reduction ruled out stays visible.
    /// </summary>
    private void DrawPictures(DrawingContext context, IBoard board, IReadOnlyList<BoardModel> models)
    {
        double scale = CellSize / PictureCell;
        var room = new Rect(OriginX, OriginY, CellSize * board.Width, CellSize * board.Height);
        context.PushClip(new RectangleGeometry(room));

        if (BackgroundPicture is BitmapSource background)
        {
            context.DrawImage(background, new Rect(OriginX, OriginY, background.PixelWidth * scale, background.PixelHeight * scale));
        }

        foreach (BoardModel model in models)
        {
            if (model.Picture is not BitmapSource picture)
            {
                DrawSquares(context, board, model, model.Cells);
                DrawEye(context, board, model);
                continue;
            }

            context.DrawImage(picture, new Rect(
                OriginX + (model.At.X * CellSize), OriginY + (model.At.Y * CellSize),
                picture.PixelWidth * scale, picture.PixelHeight * scale));
            if (model.Uncovered is { } uncovered)
            {
                DrawSquares(context, board, model, uncovered);
            }
        }

        bool hatch = CellSize >= 6;
        foreach (BoardModel model in models)
        {
            if (model.Picture is null || (model.Flags & (BoardFlags.Wall | BoardFlags.Frozen)) != BoardFlags.Frozen)
            {
                continue;
            }

            foreach ((int cx, int cy) in model.Cells)
            {
                if ((uint)cx >= (uint)board.Width || (uint)cy >= (uint)board.Height)
                {
                    continue;
                }

                Rect cell = CellRect(cx, cy);
                context.DrawRectangle(FrozenTint, null, cell);
                if (hatch)
                {
                    context.DrawLine(FrozenHatchPen, cell.BottomLeft, cell.TopRight);
                }
            }
        }

        context.Pop();
    }

    /// <summary>
    /// A dot on the end of the fish it looks towards, in its top row. Which way
    /// a fish faces is part of the search state (turning is a move), so two
    /// boards that differ only in facing should look different.
    /// </summary>
    private void DrawEye(DrawingContext context, IBoard board, BoardModel model)
    {
        bool left = (model.Flags & BoardFlags.FacingLeft) != 0;
        if ((!left && (model.Flags & BoardFlags.FacingRight) == 0) || model.Cells.Count == 0 || CellSize < 6)
        {
            return;
        }

        (int X, int Y) eye = model.Cells[0];
        foreach ((int X, int Y) cell in model.Cells)
        {
            if (cell.Y < eye.Y || (cell.Y == eye.Y && (left ? cell.X < eye.X : cell.X > eye.X)))
            {
                eye = cell;
            }
        }

        if ((uint)eye.X >= (uint)board.Width || (uint)eye.Y >= (uint)board.Height)
        {
            return;
        }

        Rect rect = CellRect(eye.X, eye.Y);
        double radius = CellSize * 0.16;
        double x = left ? rect.Left + (CellSize * 0.32) : rect.Right - (CellSize * 0.32);
        context.DrawEllipse(EyeBrush, null, new Point(x, rect.Top + (CellSize * 0.42)), radius, radius);
    }

    private void DrawGrid(DrawingContext context, IBoard board)
    {
        if (CellSize < 8)
        {
            return; // too dense to be anything but noise
        }

        double right = OriginX + (CellSize * board.Width);
        double bottom = OriginY + (CellSize * board.Height);

        for (int x = 0; x <= board.Width; x++)
        {
            double px = OriginX + (x * CellSize);
            context.DrawLine(Grid, new Point(px, OriginY), new Point(px, bottom));
        }

        for (int y = 0; y <= board.Height; y++)
        {
            double py = OriginY + (y * CellSize);
            context.DrawLine(Grid, new Point(OriginX, py), new Point(right, py));
        }
    }

    private void DrawHighlight(DrawingContext context, IBoard board)
    {
        if (Highlight is null)
        {
            return;
        }

        foreach ((int x, int y) in Highlight)
        {
            if ((uint)x < (uint)board.Width && (uint)y < (uint)board.Height)
            {
                Rect cell = CellRect(x, y);
                cell.Inflate(-1, -1); // inside the cell, so neighbouring outlines stay distinct
                context.DrawRectangle(null, HighlightPen, cell);
            }
        }
    }

    private void DrawSelection(DrawingContext context, IReadOnlyList<BoardModel> models)
    {
        if (SelectedIndex < 0 || SelectedIndex >= models.Count)
        {
            return;
        }

        foreach ((int x, int y) in models[SelectedIndex].Cells)
        {
            context.DrawRectangle(null, SelectionPen, CellRect(x, y));
        }
    }

    private static void DrawHint(DrawingContext context, string text)
    {
        var formatted = new FormattedText(
            text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight,
            new Typeface("Segoe UI"), 16, Brushes.Gray, 1.0);
        context.DrawText(formatted, new Point(24, 24));
    }

    private Rect CellRect(int x, int y) =>
        new(OriginX + (x * CellSize), OriginY + (y * CellSize), CellSize, CellSize);

    /// <summary>
    /// The kind's colour, then the live view's states on top: a frozen model
    /// fades halfway into the background (it is scenery to this search), a dead
    /// fish turns grey.
    /// </summary>
    private static Brush BrushFor(string kind, BoardFlags flags)
    {
        Color color = ColorFor(kind);
        if ((flags & BoardFlags.Dead) != 0)
        {
            byte grey = (byte)((color.R * 0.3) + (color.G * 0.59) + (color.B * 0.11));
            color = Blend(Color.FromRgb(grey, grey, grey), BackgroundColor, 0.45);
        }
        else if ((flags & BoardFlags.Frozen) != 0)
        {
            color = Blend(color, BackgroundColor, 0.5);
        }

        if (!BrushCache.TryGetValue(color, out Brush? brush))
        {
            brush = Frozen(new SolidColorBrush(color));
            BrushCache[color] = brush;
        }

        return brush;
    }

    /// <summary>
    /// Colour by what the model does to the search, not by what it looks like in
    /// the game: fish first, then how heavy it is, since weight is what decides
    /// whether it can be pushed at all.
    /// </summary>
    private static Color ColorFor(string kind) => kind switch
    {
        "fish_small" => Color.FromRgb(255, 176, 76),
        "fish_big" => Color.FromRgb(120, 200, 255),
        "item_heavy" => Color.FromRgb(150, 96, 72),
        "item_light" => Color.FromRgb(206, 168, 110),
        "item_fixed" => Color.FromRgb(70, 80, 96),
        _ when kind.StartsWith("fish_", StringComparison.Ordinal) => Color.FromRgb(180, 255, 180),
        _ => Color.FromRgb(180, 120, 200),
    };

    private static Color Blend(Color color, Color toward, double amount) => Color.FromRgb(
        (byte)(color.R + ((toward.R - color.R) * amount)),
        (byte)(color.G + ((toward.G - color.G) * amount)),
        (byte)(color.B + ((toward.B - color.B) * amount)));

    private static T Frozen<T>(T freezable)
        where T : Freezable
    {
        freezable.Freeze();
        return freezable;
    }
}
