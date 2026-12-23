"""What three models say about the dreams: V3.0 (the smaller file the app
downloads, in onnxruntime), BirdNET V2.4 and Perch 2.0. The searches of `plain`,
`simple` and `synth` used V3.0 only. None used Perch. Noise 20 dB below a dream
is added first, because BirdNET often refuses a sound out of complete silence.

  python compare.py > compare.txt
"""

import glob
import json

import numpy as np
import torch
from dream import LOOP, OUT, RESEARCH, V2, WIN, Ears, labels, once, v2_labels
from judge import Perch, ort
from species import SPECIES

APP = f"{RESEARCH}/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_FP16_pruned.onnx"


def windows(x, loop=True):
    """Four 3 s windows of a sound that repeats, or a real clip as it is."""
    return np.stack([np.resize(np.roll(x, -k), WIN) for k in (range(0, len(x), len(x) // 4) if loop else (0,))])


def level(x):
    return (x / np.sqrt((x**2).mean(-1, keepdims=True)) * 0.05).astype(np.float32)


def faint_noise(x, snr=20.0):
    """Adds noise that falls 3 dB per octave, `snr` dB below the sound."""
    X = np.fft.rfft(np.random.default_rng(0).normal(size=x.shape))
    X /= np.sqrt(np.maximum(np.arange(X.shape[-1]), 150))
    return level(level(x) + level(np.fft.irfft(X, n=x.shape[-1])) * 10 ** (-snr / 20))


def to48(x):
    X = np.fft.rfft(x)
    return (np.fft.irfft(np.pad(X, ((0, 0), (0, WIN // 4))), n=WIN * 3 // 2) * 1.5).astype(np.float32)


def main():
    o = ort.SessionOptions()
    o.intra_op_num_threads, o.log_severity_level = 2, 3
    v3 = ort.InferenceSession(APP, o, providers=["CPUExecutionProvider"])
    v2 = ort.InferenceSession(V2, o, providers=["CPUExecutionProvider"])
    perch = Perch()
    L, L2 = labels(), v2_labels()
    n3 = [r["scientific_name"] for r in L]
    common = {r["scientific_name"]: r["common_name"] for r in L}
    # The torch copy of V2.4 against onnxruntime.
    z = np.load(f"{OUT}/species_real_0.npz")["x"][:4]
    with torch.no_grad():
        a = Ears(both=True)(torch.tensor(level(z), device="cuda"))[2].cpu().numpy()
    b = v2.run(["output"], {"input": to48(level(z))})[0]
    print(f"V2.4 in torch: largest difference in a score {np.abs(a - b).max():.4f}, scores up to {b.max():.1f}\n")
    res = {}
    for method in ("real", "plain", "simple", "both", "clean", "clean-seed1", "clean-seed2", "keep3", "keep1", "synth", "song", "song-seed1", "noise"):
        rows = []
        # What the three say about noise of the kind a dream starts from.
        if method == "noise":
            rng = np.random.default_rng(0)
            x = rng.normal(size=(len(res["plain"]), LOOP))
            np.savez(f"{OUT}/species_noise_0.npz", x=x.astype(np.float32), names=[r["name"] for r in res["plain"]])
        for p in sorted(glob.glob(f"{OUT}/species_{method}_[0-9]*.npz")):
            d = np.load(p)
            once([r["name"] for r in rows] + list(d["names"]), p)
            for x, n in zip(d["x"], d["names"]):
                n = str(n)
                if method not in ("real", "noise"):
                    x = faint_noise(x)
                w = level(windows(x, method != "real"))
                s3 = v3.run(["predictions"], {"input": w})[0]
                s2 = 1 / (1 + np.exp(-v2.run(["output"], {"input": to48(w)})[0]))
                j = perch.says([x], [n])[0]
                rows.append(dict(name=n, common=common[n], v3=float(s3[:, n3.index(n)].mean()), v3_low=float(s3[:, n3.index(n)].min()), v2=float(s2[:, L2.index(n)].mean()), v2_top=L2[s2.mean(0).argmax()], perch_rank=j["rank"], perch=j["share"], perch_top=[[common.get(a, a), c] for a, c in j["top"]]))
        res[method] = rows
        print(f"{method:11}{'V3.0':>25}{'V2.4':>7}{'Perch place':>13}  Perch's first choice")
        for r in rows:
            print(f"  {r['common']:26}{r['v3']:8.3f}{r['v2']:7.3f}{r['perch_rank'] or 0:13}  {r['perch_top'][0][0]} {r['perch_top'][0][1]:.2f}")
        print()
    # The rule fixed before the 20 species of round 3 were tried: if V2.4 gives a
    # song more than 0.5, Perch puts the right species 1st.
    new = {s[0] for s in SPECIES[8:]}
    songs = [r for m in res if m.startswith("song") for r in res[m]]
    for what, rs in (("the first 8 species", [r for r in songs if r["name"] not in new]), ("the 20 new species", [r for r in songs if r["name"] in new])):
        for t, some in (("above 0.5", [r for r in rs if r["v2"] > 0.5]), ("0.5 or less", [r for r in rs if r["v2"] <= 0.5])):
            print(f"{what}, V2.4 {t}: Perch has the right species 1st for {sum(r['perch_rank'] == 1 for r in some)} of {len(some)} songs")
    json.dump(res, open(f"{OUT}/compare.json", "w"), indent=1)


if __name__ == "__main__":
    main()
