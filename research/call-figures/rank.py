#!/usr/bin/env python3
"""Where the right species comes when the species of the bat book are sorted by how
near their typical call is to the loudest call of a recording.

    nice -n 19 python3 research/call-figures/score.py --redo
    python3 research/call-figures/rank.py

The comparison is that of src/call_figures/book.rs (`Figure::compare`, `ranked`).
"other orders" sort by how many figures are outside the species' ranges first.
"""
import collections, json, math, pathlib, statistics as st

import score

# Name, key in the book, how far outside a range still fits, range around one value.
FIGURES = [
    ("length", "duration_ms", 0.15, 0.4),
    ("peak", "peak_khz", 0.03, 0.1),
    ("start", "start_khz", 0.03, 0.1),
    ("flattest", "characteristic_khz", 0.03, 0.1),
    ("end", "end_khz", 0.03, 0.1),
]
FAINT_DB = 15


def compare(figures, species):
    """(figures inside, figures known, distance) of the most similar call."""
    best = None
    for call in species["calls"]:
        inside = known = distance = 0
        for name, key, slack, around in FIGURES:
            book, value = call.get(key), figures.get(name)
            typical = score.middle(book)
            if not typical or not value:
                continue
            has_range = book.get("min") and book.get("max")
            lo, hi = (book["min"], book["max"]) if has_range else (typical * (1 - around), typical * (1 + around))
            outside = max(math.log(lo / value), math.log(value / hi), 0)
            known += 1
            inside += outside <= slack
            distance += (outside + abs(math.log(value / typical)) * 0.2) / around
        if known and (best is None or distance / known < best[2]):
            best = (inside, known, distance / known)
    return best


ORDERS = {
    "distance (used)": lambda f: (f[1] < 3, f[2]),
    "outside, known": lambda f: (f[1] < 3, f[1] - f[0], -f[1], f[2]),
    "outside": lambda f: (f[1] < 3, f[1] - f[0], f[2]),
}

places = collections.defaultdict(list)
for path, rows in json.load(open(score.CACHE)).items():
    own = score.species(pathlib.Path(path))
    calls = [r["call"] for r in rows if r["call"]["sweep"] and r["call"]["over_noise_db"] >= FAINT_DB]
    if own not in score.BOOK or not calls:
        continue
    figures = score.figures(max(calls, key=lambda c: c["level_db"]))
    fits = {n: f for n, s in score.BOOK.items() if (f := compare(figures, s))}
    if own in fits:
        for name, order in ORDERS.items():
            places[name].append(sorted(fits, key=lambda n: order(fits[n])).index(own))
for name, at in places.items():
    share = lambda n: sum(p < n for p in at) / len(at)
    print(f"{name:18} {len(at)} recordings: first 5 {share(5):.0%}, first 20 {share(20):.0%}, median place {st.median(at) + 1:.0f}")
