#!/usr/bin/env python3
"""The Calls tab's list of similar species against BattyBirdNET's Sweden model, on
recordings that are newer than the model.

    A=~/.cache/xc-denmark-bats
    cargo build --profile quick --example rank_recordings
    cargo build --profile quick -p birdnet-worker --example bats_scores
    target/quick/examples/rank_recordings sweden $A/audio > $A/ours.jsonl
    target/quick/examples/bats_scores backbone.onnx head.onnx labels.txt $A/audio > $A/batty.jsonl
    python3 research/call-figures/against_batty.py chosen.csv labels.txt $A/ours.jsonl $A/batty.jsonl

chosen.csv (batchi-extras/paper-evidence-2027-01/battybirdnet/): 230 Danish recordings
of Aarhus University on xeno-canto, uploaded in 2026, at most 20 of each of 12 species,
one for each night and place. The rules, written before the recordings were downloaded,
are in battybirdnet_test_set.md there: the mean over species counts, both get the same
list of species, ranks are compared and not confidences, species that the model's own
labels join also count as groups, and a recording in which our detector finds no call is a
miss. Nothing may be tuned on this set.
chosen_sweden.csv there has a second set: 157 recordings by 37 people, with its rules in
choose_sweden.py. It was downloaded to test the joined list, which was added after the
first results: it was not better than BattyBirdNET alone.
"""
import collections, csv, json, pathlib, random, sys

GROUPS = [
    {"Myotis daubentonii", "Myotis mystacinus", "Myotis brandtii", "Myotis alcathoe"},
    {"Pipistrellus nathusii", "Pipistrellus kuhlii"},
    {"Plecotus auritus", "Plecotus austriacus"},
]
chosen, labels, ours, batty = map(pathlib.Path, sys.argv[1:5])


def own_name(latin):
    """The bat book and the model still have the serotines in Eptesicus."""
    return latin.replace("Cnephaeus", "Eptesicus")


def group(name):
    return next((i for i, g in enumerate(GROUPS) if name in g), name)


truth = {f"XC{r['source_id']}.wav": own_name(r["latin"]) for r in csv.DictReader(open(chosen))}
labels = [l.split("_")[0] for l in open(labels).read().splitlines()]
ours = {r["file"]: r for r in map(json.loads, open(ours))}
batty = {r["file"]: r["windows"] for r in map(json.loads, open(batty))}
in_book = {n for r in ours.values() for n in r["ranked"]}
both = [n for n in labels if n in in_book]
files = [f for f in truth if f in ours and f in batty]
print(len(files), "recordings. Species in both lists:", len(both))
print("  only BattyBirdNET:", [n for n in labels if n not in in_book and " " in n])
print("  only the bat book:", sorted(in_book - set(labels)))
assert all(t in both for t in truth.values()), set(truth.values()) - set(both)

best = {f: {n: max(w[i] for w in batty[f]) for i, n in enumerate(labels)} for f in files}
lists = {
    "Calls tab": {f: [n for n in ours[f]["ranked"] if n in both] for f in files},
    "BattyBirdNET": {f: sorted(both, key=lambda n: -best[f][n]) for f in files},
}

def joined(f):
    """Added after the first results: both lists joined, by the sum of the places."""
    a, b = lists["Calls tab"][f], lists["BattyBirdNET"][f]
    place = lambda n: (a.index(n) if n in a else len(both)) + b.index(n)
    return sorted(both, key=lambda n: (place(n), b.index(n)))


def rank(names, right, grouped):
    """Place of the right species, from 1. Grouped: a group has one place, its best."""
    if grouped:
        names, right = list(dict.fromkeys(map(group, names))), group(right)
    return names.index(right) + 1 if right in names else 999


def mean_over_species(ranks, most):
    of = collections.defaultdict(list)
    for f, r in ranks.items():
        of[truth[f]].append(r <= most)
    return 100 * sum(sum(v) / len(v) for v in of.values()) / len(of)


def interval(ranks, most, other=None):
    """95% of 2000 draws of the recordings of each species, also of a difference."""
    random.seed(1)
    of = collections.defaultdict(list)
    for f in files:
        of[truth[f]].append((ranks[f] <= most) - (other[f] <= most if other else 0))
    draws = sorted(100 * sum(sum(random.choices(v, k=len(v))) / len(v) for v in of.values()) / len(of) for _ in range(2000))
    return f"{draws[50]:+.0f} to {draws[1949]:+.0f}" if other else f"{draws[50]:.0f} to {draws[1949]:.0f}"


no_call = [f for f in files if not ours[f]["ranked"]]
print("No call to compare (counted as misses):", len(no_call))
print("BattyBirdNET's best bat under 0.1:", sum(max(best[f][n] for n in both) < 0.1 for f in files), " under 0.5:", sum(max(best[f][n] for n in both) < 0.5 for f in files))
for grouped in (False, True):
    print("\n" + ("With the groups" if grouped else "Exact species") + ", mean over species, % (95% interval)")
    R = {m: {f: rank(l[f], truth[f], grouped) for f in files} for m, l in lists.items()}
    for m, r in R.items():
        print(f"  {m:14}", "  ".join(f"first {k}: {mean_over_species(r, k):3.0f} ({interval(r, k)})" for k in (1, 3, 5)))
    a, b = R["Calls tab"], R["BattyBirdNET"]
    print("  difference    ", "  ".join(f"first {k}: {interval(a, k, b)}" for k in (1, 3, 5)))
    r = {f: rank(joined(f), truth[f], grouped) for f in files}
    print("  both joined   ", "  ".join(f"first {k}: {mean_over_species(r, k):3.0f} ({interval(r, k)})" for k in (1, 3, 5)))
    print("  joined - Batty", "  ".join(f"first {k}: {interval(r, k, b)}" for k in (1, 3, 5)))
    for k in (1, 5):
        n = collections.Counter((a[f] <= k, b[f] <= k) for f in files)
        print(f"  first {k}: both {n[True, True]}, only the Calls tab {n[True, False]}, only BattyBirdNET {n[False, True]}, neither {n[False, False]}")
    print(f"  {'':28}{'n':>3}  Calls tab 1/3/5     BattyBirdNET 1/3/5")
    for s in sorted(set(truth.values())):
        own = [f for f in files if truth[f] == s]
        line = ["/".join(f"{100 * sum(r[f] <= k for f in own) / len(own):.0f}" for k in (1, 3, 5)) for r in (a, b)]
        print(f"  {s:28}{len(own):>3}  {line[0]:20}{line[1]}")

print("\nFirst place instead of the right species:")
for m, l in lists.items():
    wrong = collections.Counter((truth[f], l[f][0] if l[f] else "no call") for f in files if not l[f] or l[f][0] != truth[f])
    print(" ", m, "; ".join(f"{a} -> {b} {n}" for (a, b), n in wrong.most_common(10)))
