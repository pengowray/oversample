"""Does page/synth.js make the same songs as song.py? Plays 60 songs with both and
compares the spectrograms and the scores of both BirdNETs.

  python check_js.py > check_js.txt
"""

import glob
import json
import os
import subprocess
import tempfile

import numpy as np
import torch
from dream import DEV, HERE, OUT, Ears, spec, unit
from sing import quiet_noise
from song import SIZE, Player, full_size

JS = """
const fs = require('fs'), { Synth } = require(process.argv[2] + '/page/synth.js'), d = process.argv[3];
const read = n => new Float32Array(new Uint8Array(fs.readFileSync(d + '/' + n)).buffer);
const s = Synth({ breath: read('breath'), rough: read('rough'), room: read('room') }), t = Date.now(), Z = JSON.parse(fs.readFileSync(d + '/z.json'));
Z.forEach((z, k) => fs.writeFileSync(d + '/' + k, new Uint8Array(s.play(z).buffer)));
console.log((Date.now() - t) / Z.length);
"""


def main():
    play, rng = Player(), torch.Generator().manual_seed(11)
    found = full_size(torch.tensor(np.concatenate([np.load(p)["z"] for p in sorted(glob.glob(f"{OUT}/species_song_[0-9]*.npz"))])))
    z = torch.cat([found, torch.randn(60 - len(found), SIZE, generator=rng) * 1.5])
    with tempfile.TemporaryDirectory() as t:
        for n in ("breath", "rough", "room"):
            getattr(play, n).reshape(-1).cpu().numpy().astype(np.float32).tofile(f"{t}/{n}")
        json.dump(z.tolist(), open(f"{t}/z.json", "w"))
        open(f"{t}/run.js", "w").write(JS)
        ms = float(subprocess.run(["node", f"{t}/run.js", HERE, t], capture_output=True, text=True, check=True).stdout)
        js = np.stack([np.fromfile(f"{t}/{k}", np.float32) for k in range(len(z))])
    with torch.no_grad():
        a, b = play(z.to(DEV)), unit(torch.tensor(js, device=DEV))
        L = [torch.log10(spec(v) + 1e-3).flatten(1) for v in (a, b)]
        L = [v - v.mean(1, keepdim=True) for v in L]
        same = torch.cosine_similarity(*L).cpu().numpy()
        net, out = Ears(both=True), []
        for x, s in ((a, 0), (b, 0), (a, 2)):  # the third with other noise, to see how much noise alone does
            r = [net(quiet_noise(c, seed=s)) for c in x.split(20)]
            out.append([torch.cat([v[k] for v in r]) for k in (0, 2)])
    print(f"{len(z)} songs, {ms:.0f} ms each in node")
    print(f"spectrograms, correlation: median {np.median(same):.4f}, lowest {same.min():.4f}")
    for k, n in enumerate(("V3.0", "V2.4")):
        top = out[0][k] > out[0][k].topk(20, 1).values[:, -1:]
        diff = lambda i: (out[i][k] - out[0][k])[top].abs().median().item()
        print(f"{n}: median change of the 20 highest scores (logits): {diff(1):.2f} from Python to JS, {diff(2):.2f} from other noise alone")


if __name__ == "__main__":
    main()
