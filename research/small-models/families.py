"""Which family of instruments has each part of a spectrogram: drums, voice, bowed strings,
plucked strings, keys, wind and synthesizer. A small network on top of EfficientAT mn04.

  families.py bank     sounds of one family at a time, about 12 s each: made/families/*.npy
  families.py train    trains on mixes of them, made anew for each step: made/families.pt
  families.py test     real recordings of one instrument each, mixed by this script, so that
                       what each has in the mix is known. None of them is trained on
  families.py export   app/players.onnx, and app/players.bin: what it gives for app/test.wav

The training sounds are made here, with FluidSynth and two free sound fonts, and `sing`. The
voices are also those of a LibriVox reader (public domain) and of espeak-ng (make_speech.py).
"""

import glob
import os
import sys
import warnings

import numpy as np

import lib
from make_music import midi

warnings.filterwarnings("ignore")
FAMILIES = ["Drums", "Voice", "Strings", "Guitar", "Keys", "Wind", "Synth"]
BANK = f"{lib.MADE}/families"
NET = os.environ.get("NET", f"{lib.MADE}/families.pt")
# The tagger as it is, so that what it says of a sound stays right. With 0 it is trained too.
FROZEN = os.environ.get("FROZEN", "1") == "1"
WIDE = int(os.environ.get("WIDE", 64))
FONTS = {"fluid": "/usr/share/sounds/sf2/FluidR3_GM.sf2", "tim": "/usr/share/sounds/sf2/TimGM6mb.sf2"}
RATE, LONG = 32000, 12
WIN = 3 * RATE
# General MIDI programs from 0, and the lowest and highest note of a tune.
PROGRAMS = {
    "Strings": ([40, 40, 41, 42, 42, 43, 44, 48, 48, 49, 49, 110], {40: (55, 96), 41: (48, 84), 42: (36, 72), 43: (28, 55)}, (40, 90)),
    "Guitar": ([24, 24, 25, 25, 26, 27, 27, 28, 29, 30, 30, 31, 32, 33, 33, 34, 35, 36, 45, 46, 46, 104, 105, 106, 107, 15], {k: (28, 52) for k in range(32, 38)} | {46: (36, 96)}, (40, 80)),
    "Keys": ([0, 0, 0, 1, 2, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 11, 12, 13, 16, 16, 17, 18, 19, 20], {k: (60, 100) for k in range(8, 14)}, (33, 96)),
    "Wind": ([56, 57, 58, 59, 60, 61, 61, 64, 65, 66, 66, 67, 68, 69, 70, 71, 71, 72, 73, 73, 74, 75, 76, 77, 79, 21, 22, 23, 109], {58: (28, 55), 57: (40, 70), 67: (36, 67), 70: (34, 70), 72: (74, 103), 73: (60, 96)}, (48, 86)),
    "Synth": ([80, 81, 81, 82, 83, 84, 86, 87, 88, 89, 90, 90, 92, 93, 94, 95, 38, 39, 50, 51, 62, 63, 98, 99, 101], {38: (28, 52), 39: (28, 52)}, (40, 90)),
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


def one(job):
    family, i = job
    r = np.random.default_rng([FAMILIES.index(family), i])
    font = ["fluid", "tim"][i % 2]
    tmp = f"{BANK}/tmp-{family}-{i}"
    if family == "Drums":
        x = play(*beat(r), int(r.choice(KITS)), 9, font, tmp)
    elif family == "Voice" and i % 10:
        x = sing(r)
    else:
        p, own, usual = PROGRAMS[family]
        k = int(r.choice(p))
        low, high = own.get(k, usual)
        x = play(*tune(r, low, high), k, 0, font, tmp)
    x = np.pad(x, (0, max(0, LONG * RATE - len(x))))[: LONG * RATE]
    return x / (np.abs(x).max() + 1e-6) * 0.5


def speech(n):
    """Reading, and made speech in 7 languages."""
    r = np.random.default_rng(7)
    book = glob.glob("/media/pengo/sampt2/audiobooks/audiobooks-librivox/*/*.mp3") + glob.glob(os.path.expanduser("~/sync/audiobooks/audiobooks-librivox/*/*.mp3"))
    made = glob.glob(f"{lib.MADE}/speech/*.wav")
    out = []
    while len(out) < n:
        if len(out) % 2 and made:
            x = np.concatenate([lib.read(f, RATE) for f in r.choice(made, 4)])
        else:
            x = lib.read(str(r.choice(book)), RATE, float(r.uniform(20, 400)), LONG)
        x = np.pad(x, (0, max(0, LONG * RATE - len(x))))[: LONG * RATE]
        if np.abs(x).max() > 0.01:
            out.append(x / np.abs(x).max() * 0.5)
    return out


def bank():
    from multiprocessing import Pool

    os.makedirs(BANK, exist_ok=True)
    many = {"Drums": 160, "Voice": 160, "Strings": 160, "Guitar": 240, "Keys": 240, "Wind": 240, "Synth": 200}
    with Pool(6) as p:
        for f, n in many.items():
            x = p.map(one, [(f, i) for i in range(n)], chunksize=4)
            if f == "Voice":
                x += speech(120)
            np.save(f"{BANK}/{f}.npy", (np.stack(x) * 32767).astype(np.int16))
            print(f, len(x), flush=True)


# ---- the network ----


def network():
    """mn04 without its last layers, and a reading for each cell of 4 mel bands and 40 ms:
    how much of it each family has, and "other". And for a whole window which are there."""
    import torch
    from torch import nn

    class Net(nn.Module):
        def __init__(self):
            super().__init__()
            m, mel, _, _ = lib.tag_model("cuda")
            self.body, self.mel = m.features, mel
            n = WIDE
            # Of the layers 3, 6, 12 and 16: 32, 16, 8 and 4 rows.
            self.into = nn.ModuleList([nn.Sequential(nn.Conv2d(c, n, 1), nn.BatchNorm2d(n)) for c in (16, 16, 48, 384)])
            turn = lambda: [nn.Conv2d(n, n, 3, padding=1, groups=n), nn.BatchNorm2d(n), nn.Hardswish(), nn.Conv2d(n, n, 1), nn.BatchNorm2d(n), nn.Hardswish()]
            self.mixed = nn.ModuleList([nn.Sequential(*turn(), *(turn() if FROZEN else [])) for _ in range(3)])
            self.out = nn.Conv2d(n, len(FAMILIES) + 1, 1)
            self.there = nn.Linear(384, len(FAMILIES))

        def forward(self, m):
            """m [N, 1, 128, 300] -> [N, 8, 32, 75] before the softmax, [N, 7]."""
            kept, x = [], m
            for i, layer in enumerate(self.body):
                x = layer(x)
                if i in (3, 6, 12, 16):
                    kept.append(x)
            return self.read(kept)

        def read(self, kept):
            y = self.into[3](kept[3])
            for i in (2, 1, 0):
                k = self.into[i](kept[i])
                y = nn.functional.interpolate(y, scale_factor=2, mode="nearest")[..., : k.shape[2], : k.shape[3]] + k
                y = self.mixed[i](y)
            return self.out(y), self.there(kept[3].mean((2, 3)))

    return Net().cuda()


def cells(power):
    """Mel power [..., 128, 300] -> cells [..., 32, 75]."""
    s = power.shape
    return power.reshape(*s[:-2], 32, 4, 75, 4).mean((-1, -3))


def power(mel, x):
    """Mel power of x [..., samples]."""
    import torch

    s = x.shape
    m = mel(x.reshape(-1, s[-1]))[..., :300]
    return (torch.exp(m * 5 - 4.5) - 1e-5).clamp(min=0).reshape(*s[:-1], 128, 300), m


def room(x, r):
    """An echo and another tone colour for each sound: x [N, samples]."""
    import torch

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


def mixes(data, N, gen):
    """N mixes of 1 to 5 families: parts [N, 8, WIN] ("other" last)."""
    import torch

    K = len(FAMILIES)
    P = torch.zeros(N, K + 1, WIN, device="cuda")
    p = np.array([1.2, 1.2, 1, 1.2, 1.1, 1, 0.9])
    for i in range(N):
        n = gen.choice([1, 2, 3, 4, 5], p=[0.2, 0.25, 0.25, 0.2, 0.1])
        for f in gen.choice(K, n, replace=False, p=p / p.sum()):
            for _ in range(1 + (gen.random() < 0.15)):
                d = data[f]
                a = int(gen.integers(0, d.shape[1] - WIN))
                x = d[int(gen.integers(len(d)))][a : a + WIN].float() / 32768
                x = x / (x.pow(2).mean().sqrt() + 1e-3) * 0.06
                P[i, f] += x * 10 ** (gen.uniform(-14, 4) / 20)
        if gen.random() < 0.35:
            e = torch.randn(WIN, device="cuda")
            E = torch.fft.rfft(e)
            f = torch.linspace(1e-3, 1, len(E), device="cuda")
            e = torch.fft.irfft(E * f ** gen.uniform(-1, 0.3), WIN)
            P[i, K] = e / e.std() * 0.06 * 10 ** (gen.uniform(-40, -8) / 20)
    s = P.shape
    P = room(P.reshape(-1, WIN), gen).reshape(s)
    return P * 10 ** (torch.as_tensor(gen.uniform(-22, 6, (N, 1, 1)), device="cuda", dtype=torch.float32) / 20)


def loss_of(net, P):
    import torch

    K = len(FAMILIES)
    own, _ = power(net.mel, P)
    own = cells(own)
    # What is seen is the mix: parts can cancel, so the shares are of the sum of powers.
    share = own / (own.sum(1, keepdim=True) + 1e-12)
    _, m = power(net.mel, P.sum(1))
    z, there = net(m[:, None])
    level = cells(m[:, None])[:, 0]
    w = torch.sigmoid((level - level.amax((1, 2), keepdim=True) + 1.6) * 4) + 0.02
    ce = -(share * z.log_softmax(1)).sum(1)
    here = (own[:, :K].amax((2, 3)) > 1e-3 * own.sum(1).amax((1, 2))[:, None]).float()
    return (ce * w).sum() / w.sum(), torch.nn.functional.binary_cross_entropy_with_logits(there, here), z, share, w, here, there


def train():
    import torch

    torch.manual_seed(1)
    data = [torch.as_tensor(np.load(f"{BANK}/{f}.npy"), device="cuda") for f in FAMILIES]
    net = network()
    new = [p for n, p in net.named_parameters() if not n.startswith("body")]
    steps = int(os.environ.get("STEPS", 9000))
    rates = [2e-3] if FROZEN else [2e-3, 2e-4]
    net.body.requires_grad_(not FROZEN)
    o = torch.optim.AdamW([{"params": q} for q in ([new] if FROZEN else [new, net.body.parameters()])], lr=2e-3, weight_decay=1e-3)
    s = torch.optim.lr_scheduler.OneCycleLR(o, rates, total_steps=steps, pct_start=0.1)
    gen, mean = np.random.default_rng(1), None
    for k in range(steps):
        net.train()
        net.mel.eval()
        # The body keeps the usual values it was trained with.
        for q in net.body.modules():
            if isinstance(q, torch.nn.BatchNorm2d):
                q.eval()
        a, b, *_ = loss_of(net, mixes(data, 24, gen))
        o.zero_grad()
        (a + 0.3 * b).backward()
        torch.nn.utils.clip_grad_norm_(net.parameters(), 2)
        o.step()
        s.step()
        v = np.array([a.item(), b.item()])
        mean = v if mean is None else mean * 0.99 + v * 0.01
        if k % 500 == 499:
            print(k + 1, "cells %.3f, there %.3f" % tuple(mean), flush=True)
    torch.save(net.state_dict(), NET)


# ---- the test ----

H = os.path.expanduser("~/sync/dropbox/projects")
KIT = f"{H}/morse-wavegen-unity/sfx scrapbook - unusual instruments"
MAGNOA = f"{H}/pebblypop/pebblypop-magnoa-era-gameplan/magnoa-music"
WHO = os.path.expanduser("~/.cache/oversample-research/salience/who")
REAL = {
    "Drums": [f"{KIT}/humble/1-Nesta Reggae (75 bpm)/Dry/Drum*", f"{KIT}/humble/1-Night Ride/Construction*/Dry/DrumLoop*", f"{KIT}/humble/1-Night Ride/Construction*/Dry/Ride*", f"{KIT}/humble/1-Night Ride/Construction*/Dry/Kick*"],
    "Voice": [f"{H}/morse-wavegen-unity/ThirdPerson-steam/Assets/audio-test/bjork*", f"{KIT}/humble/LSCT_Vocal*", f"{KIT}/humble/1-Night Ride/Sample*/Dry/Choir*", f"{WHO}/read-0*.wav"],
    "Strings": [f"{MAGNOA}/Dogac*/**/06 bubblephysics3a celli.mp3", f"{MAGNOA}/Kevin*/Cello Suite*"],
    "Guitar": [f"{KIT}/humble/1-Nesta Reggae (75 bpm)/Dry/Electric*", f"{KIT}/humble/1-Nesta Reggae (75 bpm)/Dry/Bass*", f"{KIT}/humble/1-Night Ride/Sample*/Dry/Guitar*", f"{KIT}/humble/1-Night Ride/Construction*/Dry/Bass*"],
    "Keys": [f"{KIT}/humble/1-Nesta Reggae (75 bpm)/Dry/{k}*" for k in ("Clavinet", "Organ", "Piano")] + [f"{KIT}/humble/1-Night Ride/Sample*/Dry/Wurlitzer*", f"{KIT}/humble/1-Night Ride/Construction*/Dry/Piano*"],
    "Wind": [f"{KIT}/humble/1-Night Ride/Construction*/Dry/Tenor Sax*", f"{KIT}/humble/RFFX1*Trombones*", f"{KIT}/humble/PLRT_04_Brass*"],
    "Synth": [f"{KIT}/humble/{k}*" for k in ("01_FBE1_Drop_Distorted", "PL_CEDMD1", "PL_SKP", "Lead Bass")],
}


def real():
    out = {}
    for f, globs in REAL.items():
        out[f] = []
        for g in globs:
            for path in sorted(glob.glob(g, recursive=True)):
                if path.endswith(".meta"):
                    continue
                x = lib.read(path, RATE, 0, 60)
                if len(x) < RATE / 2:
                    continue
                while len(x) < WIN + RATE:
                    x = np.tile(x, 2)
                out[f].append((os.path.basename(path), x))
    return out


def test():
    import torch
    from sklearn.metrics import roc_auc_score

    net = network()
    net.load_state_dict(torch.load(NET))
    net.eval()
    K, R, gen = len(FAMILIES), real(), np.random.default_rng(3)
    print("recordings:", {f: len(v) for f, v in R.items()})
    print("\nALONE: the share of the sound that each family gets, %")
    print(" " * 34 + " ".join(f"{f:>7}" for f in [*FAMILIES, "other"]))
    with torch.no_grad():
        for f in FAMILIES:
            for name, x in R[f]:
                rows = []
                for a in range(0, len(x) - WIN + 1, WIN):
                    w = x[a : a + WIN]
                    if np.sqrt((w**2).mean()) < 1e-3:
                        continue
                    w = torch.as_tensor(w / np.sqrt((w**2).mean()) * 0.06, device="cuda", dtype=torch.float32)
                    p, m = power(net.mel, w[None])
                    z, _ = net(m[:, None])
                    e = cells(p)[0] ** 0.3
                    rows.append(((z.softmax(1)[0] * e).sum((1, 2)) / e.sum()).cpu().numpy())
                print(f"{f:8}{name[:25]:26}" + " ".join(f"{100 * v:7.0f}" for v in np.mean(rows, 0)))
        S, Y, W, there, here = [], [], [], [], []
        for _ in range(60):
            P = torch.zeros(8, K + 1, WIN, device="cuda")
            for i in range(8):
                for f in gen.choice(K, gen.integers(2, 5), replace=False):
                    _, x = R[FAMILIES[f]][gen.integers(len(R[FAMILIES[f]]))]
                    a = gen.integers(0, len(x) - WIN)
                    w = x[a : a + WIN]
                    P[i, f] = torch.as_tensor(w / (np.sqrt((w**2).mean()) + 1e-3) * 0.06 * 10 ** (gen.uniform(-8, 2) / 20), device="cuda")
            _, _, z, share, w, h, t = loss_of(net, P)
            S.append(z.softmax(1).cpu().numpy()), Y.append(share.cpu().numpy()), W.append(w.cpu().numpy()), there.append(t.cpu().numpy()), here.append(h.cpu().numpy())
    S, Y, W, there, here = (np.concatenate(q) for q in (S, Y, W, there, here))
    print("\nMIXES of 2 to 4: AUC of a window (from its own answer, and from the mean share), and the cells that a family has most of")
    for f in range(K):
        mean = (S[:, f] * W).sum((1, 2)) / W.sum((1, 2))
        most, said = Y.argmax(1) == f, S.argmax(1) == f
        both = (W * (most & said)).sum()
        print(f"{FAMILIES[f]:8} {roc_auc_score(here[:, f], there[:, f]):.2f} {roc_auc_score(here[:, f], mean):.2f}   found {both / (W * most).sum():.2f}   right {both / max(1e-9, (W * said).sum()):.2f}")
    print("cells with the right family: %.2f" % ((W * (Y.argmax(1) == S.argmax(1))).sum() / W.sum()))


# ---- the app's file ----

# AudioSet classes of `TAGS` in oversample-ipc/src/sound_models.rs, first and last.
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


# The network learned from single notes and loops, and takes most plucked and struck strings
# of a real recording for a guitar. The tagger under it learned from real recordings, so its
# classes say which instruments there are, and the sound that the network gives to any
# instrument with a pitch goes to those. In mixes of loops that puts 44% of the cells right,
# against 28%. The number is the confidence that counts as a half.
PLAYED = {
    "Drums": ([(161, 177)], 0.05),
    "Voice": ([(27, 37), (255, 255)], 0.025),
    "Strings": ([(189, 194)], 0.04),
    "Guitar": ([(139, 151)], 0.08),
    "Keys": ([(152, 157), (160, 160)], 0.10),
    "Wind": ([(185, 188), (195, 198)], 0.05),
    "Synth": ([(158, 159), (163, 163)], 0.12),
}
# How much of the answer is the network's own. It hears drums that the tagger misses.
OWN = [0.5, 0, 0.3, 0, 0, 0, 0]


def export():
    import onnx
    import torch
    from torch import nn

    class App(nn.Module):
        """mel [1, 1, 128, 300] -> [1, 75, 272], as `SoundModel::Players` says."""

        def __init__(self, net, last):
            super().__init__()
            self.net, self.last = net, last
            half = torch.tensor([h for _, h in PLAYED.values()])
            self.register_buffer("middle", torch.log(half / (1 - half)))
            self.register_buffer("own", torch.tensor(OWN))

        def forward(self, m):
            kept = []
            net, x = self.net, m
            for i, layer in enumerate(net.body):
                x = layer(x)
                if i in (3, 6, 12, 16):
                    kept.append(x)
            z, there = net.read(kept)
            tags = self.last(x.mean((2, 3)))
            # The largest of each.
            largest = lambda q: torch.cat([tags[:, a : b + 1] for a, b in q], 1).amax(1, keepdim=True)
            groups = [torch.sigmoid(largest(q)) for q in TAGS.values()]
            played = torch.sigmoid(1.3 * (torch.cat([largest(q) for q, _ in PLAYED.values()], 1) - self.middle))
            whole = torch.cat([self.own * torch.sigmoid(there) + (1 - self.own) * played, *groups], 1)
            z = z.softmax(1)
            pitched = z[:, 2:7]
            to = (pitched + 1e-3) ** 0.2 * (played[:, 2:7, None, None] + 0.02)
            z = torch.cat([z[:, :2], pitched.sum(1, keepdim=True) * to / to.sum(1, keepdim=True), z[:, 7:]], 1)
            shares = z.reshape(1, 8 * 32, 75).transpose(1, 2)
            return torch.cat([shares, whole[:, None].expand(1, 75, len(FAMILIES) + len(TAGS))], 2)

    net = network()
    net.load_state_dict(torch.load(NET))
    m = lib.tag_model("cuda")[0]
    # The classifier without its first two layers, which take the mean.
    last = nn.Sequential(*[q for q in m.classifier if isinstance(q, (nn.Linear, nn.Hardswish, nn.Dropout))])
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "app")
    x = lib.read(f"{here}/test.wav", RATE)
    x = np.pad(x, (0, max(0, WIN - len(x))))[:WIN]
    with torch.no_grad():
        mel = net.mel(torch.as_tensor(x[None], device="cuda"))[..., :300]
        p, _ = m(mel[:, None])
    app, mel = App(net, last).cpu().eval(), mel.cpu()[:, None]
    file = f"{here}/players.onnx"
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
    p = torch.sigmoid(p.float()).cpu().numpy().ravel()
    print("Speech, from the whole tagger and from this file: %.3f %.3f" % (p[0:8].max(), y[0, 0, 263]))
    np.concatenate([mel.numpy().ravel(), y.ravel()]).astype("<f4").tofile(f"{here}/players.bin")
    print(os.path.getsize(file), "bytes")


if __name__ == "__main__":
    {"bank": bank, "train": train, "test": test, "export": export}[sys.argv[1]]()
