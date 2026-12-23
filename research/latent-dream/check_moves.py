"""How far off is the place that page/explore.html guesses for a song changed by
hand? Moves its synthesizer sliders, blends songs and picks variations in a
browser, then measures the songs as the bank was measured.

  python check_moves.py fit     tries values for NEAR in explore.html on one half
                                of the songs
  python check_moves.py > check_moves.txt     the page as it is, on the other half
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
  console.log(JSON.stringify(await p.evaluate(async () => {
    const X = explorer, $ = id => document.getElementById(id), out = [];
    let seed = 5; const r = () => (seed = (seed * 48271) % 2147483647) / 2147483647, any = n => Math.floor(r() * n);
    const move = (e, v) => { e.value = v; e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true })); };
    const begin = i => { $('start').value = i; $('start').dispatchEvent(new Event('change')); };
    const keep = (what, from) => { const s = X.state, known = s.known.map(k => ({ x: k.x, r: k.p.map((v, i) => v - k.g[i]) })); out.push({ what, z: Array.from(s.z), at: Array.from(s.at), from, ...X.look(s.z), known }); };
    const knobs = [...document.querySelectorAll('[data-knob]')], axes = [...document.querySelectorAll('[data-axis]')];
    for (let n = 0; n < 240; n++) {
      begin(any(X.SONGS.length));
      const bank = n % 2; if (bank) { const a = axes[any(6)]; move(a, +a.min + r() * (a.max - a.min)); }
      const from = Array.from(X.state.at), where = bank ? 'bank song' : 'start song';
      for (let k = 1; k <= 4; k++) {
        const e = knobs[any(knobs.length)], old = +e.value;
        let v = old; while (v === old) v = e.step === '1' ? +e.min + any(e.max - e.min + 1) : Math.min(1, Math.max(0, old + (r() < .5 ? -1 : 1) * (.05 + .45 * r())));
        move(e, v); if (k !== 3) keep(`${where}, ${k} slider${k > 1 ? 's' : ''} moved`, from);
      }
      begin(any(X.SONGS.length)); const first = Array.from(X.state.at);
      $('with').value = any(X.SONGS.length); $('with').dispatchEvent(new Event('change')); move($('blend'), 5 + any(90)); keep('blend', first);
      for (const far of ['0.3', '0.7', '1.5']) {
        begin(any(X.SONGS.length)); $('far').value = far; $('far').dispatchEvent(new Event('change'));
        const f = Array.from(X.state.at); document.querySelector('[data-tile="1"]').click(); keep('variation, ' + $('far').selectedOptions[0].text.toLowerCase(), f);
      }
    }
    return out;
  })));
  await b.close();
})();
"""


def main():
    with tempfile.TemporaryDirectory() as t:
        open(f"{t}/run.js", "w").write(JS)
        got = subprocess.run(["node", f"{t}/run.js", os.path.abspath(f"{HERE}/../.."), HERE], capture_output=True, text=True, check=True).stdout
    # Songs of one round of the loop stay together, so the halves share no path.
    rows, fit = json.loads(got), sys.argv[1:] == ["fit"]
    rows = [r for k, r in enumerate(rows) if (k // 7 % 4 < 2) == fit]
    m = Meter()
    with torch.no_grad():
        P = torch.cat([m(c, PAGE_WINDOWS).mean(1) for c in torch.tensor([r["z"] for r in rows], device="cuda", dtype=torch.float32).split(16)])[:, :6].cpu().numpy()
    far = lambda a: np.linalg.norm(np.array(a) - P, axis=1)

    def places(near):
        out = []
        for r in rows:
            w = np.array([np.exp(-np.linalg.norm(np.subtract(r["x"], k["x"])) / near) for k in r["known"]])
            out.append(np.array(r["g"]) + sum(v * np.array(k["r"]) for v, k in zip(w, r["known"])) / max(1, w.sum()))
        return far(out)

    kinds = sorted({r["what"] for r in rows})
    what = np.array([r["what"] for r in rows])
    tries = {f"NEAR {n}": places(n) for n in (1, 2, 4, 6, 8, 12, 16, 24, 40)} if fit else {"the page": far([r["at"] for r in rows])}
    tries |= {"network alone": far([r["g"] for r in rows]), "place not changed": far([r["from"] for r in rows]), "mean of all": np.linalg.norm(P - P.mean(0), axis=1)}
    print(len(rows), "songs; median distance on the six axes between the guessed and the measured place, in standard deviations of real sounds")
    print(f"{'':34}{'songs':>6}" + "".join(f"{t:>19}" for t in tries))
    for k in [*kinds, None]:
        some = what == k if k else np.ones(len(rows), bool)
        print(f"{k or 'all':34}{some.sum():6}" + "".join(f"{np.median(e[some]):19.2f}" for e in tries.values()))


if __name__ == "__main__":
    main()
