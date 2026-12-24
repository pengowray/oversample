"""At which frequencies BirdNET+ V3.0 hears a class, from the 7 frequency bands
of its grid, and whether that gives better boxes round insects, frogs, mammals
and named sounds in noisy recordings.

  python bands.py clips DIR      3 s windows of recordings that may have them
  python bands.py sounds DIR     cut sounds out and find their frequencies
  python bands.py read DIR       put them in other recordings, run the model
  python bands.py cases DIR      which bands hear each sound
  python bands.py real DIR       the same for the windows of `clips` as they are
  python bands.py report DIR > bands.txt

Needs CACHE/dense-more.npz (dense.py more). DIR holds the windows, the model's
grids and the boxes (about 2 GB). Between `cases` and `report`, the app's own
code makes the boxes:

  SOUND_BOX_CASES=DIR cargo test -p oversample-core --release --lib -- \\
      --ignored boxes_for_the_python_check

Sounds: 0.5 to 2 s of a recording in which the model names a class that is not
a bird. The narrowest band in which it still does so nearly as surely is found
by filtering. Of that, the part within 20 dB of the loudest frequency is kept,
and the model must still name the class with nothing else left. So the
sound's frequencies are known, and where it is in a window.
"""

import json
import os
import sys
from concurrent.futures import ThreadPoolExecutor

import numpy as np

import lib
from decode import PRUNED, labels

RNG = np.random.default_rng(23)
R = lib.RATE
NFFT, HOP = 1024, 512
HZ = np.arange(NFFT // 2 + 1) * R / NFFT
BATCH = 16
SNRS = (0, -6, -12, -18)
# As V3_BANDS_HZ in oversample-ipc/src/classifier.rs: which frequencies each
# band of the grid hears, highest band first.
BANDS = ((5000, 15000), (5000, 10000), (3000, 6800), (1900, 4200), (1300, 2700), (500, 2000), (0, 900))
WITHIN = 4  # BAND_WITHIN in birdnet-worker/src/v3.rs
_head = []


def head():
    if not _head:
        from project_v3 import head as h

        _head.extend(h(PRUNED))
    return _head


def power(x):
    """Spectrogram [bins, frames], a full-scale sine is 1."""
    w = np.hanning(NFFT + 1)[:-1].astype(np.float32)
    f = np.stack([x[a : a + NFFT] for a in range(0, len(x) - NFFT + 1, HOP)])
    return (np.abs(np.fft.rfft(f * w, axis=1)) ** 2 * 4 / w.sum() ** 2).T


def smooth(p):
    return np.convolve(np.pad(p, 1, mode="edge"), np.ones(3) / 3, "valid")


# Edges tried for a class's own frequencies.
LOW = np.array([200, 350, 550, 800, 1150, 1600, 2200, 3000, 4000, 5200, 6500, 8000])
HIGH = np.array([900, 1300, 1800, 2400, 3200, 4200, 5400, 6800, 8500, 10500, 12500, 14900])


def own_range(s, pieces, classes):
    """The narrowest band, of the edges above, with which the model still names
    each piece's class nearly as surely as with all of the sound: raise the
    lower edge as far as it goes, then lower the upper one."""
    full = np.array([p[c] if p.argmax() == c else 0 for p, c in zip(predict(s, [in_noise(p) for p in pieces]), classes)])
    use = np.where(full >= 0.3)[0]
    print(len(pieces), "sounds,", len(use), "named without their surroundings", flush=True)
    lo, hi = np.zeros(len(pieces), int), np.full(len(pieces), len(HIGH) - 1)
    for side in ("low", "high"):
        # The largest number of steps that still works, by halving.
        a, b = np.zeros(len(pieces), int), np.full(len(pieces), len(LOW))
        while True:
            go = [i for i in use if b[i] - a[i] > 1]
            if not go:
                break
            mid = {i: (a[i] + b[i]) // 2 for i in go}
            band = {i: (LOW[mid[i]], HIGH[-1]) if side == "low" else (LOW[lo[i]], HIGH[len(HIGH) - 1 - mid[i]]) for i in go}
            runs = [i for i in go if band[i][1] > 1.2 * band[i][0]]
            P = predict(s, [in_noise(keep_band(pieces[i], *band[i])) for i in runs]) if runs else []
            ok = {i: p.argmax() == classes[i] and p[classes[i]] >= max(0.3, 0.7 * full[i]) for i, p in zip(runs, P)}
            for i in go:
                if ok.get(i):
                    a[i] = mid[i]
                else:
                    b[i] = mid[i]
        if side == "low":
            lo = a.copy()
        else:
            hi = len(HIGH) - 1 - a
    return {int(i): (float(LOW[lo[i]]), float(HIGH[hi[i]])) for i in use}


def frequency_range(piece, lo, hi):
    """The part of `lo` to `hi` within 20 dB of the piece's loudest frequency
    there, and that frequency."""
    loud = smooth(np.percentile(power(piece), 90, axis=1))
    loud[(HZ < lo) | (HZ > hi)] = 0
    use = np.where(loud >= loud.max() / 100)[0]
    return max(lo, HZ[use[0]] - 31), min(hi, HZ[use[-1]] + 31), float(HZ[loud.argmax()])


def in_noise(piece):
    w = noise()
    at = (lib.WIN - len(piece)) // 2
    w[at : at + len(piece)] += piece / piece.std() * 0.05
    return w


def keep_band(x, lo, hi, stop=False):
    f = np.fft.rfftfreq(len(x), 1 / R)
    edge = 30
    g = np.clip((f - lo) / edge + 1, 0, 1) * np.clip((hi - f) / edge + 1, 0, 1)
    return np.fft.irfft(np.fft.rfft(x) * (1 - g if stop else g), len(x)).astype(np.float32)


def noise(n=lib.WIN):
    return (RNG.standard_normal(n) * 0.002).astype(np.float32)


def predict(s, X):
    out = []
    for a in range(0, len(X), BATCH):
        out.append(s.run(["predictions"], {"input": np.stack(X[a : a + BATCH]).astype(np.float32)})[0])
        print(f"{min(a + BATCH, len(X))} of {len(X)}", end="\r", file=sys.stderr, flush=True)
    return np.concatenate(out)


def candidates():
    """Places in recordings where a moment's best class is not a bird, at most 4
    recordings of a class and 2 places of a recording: name, second, class."""
    d = dict(np.load(f"{lib.CACHE}/dense-more.npz"))
    raw = d["raw"].astype(np.float32)
    W, b, s = head()
    L = labels()
    kinds = np.array([r[3] for r in L])[-len(b) :]
    best, z = np.zeros(len(raw), int), np.zeros(len(raw), np.float32)
    for a in range(0, len(raw), 4000):
        q = 5 * (raw[a : a + 4000] @ W.T + b) / s
        best[a : a + 4000], z[a : a + 4000] = q.argmax(1), q.max(1)
    out, of_class = [], {}
    for i in np.argsort(-z):
        c, rec = best[i], str(d["rec"][i])
        if z[i] < 0 or kinds[c] in ("Aves", "Music"):
            continue
        recs = of_class.setdefault(c, {})
        if rec not in recs and len(recs) >= (12 if kinds[c] in ("Anthropogenic",) else 4):
            continue
        t = recs.setdefault(rec, [])
        if len(t) < 2 and all(abs(u - d["t"][i]) > 3 for u in t):
            t.append(float(d["t"][i]))
            out.append((rec, float(d["t"][i]), int(c)))
    return out


def paths():
    """Where each recording of dense.py is."""
    import glob

    from extract import B, X

    out = {}
    for d in ("no-bat-sounds/sounds", "sound-event-sounds/sounds", "no-bats-collection-proprietary/*", "talking-clips/audio", "bat-demo-sounds/sounds"):
        out.update((os.path.basename(p), p) for p in glob.glob(f"{X}/{d}/*"))
    for name in ("HSN", "POW"):
        out.update((f"{name}/{os.path.basename(p)[:-4]}", p) for p in glob.glob(f"{B}/{name}/data/**/*.ogg", recursive=True))
    return out


def clip_at(path, t, secs=9):
    """`secs` of a recording round second `t`, and `t` in it."""
    a = max(0.0, t - secs / 2)
    return lib.read(path, a, secs), t - a


def clips(out):
    """Windows of 3 s that may have such a class, and the model's scores."""
    todo = candidates()
    print(len(todo), "places in", len({r for r, _, _ in todo}), "recordings", flush=True)
    where = paths()
    with ThreadPoolExecutor(4) as ex:
        read = list(ex.map(lambda q: clip_at(where[q[0]], q[1]), todo))
    X, rec_of = [], []
    for (rec, _, _), (x, at) in zip(todo, read):
        a = int(np.clip((at - 1.5) * R, 0, max(0, len(x) - lib.WIN)))
        w = x[a : a + lib.WIN]
        if len(w) < lib.WIN or w.std() < 1e-6:
            continue
        rec_of.append(rec)
        X.append(w / w.std() * 0.05)
    P = predict(lib.session(gpu=False, threads=4), X)
    np.savez(f"{out}/clips.npz", X=np.stack(X).astype(np.float32), P=P.astype(np.float16), rec=rec_of)


def sounds(out):
    s = lib.session(gpu=False, threads=4)
    kinds = [r[3] for r in labels()]
    d = np.load(f"{out}/clips.npz")
    X, P = d["X"], d["P"]
    pieces, tries = [], []
    for i, rec in enumerate(d["rec"]):
        c = int(P[i].argmax())
        if P[i, c] < 0.35 or kinds[c] in ("Aves", "Music"):
            continue
        n = int(RNG.uniform(0.5, 2) * R)
        # The loudest of 5 places in the window.
        o = max(RNG.integers(0, lib.WIN - n, 5), key=lambda o: X[i][o : o + n].std())
        pieces.append(X[i][o : o + n])
        tries.append(dict(rec=str(rec), clip=i, c=c, kind=kinds[c]))
    own = own_range(s, pieces, [t["c"] for t in tries])
    # Only the sound at the class's own frequencies is used.
    only = {}
    for i, band in own.items():
        f = frequency_range(pieces[i], *band)
        x = keep_band(pieces[i], *f[:2])
        k = int(0.01 * R)
        x[:k] *= np.linspace(0, 1, k)
        x[-k:] *= np.linspace(1, 0, k)
        only[i] = x / x.std() * 0.05
        tries[i].update(lo=f[0], hi=f[1], loudest=f[2], n=len(x))
    Q = predict(s, [in_noise(x) for x in only.values()])
    good = [i for i, q in zip(only, Q) if q[tries[i]["c"]] >= 0.3 and q.argmax() == tries[i]["c"]]
    print(len(good), "still named with nothing but their own frequencies")
    np.save(f"{out}/pieces.npy", np.concatenate([only[i] for i in good]))
    json.dump([tries[i] for i in good], open(f"{out}/pieces.json", "w"))


def mix(out):
    """Windows of 3 s with one sound: in quiet noise, in another recording that
    is quieter, and in another recording that is loudest at other frequencies.
    Then windows with the sound again and again from start to end."""
    T = json.load(open(f"{out}/pieces.json"))
    flat = np.load(f"{out}/pieces.npy")
    at = np.cumsum([0] + [t["n"] for t in T])
    C = np.load(f"{out}/clips.npz")
    BP, rec = C["P"], C["rec"]
    # Without the rumble that no box is about, so that levels are of the rest.
    B = np.stack([keep_band(b, 200, 16000) for b in C["X"]])
    spec = np.stack([power(b).mean(1) for b in B])
    X, M = [], []
    for i, t in enumerate(T):
        piece = flat[at[i] : at[i + 1]]
        inside = (HZ >= t["lo"]) & (HZ <= t["hi"])
        other = np.where((rec != t["rec"]) & (BP[:, t["c"]] < 0.05))[0]
        # Half of the background's power and its loudest frequency are at others
        # than the sound's.
        apart = [j for j in other if not inside[spec[j].argmax()] and spec[j][~inside].sum() > spec[j][inside].sum()]
        again = piece
        while len(again) < lib.WIN + len(piece):
            again = np.concatenate([again, np.zeros(int(RNG.uniform(0.1, 0.5) * R), np.float32), piece])
        for case, snr in [("noise", None), ("quieter", 12), *(("louder", v) for v in SNRS * 2), *(("all through", v) for v in SNRS[:3])]:
            sound = piece
            if case == "all through":
                a = int(RNG.integers(0, len(again) - lib.WIN))
                sound = again[a : a + lib.WIN]
            n = len(sound)
            a = int(RNG.integers(0, lib.WIN - n + 1))
            if case == "noise":
                x, j = noise(), -1
            else:
                pool = other if case == "quieter" else apart
                if len(pool) == 0:
                    continue
                j = int(RNG.choice(pool))
                x = B[j] / B[j].std() * piece.std() * 10 ** (-snr / 20)
            x = x.astype(np.float32).copy()
            x[a : a + n] += sound
            x /= max(1e-9, x.std() / 0.05)
            # The times of the sound: within 12 dB of its loud frames.
            e = power(sound).sum(0)
            on = np.where(e >= np.percentile(e, 97) / 16)[0]
            t0 = (a + on[0] * HOP + NFFT / 4) / R
            t1 = (a + on[-1] * HOP + 3 * NFFT / 4) / R
            X.append(x)
            M.append(dict(piece=i, case=case, snr=snr, back=j, t0=t0, t1=t1))
    np.stack(X).astype(np.float32).tofile(f"{out}/windows.f32")
    json.dump(M, open(f"{out}/windows.json", "w"))
    print(len(M), "windows")


def tones():
    """Bursts of a tone and of noise a third of an octave wide in quiet noise."""
    hz = 200 * 2 ** np.arange(0, 6.21, 0.125)
    X = []
    t = np.arange(lib.WIN) / R
    on = ((t % 0.5) < 0.25) & (t > 0.9) & (t < 2.1)
    for f in hz:
        X.append(noise() + 0.05 * np.sin(2 * np.pi * f * t) * on)
    for f in hz:
        q = keep_band(RNG.standard_normal(lib.WIN).astype(np.float32), f * 2 ** (-1 / 6), f * 2 ** (1 / 6))
        X.append(noise() + 0.05 * q / q.std() * on)
    return hz, X + [noise() for _ in range(6)]


def read(out):
    mix(out)
    s = lib.session(gpu=False, threads=4)
    hz, X = tones()
    g = np.concatenate([s.run(["grid"], {"input": np.stack(X[a : a + BATCH]).astype(np.float32)})[0] for a in range(0, len(X), BATCH)])
    np.savez(f"{out}/tones.npz", hz=hz, grid=g.astype(np.float16))
    X = np.memmap(f"{out}/windows.f32", np.float32).reshape(-1, lib.WIN)
    G = np.lib.format.open_memmap(f"{out}/grids.npy", "w+", np.float16, (len(X), 1280, 7, 9))
    top = np.zeros((len(X), 5), int)
    conf = np.zeros((len(X), 5), np.float32)
    T, M = json.load(open(f"{out}/pieces.json")), json.load(open(f"{out}/windows.json"))
    own = np.zeros(len(X), np.float32)
    for a in range(0, len(X), BATCH):
        p, g = s.run(["predictions", "grid"], {"input": np.array(X[a : a + BATCH])})
        G[a : a + BATCH] = g
        top[a : a + BATCH] = np.argsort(-p, 1)[:, :5]
        conf[a : a + BATCH] = np.take_along_axis(p, top[a : a + BATCH], 1)
        own[a : a + BATCH] = [p[k, T[M[a + k]["piece"]]["c"]] for k in range(len(p))]
        print(f"{a + len(p)} of {len(X)}", end="\r", file=sys.stderr, flush=True)
    G.flush()
    np.savez(f"{out}/scores.npz", top=top, conf=conf, own=own)


def named(out):
    """The windows in which the model names the sound, as the app would: the
    best class, 0.25 or more."""
    T, M = json.load(open(f"{out}/pieces.json")), json.load(open(f"{out}/windows.json"))
    S = np.load(f"{out}/scores.npz")
    own = np.array([T[m["piece"]]["c"] for m in M])
    return T, M, np.where((S["top"][:, 0] == own) & (S["conf"][:, 0] >= 0.25))[0]


def readouts(grid, w, b):
    """A class's score in each band, read in four ways. `w`, `b`: its row of the
    last layer. Also the steps it is heard in."""
    from times import heard

    h = heard((w @ lib.gmean(grid, 1) + b)[None], 2, 2)[0]
    g = grid[:, :, h]
    whole = lib.gmean(g.reshape(len(g), -1), 1)
    part = np.clip(g, 6.1035156e-05, None) ** lib.POWER
    return h, {
        "band": w @ lib.gmean(g, 2) + b,
        "best cell": (np.einsum("v,vbk->bk", w, g) + b).max(1),
        "left out": w @ whole - np.array([w @ lib.gmean(np.delete(g, k, 1).reshape(len(g), -1), 1) for k in range(7)]),
        "share": (w * whole) @ (part.sum(2) / part.sum((1, 2))[:, None]),
    }


def hull(z, within=WITHIN):
    on = [BANDS[k] for k in range(7) if z[k] >= z.max() - within]
    return on, (max(250, min(a for a, _ in on)), max(b for _, b in on))


def cases(out):
    T, M, use = named(out)
    G = np.load(f"{out}/grids.npy", mmap_mode="r")
    W, b, s = head()
    off = len(labels()) - len(b)
    keep = {}
    os.makedirs(f"{out}/limited", exist_ok=True)
    if not os.path.exists(f"{out}/limited/windows.f32"):
        os.symlink(f"{os.path.abspath(out)}/windows.f32", f"{out}/limited/windows.f32")
    with open(f"{out}/cases.txt", "w") as f, open(f"{out}/limited/cases.txt", "w") as limited:
        for i in use:
            c = T[M[i]["piece"]]["c"] - off
            h, r = readouts(np.array(G[i], np.float32), 5 * W[c] / s, 5 * b[c] / s)
            for k, v in r.items():
                keep.setdefault(k, []).append(v)
            bits = sum(1 << k for k in range(9) if h[k])
            on, (lo, hi) = hull(r["band"])
            print(i, bits, 250, 15000, *(x for q in on for x in q), file=f)
            print(i, bits, lo, hi, file=limited)
    np.savez(f"{out}/bands.npz", use=use, **{k: np.array(v) for k, v in keep.items()})


def real(out):
    os.makedirs(f"{out}/real", exist_ok=True)
    d = np.load(f"{out}/clips.npz")
    X, P = d["X"], d["P"]
    L = labels()
    kinds = np.array([r[3] for r in L])
    W, b, s = head()
    off = len(L) - len(b)
    use = np.where((P.max(1) >= 0.25) & ~np.isin(kinds[P.argmax(1)], ("Aves", "Music")))[0]
    m = lib.session(gpu=False, threads=4)
    rows = []
    with open(f"{out}/real/cases.txt", "w") as f:
        for a in range(0, len(use), BATCH):
            p, g = m.run(["predictions", "grid"], {"input": X[use[a : a + BATCH]].astype(np.float32)})
            for k in range(len(p)):
                c = int(p[k].argmax())
                h, r = readouts(g[k].astype(np.float32), 5 * W[c - off] / s, 5 * b[c - off] / s)
                on, _ = hull(r["band"])
                print(a + k, sum(1 << j for j in range(9) if h[j]), 250, 15000, *(x for q in on for x in q), file=f)
                rows.append(dict(name=L[c][2], c=c, kind=L[c][3], rec=str(d["rec"][use[a + k]])))
    X[use].astype(np.float32).tofile(f"{out}/real/windows.f32")
    json.dump(rows, open(f"{out}/real/rows.json", "w"))


def report_real(out):
    rows, T = json.load(open(f"{out}/real/rows.json")), json.load(open(f"{out}/pieces.json"))
    chosen, among = boxes(f"{out}/real/boxes.txt")
    old = {i: max(s, key=lambda q: q[1])[3] for i, s in among.items()}
    moved = [i for i in old if old[i] != chosen[i]]
    print(f"\n6. {len(rows)} windows of 3 s of {len({r['rec'] for r in rows})} recordings as they are, with a class that is not a bird")
    print(f"The box is another one in {len(moved)}. Where the class's own frequencies are known from other")
    print("recordings (the sounds above), the share of boxes whose middle is in them:")
    known = []
    for i, r in enumerate(rows):
        t = [q for q in T if q["c"] == r["c"] and q["rec"] != r["rec"]]
        if t and i in old and old[i]:
            known.append((i in moved, *(min(q["lo"] for q in t) <= (b[0][2] + b[0][3]) / 2 <= max(q["hi"] for q in t) for b in (old[i], chosen[i]))))
    known = np.array(known)
    for label, q in (("all", known[:, 0] >= 0), ("with another box", known[:, 0])):
        print(f"  {label:18s}{q.sum():4d} windows: as it was {known[q, 1].mean():.2f}, now {known[q, 2].mean():.2f}")
    print("\nThe boxes that are other ones (Hz):")
    hz = lambda b: f"{b[0][2]:.0f} to {b[0][3]:.0f}" if b else "none"
    for i in sorted(moved, key=lambda i: (rows[i]["kind"], rows[i]["name"])):
        print(f"  {rows[i]['kind'][:9]:10s}{rows[i]['name'][:34]:35s}{hz(old[i]):18s}now {hz(chosen[i])}")


def boxes(path):
    """What the app's code chose for each window, and the sounds it chose from:
    (loudest Hz, score, dB louder at the times heard, boxes)."""
    chosen, among = {}, {}
    for line in open(path):
        f = line.rstrip("\n").split(" ")
        b = [tuple(map(float, q.split(","))) for q in f[-1].split(";") if q]
        if f[1] == "chosen":
            chosen[int(f[0])] = b
        else:
            among.setdefault(int(f[0]), []).append((*map(float, f[2:5]), b))
    return chosen, among


def shared(a, b, c, d):
    return max(0, min(b, d) - max(a, c)) / (max(b, d) - min(a, c))


def judge(b, t, m):
    """A box against the sound: overlap in frequency (shared over the two
    together), whether it has the loudest frequency, overlap in time."""
    if not b:
        return 0, 0, 0
    lo, hi = b[0][2:]
    first, last = min(q[0] for q in b), max(q[1] for q in b)
    return shared(lo, hi, t["lo"], t["hi"]), lo <= t["loudest"] <= hi, shared(first, last, m["t0"], m["t1"])


def report_bands(out):
    d = np.load(f"{out}/tones.npz")
    hz, g = d["hz"], d["grid"].astype(np.float32)
    n = len(hz)
    base = g[2 * n :].mean(0)
    print("1. The frequencies of the 7 bands, highest first")
    print("How much each band's 1,280 values change when a sound is added to quiet noise")
    print(f"({n} frequencies from 200 Hz to 14 kHz). `most`: it is the band that changes most.")
    print("`half`: it changes at least half as much as the band that changes most.\n")
    print("  band   tones: most          half                noise 1/3 octave wide: most   half")
    change = [np.sqrt(((q - base) ** 2).mean((1, 3))) for q in (g[:n], g[n : 2 * n])]
    for k in range(7):
        row = f"  {k + 1:4d}"
        for c in change:
            most, half = hz[c.argmax(1) == k], hz[c[:, k] >= 0.5 * c.max(1)]
            row += "".join(f"   {f'{q[0]:.0f} to {q[-1]:.0f} Hz ({len(q)})' if len(q) else 'none':22s}" for q in (most, half))
        print(row)
    print("\nBands 1, 3, 4 change with many sounds outside their frequencies, by about half")
    print("as much. The class scores do not follow that (below).")


def report(out):
    T, M, use = named(out)
    report_bands(out)
    d = np.load(f"{out}/bands.npz")
    t = [T[M[i]["piece"]] for i in use]
    name = {None: "", 12: " 12", 0: " 0", -6: " -6", -12: " -12", -18: " -18"}
    case = np.array([M[i]["case"] + name[M[i]["snr"]] for i in use])
    every = np.array([m["case"] + name[m["snr"]] for m in M])
    order = list(dict.fromkeys(every))
    kind = np.array([q["kind"] for q in t])
    print(f"\n2. {len(T)} sounds of {len({q['rec'] for q in T})} recordings and {len({q['c'] for q in T})} classes, in {len(M)} windows of 3 s")
    print("noise: in quiet noise. quieter: in another recording 12 dB under the sound. louder:")
    print("in one that is loudest at other frequencies, the sound's level over it in dB. all")
    print("through: as louder, with the sound again and again in the whole window.")
    print("The model names the sound (best class, 0.25 or more) in:")
    for c in order:
        print(f"  {c:16s}{(case == c).sum():4d} of {(every == c).sum()}")
    print("\n3. The class's best band, by four readings of the last layer over the steps it is heard in")
    print("band: on each band's average. best cell: on each band and step, the best step. left out: how")
    print("far the score falls without the band. share: the band's part of each value in the average.")
    print("Share of windows in which the sound's loudest frequency is in the best band's range (the")
    print("ranges of V3_BANDS_HZ), and in which the best band's range has some of the sound:\n")
    print("  " + " " * 24 + "n     " + "   ".join(f"{k:>11s}" for k in d.files[1:]))
    sets = [("all", kind != ""), *((k, kind == k) for k in np.unique(kind)), *((c, case == c) for c in order)]
    at = {k: d[k].argmax(1) for k in d.files[1:]}
    for label, q in sets:
        cells = []
        for k in at:
            r = [BANDS[b] for b in at[k]]
            loud = np.array([a <= x["loudest"] <= b for (a, b), x in zip(r, t)])
            some = np.array([a < x["hi"] and b > x["lo"] for (a, b), x in zip(r, t)])
            cells.append(f"{loud[q].mean():.2f}  {some[q].mean():.2f}")
        print(f"  {label:20s}{q.sum():5d}     " + "    ".join(cells))
    z = np.sort(d["band"], 1)
    print("\nThe best band's score over the second best, before the sigmoid (10, 50, 90%):", " ".join(f"{x:.1f}" for x in np.percentile(z[:, -1] - z[:, -2], [10, 50, 90])))

    chosen, among = boxes(f"{out}/boxes.txt")
    limited, _ = boxes(f"{out}/limited/boxes.txt")
    Z = dict(zip(use, d["band"]))

    def pick(i, key, ok=lambda s: True):
        s = among.get(i, [])
        s = [q for q in s if ok(q)] or s
        return max(s, key=key)[3] if s else []

    def in_bands(i, within=WITHIN, wider=1.0):
        on, _ = hull(Z[i], within)
        return lambda s: any(a / wider <= s[0] <= b * wider for a, b in on)

    prominent = lambda s: s[1]
    rules = {
        "most prominent (as it was)": lambda i: pick(i, prominent),
        "loudest in the class's bands": lambda i: pick(i, prominent, in_bands(i)),
        "  or near them (THE APP)": lambda i: chosen.get(i, []),
        "  only the best band": lambda i: pick(i, prominent, in_bands(i, 0)),
        "  bands within 2": lambda i: pick(i, prominent, in_bands(i, 2)),
        "  bands within 6": lambda i: pick(i, prominent, in_bands(i, 6)),
        "  ranges 1/6 octave wider": lambda i: pick(i, prominent, in_bands(i, wider=2 ** (1 / 6))),
        "  ranges 1/6 octave narrower": lambda i: pick(i, prominent, in_bands(i, wider=2 ** (-1 / 6))),
        "looked for only in the bands": lambda i: limited.get(i, []),
        "louder when heard, most": lambda i: pick(i, lambda s: s[2]),
        "prominent x louder when heard": lambda i: pick(i, lambda s: s[1] * min(1, max(0.01, s[2] / 6))),
        "in the bands, louder when heard": lambda i: pick(i, lambda s: s[2], in_bands(i)),
        "the best of the sounds found": lambda i: max((q[3] for q in among.get(i, [])), key=lambda b: judge(b, T[M[i]["piece"]], M[i])[0], default=[]),
    }
    without = np.mean([not any(map(in_bands(i), among.get(i, []))) for i in use])
    J = {k: np.array([judge(r(i), T[M[i]["piece"]], M[i]) for i in use], float) for k, r in rules.items()}
    print("\n4. Boxes, by how the sound is chosen of those that stand out at the times heard")
    print("Overlap in frequency (shared range over both ranges together) / share of boxes with the")
    print("sound's loudest frequency / overlap in time. `loudest in the class's bands`: the sound with")
    print(f"its loudest frequency in the bands that score within {WITHIN} of the best one, or the most prominent")
    print(f"one in the {without * 100:.0f}% of windows without such a sound. There, the app takes the part near the bands")
    print("of a sound that reaches into them, or looks in the bands alone. The last row is the most that")
    print("choosing can do.")
    text = lambda j, q: "/".join(f"{x:.2f}" for x in j[q].mean(0))
    groups = [*((c, case == c) for c in order[:2]), ("louder, all", np.char.startswith(case, "louder")), ("all through, all", np.char.startswith(case, "all"))]
    for some in (groups, [(c, case == c) for c in order[2:]]):
        print("\n  " + " " * 34 + "".join(f"{c:18s}" for c, _ in some))
        for k, j in J.items():
            print(f"  {k:34s}" + "".join(f"{text(j, q):18s}" for _, q in some))
    was, now = J["most prominent (as it was)"], J["  or near them (THE APP)"]
    print("\n5. As it was, and in the app now, with a louder background (`louder` and `all through`)")
    noisy = groups[2][1] | groups[3][1]
    for k in np.unique(kind):
        q = noisy & (kind == k)
        if q.any():
            print(f"  {k:16s}{q.sum():4d}   {text(was, q)}   {text(now, q)}")
    piece = np.array([M[i]["piece"] for i in use])
    for label, q in groups:
        diff = (now - was)[q]
        ids = np.unique(piece[q])
        by = [diff[piece[q] == p, 0] for p in ids]
        rng = np.random.default_rng(1)
        means = [np.concatenate([by[k] for k in rng.integers(0, len(by), len(by))]).mean() for _ in range(2000)]
        print(f"  {label:18s}{q.sum():4d} windows: another box in {(np.abs(diff).max(1) > 1e-6).mean() * 100:3.0f}%, overlap in frequency better by 0.1 in {(diff[:, 0] > 0.1).sum()}, worse in {(diff[:, 0] < -0.1).sum()}; mean change {diff[:, 0].mean():+.2f} (95% of resamplings of the sounds: {np.percentile(means, 2.5):+.2f} to {np.percentile(means, 97.5):+.2f})")
    report_real(out)


if __name__ == "__main__":
    stages = {"clips": clips, "sounds": sounds, "read": read, "cases": cases, "real": real, "report": report}
    stages[sys.argv[1]](sys.argv[2])
