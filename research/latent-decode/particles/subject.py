"""The same 9 s of each recording, measured by the Voice tab's code under each of its
7 subjects: which measures stay the same, and what they cost."""
import glob, json, os, subprocess, sys, time
import numpy as np
from concurrent.futures import ThreadPoolExecutor
R = os.path.abspath(os.path.dirname(__file__) + "/../../.."); X = os.path.expanduser("~/sync/dropbox/projects/batchi-extras")
sys.path.insert(0, R + "/research/latent-decode")
import extract
OUT = sys.argv[1]
TOOL = R + "/target/release/examples/voice_measure"
P = {"Deep adult": (55, 545, 5000), "Adult": (60, 600, 5500), "Child": (87, 873, 8000), "Large mammal": (30, 500, 2750),
     "Medium mammal": (100, 2000, 8000), "Small mammal": (300, 8000, 22000), "Bird": (500, 10000, 20000)}
paths = {}
for d in ("no-bat-sounds/sounds", "sound-event-sounds/sounds", "no-bats-collection-proprietary/music", "talking-clips/audio", "bat-demo-sounds/sounds"):
    for p in sorted(glob.glob(f"{X}/{d}/*")):
        if p.lower().endswith((".wav", ".flac", ".mp3", ".ogg", ".m4a")):
            k = "speech" if "talking" in p else extract.kind(p)
            paths.setdefault(k, []).append(p)
pick = []
for k, v in paths.items():
    if k in ("bats", "synthetic"): continue
    pick += [(k, p) for p in v[:: max(1, len(v) // 7)][:7]]
print({k: len(v) for k, v in paths.items()}, "picked", len(pick))
def one(job):
    i, (k, p) = job
    w = f"{OUT}/{i}.wav"
    r = subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", "2", "-t", "9", "-i", p, "-ac", "1", "-ar", "48000", w], stdin=subprocess.DEVNULL)
    if r.returncode or os.path.getsize(w) < 48000 * 2 * 4: return None
    out = {"kind": k, "path": p, "wav": w}
    for n, (lo, hi, c) in P.items():
        t = time.time()
        r = subprocess.run([TOOL, w, "--ceiling", str(c), "--f0-min", str(lo), "--f0-max", str(hi)], capture_output=True, text=True)
        try: v = json.loads(r.stdout)
        except Exception: print("bad", p, r.stderr[:200]); return None
        out[n] = {"frames": v["frames"], "s": time.time() - t, "keys": list(v.keys())}
    return out
with ThreadPoolExecutor(3) as ex: res = [r for r in ex.map(one, enumerate(pick)) if r]
json.dump(res, open(f"{OUT}/res.json", "w"))
print(len(res), "measured;", "first frame:", res[0]["Adult"]["frames"][40], res[0]["Adult"]["keys"])
for n in P: print(n, "median s for 9 s of sound", round(float(np.median([r[n]["s"] for r in res])), 3))
