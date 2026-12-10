using System.IO;
using System.Text.Json;
using System.Windows.Media;
using System.Windows.Media.Imaging;

using FishFillets.Physics;

namespace FishFillets.Editor;

/// <summary>
/// The game's own pictures for one level, for the live view's picture mode:
/// the room background and a still per model, read from the level's entry in
/// <c>levels/images.json</c> (one file for every level, which
/// web/tools/export-levels.mjs writes next to the level files), with the PNGs
/// taken from <c>legacy/</c>.
///
/// <para>The export already resolved everything that needs game logic (which
/// anim and phase a model opens with, where a fish's rest and skeleton frames
/// are), so this only loads files. Every path in it is relative to
/// <c>legacy/</c>, found from the levels directory (<c>&lt;repo&gt;/solver/levels</c>
/// → <c>&lt;repo&gt;/legacy</c>). A model with no usable picture (none in the
/// picture file, or a file that would not load) gets no entry, and the view
/// draws it as a square.</para>
///
/// <para>A level hand-simplified in the editor has no entry of its own; it
/// borrows its <see cref="LevelJson.SourceLevel"/>'s, matching models that the
/// simplification left untouched (same kind, cell and shape). The wall keeps
/// its picture if the simplification only added cells to it (items frozen into
/// it); those cells are drawn as wall squares.</para>
/// </summary>
internal sealed class LevelPictures
{
    /// <summary>Decoded pictures by full path, shared by every level the process shows; null = would not load.</summary>
    private static readonly Dictionary<string, BitmapSource?> Cache = new(StringComparer.OrdinalIgnoreCase);

    private readonly ModelPictures?[] _models;

    private LevelPictures(BitmapSource? background, int cell, ModelPictures?[] models, string summary)
    {
        Background = background;
        Cell = cell;
        _models = models;
        Summary = summary;
    }

    /// <summary>The room picture, drawn with its top-left at the room's.</summary>
    public BitmapSource? Background { get; }

    /// <summary>Picture pixels per grid cell in the original art (15, legacy View::SCALE).</summary>
    public int Cell { get; }

    /// <summary>One line for the status bar: where the pictures came from and how many models have one.</summary>
    public string Summary { get; }

    /// <summary>The pictures of model <paramref name="index"/>, or null to draw it as a square.</summary>
    public ModelPictures? For(int index) => (uint)index < (uint)_models.Length ? _models[index] : null;

    /// <summary>The picture file every level's entry is in, in the levels directory.</summary>
    public const string FileName = "images.json";

    /// <summary>
    /// Loads the pictures for <paramref name="level"/>, or returns null with the
    /// reason in <paramref name="why"/> (no picture entry, no legacy folder,
    /// nothing loadable). Never throws for a missing or broken file.
    /// </summary>
    public static LevelPictures? TryLoad(string levelsDir, LevelJson level, out string why)
    {
        string legacy = Path.GetFullPath(Path.Combine(levelsDir, "..", "..", "legacy"));
        if (!Directory.Exists(legacy))
        {
            why = $"no legacy folder at {legacy}";
            return null;
        }

        string file = Path.Combine(levelsDir, FileName);
        if (!File.Exists(file))
        {
            why = $"no picture file levels/{FileName} (scripts\\export-levels.ps1 writes it)";
            return null;
        }

        try
        {
            using JsonDocument document = JsonDocument.Parse(File.ReadAllBytes(file));
            JsonElement root = document.RootElement;
            int cell = root.TryGetProperty("cell", out JsonElement c) && c.ValueKind == JsonValueKind.Number ? c.GetInt32() : 15;
            JsonElement levels = root.GetProperty("levels");

            if (levels.TryGetProperty(level.Name, out JsonElement own))
            {
                return FromEntry(own, cell, legacy, level, null, out why);
            }

            if (level.SourceLevel is { } source
                && levels.TryGetProperty(source, out JsonElement borrowed)
                && File.Exists(Path.Combine(levelsDir, source + ".json")))
            {
                LevelJson original = LevelLoader.LoadFile(Path.Combine(levelsDir, source + ".json"));
                return FromEntry(borrowed, cell, legacy, level, original, out why);
            }

            why = $"no entry for {level.Name} in levels/{FileName} (scripts\\export-levels.ps1 writes it)";
            return null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or InvalidOperationException or KeyNotFoundException)
        {
            why = $"could not read levels/{FileName}: {ex.Message}";
            return null;
        }
    }

    /// <param name="levelEntry">The level's entry in the picture file.</param>
    /// <param name="cell">Picture pixels per grid cell, from the picture file.</param>
    /// <param name="legacy">The legacy folder the entry's paths are relative to.</param>
    /// <param name="level">The level being shown.</param>
    /// <param name="original">
    /// The level the entry belongs to when it is not <paramref name="level"/>
    /// itself (a simplified level borrowing its source's), else null.
    /// </param>
    /// <param name="why">Why nothing could be loaded, when null is returned.</param>
    private static LevelPictures? FromEntry(JsonElement levelEntry, int cell, string legacy, LevelJson level, LevelJson? original, out string why)
    {
        JsonElement root = levelEntry;
        JsonElement[] entries = [.. root.GetProperty("models").EnumerateArray()];

        int expected = (original ?? level).Models.Count;
        if (entries.Length != expected)
        {
            why = $"picture entry out of date ({entries.Length} models, the level has {expected}) - rerun scripts\\export-levels.ps1";
            return null;
        }

        int missing = 0;
        BitmapSource? Load(JsonElement entry, string key)
        {
            if (!entry.TryGetProperty(key, out JsonElement value) || value.ValueKind != JsonValueKind.String)
            {
                return null;
            }

            BitmapSource? image = LoadImage(Path.Combine(legacy, value.GetString()!));
            if (image is null)
            {
                missing++;
            }

            return image;
        }

        BitmapSource? background = Load(root, "background");
        var models = new ModelPictures?[level.Models.Count];
        var used = new bool[entries.Length];
        int drawn = 0;

        for (int i = 0; i < models.Length; i++)
        {
            ModelJson model = level.Models[i];
            int match = original is null ? i : Match(model, original, used);
            if (match < 0)
            {
                continue;
            }

            used[match] = true;
            JsonElement entry = entries[match];
            BitmapSource? still = Load(entry, "image");
            if (still is null)
            {
                continue;
            }

            models[i] = new ModelPictures(
                still, Load(entry, "left"), Load(entry, "right"), Load(entry, "deadLeft"), Load(entry, "deadRight"),
                original is null ? [] : Extra(model, original.Models[match]));
            drawn++;
        }

        if (background is null && drawn == 0)
        {
            why = missing > 0 ? $"none of the level's pictures would load from {legacy}" : "the picture entry names no pictures";
            return null;
        }

        string from = original is null ? "" : $" (borrowed from {original.Name})";
        string failed = missing > 0 ? $", {missing} file(s) would not load" : "";
        why = "";
        return new LevelPictures(background, cell, models,
            $"pictures{from}: {drawn}/{models.Length} models{(background is null ? ", no background" : "")}{failed}");
    }

    /// <summary>
    /// The source model a simplified level's model is unchanged from: same
    /// kind, cell and shape - or, for the wall, the same wall with cells only
    /// added. -1 when there is none (moved, reshaped or new).
    /// </summary>
    private static int Match(ModelJson model, LevelJson original, bool[] used)
    {
        for (int j = 0; j < original.Models.Count; j++)
        {
            ModelJson candidate = original.Models[j];
            if (used[j] || candidate.Kind != model.Kind || candidate.X != model.X || candidate.Y != model.Y)
            {
                continue;
            }

            if (candidate.Shape == model.Shape)
            {
                return j;
            }

            if (model.Kind == "item_fixed" && Covers(new Shape(model.Shape), new Shape(candidate.Shape)))
            {
                return j;
            }
        }

        return -1;
    }

    /// <summary>The cells of <paramref name="model"/>'s shape that <paramref name="original"/>'s does not have, relative to the model.</summary>
    private static (int X, int Y)[] Extra(ModelJson model, ModelJson original)
    {
        if (model.Shape == original.Shape)
        {
            return [];
        }

        HashSet<(int, int)> before = Cells(new Shape(original.Shape));
        return [.. Cells(new Shape(model.Shape)).Where(cell => !before.Contains(cell))];
    }

    private static bool Covers(Shape bigger, Shape smaller) => Cells(smaller).IsSubsetOf(Cells(bigger));

    private static HashSet<(int X, int Y)> Cells(Shape shape)
    {
        var cells = new HashSet<(int X, int Y)>(shape.MarkCount);
        for (int k = 0; k < shape.MarkCount; k++)
        {
            cells.Add((shape.MarkX[k], shape.MarkY[k]));
        }

        return cells;
    }

    /// <summary>A frozen, fully decoded picture (the view draws from the render thread), cached per path.</summary>
    private static BitmapSource? LoadImage(string path)
    {
        lock (Cache)
        {
            if (Cache.TryGetValue(path, out BitmapSource? cached))
            {
                return cached;
            }

            BitmapSource? image = null;
            if (File.Exists(path))
            {
                try
                {
                    var bitmap = new BitmapImage();
                    bitmap.BeginInit();
                    bitmap.CacheOption = BitmapCacheOption.OnLoad; // read now, don't keep the file open
                    bitmap.UriSource = new Uri(path, UriKind.Absolute);
                    bitmap.EndInit();
                    bitmap.Freeze();
                    image = bitmap;
                }
                catch (Exception ex) when (ex is IOException or NotSupportedException or UriFormatException or ArgumentException or InvalidOperationException)
                {
                    image = null; // a broken PNG costs that model its picture, nothing more
                }
            }

            Cache[path] = image;
            return image;
        }
    }
}

/// <summary>One model's pictures: its opening still, and for a fish the rest and skeleton frame per facing.</summary>
/// <param name="Still">What the room opens with; also the fallback for any frame the art lacks.</param>
/// <param name="Left">A fish at rest looking left.</param>
/// <param name="Right">A fish at rest looking right.</param>
/// <param name="DeadLeft">A dead fish (skeleton) looking left.</param>
/// <param name="DeadRight">A dead fish (skeleton) looking right.</param>
/// <param name="Uncovered">
/// Cells of the model the picture does not show, relative to the model (a
/// simplified level's wall: the items frozen into it). Drawn as squares.
/// </param>
internal sealed record ModelPictures(
    BitmapSource Still,
    BitmapSource? Left,
    BitmapSource? Right,
    BitmapSource? DeadLeft,
    BitmapSource? DeadRight,
    IReadOnlyList<(int X, int Y)> Uncovered)
{
    /// <summary>The picture for a model in this state. Items ignore both flags.</summary>
    public BitmapSource Pick(bool alive, bool left) => alive
        ? (left ? Left : Right) ?? Still
        : (left ? DeadLeft : DeadRight) ?? Still;
}
