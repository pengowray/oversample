"""Test sounds for "who is heard" in the Garden: 20 s each of people reading, of music
without a voice, of songs, and of reading over music. They are the owner's own files, so only
this list is in git: `python who_set.py` writes ~/.cache/oversample-research/salience/who/.

The kind of a recording comes from its folder: nobody listened to all of them. A book can have
music in it, and a tune can have a voice.
"""

import glob
import os
import random
import re
import subprocess

import numpy as np

OUT = os.path.expanduser("~/.cache/oversample-research/salience/who")
HOME = os.path.expanduser("~")
BOOKS = f"{HOME}/sync/audiobooks"
M = f"{HOME}/sync/dropbox/projects/pebblypop/pebblypop-magnoa-era-gameplan/magnoa-music"
MINE = f"{HOME}/sync/dropbox/docs-nix"
SONGS = [
    *glob.glob(f"{HOME}/sync/dropbox/projects/batchi-extras/no-bats-collection-proprietary/music/*.wav"),
    f"{MINE}/peter-IRIVER/Chaos Fairies/Chaos Fairies - Hello Song.wav",
    f"{HOME}/sync/dropbox/projects/morse-wavegen-unity/ThirdPerson-steam/Assets/audio-test/bjork-so_broken--vocal.ogg",
    *glob.glob(f"{M}/jamendo/Manegi/*/13 - The opera song.mp3"),
]
RATE, LONG = 32000, 20


def length(path):
    r = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path], capture_output=True, text=True)
    return float(r.stdout.strip() or 0)


def read(path, start):
    r = subprocess.run(["ffmpeg", "-v", "error", "-ss", str(start), "-t", str(LONG), "-i", path, "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"], capture_output=True, stdin=subprocess.DEVNULL)
    return np.frombuffer(r.stdout, np.float32).copy()


def write(name, x):
    x = x / max(1e-6, np.abs(x).max()) * 0.5
    p = subprocess.Popen(["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(RATE), "-ac", "1", "-i", "-", "-c:a", "pcm_s16le", f"{OUT}/{name}.wav"], stdin=subprocess.PIPE)
    p.communicate(x.astype(np.float32).tobytes())


def pick(r, files):
    """A part from the middle of a file that is not nearly silent."""
    for _ in range(8):
        f = r.choice(files)
        n = length(f)
        if n < LONG + 5:
            continue
        x = read(f, r.uniform(0.2, 0.75) * (n - LONG))
        if len(x) > LONG * RATE * 0.95 and np.sqrt((x**2).mean()) > 0.003:
            return f, x
    return None, None


def main():
    os.makedirs(OUT, exist_ok=True)
    r = random.Random(4)
    books = {}
    for f in glob.glob(f"{BOOKS}/**/*.*", recursive=True):
        if f.lower().endswith((".mp3", ".m4a", ".m4b", ".ogg", ".opus")):
            books.setdefault("/".join(f[len(BOOKS) + 1 :].split("/")[:2]), []).append(f)
    tunes = {}
    for f in [*glob.glob(f"{M}/Kevin*/*.mp3"), *glob.glob(f"{M}/Dogac*/**/*.mp3", recursive=True), *glob.glob(f"{M}/Hitashi/**/*.mp3", recursive=True)]:
        tunes.setdefault(f, []).append(f)
    said = r.sample(sorted(books), min(40, len(books)))
    played = r.sample(sorted(tunes), 40)
    lines, voice, music = [], [], []
    for group, names, of, keep in (("read", said, books, voice), ("tune", played, tunes, music)):
        for name in names:
            if len(keep) >= 30:
                break
            f, x = pick(r, of[name])
            if f:
                write(f"{group}-{len(keep):02}", x)
                lines.append(f"{group}-{len(keep):02}\t{os.path.basename(f)}")
                keep.append(x)
    for i, f in enumerate(SONGS):
        n = length(f)
        x = read(f, max(0, min(n - LONG, 0.4 * n)))
        write(f"song-{i:02}", x)
        lines.append(f"song-{i:02}\t{os.path.basename(f)}")
    # Reading over music that is 12 dB softer.
    for i in range(12):
        n = min(len(voice[i]), len(music[i]))
        level = lambda x: x[:n] / np.sqrt((x[:n] ** 2).mean() + 1e-12)
        write(f"both-{i:02}", level(voice[i]) + 10 ** (-12 / 20) * level(music[i]))
        lines.append(f"both-{i:02}\tread-{i:02} and tune-{i:02}")
    open(f"{OUT}/list.tsv", "w").write("\n".join(re.sub(r"\s*\n", " ", s) for s in lines) + "\n")
    print(len(lines), "recordings in", OUT)


if __name__ == "__main__":
    main()
