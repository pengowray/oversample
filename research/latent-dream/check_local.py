"""Do the "local components" of page/explore.html do what they are for? Takes songs
of the page, moves each of the six sliders to both ends and half way, and measures
how far BirdNET+ V3.0's place really moved on the 12 axes. For comparison: as
many random changes of the settings, of the same size.

  python check_local.py [songs] > check_local.txt
"""

import json
import os
import subprocess
import sys
import tempfile

import numpy as np
import torch
from bank import PAGE_WINDOWS, Meter
from dream import HERE

JS = """
const { chromium } = require(process.argv[2] + '/node_modules/playwright');
(async () => {
  const b = await chromium.launch(), p = await b.newPage();
  await p.goto('file://' + process.argv[3] + '/page/explore.html');
  console.log(JSON.stringify(await p.evaluate(count => {
    const X = explorer, out = [];
    let seed = 7; const r = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
    for (let n = 0; n < count; n++) {
      const z = X.song(Math.floor(r() * X.ROWS.length)).z, d = X.components(z), says = v => X.look(v).g.slice(0, 12), here = says(z);
      const keep = (c, to, y) => out.push({ song: n, c, to, z: y, says: says(y).map((v, i) => v - here[i]) });
      keep(-1, 0, z);
      d.forEach((_, c) => { for (const t of [-1, -.5, .5, 1]) keep(c, t, X.placed({ z, d, to: d.map((_, i) => i === c ? t : 0) })); });
    }
    return out;
  }, +process.argv[4])));
  await b.close();
})();
"""


def main(count="60"):
    with tempfile.TemporaryDirectory() as t:
        open(f"{t}/run.js", "w").write(JS)
        got = subprocess.run(["node", f"{t}/run.js", os.path.abspath(f"{HERE}/../.."), HERE, count], capture_output=True, text=True, check=True).stdout
    rows, m, rng = json.loads(got), Meter(), np.random.default_rng(0)
    first = {r["song"]: np.array(r["z"]) for r in rows if r["c"] < 0}
    for r in [r for r in rows if r["to"] in (-1, 1)]:
        z, d = first[r["song"]], rng.normal(size=80)
        d *= np.linalg.norm(np.array(r["z"]) - z) / np.linalg.norm(d)
        rows.append(dict(song=r["song"], c=6, to=1, z=(z + d).clip(-4.5, 4.5).tolist(), says=None))
    with torch.no_grad():
        P = torch.cat([m(c, PAGE_WINDOWS).mean(1) for c in torch.tensor([r["z"] for r in rows], device="cuda", dtype=torch.float32).split(16)])[:, :12].cpu().numpy()
    here = {r["song"]: p for r, p in zip(rows, P) if r["c"] < 0}
    move = np.stack([p - here[r["song"]] for r, p in zip(rows, P)])
    size, change = np.linalg.norm(move, axis=1), np.array([np.linalg.norm(np.array(r["z"]) - first[r["song"]]) for r in rows])
    c, to = np.array([r["c"] for r in rows]), np.array([r["to"] for r in rows])
    says = np.stack([r["says"] or np.zeros(12) for r in rows])
    cos = (move * says).sum(1) / (size * np.linalg.norm(says, axis=1) + 1e-9)
    other = [np.linalg.norm(here[a] - here[b]) for a in here for b in here if a < b]
    print(len(first), "songs; distances on the 12 axes in standard deviations of real sounds; two of these songs are", f"{np.median(other):.1f} apart")
    print(f"{'':16}{'change of settings':>20}{'move, half way':>16}{'move, at the end':>18}{'right direction':>17}{'cosine':>8}")
    for k in range(7):
        end, half = (c == k) & (abs(to) == 1), (c == k) & (abs(to) == 0.5)
        print(f"{'random changes' if k == 6 else f'Local {k + 1}':16}{np.median(change[end]):20.1f}" + (f"{np.median(size[half]):16.2f}" if k < 6 else " " * 16) + f"{np.median(size[end]):18.2f}" + (f"{(cos[end] > 0).mean():17.0%}{np.median(cos[end]):8.2f}" if k < 6 else ""))


if __name__ == "__main__":
    main(*sys.argv[1:])
