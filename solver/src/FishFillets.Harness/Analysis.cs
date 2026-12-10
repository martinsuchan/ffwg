using FishFillets.Physics;
using FishFillets.Search;

namespace FishFillets.Harness;

/// <summary>
/// Warnings the harness raises on its own after every change, so an agent learns that a
/// position is lost the moment it happens rather than hours later - the "does not notice
/// the level is lost" failure from Baba Is Eval and the Sokoban deadlock problem.
///
/// <para>Only <b>certain</b> facts are reported. The walled-in test is the solver's
/// <c>StuckAnalysis</c> (solver/docs/012): it over-approximates what can still move, so
/// when it says a fish can never reach the border, that is a proof, not a guess. It can
/// miss lost positions; it never cries wolf.</para>
/// </summary>
public static class Analysis
{
    public static List<string> Warnings(Game game)
    {
        var warnings = new List<string>();
        if (game.IsSolved)
        {
            return warnings;
        }

        foreach (GameObject obj in game.Objects)
        {
            ref readonly ModelState s = ref game.State(obj);
            if (obj.IsFish && obj.MustSurvive && !s.IsAlive)
            {
                warnings.Add($"{obj.Id} fish is DEAD - this attempt is lost. Use `undo` (or `restart`).");
            }
        }

        if (game.IsLost)
        {
            return warnings;
        }

        if (game.IsStalled)
        {
            warnings.Add("No fish can move any more but the goals are not met - use `undo`.");
            return warnings;
        }

        try
        {
            AddWalledIn(game, warnings);
        }
        catch (Exception e) when (e is InvalidOperationException or IndexOutOfRangeException)
        {
            // The analysis is advisory; never let it take the harness down.
        }

        return warnings;
    }

    private static void AddWalledIn(Game game, List<string> warnings)
    {
        Level level = game.Level;
        bool[] mobile = StuckAnalysis.Mobile(level, game.Room, false, null, out bool[] solid);
        foreach (GameObject obj in game.Objects)
        {
            ref readonly ModelState s = ref game.State(obj);
            if (!obj.MustLeave || s.IsOut || s.IsLost)
            {
                continue;
            }

            if (!obj.IsFish && !mobile[obj.Model])
            {
                warnings.Add($"{obj.Id} must leave the room but can never move again - the level is lost from here. Use `undo`.");
                continue;
            }

            bool[] canLeave = StuckAnalysis.CanStillLeave(level, game.Room, solid, obj.Model);
            int index = (s.Y * level.Width) + s.X;
            if (index >= 0 && index < canLeave.Length && !canLeave[index])
            {
                warnings.Add(
                    $"{obj.Id} {(obj.IsFish ? "fish" : "item")} can never reach the border any more " +
                    "(walled in by things that can never move again) - the level is lost from here. Use `undo`.");
            }
        }
    }
}
