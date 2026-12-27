"""All the features of a recording on one timeline, from several models.

  python features.py reference     how common each value is, over about 240 excerpts
                                   -> CACHE/features.npz (about 15 minutes)

A feature is one of:
  share     already 0 to 1: how sure a model is, or its share of a group
  amount    a measurement that means "more" or "less"; its place among the
            reference excerpts gives the 0 to 1
  value     where something is (a pitch, a vowel). It has no "more"; `of` names
            the feature that says whether it is there at all.

read(x) gives the values. score(values) gives, for each feature and moment:
  here      0 to 1, how much of it there is
  change    -1 to 1, how rare a change like this one is for this feature: 0.33 is
            the largest 10% of its changes, 0.67 the largest 1%, 1 the largest
            0.1%. Under 0: it went away.
"""

import importlib.util
import os
import sys
import warnings
from dataclasses import dataclass

import numpy as np

import maps
from maps import CACHE, layers, lib

HERE = os.path.dirname(os.path.abspath(__file__))
FPS = 25
FILE = f"{CACHE}/features.npz"
SPECIES = 4  # species given for a recording


def module(name, path):
    """A module of another folder whose name is also used here (both have a lib.py)."""
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, path))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


small = module("small_lib", "../small-models/lib.py")
import bundle  # noqa: E402
import strokes  # noqa: E402
import textures  # noqa: E402
import times  # noqa: E402
from decode import labels  # noqa: E402


@dataclass
class Feature:
    id: str
    name: str
    model: str
    kind: str = "amount"
    unit: str = ""
    of: str = ""
    band: tuple = None  # Hz
    own: bool = False  # it measures a change itself


BANDS = [("100 to 500 Hz", 100, 500), ("0.5 to 2 kHz", 500, 2000), ("2 to 6 kHz", 2000, 6000), ("6 to 15 kHz", 6000, 15000)]
REGIONS = ["Insects", "Music", "Rain or hiss", "Low rumble", "Clicks and rustles", "Motors", "Dawn birdsong", "Separate calls", "Crowd and voices", "Quiet outdoors"]
TAGS = ["Speech", "Singing", "Laughter", "Music", "Guitar", "Piano", "Drum", "Bass guitar", "Bird", "Insect", "Cricket", "Frog", "Dog", "Wind", "Rain", "Thunder", "Water", "Vehicle", "Engine", "Crowd", "Footsteps", "Clicking", "Bell", "Whistling", "Silence"]
SOUNDS = ["Vowel", "Hissing consonant", "Stop consonant", "Nasal (m, n)", "Glide (w, y, l, r)"]
DSP, B4, B2, BL, WH, BP, BT, MN, SV, SL = "Signal", "BirdNET 4th stage", "BirdNET 2nd stage", "BirdNET last layer", "Whisper", "Basic Pitch", "Beat This!", "EfficientAT", "Silero", "Source layers"

FEATURES = [
    Feature("level", "Loudness", DSP, unit="dB"),
    *[Feature(f"level{i}", f"Loudness, {n}", DSP, unit="dB", band=(a, b)) for i, (n, a, b) in enumerate(BANDS)],
    Feature("onset", "Sudden start", DSP, unit="dB", own=True),
    Feature("tonal", "Clear tone, not noise", DSP),
    Feature("entropy", "Spread over frequencies", DSP),
    Feature("strongest", "Strongest frequency", DSP, "value", "Hz", "tonal"),
    Feature("centre", "Centre frequency", DSP, "value", "Hz", "level"),
    Feature("pitched", "Regular vibration", DSP),
    Feature("pitch", "Pitch", DSP, "value", "Hz", "pitched"),
    Feature("throb", "Steady pulsing", DSP),
    Feature("throbs", "Pulses a second", DSP, "value", "/s", "throb"),
    Feature("repeat", "Repeats itself", DSP),
    Feature("period", "Time between repeats", DSP, "value", "s", "repeat"),
    *[Feature(f"new{i}", f"New kind of sound, {n}", B4, own=True, band=(a, b)) for i, (n, a, b) in enumerate(BANDS)],
    *[Feature(f"{k}{i}", f"{t}, {n}", B4, "amount" if k == "start" else "share", band=(a, b)) for k, t in (("tone", "Tone"), ("stack", "Harmonics"), ("pulses", "Pulses"), ("noise", "Noise"), ("start", "Start")) for i, (n, a, b) in enumerate(BANDS)],
    *[Feature(k, t, B2, "share") for k, t in (("rising", "Rising line"), ("falling", "Falling line"), ("flat", "Level line"), ("click", "Click"))],
    *[Feature(f"region{i}", n, BL, "share") for i, n in enumerate(REGIONS)],
    *[Feature(f"mark-{m}", m.replace("-", " ").capitalize(), BL, "share") for m in bundle.IDS],
    *[Feature(f"species{i}", "", BL, "share") for i in range(SPECIES)],
    Feature("speech", "Speech", SV, "share"),
    *[Feature(f"say{i}", n, WH, "share", of="speech") for i, n in enumerate(SOUNDS)],
    Feature("open", "Vowel: closed to open", WH, "value", "", "say0"),
    Feature("back", "Vowel: front to back", WH, "value", "", "say0"),
    Feature("note", "Musical note", BP, "share"),
    Feature("strike", "Note starts", BP, "share"),
    Feature("notes", "Notes at once", BP, unit="notes"),
    Feature("top", "Highest note", BP, "value", "note", "note"),
    Feature("bottom", "Lowest note", BP, "value", "note", "note"),
    Feature("beat", "Beat", BT, "share"),
    Feature("bar", "First beat of a bar", BT, "share"),
    *[Feature(f"tag{i}", n, MN, "share") for i, n in enumerate(TAGS)],
    Feature("lines", "Lines", SL),
    Feature("transients", "Transients", SL),
    Feature("echo", "Echo", SL),
]
AT = {f.id: i for i, f in enumerate(FEATURES)}


def to(a, fps, n):
    """Columns of `a` [..., T], whose middles are at (i + 0.5) / fps, at the n
    moments of this file. Faster ones are brought down with their highest value,
    so that no short sound is lost."""
    a = np.atleast_2d(a)
    if fps > FPS * 1.5:
        edge = (np.arange(n + 1) / FPS * fps).astype(int)
        out = np.stack([a[:, min(p, a.shape[1] - 1) : max(q, p + 1)].max(1) if p < a.shape[1] else a[:, -1] for p, q in zip(edge, edge[1:])], 1)
    else:
        c = np.clip((np.arange(n) + 0.5) / FPS * fps - 0.5, 0, a.shape[1] - 1)
        c0 = np.minimum(c.astype(int), max(0, a.shape[1] - 2))
        c1 = np.minimum(c0 + 1, a.shape[1] - 1)
        out = a[:, c0] * (1 - (c - c0)) + a[:, c1] * (c - c0)
    return out[0] if len(out) == 1 else out


def signal(x, n):
    out = {}
    L = maps.spectrum(x)
    P = 10 ** (L / 10)
    f = maps.HZ
    out["level"] = to(10 * np.log10(P.sum(0)), 100, n)
    for i, (_, a, b) in enumerate(BANDS):
        out[f"level{i}"] = to(10 * np.log10(P[(f >= a) & (f < b)].sum(0)), 100, n)
    rise = np.zeros_like(L)
    rise[:, 3:] = L[:, 3:] - L[:, :-3]
    out["onset"] = to(np.clip(rise, 0, None).mean(0), 100, n)
    N, hop = 2048, 320
    p = np.pad(x, N // 2)
    T = len(x) // hop
    fr = p[np.arange(T)[:, None] * hop + np.arange(N)[None]] * np.hanning(N)
    S = np.abs(np.fft.rfft(fr, 2 * N, axis=1)) ** 2
    hz = np.fft.rfftfreq(2 * N, 1 / lib.RATE)
    ok = (hz > 100) & (hz < 15000)
    # The background of each frequency is left out of what describes the sound.
    F = np.clip(S[:, ok] - 1.5 * np.median(S[:, ok], 0), 0, None) + 1e-12
    F[F.sum(1) < 0.05 * S[:, ok].sum(1)] = S[:, ok][F.sum(1) < 0.05 * S[:, ok].sum(1)] + 1e-12
    q = F / F.sum(1, keepdims=True)
    e = -(q * np.log(q)).sum(1) / np.log(q.shape[1])
    out["entropy"], out["tonal"] = to(e, 100, n), to(1 - e, 100, n)
    mid = lambda v: v[np.clip(((np.arange(n) + 0.5) / FPS * 100).astype(int), 0, len(v) - 1)]
    out["strongest"], out["centre"] = mid(np.log2(hz[ok][F.argmax(1)])), mid((q * np.log2(hz[ok])).sum(1))
    # Vibration: the highest peak of the autocorrelation, 60 to 2000 Hz.
    ac = np.fft.irfft(S, axis=1)[:, :N]
    w = np.fft.irfft(np.abs(np.fft.rfft(np.hanning(N), 2 * N)) ** 2)[:N]
    ac = ac / (ac[:, :1] + 1e-9) / np.maximum(w / w[0], 0.05)
    lo, hi = lib.RATE // 2000, lib.RATE // 60
    a = ac[:, lo:hi]
    peak = (a[:, 1:-1] > a[:, :-2]) & (a[:, 1:-1] >= a[:, 2:])
    v = np.where(peak, a[:, 1:-1], 0)
    best = v.max(1)
    first = (v > 0.9 * best[:, None]).argmax(1)  # the shortest of about equal ones
    out["pitched"], out["pitch"] = to(np.clip(best, 0, 1), 100, n), mid(np.log2(lib.RATE / (first + 1 + lo)))
    # Pulsing: the strongest rhythm of the loudness, 3 to 40 a second, in 1 s.
    le = np.sqrt(P.sum(0))
    g = np.pad(le, 50, mode="reflect")
    env = np.lib.stride_tricks.sliding_window_view(g, 100)[: len(le)][::4]
    env = env / (env.mean(1, keepdims=True) + 1e-9) - 1
    M = np.abs(np.fft.rfft(env * np.hanning(100), 400, axis=1)) ** 2
    mf = np.fft.rfftfreq(400, 0.01)
    ok = (mf >= 3) & (mf <= 40)
    k = M[:, ok].argmax(1)
    share = np.array([M[i, ok][max(0, j - 4) : j + 5].sum() for i, j in enumerate(k)]) / (M[:, mf > 0.5].sum(1) + 1e-9)
    out["throb"] = to(share * np.minimum(1, np.sqrt((env**2).mean(1)) * 3), 25, n)
    out["throbs"] = mid(np.repeat(np.log2(mf[ok][k]), 4))
    # Repeats: how like the last 0.5 s is to an earlier 0.5 s, up to 6 s ago.
    D = maps.surprise(None, 4, L)[:, : L.shape[1] // 10 * 10].reshape(96, -1, 10).mean(2)
    D = np.clip(D, 0, None)
    m = D.shape[1]
    pa = np.stack([np.concatenate([np.zeros(96 * max(0, 4 - t)), D[:, max(0, t - 4) : t + 1].T.ravel()]) for t in range(m)])
    pa = pa - pa.mean(1, keepdims=True)
    pa /= np.linalg.norm(pa, axis=1, keepdims=True) + 1e-6
    C = pa @ pa.T
    rep, per = np.zeros(m), np.full(m, 1.0)
    for t in range(m):
        a0 = max(0, t - 60)
        if t - 4 > a0:
            c = C[t, a0 : t - 3]
            j = len(c) - 1 - c[::-1].argmax()
            rep[t], per[t] = max(0, c[j]), (t - a0 - j) / 10
    out["repeat"], out["period"] = to(rep, 10, n), to(np.log2(per), 10, n)
    return out


_head = None


def birdnet(s, x, n):
    """The stages, joined from windows 1/3 s apart, and the last layer's steps."""
    hop = lib.RATE // 3
    count = int(np.ceil(len(x) / hop)) + 8
    p = np.pad(x, (4 * hop + hop // 2, lib.WIN + 9 * hop))
    # Window w's step k is the third of a second w + k - 4 (its middle).
    X = np.stack([p[w * hop : w * hop + lib.WIN] for w in range(count)])
    st, G, W3 = maps.stages(s, x), [], []
    for i in range(0, count, 16):
        w3, g = s.run(["predictions", "grid"], {"input": X[i : i + 16].astype(np.float32)})
        G.append(g), W3.append(w3)
    G, W3 = np.concatenate(G), np.concatenate(W3)
    raw = lib.gmean(G, 2).transpose(0, 2, 1)  # window, step, 1280
    d, r, z4, z2 = (np.load(f"{lib.CACHE}/{q}.npz") for q in ("axes", "regions", "textures", "strokes"))
    v = lib.prep(raw) - d["place"]
    m = count - 8
    # A window starts 4.5 thirds before x, so step k of window w has its middle at (w + k - 4) / 3 s.
    use = lambda a: np.stack([np.mean([a[t - k + 4, k] for k in range(2, 7) if 0 <= t - k + 4 < count], 0) for t in range(m)])
    out = {}
    e = use(v) - d["mean"]
    pr = e @ d["axes"].T
    D = ((pr[:, None] - r["centers"][None]) ** 2).sum(2)
    W = np.exp(-(D - D.min(1, keepdims=True)) / 0.03)
    W /= W.sum(1, keepdims=True)
    third = lambda a: np.stack([np.interp((np.arange(n) + 0.5) / FPS, np.arange(len(a)) / 3, a[:, i]) for i in range(a.shape[1])])
    for i, a in enumerate(third(W)):
        out[f"region{i}"] = a
    w, low = bundle.marks()
    for k, a in zip(bundle.IDS, third(np.clip(e @ w.T - low[:, 0], 0, 1))):
        out[f"mark-{k}"] = a
    # How sure the model is of a species in the 3 s, at the steps where it hears
    # it: those with a score near the best step's (times.py). A step's own score
    # is too high for species that are not there.
    # Only windows with nothing but the recording in them: near silence gives a
    # few species about 25%.
    full = W3[5 : max(6, m - 4)]
    top = np.argsort(-full.max(0))[:SPECIES]
    logit = times.group_scores(raw.reshape(-1, 1280))[2].reshape(count, 9, -1)[..., top]
    near = 1 / (1 + np.exp(-2 * (logit - logit.max(1, keepdims=True) + 2)))
    conf = use(W3[:, None, top] * near)
    rows = labels()[-W3.shape[1] :]
    names = [rows[i][2] or rows[i][1] for i in top]
    for i, a in enumerate(third(conf)):
        out[f"species{i}"] = a
    # What the 4th stage says is in each cell, by band.
    ref = np.load(f"{CACHE}/reference.npz")
    whole = {}
    for k in ("s2", "s4"):
        a, fps = st[k]
        whole[k] = a * ref[f"{k}_sd"][:, :, None] + ref[f"{k}_mean"].mean(2)[:, :, None], fps
    a, fps = whole["s4"]
    kinds, start = textures.read(a, "s4", z4)
    h = a.shape[1]
    y = strokes.scale()
    row_band = [slice(int(np.floor(y(b) * h)), max(int(np.floor(y(b) * h)) + 1, int(np.round(y(q) * h)))) for _, q, b in BANDS]
    for i, sl in enumerate(row_band):
        for j, k in enumerate(("tone", "stack", "pulses", "noise")):
            out[f"{k}{i}"] = to(kinds[1 + j, sl].mean(0), fps, n)
        out[f"start{i}"] = to(start[sl].mean(0), fps, n)
    nov = maps.novelty(s, x, 1, st)["s4"]
    for i, (_, q, b) in enumerate(BANDS):
        out[f"new{i}"] = to(nov[(maps.HZ >= q) & (maps.HZ < b)].max(0), 100, n)
    a, fps = whole["s2"]
    c, _, rise = strokes.read(a, "s2", z2)
    line = c[1]
    for k, ok in (("rising", rise > 0.012), ("falling", rise < -0.012), ("flat", np.abs(rise) <= 0.012)):
        out[k] = to((line * ok).max(0), fps, n)
    # A click covers several rows.
    out["click"] = to(np.sort(c[2], 0)[-6:].mean(0), fps, n)
    more = dict(names=names, kinds=kinds, start=start, stages=st, windows=W3, full=full, raw=raw, grid=G, use=use, third=third)
    return out, more


_silero = None


def voices(x16, n):
    import onnxruntime as ort

    global _silero
    if _silero is None:
        p = os.path.join(HERE, "../../../batchi-extras/talking-clips/venv/lib/python3.12/site-packages/silero_vad/data/silero_vad_16k_op15.onnx")
        _silero = ort.InferenceSession(p, providers=["CPUExecutionProvider"]), small.ort_session(os.path.join(HERE, "../small-models/app/speech.onnx"))
    vad, sp = _silero
    state, ctx, pr = np.zeros((2, 1, 128), np.float32), np.zeros(64, np.float32), []
    for a in range(0, len(x16) - 511, 512):
        y, state = vad.run(None, {"input": np.concatenate([ctx, x16[a : a + 512]])[None], "state": state, "sr": np.array(16000, np.int64)})
        pr.append(float(y[0, 0]))
        ctx = x16[a + 448 : a + 512]
    out = {"speech": to(np.array(pr), 31.25, n)}
    y = []
    half = 8000  # 2 s windows, their middle 1 s
    p = np.pad(x16, (half, 3 * half))
    for a in range(0, len(x16), 2 * half):
        w = p[a : a + 4 * half]
        y.append(sp.run(None, {"input_features": small.log_mel(np.pad(w, (0, 4 * half - len(w))), 200)[None]})[0][0][25:75])
    y = np.concatenate(y)
    k = np.exp(y[:, :6] - y[:, :6].max(1, keepdims=True))
    k /= k.sum(1, keepdims=True)
    # It names a kind for any sound, so its answers count only where Silero hears speech.
    for i in range(5):
        out[f"say{i}"] = to(k[:, i], 50, n) * out["speech"]
    out["open"], out["back"] = (np.interp((np.arange(n) + 0.5) / FPS, (np.arange(len(y)) + 0.5) / 50, y[:, 6 + i]) for i in (0, 1))
    return out


def music(x22, n):
    note, start, _ = small.notes(x22)
    f = small.BP_FPS
    on = note > 0.3
    out = {"note": to(note.max(1), f, n), "strike": to(start.max(1), f, n), "notes": to(on.sum(1).astype(float), f, n)}
    any_ = on.any(1)
    for k, v in (("bottom", np.where(any_, on.argmax(1), 40)), ("top", np.where(any_, 87 - on[:, ::-1].argmax(1), 40))):
        i = np.clip(((np.arange(n) + 0.5) / FPS * f).astype(int), 0, len(v) - 1)
        out[k] = v[i] + 21.0
    b, d = small.beats(x22)
    for k, v in (("beat", b), ("bar", d)):
        out[k] = to(1 / (1 + np.exp(-v)), 50, n)
    return out


def tags(x, n):
    names = small.tag_model()[2]
    at = [list(names).index({"Footsteps": "Walk, footsteps"}.get(t, t)) for t in TAGS]
    # 2 s windows, 0.5 s apart.
    p = np.pad(x, lib.RATE)
    hop = lib.RATE // 2
    X = np.stack([p[a : a + 2 * lib.RATE] for a in range(0, len(x) + 1, hop) if a + 2 * lib.RATE <= len(p)])
    P = np.concatenate([small.tags(X[i : i + 32])[0] for i in range(0, len(X), 32)])[:, at]
    t = np.arange(len(X)) * 0.5
    return {f"tag{i}": np.interp((np.arange(n) + 0.5) / FPS, t, P[:, i]) for i in range(len(TAGS))}


_fast = None


def layers_of(x, n):
    """Mean strength of the pictures of Source layers over the frequencies."""
    global _fast
    import torch

    if _fast is None:
        sys.path.append(os.path.join(HERE, "../../../batchi-extras/synth-scenes"))
        _fast = small.ort_session(os.path.join(HERE, "../source-layers/source-layers-fast.onnx")), module("fast_feats", "../../../batchi-extras/synth-scenes/fast/feats.py")
    net, ff = _fast
    hop, own, ctx = 128, 1024, 64
    p = np.pad(x / (np.abs(x).max() + 1e-9) * 0.7, (ctx * hop, (own + ctx) * hop))
    got = []
    for a in range(0, len(x), own * hop):
        w = p[a : a + (own + 2 * ctx) * hop]
        w = np.pad(w, (0, (own + 2 * ctx) * hop - len(w)))
        f = ff.feats(torch.as_tensor(w[None], dtype=torch.float32), ("512",), "re", 256).numpy()
        y = net.run(None, {"x": f})[0][0]
        # 32 values for each cell of a picture: 8 rows and 4 columns. Only the time is kept.
        y = (1 / (1 + np.exp(-y))).reshape(3, 32, y.shape[1], y.shape[2]).mean((1, 2))
        got.append(y[:, ctx // 4 : -(ctx // 4)])
    y = np.concatenate(got, 1)
    return {k: to(v, lib.RATE / hop / 4, n) for k, v in zip(("lines", "transients", "echo"), y)}


def read(s, x):
    """x at 32 kHz -> values [features, moments], and what else BirdNET gave:
    the species' names, the 4th stage's kinds [5, rows, columns] and its starts,
    and what sources.py needs."""
    import soxr

    x = (x / (np.abs(x).max() + 1e-9) * 0.5).astype(np.float32)
    n = int(len(x) / lib.RATE * FPS)
    v = signal(x, n)
    b, more = birdnet(s, x, n)
    v |= b | voices(soxr.resample(x, 32000, 16000).astype(np.float32), n) | music(soxr.resample(x, 32000, 22050).astype(np.float32), n) | tags(x, n) | layers_of(x, n)
    return np.stack([v[f.id] for f in FEATURES]).astype(np.float32), more


def changes_with(V, floor):
    """How far each value is from its mean over the last second, compared with how
    much it usually moves: [features, moments]."""
    out = np.zeros_like(V)
    here = gate(V)
    for i, f in enumerate(FEATURES):
        if f.own:
            out[i] = V[i]
            continue
        a = V[i] / floor[i]
        # A value changes only while there is something to have it.
        z = maps.follow(a[None], 1.0, 1.0, 1 / FPS)[0]
        out[i] = z * (here[AT[f.of]] > 0.5) if f.kind == "value" else z
    return out


def gate(V):
    """0 to 1 of the shares and amounts (values get their owner's)."""
    ref = np.load(FILE)["levels"]
    out = np.zeros_like(V)
    for i, f in enumerate(FEATURES):
        if f.kind == "share":
            out[i] = np.clip(V[i], 0, 1)
        elif f.kind == "amount":
            out[i] = np.interp(V[i], ref[i], np.linspace(0, 1, ref.shape[1]))
    for i, f in enumerate(FEATURES):
        if f.kind == "value":
            out[i] = out[AT[f.of]]
    return out


def score(V):
    r = np.load(FILE)
    z = changes_with(V, r["floor"])
    q = 1 - np.logspace(0, -3, r["rare"].shape[1])  # the quantiles kept
    change = np.stack([np.interp(np.abs(z[i]), r["rare"][i], -np.log10(1 - q) / 3) * np.sign(z[i]) for i in range(len(z))])
    return gate(V), change


def reference(count=240):
    from dense import excerpts

    s = layers.session()
    rng = np.random.default_rng(8)
    todo = excerpts()
    kinds = np.array([e[1] for e in todo])
    # The same number of each kind of recording, as far as there are enough.
    order = np.concatenate([rng.permutation(np.where(kinds == k)[0])[: max(12, count // len(set(kinds)))] for k in sorted(set(kinds))])
    Vs, group, rec = [], [], []
    for i in order:
        name, kind, _, get = todo[i]
        try:
            x = get()
            if len(x) < 4 * lib.RATE or x.std() < 1e-6:
                continue
            Vs.append(read(s, x)[0])
        except Exception as e:
            print(name, repr(e)[:200], flush=True)
            continue
        group.append(kind), rec.append(name)
        if len(Vs) % 20 == 0:
            print(len(Vs), "of", len(order), flush=True)
    A = np.concatenate(Vs, 1)
    levels = np.quantile(A, np.linspace(0, 1, 101), axis=1).T
    levels += np.arange(101)[None] * 1e-7  # rising, for np.interp
    # The usual size of a change within a second, at least 3% of the feature's range.
    floor = np.array([max(np.median([np.abs(v[i, 25:] - v[i, :-25]).mean() for v in Vs]), 0.05 if f.kind == "share" else 0.03 * (levels[i, 95] - levels[i, 5]), 1e-4) for i, f in enumerate(FEATURES)])
    np.savez(FILE, levels=levels, floor=floor, rare=np.zeros((len(FEATURES), 61)))
    Z = np.concatenate([np.abs(changes_with(v, floor)) for v in Vs], 1)
    q = 1 - np.logspace(0, -3, 61)
    rare = np.stack([np.quantile(z[z > 0] if FEATURES[i].kind == "value" and (z > 0).sum() > 500 else z, q) for i, z in enumerate(Z)])
    rare += np.arange(61)[None] * 1e-6
    # Features that change together: correlation of how rare their changes are.
    np.savez(FILE, levels=levels, floor=floor, rare=rare)
    S = np.concatenate([np.abs(score(v)[1]) for v in Vs], 1)
    w = np.ones(13) / 13  # over half a second, since the models are not equally quick
    S = np.stack([np.convolve(a, w, "same") for a in S])
    together = np.nan_to_num(np.corrcoef(S))
    mean = np.stack([v.mean(1) for v in Vs])
    H = [gate(v) > 0.5 for v in Vs]
    lasts = []
    for i in range(len(FEATURES)):
        runs = []
        for h in H:
            e = np.flatnonzero(np.diff(np.r_[0, h[i].astype(int), 0]))
            runs += list((e[1::2] - e[::2]) / FPS)
        lasts.append(np.median(runs) if runs else np.nan)
    np.savez(FILE, levels=levels, floor=floor, rare=rare, together=together, mean=mean, group=np.array(group), rec=np.array(rec), lasts=np.array(lasts))
    print(len(Vs), "excerpts:", {k: group.count(k) for k in sorted(set(group))})


if __name__ == "__main__":
    warnings.filterwarnings("ignore")
    if sys.argv[1:] == ["reference"]:
        reference()
