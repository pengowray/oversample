"""Does each model run, and give what its authors say? Prints a short answer."""
import time
import numpy as np
import lib

t = np.arange(4 * 22050) / 22050
x = np.zeros(len(t), np.float32)
for k, m in enumerate([60, 64, 67, 72]):  # C E G C, one each second
    on = (t >= k) & (t < k + 0.8)
    f = 440 * 2 ** ((m - 69) / 12)
    env = np.exp(-(t - k)[on] * 2)
    x[on] += 0.3 * env * sum(np.sin(2 * np.pi * f * h * t[on]) / h for h in range(1, 6))
n, s, c = lib.notes(x)
print("notes", n.shape, [(round(a / lib.BP_FPS, 2), round(b / lib.BP_FPS, 2), p) for a, b, p, _ in lib.note_list(n, s)])

t = np.arange(20 * 22050) / 22050
rng = np.random.default_rng(0)
x = np.zeros(len(t), np.float32)
for i in range(40):  # 120 beats a minute, first of 4 lower and louder
    a = int(i * 0.5 * 22050)
    k = np.arange(2000)
    x[a : a + 2000] += (0.8 if i % 4 == 0 else 0.4) * np.exp(-k / 400) * np.sin(2 * np.pi * (60 if i % 4 == 0 else 200) * k / 22050)
    x[a : a + 800] += 0.1 * np.exp(-np.arange(800) / 100) * rng.normal(size=800)
b, d = lib.beats(x)
print("beats", lib.beat_times(b)[:9], "first beats", lib.beat_times(d)[:4])

for f in ["sound-event-sounds/sounds/Group discussion 1.ogg", "sound-event-sounds/sounds/RAIN-1.ogg", "sound-event-sounds/sounds/Fall Rain (Antti Luode).mp3"]:
    p, e = lib.tags(lib.read(f"{lib.EXTRAS}/{f}", 32000, 5, 5))
    top = np.argsort(-p[0])[:4]
    print("tags", f.split("/")[-1], [(lib.tag_model()[2][i], round(float(p[0, i]), 2)) for i in top], e.shape)

x = lib.read(f"{lib.EXTRAS}/sound-event-sounds/sounds/Group discussion 1.ogg", 16000, 4, 10)
t0 = time.time()
r = lib.speech(x)
print("speech", r.shape, f"{time.time() - t0:.2f} s", [round(float(np.abs(a).mean()), 2) for a in r])
