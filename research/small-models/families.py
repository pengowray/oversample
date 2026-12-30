"""Which voice or instrument has each part of a spectrogram: 11 families and "other". Also
which everyday sounds a window has (dogs, engines, thunder), and 16 values that tell one part
of a recording from another. A small network on top of EfficientAT mn04.

  families.py fonts    training sounds with FluidSynth and two free sound fonts, and `sing`
  families.py made     training sounds from the formulas below
  families.py vocal    training sounds from 16 of the 20 singers of VocalSet, and a test set
                       with the other 4, alone and over music
  families.py played   training sounds from six free sets of recordings, and a test set with
                       players, pieces and presets that are not in the training
  families.py train    trains on mixes of them, made anew for each step
  families.py sets     test windows from real recordings, alone and mixed by this script, so
                       that what each has in the mix is known
  families.py test     how often each family is found, and how often it is right
  families.py tags     how often each everyday sound is found, and the false ones
  families.py section  how well the 16 values tell parts of a song and recordings apart
  families.py export   players.onnx, and players.bin: what it gives for app/test.wav

Everything is written to ~/.cache/oversample-research/small-models/players2. Copy the two
files of `export` to app/ to use them.

Training uses made sounds, a LibriVox reader (public domain), espeak-ng (make_speech.py) and
VocalSet (Wilkins, Seetharaman, Wahl, Pardo, 2018, CC BY 4.0). The test recordings are the
owner's own and are not trained on. Two lists beside the sounds, not in git, say which they
are: real.json (path, family, group: the song, section: the part of the song, split: "dev" or
"test", id, samples), with the sound of each in real/ID.npy, and events.json (path, tags, id).
Half of the recordings ("dev") are used to choose the few numbers in `choose`. The tables are
of the other half.
"""

import glob
import json
import os
import re
import sys
import warnings
from collections import defaultdict

import numpy as np
import torch
from torch import nn

import lib
from make_music import midi

warnings.filterwarnings("ignore")
FAMILIES = ["Drums", "Voice", "Strings", "Guitar", "Bass", "Piano", "Organ", "Bells", "Brass", "Woodwind", "Synth"]
K = len(FAMILIES)
WORK = os.path.expanduser("~/.cache/oversample-research/small-models/players2")
BANK = f"{WORK}/bank"
NET = os.environ.get("NET", f"{WORK}/families.pt")
VOCALSET = os.path.expanduser("~/.cache/oversample-research/small-models/vocalset/data/FULL")
HELD = ["female2", "female8", "male3", "male5"]  # singers that are only in the test
FONTS = {"fluid": "/usr/share/sounds/sf2/FluidR3_GM.sf2", "tim": "/usr/share/sounds/sf2/TimGM6mb.sf2"}
RATE, LONG = 32000, 12
WIN = 3 * RATE
# General MIDI programs from 0, and the lowest and highest note of a tune.
PROGRAMS = {
    "Strings": ([40, 40, 41, 42, 42, 43, 44, 48, 48, 49, 49, 110], {40: (55, 96), 41: (48, 84), 42: (36, 72), 43: (28, 55)}, (40, 90)),
    "Guitar": ([24, 24, 25, 25, 26, 27, 27, 28, 29, 30, 30, 31, 45, 46, 46, 104, 105, 106, 107, 15], {46: (36, 96)}, (40, 80)),
    "Bass": ([32, 32, 33, 33, 34, 34, 35, 36, 37, 38, 38, 39, 39, 87], {}, (26, 53)),
    "Piano": ([0, 0, 0, 1, 1, 2, 3, 4, 4, 5, 5, 6, 7, 7], {6: (40, 88), 7: (36, 80)}, (30, 98)),
    "Organ": ([16, 16, 17, 18, 18, 19, 19, 20, 21, 21, 22, 22, 23], {}, (36, 90)),
    "Bells": ([8, 9, 9, 10, 11, 11, 12, 12, 13, 14, 108, 112, 114], {8: (60, 100), 9: (72, 105), 10: (60, 96), 11: (53, 89), 12: (45, 90), 13: (65, 105), 14: (60, 79), 108: (55, 88), 112: (60, 96), 114: (55, 88)}, (55, 98)),
    "Brass": ([56, 56, 57, 57, 58, 59, 60, 60, 61, 61, 61], {58: (28, 55), 57: (40, 70), 59: (55, 84), 60: (41, 77)}, (46, 84)),
    "Woodwind": ([64, 65, 66, 66, 67, 68, 69, 70, 71, 71, 72, 73, 73, 73, 74, 75, 76, 77, 78, 79, 109, 111], {67: (36, 67), 70: (34, 70), 72: (74, 103), 73: (60, 96), 71: (50, 90)}, (50, 86)),
    "Synth": ([80, 81, 81, 82, 83, 84, 86, 88, 89, 90, 90, 92, 93, 94, 95, 50, 51, 62, 63, 98, 99, 101, 103], {}, (40, 90)),
    "Voice": ([52, 53, 54], {}, (48, 80)),
}
KITS = [0, 0, 8, 16, 24, 25, 26, 32, 40, 48]


def tune(r, low, high):
    """Notes as make_music.midi takes them: a tune, chords or a bass line."""
    bpm = r.uniform(60, 170)
    beats = LONG * bpm / 60
    scale = np.array([[0, 2, 4, 5, 7, 9, 11], [0, 2, 3, 5, 7, 8, 10]][r.integers(2)])
    key, notes, b = int(r.integers(12)), [], float(r.choice([0, 0, 1, 2]))
    ok = [n for n in range(low, high + 1) if (n - key) % 12 in scale]
    style = r.choice(["tune", "tune", "held", "broken", "struck"])
    at = int(r.integers(len(ok)))
    while b < beats:
        if style == "tune":
            d = float(r.choice([0.25, 0.5, 0.5, 1, 1, 2, 3]))
            at = int(np.clip(at + r.integers(-4, 5), 0, len(ok) - 1))
            if r.random() > 0.15:
                notes.append((b, d * r.uniform(0.5, 1.05), ok[at], int(r.integers(55, 120)), 0))
            b += d
            continue
        root = int(r.integers(0, max(1, len(ok) - 7)))
        chord = [ok[min(len(ok) - 1, root + k)] for k in (0, 2, 4, 7)[: int(r.integers(2, 5))]]
        v = int(r.integers(55, 115))
        if style == "held":
            d = float(r.choice([2, 4, 4]))
            notes += [(b, d * 0.97, n, v, 0) for n in chord]
        elif style == "broken":
            d = 2.0
            notes += [(b + i * 0.25, 0.4, chord[i % len(chord)], v, 0) for i in range(8)]
        else:
            d = float(r.choice([1, 2]))
            notes += [(b + i * 0.5, r.uniform(0.15, 0.45), n, v, 0) for i in range(int(d * 2)) for n in chord if r.random() > 0.1]
        b += d
    return notes, [(0, bpm)]


def beat(r):
    """A pattern of drums that repeats, with changes."""
    bpm = r.uniform(65, 175)
    steps = 16
    kick, snare = [35, 36][r.integers(2)], int(r.choice([38, 40, 39, 37]))
    more = [int(r.choice(k)) for k in ([42, 44, 51, 70, 82], [46, 54, 56, 69], [41, 45, 48, 50, 60, 61, 64])]
    pattern = {
        kick: r.random(steps) < np.tile([0.85, 0.05, 0.2, 0.1], 4),
        snare: r.random(steps) < np.tile([0.05, 0.03, 0.05, 0.03, 0.9, 0.05, 0.1, 0.1], 2),
        more[0]: r.random(steps) < np.tile([0.9, r.choice([0.1, 0.8])], 8),
        more[1]: r.random(steps) < 0.1,
        more[2]: r.random(steps) < r.choice([0.03, 0.25]),
    }
    if r.random() < 0.3:
        del pattern[more[0]]
    out = []
    for i in range(int(LONG * bpm / 60 * 4)):
        for n, on in pattern.items():
            if on[i % steps] != (r.random() < 0.05):
                out.append((i / 4, 0.2, n, int(r.integers(60, 125)), 9))
        if i % 64 == 0 and r.random() < 0.7:
            out.append((i / 4, 1, 49, int(r.integers(70, 120)), 9))
    return out, [(0, bpm)]


def play(notes, tempo, program, channel, font, tmp):
    import subprocess

    midi(tmp + ".mid", notes, {channel: program}, tempo)
    subprocess.run(["fluidsynth", "-ni", "-q", "-g", "0.6", "-r", str(RATE), "-F", tmp + ".wav", FONTS[font], tmp + ".mid"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    x = lib.read(tmp + ".wav", RATE, 0, LONG)
    os.remove(tmp + ".mid")
    os.remove(tmp + ".wav")
    return x


def sing(r):
    """A voice on a tune: harmonics under the resonances of vowels that change, with
    glides, vibrato and breath, and consonants between some of the notes."""
    # Resonances of vowels of a man, Hz. A smaller head has higher ones.
    V = np.array([[730, 1090, 2440, 3400], [270, 2290, 3010, 3600], [300, 870, 2240, 3300], [530, 1840, 2480, 3500], [570, 840, 2410, 3300], [440, 1020, 2240, 3300], [660, 1720, 2410, 3500]], float)
    high = r.random() < 0.5
    head = r.uniform(1.08, 1.25) if high else r.uniform(0.92, 1.05)
    low, top = (55, 79) if high else (41, 65)
    notes, tempo = tune(r, low, top)
    notes = sorted({round(n[0], 3): n for n in notes}.values())  # one at a time
    fine = 200
    T = LONG * fine
    pitch, loud, form, hiss = np.full(T, np.nan), np.zeros(T), np.zeros((T, 4)), np.zeros(T)
    s = 60 / tempo[0][1]
    slow, much = r.uniform(4.6, 6.4), r.uniform(0, 0.9)
    for i, (b, d, n, v, _) in enumerate(notes):
        a = int(b * s * fine)
        e = min(int(min(b + d, notes[i + 1][0] if i + 1 < len(notes) else 1e9) * s * fine), T)
        if e - a < 12 or a >= T:
            continue
        t = np.arange(e - a) / fine
        pitch[a:e] = n + much * np.clip(t * 3 - 0.6, 0, 1) * np.sin(2 * np.pi * slow * t) * 0.8 - r.choice([0, 0, 1.5]) * np.exp(-t * 18)
        loud[a:e] = (0.35 + v / 200) * np.clip(t * 25, 0, 1) * np.clip((e - a - np.arange(e - a)) / 8, 0, 1)
        u, w = V[r.integers(len(V))], V[r.integers(len(V))]
        mix = np.clip((t - r.uniform(0.05, 0.3)) * 8, 0, 1)[:, None]
        form[a:e] = (u * (1 - mix) + w * mix) * head
        if r.random() < 0.5:
            h = int(r.uniform(0.04, 0.12) * fine)
            hiss[max(0, a - h) : a] = r.uniform(0.02, 0.12)
            loud[max(0, a - h) : a] *= 0.1
    known = np.where(~np.isnan(pitch))[0]
    pitch = np.interp(np.arange(T), known, pitch[known])
    k = np.hanning(9)
    smooth = lambda q: np.convolve(np.pad(q, 4, "edge"), k / k.sum(), "valid")
    pitch, loud = smooth(pitch), smooth(loud)
    form = np.stack([smooth(np.interp(np.arange(T), known, form[known, i])) for i in range(4)], 1)
    f0 = 440 * 2 ** ((pitch - 69) / 12)
    n = LONG * RATE
    at = np.arange(n) / RATE * fine
    up = lambda q: np.interp(at, np.arange(T), q)
    turn = np.cumsum(up(f0)) / RATE
    x, wide, tilt = np.zeros(n), np.array([80, 100, 140, 220]) * r.uniform(0.8, 1.6), r.uniform(1.0, 1.9)
    for h in range(1, 90):
        f = f0 * h
        if f.min() > 13000:
            break
        # The resonances one after the other, as in a mouth.
        g = np.prod([form[:, i] ** 2 / np.sqrt((form[:, i] ** 2 - f**2) ** 2 + (f * wide[i]) ** 2) for i in range(4)], 0)
        # The low side of the last ones goes on above them.
        g = g + 0.02 * (f > 3500) * np.exp(-(f - 3500) / 3000)
        x += up(loud * g * h**-tilt * (f < 13500)) * np.sin(2 * np.pi * (h * turn))
    noise = r.normal(size=n)
    noise = np.diff(noise, prepend=0)
    x = x / (np.abs(x).max() + 1e-9)
    return (x + noise * (0.004 * up(loud) + up(hiss))).astype(np.float32)


# ---- instruments made from formulas ----
# Sums of sines whose loudness changes as that of a struck, plucked, bowed or blown thing does.

N = RATE * LONG
DEV = "cuda"


def T(a):
    return torch.as_tensor(np.asarray(a, np.float32), device=DEV)


def put(out, at, w):
    a = int(at * RATE)
    n = min(len(w), len(out) - a)
    if n > 0:
        out[a : a + n] += w[:n]


def noise(n, r):
    g = torch.Generator(DEV)
    g.manual_seed(int(r.integers(1 << 31)))
    return torch.randn(n, device=DEV, generator=g)


def shape(x, f):
    """x through a filter: f(Hz) gives the gain."""
    n = len(x)
    F = torch.linspace(0, RATE / 2, n // 2 + 1, device=DEV)
    return torch.fft.irfft(torch.fft.rfft(x) * f(F), n)


def peaks(r, k, low, high, db):
    """A body: k resonances between two frequencies, as a filter for `shape`."""
    at, wide, much = np.exp(r.uniform(np.log(low), np.log(high), k)), r.uniform(0.05, 0.4, k), r.uniform(-db * 0.6, db, k)
    return lambda F: 10 ** (sum(m * torch.exp(-0.5 * ((F.clamp(min=20) / c).log2() / w) ** 2) for c, w, m in zip(at, wide, much)) / 20)


def gate(t, dur, rise, fall):
    return (t / rise).clamp(0, 1) * torch.exp(-((t - dur).clamp(min=0)) / fall)


def struck(f, ratios, amps, rates, dur, r, rise=0.002, fall=0.08, long=4.0):
    """Partials that each die away: `rates` in 1/s."""
    ratios, amps, rates = (np.asarray(q, float) for q in (ratios, amps, rates))
    ok = f * ratios < 15000
    if not ok.any():
        return torch.zeros(1, device=DEV)
    n = int(min(long, dur + 5 * fall, 7 / max(rates[ok].min(), 0.2)) * RATE)
    t = torch.arange(n, device=DEV) / RATE
    ph = T(r.uniform(0, 2 * np.pi, ok.sum()))[:, None]
    w = (T(amps[ok])[:, None] * torch.exp(-T(rates[ok])[:, None] * t) * torch.sin(2 * np.pi * T(f * ratios[ok])[:, None] * t + ph)).sum(0)
    return w * gate(t, dur, rise, fall)


def held(f, env, amp_of, r, ratios=None, most=70):
    """A tone that goes on. `f` in Hz and `env` for each 1/200 s, amp_of(F, env, h) gives the
    gain of a partial at F Hz."""
    n = len(f) * RATE // 200
    up = lambda q: torch.nn.functional.interpolate(q.reshape(-1, 1, q.shape[-1]), n, mode="linear", align_corners=False)[:, 0]
    H = np.arange(1, most + 1.0) if ratios is None else np.asarray(ratios, float)
    H = T(H[H * f.min() < 15000])
    ff, ee = T(f), T(env)
    F = H[:, None] * ff[None]
    A = amp_of(F, ee[None], H[:, None]) * (F < 15000)
    turn = torch.cumsum(up(ff[None])[0].double() / RATE, 0)
    ph = T(r.uniform(0, 1, len(H)))[:, None]
    w = 0
    for i in range(0, len(H), 24):
        w = w + (up(A[i : i + 24]) * torch.sin(2 * np.pi * ((H[i : i + 24, None].double() * turn) % 1 + ph[i : i + 24]).float())).sum(0)
    return w * up(ee[None])[0]


def line(r, notes, s, slide=0.0, rate=(4.5, 6.5), depth=(0, 0.5), rise=(0.02, 0.1), fall=0.06, swell=0.3):
    """Pitch and loudness of each note, 200 a second: [(start in s, Hz, env)]"""
    out, hz, much, a = [], r.uniform(*rate), r.uniform(*depth), r.uniform(*rise)
    for b, d, n, v, _ in notes:
        L = max(12, int((d * s + fall * 2) * 200))
        t = np.arange(L) / 200
        p = n + much * np.clip(t * 3 - 0.5, 0, 1) * np.sin(2 * np.pi * hz * t + r.uniform(0, 6)) - slide * r.choice([0, 1, 1]) * np.exp(-t * r.uniform(12, 40)) + r.normal() * 0.04
        e = np.clip(t / a, 0, 1) * np.exp(-np.clip(t - d * s, 0, None) / fall * 2) * (1 + swell * np.sin(np.pi * np.clip(t / max(d * s, 0.05), 0, 1)) * r.uniform(-0.5, 1))
        out.append((b * s, 440 * 2 ** ((p - 69) / 12), e * (v / 127) ** 1.3))
    return out


def one_at_a_time(notes):
    notes = sorted({round(n[0], 3): n for n in notes}.values())
    return [(b, min(d, (notes[i + 1][0] if i + 1 < len(notes) else 1e9) - b), *q) for i, (b, d, *q) in enumerate(notes)]


# ---- what is done to a whole recording ----


def amplifier(x, r, gain):
    """Distortion, then a loudspeaker's tone."""
    x = x / (x.abs().max() + 1e-6) * gain
    bias = r.uniform(0, 0.3)
    y = torch.tanh(x + bias) - np.tanh(bias)
    low, high = r.uniform(60, 130), r.uniform(3000, 6500)
    p = peaks(r, 4, 200, 4000, 5)
    return shape(y, lambda F: p(F) / (1 + (F / high) ** 6) * (F / low) ** 2 / (1 + (F / low) ** 2))


def moved(x, r, ms, hz, deep):
    """Chorus or a turning loudspeaker: a copy whose delay goes up and down."""
    n = len(x)
    t = torch.arange(n, device=DEV) / RATE
    d = (ms + deep * torch.sin(2 * np.pi * hz * t + r.uniform(0, 6))) * RATE / 1000
    at = (torch.arange(n, device=DEV) - d).clamp(min=0)
    i = at.long().clamp(max=n - 2)
    return x[i] * (1 - at + i) + x[i + 1] * (at - i)


def trembling(x, r, hz, deep):
    t = torch.arange(len(x), device=DEV) / RATE
    return x * (1 - deep * (0.5 + 0.5 * torch.sin(2 * np.pi * hz * t + r.uniform(0, 6))))


# ---- the instruments ----


def guitar(r, notes, s):
    kind = r.choice(["nylon", "steel", "clean", "clean", "drive", "drive", "banjo", "sitar", "harp"])
    out = torch.zeros(N, device=DEV)
    pick, hand = r.uniform(0.07, 0.35), r.uniform(0.08, 0.3)
    tilt = {"nylon": r.uniform(1.3, 1.9), "harp": r.uniform(1.4, 2.0), "banjo": r.uniform(0.5, 0.9), "sitar": r.uniform(0.4, 0.8)}.get(kind, r.uniform(0.8, 1.5))
    slow = {"banjo": 5.0, "harp": 0.9, "nylon": 1.6, "sitar": 1.0, "drive": 0.6}.get(kind, 1.0) * r.uniform(0.6, 1.6)
    B, mute = 10 ** r.uniform(-4.5, -3.7), r.random() < 0.25 and kind in ("clean", "drive", "steel")
    h = np.arange(1, 61)
    bend = kind in ("drive", "sitar", "clean") and r.random() < 0.4
    for i, (b, d, n, v, _) in enumerate(notes):
        f = 440 * 2 ** ((n + r.normal() * 0.03 - 69) / 12)
        a = np.abs(np.sin(np.pi * h * (pick + r.normal() * 0.01))) * h**-tilt * (v / 127) ** (0.02 * h + 0.6)
        if kind in ("clean", "drive"):
            a = a * np.abs(np.sin(np.pi * h * hand)) ** 0.7
        rate = slow * (0.5 + f / 300) * (0.35 + 0.02 * h + 0.0012 * h**2)
        if kind == "sitar":  # the bridge keeps giving energy to the high partials
            rate = slow * (0.5 + f / 400) * (1.0 - 0.6 * np.exp(-((h - 9) / 6) ** 2))
        if mute:
            rate = rate + 9 + 0.5 * h
        w = struck(f, h * np.sqrt(1 + B * h**2), a, rate, d * s, r, 0.001, r.uniform(0.02, 0.12), 3.5)
        click = noise(int(0.006 * RATE), r) * torch.linspace(1, 0, int(0.006 * RATE), device=DEV) * 0.03
        # A strum: the strings one after the other.
        put(out, b * s + (r.uniform(0, 0.03) if i and notes[i - 1][0] == b else 0), w)
        put(out, b * s, click * (v / 127))
    if bend:
        out = moved(out, r, 8, r.uniform(3, 6), r.uniform(0.1, 0.4))
    if kind == "drive":
        return amplifier(out, r, 10 ** r.uniform(0.5, 1.9))
    if kind == "clean":
        out = amplifier(out, r, r.uniform(0.3, 2))
        if r.random() < 0.4:
            out = out + moved(out, r, r.uniform(8, 20), r.uniform(0.3, 2), r.uniform(1, 4)) * 0.8
        return trembling(out, r, r.uniform(4, 8), 0.7) if r.random() < 0.2 else out
    return shape(out, peaks(r, 8, 90, 5000, 8))


def bass(r, notes, s):
    kind = r.choice(["finger", "finger", "pick", "upright", "synth", "synth", "deep", "deep", "fm"])
    out = torch.zeros(N, device=DEV)
    h = np.arange(1, 61)
    if kind in ("finger", "pick", "upright"):
        pick, tilt = r.uniform(0.08, 0.3), {"finger": r.uniform(1.5, 2.3), "pick": r.uniform(0.9, 1.4), "upright": r.uniform(1.6, 2.4)}[kind]
        slow = r.uniform(0.5, 1.4) * (2.5 if kind == "upright" else 1)
        for b, d, n, v, _ in notes:
            f = 440 * 2 ** ((n - 69) / 12)
            a = np.abs(np.sin(np.pi * h * pick)) * h**-tilt * (v / 127) ** (0.05 * h + 0.6)
            put(out, b * s, struck(f, h * np.sqrt(1 + 2e-4 * h**2), a, slow * (0.8 + 0.09 * h + 0.004 * h**2), d * s, r, 0.004, 0.05))
            put(out, b * s, shape(noise(1024, r) * torch.linspace(1, 0, 1024, device=DEV), lambda F: 1 / (1 + (F / r_low) ** 4)) * 0.05 * (v / 127)) if (r_low := r.uniform(500, 3000)) else 0
        out = shape(out, peaks(r, 5, 60, 1500, 6))
        return amplifier(out, r, r.uniform(0.3, 5)) if kind != "upright" and r.random() < 0.6 else out
    if kind == "deep":  # a drum machine's long bass drum on a tune
        drop, fall, gain = r.uniform(3, 18), r.uniform(0.3, 1.5), 10 ** r.uniform(-0.3, 0.9)
        for b, d, n, v, _ in one_at_a_time(notes):
            t = np.arange(int(min(d * s + 0.1, 3) * 200) + 8) / 200
            f = 440 * 2 ** ((n + drop * np.exp(-t * 45) - 69) / 12)
            e = np.exp(-t / fall) * np.clip((t[-1] - t) * 30, 0, 1) * np.clip(t * 400, 0, 1)
            put(out, b * s, held(f, e * v / 127, lambda F, E, H: torch.ones_like(F), r, [1]))
        out = torch.tanh(out * gain)
        return shape(out, lambda F: 1 / (1 + (F / r_cut) ** 4)) if (r_cut := r.uniform(400, 5000)) else out
    return analog(r, one_at_a_time(notes), s, low=True, fm=kind == "fm")


def piano(r, notes, s):
    kind = r.choice(["piano"] * 5 + ["tine"] * 3 + ["reed", "fm", "fm", "harpsichord", "harpsichord", "clavinet", "clavinet"])
    out = torch.zeros(N, device=DEV)
    h = np.arange(1, 51)
    hard, B0, slow = r.uniform(0.6, 1.6), 10 ** r.uniform(-4, -3.2), r.uniform(0.6, 1.8)
    peak, tine = r.uniform(0.05, 0.5), r.choice([6.2, 7.0, 10.0, 14.0]) * r.uniform(0.98, 1.02)
    pick = r.uniform(0.06, 0.2)
    for b, d, n, v, _ in notes:
        f = 440 * 2 ** ((n - 69) / 12)
        q = v / 127
        if kind == "piano":
            B = B0 * 2 ** ((n - 60) / 10)
            a = np.exp(-h * f / (1500 * hard + 3500 * q**2)) * np.abs(np.sin(np.pi * h / 8)) ** 0.5 / h**0.5
            rate = slow * (0.4 + f / 900) * (1 + 0.12 * h)
            ra = h * np.sqrt(1 + B * h**2)
            # Strings that die quickly together, and what is left of them.
            w = struck(f, np.r_[ra, ra * 1.0006, ra * 0.9995], np.r_[a, 0.5 * a, 0.35 * a], np.r_[rate * 3.5, rate, rate * 0.7], d * s, r, 0.003, r.uniform(0.05, 0.25))
            k = int(0.05 * RATE)
            thump = shape(noise(k, r), lambda F: 1 / (1 + (F / 350) ** 4)) * torch.exp(-torch.arange(k, device=DEV) / RATE * 90) * 0.15 * q
            put(out, b * s, thump)
        elif kind in ("tine", "reed"):
            a, rate = np.array([1, 0.12 * q * 2, 0.35 * q**2]), slow * np.array([0.8, 1.6, 14])
            w = struck(f, [1, 2, tine], a, rate, d * s, r, 0.002, 0.07)
            g = (3 if kind == "reed" else 1.2) * q * 2
            w = ((w + peak) * g).tanh() - np.tanh(peak * g)
            w = shape(w, lambda F: F / (F + 60))
        elif kind == "fm":
            n_ = int(min(d * s + 0.4, 3.5) * RATE)
            t = torch.arange(n_, device=DEV) / RATE
            m1 = q * 1.4 * torch.exp(-t * 2.5) * torch.sin(2 * np.pi * f * t)
            m2 = q * 0.6 * torch.exp(-t * 9) * torch.sin(2 * np.pi * f * 14 * t) * (f * 14 < 14000)
            w = (torch.sin(2 * np.pi * f * t + m1) * torch.exp(-t * slow) + 0.6 * torch.sin(2 * np.pi * f * 1.002 * t + m2) * torch.exp(-t * slow * 1.5)) * gate(t, d * s, 0.002, 0.07) * q
        else:
            a = np.abs(np.sin(np.pi * h * pick)) * h ** (-0.7 if kind == "harpsichord" else -0.9) * 0.6
            ra = h * np.sqrt(1 + 1e-4 * h**2)
            if kind == "harpsichord" and tine > 8:
                ra, a = np.r_[ra, ra * 2.001], np.r_[a, 0.5 * a]
            rate = slow * (1.2 + 0.05 * ra) * (1 + f / 800)
            w = struck(f, ra, a, rate, d * s, r, 0.0008, 0.03)
            if kind == "clavinet":
                w = w * (0.4 + q)
        put(out, b * s, w)
    if kind == "piano":
        return shape(out, peaks(r, 10, 80, 6000, 5))
    if kind in ("tine", "reed", "fm"):
        out = amplifier(out, r, r.uniform(0.3, 2.5)) if r.random() < 0.5 else out
        if r.random() < 0.5:
            out = trembling(out, r, r.uniform(3, 7), r.uniform(0.2, 0.8))
        return out + moved(out, r, r.uniform(8, 20), r.uniform(0.3, 1.5), r.uniform(1, 3)) * 0.8 if r.random() < 0.4 else out
    if kind == "clavinet":
        out = amplifier(out, r, r.uniform(0.5, 6))
    return shape(out, peaks(r, 6, 150, 5000, 7))


def organ(r, notes, s):
    kind = r.choice(["bars", "bars", "bars", "pipes", "pipes", "reeds", "reeds", "combo"])
    out = torch.zeros(N, device=DEV)
    h = np.arange(1, 41)
    if kind == "bars":
        ra = np.array([0.5, 1.5, 1, 2, 3, 4, 5, 6, 8])
        a = np.maximum(0, r.integers(-2, 9, 9)) / 8 * r.uniform(0.5, 1, 9)
        a[2] = max(a[2], 0.5)
    elif kind == "pipes":
        stops = r.choice([0.5, 1, 2, 3, 4, 6], int(r.integers(2, 5)), replace=False)
        ra = np.concatenate([h[:12] * q for q in stops])
        a = np.concatenate([h[:12] ** -r.uniform(1, 3) for _ in stops])
    elif kind == "reeds":
        off = r.uniform(0, 0.008)
        ra, a = np.r_[h, h * (1 + off), h * (2 if r.random() < 0.5 else 1 - off)], np.tile(h ** -r.uniform(0.5, 1.2) * (1 + 0.6 * np.cos(np.pi * h * r.uniform(0.1, 0.9))), 3) * 0.6
    else:
        ra, a = h * 1.0, np.where(h % 2, 1, r.uniform(0, 1)) / h ** r.uniform(0.7, 1.3)
    a = a / np.sqrt((a**2).sum())
    rise, fall, click = (r.uniform(0.02, 0.1), 0.1, 0.02) if kind in ("pipes", "reeds") else (0.003, 0.012, r.uniform(0, 0.1))
    for b, d, n, v, _ in notes:
        f = 440 * 2 ** ((n - 69) / 12)
        put(out, b * s, struck(f, ra, a, np.full(len(ra), 0.01), d * s, r, rise, fall, 8) * (0.7 + 0.3 * v / 127))
        k = int(0.012 * RATE)
        put(out, b * s, shape(noise(k, r), lambda F: F / 2000 / (1 + (F / 3000) ** 3)) * torch.linspace(1, 0, k, device=DEV) * click)
    if kind == "bars":
        if r.random() < 0.6:
            out = amplifier(out, r, 10 ** r.uniform(-0.5, 1.2))
        if r.random() < 0.7:  # the turning loudspeaker
            hz = r.choice([r.uniform(0.6, 1.2), r.uniform(5.5, 7.5)])
            out = trembling(moved(out, r, 3, hz, r.uniform(0.15, 0.5)), r, hz, r.uniform(0.2, 0.6))
    elif kind == "reeds":
        out = shape(trembling(out, r, r.uniform(0.2, 1), 0.4), peaks(r, 6, 400, 5000, 8))
    elif kind == "combo":
        out = trembling(out, r, r.uniform(5, 7), r.uniform(0, 0.4))
    return out


BARS = {  # partials of struck things, how loud, and how much quicker the higher ones die
    "glockenspiel": ([1, 2.756, 5.404, 8.933], [1, 0.5, 0.25, 0.1], 0.8, 1.2),
    "vibraphone": ([1, 3.98, 10.2, 17], [1, 0.25, 0.08, 0.03], 0.45, 2.5),
    "marimba": ([1, 3.95, 9.9, 16], [1, 0.25, 0.06, 0.02], 4.5, 2.5),
    "xylophone": ([1, 3.0, 6.1, 10.2], [1, 0.6, 0.3, 0.1], 7.0, 1.5),
    "tubular": ([0.5, 1.0, 1.51, 2.02, 2.62, 3.3, 4.1, 5.0], [0.2, 0.7, 0.9, 1, 0.6, 0.4, 0.25, 0.2], 0.5, 1.0),
    "church": ([0.5, 1.0, 1.19, 1.5, 2.0, 2.52, 3.01, 4.16, 5.4], [0.5, 0.6, 0.6, 0.3, 1, 0.3, 0.4, 0.3, 0.2], 0.35, 1.0),
    "box": ([1, 6.27, 17.5], [1, 0.35, 0.1], 1.6, 1.8),
    "kalimba": ([1, 5.9, 2.0, 16], [1, 0.15, 0.12, 0.05], 2.5, 3.0),
    "steelpan": ([1, 2.0, 3.01, 4.02, 5.1, 6.3], [1, 0.8, 0.45, 0.3, 0.2, 0.15], 2.2, 0.7),
    "celesta": ([1, 2.0, 4.1, 6.5], [1, 0.25, 0.2, 0.05], 1.4, 1.5),
}


def bells(r, notes, s):
    k = r.choice([*BARS, "glockenspiel", "vibraphone", "marimba", "xylophone", "fm"])
    out = torch.zeros(N, device=DEV)
    hard, slow = r.uniform(0.5, 1.8), r.uniform(0.6, 1.7)
    mod, index = r.choice([1.41, 3.5, 7.0, 2.76, 3.99]), r.uniform(1, 5)
    free = r.random() < 0.7
    for b, d, n, v, _ in notes:
        f = 440 * 2 ** ((n - 69) / 12)
        if k == "fm":
            t = torch.arange(int(2.5 * RATE), device=DEV) / RATE
            w = torch.sin(2 * np.pi * f * t + index * torch.exp(-t * 3 * slow) * torch.sin(2 * np.pi * f * mod * t)) * torch.exp(-t * 1.8 * slow) * v / 127
        else:
            ra, a, rate, more = (np.array(q, float) for q in BARS[k])
            a = a * (v / 127) ** 0.8 * np.where(np.arange(len(a)) > 0, hard * (0.5 + v / 127), 1)
            up = rate * slow * (0.6 + f / 1500) * (1 + more * np.arange(len(ra)))
            # Two of each that are nearly alike: they beat.
            w = struck(f, np.r_[ra, ra * (1 + r.uniform(0, 0.002))], np.r_[a, 0.6 * a], np.r_[up, up], 9 if free else d * s, r, 0.001, 0.1, 4)
        c = int(0.004 * RATE)
        put(out, b * s, w)
        put(out, b * s, noise(c, r) * torch.linspace(1, 0, c, device=DEV) * 0.04 * hard * v / 127)
    if k == "vibraphone" and r.random() < 0.7:
        out = trembling(out, r, r.uniform(3, 7), r.uniform(0.3, 0.9))
    if k == "steelpan":
        out = (out * 1.5).tanh()
    return out


def breath(r, w_env, centre, wide, at, out, much):
    n = len(w_env) * RATE // 200
    e = torch.nn.functional.interpolate(T(w_env)[None, None], n, mode="linear")[0, 0]
    put(out, at, shape(noise(n, r), lambda F: torch.exp(-0.5 * ((F.clamp(min=20) / centre).log2() / wide) ** 2)) * e * much)


def brass(r, notes, s):
    # Where the horn's own resonance is, Hz.
    where, soft = {"trumpet": (1300, 1.0), "trombone": (600, 1.0), "horn": (400, 1.8), "tuba": (280, 1.8), "muted": (1800, 0.8)}[k := str(r.choice(["trumpet", "trumpet", "trombone", "trombone", "horn", "tuba", "muted"]))]
    where *= r.uniform(0.85, 1.2)
    out = torch.zeros(N, device=DEV)
    many = int(r.choice([1, 1, 2, 4]))
    bright, notes = r.uniform(0.6, 1.8), notes if many > 1 else one_at_a_time(notes)
    for j in range(many):
        sharp = 2 ** (r.normal() * 0.06 / 12)
        for b, f, e in line(r, notes, s, slide=r.choice([0, 0.6, 1.5]), depth=(0, 0.35), rise=(0.02, 0.09), fall=0.05, swell=0.5):
            f = f * sharp
            # Louder is brighter: the partials above come in later and go sooner.
            def amp(F, E, H):
                top = where * bright * (0.7 + 3.5 * E**1.5)
                return torch.exp(-F / (top * 1.6)) * (1 / (1 + (where * 0.7 / F.clamp(min=20)) ** 2)) * (1 + 1.2 * torch.exp(-0.5 * ((F / where).log2() / 0.4) ** 2)) * (F / 200) ** (0.3 / soft)
            put(out, b + r.uniform(0, 0.02) * (many > 1), held(f, e, amp, r))
            if r.random() < 0.6:
                breath(r, e * np.exp(-np.arange(len(e)) / 12), 1500, 1.0, b, out, 0.03)
    return shape(out, peaks(r, 3, 900, 5000, 8 if k == "muted" else 3))


def woodwind(r, notes, s):
    k = str(r.choice(["flute", "flute", "flute", "recorder", "pan", "clarinet", "clarinet", "oboe", "bassoon", "sax", "sax", "sax"]))
    out = torch.zeros(N, device=DEV)
    many = int(r.choice([1, 1, 1, 3]))
    notes = notes if many > 1 else one_at_a_time(notes)
    tilt = r.uniform(0.8, 1.3)
    form = {"oboe": [(1100, 0.3, 6), (2900, 0.3, 3)], "bassoon": [(480, 0.35, 6), (1150, 0.3, 2)], "sax": [(r.uniform(450, 900), 0.5, 3), (r.uniform(1300, 2200), 0.4, 2)], "clarinet": [(1500, 0.6, 1.5)]}.get(k, [])
    air = {"flute": r.uniform(0.02, 0.12), "pan": r.uniform(0.15, 0.4), "recorder": 0.02, "sax": r.uniform(0, 0.08)}.get(k, 0.01)

    def amp(F, E, H):
        if k in ("flute", "recorder", "pan"):
            a = torch.where(H == 1, torch.ones_like(F), (0.5 + 0.5 * E) * H ** (-2.2 * tilt)) * (0.3 if k == "pan" and True else 1) ** ((H > 1) * 1.0)
            return a
        if k == "clarinet":
            a = torch.where(H % 2 == 1, torch.ones_like(F), torch.full_like(F, 0.12)) * torch.exp(-F / (1500 * tilt + 1500 * E))
        else:
            a = torch.exp(-F / (1600 * tilt + 2200 * E)) * 0.6
        for c, w, m in form:
            a = a * (1 + m * torch.exp(-0.5 * ((F / c).log2() / w) ** 2))
        return a

    for j in range(many):
        sharp = 2 ** (r.normal() * 0.06 / 12)
        for b, f, e in line(r, notes, s, slide=r.choice([0, 0.3, 1.2]) if k == "sax" else r.choice([0, 0.2]), rate=(4.5, 6), depth=(0, 0.35), rise=(0.02, 0.08), fall=0.05):
            if r.random() < 0.5:
                e = e * (1 + 0.25 * np.sin(2 * np.pi * 5 * np.arange(len(e)) / 200))
            put(out, b, held(f * sharp, e, amp, r))
            breath(r, e * (0.5 + np.exp(-np.arange(len(e)) / 10)), float(np.median(f)) * 2.5, 1.0, b, out, air)
    if k == "sax" and r.random() < 0.3:
        out = (out / (out.abs().max() + 1e-6) * 4).tanh()
    return out


def strings(r, notes, s):
    many = int(r.choice([1, 1, 2, 5]))
    out = torch.zeros(N, device=DEV)
    how = r.choice(["bowed", "bowed", "bowed", "tremolo", "short"])
    notes = notes if many > 1 else one_at_a_time(notes)
    if how == "short":
        notes = [(b, min(d, r.uniform(0.15, 0.35)), n, v, c) for b, d, n, v, c in notes]
    body, tilt, cut = peaks(r, 12, 200, 5000, 9), r.uniform(0.7, 1.2), r.uniform(2500, 7000)
    amp = lambda F, E, H: H**-tilt / (1 + (F / cut) ** 2)
    for j in range(many):
        sharp = 2 ** (r.normal() * 0.07 / 12)
        for b, f, e in line(r, notes, s, slide=r.choice([0, 0, 0.5, 1.5]), rate=(4.8, 6.8), depth=(0.05, 0.5), rise=(0.03, 0.25) if how == "bowed" else (0.02, 0.05), fall=r.uniform(0.05, 0.2), swell=0.5):
            if how == "tremolo":
                e = e * (0.45 + 0.55 * np.abs(np.sin(np.pi * r.uniform(9, 14) * np.arange(len(e)) / 200 + r.uniform(0, 3))))
            put(out, b + r.uniform(0, 0.03) * (many > 1), held(f * sharp, e * (1 + 0.06 * r.normal(size=len(e))), amp, r))
            breath(r, e, 2500, 1.2, b, out, 0.012 * r.uniform(0.3, 2))
    return shape(out, lambda F: body(F) * F / (F + 150))


def analog(r, notes, s, low=False, fm=False):
    """An oscillator through a filter that opens and closes."""
    out = torch.zeros(N, device=DEV)
    wave = str(r.choice(["saw", "saw", "square", "pulse", "many", "sync"] if not low else ["saw", "square", "pulse"]))
    w = r.uniform(0.05, 0.45)
    pad = not low and r.random() < 0.3
    cut0, much, fall, res = 2 ** r.uniform(6.5 if low else 8, 9.5 if low else 12.5), r.uniform(0, 5), r.uniform(0.05, 0.8), r.choice([0, 1, 3, 7]) * r.uniform(0.5, 1)
    steep, lfo, lhz, keep = r.choice([1, 2]), r.choice([0, 0, r.uniform(0.3, 2)]), r.choice([r.uniform(0.1, 1), r.uniform(2, 9)]), r.choice([0.2, 0.6, 1])
    glide, last = r.choice([0, 0, 0.05]), None
    copies = int(r.choice([1, 1, 2] if low else [1, 2, 5 if wave == "many" else 3]))
    ratio, index = r.choice([1, 2, 0.5, 3, 1.41]), r.uniform(0.5, 6)
    for b, d, n, v, _ in notes:
        L = max(12, int((d * s + (0.6 if pad else 0.08)) * 200))
        t = np.arange(L) / 200
        p = n + (last - n if last is not None and glide else 0) * np.exp(-t / max(glide, 1e-3)) + (0.15 * np.sin(2 * np.pi * 5.5 * t) if keep == 0.6 and not low else 0)
        last = n
        rise = r.uniform(0.1, 0.5) if pad else 0.004
        e = np.clip(t / rise, 0, 1) * np.exp(-np.clip(t - d * s, 0, None) / (0.25 if pad else 0.03)) * (keep + (1 - keep) * np.exp(-t / fall)) * v / 127
        f = 440 * 2 ** ((p - 69) / 12)
        cut = T(cut0 * 2 ** (much * np.exp(-t / fall) * v / 127 + lfo * np.sin(2 * np.pi * lhz * (t + b * s))))

        def amp(F, E, H):
            a = {"saw": 1 / H, "many": 1 / H, "square": (H % 2) / H, "sync": 1 / H * (1 + 2 * torch.exp(-0.5 * ((H - 7) / 2) ** 2))}.get(wave, torch.sin(np.pi * H * w).abs() / H)
            q = F / cut[None]
            return a / (1 + q ** (2 * steep)) * (1 + res * torch.exp(-0.5 * (q.clamp(min=1e-3).log2() / 0.15) ** 2))

        if fm:
            k = L * RATE // 200
            up = lambda q: torch.nn.functional.interpolate(T(q)[None, None], k, mode="linear")[0, 0]
            turn = torch.cumsum(up(f).double() / RATE, 0)
            y = torch.sin(2 * np.pi * (turn % 1).float() + index * up(np.exp(-t / fall)) * torch.sin(2 * np.pi * ((turn * ratio) % 1).float())) * up(e)
            put(out, b * s, y)
            continue
        for c in range(copies):
            put(out, b * s, held(f * 2 ** ((c - (copies - 1) / 2) * r.uniform(0.03, 0.12) / 12), e, amp, r) / copies**0.5)
        if low and r.random() < 0.5:
            put(out, b * s, held(f / (2 if n > 36 else 1), e, lambda F, E, H: torch.ones_like(F) * 0.6, r, [1]))
    if r.random() < 0.35:
        out = (out / (out.abs().max() + 1e-6) * 10 ** r.uniform(0, 1.2)).tanh()
    if r.random() < 0.3 and not low:
        out = out + moved(out, r, r.uniform(5, 20), r.uniform(0.2, 2), r.uniform(1, 4))
    return out


def synth(r, notes, s):
    if r.random() < 0.2:
        return analog(r, notes, s, fm=True)
    if r.random() < 0.15:  # quick broken chords, as in old computer games
        notes = [(b + i * 0.0625, 0.06, n + int(k), v, c) for b, d, n, v, c in one_at_a_time(notes) for i, k in zip(range(int(d * 16)), np.tile([0, 4, 7, 12], 99))]
        return analog(r, notes[:160], s)
    return analog(r, notes, s)


def drums(r, notes, s):
    """A drum machine. `notes` as General MIDI has them on channel 10."""
    out, made = torch.zeros(N, device=DEV), {}
    t = torch.arange(RATE, device=DEV) / RATE

    def hit(n):
        u = lambda a, b: float(r.uniform(a, b))
        if n in (35, 36):
            f = u(40, 65) * (1 + u(2, 7) * torch.exp(-t * u(20, 70)))
            y = torch.sin(2 * np.pi * torch.cumsum(f, 0) / RATE) * torch.exp(-t * u(4, 16)) + noise(RATE, r) * torch.exp(-t * u(200, 600)) * u(0, 0.4)
            return (y * u(1, 4)).tanh()
        if n in (38, 40, 37):
            y = torch.sin(2 * np.pi * u(160, 240) * t) * torch.exp(-t * u(15, 40)) * u(0.2, 1) + shape(noise(RATE, r), lambda F: F / (F + u(300, 3000))) * torch.exp(-t * u(10, 35)) * u(0.4, 1)
            return y if n != 37 else shape(noise(RATE, r), peaks(r, 3, 800, 4000, 25)) * torch.exp(-t * u(60, 150)) * 0.3
        if n in (42, 44, 46, 49, 51, 54, 70, 82):
            fall = {42: u(30, 90), 44: u(40, 100), 46: u(5, 12), 49: u(1.5, 4), 51: u(3, 7), 54: u(12, 25), 70: u(25, 60), 82: u(20, 50)}[n]
            metal = sum(torch.sign(torch.sin(2 * np.pi * q * k0 * t)) for q in (2, 3.0, 4.16, 5.43, 6.79, 8.21)) / 6 if r.random() < 0.5 and (k0 := u(35, 60)) else noise(RATE, r)
            y = shape(metal, lambda F: (F / u(5000, 9000)) ** 2 / (1 + (F / 7000) ** 2)) * torch.exp(-t * fall)
            return y * (1 - torch.exp(-t * u(100, 400))) if n in (70, 82) else y
        if n == 39:
            e = sum(torch.exp(-(t - q).clamp(min=0) * 180) * (t >= q) for q in (0, 0.011, 0.022)) + torch.exp(-(t - 0.03).clamp(min=0) * u(12, 30)) * (t >= 0.03)
            return shape(noise(RATE, r), peaks(r, 2, 900, 2000, 22)) * e * 0.3
        if n == 56:
            return (torch.sign(torch.sin(2 * np.pi * 540 * t)) + torch.sign(torch.sin(2 * np.pi * 800 * t))) * torch.exp(-t * u(8, 25)) * 0.2
        f = {41: 80, 45: 110, 48: 150, 50: 190, 60: 340, 61: 250, 64: 200, 69: 1500}.get(n, 300) * u(0.8, 1.25) * (1 + u(0.1, 1) * torch.exp(-t * 30))
        return torch.sin(2 * np.pi * torch.cumsum(f, 0) / RATE) * torch.exp(-t * u(6, 25)) + noise(RATE, r) * torch.exp(-t * u(80, 300)) * u(0, 0.3)

    for b, _, n, v, _ in notes:
        if n not in made:
            made[n] = hit(n)
            made[n] = made[n] / (made[n].abs().max() + 1e-6) * float(r.uniform(0.5, 1)) * (0.5 if n in (42, 44, 46, 51, 54, 70, 82) else 1)
        put(out, b * s, made[n] * (v / 127) ** 1.5)
    if r.random() < 0.4:
        out = (out * 10 ** r.uniform(0, 0.8)).tanh()
    if r.random() < 0.2:  # few bits and a low rate, as in old samplers
        k = int(r.choice([2, 3]))
        out = (out[::k].repeat_interleave(k)[:N] * 40).round() / 40
    return out


ALL = {"Drums": drums, "Strings": strings, "Guitar": guitar, "Bass": bass, "Piano": piano, "Organ": organ, "Bells": bells, "Brass": brass, "Woodwind": woodwind, "Synth": synth}


# ---- the training sounds ----


def fit(x):
    x = np.pad(x, (0, max(0, LONG * RATE - len(x))))[: LONG * RATE]
    return (x / (np.abs(x).max() + 1e-6) * 0.5 * 32767).astype(np.int16)


def save(name, x):
    os.makedirs(BANK, exist_ok=True)
    np.save(f"{BANK}/{name}.npy", np.stack(x))
    print(name, len(x), flush=True)


def font_clip(job):
    family, i = job
    r = np.random.default_rng([FAMILIES.index(family), i])
    font, tmp = ["fluid", "tim"][i % 2], f"{BANK}/tmp-{family}-{i}"
    if family == "Drums":
        return fit(play(*beat(r), int(r.choice(KITS)), 9, font, tmp))
    if family == "Voice" and i % 8:
        return fit(sing(r))
    p, own, usual = PROGRAMS[family]
    k = int(r.choice(p))
    return fit(play(*tune(r, *own.get(k, usual)), k, 0, font, tmp))


def speech(n):
    """Reading, and made speech in 7 languages."""
    r = np.random.default_rng(7)
    # LIBRIVOX: a folder with a folder of MP3 files for each LibriVox book.
    book = glob.glob(os.path.join(os.environ["LIBRIVOX"], "*/*.mp3"))
    made = glob.glob(f"{lib.MADE}/speech/*.wav")
    out = []
    while len(out) < n:
        if len(out) % 2 and made:
            x = np.concatenate([lib.read(f, RATE) for f in r.choice(made, 4)])
        else:
            x = lib.read(str(r.choice(book)), RATE, float(r.uniform(20, 400)), LONG)
        if np.abs(x).max() > 0.01:
            out.append(fit(x))
    return out


def fonts():
    from multiprocessing import Pool

    os.makedirs(BANK, exist_ok=True)
    with Pool(6) as p:
        for f in FAMILIES:
            save(f"{f}-font", p.map(font_clip, [(f, i) for i in range(240)], chunksize=4))
    save("Voice-speech", speech(160))


def made():
    for f, make in ALL.items():
        out = []
        for i in range(300):
            r = np.random.default_rng([100 + FAMILIES.index(f), i])
            notes, tempo = beat(r) if f == "Drums" else tune(r, *PROGRAMS[f][2])
            x = make(r, notes, 60 / tempo[0][1]).cpu().numpy()
            if np.isfinite(x).all() and np.abs(x).max() > 1e-5:
                out.append(fit(x))
        save(f"{f}-made", out)


def sung(r, files, n):
    """n samples of one singer: a part of a song, or exercises one after the other."""
    songs = [f for f in files if "/excerpts/" in f]
    rare = [k for k in files if any(q in k for q in ("vocal_fry", "lip_trill", "trillo"))]
    some = songs if songs and r.random() < 0.4 else [f for f in files if f not in songs and (f not in rare or r.random() < 0.3)]
    out, have = [], 0
    while have < n:
        x = lib.read(some[r.integers(len(some))], RATE)
        if len(x) < 8000:
            continue
        e = np.convolve(np.abs(x), np.ones(1600) / 1600, "same")
        k = np.where(e > 0.02 * e.max())[0]
        x = x[max(0, k[0] - 1600) : k[-1] + 1600]
        if len(x) > n:
            a = int(r.integers(0, len(x) - n))
            x = x[a : a + n]
        out += [x / (rms(x) + 1e-6) * 0.06, np.zeros(int(r.uniform(0, 0.3) * RATE), np.float32)]
        have += len(x) + len(out[-1])
    return np.concatenate(out)[:n].astype(np.float32)


def rms(x):
    return np.sqrt((x**2).mean())


def others():
    """The recordings of the test, for each family but voices."""
    by = defaultdict(list)
    for q in json.load(open(f"{WORK}/real.json")):
        if q["split"] == "test" and q["family"] not in ("Voice", None) and q["samples"]:
            by[q["family"]].append(q["id"])
    return by


def behind(r, by, most):
    """A window of 1 to `most` families of `others` together."""
    y = np.zeros(WIN, np.float32)
    for f in r.choice(sorted(by), r.integers(1, most + 1), replace=False):
        for _ in range(20):  # not a silent part
            x = np.load(f"{WORK}/real/{by[f][r.integers(len(by[f]))]}.npy", mmap_mode="r")
            a = int(r.integers(0, max(1, len(x) - WIN)))
            x = x[a : a + WIN].astype(np.float32) / 32768
            if rms(x) > 2e-3:
                break
        y[: len(x)] += x / (rms(x) + 1e-4) * 10 ** (r.uniform(-8, 2) / 20)
    return y


def vocal():
    # Not breathing in, and not the words spoken.
    files = {s: [f for f in sorted(glob.glob(f"{VOCALSET}/{s}/*/*/*.wav")) if "inhaled" not in f and "spoken" not in f] for s in sorted(os.listdir(VOCALSET)) if s.startswith(("male", "female"))}
    r = np.random.default_rng(12)
    by, X, kind, db = others(), [], [], []
    for i in range(240):
        v = sung(r, files[HELD[i % 4]], WIN)
        y = behind(r, by, 4)
        v, y, g = v / rms(v), y / (rms(y) + 1e-6), r.uniform(-8, 6)
        for k, x in enumerate((v, v * 10 ** (g / 20) + y, y)):
            X.append(x / rms(x) * 0.06), kind.append(k), db.append(g)
    np.savez(f"{WORK}/set-vocal.npz", mel=mels(X), kind=np.array(kind), db=np.array(db))
    r = np.random.default_rng(11)
    singers = [s for s in files if s not in HELD]
    save("Voice-vocal", [fit(sung(r, files[singers[i % 16]], LONG * RATE)) for i in range(576)])


# Free sets of recordings (CC BY 4.0, from zenodo.org), each in its own folder. README.md says
# which files of each.
SETS = os.path.expanduser("~/.cache/oversample-research/small-models/sets")
BRASS = {"tp", "fh", "fho", "bar", "tb", "tba"}  # the instruments of ChoraleBricks
KEYS = {n: i for i, n in enumerate("C C# D D# E F F# G G# A A# B".split())}


def key_of(name):
    """MIDI number of a note such as A#3."""
    return KEYS[name[:-1]] + 12 * (int(name[-1]) + 1)


def from_notes(r, notes, n, wide=2):
    """A tune of recorded notes: {MIDI number: [sound at RATE]}, not one that is mostly silent.
    It goes `wide` semitones past the lowest and the highest one."""
    best, least = None, 2
    for _ in range(8):
        x = tune_from(r, notes, n, wide)
        quiet = (np.abs(x[: n // 320 * 320].reshape(-1, 320)).max(1) < 0.01 * np.abs(x).max()).mean()
        if quiet < least:
            best, least = x, quiet
        if quiet < 0.3:
            break
    return best


def tune_from(r, notes, n, wide):
    """A note that is not there is the nearest one, played faster or slower."""
    have = np.array(sorted(notes))
    low, high = max(24, have[0] - wide), min(100, have[-1] + wide)
    tones, tempo = tune(r, int(low), int(high))
    if r.random() < 0.5:
        tones = one_at_a_time(tones)
    beat_s, out = 60 / tempo[0][1], np.zeros(n + 6 * RATE, np.float32)
    end = r.uniform(0.03, 0.25)
    for b, d, k, v, *_ in tones:
        near = int(have[np.abs(have - k).argmin()])
        x = notes[near][int(r.integers(len(notes[near])))]
        if k != near:
            at = np.arange(0, len(x) - 1, 2 ** ((k - near) / 12))
            x = np.interp(at, np.arange(len(x)), x).astype(np.float32)
        a = int(b * beat_s * RATE)
        x = x[: int((d * beat_s + end) * RATE)].copy()
        fade = min(len(x), int(end * RATE))
        if a >= n or not fade:
            continue
        x[-fade:] *= np.linspace(1, 0, fade) ** 2
        x = x[: len(out) - a]
        out[a : a + len(x)] += x / (np.abs(x).max() + 1e-6) * (v / 127) ** 1.5
    return out[:n]


def sound_of(x):
    """Without the silence before and after it."""
    k = np.where(np.abs(x) > 0.01 * np.abs(x).max())[0]
    return x[max(0, k[0] - 160) : k[-1] + 1] if len(k) else x[:0]


def cut(r, x, n):
    """A part of a recording that is not silent."""
    for _ in range(20):
        a = int(r.integers(0, max(1, len(x) - n)))
        w = x[a : a + n]
        if rms(w) > 0.2 * rms(x):
            break
    return np.pad(w, (0, n - len(w)))


def recorded():
    """What each set has: {family: ([ways to make a training sound], [the same for the test])}.
    A way is a function of (r, samples)."""
    from functools import lru_cache

    read = lru_cache(maxsize=600)(lambda p: lib.read(p, RATE))
    part = lambda files: lambda r, n: cut(r, read(files[r.integers(len(files))]), n)
    tune_of = lambda sets, wide=2: lambda r, n: from_notes(r, sets[r.integers(len(sets))], n, wide)
    ways = {f: ([], []) for f in FAMILIES}

    # Synthesizers: 40 presets of an analog one, and FM sounds that people made.
    presets = defaultdict(lambda: defaultdict(list))
    for p in sorted(glob.glob(f"{SETS}/syn_se1/wav/*.wav")):
        name = os.path.basename(p)[:-4].split("_")
        presets[int(name[3])][key_of(name[5])].append(sound_of(lib.read(p, RATE)))
    ways["Synth"][0].append(tune_of([q for k, q in presets.items() if k <= 30]))
    ways["Synth"][1].append(tune_of([q for k, q in presets.items() if k > 30]))
    # Their notes are in a list that is not used here: only the steps between them count.
    made = [{57: [sound_of(lib.read(p, RATE))]} for p in sorted(glob.glob(f"{SETS}/fm/wav/audio_long/*.wav"))]
    made = [q for q in made if len(q[57][0]) > 0.3 * RATE]
    ways["Synth"][0].append(tune_of(made[: len(made) * 3 // 4], 8))
    ways["Synth"][1].append(tune_of(made[len(made) * 3 // 4 :], 8))

    # Acoustic guitar: 6 players, of whom one is only in the test.
    takes = sorted(glob.glob(f"{SETS}/guitarset/wav/*_mic.wav"))
    ways["Guitar"][0].append(part([p for p in takes if not os.path.basename(p).startswith("05")]))
    ways["Guitar"][1].append(part([p for p in takes if os.path.basename(p).startswith("05")]))
    # Electric guitar: through an amplifier, and from the cable with one of the formulas here.
    electric = lambda what, how: part(sorted(glob.glob(f"{SETS}/guitar_techs/{what}/**/audio/{how}/*.wav", recursive=True)))

    def loud(way):
        def louder(r, n):
            x = torch.as_tensor(way(r, n), device=DEV)
            return amplifier(x, r, 10 ** r.uniform(-0.3, 1.6)).cpu().numpy()
        return louder

    pieces, tones = "P3_music", "P[12]_singlenotes"
    acoustic = ways["Guitar"][0][0]
    ways["Guitar"][0].extend([electric(pieces, "micamp"), acoustic, loud(electric(pieces, "directinput"))])
    ways["Guitar"][0].extend([electric(tones, "micamp"), acoustic, loud(electric(tones, "directinput"))])
    # Others, for the test.
    ways["Guitar"][1].append(part(sorted(glob.glob(f"{SETS}/egset12/*.wav"))))

    # Single notes of orchestral instruments and an accordion.
    single = defaultdict(lambda: defaultdict(lambda: defaultdict(list)))
    group = {"Brass": "Brass", "Winds": "Woodwind", "Strings": "Strings", "Keyboards": "Organ"}
    for p in sorted(glob.glob(f"{SETS}/tinysol/wav/**/*.wav", recursive=True)):
        family = next(f for g, f in group.items() if f"/{g}/" in p)
        name = os.path.basename(p)[:-4].split("-")
        single[family][name[0], name[3]][key_of(name[2])].append(sound_of(lib.read(p, RATE)))
    for f, q in single.items():
        ways[f][0].append(tune_of([k for k in q.values() if len(k) > 5]))

    # Chorales, each voice of them played by several wind instruments, one at a time. Two of
    # the ten are only in the test, but with the same players.
    songs = defaultdict(lambda: defaultdict(list))
    for p in sorted(glob.glob(f"{SETS}/choralebricks/wav/**/tracks_normalized/*.wav", recursive=True)):
        what = os.path.basename(p)[:-4].split("_")[1]
        songs[p.split("/")[-3]]["Brass" if what in BRASS else "Woodwind"].append(p)

    def together(names, f):
        """1 to 4 players of one piece at the same time."""
        def way(r, n):
            files = songs[names[r.integers(len(names))]][f]
            some = [read(p) for p in r.choice(files, min(len(files), int(r.choice([1, 1, 2, 3, 4]))), replace=False)]
            a = int(r.integers(0, max(1, min(map(len, some)) - n)))
            x = sum(w[a : a + n] * 10 ** (r.uniform(-6, 0) / 20) for w in some)
            return np.pad(x, (0, n - len(x)))
        return way

    names = sorted(songs)
    for f in ("Brass", "Woodwind") if names else ():
        ways[f][0].append(together(names[:-2], f))
        ways[f][1].append(together(names[-2:], f))
    return ways


def played():
    ways = recorded()
    r = np.random.default_rng(13)
    for f, (train, _) in ways.items():
        if train:
            save(f"{f}-played", [fit(train[i % len(train)](r, LONG * RATE)) for i in range(360)])
    # The test: each family alone, over 1 to 3 others of the owner's recordings, and these others.
    r = np.random.default_rng(14)
    by, X, kind, of = others(), [], [], []
    for f, (_, test) in ways.items():
        for i in range(160 if test else 0):
            v = test[i % len(test)](r, WIN)
            y = behind(r, {k: q for k, q in by.items() if k != f}, 3)
            v, y = v / (rms(v) + 1e-6), y / (rms(y) + 1e-6)
            for k, x in enumerate((v, v * 10 ** (r.uniform(-8, 6) / 20) + y, y)):
                X.append(x / rms(x) * 0.06), kind.append(k), of.append(FAMILIES.index(f))
    np.savez(f"{WORK}/set-played.npz", mel=mels(X), kind=np.array(kind), of=np.array(of))


def mels(X):
    """Windows -> mel [n, 128, 300], 64 at a time."""
    mel = lib.tag_model("cuda")[1]
    with torch.no_grad():
        return np.concatenate([mel(torch.as_tensor(np.stack(X[i : i + 64]), device="cuda", dtype=torch.float32))[..., :300].cpu().numpy() for i in range(0, len(X), 64)])


def cells(power):
    """Mel power [..., 128, 300] -> cells [..., 32, 75]."""
    s = power.shape
    return power.reshape(*s[:-2], 32, 4, 75, 4).mean((-1, -3))


def power(mel, x):
    """Mel power of x [..., samples]."""
    s = x.shape
    m = mel(x.reshape(-1, s[-1]))[..., :300]
    return (torch.exp(m * 5 - 4.5) - 1e-5).clamp(min=0).reshape(*s[:-1], 128, 300), m


def room(x, r):
    """An echo and another tone colour for each sound: x [N, samples]."""
    n = x.shape[-1]
    N = len(x)
    t = torch.arange(RATE, device=x.device) / RATE
    long = torch.rand(N, 1, device=x.device) * 0.6 + 0.05
    h = torch.randn(N, RATE, device=x.device) * torch.exp(-6.9 * t / long) * (torch.rand(N, 1, device=x.device) * 0.12) * (torch.rand(N, 1, device=x.device) < 0.6)
    h[:, 0] = 1
    X = torch.fft.rfft(x, n + RATE) * torch.fft.rfft(h, n + RATE)
    f = torch.linspace(0, 1, X.shape[-1], device=x.device)[None]
    k = torch.arange(1, 5, device=x.device)[None, :, None]
    shape = (torch.randn(N, 4, 1, device=x.device) * 0.5 * torch.cos(np.pi * k * f.sqrt()[:, None])).sum(1)
    y = torch.fft.irfft(X * torch.exp(shape), n + RATE)[:, :n]
    return y


# ---- the network ----

WIDE = int(os.environ.get("WIDE", 96))
TAKE = {3: 16, 6: 16, 12: 48, 16: 384}  # layers of mn04 and their channels: 32, 16, 8 and 4 rows


def network():
    """mn04 as it is, and a reading for each cell of 4 mel bands and 40 ms: how much of it
    each family has, and "other". And for a whole window which are there."""
    class Net(nn.Module):
        def __init__(self):
            super().__init__()
            m, self.mel, _, _ = lib.tag_model("cuda")
            self.body = m.features
            # Its classifier without the layers that take the mean.
            self.last = nn.Sequential(*[q for q in m.classifier if isinstance(q, (nn.Linear, nn.Hardswish))])
            n = WIDE
            self.into = nn.ModuleList([nn.Sequential(nn.Conv2d(c, n, 1), nn.BatchNorm2d(n)) for c in TAKE.values()])
            turn = lambda: [nn.Conv2d(n, n, 3, padding=1, groups=n), nn.BatchNorm2d(n), nn.Hardswish(), nn.Conv2d(n, n, 1), nn.BatchNorm2d(n), nn.Hardswish()]
            self.mixed = nn.ModuleList([nn.Sequential(*turn(), *turn()) for _ in range(3)])
            self.out = nn.Conv2d(n, K + 1, 1)
            many = 384 + 48 + n + 512
            self.there = nn.Sequential(nn.BatchNorm1d(many), nn.Dropout(0.3), nn.Linear(many, 128), nn.Hardswish(), nn.Dropout(0.3), nn.Linear(128, K))

        def layers(self, m):
            kept = {}
            for i, layer in enumerate(self.body):
                m = layer(m)
                if i in TAKE:
                    kept[i] = m
            return kept

        def forward(self, m):
            """m [N, 1, 128, 300] -> [N, 12, 32, 75] and [N, 11], before softmax and sigmoid."""
            return self.read(self.layers(m))

        def read(self, kept):
            y = self.into[3](kept[16])
            for i, layer in ((2, 12), (1, 6), (0, 3)):
                k = self.into[i](kept[layer])
                y = nn.functional.interpolate(y, scale_factor=2, mode="nearest")[..., : k.shape[2], : k.shape[3]] + k
                y = self.mixed[i](y)
            top = kept[16].mean((2, 3))
            seen = [top, kept[12].mean((2, 3)), y.mean((2, 3)), self.last[1](self.last[0](top))]
            return self.out(y), self.there(torch.cat(seen, 1))

    return Net().cuda()


def saved():
    net = network()
    net.load_state_dict(torch.load(NET), strict=False)
    return net.eval()


def mixes(data, N, gen):
    """N mixes of none to 6 families: parts [N, 12, WIN] ("other" last)."""
    P = np.zeros((N, K + 1, WIN), np.float32)
    p = np.array([1.2, 1.6, 1.1, 1.2, 1.1, 1.2, 1, 1, 1, 1, 1.1])
    for i in range(N):
        n = gen.choice(7, p=[0.03, 0.2, 0.22, 0.22, 0.17, 0.1, 0.06])
        for f in gen.choice(K, n, replace=False, p=p / p.sum()):
            for _ in range(1 + (gen.random() < 0.15)):
                d = data[FAMILIES[f]]
                d = d[gen.integers(len(d))]
                # Some are played faster or slower, and so higher or lower.
                v = 2 ** (gen.uniform(-4, 4) / 12) if gen.random() < 0.4 else 1.0
                L = int(WIN * v) + 2
                a = int(gen.integers(0, d.shape[1] - L))
                x = d[int(gen.integers(len(d)))][a : a + L].astype(np.float32) / 32768
                if v != 1.0:
                    at = np.arange(WIN) * v
                    j = at.astype(int)
                    q = (at - j).astype(np.float32)
                    x = x[j] * (1 - q) + x[j + 1] * q
                x = x[:WIN]
                P[i, f] += x / (rms(x) + 1e-3) * 0.06 * 10 ** (gen.uniform(-14, 4) / 20)
    P = torch.as_tensor(P, device="cuda")
    # Some parts are distorted a little, as in most recorded music.
    g = np.where(gen.random((N, K + 1, 1)) < 0.2, 10 ** gen.uniform(0.3, 1.5, (N, K + 1, 1)), 0)
    g = torch.as_tensor(g, device="cuda", dtype=torch.float32)
    P = torch.where(g > 0, torch.tanh(P * g * 5) / (g * 5 + 1e-9), P)
    # Each part gets a tone of its own: a random curve over the octaves.
    S = torch.fft.rfft(P)
    f = torch.linspace(0, RATE / 2, S.shape[-1], device="cuda")
    curve = torch.as_tensor(gen.normal(0, 2, (N * (K + 1), 1, 1, 11)), device="cuda", dtype=torch.float32)
    at = (torch.log2(f.clamp(20) / 20) / 9.65 * 2 - 1).expand(len(curve), 1, -1)
    db = torch.nn.functional.grid_sample(curve, torch.stack([at, torch.zeros_like(at)], -1), align_corners=True)
    P = torch.fft.irfft(S * 10 ** (db.view(N, K + 1, -1) / 20), WIN)
    del S, db
    t = torch.arange(WIN, device="cuda") / RATE
    for i in range(N):
        if gen.random() < 0.4:  # noise, crackle, waves of noise or hum
            E = torch.fft.rfft(torch.randn(WIN, device="cuda"))
            e = torch.fft.irfft(E * torch.linspace(1e-3, 1, len(E), device="cuda") ** gen.uniform(-1, 0.3), WIN)
            u = gen.random()
            if u < 0.15:
                e = e * (torch.rand(WIN, device="cuda") < 10 ** gen.uniform(-4, -2.5)) * 30
            elif u < 0.3:
                e = e * (1 + torch.sin(2 * np.pi * gen.uniform(0.2, 9) * t)) ** 2
            elif u < 0.4:
                e = sum(torch.sin(2 * np.pi * 50 * h * t) / h for h in range(1, 9))
            P[i, K] = e / (e.std() + 1e-6) * 0.06 * 10 ** (gen.uniform(-40, -5) / 20)
    P = room(P.reshape(-1, WIN), gen).reshape(P.shape)
    if gen.random() < 0.3:  # old or small recordings have no high frequencies
        S = torch.fft.rfft(P)
        f = torch.linspace(0, RATE / 2, S.shape[-1], device="cuda")
        P = torch.fft.irfft(S / (1 + (f / gen.uniform(3500, 13000)) ** 12), WIN)
    return P * torch.as_tensor(10 ** (gen.uniform(-22, 6, (N, 1, 1)) / 20), device="cuda", dtype=torch.float32)


def loss_of(net, P):
    own = cells(power(net.mel, P)[0])
    # What is seen is the mix: parts can cancel, so the shares are of the sum of powers.
    share = own / (own.sum(1, keepdim=True) + 1e-12)
    _, m = power(net.mel, P.sum(1))
    z, there = net(m[:, None])
    level = cells(m[:, None])[:, 0]
    w = torch.sigmoid((level - level.amax((1, 2), keepdim=True) + 1.6) * 4) + 0.02
    ce = -(share * z.log_softmax(1)).sum(1)
    here = (own[:, :K].amax((2, 3)) > 3e-3 * own.sum(1).amax((1, 2))[:, None]).float()
    return (ce * w).sum() / w.sum(), torch.nn.functional.binary_cross_entropy_with_logits(there, here)


def train():
    from concurrent.futures import ThreadPoolExecutor

    seed = int(os.environ.get("SEED", 1))
    torch.manual_seed(seed)
    data = {f: [np.load(p, mmap_mode="r") for p in (f"{BANK}/{f}-font.npy", f"{BANK}/{f}-made.npy") if os.path.exists(p)] for f in FAMILIES}
    # A quarter of the voices each: `sing`, people speaking. Half: real singing.
    data["Voice"] += [np.load(f"{BANK}/Voice-{k}.npy", mmap_mode="r") for k in ("speech", "vocal", "vocal")]
    # Recorded guitars and synthesizers: half of what is heard of the two families. With the
    # recordings of `played` for Brass, Woodwind, Strings and Organ too, 3 trainings found brass
    # in mixes less often (0.24, not 0.33) and nothing else clearly more often.
    for f in ("Guitar", "Synth"):
        data[f] += [np.load(f"{BANK}/{f}-played.npy", mmap_mode="r")] * 2
    net = network()
    fixed = lambda n: n.startswith(("body", "last", "mel"))
    new = [p for n, p in net.named_parameters() if not fixed(n)]
    for n, p in net.named_parameters():
        p.requires_grad_(not fixed(n))
    print("weights that learn:", sum(p.numel() for p in new))
    steps = int(os.environ.get("STEPS", 8000))
    o = torch.optim.AdamW(new, lr=2e-3, weight_decay=1e-2)
    s = torch.optim.lr_scheduler.OneCycleLR(o, 2e-3, total_steps=steps, pct_start=0.1)
    gen, mean = np.random.default_rng(seed), None
    with ThreadPoolExecutor(1) as pool:
        wait = pool.submit(mixes, data, 24, gen)
        for k in range(steps):
            net.train()
            net.body.eval(), net.last.eval(), net.mel.eval()
            P = wait.result()
            wait = pool.submit(mixes, data, 24, gen)
            a, b = loss_of(net, P)
            o.zero_grad()
            (a + 0.5 * b).backward()
            torch.nn.utils.clip_grad_norm_(new, 2)
            o.step()
            s.step()
            v = np.array([a.item(), b.item()])
            mean = v if mean is None else mean * 0.99 + v * 0.01
            if k % 500 == 499:
                print(k + 1, "cells %.3f, there %.3f" % tuple(mean), flush=True)
    torch.save({n: v for n, v in net.state_dict().items() if not fixed(n)}, NET)


# ---- the test ----


def sets():
    """set-dev.npz and set-test.npz: mel, share [n, 12, 32, 75] of the power, here [n, 11],
    who (the recording), kind: 0 one recording, 1 a mix of any 2 to 4, 2 parts of one song."""
    mel = lib.tag_model("cuda")[1]
    rows = [r for r in json.load(open(f"{WORK}/real.json")) if r["family"] and r["samples"]]
    load = lambda r: np.load(f"{WORK}/real/{r['id']}.npy").astype(np.float32) / 32768
    for split, seed in (("dev", 5), ("test", 6)):
        g = np.random.default_rng(seed)
        kind, who, wait, M, S, H = [], [], [], [], [], []

        def flush():
            if wait:
                with torch.no_grad():
                    q = torch.as_tensor(np.stack(wait), device="cuda")
                    own = cells(power(mel, q)[0])
                    S.append((own / (own.sum(1, keepdim=True) + 1e-12)).cpu().numpy().astype(np.float16))
                    H.append((own[:, :K].amax((2, 3)) > 3e-3 * own.sum(1).amax((1, 2))[:, None]).cpu().numpy())
                    M.append(power(mel, q.sum(1))[1].cpu().numpy())
                wait.clear()

        def add(p, k, w):
            wait.append(p), kind.append(k), who.append(w)
            if len(wait) == 32:
                flush()

        keep, songs = defaultdict(list), defaultdict(list)
        for r in (r for r in rows if r["split"] == split):
            if r["group"]:
                songs[r["group"]].append(r)
            x = load(r)
            while len(x) < WIN + RATE:
                x = np.tile(x, 2)
            f = FAMILIES.index(r["family"])
            keep[f].append(x)
            loud = [w for w in (x[a : a + WIN] for a in range(0, len(x) - WIN + 1, WIN // 2)) if rms(w) > 2e-3]
            for w in loud[:12]:
                p = np.zeros((K + 1, WIN), np.float32)
                p[f] = w / rms(w) * 0.06
                add(p, 0, r["id"])
        for _ in range(600):
            p = np.zeros((K + 1, WIN), np.float32)
            for f in g.choice(K, g.integers(2, 5), replace=False):
                for _ in range(8):
                    x = keep[f][g.integers(len(keep[f]))]
                    a = g.integers(0, len(x) - WIN)
                    w = x[a : a + WIN]
                    if rms(w) > 2e-3:
                        break
                p[f] = w / (rms(w) + 1e-3) * 0.06 * 10 ** (g.uniform(-8, 2) / 20)
            add(p, 1, -1)
        for rs in songs.values():
            for sec in sorted({r["section"] for r in rs if r["section"]}) or [""]:
                use = [r for r in rs if r["section"] in (sec, "", None) or (sec in r["section"] and "&" in r["section"])]
                # Not the drums as a whole and each drum again.
                name = lambda r: os.path.basename(r["path"]).lower()
                if any("drum" in name(r) for r in use):
                    use = [r for r in use if not re.search(r"kick|hihat|snare|open hat|clap|rim|cym|snap", name(r))]
                if len({r["family"] for r in use}) < 2:
                    continue
                X = [load(r) for r in use]
                L = min(max(len(x) for x in X), 30 * RATE)
                mix = np.zeros((K + 1, L), np.float32)
                for r, x in zip(use, X):
                    mix[FAMILIES.index(r["family"])] += np.tile(x, int(np.ceil(L / len(x))))[:L] if len(x) > L * 0.2 else np.pad(x, (0, L - len(x)))
                for a in range(0, L - WIN + 1, 2 * RATE):
                    p = mix[:, a : a + WIN]
                    if rms(p.sum(0)) > 3e-3:
                        add((p / rms(p.sum(0)) * 0.06).copy(), 2, use[0]["id"])
        flush()
        np.savez(f"{WORK}/set-{split}.npz", mel=np.concatenate(M), here=np.concatenate(H), share=np.concatenate(S), kind=np.array(kind), who=np.array(who))
        print(split, np.bincount(kind))


# The network learned from made sounds. The tagger under it learned from real recordings, so
# its own classes say which instruments there are too.
PLAYED = {
    "Drums": [*range(162, 169), 171, 172, 173],
    "Voice": [*range(27, 38), 254, 255],
    "Strings": [189, 190, 191, 193, 194],
    "Guitar": [139, 140, 141, 143, 144, 145, 146, 147, 149, 150, 151, 199],
    "Bass": [142],
    "Piano": [152, 153, 154, 160],
    "Organ": [155, 156, 157, 208, 209],
    "Bells": [178, 179, 180, 181, 182, 183, 205, 206],
    "Brass": [185, 186, 187, 188],
    "Woodwind": [195, 196, 197, 198],
    "Synth": [158, 159, *range(239, 248)],
}
# How many windows without a family may have it: of recordings of one other instrument, and of
# mixes. A voice where nobody sings is worse than another wrong instrument.
FALSE = {f: (0.05, 0.08) for f in FAMILIES} | {"Voice": (0.02, 0.03)}
SHARP = 0.4  # how much of the shares stays as the cells have it, against what the window has


def answers(net, mel):
    """Shares, the network's own logits of the families, and the logits of mn04's classes."""
    S, C, Z = [], [], []
    with torch.no_grad():
        for i in range(0, len(mel), 64):
            kept = net.layers(torch.as_tensor(mel[i : i + 64, None], device="cuda"))
            z, there = net.read(kept)
            S.append(z.softmax(1).cpu().numpy()), C.append(there.cpu().numpy())
            Z.append(net.last(kept[16].mean((2, 3))).cpu().numpy())
    S, C, Z = np.concatenate(S), np.concatenate(C), np.concatenate(Z)
    return S, C, 1.3 * np.stack([Z[:, c].max(1) for c in PLAYED.values()], 1), Z


def equal(who, of):
    """Weights with which each family counts the same, and in it each recording."""
    many = {i: (who == i).sum() for i in np.unique(who)}
    fam = {i: of[who == i][0] for i in many}
    n = np.bincount(list(fam.values()), minlength=K)
    return np.array([1 / many[i] / n[fam[i]] for i in who])


def choose(D, own, cls):
    """For each family: how much of the answer is the network's own (0 to 1 in quarters), and
    the logit that counts as a half, from the recordings of "dev"."""
    from sklearn.metrics import roc_auc_score

    a, q = D["kind"] == 0, D["kind"] > 0
    t = D["here"][a].argmax(1)
    w = equal(D["who"][a], t)
    W, M = np.zeros(K), np.zeros(K)
    for f in range(K):
        best = -1
        for part in (0, 0.25, 0.5, 0.75, 1):
            v = part * own[:, f] + (1 - part) * cls[:, f]
            r = roc_auc_score(t == f, v[a], sample_weight=w) + roc_auc_score(D["here"][q, f], v[q])
            if r > best + 0.004:
                best, W[f] = r, part
        v = W[f] * own[:, f] + (1 - W[f]) * cls[:, f]
        alone, mix = FALSE[FAMILIES[f]]
        no = t != f
        o = np.argsort(-v[a][no])
        c = np.cumsum(w[no][o]) / w[no].sum()
        M[f] = max(v[a][no][o][min(len(o) - 1, np.searchsorted(c, alone))], np.quantile(v[q][~D["here"][q, f]], 1 - mix))
    return W, M


def join(S, here):
    """The shares again: what is not drums or "other" goes to the families of the window."""
    p = S[:, 1:K]
    to = (p + 1e-3) ** SHARP * (here[:, 1:, None, None] + 0.02)
    return np.concatenate([S[:, :1], p.sum(1, keepdims=True) * to / to.sum(1, keepdims=True), S[:, K:]], 1)


def loudness(mel):
    l = mel.reshape(len(mel), 32, 4, 75, 4).mean((2, 4))
    return 1 / (1 + np.exp(-(l - l.max((1, 2), keepdims=True) + 1.6) * 4)) + 0.02


def test():
    net = saved()
    read = lambda s: dict(np.load(f"{WORK}/set-{s}.npz"))
    D = read("dev")
    W, M = choose(D, *answers(net, D["mel"])[1:3])
    print("own part", W, "\nhalf", np.round(M, 2))
    D = read("test")
    S, own, cls, _ = answers(net, D["mel"])
    h = 1 / (1 + np.exp(-(W * own + (1 - W) * cls - M)))
    S, L = join(S, h), loudness(D["mel"])
    a = D["kind"] == 0
    t = D["here"][a].argmax(1)
    w = equal(D["who"][a], t)
    print("windows of one instrument: found, false | mixes: found, false | songs: found, false | loud cells of mixes, of songs: found, right")
    for f in range(K):
        x, y = h[a, f] > 0.5, t == f
        out = [(w * (x & y)).sum() / w[y].sum(), (w * (x & ~y)).sum() / w[~y].sum()]
        for k in (1, 2):
            q = D["kind"] == k
            x, y = h[q, f] > 0.5, D["here"][q, f]
            out += [x[y].mean(), x[~y].mean()]
        for k in (1, 2):
            q = D["kind"] == k
            Y, X = D["share"][q].argmax(1) == f, S[q].argmax(1) == f
            both = (L[q] * (X & Y)).sum()
            out += [both / (L[q] * Y).sum(), both / max(1e-9, (L[q] * X).sum())]
        print(f"{FAMILIES[f]:9}" + " ".join(f"{v:5.2f}" for v in out))
    for k, name in ((1, "mixes"), (2, "songs")):
        q = D["kind"] == k
        print(name, "loud cells with the right family: %.2f" % ((L[q] * (D["share"][q].argmax(1) == S[q].argmax(1))).sum() / L[q].sum()))
    D = read("vocal")
    _, own, cls, _ = answers(net, D["mel"])
    h = 1 / (1 + np.exp(-(W * own + (1 - W) * cls - M)))[:, 1]
    print("4 singers who were not in the training: a voice is found alone %.2f, over music %.2f, in the same music without them %.2f" % tuple((h[D["kind"] == k] > 0.5).mean() for k in range(3)))
    D = read("played")
    _, own, cls, _ = answers(net, D["mel"])
    h = 1 / (1 + np.exp(-(W * own + (1 - W) * cls - M)))
    print("recordings that were not in the training: found alone, over music, in the same music without them")
    for f in np.unique(D["of"]):
        print(f"{FAMILIES[f]:9}" + " ".join(f"{(h[(D['of'] == f) & (D['kind'] == k), f] > 0.5).mean():5.2f}" for k in range(3)))


# ---- everyday sounds ----

# AudioSet classes of the first 9 `TAGS` in oversample-ipc/src/sound_models.rs, first and last.
TAGS = {
    "Speech": [(0, 7), (12, 12), (15, 15)],
    "Singing": [(27, 37), (255, 255)],
    "Music": [(137, 138)],
    "Birds": [(98, 107), (111, 121)],
    "Insects": [(126, 131)],
    "Frogs": [(132, 133)],
    "Mammals": [(74, 97), (109, 110), (122, 124), (136, 136)],
    "Weather": [(283, 283), (286, 295), (298, 299), (450, 451)],
    "Machines": [(300, 354), (377, 377), (385, 386), (404, 425)],
}
# The others, and the confidence at which each can be trusted: 0.5 in the file. Wind, fire and
# footsteps are not here: the tagger did not find them in the recordings of `tags`.
MORE = {
    "Rain": ([(289, 291)], 0.3),
    "Thunder": ([(286, 287)], 0.15),
    "Water": ([(288, 288), (292, 295), (297, 297), (370, 372), (444, 446), (448, 453)], 0.2),
    "Engine": ([(306, 307), (314, 316), (321, 321), (326, 326), (343, 344), (346, 346), (348, 353)], 0.15),
    "Aircraft": ([(335, 340)], 0.2),
    "Train": ([(328, 334)], 0.3),
    "Tools": ([(345, 345), (347, 347), (418, 425)], 0.15),
    "Clicks": ([(384, 386), (406, 408), (416, 417), (492, 492)], 0.3),
    "Alarm": ([(310, 310), (319, 319), (322, 325), (388, 400), (481, 481)], 0.4),
    "Laughter": ([(16, 21)], 0.1),
    "Applause": ([(63, 63), (66, 67)], 0.3),
    "Crowd": ([(68, 71)], 0.04),
    "Crying": ([(22, 25)], 0.2),
    "Dogs": ([(74, 80)], 0.3),
    "Cats": ([(81, 85)], 0.5),
}
# Sounds that are often in the same recording: a false one is not counted there.
NEAR = {"Rain": ("Water", "Thunder", "Wind"), "Water": ("Rain", "Thunder"), "Thunder": ("Rain",), "Crowd": ("Applause",), "Applause": ("Crowd",), "Engine": ("Tools", "Aircraft", "Train", "Alarm"), "Tools": ("Engine",), "Aircraft": ("Engine",), "Train": ("Engine",)}


def span(q):
    return [i for a, b in q for i in range(a, b + 1)]


def tags():
    m = lib.tag_model("cuda")[0]
    r, rows, top = np.random.default_rng(1), [], []
    for q in json.load(open(f"{WORK}/events.json")):
        x = lib.read(q["path"], RATE, 0, 40)
        if len(x) < 800 or np.abs(x).max() < 1e-4:
            continue
        x = x / np.abs(x).max() * 0.5
        if len(x) < WIN:  # a short sound with quiet around it, a step again and again
            y = r.normal(size=WIN).astype(np.float32) * 3e-4
            for a in range(4000, 80000, 18000) if "Footsteps" in q["tags"] and len(x) < RATE else [(WIN - len(x)) // 2]:
                n = min(len(x), WIN - a)
                y[a : a + n] += x[:n]
            x = y
        with torch.no_grad():
            z = m(torch.as_tensor(mels([x[a : a + WIN] for a in range(0, len(x) - WIN + 1, WIN // 2)])[:, None], device="cuda"))[0]
        rows.append(q["tags"]), top.append(torch.sigmoid(z.float()).amax(0).cpu().numpy())
    top = np.stack(top)
    for t, (c, half) in MORE.items():
        s = top[:, span(c)].max(1) >= half
        y = np.array([t in q for q in rows])
        other = np.array([t not in q and not set(q) & set(NEAR.get(t, ())) for q in rows])
        print(f"{t:9} found {s[y].sum()} of {y.sum()}, false in {s[other].sum()} of {other.sum()}")


# ---- one part of a recording and another ----


def section_seen(net, X):
    """Layer 12 for each window, the mean over its time: [n, 8 rows x 48]."""
    out = []
    with torch.no_grad():
        for i in range(0, len(X), 64):
            m = net.mel(torch.as_tensor(np.stack(X[i : i + 64]), device="cuda", dtype=torch.float32))[..., :300]
            out.append(net.layers(m[:, None])[12].mean(3).transpose(1, 2).flatten(1).cpu().numpy())
    return np.concatenate(out)


def section_fit(net, see, n=500):
    """What to take off and the matrix [384, 16], from made music: in each of n parts the same
    players go on for 9 s. The directions are those in which parts differ most from each other
    for what they change inside. It uses no recordings."""
    g = np.random.default_rng(3)
    data = {f: [np.load(p, mmap_mode="r") for p in sorted(glob.glob(f"{BANK}/{f}-*.npy")) if "vocal" not in p and "played" not in p] for f in FAMILIES}
    X, part = [], []
    for s in range(n):
        y = np.zeros(9 * RATE, np.float32)
        for f in g.choice(K, g.integers(1, 6), replace=False):
            d = data[FAMILIES[f]]
            d = d[g.integers(len(d))]
            a = g.integers(0, 3 * RATE - 1)
            c = d[g.integers(len(d))][a : a + 9 * RATE].astype(np.float32) / 32768
            y += c / (rms(c) + 1e-6) * 10 ** (g.uniform(-10, 3) / 20)
        y = y / rms(y) + g.normal(size=len(y)) * 10 ** (g.uniform(-36, -5) / 20)
        W = np.stack([y[a : a + WIN] for a in range(0, len(y) - WIN + 1, RATE)]) * 0.06 * 10 ** (g.uniform(-15, 5) / 20)
        # A part that gets louder or quieter is still the same part.
        X.append(see(net, W * 10 ** (g.uniform(-5, 5, (len(W), 1)) / 20)))
        part += [s] * len(W)
    X, part = np.concatenate(X), np.array(part)
    mu = X.mean(0)
    Z = X - mu
    m = np.stack([Z[part == s].mean(0) for s in range(n)])[part]
    inside = np.cov((Z - m).T)
    inside += np.eye(len(inside)) * np.trace(inside) / len(inside) * 10
    w, V = np.linalg.eigh(inside)
    A = V / np.sqrt(w)
    b, U = np.linalg.eigh(np.cov((m @ A).T))
    i = np.argsort(-b)[:16]
    return mu, A @ U[:, i] / np.sqrt(b[i] + 1)


SECTION = f"{WORK}/section.npz"  # what to take off [384] and the matrix [384, 16]


def songs():
    """[(sound, [(name of the part, from, to)])], put together from the parts of real songs.
    A part that comes back begins at another place and can lack one player."""
    g, by, out = np.random.default_rng(2), defaultdict(list), []
    for r in json.load(open(f"{WORK}/real.json")):
        if r["samples"] and r["section"] and r["family"]:
            by[r["group"]].append(r)
    for rs in by.values():
        have = {k: [r for r in rs if k in r["section"]] for k in ("Verse", "Chorus", "Bridge", "Intro")}
        order = [k for k in ("Intro", "Verse", "Chorus", "Verse", "Chorus", "Bridge", "Chorus", "Verse") if len(have[k]) >= 2]
        if len(set(order)) < 2:
            continue
        for _ in range(3):
            X, at, t, seen = [], [], 0, set()
            for k in order:
                L, use, again = int(g.integers(10, 15)) * RATE, have[k], k in seen
                seen.add(k)
                miss = g.integers(len(use)) if again and len(use) > 3 else -1
                off, y = int(g.integers(0, 4 * RATE)) if again else 0, np.zeros(L, np.float32)
                for i, r in enumerate(use):
                    if i != miss:
                        c = np.load(f"{WORK}/real/{r['id']}.npy").astype(np.float32) / 32768
                        y += np.tile(c, int(np.ceil((L + off) / len(c))))[off : off + L]
                X.append(y), at.append((k, t, t + L))
                t += L
            x = np.concatenate(X)
            out.append((x / rms(x) * 0.06, at))
    return out


def cuts():
    """9 s of one real recording and then 9 s of another. cuts.json has their paths."""
    g, paths, out = np.random.default_rng(5), json.load(open(f"{WORK}/cuts.json")), []
    for _ in range(240):
        i, j = g.integers(len(paths), size=2)
        two = [lib.read(paths[k], RATE, 0, 60) for k in (i, j)]
        if i == j or min(len(x) for x in two) < 9 * RATE:
            continue
        two = [x[(a := int(g.integers(0, len(x) - 9 * RATE + 1))) : a + 9 * RATE] for x in two]
        if min(rms(x) for x in two) > 1e-4:
            out.append(np.concatenate([x / rms(x) * 0.06 * 10 ** (g.uniform(-3, 3) / 20) for x in two]))
    return out


def section():
    """Fits the 16 values and tests them, beside plain levels of 32 bands (their mean and how
    much they change), which get 16 values in the same way."""
    from sklearn.metrics import roc_auc_score

    net = network().eval()
    windows = lambda x, step: np.stack([x[a : a + WIN] for a in range(0, len(x) - WIN + 1, step)])

    def plain(net, X):
        m = mels(list(X)).reshape(len(X), 32, 4, 300).mean(2)
        return np.concatenate([m.mean(2), m.std(2)], 1)

    S, C = songs(), cuts()
    auc = lambda p, q: roc_auc_score(np.r_[np.zeros(len(p)), np.ones(len(q))], np.r_[p, q])
    d = lambda a, b: np.linalg.norm(a - b, axis=-1)
    print(len(S), "songs,", len(C), "cuts. AUC: another part follows or not, a part that comes back or another one, a cut or not")
    for name, see in (("levels", plain), ("layer 12", section_seen)):
        mu, A = section_fit(net, see)
        put = lambda x, step: (see(net, windows(x, step)) - mu) @ A
        real = [put(x, RATE // 2) for x, _ in S]
        cut = np.stack([put(x, RATE) for x in C])
        # The middle and the size, so that 80% of the values of real sounds are from -1 to 1.
        v = np.concatenate([*real, cut.reshape(-1, 16)])
        mid = np.median(v, 0)
        size = np.quantile(np.abs(v - mid), 0.8)
        same, change, back, other = [], [], [], []
        for y, (_, at) in zip(real, S):
            t = np.arange(len(y)) * RATE // 2
            P = [(k, y[(t >= a) & (t + WIN <= b)] / size) for k, a, b in at]
            for j, (k, p) in enumerate(P):
                same += [*d(p[:-6], p[6:])]  # 3 s later: no sound in common
                if j + 1 < len(P):
                    change += [*d(p[-6:], P[j + 1][1][:6])]
                for q, z in P[:j]:
                    (back if q == k else other).append(d(z.mean(0), p.mean(0)))
        c = cut / size
        inside, over = np.r_[d(c[:, :4], c[:, 3:7]).ravel(), d(c[:, 9:12], c[:, 12:15]).ravel()], d(c[:, 6], c[:, 9])
        print(f"{name:9} {auc(same, change):.2f} {auc(back, other):.2f} {auc(inside, over):.2f}   middle step: same part {np.median(same):.1f}, another part {np.median(change):.1f}, a cut {np.median(over):.1f}; over 3: {np.mean(inside > 3):.2f} inside a recording, {np.mean(over > 3):.2f} of cuts")
    # `mid` is of the 16 values: the same taken off before the matrix.
    np.savez(SECTION, mu=mu + np.linalg.lstsq(A.T, mid, rcond=None)[0], A=A / size)


# ---- the app's file ----


def export():
    import onnx
    class App(nn.Module):
        """mel [1, 1, 128, 300] -> [1, 75, 435]: 12 x 32 shares, 11 families, 9 + 15 tags and
        the 16 values of `section`. All but the shares are the same in each of the 75."""

        def __init__(self, net, W, M, mu, A):
            super().__init__()
            self.net = net
            for name, v in dict(W=W, M=M, mu=mu, A=A, trust=[np.log(h / (1 - h)) for _, h in MORE.values()]).items():
                self.register_buffer(name, torch.tensor(np.asarray(v), dtype=torch.float32))

        def forward(self, m):
            kept = self.net.layers(m)
            z, there = self.net.read(kept)
            said = self.net.last(kept[16].mean((2, 3)))
            largest = lambda lists: torch.cat([said[:, c].amax(1, keepdim=True) for c in lists], 1)
            here = torch.sigmoid(self.W * there + (1 - self.W) * 1.3 * largest(PLAYED.values()) - self.M)
            first = torch.sigmoid(largest([span(c) for c in TAGS.values()]))
            more = torch.sigmoid(largest([span(c) for c, _ in MORE.values()]) - self.trust)
            place = (kept[12].mean(3).transpose(1, 2).flatten(1) - self.mu) @ self.A
            z = z.softmax(1)
            p = z[:, 1:K]
            to = (p + 1e-3) ** SHARP * (here[:, 1:, None, None] + 0.02)
            z = torch.cat([z[:, :1], p.sum(1, keepdim=True) * to / to.sum(1, keepdim=True), z[:, K:]], 1)
            shares = z.reshape(1, (K + 1) * 32, 75).transpose(1, 2)
            whole = torch.cat([here, first, more, place], 1)
            return torch.cat([shares, whole[:, None].expand(1, 75, whole.shape[1])], 2)

    net = saved()
    D = dict(np.load(f"{WORK}/set-dev.npz"))
    W, M = choose(D, *answers(net, D["mel"])[1:3])
    q = np.load(SECTION)
    x = lib.read(os.path.join(os.path.dirname(os.path.abspath(__file__)), "app/test.wav"), RATE)
    mel = torch.as_tensor(mels([np.pad(x, (0, max(0, WIN - len(x))))[:WIN]]))[:, None]
    with torch.no_grad():
        p = torch.sigmoid(lib.tag_model("cuda")[0](mel.cuda())[0].float()).cpu().numpy().ravel()
    app = App(net, W, M, q["mu"], q["A"]).cpu().eval()
    file = f"{WORK}/players.onnx"
    torch.onnx.export(app, (mel,), file, opset_version=17, input_names=["x"], output_names=["y"], dynamo=False)
    # Weights as 16-bit floats, as beat_app.py does.
    g = onnx.load(file)
    casts = []
    for t in list(g.graph.initializer):
        a = onnx.numpy_helper.to_array(t)
        if a.dtype != np.float32 or a.size < 256:
            continue
        g.graph.initializer.remove(t)
        g.graph.initializer.append(onnx.numpy_helper.from_array(a.astype(np.float16), t.name + "_16"))
        casts.append(onnx.helper.make_node("Cast", [t.name + "_16"], [t.name], to=onnx.TensorProto.FLOAT))
    for c in reversed(casts):
        g.graph.node.insert(0, c)
    onnx.checker.check_model(g)
    onnx.save(g, file)
    y = lib.ort_session(file).run(None, {"x": mel.numpy()})[0]
    with torch.no_grad():
        print("largest difference from 32-bit weights: %.4f" % np.abs(y - app(mel).numpy()).max())
    print("Speech, from the whole tagger and from this file: %.3f %.3f" % (p[span(TAGS["Speech"])].max(), y[0, 0, (K + 1) * 32 + K]))
    np.concatenate([mel.numpy().ravel(), y.ravel()]).astype("<f4").tofile(f"{WORK}/players.bin")
    print(y.shape, os.path.getsize(file), "bytes")


if __name__ == "__main__":
    {f.__name__: f for f in (fonts, made, vocal, played, train, sets, test, tags, section, export)}[sys.argv[1]]()
