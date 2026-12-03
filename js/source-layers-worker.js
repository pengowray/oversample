// Source layers (beta): runs the source layers network with onnxruntime-web
// (MIT), which is not in the repository: its files go in
// dev-models/onnxruntime-web-1.31.1/ beside the model (see
// src/source_layers/mod.rs). A module worker; the app
// (src/source_layers/worker.rs) starts several, each with its own copy of
// the model, and gives each one tile at a time.
//
// Messages from the app:
//   { type: "load", model: <URL of the .onnx file> }
//     answered by { type: "loaded", ms } or { type: "error", error }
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

import * as ort from "./dev-models/onnxruntime-web-1.31.1/ort.wasm.bundle.min.mjs";

ort.env.wasm.numThreads = 1;

const INPUT = 49152;
let session = null;

function fail(error, req) {
  self.postMessage({ type: "error", req, error: String(error && error.message || error) });
}

async function load(model) {
  const t = performance.now();
  session = await ort.InferenceSession.create(model, { executionProviders: ["wasm"] });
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
  if (m.type === "load") load(m.model).catch((e) => fail(e));
  else if (m.type === "run") run(m.req, m.samples).catch((e) => fail(e, m.req));
};
