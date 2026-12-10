using System.Text;
using FishFillets.Physics;

namespace FishFillets.Harness;

/// <summary>
/// Text views of a <see cref="Game"/>, written for a language model rather than a person:
/// a coordinate-labelled ASCII map, one line per object with its numbers spelled out,
/// and plain-English diffs. The research behind the choices (text state beats
/// screenshots, explicit coordinates beat counting) is in solver/docs/038.
/// </summary>
public static class Renderer
{
    public const string Water = ".";
    public const string Wall = "#";

    // ---------------------------------------------------------------- map --

    /// <summary>
    /// The room as a grid, x across and y down, with axis labels. One character per
    /// cell, or two when some item id needs it (levels with more than 26 light or
    /// heavy items). <paramref name="marks"/> overlays '+' on those water cells
    /// (cell index y*W+x).
    /// </summary>
    public static string Map(Game game, ISet<int>? marks = null)
    {
        int w = game.Level.Width, h = game.Level.Height;
        int cw = game.SingleCharMap ? 1 : 2;
        var sb = new StringBuilder();

        // Column labels: a tens row and a units row.
        sb.Append("    ");
        for (int x = 0; x < w; x++)
        {
            string tens = x >= 10 ? ((x / 10) % 10).ToString() : " ";
            sb.Append(tens.PadRight(cw));
        }

        sb.AppendLine();
        sb.Append("    ");
        for (int x = 0; x < w; x++)
        {
            sb.Append((x % 10).ToString().PadRight(cw));
        }

        sb.AppendLine();

        for (int y = 0; y < h; y++)
        {
            sb.Append(y.ToString().PadLeft(2)).Append("  ");
            for (int x = 0; x < w; x++)
            {
                sb.Append(Cell(game, x, y, cw, marks));
            }

            sb.Append("  ").Append(y.ToString().PadLeft(2));
            sb.AppendLine();
        }

        return sb.ToString();
    }

    private static string Cell(Game game, int x, int y, int cw, ISet<int>? marks)
    {
        int model = game.Room.GetModel(x, y);
        if (model == Room.Empty)
        {
            bool marked = marks is not null && marks.Contains((y * game.Level.Width) + x);
            return Repeat(marked ? "+" : Water, cw);
        }

        GameObject? obj = game.ObjectAt(model);
        if (obj is null)
        {
            return Repeat(Wall, cw);
        }

        if (obj.IsFish)
        {
            ref readonly ModelState s = ref game.State(obj);
            return Repeat(s.IsAlive ? FishChar(obj, s.IsLeft).ToString() : "*", cw);
        }

        if (obj.Kind == ObjectKind.Plug)
        {
            return Repeat("%", cw);
        }

        return cw == 1 ? obj.Id : (obj.Id.Length == 1 ? obj.Id + obj.Id : obj.Id);
    }

    private static string Repeat(string s, int n) => n == 1 ? s : s + s;

    public static char FishChar(GameObject fish, bool isLeft) => fish.Kind switch
    {
        ObjectKind.SmallFish => isLeft ? '<' : '>',
        ObjectKind.BigFish => isLeft ? '{' : '}',
        ObjectKind.ExtraSmallFish => isLeft ? '(' : ')',
        _ => isLeft ? '[' : ']',
    };

    public static string Legend(Game game)
    {
        var sb = new StringBuilder("Legend: # wall/scenery   . water   ");
        foreach (GameObject fish in game.Fish)
        {
            sb.Append(FishChar(fish, true)).Append(FishChar(fish, false)).Append(' ').Append(fish.Id)
              .Append(" fish (points the way it faces)   ");
        }

        sb.Append(game.SingleCharMap
            ? "a-z light item   A-Z HEAVY steel item"
            : "aa/a1.. light item (cells show the id; one-letter ids doubled)   AA/A1.. HEAVY steel item");
        if (game.Objects.Any(o => o.Kind == ObjectKind.Plug))
        {
            sb.Append("   % exit plug");
        }

        sb.Append("   * dead fish");
        return sb.ToString();
    }

    // ------------------------------------------------------------ objects --

    public static string Header(Game game, string? levelName)
    {
        var sb = new StringBuilder();
        string name = levelName is null ? "(hidden)" : levelName;
        sb.Append($"Level {name}  {game.Level.Width}x{game.Level.Height}   moves so far: {game.MoveCount}   status: {Status(game)}");
        sb.AppendLine();
        sb.Append("Move symbols: ");
        sb.AppendJoin("   ", game.Fish.Select(f =>
            $"{f.Id} fish {f.Unit!.Value.Up}=up {f.Unit.Value.Down}=down {f.Unit.Value.Left}=left {f.Unit.Value.Right}=right"));
        sb.AppendLine();
        return sb.ToString();
    }

    public static string Status(Game game)
    {
        if (game.IsSolved) return "SOLVED";
        if (game.IsLost) return "LOST (a fish died - undo or restart)";
        if (game.IsStalled) return "STUCK (no fish can move any more - undo or restart)";
        return "playing";
    }

    public static string Objects(Game game)
    {
        var sb = new StringBuilder();
        sb.AppendLine("Fish:");
        foreach (GameObject fish in game.Fish)
        {
            ref readonly ModelState s = ref game.State(fish);
            sb.Append($"  {fish.Id,-6} {FishChar(fish, true)}{FishChar(fish, false)}  {Size(fish)}  ");
            if (s.IsOut || s.IsLost)
            {
                sb.Append(s.IsOut ? "has LEFT the room" : "gone");
            }
            else
            {
                sb.Append($"at ({s.X},{s.Y}) facing {(s.IsLeft ? "left" : "right")}");
                if (!s.IsAlive)
                {
                    sb.Append("  DEAD");
                }
            }

            sb.Append(fish.Def.Power >= Weight.Heavy ? "  | pushes light AND heavy items" : "  | pushes light items only");
            sb.Append("  | goal: ").Append(GoalText(fish));
            if (game.IsInRoom(fish) && s.IsAlive)
            {
                List<GameObject> carried = game.Carried(fish);
                if (carried.Count > 0)
                {
                    sb.Append("  | carrying: ").AppendJoin(", ", carried.Select(c => c.Id));
                }
            }

            sb.AppendLine();
        }

        var items = game.Objects.Where(o => !o.IsFish).ToList();
        if (items.Count > 0)
        {
            sb.AppendLine("Items (position = top-left of the item's bounding box):");
            foreach (GameObject item in items)
            {
                ref readonly ModelState s = ref game.State(item);
                string weight = item.Kind switch
                {
                    ObjectKind.Light => "light",
                    ObjectKind.Plug => "plug ",
                    _ => "HEAVY",
                };
                sb.Append($"  {item.Id,-3} {weight}  {Size(item)}  ");
                sb.Append(s.IsOut || s.IsLost ? "has LEFT the room" : $"at ({s.X},{s.Y})");
                if (item.MustLeave)
                {
                    sb.Append("  | goal: must LEAVE the room");
                }

                if (item.Kind == ObjectKind.Plug && s.OutCapacity > 0)
                {
                    sb.Append($"  | a fish swimming {s.OutDir.ToString().ToLowerInvariant()} into it leaves the room through it ({s.OutCapacity} more)");
                }

                sb.AppendLine();
            }
        }

        return sb.ToString();
    }

    public static string GoalText(GameObject obj) => obj.Def.Goal switch
    {
        GoalKind.Escape => "leave the room alive",
        GoalKind.Out => "leave the room",
        GoalKind.Alive => "stay alive (need not leave)",
        _ => "none",
    };

    public static string Size(GameObject obj) => $"{obj.Def.Shape.W}x{obj.Def.Shape.H}";

    /// <summary>What every goal still needs, in one line.</summary>
    public static string GoalSummary(Game game)
    {
        var open = new List<string>();
        foreach (GameObject obj in game.Objects)
        {
            ref readonly ModelState s = ref game.State(obj);
            switch (obj.Def.Goal)
            {
                case GoalKind.Escape when !s.IsOut:
                    open.Add($"{obj.Id} must swim out");
                    break;
                case GoalKind.Out when !s.IsOut:
                    open.Add($"{obj.Id} must leave the room");
                    break;
                case GoalKind.Alive when !s.IsAlive:
                    open.Add($"{obj.Id} is dead");
                    break;
            }
        }

        return open.Count == 0 ? "all goals met" : "still to do: " + string.Join("; ", open);
    }

    /// <summary>The full picture: header, map, legend, objects, goals.</summary>
    public static string FullState(Game game, string? levelName, bool map = true, bool objects = true)
    {
        var sb = new StringBuilder();
        sb.Append(Header(game, levelName));
        if (map)
        {
            sb.Append(Map(game));
            sb.AppendLine(Legend(game));
        }

        if (objects)
        {
            sb.Append(Objects(game));
        }

        sb.AppendLine("Goals: " + GoalSummary(game));
        return sb.ToString();
    }

    // -------------------------------------------------------------- diffs --

    /// <summary>
    /// What changed between two snapshots, one line per object. Item lines say how far
    /// an item fell when its net move was downward and the fish did not push it down.
    /// </summary>
    public static List<string> Diff(Game game, ModelSnap[] before, ModelSnap[] after)
    {
        var lines = new List<string>();
        foreach (GameObject obj in game.Objects)
        {
            ModelSnap a = before[obj.Model], b = after[obj.Model];
            if (a == b)
            {
                continue;
            }

            if (b.IsOut && !a.IsOut)
            {
                lines.Add($"{obj.Id} LEFT the room");
                continue;
            }

            if (b.IsLost && !a.IsLost)
            {
                lines.Add($"{obj.Id} is gone");
                continue;
            }

            var parts = new List<string>();
            if (a.X != b.X || a.Y != b.Y)
            {
                parts.Add($"({a.X},{a.Y}) -> ({b.X},{b.Y})");
            }

            if (obj.IsFish && a.IsLeft != b.IsLeft)
            {
                parts.Add($"now facing {(b.IsLeft ? "left" : "right")}");
            }

            if (a.IsAlive && !b.IsAlive)
            {
                parts.Add("DIED");
            }

            if (parts.Count > 0)
            {
                lines.Add($"{obj.Id}: {string.Join(", ", parts)}");
            }
        }

        return lines;
    }
}
