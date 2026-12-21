using System.Globalization;

namespace FishFillets.Cli;

/// <summary>
/// The estimates behind ff1-results.xlsx's "time" and "memory" columns (solver/docs/042):
/// what an unsolved level's A* would take to reach f = its shortest known
/// solution, which is where it either proves that solution optimal or finds a
/// shorter one.
///
/// <para>The run recorded how fast its expansions grew per +1 of f near its end
/// (<see cref="LevelResult.Growth"/>). The estimate carries that growth from
/// the recorded bound to the target: <c>ratio = growth^(target − bound)</c>.
/// Memory is <c>stored × ratio × bytes per state</c>. Time is
/// <c>seconds × ratio</c>, at the run's average rate. The rate falls as the table
/// grows, so the time is closer to a lower bound. Growth also changes from layer
/// to layer, so treat both figures as orders of magnitude, not schedules.</para>
/// </summary>
public static class ResultsEstimate
{
    private const double KiB = 1024;

    /// <summary>The shortest known solution: hall of fame, bundled or ours, whichever is shortest; 0 if none.</summary>
    public static int Target(ResultsRow row) =>
        new[] { row.Best, row.Bundled, row.Run?.Moves ?? 0 }.Where(m => m > 0).DefaultIfEmpty(0).Min();

    /// <summary>The estimate, or null where there is none: proven, no growth recorded, or the bound already at the target.</summary>
    public static (double Seconds, double Bytes)? For(ResultsRow row)
    {
        if (row.Run is not { Proven: false, Growth: > 1, BytesPerState: > 0, Stored: > 0, Seconds: > 0 } run)
        {
            return null;
        }

        int target = Target(row);
        if (target <= run.Bound)
        {
            return null;
        }

        double ratio = Math.Pow(run.Growth, target - run.Bound);
        return (run.Seconds * ratio, run.Stored * ratio * run.BytesPerState);
    }

    /// <summary>
    /// ff1-results.xlsx's "time": what A* took where it found a solution, else the
    /// estimate marked <c>~</c>, else blank.
    /// </summary>
    public static string? TimeCell(ResultsRow row) =>
        row.Run is { Moves: > 0, Seconds: > 0 } solved ? Time(solved.Seconds)
        : For(row) is { } estimate ? "~" + Time(estimate.Seconds)
        : null;

    /// <summary>
    /// ff1-results.xlsx's "memory": what the solving run held (stored states × its
    /// bytes per state), else the estimate marked <c>~</c>, else blank. A solved
    /// run from before bytes per state was recorded has none.
    /// </summary>
    public static string? MemoryCell(ResultsRow row) =>
        row.Run is { Moves: > 0 } solved
            ? solved.BytesPerState > 0 && solved.Stored > 0 ? Memory(solved.Stored * solved.BytesPerState) : null
            : For(row) is { } estimate ? "~" + Memory(estimate.Bytes)
            : null;

    /// <summary>Bytes as <c>850 MB</c>, <c>5.2 GB</c>, <c>58 GB</c>, <c>1.4 TB</c>, or <c>&gt; 1 PB</c>.</summary>
    public static string Memory(double bytes)
    {
        double mb = bytes / (KiB * KiB);
        double gb = mb / KiB;
        double tb = gb / KiB;
        return double.IsNaN(bytes) || tb >= KiB ? "> 1 PB"
            : tb >= 1 ? $"{Fixed(tb)} TB"
            : gb >= 1 ? $"{Fixed(gb)} GB"
            : $"{Math.Max(1, Math.Round(mb)).ToString("0", CultureInfo.InvariantCulture)} MB";
    }

    /// <summary>Seconds as <c>0.4 s</c>, <c>45 s</c>, <c>5.2 min</c>, <c>40 min</c>, <c>5.2 h</c>, <c>3.1 days</c>, <c>12 years</c>, or <c>&gt; 100 years</c>.</summary>
    public static string Time(double seconds)
    {
        double minutes = seconds / 60;
        double hours = minutes / 60;
        double days = hours / 24;
        double years = days / 365.25;
        return double.IsNaN(seconds) || years >= 100 ? "> 100 years"
            : days >= 365.25 ? $"{Fixed(years)} years"
            : hours >= 48 ? $"{Fixed(days)} days"
            : minutes >= 60 ? $"{Fixed(hours)} h"
            : minutes >= 1 ? $"{Fixed(minutes)} min"
            : $"{Fixed(seconds)} s";
    }

    /// <summary>One decimal below 10, whole numbers above: <c>5.2</c>, <c>58</c>.</summary>
    private static string Fixed(double value) =>
        value.ToString(value < 10 ? "0.0" : "0", CultureInfo.InvariantCulture);
}
