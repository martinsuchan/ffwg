"""Export the solutions stored in a Fish Fillets 2 profile (best run per room).

Usage:  python ff2/tools/extract_solutions.py <profile folder or name> [<game folder> [<out file>]]

Writes ff2/tests-data/profile-solutions.json: {room: {stars, moves, solution}}. The file is
private data of that player and is gitignored. The profile is only read.

stats.bin, after a 3-byte version, decrypts to pairs of lines: "<Room>.txt" and 19 numbers
followed by "*<moves>". Number 0 is the most stars ever collected there, number 10 the stars of
the stored run (it can be less). The game accepts moves for a moment after the goal was
reached, so a run can end with a superfluous move. A move is one character, critter * 5 + direction + '!'
(directions 1 left, 2 right, 3 up, 4 down). Critters are numbered by species, not by their
order in the room file: small fish, big fish, small crab, big crab, seahorse, turtle, snail,
and in file order within a species. Turning on the spot is neither recorded nor counted.
Here a move is written as two characters: critter number and L/R/U/D.
"""
import json, os, sys

from ff2data import DEFAULT_GAME, Game

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    root = sys.argv[2] if len(sys.argv) > 2 else DEFAULT_GAME
    out = sys.argv[3] if len(sys.argv) > 3 else os.path.join(HERE, "..", "tests-data", "profile-solutions.json")
    profile = sys.argv[1]
    if not os.path.isdir(profile):
        profile = os.path.join(root, "Profiles", profile)
    blob = open(os.path.join(profile, "stats.bin"), "rb").read()
    lines = Game(root).decrypt(blob[3:], "stats").decode("latin-1").split("\n")
    rooms = {}
    for head, data in zip(lines, lines[1:]):
        if not head.strip().endswith(".txt") or "*" not in data:
            continue
        numbers, text = data.rstrip("\r").split("*", 1)
        moves = []
        for c in text:
            critter, direction = divmod(ord(c) - ord("!"), 5)
            moves.append(f"{critter}{' LRUD'[direction]}")
        if not moves or any(" " in m for m in moves):
            continue
        name = head.strip()[:-4].replace("\\", "/")
        if name.startswith("Bonuses/"):
            name = "Bonus_" + name.split("/")[-1]
        rooms[name] = {"stars": int(numbers.split()[10]), "moves": len(moves), "solution": "".join(moves)}
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rooms, fh, indent=1)
    print(f"{len(rooms)} solutions written to {os.path.abspath(out)}")


if __name__ == "__main__":
    main()
