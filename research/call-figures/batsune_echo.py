#!/usr/bin/env python3
"""Adds echoes to the calls that batsune_truth.mjs made, to score them again.

    python3 research/call-figures/batsune_echo.py <folder> <folder for the echoes>
    python3 research/call-figures/batsune_score.py <folder for the echoes>
"""
import json, os, shutil, sys

import numpy as np

HEADER = 44
ECHOES = 14

given, out = sys.argv[1:]
os.makedirs(out, exist_ok=True)
shutil.copy(f"{given}/truth.json", out)
rng = np.random.default_rng(3)
for t in json.load(open(f"{given}/truth.json")):
    data = open(f"{given}/{t['file']}", "rb").read()
    rate = int.from_bytes(data[24:28], "little")
    x = np.frombuffer(data[HEADER:], "<f4").astype(float)
    # 3 to 70 ms after the call, 2 dB lower for each 20 ms.
    late = np.zeros(int(rate * 0.08))
    for _ in range(ECHOES):
        after = rng.uniform(0.003, 0.07)
        late[int(after * rate)] += rng.choice([-1, 1]) * 0.25 * 10 ** (-after * 5)
    n = 1 << int(np.ceil(np.log2(len(x) + len(late))))
    y = np.fft.irfft(np.fft.rfft(x, n) * np.fft.rfft(late, n), n)[: len(x)]
    open(f"{out}/{t['file']}", "wb").write(data[:HEADER] + (x + y).astype("<f4").tobytes())
