"""Which label of each model means the same species.

BirdNET+ V3.0 has the newest names. BirdNET V2.4 and Perch 2.0 know several
hundred of its species under an older name (Cooper's Hawk is Astur cooperii in
V3.0 and Accipiter cooperii in V2.4), and Perch has some species twice.

  python names.py > names.txt    counts, and the pairs that differ in name
                                 (same-species.tsv has the pairs that only a list
                                 of synonyms or the Catalogue of Life shows)
  python names.py synonyms NAMES.sqlite
                                 looks for more pairs in a list of synonyms (the
                                 one the Oversample server's species search uses)
                                 and adds them to same-species.tsv, where some
                                 pairs were added by hand
  python names.py others NAMES.sqlite COL.zip
                                 the labels only Perch has, with their common
                                 names and groups, to perch-only.json in OUT; the
                                 class of a species that the list lacks comes from
                                 the Catalogue of Life (its ColDP download)
"""

import collections
import csv
import json
import os
import re
import sqlite3
import sys
import zipfile

from dream import HERE, OUT, V2_LABELS, labels

SAME = f"{HERE}/same-species.tsv"  # Perch's name, V3.0's name
PERCH_LABELS = os.path.expanduser("~/perch-models/labels.csv")
# Frogs whose genus changed: the genus in V3.0, and where Perch may have them.
FROGS = {"Dryophytes": {"Hyla"}, "Lithobates": {"Rana", "Aquarana"}}
# Two species that share the second word, and the last word of the common name.
DIFFERENT = {"Asio madagascariensis", "Onychognathus blythii"}
# V3.0's name and V2.4's, where the last word of the common name changed too.
RENAMED = {
    "Dessonornis archeri": "Cossypha archeri",
    "Dessonornis anomalus": "Cossypha anomala",
    "Afrotis afra": "Eupodotis afra",
    "Afrotis afraoides": "Eupodotis afraoides",
    "Lophotis ruficrista": "Eupodotis ruficrista",
    "Heterotetrax vigorsii": "Eupodotis vigorsii",
    "Pogonotriccus difficilis": "Phylloscartes difficilis",
    "Pogonotriccus paulista": "Phylloscartes paulista",
    "Astur melanoleucus": "Accipiter melanoleucus",
    "Tachyspiza trinotata": "Accipiter trinotatus",
    "Hoploxypterus cayanus": "Vanellus cayanus",
    "Power tool": "Power tools",
    "Canis familiaris": "Dog",
}
# Labels only Perch has that are one species: its present name, then the other.
TWICE = [("Abavorana luctuosa", "Hylarana luctuosa"), ("Sylvirana mortenseni", "Hylarana mortenseni"), ("Lupulella adusta", "Lupulella adustus")]


def older():
    """V2.4's labels: (scientific name, common name)."""
    return [tuple(n.strip().split("_")) for n in open(V2_LABELS, encoding="utf-8") if n.strip()]


def plain(common):
    """A common name without what differs between lists: Gray-headed, Grey headed."""
    return re.sub(r"[^a-z]", "", common.lower().replace("gray", "grey").replace("coloured", "colored"))


def stem(name):
    """The second word without the ending that changes with the genus."""
    w = name.split()
    return re.sub(r"(us|um|a|is|e|os|on|i)$", "", w[1]) if len(w) > 1 else None


def second():
    """For each label of V3.0 the index of the same species in V2.4, or -1."""
    l3 = labels()
    l2 = older()
    at = {s: k for k, (s, _) in enumerate(l2)}
    out = [at.get(RENAMED.get(r["scientific_name"], r["scientific_name"]), -1) for r in l3]
    # What is left on both sides goes by the common name, then by the second
    # word of the scientific name with the last word of the common name.
    for key in (lambda s, c: plain(c), lambda s, c: (stem(s), plain(re.split(r"[ -]", c)[-1]))):
        free3 = [k for k, j in enumerate(out) if j < 0 and l3[k]["scientific_name"] not in DIFFERENT]
        used = set(out)
        free2 = [k for k in range(len(l2)) if k not in used]
        a, b = {}, {}
        for k in free3:
            a.setdefault(key(l3[k]["scientific_name"], l3[k]["common_name"]), []).append(k)
        for k in free2:
            b.setdefault(key(*l2[k]), []).append(k)
        for name, k in a.items():
            if len(k) == 1 and len(b.get(name, [])) == 1:
                out[k[0]] = b[name][0]
    return out


def left():
    """V2.4's labels that V3.0 lacks: scientific name -> index."""
    used = set(second())
    return {s: k for k, (s, _) in enumerate(older()) if k not in used}


def perch():
    """For each label of V3.0 the list of Perch's labels for that species."""
    p = [r[0] for r in csv.reader(open(PERCH_LABELS))][1:]
    at = {s: k for k, s in enumerate(p)}
    l3, two = labels(), second()
    old = [s for s, _ in older()]
    known = {r["scientific_name"] for r in l3}
    # Genus pairs that V2.4's names show, and the frogs.
    moved = {}
    for r, j in zip(l3, two):
        a, b = r["scientific_name"].split()[0], old[j].split()[0] if j >= 0 else None
        if b and a != b:
            moved.setdefault(a, set()).add(b)
    for a, b in FROGS.items():
        moved.setdefault(a, set()).update(b)
    by_stem = {}
    for s, k in at.items():
        if s not in known and stem(s):
            by_stem.setdefault((s.split()[0], stem(s)), []).append(k)
    listed = {}
    for a, b in csv.reader(open(SAME), delimiter="\t"):
        listed.setdefault(b, []).append(at[a])
    out = []
    for r, j in zip(l3, two):
        s = r["scientific_name"]
        mine = set(listed.get(s, [])) | ({at[s]} if s in at else set())
        if j >= 0 and old[j] in at and (old[j] == s or old[j] not in known):
            mine.add(at[old[j]])
        for g in moved.get(s.split()[0], ()) if s not in DIFFERENT else ():
            mine.update(by_stem.get((g, stem(s)), []))
        out.append(sorted(mine))
    return out, p


def taxa(path):
    """The list of synonyms: name in small letters -> taxa, and taxon -> group
    and English name."""
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    by = collections.defaultdict(set)
    for g, s, t in db.execute("select gen, sp, taxon_id from binomial"):
        by[f"{g} {s}"].add(t)
    return by, {t: (g, c) for t, g, c in db.execute("select taxon_id, grp, common_name_en from taxon")}


def synonyms(path):
    open(SAME, "a").close()
    by, _ = taxa(path)
    l3, (mine, p) = labels(), perch()
    at = collections.defaultdict(set)
    for r in l3:
        for t in by.get(" ".join(r["scientific_name"].lower().split()[:2]), ()):
            at[t].add(r["scientific_name"])
    done = {k for v in mine for k in v}
    with open(SAME, "a") as f:
        for k, s in enumerate(p):
            m = {n for t in by.get(s.lower(), ()) for n in at.get(t, ())} if k not in done else ()
            # Duttaphrynus bengalensis was split from the species it points to.
            if len(m) == 1 and s != "Duttaphrynus bengalensis":
                f.write(f"{s}\t{m.pop()}\n")


# Groups of the slider page, by the group in the list of synonyms or the class.
GROUPS = {"birds": "B", "frogs": "A", "Amphibia": "A", "grasshoppers": "I", "insects": "I", "Insecta": "I", "Arachnida": "I", "land mammals": "M", "marine mammals": "M", "bats": "M", "Mammalia": "M", "Reptilia": "F", "Teleostei": "F", "Actinopterygii": "F", "Aves": "B", "Anthropogenic": "S", "Geophony": "S", "Music": "S"}
# Not in the Catalogue under Perch's name, and not insects like the rest.
KNOWN = {"Elachistocleis ovalis-complex": "A", "Hyla flaviventris": "A", "Pelophylax 'esculentus'": "A", "Pelophylax 'grafi'": "A", "Cephalophorus harveyi": "M", "Lycalopex grisea": "M", "Emblema modesta": "B", "Trachycephalus vermiculatus-complex": "A"}


def others(path, col):
    by, about = taxa(path)
    mine, p = perch()
    done = {k for v in mine for k in v}
    out = []
    for k, s in enumerate(p):
        if k not in done:
            t = sorted(by.get(s.lower(), ()), key=lambda t: about[t][1] is None)
            sound = " " not in s  # one of the 200 kinds of sound, such as Church_bell
            common = s.replace("_and_", ", ").replace("_", " ") if sound else about[t[0]][1] if t else None
            out.append(dict(label=k, name=s, group="S" if sound else KNOWN.get(s) or GROUPS.get(about[t[0]][0] if t else None), common=common))
    want, classes = {o["name"] for o in out if not o["group"]}, {}
    with zipfile.ZipFile(col) as z, z.open("NameUsage.tsv") as f:
        head = f.readline().decode().rstrip("\n").split("\t")
        name, cl = head.index("col:scientificName"), head.index("col:class")
        for row in f:
            v = row.split(b"\t", cl + 1)
            if (n := v[name].decode()) in want and v[cl]:
                classes.setdefault(n, v[cl].decode())
    for o in out:
        # The few that are left are insects; so go snails, shrimps and the like.
        o["group"] = o["group"] or GROUPS.get(classes.get(o["name"]), "I")
    json.dump(out, open(f"{OUT}/perch-only.json", "w"), ensure_ascii=False)
    print(len(out), "labels only in Perch,", sum(bool(o["common"]) for o in out), "with a common name;", collections.Counter(o["group"] for o in out).most_common(), len(want - set(classes)), "without a class:", sorted(want - set(classes)))


def show():
    l3, two, (p, names) = labels(), second(), perch()
    old = older()
    print(len(l3), "labels of V3.0;", sum(j >= 0 for j in two), "are in V2.4,", sum(bool(k) for k in p), "in Perch,", sum(len(k) > 1 for k in p), "there under two names")
    assert len({j for j in two if j >= 0}) == sum(j >= 0 for j in two), "one label of V2.4 for two species"
    twice = [k for v in p for k in v]
    print("Perch labels used for two species:", len(twice) - len(set(twice)))
    print("\nRenamed since V2.4")
    for r, j in zip(l3, two):
        if j >= 0 and old[j][0] != r["scientific_name"]:
            print(f"  {r['scientific_name']} ({r['common_name']}) = {old[j][0]} ({old[j][1]})")
    print("\nAnother name in Perch")
    for r, v in zip(l3, p):
        if v and [names[k] for k in v] != [r["scientific_name"]]:
            print(f"  {r['scientific_name']} ({r['common_name']}) = {', '.join(names[k] for k in v)}")
    rest = left()
    print("\nIn V2.4 and Perch, not in V3.0:", ", ".join(sorted(set(rest) & set(names))))
    print("\nOnly in V2.4:", ", ".join("_".join(o) for o in old if o[0] in rest and o[0] not in names))
    print("\nTwo labels in Perch, not in V3.0:", ", ".join("/".join(v) for v in TWICE))


if __name__ == "__main__":
    if sys.argv[1:]:
        {"synonyms": synonyms, "others": others}[sys.argv[1]](*sys.argv[2:])
    else:
        show()
