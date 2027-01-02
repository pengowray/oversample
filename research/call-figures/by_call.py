#!/usr/bin/env python3
"""How often single calls, bat passes and whole recordings get the right species, in the
Calls tab and in BattyBirdNET, and which species a survey would report wrongly.

    python3 research/call-figures/by_call.py chosen.csv labels.txt ours.jsonl batty.jsonl

The files are those of against_batty.py. Every bat call in a recording is taken to be of
the species that the recording is labelled with, so a second bat or an echo counts as a
mistake. Nothing here says how many calls were missed: the recordings have no list of
their calls. Means are over the recordings of a species, then over species, so that long
recordings and common species don't count more.
"""
import collections, csv, json, pathlib, sys

WINDOW_S = 144_000 / 256_000  # of BattyBirdNET, end to end
chosen, labels, ours, batty = map(pathlib.Path, sys.argv[1:5])
own_name = lambda latin: latin.replace("Cnephaeus", "Eptesicus")
truth = {f"XC{r['source_id']}.wav": own_name(r["latin"]) for r in csv.DictReader(open(chosen))}
labels = [l.split("_")[0] for l in open(labels).read().splitlines()]
ours = {r["file"]: r for r in map(json.loads, open(ours))}
batty = {r["file"]: r["windows"] for r in map(json.loads, open(batty))}
in_book = {n for r in ours.values() for n in r["ranked"]}
both = [n for n in labels if n in in_book]
at = {n: labels.index(n) for n in both}
files = [f for f in truth if f in ours and f in batty]


def best_of(windows):
    """The model's species, most certain first, with the confidence of the first."""
    top = {n: max(w[at[n]] for w in windows) for n in both}
    names = sorted(both, key=lambda n: -top[n])
    return names, top[names[0]]


def windows_of(f, start_s, end_s):
    all = batty[f]
    a, b = (min(int(t / WINDOW_S), len(all) - 1) for t in (start_s, end_s))
    return all[a:b + 1]


def mean(results):
    """{file: [is right, ...]} as the mean over recordings, then over species, in %."""
    of = collections.defaultdict(list)
    for f, right in results.items():
        of[truth[f]].append(sum(right) / len(right) if right else 0)
    return 100 * sum(sum(v) / len(v) for v in of.values()) / len(of), of


def firsts(lists):
    """first 1, 3 and 5 of {file: [names, ...]}."""
    return "  ".join(f"first {k}: {mean({f: [truth[f] in l[:k] for l in ls] for f, ls in lists.items()})[0]:3.0f}" for k in (1, 3, 5))


def among(names):
    return [n for n in names if n in at]


print(len(files), "recordings,", sum(len(ours[f]["each"]) for f in files), "bat calls,", sum(len(ours[f]["passes"]) for f in files), "passes,", len(both), "species in both lists")
for unit, key in (("one call", "each"), ("one pass", "passes")):
    print("\n" + unit + ", % right, mean over species")
    print("  Calls tab     ", firsts({f: [among(c["ranked"]) for c in ours[f][key]] for f in files}))
    print("  BattyBirdNET  ", firsts({f: [best_of(windows_of(f, c["start_s"], c["end_s"]))[0] for c in ours[f][key]] for f in files}))
votes = {}
for f in files:
    n = collections.Counter(c["ranked"][0] for c in ours[f]["each"] if c["ranked"])
    votes[f] = [[s for s, _ in n.most_common()]]
print("\none recording")
print("  Calls tab     ", firsts({f: [among(ours[f]["ranked"])] for f in files}))
print("  most votes    ", firsts(votes), " (the species that most single calls have first)")
print("  BattyBirdNET  ", firsts({f: [best_of(batty[f])[0]] for f in files}))

print("\nA survey that reports the first species of each recording:")
print(f"  {'':28}{'n':>3}   Calls tab found / reports right    BattyBirdNET found / reports right")
one = {"Calls tab": {f: (among(ours[f]["ranked"]) or ["none"])[0] for f in files}, "BattyBirdNET": {f: best_of(batty[f])[0][0] for f in files}}
for s in sorted(set(truth.values())):
    line = []
    for first in one.values():
        own = [f for f in files if truth[f] == s]
        said = [f for f in files if first[f] == s]
        right = sum(truth[f] == s for f in said)
        line.append(f"{100 * right / len(own):4.0f}% / {right} of {len(said)}")
    print(f"  {s:28}{sum(t == s for t in truth.values()):>3}   {line[0]:32}{line[1]}")

print("\nOnly the recordings where both have the same species first, or the model is certain:")
agree = [f for f in files if one["Calls tab"][f] == one["BattyBirdNET"][f]]
print(f"  same first species: {len(agree)} of {len(files)} recordings, right in {sum(one['Calls tab'][f] == truth[f] for f in agree)}")
for least in (0.5, 0.8, 0.95):
    sure = [f for f in files if best_of(batty[f])[1] >= least]
    print(f"  BattyBirdNET {least} or more: {len(sure)} recordings, right in {sum(one['BattyBirdNET'][f] == truth[f] for f in sure)}")
share = lambda f: max(collections.Counter(c["ranked"][0] for c in ours[f]["each"] if c["ranked"]).values(), default=0) / max(len(ours[f]["each"]), 1)
for least in (0.5, 0.7, 0.9):
    sure = [f for f in files if share(f) >= least and len(ours[f]["each"]) >= 3]
    print(f"  {least:.0%} or more of 3 or more calls have one species first: {len(sure)} recordings, that species is right in {sum(votes[f][0][0] == truth[f] for f in sure)}")
