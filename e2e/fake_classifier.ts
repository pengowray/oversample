import { expect, type Page } from "@playwright/test";
import fs from "fs";
import { openIn } from "./streamed_util";

/**
 * A 6-channel test recording, and a stand-in for the classifier worker, for
 * specs that run the classifiers without their models
 * (multichannel_detection.spec.ts, keep_overlays.spec.ts, detect_reuse.spec.ts).
 *
 * Surround left and surround right of the test file have bat calls at
 * different frequencies and a low tone each. The other channels have noise
 * only. The stand-in worker names the tone it hears, so no model is
 * downloaded or run.
 */

export const RATE = 192_000;
export const SECS = 7;

/** A channel's sound: calls that sweep from `from` to `to` Hz about every
 * `every` s, and a tone for the stand-in classifier. */
export type Sound = { from: number; to: number; every: number; tone: number };
export const LEFT: Sound = { from: 50_000, to: 34_000, every: 0.1, tone: 3000 };
export const RIGHT: Sound = { from: 84_000, to: 66_000, every: 0.14, tone: 5000 };
/** Peak frequencies in kHz that a call of each can have. */
export const LEFT_KHZ = [33, 51];
export const RIGHT_KHZ = [65, 85];

export const CALL_S = 0.005;

/** The start of each call in `secs` seconds. The gaps between calls vary, as
 * a bat's do: the detector takes an even rhythm for an electrical pulse. */
export function callTimes(s: Sound, secs: number): number[] {
  const times = [];
  for (let k = 0, t = 0.05; t < secs - 0.05; k++, t += s.every * (1 + 0.3 * Math.sin(k * 2.4))) times.push(t);
  return times;
}

export function wav(sounds: (Sound | null)[], mask: number, secs = SECS): Buffer {
  const channels = sounds.length;
  const frames = RATE * secs;
  const data = frames * channels * 2;
  const b = Buffer.alloc(68 + data);
  b.write("RIFF", 0);
  b.writeUInt32LE(60 + data, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(40, 16);
  b.writeUInt16LE(0xfffe, 20);
  b.writeUInt16LE(channels, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * channels * 2, 28);
  b.writeUInt16LE(channels * 2, 32);
  b.writeUInt16LE(16, 34);
  b.writeUInt16LE(22, 36);
  b.writeUInt16LE(16, 38);
  b.writeUInt32LE(mask, 40);
  b.write("0100000000001000800000aa00389b71", 44, "hex");
  b.write("data", 60);
  b.writeUInt32LE(data, 64);
  const out = new Float32Array(frames * channels);
  let seed = 1234;
  for (let i = 0; i < out.length; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    out[i] = (seed / 0xffffffff - 0.5) * 0.002;
  }
  sounds.forEach((s, c) => {
    if (!s) return;
    for (let i = 0; i < frames; i++) out[i * channels + c] += 0.05 * Math.sin((2 * Math.PI * s.tone * i) / RATE);
    for (const t of callTimes(s, secs)) {
      const n = Math.round(CALL_S * RATE);
      const first = Math.round(t * RATE);
      for (let i = 0; i < n; i++) {
        const u = i / RATE;
        const phase = 2 * Math.PI * (s.from * u + ((s.to - s.from) * u * u) / (2 * CALL_S));
        out[(first + i) * channels + c] += 0.6 * Math.sin((Math.PI * u) / CALL_S) ** 2 * Math.sin(phase);
      }
    }
  });
  for (let i = 0; i < out.length; i++) b.writeInt16LE(Math.round(out[i] * 32767), 68 + i * 2);
  return b;
}

/** Stop every request to another host, so no model is downloaded. */
export const stayLocal = (page: Page) =>
  page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => r.abort());

export const chButton = (page: Page) => page.locator('button.layer-btn[title^="Channel"]');

export async function choose(page: Page, name: string) {
  await chButton(page).click();
  await page.locator(".channel-menu").getByRole("option", { name, exact: true }).click();
  await expect(chButton(page)).toHaveAttribute("title", `Channels: ${name}`);
}

export type Hook = {
  status: () => string;
  refresh: () => void;
  cancel: () => void;
  annotations: () => string;
};
export type Result = { method: string; chosen: boolean; windows: number; complete: boolean; best: string | null };
export type Status = { run: string; results: Result[]; downloads: string[]; boxes?: { samples: number }[] };

export const status = (page: Page): Promise<Status> =>
  page.evaluate(() =>
    JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.status()),
  );
export const annotations = (page: Page): Promise<[string | null, string[]][]> =>
  page.evaluate(() =>
    JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.annotations()),
  );

/** BirdNET+ V3.0's file in the app's catalog: its name and size. */
export const V3_FILE = "birdnet-v3.0-global-12k-fp16-pruned.onnx";
export const V3_BYTES = 72_317_224;
export const V3_CLASSES = 11_725;
/** The names of classes 0 to 2, which the stand-in worker gives to a window
 * with the left tone, with the right tone and with both. */
export const HEARS = {
  left: "Emerald-chinned Hummingbird",
  right: "Rufous-faced Warbler",
  both: "Black-faced Warbler",
};

/** The Geomodel's two files, with the birds of the left and the right tone in its
 * labels, for `WorkerOptions.occurrence`. */
export const GEO_FILES = [
  { name: "birdnet-geomodel-v3.0.4-fp32-b1.onnx", bytes: 15_503_473 },
  {
    name: "birdnet-geomodel-v3.0.4-labels.txt",
    bytes: 671_823,
    text: `emchum1\tAbeillia abeillei\t${HEARS.left}\nrufwar1\tAbroscopus albogularis\t${HEARS.right}\n`,
  },
];

/** House Cricket: a BirdNET+ V3.0 class that is not a bird. */
export const V3_CRICKET = 63;

export type WorkerOptions = {
  analyse: boolean;
  waitMs: number;
  /** How long it takes to load a model (0). */
  loadMs?: number;
  tones: number[];
  classes: number;
  /** Length of a live answer's embedding: 1280 for BirdNET+ V3.0 (the
   * default), 1024 for BirdNET V2.4. */
  embedding?: number;
  /** Answer the bird box passes (`boxes_only`): a box round each tone in
   * each 3 s clip, one clip every 1.5 s, as BirdBox's Just-Bird sends them,
   * without the clips the app asks to leave out. Each clip is logged as
   * "clip". */
  boxes?: boolean;
  /** The class BirdNET+ V3.0 gives every second window with a tone (3 to
   * 6 s, 9 to 12 s and so on) in place of the tone's, at `extraConfidence`
   * (0.9). With `passes`, a window with a tone has it when its loudest sample
   * is in an odd half second: the worker is not told where in the recording a
   * pass starts, and the same window must get the same class again. */
  extra?: number;
  extraConfidence?: number;
  /** The class BirdNET+ V3.0 gives a window with the left tone alone (0). */
  leftClass?: number;
  /** "Find bird boxes" is on, as it is until the user turns it off. */
  findBoxes?: boolean;
  /** The reading of each 1/3 s (`Steps`) with the left tone, with the right
   * tone and with neither: see `readingOf`. */
  steps?: { left: number[]; right: number[]; neither: number[] };
  /** The scores of a place (`Occurrence`), in the order of `GEO_FILES`' labels. */
  occurrence?: number[];
  /** Answer every pass of a run with the windows the real worker gives, also
   * those of a shorter step and the padded last one, without those the app
   * asks to leave out (`filter`, `skip`). Each window scored is logged as
   * "window", or as "bat-window" for BattyBirdNET. After a change of its
   * region, the windows scored before it have class 1 at 0.8. Every answer has 10 classes, the last at 0.3, and a window of
   * digital silence has none. A reading at the play position is of the model
   * loaded last: `classes` and `embedding` are not used. */
  passes?: boolean;
};

/** A reading of BirdNET+ V3.0 that `oversample-ipc/src/moments.rs` puts at
 * the centre of region `region`, for `WorkerOptions.steps`. */
export function readingOf(region: number): number[] {
  const file = fs.readFileSync("research/latent-decode/v3-moments.bin");
  const [LEN, STEPS, AXES, REGIONS, MARKS] = [1280, 9, 12, 10, 26];
  let at = 0;
  const block = (n: number) => {
    const scale = file.readFloatLE(at);
    const out = Array.from({ length: n }, (_, i) => file.readInt16LE(at + 4 + 2 * i) * scale);
    at += 4 + 2 * n;
    return out;
  };
  const [offset, axes, centres] = [block(STEPS * LEN), block(AXES * LEN), block(REGIONS * AXES)];
  // Middles, traits and movement, which the reading does not need.
  for (const n of [REGIONS * AXES, REGIONS * 2 * AXES, 2 * AXES]) block(n);
  const marks = block(MARKS * LEN);
  const out = Array.from({ length: LEN }, (_, i) => {
    let x = offset[4 * LEN + i];
    for (let a = 0; a < AXES; a++) x += centres[region * AXES + a] * axes[a * LEN + i];
    return Math.max(0, x) ** 2;
  });
  // The app scales a reading to a sum of 1. What is missing from that goes into
  // the value that counts least in the axes and the marks: scaling the others up
  // would move the reading away from the centre.
  const counts = new Array<number>(LEN).fill(0);
  for (const rows of [axes, marks]) {
    const own = new Array<number>(LEN).fill(0);
    rows.forEach((v, k) => (own[k % LEN] = Math.max(own[k % LEN], Math.abs(v))));
    const all = Math.max(...own);
    own.forEach((v, i) => (counts[i] += v / all));
  }
  out[counts.indexOf(Math.min(...counts))] += 1 - out.reduce((a, b) => a + b, 0);
  return out;
}

/**
 * Stands in for `birdnet-worker_loader.js`. With `analyse` false it never
 * answers a piece of a recording. `waitMs` is how long it takes over each
 * piece, after sending its windows.
 */
export function fakeWorker(options: WorkerOptions) {
  type Msg = {
    cmd: string;
    key?: string;
    run?: number;
    seq?: number;
    req?: number;
    source_rate?: number;
    offsets?: number[];
    filter?: { spans: [number, number][]; inside: boolean } | null;
    skip?: number[];
    method?: string;
    at?: number;
    boxes_only?: boolean;
    windows?: number;
  };
  const scope = globalThis as unknown as {
    onmessage: (e: { data: { msg: Msg; samples?: Float32Array } }) => void;
    postMessage: (m: unknown) => void;
  };
  const log = (what: string) => void fetch(`/fake-worker/${what}`);
  const level = (x: Float32Array, rate: number, hz: number) => {
    let re = 0;
    let im = 0;
    for (let i = 0; i < x.length; i++) {
      const a = (2 * Math.PI * hz * i) / rate;
      re += x[i] * Math.cos(a);
      im += x[i] * Math.sin(a);
    }
    return (2 * Math.hypot(re, im)) / x.length;
  };
  const top = (x: Float32Array, rate: number) => {
    const [left, right] = options.tones.map((hz) => level(x, rate, hz) > 0.002);
    if (options.passes) {
      if (x.every((v) => v === 0)) return [];
      let loudest = 0;
      for (let i = 0; i < x.length; i++) if (Math.abs(x[i]) > Math.abs(x[loudest])) loudest = i;
      if (v3 && options.extra !== undefined && (left || right) && Math.floor((2 * loudest) / rate) % 2 === 1) {
        return [{ class: options.extra, confidence: options.extraConfidence ?? 0.9 }];
      }
      const others = Array.from({ length: 10 }, (_, i) => ({ class: 100 + i, confidence: 0.39 - i * 0.01 }));
      const found = left || right ? [{ class: left && right ? 2 : right ? 1 : (options.leftClass ?? 0), confidence: 0.9 }] : [];
      return [...found, ...others].slice(0, 10);
    }
    return left || right ? [{ class: left && right ? 2 : right ? 1 : 0, confidence: 0.9 }] : [];
  };
  let run = -1;
  let rate = 0;
  let endToEnd = false;
  let index = 0;
  let held = new Float32Array(0);
  let v3 = false;
  // A bird box pass: the audio so far, and the clips sent.
  let boxesOnly = false;
  let heard: Float32Array[] = [];
  let heardLen = 0;
  let clips = 0;
  // `options.passes`: the model loaded last, by its rate, the length of its
  // embedding and its classes.
  let model = { rate: 32_000, embedding: 1280, classes: options.classes };
  // What the pass scores, and the window looked at next.
  let pass: Msg = { cmd: "" };
  let next = 0;
  /** Whether the app asks for the `secs` seconds from `start` (`filter`, `skip`). */
  const asked = (start: number, secs = 3) => {
    const inside = pass.filter?.spans.some(([a, b]) => start < b && start + secs > a);
    return (!pass.filter || inside === pass.filter.inside) && !pass.skip?.some((s) => Math.abs(s - start) < 0.001);
  };
  const sendPass = (r: number, done: boolean) => {
    const audio = new Float32Array(heardLen);
    let at = 0;
    for (const h of heard) {
      audio.set(h, at);
      at += h.length;
    }
    const bats = pass.method === "Bats";
    // The window in seconds, the model's sample rate and its embedding.
    const [win, modelRate, embedding] = (
      {
        BirdNet: [3, 48_000, 1024],
        Bats: [0.5625, 256_000, 1024],
        Perch: [5, 32_000, 1536],
        BirdNetV3: [3, 32_000, 1280],
      } as Record<string, number[]>
    )[pass.method!];
    const offsets = pass.offsets?.length ? pass.offsets.map((o) => o / modelRate) : [0];
    const secs = heardLen / rate;
    for (; ; next++) {
      const start = Math.floor(next / offsets.length) * win + offsets[next % offsets.length];
      const left = secs - start;
      const tail = done && !endToEnd ? left + 0.01 >= win : done && left > 0 && (left >= win / 3 || next === 0);
      if (left < win && !tail) break;
      const from = Math.round(start * rate);
      if (!asked(start, win)) continue;
      const clip = new Float32Array(Math.round(win * rate));
      clip.set(audio.subarray(from, Math.min(from + clip.length, heardLen)));
      log(bats ? "bat-window" : "window");
      const end = Math.min(start + win, secs);
      post(
        { type: "Window", run: r, index, start_s: start, end_s: end, top: top(clip, rate) },
        new Float32Array(embedding).fill(0.1),
      );
      index++;
    }
  };
  const post = (msg: unknown, embedding?: Float32Array) => scope.postMessage({ msg, embedding });
  const sendClips = (r: number, all: boolean) => {
    const audio = new Float32Array(heardLen);
    let at = 0;
    for (const h of heard) {
      audio.set(h, at);
      at += h.length;
    }
    for (; ; clips++) {
      const start = Math.round(clips * 1.5 * rate);
      const end = start + 3 * rate;
      // The last clip is the first one that reaches the end.
      if (all ? clips > 0 && end - 1.5 * rate >= heardLen : end > heardLen) break;
      if (!asked(clips * 1.5)) continue;
      log("clip");
      const clip = audio.subarray(start, Math.min(end, heardLen));
      const boxes = options.tones
        .filter((hz) => level(clip, rate, hz) > 0.002)
        .map((hz) => ({ clip_start: clips * 1.5, t0: clips * 1.5 + 0.5, t1: clips * 1.5 + 1, f0: hz - 300, f1: hz + 300, conf: 0.8 }));
      post({ type: "Boxes", run: r, index: clips, boxes });
    }
  };
  scope.onmessage = ({ data: { msg, samples } }) => {
    if (msg.cmd === "Load") {
      if (msg.key!.includes("birdnet-v2.4")) model = { rate: 48_000, embedding: 1024, classes: 6522 };
      else if (msg.key!.startsWith("perch")) model = { rate: 32_000, embedding: 1536, classes: 14_795 };
      else model = { rate: 32_000, embedding: 1280, classes: 11_725 };
      const loaded = () => post({ type: "Loaded", key: msg.key, ms: 1 });
      if (options.loadMs) setTimeout(loaded, options.loadMs);
      else loaded();
    } else if (msg.cmd === "Start") {
      log(msg.boxes_only ? "boxes" : "start");
      run = msg.run!;
      rate = msg.source_rate!;
      v3 = msg.method === "BirdNetV3";
      // Only the windows end to end are answered, not those between them.
      endToEnd = !msg.offsets?.some((o) => o > 0);
      index = 0;
      held = new Float32Array(0);
      boxesOnly = !!msg.boxes_only;
      heard = [];
      heardLen = 0;
      clips = 0;
      pass = msg;
      next = 0;
    } else if (msg.cmd === "Chunk") {
      if (!options.analyse) return;
      if (boxesOnly) {
        if (options.boxes) {
          heard.push(samples!.slice());
          heardLen += samples!.length;
          sendClips(msg.run!, false);
        }
        setTimeout(() => run === msg.run && post({ type: "ChunkDone", run: msg.run, seq: msg.seq }), options.waitMs);
        return;
      }
      if (options.passes) {
        heard.push(samples!.slice());
        heardLen += samples!.length;
        sendPass(msg.run!, false);
        setTimeout(() => run === msg.run && post({ type: "ChunkDone", run: msg.run, seq: msg.seq }), options.waitMs);
        return;
      }
      const all = new Float32Array(held.length + samples!.length);
      all.set(held);
      all.set(samples!, held.length);
      const len = rate * 3;
      let at = 0;
      for (; endToEnd && at + len <= all.length; at += len) {
        if (pass.skip?.some((s) => Math.abs(s - index * 3) < 0.001)) {
          index++;
          continue;
        }
        let found = top(all.subarray(at, at + len), rate);
        if (v3 && options.extra !== undefined && found.length && index % 2 === 1) {
          found = [{ class: options.extra, confidence: options.extraConfidence ?? 0.9 }];
        }
        post(
          { type: "Window", run: msg.run, index, start_s: index * 3, end_s: index * 3 + 3, top: found },
          new Float32Array(1280).fill(0.1),
        );
        index++;
      }
      held = all.slice(at);
      setTimeout(() => run === msg.run && post({ type: "ChunkDone", run: msg.run, seq: msg.seq }), options.waitMs);
    } else if (msg.cmd === "Finish") {
      if (boxesOnly && options.boxes) {
        sendClips(msg.run!, true);
        post({ type: "BoxesDone", run: msg.run, windows: clips, samples: Math.round((heardLen * 32_000) / rate) });
      }
      if (options.passes && options.analyse && !boxesOnly) sendPass(msg.run!, true);
      post({ type: "Done", run: msg.run, windows: index });
    } else if (msg.cmd === "Rescore") {
      // Another BattyBirdNET region for windows already scored.
      log("rescore");
      post({ type: "Rescored", run: msg.run, top: Array.from({ length: msg.windows! }, () => [{ class: 1, confidence: 0.8 }]) });
    } else if (msg.cmd === "Cancel") {
      log("cancel");
      run = -1;
    } else if (msg.cmd === "Occurrence") {
      log("occurrence");
      post({ type: "Occurrence", req: msg.req, scores: options.occurrence ?? [] });
    } else if (msg.cmd === "LoadSound") {
      // Notes and speech sounds: the app goes on without them.
      post({ type: "Error", error: { ModelLoad: { message: "not in the stand-in worker" } } });
    } else if (msg.cmd === "Live") {
      log("live");
      // The window starts `at` samples of the model's into the audio, which
      // has some more round it.
      const first = options.passes && msg.at ? Math.round((msg.at / model.rate) * msg.source_rate!) : 0;
      const scores = top(samples!.subarray(first, first + 3 * msg.source_rate!), msg.source_rate!);
      const len = options.passes ? model.embedding : (options.embedding ?? 1280);
      if (options.passes && !scores.length) {
        post({ type: "Live", req: msg.req, ms: 1, top: [] }, new Float32Array(len));
        return;
      }
      const classes = options.passes ? model.classes : options.classes;
      const payload = new Float32Array(len + classes).fill(0.1, 0, len);
      for (const s of scores) payload[len + s.class] = s.confidence;
      post({ type: "Live", req: msg.req, ms: 1, top: scores }, payload);
    } else if (msg.cmd === "Steps") {
      log("steps");
      log(`steps-at-${msg.source_rate}`);
      // The embeddings, then the earlier layers' textures and strokes
      // (oversample-ipc/src/layers.rs): a level line in each step.
      const payload = new Float32Array(9 * 1280 + 9 * 96 + 9 * 5);
      const rate = msg.source_rate!;
      for (let k = 0; k < 9; k++) payload.set([k / 3 + 0.02, 0.6, k / 3 + 0.3, 0.6, 1], 9 * (1280 + 96) + 5 * k);
      payload.fill(0.8, 9 * 1280 + 12, 9 * 1280 + 24);
      // `at` counts the model's own 32 kHz samples.
      const first = Math.round((msg.at! / 32_000) * rate);
      for (let k = 0; k < 9; k++) {
        const third = samples!.subarray(first + Math.round((k * rate) / 3), first + Math.round(((k + 1) * rate) / 3));
        const [left, right] = options.tones.map((hz) => level(third, rate, hz) > 0.002);
        payload.set(options.steps![left ? "left" : right ? "right" : "neither"], k * 1280);
      }
      post({ type: "Steps", req: msg.req }, payload);
    }
  };
  post({ type: "Ready" });
}

/** Open the file at path `file` with the stand-in worker and BirdNET+ V3.0 on this device.
 * Returns what the worker was asked to do, in order. */
export async function openV3(page: Page, file: string, analyse: boolean, waitMs = 0): Promise<string[]> {
  return openWithModels(page, file, { analyse, waitMs, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES }, [
    { name: V3_FILE, bytes: V3_BYTES },
  ]);
}

/** A model file stored on this device before the app opens: its name and
 * size, with `text` at its start (the rest is newlines). */
export type StoredFile = { name: string; bytes: number; text?: string };

/** Pick BirdNET+ V3.0 on the page just loaded, without opening the Calls tab.
 * Else a recording of 96 kHz or more starts with the in-built method. */
export async function pickV3(page: Page) {
  await page.waitForFunction(() => "__oversample_classifier" in window);
  const picked = await page.evaluate(() =>
    (window as unknown as { __oversample_classifier: { pick(choice: string): string } }).__oversample_classifier.pick("birdnet-v3"),
  );
  expect(picked).toBe("");
}

/** Open the file at path `file` with the stand-in worker set up by
 * `options` and the model files `files` on this device, and BirdNET+ V3.0 as
 * the picked method. Returns what the worker was asked to do, in order. */
export async function openWithModels(page: Page, file: string, options: WorkerOptions, files: StoredFile[]): Promise<string[]> {
  const asked = await storeModels(page, options, files);
  await page.goto("/");
  await pickV3(page);
  await openIn(page, file, null);
  return asked;
}

/** As `openWithModels`, up to loading the page again and opening a file. */
export async function storeModels(page: Page, options: WorkerOptions, files: StoredFile[]): Promise<string[]> {
  const asked: string[] = [];
  await stayLocal(page);
  await page.route("**/birdnet-worker_loader.js", (route) =>
    route.fulfill({ contentType: "text/javascript", body: `(${fakeWorker.toString()})(${JSON.stringify(options)});` }),
  );
  await page.route("**/fake-worker/*", (route) => {
    asked.push(route.request().url().split("/").pop()!);
    return route.fulfill({ body: "" });
  });
  await page.addInitScript((on) => localStorage.setItem("oversample_bird_boxes", String(on)), !!options.findBoxes);
  await page.goto("/");
  // Only the size of a stored model is checked when it is read.
  await page.evaluate(async (files) => {
    const root = await navigator.storage.getDirectory();
    const models = await root.getDirectoryHandle("oversample-models", { create: true });
    for (const { name, bytes, text } of files) {
      const w = await (await models.getFileHandle(name, { create: true })).createWritable();
      if (text) await w.write(text.padEnd(bytes, "\n"));
      await w.truncate(bytes);
      await w.close();
    }
  }, files);
  return asked;
}

export const starts = (asked: string[]) => asked.filter((a) => a === "start").length;

/** The names in the list of species found in the recording. */
export const species = (page: Page) =>
  page.evaluate((names) => {
    const text = document.querySelector(".cd-list")?.textContent ?? "";
    return Object.entries(names).flatMap(([k, n]) => (text.includes(n) ? [k] : [])).join(" and ") || "none";
  }, HEARS);

export const expectSpecies = (page: Page, what: string) =>
  expect.poll(() => species(page), { timeout: 30_000 }).toBe(what);
