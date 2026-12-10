using System.Text;

namespace FishFillets.Physics;

/// <summary>
/// A hand-drawn level in ASCII (<c>*.lvl</c>): the format of the solver's micro levels
/// (<c>tests/.../Micro/Levels</c>) and of the item scenarios (<c>solver/scenarios</c>,
/// solver/docs/039), which <c>ffgame</c> also plays.
///
/// <code>
/// # expect: 4                  any "# key: value" line is a header (see Headers)
/// # why:    free text
/// # s: fish_small &gt; goal_alive  a one-character key is a legend entry: char, kind,
/// # A: item_light goal_out        facing (&lt; or &gt;), goal
/// XXXXXXXXXX
/// X........X
/// X.sssA....
/// XXXXXXXXXX
/// </code>
///
/// <para>'X' is the room's wall (one item_fixed model, index 0), '.' is water, and
/// every legend character is one model whose shape is all the cells drawn with it.
/// Models are numbered wall first, then in legend order. Fish default to goal_escape
/// and everything else to no goal; facing defaults to left. Header lines must come
/// before the map; a '#' line without a colon is a plain comment.</para>
/// </summary>
public static class LvlFormat
{
    /// <summary>Reads a <c>.lvl</c> file; the level is named after the file.</summary>
    public static LvlFile LoadFile(string path) =>
        Parse(Path.GetFileNameWithoutExtension(path), File.ReadAllText(path));

    /// <exception cref="InvalidDataException">If the text is not a well-formed level.</exception>
    public static LvlFile Parse(string name, string text)
    {
        var legend = new List<(char Key, string Kind, bool IsLeft, string Goal)>();
        var headers = new List<KeyValuePair<string, string>>();
        var map = new List<string>();
        bool mapEnded = false;

        foreach (string raw in text.Replace("\r\n", "\n").TrimStart('﻿').Split('\n'))
        {
            string line = raw.TrimEnd();
            if (line.StartsWith('#'))
            {
                if (map.Count > 0)
                {
                    throw Error(name, "header line after the map");
                }

                string body = line[1..].Trim();
                int colon = body.IndexOf(':');
                if (colon <= 0)
                {
                    continue; // plain comment
                }

                string key = body[..colon].Trim();
                string value = body[(colon + 1)..].Trim();
                if (key.Length == 1)
                {
                    legend.Add(ParseLegend(name, key[0], value));
                }
                else
                {
                    headers.Add(new KeyValuePair<string, string>(key, value));
                }

                continue;
            }

            if (line.Length == 0)
            {
                mapEnded |= map.Count > 0;
                continue;
            }

            if (mapEnded)
            {
                throw Error(name, "blank line inside the map");
            }

            map.Add(line);
        }

        if (map.Count == 0)
        {
            throw Error(name, "no map");
        }

        int width = map.Max(l => l.Length);
        int height = map.Count;

        var cells = new Dictionary<char, List<(int X, int Y)>>();
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < map[y].Length; x++)
            {
                char c = map[y][x];
                if (c == '.')
                {
                    continue;
                }

                if (c != 'X' && !legend.Any(l => l.Key == c))
                {
                    throw Error(name, $"map character '{c}' at ({x},{y}) is not in the legend");
                }

                if (!cells.TryGetValue(c, out List<(int, int)>? list))
                {
                    cells[c] = list = [];
                }

                list.Add((x, y));
            }
        }

        var models = new List<ModelJson>();
        if (cells.TryGetValue('X', out List<(int X, int Y)>? walls))
        {
            models.Add(Model("item_fixed", walls, isLeft: true, goal: "goal_no"));
        }

        foreach ((char key, string kind, bool isLeft, string goal) in legend)
        {
            if (!cells.TryGetValue(key, out List<(int X, int Y)>? modelCells))
            {
                throw Error(name, $"legend character '{key}' does not appear in the map");
            }

            models.Add(Model(kind, modelCells, isLeft, goal));
        }

        return new LvlFile(name, new LevelJson { Name = name, Width = width, Height = height, Models = models }, headers);
    }

    /// <summary>The error every format problem raises, prefixed with the file's name.</summary>
    public static InvalidDataException Error(string name, string message) => new($"{name}.lvl: {message}");

    private static (char, string, bool, string) ParseLegend(string name, char key, string value)
    {
        if (key is 'X' or '.')
        {
            throw Error(name, $"'{key}' is reserved and cannot be a legend key");
        }

        string[] tokens = value.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (tokens.Length == 0)
        {
            throw Error(name, $"legend '{key}' has no kind");
        }

        string kind = tokens[0];
        bool isFish = kind.StartsWith("fish_", StringComparison.Ordinal);
        bool isLeft = true;
        string goal = isFish ? "goal_escape" : "goal_no";

        foreach (string token in tokens.Skip(1))
        {
            switch (token)
            {
                case "<": isLeft = true; break;
                case ">": isLeft = false; break;
                case "goal_escape" or "goal_out" or "goal_alive" or "goal_no": goal = token; break;
                default: throw Error(name, $"legend '{key}': unknown token '{token}'");
            }
        }

        return (key, kind, isLeft, goal);
    }

    private static ModelJson Model(string kind, List<(int X, int Y)> cells, bool isLeft, string goal)
    {
        int minX = cells.Min(c => c.X), minY = cells.Min(c => c.Y);
        int maxX = cells.Max(c => c.X), maxY = cells.Max(c => c.Y);
        var occupied = cells.ToHashSet();

        var shape = new StringBuilder();
        for (int y = minY; y <= maxY; y++)
        {
            for (int x = minX; x <= maxX; x++)
            {
                shape.Append(occupied.Contains((x, y)) ? 'X' : '.');
            }

            shape.Append('\n');
        }

        return new ModelJson
        {
            Kind = kind,
            X = minX,
            Y = minY,
            Shape = shape.ToString(),
            Goal = goal,
            IsLeft = isLeft,
        };
    }
}

/// <summary>A parsed <c>.lvl</c>: the level, plus its header lines in file order.</summary>
public sealed class LvlFile(string name, LevelJson json, IReadOnlyList<KeyValuePair<string, string>> headers)
{
    public string Name { get; } = name;

    public LevelJson Json { get; } = json;

    /// <summary>Every "# key: value" header that is not a legend entry, in file order (keys may repeat).</summary>
    public IReadOnlyList<KeyValuePair<string, string>> Headers { get; } = headers;

    /// <summary>The first value of <paramref name="key"/>, or null.</summary>
    public string? Header(string key) => Headers.FirstOrDefault(h => h.Key == key).Value;

    /// <summary>Every value of <paramref name="key"/>, in file order.</summary>
    public IEnumerable<string> All(string key) => Headers.Where(h => h.Key == key).Select(h => h.Value);

    /// <summary>The <c>expect</c> header as a move count: the proven optimum; null if absent or "none".</summary>
    public int? Expect => int.TryParse(Header("expect"), out int n) ? n : null;
}
