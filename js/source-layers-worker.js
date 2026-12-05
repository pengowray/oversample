// Source layers (beta): runs the source layers network with onnxruntime-web
// (MIT), loaded from jsDelivr at a pinned version (see
// src/source_layers/mod.rs). A module worker; the app
// (src/source_layers/worker.rs) starts several, each with its own copy of
// the model, and gives each one tile at a time.
//
// Messages from the app:
//   { type: "load", model: <URL of the .onnx file> }
//   { type: "load", opfsDir, file, size }
//     the model as the app stores it: file `file` in OPFS directory
//     `opfsDir`, `size` bytes. The worker reads it itself, so the page never
//     holds a copy for each worker.
//     Either is answered by { type: "loaded", ms } or { type: "error", error }
//   { type: "run", req, samples: Float32Array of 49,152 samples }
//     answered by { type: "done", req, ms, layers: Uint8Array } or
//     { type: "error", req, error }
// `layers` is 3 pictures x 1024 rows x 384 columns, as the model gives it.
//
// One thread per worker: in the Chromium 156 of the Claude desktop app's
// browser pane, a session made with more than one thread inside a worker
// never finished loading (1.20.1 and 1.31.1; cause not found). The app runs
// several workers instead, which works without the page being cross-origin
// isolated.

// onnxruntime-web's files: the module, then the wasm it loads from the same
// folder. Imported when a model is loaded, so a failed import is reported as
// an error message rather than a worker that stops.
const ORT_DIST = "https://cdn.jsdelivr.net/npm/onnxruntime-web@1.31.1/dist/";

const INPUT = 49152;
let ort = null;
let session = null;

function fail(error, req) {
  self.postMessage({ type: "error", req, error: String(error && error.message || error) });
}

async function runtime() {
  if (!ort) {
    ort = await import(ORT_DIST + "ort.wasm.bundle.min.mjs");
    ort.env.wasm.wasmPaths = ORT_DIST;
    ort.env.wasm.numThreads = 1;
  }
  return ort;
}

// The model as onnxruntime-web takes it: a URL, or the stored file's bytes.
async function modelSource(m) {
  if (!m.opfsDir) return m.model;
  const root = await navigator.storage.getDirectory();
  const dir = await root.getDirectoryHandle(m.opfsDir);
  const file = await (await dir.getFileHandle(m.file)).getFile();
  if (file.size !== m.size) {
    throw new Error(`the stored model is ${file.size} bytes, expected ${m.size}`);
  }
  return new Uint8Array(await file.arrayBuffer());
}

async function load(m) {
  const t = performance.now();
  const ort = await runtime();
  session = await ort.InferenceSession.create(await modelSource(m), { executionProviders: ["wasm"] });
  self.postMessage({ type: "loaded", ms: performance.now() - t });
}

async function run(req, samples) {
  if (!session) throw new Error("the model is not loaded");
  if (samples.length !== INPUT) throw new Error(`expected ${INPUT} samples, got ${samples.length}`);
  const t = performance.now();
  const input = new ort.Tensor("float32", samples, [1, INPUT]);
  // Only `layers`: the app does not use the model's second output (`shares`).
  const out = await session.run({ audio: input }, ["layers"]);
  const data = out.layers.data;
  const layers = data.byteOffset === 0 && data.byteLength === data.buffer.byteLength
    ? data : new Uint8Array(data);
  self.postMessage({ type: "done", req, ms: performance.now() - t, layers }, [layers.buffer]);
}

self.onmessage = (ev) => {
  const m = ev.data;
  if (m.type === "load") load(m).catch((e) => fail(e));
  else if (m.type === "run") run(m.req, m.samples).catch((e) => fail(e, m.req));
};
