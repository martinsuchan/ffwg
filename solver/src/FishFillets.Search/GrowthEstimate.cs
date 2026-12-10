namespace FishFillets.Search;

/// <summary>
/// How fast an A* search grows with its bound: the factor its expansion count
/// multiplies by per +1 of f, measured over the end of a run (solver/docs/042).
/// Applied to a run that stopped short, it estimates what reaching a
/// given f would take. It is an extrapolation, nothing more: real growth
/// changes from layer to layer.
/// </summary>
public static class GrowthEstimate
{
    /// <summary>The span measured over has to cover at least this many doublings of the expansion count...</summary>
    private const double MinRatio = 8;

    /// <summary>...and at least this many moves of f.</summary>
    private const int MinSpan = 4;

    /// <summary>
    /// The per-move growth from marks (f, expansions when f was first reached),
    /// in rising f: from the last mark back to the nearest one at most an eighth
    /// of its count, so the figure describes the end of the run, where an
    /// extrapolation starts. 0 when the run is too short to tell.
    /// </summary>
    public static double FromMarks(IReadOnlyList<(int F, long Expanded)> marks)
    {
        if (marks.Count < 2)
        {
            return 0;
        }

        (int lastF, long lastE) = marks[^1];
        for (int i = marks.Count - 2; i >= 0; i--)
        {
            (int f, long e) = marks[i];
            if (e > 0 && e * MinRatio <= lastE)
            {
                int span = lastF - f;
                return span >= MinSpan ? Math.Pow((double)lastE / e, 1.0 / span) : 0;
            }
        }

        return 0;
    }
}
