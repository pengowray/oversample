import type { Page } from "@playwright/test";

/** Shared by the Chromagram's specs. */

export const RATE = 48_000;

/** The first octave in view and how many there are. */
export type Octaves = { first: number; count: number };
export type Tone = { from: number; to: number; hz: number; loud?: number };

/** 16-bit WAV with sine tones, each with 5 ms of fade at its ends. */
export function tonesWav(name: string, seconds: number, tones: Tone[]) {
  const n = RATE * seconds;
  const x = new Float64Array(n);
  for (const { from, to, hz, loud = 0.2 } of tones) {
    const a = Math.round(from * RATE);
    const b = Math.round(to * RATE);
    for (let i = a; i < b; i++) {
      const fade = Math.min(1, (i - a) / 240, (b - i) / 240);
      x[i] += loud * fade * Math.sin((2 * Math.PI * hz * i) / RATE);
    }
  }
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(x[i] * 32767), 44 + i * 2);
  return { name, mimeType: "audio/wav", buffer: b };
}

type Snapshot = { currentFile: string | null; scrollOffset: number; zoom: number; timeRes: number; liveTotalTime: number };
export const snapshot = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test());

export const canvas = (page: Page) => page.locator(".main-view .chart-stage canvas").first();

/** The brightness (0 to 1) of each note's row at a time, the lowest note first. */
export function rowsAt(page: Page, octaves: Octaves, time: number, pxWide = 1) {
  return page.evaluate(
    ([time, pxWide, rows]) => {
      const w = window as unknown as { __oversample_test: () => Snapshot };
      const c = document.querySelector<HTMLCanvasElement>(".main-view .chart-stage canvas")!;
      const { scrollOffset, zoom, timeRes } = w.__oversample_test();
      const x = Math.round(((time - scrollOffset) * zoom) / timeRes);
      const data = c.getContext("2d")!.getImageData(x - Math.floor(pxWide / 2), 0, pxWide, c.height);
      const out: number[] = [];
      for (let row = 0; row < rows; row++) {
        // The middle of the row.
        const y = Math.floor(c.height - (row + 0.5) * (c.height / rows));
        let most = 0;
        for (let i = 0; i < pxWide; i++) {
          const at = (y * pxWide + i) * 4;
          most = Math.max(most, (data.data[at] + data.data[at + 1] + data.data[at + 2]) / 765);
        }
        out.push(most);
      }
      return out;
    },
    [time, pxWide, octaves.count * 12] as const,
  );
}

/** Semitones above C0. */
export const at = (note: number, octave: number) => octave * 12 + note;
export const hz = (n: number) => 440 * 2 ** ((n - at(9, 4)) / 12);
