"""A clip of a drawing made from notes and beats, with its sound:

  prototype.py OUT.mp4 FILE@START@SECONDS

What each part follows:
- a line: a held note, along time, at the pitch the model hears at each moment
  (so a bend is a real bend), as thick as the note is clear;
- a circle at a line's left end: the start of the note, as large as it is sudden;
- a bump on the ring: a note that sounds now, at the angle of its name (C at the
  top, then clockwise), wide for low notes and narrow for high ones;
- the ring's size: the beat, larger on the first beat of a bar;
- colours: the Chromagram's colours of the note names.
"""

import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw

import lib

W, H, SS, FPS, PAST = 972, 510, 2, 30, 3.0


def oklch(l, c, turn):
    """As in oversample-core's note colours."""
    a, b = c * np.cos(2 * np.pi * turn), c * np.sin(2 * np.pi * turn)
    L, M, S = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3, (l - 0.1055613458 * a - 0.0638541728 * b) ** 3, (l - 0.0894841775 * a - 1.2914855480 * b) ** 3
    v = np.array([4.0767416621 * L - 3.3077115913 * M + 0.2309699292 * S, -1.2684380046 * L + 2.6097574011 * M - 0.3413193965 * S, -0.0041960863 * L - 0.7034186147 * M + 1.7076147010 * S])
    v = np.clip(v, 0, 1)
    return np.where(v <= 0.0031308, 12.92 * v, 1.055 * v ** (1 / 2.4) - 0.055)


NAMES = np.array([oklch(0.8, 0.13, 0.07 + i / 12) for i in range(12)])


def main(out, item):
    path, s, d = item.split("@")
    s, d = float(s), float(d)
    lead = min(s, 6.0)  # sound before the clip, for the beats
    x = lib.read(path, lib.BP_RATE, s - lead, d + lead + 3)
    note, start, contour = lib.notes(x)
    b, f = lib.beats(x)
    beat, first = lib.beat_times(b) - lead, lib.beat_times(f) - lead
    sure = 1 / (1 + np.exp(-b))
    lines = []
    for a, e, p, _ in lib.note_list(note, start):
        n = p - 21
        mid = 3 * n + 1
        c = contour[a:e, max(0, mid - 3) : mid + 4]
        rows = np.arange(max(0, mid - 3), max(0, mid - 3) + c.shape[1])
        w = c**2 + 1e-9
        pitch = 21 + ((w * rows).sum(1) / w.sum(1) - 1) / 3
        k = np.ones(5) / 5
        pitch = np.convolve(np.pad(pitch, 2, mode="edge"), k, "valid")
        lines.append(((np.arange(a, e) / lib.BP_FPS) - lead, pitch, note[a:e, n], float(start[a, n]), p))
    ps = [l[4] for l in lines if l[0][-1] > 0 and l[0][0] < d]
    lo, hi = min(ps) - 3, max(ps) + 3

    def xy(t, p, now):
        return (W * SS * (0.97 - 0.94 * (now - t) / PAST), H * SS * (0.94 - 0.88 * (p - lo) / (hi - lo)))

    def frame(now):
        im = Image.new("RGB", (W * SS, H * SS), (8, 8, 12))
        g = ImageDraw.Draw(im)
        sounding = []
        for t, p, v, on, n in lines:
            if t[0] > now or t[-1] < now - PAST:
                continue
            k = np.nonzero((t <= now) & (t >= now - PAST))[0]
            col = NAMES[n % 12]
            for i in range(0, len(k) - 2, 2):
                j, m = k[i], k[min(i + 2, len(k) - 1)]
                fade = 1 - 0.75 * (now - t[j]) / PAST
                g.line([xy(t[j], p[j], now), xy(t[m], p[m], now)], fill=tuple((255 * col * fade).astype(int)), width=int(SS * (1.5 + 6 * float(v[j]))))
            if t[0] >= now - PAST:
                age = now - t[0]
                r = SS * (4 + 13 * on * np.exp(-age * 4) + 3 * on)
                cx, cy = xy(t[0], p[0], now)
                g.ellipse([cx - r, cy - r, cx + r, cy + r], outline=tuple((255 * col * (1 - 0.7 * age / PAST)).astype(int)), width=int(1.5 * SS))
            if t[-1] >= now:
                i = min(len(t) - 1, int(np.searchsorted(t, now)))
                sounding.append((p[i], float(v[i]), on * np.exp(-(now - t[0]) * 5)))
        # The ring.
        past = beat[beat <= now]
        swell = 0.0
        if len(past):
            q = sure[min(len(sure) - 1, int((past[-1] + lead) * 50))]
            big = 1.0 if np.min(np.abs(first - past[-1]), initial=9) < 0.07 else 0.45
            swell = q * big * np.exp(-(now - past[-1]) * 5)
        R = H * SS * (0.235 + 0.045 * swell)
        th = np.linspace(0, 2 * np.pi, 721)
        rad, colour, much = np.full(721, R), np.zeros((721, 3)), np.full(721, 1e-6)
        for p, v, hit in sounding:
            at = 2 * np.pi * (p % 12) / 12
            wide = np.interp(p, [30, 90], [0.42, 0.1])
            off = (th - at + np.pi) % (2 * np.pi) - np.pi
            bump = np.exp(-0.5 * (off / wide) ** 2)
            rad += H * SS * (0.10 * v + 0.05 * hit) * bump
            colour += bump[:, None] * v * NAMES[int(round(p)) % 12]
            much += bump * v
        share = np.clip(much * 2.2, 0, 1)[:, None]
        colour = colour / much[:, None] * share + 0.62 * (1 - share)
        cx, cy = W * SS / 2, H * SS / 2
        pts = np.stack([cx + rad * np.sin(th), cy - rad * np.cos(th)], 1)
        for i in range(720):
            g.line([tuple(pts[i]), tuple(pts[i + 1])], fill=tuple((255 * colour[i]).astype(int)), width=int(SS * (2 + 2.5 * share[i, 0])))
        return im.resize((W, H), Image.LANCZOS)

    with tempfile.TemporaryDirectory() as t:
        for i in range(int(d * FPS)):
            frame(i / FPS).save(f"{t}/{i:05}.png", compress_level=1)
        subprocess.run([
            "ffmpeg", "-v", "error", "-y", "-framerate", str(FPS), "-i", f"{t}/%05d.png", "-ss", str(s), "-t", str(d), "-i", path,
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-c:a", "aac", "-b:a", "160k", "-shortest", out,
        ], check=True)


main(sys.argv[1], sys.argv[2])
