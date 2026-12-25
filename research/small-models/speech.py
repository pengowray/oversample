"""What the layers of two speech models hold, on speech whose sounds are known
(make_speech.py): Whisper tiny's encoder and charsiu's small Mandarin aligner.

  speech.py run         readings of every layer, once: made/speech-read.npz
  speech.py probe       what a linear reading of each layer tells, in languages
                        and voices left out
  speech.py real        the first layer on people talking, against the app's formants
  speech.py places      the readings of vowels in Hz, by the app's formants of the same clips
  speech.py draw OUT.png FILE@START@SECONDS ...   real recordings

The plain comparison is the sound itself: Whisper's own input (80 mel bands), 5
frames of it around the moment.
"""

import glob
import os
import subprocess
import sys

import numpy as np

import lib

READ = f"{lib.MADE}/speech-read.npz"
KINDS = ["vowel", "hiss", "stop", "nasal", "glide or l, r", "silence"]
# espeak's names, by their first letters. Affricates start as a stop and end as a
# hiss, so they are left out, as are names that could be two kinds.
STOPS = {"p", "b", "t", "d", "k", "g", "t2", "c", "J"}
HISSES = {"s", "z", "S", "Z", "f", "v", "T", "D", "x", "C", "h", "S;", "z2", "ss", "B", "Z;", "s;"}
NASALS = {"m", "n", "N", "n^", "m-", "n-"}
GLIDES = {"l", "r", "j", "w", "R", "*", "**", "l^", "r-", "R2", "J^"}
SILENCE = {"_:", "_", "_|", "_!"}
VOICED = {"b", "d", "g", "z", "Z", "v", "D", "z2", "B", "J"}
UNVOICED = {"p", "t", "k", "s", "S", "f", "T", "x", "C", "S;", "t2", "ss", "h", "s;"}
# Where a plain vowel is: height (0 close to 2 open) and front to back (0 to 2).
VOWELS = {
    "i": (0, 0), "i:": (0, 0), "I": (0.4, 0.2), "I2": (0.4, 0.2), "e": (0.7, 0), "e:": (0.7, 0), "E": (1.3, 0), "E:": (1.3, 0),
    "a": (2, 0.8), "a#": (1.7, 1), "a:": (2, 0.8), "A:": (2, 2), "V": (1.4, 1.6), "0": (1.9, 2), "O": (1.3, 2), "O:": (1.2, 2),
    "o": (0.7, 2), "o:": (0.7, 2), "u": (0, 2), "u:": (0, 2), "U": (0.4, 1.7), "@": (1, 1), "3:": (1, 1), "y": (0, 0.2), "y:": (0, 0.2),
}


def kind(n):
    for k, s in enumerate((HISSES, STOPS, NASALS, GLIDES, SILENCE)):
        if n in s:
            return [1, 2, 3, 4, 5][k]
    if n in ("tS", "dZ", "ts", "ts2", "ts;", "dz;", ";"):
        return -1
    return 0


def frames(at, name, T, fps, length):
    """The sound at each frame's middle: index into `name`, or -1 near a change."""
    t = (np.arange(T) + 0.5) / fps
    i = np.searchsorted(at, t, "right") - 1
    end = np.append(at[1:], length)
    ok = (i >= 0) & (t - at[np.maximum(i, 0)] > 0.01) & (end[np.maximum(i, 0)] - t > 0.01)
    return np.where(ok, i, -1)


def zh_layers():
    """The aligner's layer norms, in order: two for each layer."""
    import onnx

    m = onnx.load(f"{lib.CACHE}/charsiu-zh-tiny/model_quantized.onnx")
    return [n.output[0] for n in m.graph.node if n.op_type == "LayerNormalization"]


def run():
    out = {"sentence": [], "lang": [], "voice": [], "name": []}
    layers, mel, zh = [], [], []
    norms = zh_layers()
    for k, f in enumerate(sorted(glob.glob(f"{lib.MADE}/speech/*.npz"))):
        d = np.load(f)
        x = d["x"]
        r = lib.speech(x)
        T = r.shape[1]
        i = frames(d["at"], d["name"], T, lib.SP_FPS, len(x) / lib.SP_RATE)
        m = lib.log_mel(x)[:, : 2 * T]
        m = np.pad(m, ((0, 0), (4, 5)), mode="edge")
        ctx = np.stack([m[:, 2 * t : 2 * t + 9 : 2].ravel() for t in range(T)])
        z = lib.speech_zh(x, norms)
        z = [a if a.ndim == 2 else a[0] for a in z]
        # The aligner has a row for each 10 ms: the mean of the two in a frame.
        zz = []
        for a in z:
            if a.shape[0] < T:
                a = np.pad(a, ((0, 1), (0, 0)), mode="edge")
            n = min(len(a) // 2, T)
            b = a[: 2 * n].reshape(n, 2, -1).mean(1)
            zz.append(np.pad(b, ((0, T - n), (0, 0)), mode="edge") if n < T else b)
        ok = i >= 0
        lang, _, voice = os.path.basename(f)[:-4].split("_")
        out["sentence"] += [k] * ok.sum()
        out["lang"] += [lang] * ok.sum()
        out["voice"] += [voice] * ok.sum()
        out["name"] += list(d["name"][i[ok]])
        layers.append(r[:, ok])
        mel.append(ctx[ok])
        zh.append([a[ok] for a in zz])
    wid = [i for i in range(len(zh[0])) if zh[0][i].shape[1] == zh[0][-1].shape[1]]
    np.savez(
        READ, whisper=np.concatenate(layers, 1).astype(np.float32), mel=np.concatenate(mel).astype(np.float32),
        zh=np.stack([np.concatenate([z[i] for z in zh]) for i in wid]).astype(np.float32),
        **{k: np.array(v) for k, v in out.items()},
    )
    d = np.load(READ)
    print({k: d[k].shape for k in d})


def folds(d):
    """Left out: one language at a time, with English's two kinds as one."""
    lang = np.array(["en" if a.startswith("en") else a for a in d["lang"]])
    for l in np.unique(lang):
        yield l, lang != l, lang == l


def spaces(d):
    yield "sound itself", d["mel"]
    for i, a in enumerate(d["whisper"]):
        yield ("Whisper, into layer 1" if i == 0 else f"Whisper, after layer {i}"), a
    for i, a in enumerate(d["zh"]):
        yield f"Aligner, norm {i + 1}", a


def probe():
    from sklearn.linear_model import LogisticRegression, Ridge
    from sklearn.metrics import balanced_accuracy_score, r2_score
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    d = np.load(READ)
    name = d["name"]
    kinds = np.array([kind(n) for n in name])
    voiced = np.array([1 if n in VOICED else 0 if n in UNVOICED else -1 for n in name])
    vow = np.array([VOWELS.get(n, (np.nan, np.nan)) for n in name])
    s_sh = np.array([0 if n in ("s", "z") else 1 if n in ("S", "Z") else 2 if n in ("f", "v", "T", "D") else -1 for n in name])
    voice = np.array([0 if v[0] == "m" else 1 if v[0] == "f" else -1 for v in d["voice"]])
    print("Frames:", len(name), {KINDS[k]: int((kinds == k).sum()) for k in range(6)})
    print("Linear reading, tested in a language left out. Right: mean over the kinds. R2: 1 is perfect.\n")
    print(f"{'':24} {'6 kinds':>8} {'voiced':>8} {'s, sh, f':>8} {'open R2':>8} {'back R2':>8} {'man or woman':>13}")

    def right(X, y):
        a, b = [], []
        for _, tr, te in folds(d):
            tr, te = tr & (y >= 0), te & (y >= 0)
            m = make_pipeline(StandardScaler(), LogisticRegression(C=0.01, max_iter=300, class_weight="balanced")).fit(X[tr], y[tr])
            a.append(m.predict(X[te]))
            b.append(y[te])
        return balanced_accuracy_score(np.concatenate(b), np.concatenate(a))

    def r2(X, y):
        a, b = [], []
        for _, tr, te in folds(d):
            tr, te = tr & np.isfinite(y), te & np.isfinite(y)
            a.append(make_pipeline(StandardScaler(), Ridge(1000)).fit(X[tr], y[tr]).predict(X[te]))
            b.append(y[te])
        return r2_score(np.concatenate(b), np.concatenate(a))

    for n, X in spaces(d):
        print(f"{n:24} {right(X, kinds):8.0%} {right(X, voiced):8.0%} {right(X, s_sh):8.0%} {r2(X, vow[:, 0]):8.2f} {r2(X, vow[:, 1]):8.2f} {right(X, voice):13.0%}", flush=True)


# ---- real recordings, read with the cut-down model of cut.py ---------------

WINDOW = 2  # s; the middle second of each is kept
_cut = None


def reading(x):
    """Whisper's first layer for sound of any length, [T, 384], and the plain
    comparison [T, 400]."""
    global _cut
    if _cut is None:
        import cut

        _cut = lib.ort_session(cut.cut(WINDOW).SerializeToString(), 3)
    T = int(len(x) / 320)
    out, mels = np.zeros((T, 384), np.float32), np.zeros((T, 400), np.float32)
    half = WINDOW * lib.SP_FPS // 4
    for a in range(-half, T, 2 * half):
        w = np.zeros(WINDOW * lib.SP_RATE, np.float32)
        s0, s1 = max(0, a * 320), min(len(x), a * 320 + len(w))
        w[s0 - a * 320 : s1 - a * 320] = x[s0:s1]
        m = lib.log_mel(w, WINDOW * 100)
        r = _cut.run(None, {"input_features": m[None]})[0][0]
        p = np.pad(m, ((0, 0), (4, 5)), mode="edge")
        for t in range(half, 3 * half):
            if 0 <= a + t < T:
                out[a + t], mels[a + t] = r[t], p[:, 2 * t : 2 * t + 9 : 2].ravel()
    return out, mels


def readers():
    """Fitted on all the made speech: kind, open and back, from the first layer
    and from the plain sound."""
    from sklearn.linear_model import LogisticRegression, Ridge
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    X, M, names = [], [], []
    for f in sorted(glob.glob(f"{lib.MADE}/speech/*.npz")):
        d = np.load(f)
        r, m = reading(d["x"])
        i = frames(d["at"], d["name"], len(r), lib.SP_FPS, len(d["x"]) / lib.SP_RATE)
        X.append(r[i >= 0])
        M.append(m[i >= 0])
        names += list(d["name"][i[i >= 0]])
    k = np.array([kind(n) for n in names])
    v = np.array([VOWELS.get(n, (np.nan, np.nan)) for n in names])
    out = []
    for A in (np.concatenate(X), np.concatenate(M)):
        ok, vo = k >= 0, np.isfinite(v[:, 0])
        out.append((
            make_pipeline(StandardScaler(), LogisticRegression(C=0.01, max_iter=300, class_weight="balanced")).fit(A[ok], k[ok]),
            make_pipeline(StandardScaler(), Ridge(1000)).fit(A[vo], v[vo]),
        ))
    return out


def formants(path, start=0.0, dur=60.0):
    """The app's own F1 and F2 (NaN where it gives none) and whether there is a
    pitch, at each 20 ms."""
    import json
    import tempfile

    exe = os.environ.get("VOICE_MEASURE") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/release/examples/voice_measure")
    with tempfile.TemporaryDirectory() as t:
        subprocess.run(["ffmpeg", "-v", "error", "-ss", str(start), "-t", str(dur), "-i", path, "-ac", "1", f"{t}/a.wav"], check=True)
        d = json.loads(subprocess.run([exe, f"{t}/a.wav"], capture_output=True, text=True, check=True).stdout)
        x = lib.read(f"{t}/a.wav", lib.SP_RATE)
    T = int(len(x) / 320)
    f, n, v = np.zeros((T, 2)), np.zeros(T), np.zeros(T)
    for r in d["frames"]:
        t = int(r["t"] * lib.SP_FPS)
        if t < T:
            v[t] += r["f0"] is not None
            if len(r["formants"]) >= 2:
                f[t] += [np.log2(r["formants"][0][0]), np.log2(r["formants"][1][0])]
                n[t] += 1
    with np.errstate(invalid="ignore", divide="ignore"):
        return x, 2 ** np.where(n[:, None] > 0, f / n[:, None], np.nan), v > 1


def talking():
    """Files of clips of people talking."""
    import csv

    have = {os.path.basename(f).rsplit(".", 1)[0]: f for f in glob.glob(f"{lib.EXTRAS}/talking-clips/audio/*")}
    clips = []
    for r in csv.DictReader(open(f"{lib.EXTRAS}/talking-clips/results.csv")):
        f = have.get(r["id"].replace(":", "_").replace("/", "_"))
        if f and r["label"] == "talking" and float(r["silero_frac"] or 0) > 0.6:
            clips.append(f)
    return clips


def places():
    """Where the reading's vowels are in Hz: a line fitted to the app's F1 and F2
    in all clips but one, and its error in that one."""
    (k, v), _ = readers()
    clips = []
    for f in talking():
        x, fo, _ = formants(f)
        r, _ = reading(x)
        n = min(len(r), len(fo))
        ok = (k.predict(r[:n]) == 0) & np.isfinite(fo[:n, 0])
        if ok.sum() > 40:
            clips.append((np.clip(v.predict(r[:n][ok]) / 2, 0, 1), np.log2(fo[:n][ok])))

    def fit(cs):
        # The median of each clip's own line: no clip counts for more.
        A = lambda w, j: np.c_[np.ones(len(w)), w[:, j]]
        return np.array([np.median([np.linalg.lstsq(A(w, j), y[:, j], rcond=None)[0] for w, y in cs], axis=0) for j in (0, 1)])

    def at(c, w):
        return c[:, 0] + c[:, 1] * w

    err = []
    for i, (w, y) in enumerate(clips):
        c = fit(clips[:i] + clips[i + 1 :])
        d = at(c, w) - y
        err.append([*np.median(np.abs(d), 0), *np.median(np.abs(y - np.median(y, 0)), 0)])
    c = fit(clips)
    print(f"{len(clips)} clips, {sum(len(w) for w, _ in clips)} vowel moments")
    for j, (n, a, b) in enumerate((("F1", "closed", "open"), ("F2", "front", "back"))):
        lo, hi = 2 ** at(c, np.array([[0, 0], [1, 1]]))[:, j]
        e = np.median(np.array(err), 0)
        print(f"{n}: {lo:.0f} Hz {a}, {hi:.0f} Hz {b}. Typical distance from the app's {n} in a clip left out: "
              f"{100 * (2 ** e[j] - 1):.0f}% (of the app's {n} from its own middle: {100 * (2 ** e[2 + j] - 1):.0f}%)")


def real():
    """Reading and formants of the same moments, in clips of people talking."""
    from scipy.stats import spearmanr
    from sklearn.metrics import roc_auc_score

    fit = readers()
    clips = talking()
    print(len(clips), "clips of people talking (phone recordings). Rank correlation inside each clip, median (lowest quarter).")
    print("Vowel moments: a vowel to the reading, and the app gives F1 and F2.\n")
    got = []
    for f in clips:
        x, fo, voiced = formants(f)
        r, m = reading(x)
        n = min(len(r), len(fo))
        row = []
        for (k, v), A in zip(fit, (r, m)):
            p = k.predict_proba(A[:n])
            ok = (p.argmax(1) == 0) & np.isfinite(fo[:n, 0])
            w = v.predict(A[:n])
            row.append((
                spearmanr(w[ok, 0], fo[:n][ok, 0])[0] if ok.sum() > 40 else np.nan,
                -spearmanr(w[ok, 1], fo[:n][ok, 1])[0] if ok.sum() > 40 else np.nan,
                roc_auc_score(voiced[:n], p[:, [0, 3, 4]].sum(1)) if 0 < voiced[:n].sum() < n else np.nan,
                ok.sum(),
            ))
        got.append(row)
    g = np.array(got, float)
    for i, n in enumerate(("Whisper, layer 1", "sound itself")):
        a = g[:, i]
        print(f"{n:18} open and F1 {np.nanmedian(a[:, 0]):.2f} ({np.nanquantile(a[:, 0], 0.25):.2f})   back and F2 {np.nanmedian(a[:, 1]):.2f} ({np.nanquantile(a[:, 1], 0.25):.2f})   "
              f"vowel, nasal or glide where the app has a pitch: AUC {np.nanmedian(a[:, 2]):.2f}   {int(np.nansum(a[:, 3]))} moments, {np.isfinite(a[:, 0]).sum()} clips")
    # The same on the made speech, where the sounds are known.
    import tempfile

    import soundfile

    a = []
    for f in sorted(glob.glob(f"{lib.MADE}/speech/*.npz"))[::3]:
        d = np.load(f)
        with tempfile.NamedTemporaryFile(suffix=".wav") as t:
            soundfile.write(t.name, d["x"], lib.SP_RATE)
            x, fo, _ = formants(t.name)
        i = frames(d["at"], d["name"], len(fo), lib.SP_FPS, len(x) / lib.SP_RATE)
        v = np.array([VOWELS.get(d["name"][j], (np.nan, np.nan)) if j >= 0 else (np.nan, np.nan) for j in i])
        ok = np.isfinite(v[:, 0]) & np.isfinite(fo[:, 0])
        if ok.sum() > 40:
            a.append((spearmanr(v[ok, 0], fo[ok, 0])[0], -spearmanr(v[ok, 1], fo[ok, 1])[0]))
    print(f"{'the app, made speech':18} F1 and the true openness {np.median([b[0] for b in a]):.2f}, F2 and the true place {np.median([b[1] for b in a]):.2f} ({len(a)} sentences)")


COLOURS = ["#ffd166", "#ff6b9d", "#ffffff", "#7bdff2", "#9bde7e", "#333333"]


def draw(out, items):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.collections import LineCollection

    (k, v), _ = readers()
    fig, ax = plt.subplots(len(items), 2, figsize=(17, 4.6 * len(items)), squeeze=False, layout="constrained", width_ratios=[3, 1])
    for row, it in zip(ax, items):
        path, *rest = it.split("@")
        s, d = float(rest[0]) if rest else 0.0, float(rest[1]) if len(rest) > 1 else 6.0
        x, fo, _ = formants(path, s, d)
        r, _ = reading(x)
        p, w = k.predict_proba(r), v.predict(r)
        w = np.stack([np.convolve(np.pad(c, 1, mode="edge"), [0.25, 0.5, 0.25], "valid") for c in w.T], 1)
        t = (np.arange(len(r)) + 0.5) / lib.SP_FPS
        a = row[0]
        a.specgram(x, 512, lib.SP_RATE, noverlap=432, cmap="gray", vmin=-120, vmax=-45)
        for j, c in ((0, "white"), (1, "magenta")):
            a.plot(t[: len(fo)], fo[: len(t), j], ".", color=c, ms=3)
        top = p.argmax(1)
        for i in range(len(r)):
            a.fill_between([i / 50, (i + 1) / 50], 7100, 8000, color=COLOURS[top[i]], alpha=float(p[i].max()), lw=0)
        a.set_ylim(0, 8000)
        a.set_xlim(0, len(r) / 50)
        a.set_title("Band at the top: kind of sound (Whisper's 1st layer). Dots: the app's F1 (white) and F2 (magenta)", fontsize=9)
        if row is ax[0]:
            for n, c in zip(KINDS, COLOURS):
                a.plot([], [], "s", color=c, label=n)
            a.legend(loc="center left", fontsize=8, facecolor="#555555", labelcolor="white")
        b = row[1]
        b.set_facecolor("#111111")
        seg, alpha = [], []
        for i in range(1, len(r)):
            q = p[i - 1 : i + 1, 0].min()
            if q > 0.4:
                seg.append([(w[i - 1, 1], w[i - 1, 0]), (w[i, 1], w[i, 0])])
                alpha.append(t[i])
        lc = LineCollection(seg, cmap="plasma", lw=1.6)
        lc.set_array(np.array(alpha))
        b.add_collection(lc)
        for n, (o, bk) in {"ee": (0, 0), "oo": (0, 2), "ah": (2, 0.9), "eh": (1.3, 0), "aw": (1.3, 2)}.items():
            b.text(bk, o, n, color="#aaaaaa", ha="center", va="center", fontsize=11)
        b.set_xlim(-0.4, 2.4)
        b.set_ylim(2.4, -0.4)
        b.set_title("Path through the vowels (dark: earlier)", fontsize=9)
    fig.savefig(out, dpi=75)


if __name__ == "__main__":
    if sys.argv[1] == "draw":
        draw(sys.argv[2], sys.argv[3:])
    else:
        {"run": run, "probe": probe, "real": real, "places": places}[sys.argv[1]]()
