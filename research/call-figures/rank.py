#!/usr/bin/env python3
"""Where the right species comes when the species of the bat book are sorted by how
near their typical call is to one call of a recording: the loudest of the main kind
(`clearest` in src/call_figures/compared.rs).

    nice -n 19 python3 research/call-figures/score.py --redo
    python3 research/call-figures/rank.py

The comparison is that of src/call_figures/book.rs (`fit`, `ranked`).
The first lines are of all species, without a region. "loudest call": with the
loudest of all calls instead, as until 2027-01-02. "3 figures in the book" is the
order until 2027-01-01: species with fewer were after all others, so a species with
only a length and a characteristic frequency, as many Australian ones have, was never
found. "outside first" sorts by how many figures are outside the species' ranges.
The next lines are for the recordings with a country in their .xc.json file, with only
the species of the bat book's region for that country (src/bat_book/country_map.rs),
as in the app. The recordings have about as many of rare species as of common ones, so
they can't show what it is worth that common species come first, only that it does not
find fewer. The last line is a quiet call of Gould's wattled bat from Melbourne.
"""
import collections, json, math, pathlib, re, statistics as st

import score

# Name, key in the book, how far outside a range still fits, range around one value.
FIGURES = [
    ("length", "duration_ms", 0.15, 0.4),
    ("peak", "peak_khz", 0.03, 0.1),
    ("start", "start_khz", 0.03, 0.1),
    ("flattest", "characteristic_khz", 0.03, 0.1),
    ("end", "end_khz", 0.03, 0.1),
]


def level(c):
    """A quiet call, found only by averaging, has no level."""
    return -999 if c["level_db"] is None else c["level_db"]


def compare(figures, species, in_noise=False, drawn=True):
    """(figures inside, figures compared, distance) of the most similar call."""
    best = None
    for call in species["calls"]:
        inside = known = distance = 0
        line = call.get("shape") or [] if drawn else []
        ends = {"start_khz": line[0][1], "end_khz": line[-1][1]} if line else {}
        for name, key, slack, around in FIGURES:
            book, value = call.get(key), figures.get(name)
            if not score.middle(book):
                book = {"typical": ends.get(key)}
            typical = score.middle(book)
            if not typical or not value:
                continue
            known += 1
            # Noise hides the ends: the call is longer and starts higher.
            hidden = name == "length" or name == "start" and figures["start"] > figures["end"]
            if in_noise and hidden and value < typical:
                inside += 1
                continue
            has_range = book.get("min") and book.get("max")
            lo, hi = (book["min"], book["max"]) if has_range else (typical * (1 - around), typical * (1 + around))
            outside = max(math.log(lo / value), math.log(value / hi), 0)
            inside += outside <= slack
            distance += (outside + abs(math.log(value / typical)) * 0.2) / around
        if known and (best is None or distance / known < best[2]):
            best = (inside, known, distance / known)
    return best


SPECIES = {s["id"]: s for s in score.BOOK.values()}
REGIONS = json.load(open(score.ROOT / "src/data/bat_book.json"))["regions"]


def region_of_countries():
    """Country, lower case: the region's key."""
    rust = (score.ROOT / "src/bat_book/country_map.rs").read_text().split("#[cfg(test)]")[0]
    arms = re.findall(r'((?:"[^"]+"\s*\|?\s*)+)=>\s*(?:\{\s*)?(?:Some\()?BatBookRegion::(\w+)', rust)
    key = lambda name: re.sub(r"(?<=[a-z])(?=[A-Z])", "_", name).lower()
    return {c: key(region) for names, region in arms for c in re.findall(r'"([^"]+)"', names)}


COUNTRIES = region_of_countries()


RARER = 0.2
STEPS = {"very_common": 0, "common": 1, None: 1.5, "uncommon": 2, "rare": 3, "endangered": 3, "vagrant": 4}


def species_in(region):
    """The species of a region, and what is added to the distance of each."""
    listed = [e for e in REGIONS.get(region, []) if e["id"] in SPECIES]
    return {SPECIES[e["id"]]["scientific_name"]: RARER * STEPS[e.get("commonness")] for e in listed}


def species_near(path):
    """[`species_in`] the region that the recording was made in."""
    about = pathlib.Path(path).with_suffix(".xc.json")
    country = json.load(open(about)).get("cnt", "").lower() if about.exists() else ""
    return species_in(COUNTRIES.get(country))


def order(fits, added=None):
    """The names in `fits`, as the app sorts them. `added`: to the distance of each."""
    return sorted(fits, key=lambda n: (fits[n][1] < 3, fits[n][2] + (added or {}).get(n, 0)))


def outside_first(fits):
    return sorted(fits, key=lambda n: (fits[n][1] < 3, fits[n][1] - fits[n][0], fits[n][2]))




def clearest(calls):
    """The call to compare, as in src/call_figures/compared.rs."""
    kept = [c for c in calls if not c["ends_in_noise"]] or calls
    loudest = lambda some: max(some, key=lambda c: level(c))
    if len(kept) < 3:
        return loudest(kept)
    near = lambda c: [d for d in kept if max(c["peak_hz"], d["peak_hz"]) <= 1.08 * min(c["peak_hz"], d["peak_hz"])]
    ms = lambda c: sum(d["end_s"] - d["start_s"] for d in near(c))
    return loudest(near(max(sorted(kept, key=lambda c: c["peak_hz"]), key=ms)))


places = collections.defaultdict(list)
sizes = []
for path, rows in json.load(open(score.CACHE)).items():
    own = score.species(pathlib.Path(path))
    calls = [r["call"] for r in rows if r["call"]["sweep"] and score.is_bat_call(r["call"])]
    if own not in score.BOOK or not calls:
        continue
    call = clearest(calls)
    loudest = max(calls, key=lambda c: level(c))
    other = {n: f for n, s in score.BOOK.items() if (f := compare(score.figures(loudest), s, loudest["ends_in_noise"]))}
    figures = score.figures(call)
    fits = {n: f for n, s in score.BOOK.items() if (f := compare(figures, s, call["ends_in_noise"]))}
    before = {n: f for n, s in score.BOOK.items() if (f := compare(figures, s, drawn=False))}
    places["used"].append(order(fits).index(own))
    places["loudest call"].append(order(other).index(own))
    places["3 figures in the book"].append(order(before).index(own) if own in before else math.inf)
    places["outside first"].append(outside_first(fits).index(own))
    if near := species_near(path):
        # A species that the region's list lacks is never found.
        place = lambda names: names.index(own) if own in names else math.inf
        inside = lambda all: {n: f for n, f in all.items() if n in near}
        places["region: used"].append(place(order(inside(fits), near)))
        places["region: loudest call"].append(place(order(inside(other), near)))
        places["region: any commonness"].append(place(order(inside(fits))))
        places["region: 3 figures"].append(place(order(inside(before))))
        sizes.append(len(near))
for name, at in places.items():
    share = lambda n: sum(p < n for p in at) / len(at)
    print(f"{name:24} {len(at)} recordings: first 5 {share(5):.0%}, first 20 {share(20):.0%}, median place {st.median(at) + 1:.0f}")
print(f"species in a region: {min(sizes)} to {max(sizes)}, median {st.median(sizes):.0f}. "
      f"Right one not in the region's list: {sum(p == math.inf for p in places['region: used'])}")
gould = {"length": 4.0, "peak": 31.0, "start": 38.7, "flattest": 30.8, "end": 30.4}
near = species_in("vic_australia")
print("Gould's wattled bat in Victoria:", order({n: compare(gould, score.BOOK[n], True) for n in near}, near).index("Chalinolobus gouldii") + 1)
