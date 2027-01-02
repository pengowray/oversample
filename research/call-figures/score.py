#!/usr/bin/env python3
"""Compares the figures the app measures with those of the bat book.

    cargo build --release -p oversample-core --example call_figures
    nice -n 19 python3 research/call-figures/score.py [--redo]

For each recording of bat-demo-sounds at 190 kHz or more, the medians of its
loudest third of calls (5 to 30) are compared with the species' search call in
src/data/call_sketches.json. A recording can have another bat's calls in it, or
calls of another kind than the book's, so the differences are never all the
measurement's.
"""
import collections, concurrent.futures as cf, json, os, pathlib, statistics as st, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
MAIN = pathlib.Path(subprocess.run(["git", "worktree", "list", "--porcelain"], cwd=ROOT, capture_output=True, text=True).stdout.split("\n")[0].split(" ", 1)[1])
SOUNDS = pathlib.Path(os.environ.get("BAT_DEMO_SOUNDS_DIR", MAIN.parent / "batchi-extras/bat-demo-sounds")) / "sounds"
TOOL = ROOT / "target/release/examples/call_figures"
SKETCHES = json.load(open(ROOT / "src/data/call_sketches.json"))
# Two species have a second entry for one region ("eptesicus_nilssonii_jp"): the first is used.
BOOK = {s["scientific_name"]: s for s in reversed(SKETCHES)}
CACHE = pathlib.Path(tempfile.gettempdir()) / "call-figures.json"
FIGURES = [("length", "duration_ms"), ("peak", "peak_khz"), ("start", "start_khz"), ("end", "end_khz"), ("flattest", "characteristic_khz")]


def species(path):
    return path.stem.rsplit(" - ", 1)[-1]


def measure(path):
    out = subprocess.run([TOOL, "--secs", "20", path], capture_output=True, text=True).stdout
    return str(path), [json.loads(l) for l in out.splitlines()]


def is_bat_call(c):
    return c["kind"] in ("Bat", "Single")


def figures(c):
    s = c["sweep"]
    f = {"length": (c["end_s"] - c["start_s"]) * 1e3, "peak": c["peak_hz"] / 1e3}
    if s:
        f |= {"start": s["start_hz"] / 1e3, "end": s["end_hz"] / 1e3, "flattest": s["flattest"]["hz"] / 1e3}
    return f


def middle(r):
    if not r:
        return None
    return r.get("typical") or ((r["min"] + r["max"]) / 2 if r.get("min") and r.get("max") else None)


def main():
    if "--redo" in sys.argv or not CACHE.exists():
        files = sorted(p for p in SOUNDS.iterdir() if p.suffix.lower() in (".wav", ".flac") and species(p) in BOOK)
        with cf.ThreadPoolExecutor(4) as pool:
            json.dump(dict(pool.map(measure, files)), open(CACHE, "w"))
    rows = []
    for path, calls in json.load(open(CACHE)).items():
        if not calls or calls[0]["rate"] < 190_000:
            continue
        calls = sorted((c["call"] for c in calls if is_bat_call(c["call"])), key=lambda c: -c["over_noise_db"])
        calls = calls[: max(5, min(30, len(calls) // 3))]
        if len(calls) < 3:
            continue
        each = [figures(c) for c in calls]
        row = {k: st.median(v) for k, _ in FIGURES if (v := [e[k] for e in each if k in e])}
        shapes = collections.Counter(c["shape"] for c in calls)
        rows.append((pathlib.Path(path), row, shapes, len(calls)))
    print(len(rows), "recordings,", len({species(r[0]) for r in rows}), "species\n")
    print(f"{'':20}{'files':>6}{'bias':>7}{'median diff':>13}{'in the range':>14}")
    for k, name in FIGURES:
        diff, inside = [], []
        for path, row, _, _ in rows:
            ref = BOOK[species(path)]["calls"][0].get(name)
            if (m := middle(ref)) and k in row:
                diff.append(row[k] / m - 1)
                if ref.get("min") and ref.get("max"):
                    inside.append(ref["min"] <= row[k] <= ref["max"])
        print(f"{k:20}{len(diff):6}{st.median(diff):+7.0%}{st.median(map(abs, diff)):13.0%}{st.mean(inside):14.0%}")
    table = collections.defaultdict(collections.Counter)
    for path, _, shapes, _ in rows:
        table[BOOK[species(path)]["call_type"]][shapes.most_common(1)[0][0]] += 1
    print("\nThe book's type, and the commonest name of each recording:")
    for kind, names in table.items():
        print(f"  {kind:8}", dict(names.most_common()))
    if "--list" in sys.argv:
        for path, row, shapes, n in sorted(rows, key=lambda r: species(r[0])):
            ref = BOOK[species(path)]
            c = ref["calls"][0]
            print(f"{path.stem[:58]:58} {ref['call_type']:7} {dict(shapes.most_common(3))} n={n} " + " ".join(f"{k}={row[k]:.1f}/{middle(c.get(b)) or 0:.1f}" for k, b in FIGURES if k in row))


if __name__ == "__main__":
    main()
