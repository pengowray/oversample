"""Clips, maps and recordings.js for viewer/: `python build.py`.

Each map is a grey PNG, a column for each 10 ms and a row for each frequency
band, high to low, whose values the page turns into colours. They are not in git,
because most recordings are CC BY-NC-SA.
"""

import json
import os
import subprocess

import numpy as np
from PIL import Image

import maps
from maps import layers, lib

import tracks  # noqa: E402  (in ../latent-decode, on the path through maps)

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "viewer")
LEN, AROUND = 20, 3  # s shown, and s of sound before and after for the maps
NC, SA = "https://creativecommons.org/licenses/by-nc-sa/4.0/", "https://creativecommons.org/licenses/by-sa/4.0/"
C = {k: tracks.CLIPS[k] for k in ("dawn", "people", "cricket", "thunder", "bullfrog", "river")}
# id: (file, name, start in s, slower, by, source, licence's name, its address)
CLIPS = {
    "dawn": (*C["dawn"], 1, "Chronister, Rhinehart, Place and Kitzes (2021)", "Dryad", "CC0", ""),
    "people": (C["people"][0], "Crowd talking", C["people"][2], 1, "ezwa", "Wikimedia Commons", "Public domain", ""),
    "prelude": (f"{maps.CACHE}/prelude.wav", "Bach on harp and cello", 0, 1, "J. S. Bach, Prelude in C major, BWV 846, made with FluidSynth", "", "", ""),
    "cricket": (*C["cricket"], 1, "CESARE_BRIZIO", "XC1184660", "CC BY-NC-SA 4.0", NC),
    "thunder": (*C["thunder"], 1, "Serg Childed", "Wikimedia Commons", "CC BY-SA 4.0", SA),
    "story": (f"{tracks.X}/talking-clips/audio/inat_279166410_0.m4a", "Story about a pill bug", 0, 1, "Iso Lainey", "iNaturalist 279166410", "licence not checked", ""),
    "mix": ("", "Mix of four", 0, 1, "Cricket, dawn chorus, story and music, as above", "", "", ""),
    "bat": (f"{tracks.BD}/XC1014596 - Canyon Bat - Parastrellus hesperus.wav", "Canyon bat, 10 times slower", 10, 10, "Alejandro Tepatlan Vargas", "XC1014596", "CC BY-NC-SA 4.0", NC),
    "king": (f"{maps.CACHE}/king.wav", "Mountain King, orchestra", 0, 1, "Edvard Grieg, In the Hall of the Mountain King, made with FluidSynth", "", "", ""),
    "frog": (*C["bullfrog"][:2], 4, 1, "Carlos Delgado JUMABITA", "XC1083971", "CC BY-NC-SA 4.0", NC),
    "deer": (f"{tracks.NB}/XC818790 - Western Red Deer - Cervus elaphus.wav", "Red deer", 0, 1, "Cedric Mroczko", "XC818790", "CC BY-NC-SA 4.0", NC),
    "squirrel": (f"{tracks.NB}/XC1180736 - Eurasian Red Squirrel - Sciurus vulgaris.wav", "Red squirrel", 0, 1, "brickegickel", "XC1180736", "CC BY-NC-SA 4.0", NC),
    "car": (f"{tracks.NB}/Sonniss - FFPA 23 Car Ford Fusion Petrol 1.6 Duratec Turn Key And Start Engine Rev In Neutral Stereo Rode NT5 ORTF MCU.wav", "Car starting", 4, 1, "Sonniss GDC audio bundle", "", "Sonniss GDC licence", ""),
    "typewriter": (f"{tracks.NB}/Sonniss - SBttp_Typewriter 001.wav", "Typewriter", 2, 1, "Sonniss GDC audio bundle", "", "Sonniss GDC licence", ""),
    "river": (*C["river"][:2], 0, 1, "stephan", "Wikimedia Commons", "Public domain", ""),
}
# Recordings of the mix: from and to in s, and how loud. So it is known who is there when.
MIX = {"cricket": (0, 17, 0.25), "dawn": (5, 26, 0.7), "story": (11, 21, 1.0), "prelude": (19, 30, 0.8)}
TAUS = (0.3, 1, 4)
# Value at grey 0 and at grey 255.
RANGE = {"surprise": (-4, 4), "s2": (0.5, 2.5), "s4": (0.5, 2.5), "both": (0, 2)}


def read(path, start, dur, slower):
    """`start` and `dur` are in the slowed time."""
    if "data#" in path:
        d, r = path.split("#")
        found = subprocess.run(["find", d, "-name", f"{r}.ogg"], capture_output=True, text=True, check=True).stdout.split("\n")
        path = found[0]
    rate = lib.RATE
    lib.RATE = rate * slower
    try:
        return lib.read(path, start / slower, dur / slower)
    finally:
        lib.RATE = rate


def mix():
    x = np.zeros(30 * lib.RATE, np.float32)
    for k, (a, b, much) in MIX.items():
        path, _, start, slower, *_ = CLIPS[k]
        z = read(path, start, b - a, slower)[: (b - a) * lib.RATE]
        z = z / np.sqrt((z**2).mean()) * 0.06 * much
        fade = np.minimum(1, np.minimum(np.arange(len(z)), np.arange(len(z))[::-1]) / (0.7 * lib.RATE))
        x[a * lib.RATE : a * lib.RATE + len(z)] += z * fade
    return x


def main():
    os.makedirs(f"{OUT}/clips", exist_ok=True)
    s = layers.session()
    out = []
    for k, (path, name, start, slower, by, source, licence, url) in CLIPS.items():
        before = min(AROUND, start)
        x = mix() if k == "mix" else read(path, start - before, LEN + before + AROUND, slower)
        x = x / np.abs(x).max() * 0.5
        a = int(before * maps.FPS)
        b = min(a + (30 if k == "mix" else LEN) * maps.FPS, len(x) // (lib.RATE // maps.FPS))
        L, st = maps.spectrum(x), maps.stages(s, x)

        def save(what, m, lo, hi):
            g = np.clip((m[::-1, a:b] - lo) / (hi - lo), 0, 1) * 255
            Image.fromarray(np.round(g).astype(np.uint8)).save(f"{OUT}/clips/{k}-{what}.png")

        part = L[:, a:b]
        level = [round(float(v), 1) for v in (np.percentile(part, 10), part.max())]
        save("level", L, *level)
        for tau in TAUS:
            sur, nov = maps.surprise(x, tau, L), maps.novelty(s, x, tau, st)
            for what, m in {"surprise": sur, **nov, "both": maps.both(L, sur, nov["s4"])}.items():
                save(f"{what}-{tau}", m, *RANGE[what])
        clip = x[int(a / maps.FPS * lib.RATE) : int(b / maps.FPS * lib.RATE)]
        clip = clip / np.abs(clip).max() * 0.8
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(lib.RATE), "-ac", "1", "-i", "-", "-b:a", "96k", f"{OUT}/clips/{k}.mp3"], input=clip.astype(np.float32).tobytes(), check=True)
        np.savez(f"{maps.CACHE}/{k}.npz", x=x, a=a, b=b)
        out.append(dict(id=k, name=name, seconds=(b - a) / maps.FPS, slower=slower, by=by, source=source, licence=licence, url=url, level=level))
        print(k, out[-1]["seconds"], "s", level)
    with open(f"{OUT}/clips/recordings.js", "w") as f:
        f.write("window.RECORDINGS = " + json.dumps(out, indent=1) + ";\n")
        f.write("window.MAPS = " + json.dumps(dict(hz=[round(float(h), 1) for h in maps.HZ], range=RANGE, taus=TAUS)) + ";\n")


if __name__ == "__main__":
    main()
