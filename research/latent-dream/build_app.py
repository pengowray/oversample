"""Writes synths/dream/ of the app: the slider page (page/explore.html) as the options of
"BirdNET dream" in the Recordings library, and the worker that makes one song for the
library's preview.

  python build_app.py                     writes the folder
  python build_app.py --check             compares the folder with what would be written
  python build_app.py names NAMES.sqlite [SPECIES.json]
                                          writes app-names.tsv, the other names of species,
                                          from the name list of the Oversample server and the
                                          species that its /search/species lists (one array)

No GPU and no packages. The songs come from page/species-data.js, page/explore-data.js and
page/noise.js, which are not in git (build_explore.py and build_species.py make them).
Without them the data files that the folder already has are kept, and only the page and its
scripts are written or compared.

What is in the folder:
  index.html   page/explore.html, with other data scripts
  synth.js, render.js, save.js, keys.js   from page/
  worker.js, songs.js, load.js            from app/
  songs.bin    settings and BirdNET+ V3.0's scores of the 11,725 songs (format: app/songs.js)
  page.bin     what only the page needs (format: app/songs.js)
  noise.js     the synthesizer's noise in a smaller copy: `const NOISE = {name: {step, scale,
               data}}`. data is base64 of int8: every `step`th sample times `scale`, rounded
               (breath 32,000, rough 6,000 and room 96,000 bytes before base64). Synth.unpack
               in synth.js makes the samples in between.
  names.bin    which species have a song: "DRN1", u32 n, n x u32 hash of the name (sorted),
               n x u16 row, n x u8 percent, little endian. hash: FNV-1a, 32 bit, of the
               lowercase "genus species". A species with several names has several entries.

Every reference from one file to another has ?v= and a hash of that file, so a browser never
mixes the files of two versions.
"""

import base64
import collections
import json
import os
import re
import sqlite3
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = f"{ROOT}/synths/dream"
LABELS = f"{ROOT}/research/birdnet-v3-bench/birdnet-v3-labels.tsv"
NAMES = f"{HERE}/app-names.tsv"
DATA = {"explore-data.js": "DATA", "species-data.js": "SPECIES", "noise.js": "NOISE"}
BUILT = ("songs.bin", "page.bin", "noise.js", "names.bin")
STEPS = dict(breath=3, rough=16, room=1)  # breath and rough have no quick changes


def read(path):
    with open(path, "rb") as f:
        return f.read()


def fnv(b):
    h = 0x811C9DC5
    for v in b:
        h = (h ^ v) * 0x01000193 & 0xFFFFFFFF
    return h


def key(name):
    return " ".join(name.lower().split()[:2])


def unpack(text):
    return base64.b64decode(text)


# ---- the other names of species


def labels():
    """[scientific name, English name, class] of each row."""
    return [line.split("\t")[1:4] for line in read(LABELS).decode().splitlines()]


CLASS = {"Aves": "B", "Amphibia": "A", "Mammalia": "M", "Insecta": "I", "Arachnida": "I"}


def species(rows):
    """key(name) -> row, without the labels that are kinds of sound."""
    return {key(s): i for i, (s, _, c) in enumerate(rows) if c in CLASS or c in ("Reptilia", "Teleostei", "Actinopterygii")}


def distance(a, b):
    """How many letters differ (Levenshtein)."""
    row = list(range(len(b) + 1))
    for i, x in enumerate(a):
        new = [i + 1]
        for j, y in enumerate(b):
            new.append(min(new[-1] + 1, row[j + 1] + 1, row[j] + (x != y)))
        row = new
    return row[-1]


def stem(word):
    """The second word of a name without the ending that changes with the genus."""
    return re.sub(r"(us|um|a|is|e|os|on|ii|i|er|ra|rum)$", "", word)


def alike(a, b):
    """Two English names of one species: "Dartford Warbler ssp dartfordiensis" and
    "Dartford Warbler", "Angolan Cave Chat" and "Angola Cave Chat"."""
    a, b = (re.sub(r"[^a-z ]", "", re.sub(r" ssp\b.*", "", c.lower()).replace("-", " ").replace("gray", "grey")) for c in (a, b))
    p, q = a.replace(" ", ""), b.replace(" ", "")
    return p == q or (min(len(p), len(q)) > 8 and distance(p, q) <= 1) or a.endswith(" " + b) or b.endswith(" " + a)


GROUPS = {"birds": "B", "frogs": "A", "bats": "M", "land mammals": "M", "marine mammals": "M", "grasshoppers": "I", "insects": "I"}


def write_names(path, library=None):
    """The library lists a species under the name of its taxon in the server's list. This
    finds the taxa that are a species of V3.0 with another name:
      list     the server's list has V3.0's name as another name of the taxon, and leads
               to no second species
      common   the same English name, and the same second word or the same genus. The last
               one for birds only, whose English names are the most settled
      genus    the taxon has no English name; the same second word, in a genus whose
               species V3.0 has under this other genus elsewhere too
      spelling the same genus, and the second word differs by its ending or one letter"""
    rows = labels()
    own = species(rows)
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    every, accepted = collections.defaultdict(set), collections.defaultdict(set)
    for g, s, t, a in db.execute("select gen, sp, taxon_id, accepted from binomial"):
        every[f"{g} {s}"].add(t)
        if a:
            accepted[f"{g} {s}"].add(t)
    leads = collections.defaultdict(set)  # taxon -> rows
    for n, i in own.items():
        for t in accepted.get(n) or every.get(n, ()):
            leads[t].add(i)

    def listed(n):
        t = accepted.get(n) or every[n]
        r = set().union(*(leads.get(x, set()) for x in t))
        return min(r) if len(r) == 1 and all(x in leads for x in t) else None

    # Pairs of genera that the names above show for one species or more.
    moved = set()
    for n in every:
        if n not in own and (i := listed(n)) is not None:
            moved |= {(n.split()[0], rows[i][0].split()[0].lower())}
    for o, i in older(rows).items():
        moved.add((o.split()[0], rows[i][0].split()[0].lower()))
    by_stem, by_genus = collections.defaultdict(list), collections.defaultdict(list)
    for n, i in own.items():
        g, s = n.split()
        by_stem[CLASS.get(rows[i][2]), stem(s)].append(i)
        by_genus[g].append(i)
    english = collections.defaultdict(list)
    for i in own.values():
        if rows[i][1] != rows[i][0]:
            english[CLASS.get(rows[i][2]), re.sub(r"[^a-z]", "", rows[i][1].lower().replace("gray", "grey"))].append(i)
    word = lambda i: rows[i][0].lower().split()[1]
    genus = lambda i: rows[i][0].lower().split()[0]
    # The names to look for: group -> name -> the English names it has.
    wanted = collections.defaultdict(lambda: collections.defaultdict(set))
    taxa = list(db.execute("select grp, scientific_name, common_name_en from taxon"))
    if library:
        taxa += [(x["grp"], f"{x['gen']} {x['sp']}", x["en"]) for x in json.load(open(library))]
    for group, name, common in taxa:
        n = key(name)
        if n not in own and re.fullmatch(r"[a-z-]+ [a-z-]+", n):
            wanted[GROUPS.get(group)][n] |= {common} - {None, "", name}
    out = {}
    # The second time also with the pairs of genera that the first time found.
    for _ in range(2):
        for c, all_ in wanted.items():
            for n, common in all_.items():
                if n in out:
                    continue
                if (i := listed(n) if n in every else None) is not None:
                    out[n] = i, "list"
                    continue
                if not c:
                    continue
                g, s = n.split()
                fits = lambda i: rows[i][1] != rows[i][0] and any(alike(x, rows[i][1]) for x in common)
                called = {i for x in common for i in english[c, re.sub(r"[^a-z]", "", x.lower().replace("gray", "grey"))]}
                for found, how in (
                    ([i for i in by_stem[c, stem(s)] if fits(i)], "common"),
                    ([i for i in called if distance(word(i), s) <= 2], "common"),
                    ([i for i in by_genus[g] if CLASS.get(rows[i][2]) == c and (stem(word(i)) == stem(s) or distance(word(i), s) <= 1) and (not common or fits(i))], "spelling"),
                    ([i for i in called if genus(i) == g and c == "B"], "common"),
                    ([i for i in by_stem[c, stem(s)] if not common and ((g, genus(i)) in moved or (genus(i), g) in moved)], "genus"),
                ):
                    if len(found) == 1:
                        out[n] = found[0], how
                        moved.add((g, genus(found[0])))
                        break
    with open(NAMES, "w") as f:
        f.write("".join(f"{n}\t{rows[i][0]}\t{how}\n" for n, (i, how) in sorted(out.items())))
    print(len(out), "names:", dict(collections.Counter(h for _, h in out.values())))


def older(rows):
    """Names that V2.4 and Perch have for a species of V3.0 -> row, from the third column
    of species-data.js (names.py). A name of two species is left out."""
    out = collections.defaultdict(set)
    own = species(rows)
    for i, r in enumerate(source("species-data.js")["rows"].split("\n")[: len(rows)]):
        for o in filter(None, r.split("|")[2].split(", ")):
            if re.fullmatch(r"[a-z-]+ [a-z-]+", key(o)) and key(o) not in own:
                out[key(o)].add(i)
    return {n: min(v) for n, v in out.items() if len(v) == 1}


# ---- the data files


def source(name):
    text = read(f"{HERE}/page/{name}").decode()
    return json.loads(text[len(f"const {DATA[name]}=") :].rstrip().rstrip(";"))


def songs(S, n):
    return b"DRS1" + struct.pack("<II", n, fnv(read(LABELS))) + unpack(S["z"])[: n * 80] + unpack(S["v3"])[:n]


def page(D, S, n):
    """page.bin: everything of the two data files but the songs. The labels that only
    Perch has are left out of the app. Where one of them is a model's first choice for a
    song, its name is added to `extra`."""
    rows = [r.split("|") for r in S["rows"].split("\n")]
    extra, tops = [], []
    for t in struct.unpack(f"<{3 * n}H", unpack(S["tops"])[: 6 * n]):
        if t >= n:
            name = rows[t][0] if t < len(rows) else S["extra"][t - len(rows)]
            if name not in extra:
                extra.append(name)
            t = n + extra.index(name)
        tops.append(t)
    parts = {"bankZ": unpack(D["bankZ"]), "bankP": unpack(D["bankP"])}
    parts |= {f"net.{k}": unpack(D["net"][k]) for k in ("mean", "sd")}
    parts |= {f"net.layers.{i}.{j}": unpack(v) for i, l in enumerate(D["net"]["layers"]) for j, v in enumerate(l)}
    wide = len(D["axes"])
    parts |= {f"species.{k}": unpack(S[k])[: n * w] for k, w in (("p", wide), ("v2", 1), ("share", 1), ("rank", 2))}
    parts["species.tops"] = struct.pack(f"<{3 * n}H", *tops)
    text = {k: v for k, v in D.items() if k not in ("bankZ", "bankP", "net", "home")}
    text |= dict(home="", net=dict(layers=[[None, None] for _ in D["net"]["layers"]]))
    text |= dict(species=dict(group=S["group"][:n], extra=extra, others={i: r[2] for i, r in enumerate(rows[:n]) if r[2]}))
    text |= dict(parts=[[k, len(v)] for k, v in parts.items()])
    text = json.dumps(text, ensure_ascii=False, separators=(",", ":")).encode()
    return b"DRX1" + struct.pack("<II", len(text), 0) + text + b"".join(parts.values())


def noise(N):
    out = {}
    for k, step in STEPS.items():
        v = struct.unpack("<96000h", unpack(N[k]))[::step]
        top = max(map(abs, v))
        out[k] = dict(step=step, scale=127 / top * N["scale"], data=base64.b64encode(bytes(round(x * 127 / top) & 255 for x in v)).decode())
    return b"const NOISE=" + json.dumps(out, separators=(",", ":")).encode() + b";\n"


def names(S, rows):
    """Where a name is in two lists: V3.0's own first, then V2.4's and Perch's."""
    own = species(rows)
    found = {}
    for line in read(NAMES).decode().splitlines():
        n, latin, _ = line.split("\t")
        found[n] = own[key(latin)]
    found |= older(rows)
    found |= own
    sure = unpack(S["v3"])
    out = sorted((fnv(n.encode()), i) for n, i in found.items())
    assert len({h for h, _ in out}) == len(out), "two names with one hash"
    return b"DRN1" + struct.pack(f"<I{len(out)}I", len(out), *(h for h, _ in out)) + struct.pack(f"<{len(out)}H", *(i for _, i in out)) + bytes(min(100, sure[i]) for _, i in out)


def data():
    """The files in BUILT: new ones, or those of the folder if the sources are missing."""
    if missing := [f for f in DATA if not os.path.exists(f"{HERE}/page/{f}")]:
        print(f"page/ has no {', '.join(missing)}: the data files of synths/dream are kept as they are.")
        return {f: read(f"{OUT}/{f}") for f in BUILT}
    D, S, rows = source("explore-data.js"), source("species-data.js"), labels()
    n = S["known"]
    assert D["made"] == S["made"], "explore-data.js and species-data.js do not belong together"
    assert n == len(rows) and all(r.split("|")[:2] == [c, "" if s == c else s] for r, (s, c, _) in zip(S["rows"].split("\n"), rows)), "the songs and birdnet-v3-labels.tsv have different rows"
    return {"songs.bin": songs(S, n), "page.bin": page(D, S, n), "noise.js": noise(source("noise.js")), "names.bin": names(S, rows)}


# ---- the page


def build():
    files = data()
    size = len(files["songs.bin"]) + len(files["page.bin"]) + os.path.getsize(LABELS)
    text = {f: read(f"{HERE}/{d}/{f}").decode() for d, l in (("page", ("synth.js", "render.js", "save.js", "keys.js")), ("app", ("songs.js", "load.js", "worker.js"))) for f in l}

    def swap(s, a, b):
        assert s.count(a) == 1, f"{a!r} is there {s.count(a)} times"
        return s.replace(a, b)

    text["save.js"] = swap(text["save.js"], "const BUILD = null;", f"const BUILD = '{fnv(text['synth.js'].encode() + files['noise.js']):08x}';")
    text["load.js"] = swap(text["load.js"], "const SIZE = 1,", f"const SIZE = {size},")
    html = read(f"{HERE}/page/explore.html").decode()
    html = swap(html, '<html lang="en">', '<html lang="en" class="waiting">')
    html = swap(html, '<script src="explore-data.js"></script>\n<script src="species-data.js"></script>\n', '<script src="songs.js"></script>\n')
    html = swap(html, "explore();\n</script>\n", 'explore();\n</script>\n<script src="load.js"></script>\n')
    html = re.sub(r'<meta name="claude:search".*\n', "", html)
    text["index.html"] = html

    def versioned(s, own):
        """Adds ?v= to the names of files in quotes, after the last / if there is one."""
        def one(m):
            f = m[3]
            v = fnv(read(LABELS)) if f == os.path.basename(LABELS) else fnv(done(f))
            return f"{m[1]}{m[2]}{f}?v={v:08x}{m[1]}"
        known = "|".join(re.escape(f) for f in [*files, *text, os.path.basename(LABELS)] if f not in (own, "names.bin"))
        return re.sub(rf"""(['"])((?:\.\./)*)({known})\1""", one, s)

    def done(f):
        if f not in files:
            files[f] = versioned(text[f], f).encode()
        return files[f]

    for f in text:
        done(f)
    return files


def check(files):
    """The names of files that differ."""
    have = set(os.listdir(OUT)) if os.path.isdir(OUT) else set()
    return sorted(f for f in have | set(files) if f not in have or f not in files or read(f"{OUT}/{f}") != files[f])


def main():
    if sys.argv[1:2] == ["names"]:
        return write_names(*sys.argv[2:])
    files = build()
    wrong = check(files)
    if sys.argv[1:] == ["--check"]:
        sys.exit(f"synths/dream differs: {', '.join(wrong)}. Run build_app.py." if wrong else print("synths/dream is up to date."))
    os.makedirs(OUT, exist_ok=True)
    for f in wrong:
        if f in files:
            with open(f"{OUT}/{f}", "wb") as o:
                o.write(files[f])
        else:
            os.remove(f"{OUT}/{f}")
    for f in sorted(files, key=lambda f: -len(files[f])):
        print(f"{len(files[f]):>9,}  {f}{'  (new)' if f in wrong else ''}")
    print(f"{sum(map(len, files.values())):>9,}  bytes in all")


if __name__ == "__main__":
    main()
