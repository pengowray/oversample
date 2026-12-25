"""Music whose notes, beats and instruments are known: writes MIDI files, plays
them with FluidSynth and the FluidR3 sound font, and keeps the truth beside them.

  make_music.py               pieces for notes and beats: made/music/*.wav, *.json
  make_music.py instruments   one instrument at a time: made/instruments/*.wav
"""

import json
import os
import struct
import subprocess
import sys

import numpy as np

import lib

FONT = "/usr/share/sounds/sf2/FluidR3_GM.sf2"
PPQ = 480


def var(n):
    out = [n & 127]
    while n := n >> 7:
        out.insert(0, (n & 127) | 128)
    return bytes(out)


def midi(path, notes, programs, tempo):
    """notes: (beat, length in beats, MIDI note, velocity, channel).
    tempo: (beat, beats a minute)."""
    ev = [(0, 0, bytes([0xC0 | c, p])) for c, p in programs.items()]
    ev += [(int(b * PPQ), 0, b"\xff\x51\x03" + struct.pack(">I", int(6e7 / t))[1:]) for b, t in tempo]
    for b, d, n, v, c in notes:
        ev.append((int(b * PPQ), 2, bytes([0x90 | c, n, v])))
        ev.append((int((b + d) * PPQ) - 1, 1, bytes([0x80 | c, n, 0])))
    ev.sort(key=lambda e: e[:2])
    data, at = b"", 0
    for t, _, m in ev:
        data += var(t - at) + m
        at = t
    data += var(PPQ) + b"\xff\x2f\x00"
    with open(path, "wb") as f:
        f.write(b"MThd" + struct.pack(">IHHH", 6, 0, 1, PPQ) + b"MTrk" + struct.pack(">I", len(data)) + data)


def seconds(beat, tempo):
    """When a beat is, in seconds."""
    s = 0.0
    for i, (b, t) in enumerate(tempo):
        if beat <= b:
            break
        e = tempo[i + 1][0] if i + 1 < len(tempo) else np.inf
        s += (min(beat, e) - b) * 60 / t
    return s


def play(mid, wav):
    subprocess.run(
        ["fluidsynth", "-ni", "-q", "-g", "0.5", "-r", "44100", "-F", wav, FONT, mid],
        check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


MAJOR, MINOR = [0, 2, 4, 5, 7, 9, 11], [0, 2, 3, 5, 7, 8, 10]
# name: lead, chords, bass (General MIDI programs, from 0), beats in a bar,
# tempo (0: it changes), swing, drums, what the chords do
PIECES = {
    "piano": (0, 0, None, 4, 96, 0, False, "arpeggio"),
    "piano-waltz": (0, 0, None, 3, 150, 0, False, "oompah"),
    "guitar": (24, 24, 32, 4, 84, 0, False, "arpeggio"),
    "strings": (40, 48, 43, 4, 66, 0, False, "held"),
    "flute-harp": (73, 46, None, 3, 108, 0, False, "arpeggio"),
    "jazz": (66, 0, 32, 4, 138, 0.17, True, "offbeat"),
    "rock": (30, 29, 33, 4, 124, 0, True, "eighths"),
    "synth": (81, 89, 38, 4, 128, 0, True, "held"),
    "organ": (19, 19, 19, 4, 72, 0, False, "held"),
    "choir": (52, 52, 43, 4, 60, 0, False, "held"),
    "brass-march": (56, 61, 58, 2, 112, 0, True, "oompah"),
    "rubato-piano": (0, 0, None, 4, 0, 0, False, "arpeggio"),
}
BARS = 16


def piece(name, seed):
    lead, chords, bass, bar, bpm, swing, drums, style = PIECES[name]
    r = np.random.default_rng(seed)
    scale, key = (MAJOR, MINOR)[r.integers(2)], int(r.integers(-5, 7))

    def deg(d, octave):
        return 12 * (octave + d // 7) + scale[d % 7] + key

    def sw(b):
        return b + swing if abs(b % 1 - 0.5) < 0.01 else b

    if bpm:
        tempo = [(0, bpm)]
    else:
        tempo = [(b, float(90 + 22 * np.sin(b / 9) + r.normal() * 3)) for b in range(BARS * bar)]
    notes, at = [], 7
    for m in range(BARS):
        root, b0 = [0, 5, 3, 4, 0, 3, 4, 0][m % 8], m * bar
        triad = [deg(root + k, 4) for k in (0, 2, 4)]
        if style == "held":
            notes += [(b0, bar * 0.97, n, 70, 1) for n in triad]
        elif style == "arpeggio":
            notes += [(b0 + i / 2, 0.48, triad[[0, 1, 2, 1][i % 4]], 66, 1) for i in range(2 * bar)]
        elif style == "oompah":
            notes += [(b0 + i, 0.45, n, 64, 1) for i in range(1, bar) for n in triad]
            notes.append((b0, 0.8, deg(root, 3), 80, 1))
        elif style == "offbeat":
            notes += [(b0 + sw(i + 0.5), 0.3, n, 62, 1) for i in (0, 2) for n in triad]
        elif style == "eighths":
            notes += [(b0 + i / 2, 0.42, n, 72, 1) for i in range(2 * bar) for n in (triad[0] - 12, triad[2] - 12)]
        if bass is not None:
            step = 1 if style == "offbeat" or bar == 2 else bar / 2
            for i, b in enumerate(np.arange(0, bar, step)):
                notes.append((b0 + float(b), step * 0.9, deg(root + [0, 4, 2, 4][i % 4], 2), 84, 2))
        b = 0.0
        while b < bar:
            d = min(float(r.choice([0.5, 1, 1, 1.5, 2])), bar - b)
            at = int(np.clip(at + r.choice([-2, -1, -1, 0, 1, 1, 2]), 3, 13))
            if r.random() > 0.12:
                notes.append((b0 + sw(b), d * 0.92, deg(at, 5), 92, 0))
            b += d
        if drums:
            for i in range(bar):
                notes.append((b0 + i, 0.1, 36 if i % 2 == 0 else 38, 100, 9))
                notes += [(b0 + sw(i + h), 0.1, 42, 60, 9) for h in (0, 0.5)]
    programs = {0: lead, 1: chords} | ({2: bass} if bass is not None else {})
    # The music starts one beat into the file.
    notes = [(b + 1, *n) for b, *n in notes]
    tempo = [(0, tempo[0][1])] + [(b + 1, t) for b, t in tempo if b > 0]
    truth = {
        "notes": sorted([round(seconds(b, tempo), 4), round(seconds(b + d, tempo), 4), n, c] for b, d, n, _, c in notes if c != 9),
        "beats": [round(seconds(1 + b, tempo), 4) for b in range(BARS * bar)],
        "firsts": [round(seconds(1 + b * bar, tempo), 4) for b in range(BARS)],
        "bar": bar,
    }
    return notes, programs, tempo, truth


# General MIDI programs, by family.
INSTRUMENTS = {
    "piano": [0, 1, 3],
    "electric piano": [4, 5],
    "mallets": [11, 12, 13],
    "organ": [16, 19, 20],
    "acoustic guitar": [24, 25],
    "electric guitar": [27, 29, 30],
    "bass": [32, 33, 34],
    "bowed strings": [40, 41, 42, 48],
    "harp": [46],
    "choir": [52, 53],
    "brass": [56, 57, 60, 61],
    "saxophone": [64, 65, 66],
    "reed": [68, 70, 71],
    "flute": [72, 73, 74],
    "synth": [80, 81, 89],
}
OCTAVE = {"bass": 3, "flute": 6}  # of the lowest note; 5 for the others


def instruments():
    out = f"{lib.MADE}/instruments"
    os.makedirs(out, exist_ok=True)
    for family, programs in INSTRUMENTS.items():
        for p in programs:
            for seed in range(4):
                r = np.random.default_rng(1000 * p + seed)
                notes, b, d = [], 0.0, 7
                while b < 24:
                    length = float(r.choice([0.5, 1, 1, 2]))
                    d = int(np.clip(d + r.integers(-2, 3), 0, 14))
                    n = 12 * (OCTAVE.get(family, 5) + d // 7) + MAJOR[d % 7] + 2 * seed
                    notes.append((b, length * 0.9, n, int(r.integers(70, 110)), 0))
                    b += length
                f = f"{out}/{family.replace(' ', '-')}_{p}_{seed}"
                midi(f + ".mid", notes, {0: p}, [(0, 100 + 15 * seed)])
                play(f + ".mid", f + ".wav")


def pieces():
    out = f"{lib.MADE}/music"
    os.makedirs(out, exist_ok=True)
    for i, name in enumerate(PIECES):
        for s in range(2):
            f = f"{out}/{name}_{s}"
            notes, programs, tempo, truth = piece(name, 10 * i + s)
            midi(f + ".mid", notes, programs, tempo)
            play(f + ".mid", f + ".wav")
            with open(f + ".json", "w") as t:
                json.dump(truth, t)


if __name__ == "__main__":
    instruments() if sys.argv[1:] == ["instruments"] else pieces()
