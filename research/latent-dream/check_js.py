"""Does page/synth.js make the same songs as song.py? Plays 60 songs with both and
compares the spectrograms and the scores of both BirdNETs. Then 600 of the slider
page's songs for species, to count those that lose their score in the page.

  python check_js.py > check_js.txt
"""

import glob
import json
import os
import subprocess
import tempfile

import numpy as np
import torch
from bank import STEP
from build_species import best
from dream import DEV, HERE, OUT, Ears, spec, unit
from sing import quiet_noise, shifted
from song import SIZE, Player, full_size

JS = """
const fs = require('fs'), { Synth } = require(process.argv[2] + '/page/synth.js'), d = process.argv[3];
const read = n => new Float32Array(new Uint8Array(fs.readFileSync(d + '/' + n)).buffer);
const s = Synth({ breath: read('breath'), rough: read('rough'), room: read('room') }), t = Date.now(), Z = JSON.parse(fs.readFileSync(d + '/z.json'));
Z.forEach((z, k) => fs.writeFileSync(d + '/' + k, new Uint8Array(s.play(z).buffer)));
console.log((Date.now() - t) / Z.length);
"""


def both(play, z):
    """The songs from song.py and from synth.js, and the milliseconds a song takes there."""
    with tempfile.TemporaryDirectory() as t:
        for n in ("breath", "rough", "room"):
            getattr(play, n).reshape(-1).cpu().numpy().astype(np.float32).tofile(f"{t}/{n}")
        json.dump(z.tolist(), open(f"{t}/z.json", "w"))
        open(f"{t}/run.js", "w").write(JS)
        ms = float(subprocess.run(["node", f"{t}/run.js", HERE, t], capture_output=True, text=True, check=True).stdout)
        js = np.stack([np.fromfile(f"{t}/{k}", np.float32) for k in range(len(z))])
    return torch.cat([play(c.to(DEV)) for c in z.split(40)]), unit(torch.tensor(js, device=DEV)), ms


def alike(a, b):
    L = [torch.cat([torch.log10(spec(c) + 1e-3).flatten(1) for c in v.split(40)]) for v in (a, b)]
    L = [v - v.mean(1, keepdim=True) for v in L]
    return torch.cosine_similarity(*L).cpu().numpy()


def some(play, net):
    found = full_size(torch.tensor(np.concatenate([np.load(p)["z"] for p in sorted(glob.glob(f"{OUT}/species_song_[0-9]*.npz"))])))
    z = torch.cat([found, torch.randn(60 - len(found), SIZE, generator=torch.Generator().manual_seed(11)) * 1.5])
    (a, b, ms), out = both(play, z), []
    same = alike(a, b)
    for x, s in ((a, 0), (b, 0), (a, 2)):  # the third with other noise, to see how much noise alone does
        r = [net(quiet_noise(c, seed=s)) for c in x.split(20)]
        out.append([torch.cat([v[k] for v in r]) for k in (0, 2)])
    print(f"{len(z)} songs, {ms:.0f} ms each in node")
    print(f"spectrograms, correlation: median {np.median(same):.4f}, lowest {same.min():.4f}")
    for k, n in enumerate(("V3.0", "V2.4")):
        top = out[0][k] > out[0][k].topk(20, 1).values[:, -1:]
        diff = lambda i: (out[i][k] - out[0][k])[top].abs().median().item()
        print(f"{n}: median change of the 20 highest scores (logits): {diff(1):.2f} from Python to JS, {diff(2):.2f} from other noise alone")


def own(play, net, n=600):
    d, _ = best()
    who = np.random.default_rng(1).permutation(np.where(d["v3"] > 0.5)[0])[:n]
    a, b, _ = both(play, torch.tensor(d["z"][who] * STEP, dtype=torch.float32))
    same = alike(a, b)
    at = torch.tensor(who, device=DEV)[:, None]

    def score(x, seed):
        """V3.0's score for the species, the mean over six windows as every.py's finish."""
        return torch.cat([torch.stack([net(shifted(v[None], 6, seed))[0].sigmoid().mean(0) for v in c]) for c in x.split(20)]).gather(1, at)[:, 0]

    s, js, other = score(a, 0), score(b, 0), score(a, 1)
    print(f"\n{n} songs of the slider page that V3.0 gives more than 50%")
    print(f"spectrograms, correlation: median {np.median(same):.4f}, lowest {same.min():.4f}")
    for name, v in (("from Python to JS", js), ("from other noise alone", other)):
        c = (v - s).cpu().numpy() * 100
        print(f"V3.0's score {name}: median change {np.median(np.abs(c)):.1f} points; {np.mean(c < -10):.1%} lose more than 10 and {np.mean(c < -20):.1%} more than 20, at most {-c.min():.0f}")


if __name__ == "__main__":
    with torch.no_grad():
        play, net = Player(), Ears(both=True)
        some(play, net)
        own(play, net)
