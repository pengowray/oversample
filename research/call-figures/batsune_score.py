#!/usr/bin/env python3
"""Scores the app's call figures on the calls that batsune_truth.mjs made."""
import json, pathlib, statistics as st, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
TOOL = ROOT / "target/release/examples/call_figures"
folder = pathlib.Path(sys.argv[1])
errors, lengths, wrong = [], [], 0
for t in json.load(open(folder / "truth.json")):
    out = subprocess.run([TOOL, folder / t["file"]], capture_output=True, text=True).stdout
    calls = [json.loads(l)["call"] for l in out.splitlines()]
    name = t["file"][:-4]
    if len(calls) != 1 or not calls[0]["sweep"]:
        print(f"{name:55} {len(calls)} calls {[c['shape'] for c in calls]}")
        wrong += 1
        continue
    c = calls[0]
    shift = (c["start_s"] - t["start_s"]) * 1e3
    path = [(p["at_s"] * 1e3 + shift, p["hz"]) for p in c["sweep"]["path"]]
    number = c["sweep"]["harmonic"] or max(1, round(st.median(h for _, h in path) / st.median(h for _, h in t["f0"])))
    diff = []
    for ms, hz in t["f0"]:
        near = min(path, key=lambda p: abs(p[0] - ms))
        if abs(near[0] - ms) < 0.3:
            diff.append(near[1] / number / hz - 1)
    if not diff:
        wrong += 1
        continue
    e, d = st.median(map(abs, diff)), c["length_ms"] if "length_ms" in c else (c["end_s"] - c["start_s"]) * 1e3
    errors.append(e)
    lengths.append(d / t["length_ms"] - 1)
    print(f"{name:55} {c['shape']:7} harmonic {number}  frequency {e:6.2%}  length {d:5.1f} of {t['length_ms']:.1f} ms  h2 {[round(h['db']) for h in c['sweep']['harmonics'] if h['number']==2]} {t['h2'] and round(t['h2'])}")
print(f"\n{len(errors)} calls: median frequency difference {st.median(errors):.2%}, 90% under {sorted(errors)[int(len(errors)*.9)]:.2%}")
print(f"length: median {st.median(lengths):+.0%}, 90% within {sorted(map(abs,lengths))[int(len(lengths)*.9)]:.0%}; {wrong} not measured")
