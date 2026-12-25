"""EfficientAT mn04 on instruments and on animals, next to BirdNET+ V3.0.

  instruments.py run       readings of 3 s windows, once: made/tags-read.npz
  instruments.py score     which family an instrument belongs to, which group an
                           animal belongs to, and which instrument an animal
                           sounds like
"""

import csv
import glob
import json
import os
import re
import sys

import numpy as np

import lib

READ = f"{lib.MADE}/tags-read.npz"
SEC = 3
# My instrument families -> the model's own class names.
OWN = {
    "piano": ["Piano"], "electric piano": ["Electric piano"], "mallets": ["Mallet percussion", "Marimba, xylophone", "Glockenspiel", "Vibraphone"],
    "organ": ["Organ", "Electronic organ", "Hammond organ"], "acoustic guitar": ["Acoustic guitar"], "electric guitar": ["Electric guitar"],
    "bass": ["Bass guitar", "Double bass"], "bowed strings": ["Bowed string instrument", "String section", "Violin, fiddle", "Cello"],
    "harp": ["Harp"], "choir": ["Choir", "Singing", "Vocal music", "A capella"], "brass": ["Brass instrument", "French horn", "Trumpet", "Trombone"],
    "saxophone": ["Saxophone"], "reed": ["Clarinet"], "flute": ["Flute"], "synth": ["Synthesizer"],
}
# Classes an animal can be compared with, one instrument each.
LIKE = [
    "Flute", "Clarinet", "Saxophone", "Trumpet", "French horn", "Trombone", "Violin, fiddle", "Cello", "Double bass", "Harp", "Acoustic guitar", "Banjo", "Sitar",
    "Piano", "Electric piano", "Organ", "Synthesizer", "Harpsichord", "Snare drum", "Bass drum", "Tabla", "Cymbal", "Hi-hat", "Wood block", "Tambourine",
    "Maraca", "Gong", "Tubular bells", "Marimba, xylophone", "Glockenspiel", "Vibraphone", "Steelpan", "Church bell", "Jingle bell", "Tuning fork", "Wind chime",
    "Harmonica", "Accordion", "Bagpipes", "Didgeridoo", "Theremin", "Singing bowl", "Shofar", "Rattle (instrument)",
]


def taxa():
    """Genus -> group, from the metadata files beside the recordings."""
    out = {}
    for d in ("no-bat-sounds", "bat-demo-sounds"):
        for f in glob.glob(f"{lib.EXTRAS}/{d}/sounds/*.xc.json"):
            m = json.load(open(f))
            g, grp = (m.get("gen") or "").strip(), str(m.get("grp") or "").lower()
            if g:
                out[g] = {"birds": "bird", "grasshoppers": "insect", "frogs": "frog", "bats": "bat", "land mammals": "mammal"}.get(grp, grp or None)
    return out


def windows(path, most):
    x = lib.read(path, lib.TAG_RATE, 0, 60)
    n = SEC * lib.TAG_RATE
    if len(x) < n:
        x = np.pad(x, (0, n - len(x)))
    w = np.stack([x[a : a + n] for a in range(0, len(x) - n + 1, n)])
    loud = np.sqrt((w**2).mean(1))
    return w[np.sort(np.argsort(-loud)[:most])]


def run():
    sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../latent-decode"))
    import importlib.util

    spec = importlib.util.spec_from_file_location("v3", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../latent-decode/lib.py"))
    v3 = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(v3)
    s = v3.session(gpu=False, threads=4)
    names = taxa()
    items = [("instrument", re.sub(r"_\d+_\d+\.wav$", "", os.path.basename(f)).replace("-", " "), f) for f in sorted(glob.glob(f"{lib.MADE}/instruments/*.wav"))]
    for d in ("no-bat-sounds", "bat-demo-sounds"):
        for it in json.load(open(f"{lib.EXTRAS}/{d}/index.json"))["sounds"]:
            f = f"{lib.EXTRAS}/{d}/sounds/{it['filename']}"
            g = names.get((it.get("species") or "").split(" ")[0])
            if g and g != "bat" and os.path.exists(f):
                items.append(("animal", g, f))
    P, E, B, what, label, file = [], [], [], [], [], []
    for k, (w, g, f) in enumerate(items):
        x = windows(f, 4)
        p, e = lib.tags(x)
        P.append(p)
        E.append(e)
        B.append(np.concatenate([v3.run(s, a[None])[0] for a in x]))
        what += [w] * len(x)
        label += [g] * len(x)
        file += [os.path.basename(f)] * len(x)
    np.savez(READ, tags=np.concatenate(P), emb=np.concatenate(E), v3=np.concatenate(B), what=np.array(what), label=np.array(label), source=np.array(file))
    from collections import Counter

    print(len(items), "recordings;", Counter(g for w, g, _ in items if w == "animal"))


def cv(X, y, who):
    """Balanced share right of a linear reading, `who` left out together."""
    from sklearn.linear_model import LogisticRegression
    from sklearn.metrics import balanced_accuracy_score
    from sklearn.model_selection import GroupKFold, cross_val_predict
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    m = make_pipeline(StandardScaler(), LogisticRegression(C=0.01, max_iter=500, class_weight="balanced"))
    p = cross_val_predict(m, X, y, groups=who, cv=GroupKFold(5))
    return balanced_accuracy_score(y, p)


def score():
    d = np.load(READ)
    labels = [r["display_name"] for r in csv.DictReader(open(f"{lib.CACHE}/code/efficientat/metadata/class_labels_indices.csv"))]
    at = {n: i for i, n in enumerate(labels)}
    ins, ani = d["what"] == "instrument", d["what"] == "animal"
    fam = d["label"]

    fams = sorted(set(fam[ins]))
    own = np.stack([d["tags"][ins][:, [at[n] for n in OWN[f] if n in at]].max(1) for f in fams], 1)
    y = np.array([fams.index(f) for f in fam[ins]])
    guess = own.argmax(1)
    print("INSTRUMENTS, 3 s windows. The model's own best class of the 15 families:")
    for i, f in enumerate(fams):
        g = guess[y == i]
        other = [fams[k] for k in np.argsort(-np.bincount(g, minlength=len(fams))) if k != i and (g == k).any()][:2]
        print(f"  {f:16} {np.mean(g == i):5.0%}   else: {', '.join(other)}")
    print(f"  mean {np.mean([np.mean(guess[y == i] == i) for i in range(len(fams))]):.0%} (chance 7%)")
    who = np.array([re.sub(r"_\d+\.wav$", "", f) for f in d["source"][ins]])
    keep = np.isin(fam[ins], [f for f in fams if len(set(who[fam[ins] == f])) >= 2])
    print(f"  Linear reading, instruments left out (families with 2 or more): mn04 {cv(d['emb'][ins][keep], y[keep], who[keep]):.0%}, BirdNET {cv(d['v3'][ins][keep], y[keep], who[keep]):.0%}")

    g = fam[ani]
    use = np.isin(g, [k for k in set(g) if len(set(d["source"][ani][g == k])) >= 6])
    print("\nANIMALS, 3 s windows, recordings left out:", {str(k): len(set(d["source"][ani][g == k])) for k in sorted(set(g[use]))})
    print(f"  group: mn04 {cv(d['emb'][ani][use], g[use], d['source'][ani][use]):.0%}, BirdNET {cv(d['v3'][ani][use], g[use], d['source'][ani][use]):.0%} (chance {1 / len(set(g[use])):.0%})")

    print("\nMost common top class of mn04 for each group (all 527 classes):")
    skip = {"Animal", "Wild animals", "Speech", "Music", "Inside, small room", "Outside, rural or natural", "Outside, urban or manmade"}
    ok = np.array([n not in skip for n in labels])
    for k in sorted(set(g[use])):
        t = np.where(ok, d["tags"][ani][g == k], 0).argmax(1)
        c = np.bincount(t, minlength=527)
        print(f"  {k:8}", ", ".join(f"{labels[i]} {c[i] / len(t):.0%}" for i in np.argsort(-c)[:5]))

    print("\nWHICH INSTRUMENT AN ANIMAL SOUNDS LIKE (of", len(LIKE), "instruments)")
    li = [at[n] for n in LIKE if n in at]
    nm = [n for n in LIKE if n in at]
    p = d["tags"][ani][:, li]
    base = np.log(p + 1e-6).mean(0)  # against what every animal gets
    like = np.log(p + 1e-6) - base
    files = d["source"][ani]
    same, chance, strong = [], [], []
    r = np.random.default_rng(0)
    top = like.argmax(1)
    for f in sorted(set(files)):
        i = np.nonzero(files == f)[0]
        strong.append(p[i].max())
        for a in range(len(i)):
            for b in range(a):
                same.append(top[i[a]] == top[i[b]])
                chance.append(top[i[a]] == top[r.integers(len(top))])
    print(f"  two windows of a recording have the same instrument: {np.mean(same):.0%}; of two recordings: {np.mean(chance):.0%}")
    print(f"  the best instrument's confidence: median {np.median(strong):.3f}, highest tenth {np.quantile(strong, 0.9):.3f}")
    for k in sorted(set(g[use])):
        c = np.bincount(top[g == k], minlength=len(nm))
        print(f"  {k:8}", ", ".join(f"{nm[i]} {c[i] / c.sum():.0%}" for i in np.argsort(-c)[:5]))
    print("\n  Recordings with the clearest answer:")
    order = sorted(set(files), key=lambda f: -np.sort(like[files == f].mean(0))[-1])
    for f in order[:22]:
        m = like[files == f].mean(0)
        q = p[files == f].mean(0)
        print(f"    {f[:66]:66} {nm[m.argmax()]:20} {q[m.argmax()]:.3f}")


if __name__ == "__main__":
    {"run": run, "score": score}[sys.argv[1]]()
