"""Writes page/species-data.js: a song for every species, for the search of the
slider page. Needs every.py's finish, and takes the labels only Perch has if
`every.py finish perch` was run.

  python build_species.py
"""

import json
import os
import sys

import names
import numpy as np
from build_explore import components, made, places, text
from dream import HERE, OUT, labels

KEYS = ("z", "place", "v3", "v3_top", "v2", "v2_top", "rank", "share", "perch_top")


def percent(v):
    """Shares as whole percents; 100 only for 99.5% or more; 255: does not have it."""
    return np.where(v < 0, 255, np.round(np.clip(v, 0, 1) * 100)).astype(np.uint8)


def chosen(h):
    """The way whose songs Perch puts 1st more often, for the species with an even
    number. every.txt has the shares for the others."""
    s = (h["rank"][0] > 0) & (np.arange(h["rank"].shape[1]) % 2 == 0)
    return int(np.mean(h["rank"][1][s] == 1) > np.mean(h["rank"][0][s] == 1))


def best(folder=OUT):
    """What `every.py finish` measured, for the song that the page has of each
    species: that of the better way, or that of sing.py for its 28 species. And
    the way."""
    h = np.load(f"{folder}/every-heard.npz")
    w = chosen(h)
    d = {k: h[k][w].copy() for k in KEYS}
    for k in KEYS:
        d[k][h["sing_own"]] = h[f"sing_{k}"]
    return d, w


def main(folder=OUT):
    L, two, (mine, perch) = labels(), names.second(), names.perch()
    old = names.older()
    d, w = best(folder)
    rows, group = [], []
    for r, j, m in zip(L, two, mine):
        s = r["scientific_name"]
        also = dict.fromkeys(n for n in ([old[j][0]] if j >= 0 else []) + [perch[k] for k in m] if n != s)
        rows.append((r["common_name"], "" if s == r["common_name"] else s, ", ".join(also)))
        group.append(names.GROUPS[r["taxon_group"]])
    at = {k: i for i, m in enumerate(mine) for k in m}  # Perch's label -> row
    back = {j: i for i, j in enumerate(two) if j >= 0}  # V2.4's label -> row
    f = f"{folder}/every-perch-heard.npz"
    if os.path.exists(f):
        o = json.load(open(f"{OUT}/perch-only.json"))
        p = np.load(f)
        assert p["names"].tolist() == [x["name"] for x in o], "perch-only.json has changed since the search"
        # Leaves out labels for which names.py has found a species since, and of
        # the species that Perch has twice the song it likes less.
        i, pairs, left = {x["name"]: k for k, x in enumerate(o)}, dict(names.TWICE), names.left()
        better = {a: max((i[a], i[b]), key=lambda k: p["share"][0][k]) for a, b in pairs.items()}
        rest = [k for k, x in enumerate(o) if x["label"] not in at and x["name"] not in pairs.values()]
        keep = [better.get(o[k]["name"], k) for k in rest]
        for x in (o[k] for k in rest):
            at[x["label"]] = len(rows)
            if x["name"] in left:
                back[left[x["name"]]] = len(rows)
            if x["name"] in pairs:
                at[o[i[pairs[x["name"]]]]["label"]] = len(rows)
            common = x["common"] and " ".join(w if w in ("of", "the", "and", "with", "or", "in") and k else w[0].upper() + w[1:] for k, w in enumerate(x["common"].split())) if x["group"] != "S" else x["common"]
            rows.append((common or x["name"], x["name"] if common and x["group"] != "S" else "", pairs.get(x["name"], "")))
            group.append(x["group"])
        d = {k: np.concatenate([d[k], p[k][0][keep]]) for k in KEYS}
    n = len(group)
    axes = components(np.load(f"{OUT}/bank-page.npz")["p"])
    # First choices that are not one of the rows get a name at the end.
    extra = {}
    row = lambda name: extra.setdefault(name, n + len(extra))
    tops = np.stack([d["v3_top"], [back[j] if j in back else row(old[j][1]) for j in d["v2_top"]], [at[k] if k in at else row(perch[k].replace("_and_", ", ").replace("_", " ")) for k in d["perch_top"]]], 1)
    assert tops.max() < 65536 and not any("|" in v or "\n" in v for r in rows for v in r)
    data = dict(
        rows="\n".join("|".join(r) for r in rows),
        group="".join(group),
        known=len(L),
        extra=list(extra),
        z=text(d["z"]),
        p=places(d["place"], axes),
        made=made(axes),
        v3=text(percent(d["v3"])),
        v2=text(percent(d["v2"])),
        rank=text(d["rank"].astype(np.uint16)),
        share=text(percent(d["share"])),
        tops=text(tops.astype(np.uint16)),
    )
    with open(f"{HERE}/page/species-data.js", "w") as f:
        f.write("const SPECIES=" + json.dumps(data, ensure_ascii=False) + ";\n")
    print(n, "songs, those of the way", ("price", "apart")[w], "and of sing.py;", len(extra), "first choices without a row;", os.path.getsize(f"{HERE}/page/species-data.js") // 1000, "kB")


if __name__ == "__main__":
    main(*sys.argv[1:])
