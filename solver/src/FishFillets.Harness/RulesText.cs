namespace FishFillets.Harness;

/// <summary>
/// The rules as an agent needs them, written from the engine (Room.Rules.cs,
/// Room.Landslip.cs, Room.Controls.cs) rather than from the game's manual, and the
/// command reference per track.
/// </summary>
public static class RulesText
{
    public const string Rules = """
        FISH FILLETS - RULES (exactly as the engine plays them)

        The room is a grid. Coordinates are (x,y): x grows to the RIGHT, y grows DOWN,
        both start at 0. An object's position is the top-left corner of its bounding box.

        THE FISH
        - There are two fish: the small one (3x1 cells) and the big one (4x2). Each move
          moves ONE fish ONE cell up, down, left or right. Moves are letters:
          small fish u d l r, big fish U D L R (see `state` - a level may differ).
        - A fish faces left or right. Moving horizontally AGAINST the way it faces only
          turns it around on the spot - that turn costs a move. The next move in that
          direction then moves it.
        - Fish swim; they never fall. They cannot pass walls (#), items, or each other.
          A fish can never be pushed.

        PUSHING
        - Moving into an item pushes it one cell - together with everything that item
          pushes in turn (a chain) - if EVERY item in the chain is light enough and the
          chain is not blocked by a wall, the room's edge, or a fish. Otherwise nothing
          moves at all and the move is not made.
        - The small fish can push only LIGHT items (lowercase letters on the map). The big
          fish can push LIGHT and HEAVY items (UPPERCASE = steel).
        - Swimming UP under an item lifts it: the fish carries it on its back.

        GRAVITY (after every move, until everything rests)
        - An item that is not supported falls. Support is: a wall, or an item that is
          itself supported, or a fish (a fish holds up whatever rests on it).
        - So swimming out from under an item lets it fall.

        DEATH - any of these kills a fish and the attempt is lost (use `undo`):
        1. A FALLING item comes to rest on a fish (directly, or on a stack the fish holds),
           unless that item also lands on a wall (or on something resting on a wall).
           Even a light item kills by falling. Note: swimming DOWN while carrying
           something lets the load fall after you - that usually kills.
        2. A fish carries more than it can hold: a HEAVY item resting on the SMALL fish
           (directly or through a stack) kills it, unless that heavy item is also held up
           by a wall or by the big fish. The big fish can hold anything.
        3. An item resting only on fish is pushed sideways or down (for example, the small
           fish pushes an item lying on the big fish's back): the fish under it dies.

        LEAVING THE ROOM
        - A fish that must leave swims out by itself as soon as it touches the edge of the
          map with nothing in the way beyond it. That costs no move, and it cannot come back.
          Watch out: walking a fish along the edge where it is open makes it leave.
        - Items marked "must LEAVE the room" have to be pushed out across the edge.
        - The level is solved when every goal is met (see the Goals line in `state`):
          usually both fish out, alive.

        GOOD PRACTICE (from what worked for other agents)
        - Read `state` first. Plan in phases: which item has to go where, and which fish
          can move it. Write the plan down with `note`.
        - Before a risky move, `checkpoint save <name>`. Use `simulate` to try moves
          without committing them. After a mistake, `undo` - never keep playing a lost game.
        - Count cells from the axis labels, not by eye.
        """;

    public static string Commands(Track track)
    {
        var lines = new List<string>
        {
            "COMMANDS (run as: ffgame <command>; add --map to any command to append the map, --quiet to omit it)",
            "  state [--brief]            map, objects, goals (--brief: map and goals only)",
            "  rules                      the rules of the game",
            "  move <moves>               play moves, e.g.  move RRRu  or  move R3u2  (a number repeats the letter)",
            "                             stops at the first blocked move; nothing after it is played",
            "  simulate <moves>           show what the moves would do, without playing them",
            "  undo [n]                   take back the last n commands (default 1)",
            "  restart                    back to the start (checkpoints are kept)",
            "  history                    the commands played so far",
            "  checkpoint save|load|delete <name>   |   checkpoint list",
            "  note <text>  /  notes      your own notes for this level (kept in the session)",
            "  report                     summary: solved?, moves, undos, compared with the best known",
            "  export [file]              write the moves as a saved_moves .lua file",
        };

        if (track >= Track.Macro)
        {
            lines.AddRange(
            [
                "MACROS (each one is all-or-nothing, and never moves anything but the fish unless it says so)",
                "  goto <fish> <x> <y> [left|right]   swim the fish to that position without disturbing anything",
                "  reach <fish>               map of every position (top-left cell) the fish can reach undisturbed, marked +",
                "  push <item> <dir> [n] [--fish small|big]   swim to the item and push it n cells (dir: up down left right)",
                "  exit <fish>                swim the fish out of the room, if it can get there undisturbed",
            ]);
        }

        if (track >= Track.Full)
        {
            lines.AddRange(
            [
                "SOLVER TOOLS",
                "  search <cond> [<cond>...] [--nodes N] [--seconds S] [--freeze a,b] [--only small|big] [--apply]",
                "                             shortest moves from here that make all conditions true; can prove impossibility",
                "                             conditions: " + Condition.Syntax,
                "                             e.g.  search a.x=12 big.in   |   search small.out --freeze B",
                "  solve [--seconds S] [--nodes N] [--weight W] [--work N] [--safe] [--apply]",
                "                             run the A* solver from the current position",
            ]);
        }

        lines.Add("SESSION  new <level|scenario> [--track raw|macro|full] [--anonymous] [--force]   |   levels (levels and scenarios)   |   help");
        return string.Join(Environment.NewLine, lines) + Environment.NewLine;
    }
}
