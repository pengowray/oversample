"""Which axes move when a real clip is altered in one way.

  python alter.py > alter.txt

Takes 5 s clips from the mixed recordings and BirdSet's confident windows,
changes one thing about each (loudness, pitch, speed, added noise, filters,
echo, direction) and prints the median move on each axis, in standard
deviations of that axis over the reference set, with the share of clips that
moved the same way. Then the same for the best score of each group of classes
(score before the sigmoid, no units). A move is worth reading when it is 0.3
or more and most clips agree.
"""

import glob
import os
import subprocess

import numpy as np
import soundfile as sf
from scipy.signal import butter, fftconvolve, sosfiltfilt

import lib
from decode import N, group_scores
from dense import HOP, moments

RNG = np.random.default_rng(2)
R = lib.RATE


def tempo(x, speed, pitch):
    """Change speed and pitch separately (ffmpeg: resample, then stretch)."""
    f = [f"asetrate={int(R * pitch)}", f"aresample={R}"]
    k = speed / pitch
    while k > 2:
        f.append("atempo=2"), (k := k / 2)
    while k < 0.5:
        f.append("atempo=0.5"), (k := k * 2)
    f.append(f"atempo={k}")
    cmd = ["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(R), "-ac", "1", "-i", "-", "-af", ",".join(f), "-ar", str(R), "-f", "f32le", "-"]
    y = np.frombuffer(subprocess.run(cmd, input=x.astype(np.float32).tobytes(), capture_output=True, check=True).stdout, np.float32)
    return y


LEN = 5 * R
W = 7


def fit(y):
    a = max(0, (len(y) - LEN) // 2)
    y = y[a : a + LEN]
    return np.pad(y, (0, LEN - len(y)))


def mid(x):
    return fit(x)


def noise(x, snr):
    n = RNG.normal(size=len(x))
    n = np.fft.irfft(np.fft.rfft(n) / np.maximum(np.fft.rfftfreq(len(x), 1 / R), 50) ** 0.5, len(x))
    return x + n / n.std() * x.std() * 10 ** (-snr / 20)


def filt(x, kind, f):
    return sosfiltfilt(butter(6, f, kind, fs=R, output="sos"), x)


def echo(x, t60=1.2):
    t = np.arange(int(t60 * R)) / R
    h = RNG.normal(size=len(t)) * 10 ** (-3 * t / t60)
    h[0] = np.sqrt((h**2).sum())
    y = fftconvolve(x, h)[: len(x)]
    return y / y.std() * x.std()


# Each takes 8 s of sound; the middle 5 s are used.
CHANGES = {
    "louder 12 dB": lambda x: mid(x) * 4,
    "quieter 12 dB": lambda x: mid(x) / 4,
    "pitch up 1/2 oct": lambda x: fit(tempo(x, 1, 2**0.5)),
    "pitch down 1/2 oct": lambda x: fit(tempo(x, 1, 2**-0.5)),
    "speed x1.5": lambda x: fit(tempo(x, 1.5, 1)),
    "speed x0.67": lambda x: fit(tempo(x, 0.67, 1)),
    "noise, 10 dB below": lambda x: mid(noise(x, 10)),
    "noise, same level": lambda x: mid(noise(x, 0)),
    "low-pass 4 kHz": lambda x: mid(filt(x, "low", 4000)),
    "high-pass 2 kHz": lambda x: mid(filt(x, "high", 2000)),
    "echo 1.2 s": lambda x: mid(echo(x)),
    "backwards": lambda x: mid(x[::-1].copy()),
}


def clips(n=90):
    from extract import X, kind

    out, names = [], []
    paths = [p for d in ("no-bat-sounds/sounds", "sound-event-sounds/sounds", "talking-clips/audio") for p in sorted(glob.glob(f"{X}/{d}/*")) if p.rsplit(".", 1)[-1].lower() in ("wav", "mp3", "ogg", "oga")]
    b = np.load(f"{lib.CACHE}/birdset.npz")
    ok = np.where((b["conf"][:, 0] > 0.6) & (b["start"] > 3))[0]
    B = os.path.expanduser("~/datasets/birdset")
    for i in RNG.choice(ok, n // 3, replace=False):
        s, r = str(b["rec"][i]).split("/")
        p = glob.glob(f"{B}/{s}/data/**/{r}.ogg", recursive=True)[0]
        out.append(sf.read(p, start=int((b["start"][i] - 2.5) * R), frames=8 * R, dtype="float32", always_2d=True)[0].mean(1))
        names.append(r)
    for p in RNG.permutation(paths):
        if len(out) >= n:
            break
        x = lib.read(str(p), 0, 8)
        if len(x) < 7.9 * R or x.std() < 1e-4:
            continue
        out.append(x)
        names.append(os.path.basename(str(p)))
    return out, names


def main():
    ax = np.load(f"{lib.CACHE}/axes.npz")
    sd = (ax["q"][:, 17] - ax["q"][:, 3]) / 2.07  # from the 15% and 85% points
    s = lib.session()
    xs, _ = clips()

    def proj(ys):
        w = np.stack([y[int(i * HOP) : int(i * HOP) + lib.WIN] for y in ys for i in range(W)])
        st = np.concatenate([lib.run(s, w[i : i + 48])[1] for i in range(0, len(w), 48)])
        vr = [moments(st[i : i + W], ax["place"]) for i in range(0, len(st), W)]
        p = np.stack([((v - ax["mean"]) @ ax["axes"].T).mean(0) / sd for v, _ in vr])
        g = group_scores(np.concatenate([r for _, r in vr]))[1].reshape(len(ys), -1, len(ax["groups"])).mean(1)
        return np.c_[p, g]

    base = proj([mid(x) for x in xs])
    res = {name: proj([f(x) for x in xs]) - base for name, f in CHANGES.items()}
    print(f"{len(xs)} clips; median move (share of clips moving that way)")
    for title, cols, first in (("axes, in SD", [f"PC{k + 1}" for k in range(N)], 0), ("groups, score before the sigmoid", list(ax["groups"]), N)):
        print(f"\n{title}\n" + " " * 20 + "".join(c.ljust(13) for c in cols))
        for name, d in res.items():
            d = d[:, first : first + len(cols)]
            m = np.median(d, 0)
            agree = (np.sign(d) == np.sign(m)).mean(0)
            print(f"{name:20s}" + "".join((f"{a:+.2f} ({b:.2f})" if abs(a) >= 0.3 else f"{a:+.2f}").ljust(13) for a, b in zip(m, agree)))

    # The signed median hides moves that differ in direction from clip to clip.
    print(f"\nsize of the move in either direction on PC1 to PC6, in SD (median clip)\n" + " " * 20 + "".join(f"PC{k + 1}".ljust(8) for k in range(6)) + "largest of the six")
    for name, d in res.items():
        a = np.abs(d[:, :6])
        print(f"{name:20s}" + "".join(f"{v:.2f}".ljust(8) for v in np.median(a, 0)) + f"{np.median(a.max(1)):.2f}")
    c = base[:, :6]
    print(f"{'another clip':20s}" + "".join(f"{v:.2f}".ljust(8) for v in np.median(np.abs(c[:, None] - c)[np.triu_indices(len(c), 1)], 0)) + f"{np.median(np.abs(c[:, None] - c).max(2)[np.triu_indices(len(c), 1)]):.2f}")
    r = np.load(f"{lib.CACHE}/regions.npz")["centers"][:, :6] / sd[:6]
    i = np.triu_indices(len(r), 1)
    print(f"{'another region':20s}" + "".join(f"{v:.2f}".ljust(8) for v in np.median(np.abs(r[:, None] - r)[i], 0)) + f"{np.median(np.abs(r[:, None] - r).max(2)[i]):.2f}")


if __name__ == "__main__":
    main()
