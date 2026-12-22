"""Read a room's solution off a video that shows the game playing it back.

    python video_solution.py <url or file> <room number> [--beam N] [--out FILE] [--keep]

Needs ffmpeg, cargo, the exported rooms (extract_levels.py) and, for a URL, yt-dlp
(pip install yt-dlp). The video is downloaded to a temporary folder and removed at the end,
also when --keep is not given and the reading failed. Calibrated on 16:9 videos of the game's
playback with the whole room on the screen.
"""
import argparse, glob, json, os, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CELL = 8                              # pixels per cell in the pictures for the decoder


def room_size(number):
    for path in glob.glob(os.path.join(ROOT, "levels", "*.json")):
        if not path.endswith("map.json"):
            room = json.load(open(path, encoding="utf-8"))
            if room.get("number") == number:
                return room["width"], room["height"]
    sys.exit(f"no room {number}; run extract_levels.py first")


def frames(video, filters, pixel, size):
    command = ["ffmpeg", "-v", "error", "-i", video, "-vf", "scale=1280:720," + filters,
               "-f", "rawvideo", "-pix_fmt", pixel, "-"]
    with subprocess.Popen(command, stdout=subprocess.PIPE) as ffmpeg:
        while len(data := ffmpeg.stdout.read(size)) == size:
            yield data
    if ffmpeg.returncode:
        sys.exit("ffmpeg failed")


def board(video, width, height):
    """Where the room lies in a 1280x720 frame, found by the light blue line around it."""
    length = float(subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video]))
    found = []
    for part in (0.3, 0.5, 0.7):
        data = subprocess.check_output(
            ["ffmpeg", "-v", "error", "-ss", str(length * part), "-i", video, "-frames:v", "1",
             "-vf", "scale=1280:720", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        for x in range(40, 520):
            column = (data[(y * 1280 + x) * 3:(y * 1280 + x) * 3 + 3] for y in range(160, 280))
            if sum(b > 100 and b > r + 35 and g > r + 15 for r, g, b in column) > 100:
                found.append(x)
                break
    if not found:
        sys.exit("cannot find the frame of the room in the video")
    line = sorted(found)[len(found) // 2]
    # The room is centred; the line is 3 pixels outside its cells.
    cell = (1280 - 2 * (line + 3)) / width
    w, h = round(cell * width), round(cell * height)
    return line + 3, round(361 - h / 2), w, h


def settled_frames(video, place):
    """Numbers of the frames to read: the last one before each change of the counter, and the last."""
    # The move counter sits above the top left corner of the room.
    x, y, w, h = place[0] + 16, place[1] - 25, 80, 30
    picked, shown, last, count = [], None, None, 0
    for k, data in enumerate(frames(video, f"crop={w}:{h}:{x}:{y}", "rgb24", w * h * 3)):
        r, g, b = data[0::3], data[1::3], data[2::3]
        teal = sum(1 for p, q, s in zip(r, g, b) if p < 70 and 40 < q < 120 and 50 < s < 130)
        if teal < 0.35 * w * h:        # not the counter: title, map, fading
            continue
        # Compression makes the picture flicker a little; a new digit changes it a lot.
        if shown is not None and sum(abs(p - q) > 70 for p, q in zip(g, shown)) >= 4:
            picked.append(last)
            count += 1
        shown = g
        last = k
    if last is None:
        sys.exit("no move counter found in the video")
    print(f"{count} moves on the counter")
    return picked + [last]


def main():
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("video")
    args.add_argument("room", type=int)
    args.add_argument("--beam", type=int, default=32)
    args.add_argument("--out")
    args.add_argument("--keep", action="store_true", help="keep the downloaded video")
    a = args.parse_args()
    width, height = room_size(a.room)
    work = tempfile.mkdtemp(prefix="ff2video-")
    try:
        video = a.video
        if video.startswith("http"):
            video = os.path.join(work, "video.mp4")
            subprocess.run([sys.executable, "-m", "yt_dlp", "-q", "--no-warnings", "--no-playlist",
                            "-f", "bv*[height=720][ext=mp4]/bv*[height<=1080]",
                            "-o", video, a.video], check=True)
        x, y, w, h = board(video, width, height)
        wanted = settled_frames(video, (x, y))
        size = width * height * CELL * CELL * 3
        raw = os.path.join(work, "board.rgb")
        crop = f"crop={w}:{h}:{x}:{y}:exact=1,scale={width * CELL}:{height * CELL}:flags=area"
        with open(raw, "wb") as out:
            todo = iter(wanted)
            next_one = next(todo)
            for k, data in enumerate(frames(video, crop, "rgb24", size)):
                while next_one == k:
                    out.write(data)
                    next_one = next(todo, None)
                if next_one is None:
                    break
        command = ["cargo", "run", "--release", "--quiet", "--example", "transcribe", "--",
                   str(a.room), raw, "--beam", str(a.beam)]
        if a.out:
            command += ["--out", os.path.abspath(a.out)]
        return subprocess.run(command, cwd=os.path.join(ROOT, "rust")).returncode
    finally:
        if a.keep:
            print("kept:", work)
        else:
            shutil.rmtree(work)


if __name__ == "__main__":
    sys.exit(main())
