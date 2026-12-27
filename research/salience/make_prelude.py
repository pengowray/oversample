"""The page's music: the first 11 bars of Bach's Prelude in C major (BWV 846),
for harp with a cello under it. Made with FluidSynth and the FluidR3 sounds (MIT).

  python make_prelude.py      -> CACHE/prelude.wav
"""

import struct
import subprocess

from maps import CACHE

# The 5 notes of each bar's figure, low to high. Each is played twice.
BARS = ["C4 E4 G4 C5 E5", "C4 D4 A4 D5 F5", "B3 D4 G4 D5 F5", "C4 E4 G4 C5 E5", "C4 E4 A4 E5 A5", "C4 D4 F#4 A4 D5", "B3 D4 G4 D5 G5", "B3 C4 E4 G4 C5", "A3 C4 E4 G4 C5", "D3 A3 D4 F#4 C5", "G3 B3 D4 G4 B4"]
STEP = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}
HARP, CELLO, BEAT_S = 46, 42, 0.78


def pitch(n):
    return STEP[n[0]] + ("#" in n) + 12 * (int(n[-1]) + 1)


def length(n):
    """A MIDI file's way to write a number."""
    out = [n & 127]
    while n := n >> 7:
        out.append(n & 127 | 128)
    return bytes(out[::-1])


def main():
    ev = [(0, bytes([0xC0, HARP])), (0, bytes([0xC1, CELLO]))]

    def note(ch, p, at, long, v):
        ev.extend([(at, bytes([0x90 | ch, p, int(v)])), (at + long, bytes([0x80 | ch, p, 0]))])

    t = 0.0
    for b, bar in enumerate(BARS):
        n = [pitch(q) for q in bar.split()]
        s = BEAT_S / 4 * (1 + 0.012 * abs(b % 4 - 1.5))  # each 4 bars a little slower at their ends
        loud = 66 + 9 * (4 - abs(b % 8 - 4)) / 4  # and louder in their middle
        # The strings ring until the end of the bar (the pedal).
        ev.extend([(t, bytes([0xB0, 64, 127])), (t + 15.9 * s, bytes([0xB0, 64, 0]))])
        for half in range(2):
            for i, k in enumerate((0, 1, 2, 3, 4, 2, 3, 4)):
                note(0, n[k], t + (half * 8 + i) * s, 0.8 * s, loud + (9 if i == 0 else 4 if k == 4 else 0))
        if b >= 2:
            note(1, n[0] - 12, t, 15.6 * s, 58 + 2 * b)
        t += 16 * s
    write(ev, "prelude")
    print(round(t, 1), "s")


def write(ev, name, gain=0.6):
    """Plays events of (s, MIDI message) into CACHE/<name>.wav."""
    data, last = b"\0\xff\x51\x03" + (1_000_000).to_bytes(3, "big"), 0
    for at, e in sorted(ev, key=lambda q: q[0]):
        data += length(round(at * 1000) - last) + e
        last = round(at * 1000)
    data += length(1500) + b"\xff\x2f\0"
    mid, wav = f"{CACHE}/{name}.mid", f"{CACHE}/{name}.wav"
    with open(mid, "wb") as f:
        f.write(b"MThd" + struct.pack(">IHHH", 6, 0, 1, 1000) + b"MTrk" + struct.pack(">I", len(data)) + data)
    subprocess.run(["fluidsynth", "-ni", "-q", "-g", str(gain), "-r", "48000", "-F", wav, SOUNDS, mid], check=True, stdout=subprocess.DEVNULL)
    print(wav)


SOUNDS = "/usr/share/sounds/sf2/FluidR3_GM.sf2"
if __name__ == "__main__":
    main()
