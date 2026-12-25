"""Basic Pitch against the Chromagram, on music whose notes are known.

  notes.py score            both on made/music: how well each separates played
                            notes from the rest, and Basic Pitch's note list
  notes.py draw OUT.png FILE[:START[:SECONDS]] ...   both side by side

The Chromagram's levels come from the app's own code (oversample-core's example
`chroma_dump`, which must be built: cargo build --release --example chroma_dump).
"""

import json
import os
import subprocess
import sys
import tempfile

import numpy as np

import lib

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../.."))
DUMP = os.path.join(ROOT, "target/release/examples/chroma_dump")
CH_HOP = 512


def chroma(path):
    """The Chromagram's levels in dB for C1 to B8, [96 semitones, columns], the
    highest of the 3 rows of each semitone, and its columns a second."""
    rate = int(subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a", "-show_entries", "stream=sample_rate", "-of", "csv=p=0", path], capture_output=True, text=True, check=True).stdout.split()[0])
    with tempfile.NamedTemporaryFile(suffix=".f32") as t:
        subprocess.run([DUMP, path, t.name], check=True, capture_output=True)
        b = open(t.name, "rb").read()
    rows, cols = np.frombuffer(b[:8], np.uint32)
    lv = np.frombuffer(b[8:], np.float32).reshape(rows, cols)
    # The file starts at C0 whatever the first octave asked for.
    return lv.reshape(rows // 3, 3, cols).max(1)[12:108], rate / CH_HOP


def roll(truth, fps, T, lowest=21, n=88):
    """What was played: [T, notes]."""
    out = np.zeros((T, n), bool)
    for a, b, p, _ in truth["notes"]:
        out[int(round(a * fps)) : int(round(b * fps)), p - lowest] = True
    return out


def best_f(score, true):
    """The best F of `score` over all thresholds, with its precision, recall and
    threshold."""
    s, t = score.ravel(), true.ravel()
    o = np.argsort(-s)
    hit = np.cumsum(t[o])
    p, r = hit / np.arange(1, len(o) + 1), hit / t.sum()
    f = 2 * p * r / np.maximum(p + r, 1e-9)
    i = f.argmax()
    return f[i], p[i], r[i], s[o[i]]


def match(found, true, within=0.05):
    """Notes found at the right pitch within 50 ms of their start."""
    left, ok = list(true), 0
    for a, p in found:
        c = [k for k, (b, q) in enumerate(left) if q == p and abs(a - b) <= within]
        if c:
            left.pop(min(c, key=lambda k: abs(left[k][0] - a)))
            ok += 1
    return ok


def score():
    d = f"{lib.MADE}/music"
    rows = []
    print("Share of the best F: frames where a note is on (threshold chosen for each method and piece).")
    print("Notes: right pitch, start within 50 ms, Spotify's thresholds. In brackets: within 200 ms.\n")
    print(f"{'piece':16} {'Chromagram F':>12} {'less overtones':>14} {'Basic Pitch F':>13} | {'found':>6} {'right':>12} {'missed':>12}")
    for f in sorted(os.listdir(d)):
        if not f.endswith(".json"):
            continue
        name = f[:-5]
        truth = json.load(open(f"{d}/{f}"))
        wav = f"{d}/{name}.wav"
        x = lib.read(wav, lib.BP_RATE)
        note, start, _ = lib.notes(x)
        end = truth["notes"][-1][1] + 0.5
        note, start = note[: int(end * lib.BP_FPS)], start[: int(end * lib.BP_FPS)]
        fb = best_f(note, roll(truth, lib.BP_FPS, len(note)))

        lv, fps = chroma(wav)  # rows from C1 (24)
        lv = lv[:85, : int(end * fps)]  # to C8 (108)
        loud = lv.max()
        # Brightness as the app has it: relative to the loudest sound nearby.
        w = int(fps)
        top = lv.max(0)
        near = np.array([top[max(0, i - w) : i + w + 1].max() for i in range(len(top))])
        rel = np.maximum(lv - np.maximum(near, loud - 40), -60)
        true = roll(truth, fps, rel.shape[1], 24, 85)
        fc = best_f(rel.T, true)
        # Less what can be an overtone (2 to 6 times) of a louder note.
        o = rel.copy()
        for h, less in ((12, 6), (19, 9), (24, 12), (28, 14), (31, 15)):
            lower = np.full_like(rel, -200)
            lower[h:] = rel[:-h] - less
            o = np.where(lower > rel, np.maximum(o - 12, -80), o)
        fo = best_f(o.T, true)

        got = [(a / lib.BP_FPS, p) for a, b, p, _ in lib.note_list(note, start)]
        want = [(a, p) for a, b, p, _ in truth["notes"]]
        want = sorted(set(want))
        ok, ok2 = match(got, want), match(got, want, 0.2)
        rows.append((fc[0], fo[0], fb[0], len(got), ok, len(want) - ok, len(want), ok2, len(want) - ok2))
        print(f"{name:16} {fc[0]:12.2f} {fo[0]:14.2f} {fb[0]:13.2f} | {len(got):6} {ok / len(got):5.0%} ({ok2 / len(got):4.0%}) {1 - ok / len(want):5.0%} ({1 - ok2 / len(want):4.0%})")
    r = np.array(rows)
    print(f"{'mean':16} {r[:, 0].mean():12.2f} {r[:, 1].mean():14.2f} {r[:, 2].mean():13.2f} | {int(r[:, 3].sum()):6} {r[:, 4].sum() / r[:, 3].sum():5.0%} ({r[:, 7].sum() / r[:, 3].sum():4.0%}) {r[:, 5].sum() / r[:, 6].sum():5.0%} ({r[:, 8].sum() / r[:, 6].sum():4.0%})")


def draw(out, items):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    fig, ax = plt.subplots(len(items), 2, figsize=(17, 4.2 * len(items)), squeeze=False, layout="constrained")
    for row, it in zip(ax, items):
        path, *rest = it.split("@")
        s = float(rest[0]) if rest else 0.0
        d = float(rest[1]) if len(rest) > 1 else 10.0
        with tempfile.TemporaryDirectory() as t:
            wav = f"{t}/a.wav"
            subprocess.run(["ffmpeg", "-v", "error", "-ss", str(s), "-t", str(d), "-i", path, "-ac", "1", wav], check=True)
            lv, fps = chroma(wav)
            x = lib.read(wav, lib.BP_RATE)
        lv = lv[:85]
        note, start, contour = lib.notes(x)
        got = lib.note_list(note, start)
        name = os.path.basename(path)[:60]
        top = np.percentile(lv, 99.9)
        lo = min([p for _, _, p, _ in got], default=36) - 4
        hi = max([p for _, _, p, _ in got], default=84) + 8
        row[0].imshow(lv, origin="lower", aspect="auto", cmap="magma", vmin=top - 45, vmax=top, extent=[0, lv.shape[1] / fps, 23.5, 108.5])
        row[0].set_title(f"{name}\nChromagram levels", fontsize=10)
        row[1].imshow(contour.T, origin="lower", aspect="auto", cmap="gray", vmin=0, vmax=0.8, extent=[0, len(contour) / lib.BP_FPS, 20.5, 108.5])
        for a, b, p, v in got:
            row[1].plot([a / lib.BP_FPS, b / lib.BP_FPS], [p, p], color="#4cc3ff", lw=2, alpha=0.85)
            row[1].plot(a / lib.BP_FPS, p, "o", color="#ffb347", ms=4)
        row[1].set_title("Basic Pitch: pitch (grey), notes (blue), starts (orange)", fontsize=10)
        for a in row:
            a.set_ylim(max(21, lo), min(108, hi))
            a.set_ylabel("MIDI note")
    fig.savefig(out, dpi=75)


if __name__ == "__main__":
    if sys.argv[1] == "score":
        score()
    else:
        draw(sys.argv[2], sys.argv[3:])
