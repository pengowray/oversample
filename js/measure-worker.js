// Measures pieces of a recording beside the page, with the app's own WebAssembly
// module (src/measure/worker.rs). The page sends the compiled module, so nothing
// is downloaded or compiled again, and it can't be from another version.
//
// The page's messages:
//   { module, url }  first: the module, and the address of its script. The answer
//                    is { ready: true }, or { ready: false, why }.
//   { id, name, settings, numbers, alone, views }  a piece to measure: see
//                    `measure_piece` in src/measure/worker.rs. The answer is
//                    { id, piece, ms }. No `piece`: it can't be done here.
//                    After a crash: { ready: false, why }.
let app;
self.onmessage = async ({ data }) => {
  if (data.module) {
    try {
      const script = await import(data.url);
      script.initSync({ module: data.module });
      app = script;
      self.postMessage({ ready: true });
    } catch (e) {
      self.postMessage({ ready: false, why: String(e) });
    }
    return;
  }
  try {
    const began = performance.now();
    const piece = app.measure_piece(data.name, data.settings, data.numbers, data.alone, data.views);
    const ms = performance.now() - began;
    self.postMessage({ id: data.id, piece, ms }, piece ? [piece.buffer] : []);
  } catch (e) {
    // The module can't be used after a crash, so the page ends this worker.
    self.postMessage({ ready: false, why: String(e) });
  }
};
