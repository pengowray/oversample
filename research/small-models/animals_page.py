"""A page to judge by ear which instrument an animal sounds like to mn04:

  animals_page.py OUT.html      one file, with the sounds inside

Each animal has its 3 s window with the clearest answer, and a sample of the
instrument where the sound font has one. The recordings are from xeno-canto, most
under CC BY-NC-SA: the page names the recordist and links to the recording.
"""

import base64
import csv
import html
import json
import os
import subprocess
import sys
import tempfile

import numpy as np

import lib
from instruments import LIKE, READ
from make_music import midi, play

# Class -> General MIDI program, or a drum key with "d".
GM = {
    "Flute": 73, "Clarinet": 71, "Saxophone": 65, "Trumpet": 56, "French horn": 60, "Trombone": 57, "Violin, fiddle": 40, "Cello": 42, "Double bass": 43,
    "Harp": 46, "Acoustic guitar": 24, "Banjo": 105, "Sitar": 104, "Piano": 0, "Electric piano": 4, "Organ": 19, "Synthesizer": 81, "Harpsichord": 6,
    "Snare drum": "d38", "Bass drum": "d36", "Cymbal": "d49", "Hi-hat": "d42", "Wood block": "d76", "Tambourine": "d54", "Maraca": "d70", "Tubular bells": 14,
    "Marimba, xylophone": 12, "Glockenspiel": 9, "Vibraphone": 11, "Steelpan": 114, "Church bell": 14, "Harmonica": 22, "Accordion": 21, "Bagpipes": 109,
}
SEC = 3


def mp3(cmd):
    r = subprocess.run(["ffmpeg", "-v", "error", *cmd, "-ac", "1", "-ar", "32000", "-af", "loudnorm=I=-20:TP=-2", "-b:a", "64k", "-f", "mp3", "-"], capture_output=True, check=True)
    return "data:audio/mpeg;base64," + base64.b64encode(r.stdout).decode()


def sample(name):
    g = GM.get(name)
    if g is None:
        return None
    if isinstance(g, str):
        notes, prog = [(i * 0.5, 0.2, int(g[1:]), 100, 9) for i in range(5)], {}
    else:
        base = 36 if name in ("Double bass", "Cello") else 60
        notes, prog = [(i * 0.6, 0.55, base + n, 95, 0) for i, n in enumerate((0, 4, 7, 12))], {0: g}
    with tempfile.TemporaryDirectory() as t:
        midi(f"{t}/a.mid", notes, prog, [(0, 100)])
        play(f"{t}/a.mid", f"{t}/a.wav")
        return mp3(["-i", f"{t}/a.wav", "-t", "3.2"])


def best_window(path):
    """Where the clip starts, its scores, and how many of its loud windows agree."""
    x = lib.read(path, lib.TAG_RATE, 0, 60)
    n = SEC * lib.TAG_RATE
    x = np.pad(x, (0, max(0, n - len(x))))
    w = np.stack([x[a : a + n] for a in range(0, len(x) - n + 1, n)])
    k = np.sort(np.argsort(-np.sqrt((w**2).mean(1)))[:6])
    return k * SEC, lib.tags(w[k])[0]


def main(out):
    d = np.load(READ)
    names = [r["display_name"] for r in csv.DictReader(open(f"{lib.CACHE}/code/efficientat/metadata/class_labels_indices.csv"))]
    like = [n for n in LIKE if n in names]
    at = [names.index(n) for n in like]
    ani = d["what"] == "animal"
    usual = np.log(d["tags"][ani][:, at] + 1e-6).mean(0)
    group = dict(zip(d["source"][ani], d["label"][ani]))
    rows = []
    for f, g in sorted(group.items()):
        path = next(p for p in (f"{lib.EXTRAS}/{s}/sounds/{f}" for s in ("no-bat-sounds", "bat-demo-sounds")) if os.path.exists(p))
        meta = json.load(open(path.rsplit(".", 1)[0] + ".xc.json"))
        start, p = best_window(path)
        rel = np.log(p[:, at] + 1e-6) - usual
        top = rel.argmax(1)
        name = np.bincount(top, minlength=len(like)).argmax()
        i = max((i for i in range(len(top)) if top[i] == name), key=lambda i: rel[i, name])
        rows.append(dict(
            file=f, group=str(g), en=meta.get("en") or "", sci=f"{meta['gen']} {meta['sp']}", rec=meta.get("rec") or "", url=meta.get("url") or "", lic=meta.get("lic") or "",
            like=like[name], agree=int((top == name).sum()), of=len(top), times=float(np.exp(rel[i, name])), audio=mp3(["-ss", str(start[i]), "-t", str(SEC), "-i", path]),
        ))
        print(f"{rows[-1]['en'] or rows[-1]['sci']:36} {like[name]:22} {rows[-1]['agree']} of {len(top)}  x{rows[-1]['times']:.0f}", flush=True)
    rows.sort(key=lambda r: (-r["agree"] / r["of"] * min(r["of"], 3), -r["times"]))
    samples = {n: sample(n) for n in sorted({r["like"] for r in rows})}
    e = html.escape

    def button(src, label):
        return f'<button type="button" data-src="{src}" aria-label="{e(label)}"><svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path class="p" d="M4 2.5v11l9-5.5z"/><path class="s" d="M3.5 3.5h9v9h-9z"/></svg></button>'

    body = "".join(
        f'<tr><td>{button(r["audio"], "Play " + (r["en"] or r["sci"]))}</td><td><b>{e(r["en"] or r["sci"])}</b><small>{"<i>" + e(r["sci"]) + "</i>, " if r["en"] else ""}{e(r["group"])}</small></td>'
        f'<td>{button(samples[r["like"]], "Play " + r["like"]) if samples[r["like"]] else ""}</td><td><b>{e(r["like"].split(",")[0].split(" (")[0])}</b>{"" if samples[r["like"]] else "<small>no sample</small>"}</td>'
        f'<td class="n">{r["agree"]} of {r["of"]}</td><td><a href="{e(r["url"])}">{e(r["file"].split(" ")[0])}</a><small>{e(r["rec"])}, {e("CC " + "/".join(r["lic"].rstrip("/").split("/")[-2:]).upper().replace("/", " ") if r["lic"] else "")}</small></td></tr>'
        for r in rows
    )
    page = f"""<!DOCTYPE html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Animals matched to instruments</title>
<style>
:root{{color-scheme:light dark;--bg:#fbfbfa;--fg:#1c1d1f;--dim:#5d6166;--line:#dfe1e3;--btn:#e9ebed;--on:#1f6feb}}
@media(prefers-color-scheme:dark){{:root{{--bg:#141517;--fg:#e8e9ea;--dim:#a2a7ad;--line:#2c2f33;--btn:#2a2d31;--on:#5aa0ff}}}}
body{{margin:0;background:var(--bg);color:var(--fg);font:15px/1.4 "Segoe UI",system-ui,sans-serif}}main{{max-width:860px;margin:0 auto;padding:24px 16px 60px}}
h1{{font-size:22px;margin:0 0 6px}}p{{margin:0 0 18px;color:var(--dim);max-width:62ch}}
table{{border-collapse:collapse;width:100%}}th{{text-align:left;font-weight:600;font-size:13px;color:var(--dim);padding:6px 8px;border-bottom:1px solid var(--line);position:sticky;top:0;background:var(--bg)}}
td{{padding:7px 8px;border-bottom:1px solid var(--line);vertical-align:middle}}td:nth-child(1),td:nth-child(3){{width:44px;padding-right:0}}small{{display:block;color:var(--dim);font-size:12.5px}}
.n{{font-variant-numeric:tabular-nums;white-space:nowrap}}button{{width:40px;height:40px;border:0;border-radius:50%;background:var(--btn);color:inherit;cursor:pointer;display:grid;place-items:center}}
button:hover{{filter:brightness(1.08)}}button:focus-visible{{outline:2px solid var(--on);outline-offset:2px}}button.on{{background:var(--on);color:#fff}}svg{{fill:currentColor}}.s,.on .p{{display:none}}.on .s{{display:inline}}
a{{color:inherit;text-decoration:none}}a:hover{{text-decoration:underline}}@media(max-width:600px){{td:nth-child(6),th:nth-child(4){{display:none}}td,th{{padding-left:4px;padding-right:4px}}td{{overflow-wrap:anywhere}}main{{padding:16px 10px 40px}}.n{{white-space:normal}}}}
</style><main><h1>Animals matched to instruments</h1><p>{len(rows)} animals, each with the instrument it most resembles to a small sound model (EfficientAT mn04). The model is very unsure of all of them. Best agreement first.</p>
<table><thead><tr><th colspan="2">Animal</th><th colspan="2">Instrument</th><th>Parts that agree</th><th>Recording</th></tr></thead><tbody>{body}</tbody></table></main>
<script>let a=new Audio,on=null;const off=()=>{{on&&on.classList.remove('on');on=null}};a.onended=off;
document.addEventListener('click',e=>{{const b=e.target.closest('button');if(!b)return;const same=b===on;a.pause();off();if(same)return;a.src=b.dataset.src;a.play();on=b;b.classList.add('on')}})</script></html>"""
    with open(out, "w") as f:
        f.write(page)


main(sys.argv[1])
