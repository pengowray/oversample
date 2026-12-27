"""Music that grows from very soft and slow to loud and fast: the theme of Grieg's "In the
Hall of the Mountain King", written out here for a small orchestra. Made with FluidSynth
and the FluidR3 sounds (MIT), like make_prelude.py.

  python make_king.py      -> CACHE/king.wav
"""

from make_prelude import pitch, write

# Each note is (name, eighths). The second half is the same tune a fifth up.
A = "B2 1 C#3 1 D3 1 E3 1 F#3 1 D3 1 F#3 2 F3 1 C#3 1 F3 2 E3 1 C3 1 E3 2 B2 1 C#3 1 D3 1 E3 1 F#3 1 D3 1 F#3 1 B3 1 A3 1 F#3 1 D3 1 F#3 1 A3 4"
B = "F#3 1 G#3 1 A#3 1 B3 1 C#4 1 A#3 1 C#4 2 D4 1 A#3 1 D4 2 C#4 1 A#3 1 C#4 2 F#3 1 G#3 1 A#3 1 B3 1 C#4 1 A#3 1 C#4 2 D4 1 A#3 1 D4 2 C#4 4"
BASS = {A: ("B1", "F#2"), B: ("F#1", "C#2")}
# Channel: instrument.
PLAYERS = {0: 45, 1: 70, 2: 71, 3: 48, 4: 61, 5: 43, 6: 47, 7: 72}
PIZZICATO, BASSOON, CLARINET, STRINGS, BRASS, LOW, TIMPANI, PICCOLO, DRUMS = 0, 1, 2, 3, 4, 5, 6, 7, 9
# Tune, quarter notes a minute from and to, loudness, and who plays it how many octaves up.
PARTS = [
    (A, 138, 146, 44, ((PIZZICATO, 0), (BASSOON, 0))),
    (B, 150, 168, 60, ((PIZZICATO, 0), (CLARINET, 1))),
    (A, 176, 204, 84, ((STRINGS, 1), (CLARINET, 1), (BASSOON, 0), (PIZZICATO, 1))),
    (B, 212, 244, 112, ((STRINGS, 1), (BRASS, 0), (PICCOLO, 2), (STRINGS, 0))),
]


def main():
    ev = [(0, bytes([0xC0 | c, i])) for c, i in PLAYERS.items()]

    def note(ch, p, at, long, v):
        ev.extend([(at, bytes([0x90 | ch, p, min(127, int(v))])), (at + long, bytes([0x80 | ch, p, 0]))])

    t = 0.15
    for tune, slow, fast, loud, who in PARTS:
        words, done = tune.split(), 0
        for name, n in zip(words[::2], map(int, words[1::2])):
            e = 30 / (slow + (fast - slow) * done / 32)
            v = loud * (0.92 + 0.16 * done / 32) + (6 if done % 4 == 0 else 0)
            for ch, up in who:
                note(ch, pitch(name) + 12 * up, t, (0.55 if n < 4 else 0.9) * n * e, v)
            # The bass on each quarter, two notes in turn, and drums on the weak ones.
            for k in range(done, done + n):
                at = t + (k - done) * e
                if k % 2 == 0:
                    note(LOW, pitch(BASS[tune][k // 2 % 2]), at, 0.8 * e, v * 0.9)
                    if loud > 80 and k % 4 == 2:
                        note(DRUMS, 49 if loud > 100 else 42, at, e, v * 0.9)
                        note(TIMPANI, pitch(BASS[tune][0]) + 12, at, e, v)
            t += n * e
            done += n
    # Two last chords.
    for gap in (0.42, 1.6):
        for ch, notes in ((STRINGS, "B2 F#3 B3 D4 F#4 B4"), (BRASS, "B2 F#3 B3 D4"), (LOW, "B1"), (TIMPANI, "B2"), (PICCOLO, "B5")):
            for q in notes.split():
                note(ch, pitch(q), t, gap * 0.6, 122)
        note(DRUMS, 49, t, gap, 124)
        note(DRUMS, 36, t, gap, 124)
        t += gap
    write(ev, "king", 0.5)
    print(round(t, 1), "s")


if __name__ == "__main__":
    main()
