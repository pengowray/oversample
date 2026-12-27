// Measures pieces of a recording beside the page, with the app's own WebAssembly
// module (src/measure/worker.rs). The page sends the compiled module, so nothing
// is downloaded or compiled again, and it can't be from another version.
//
// The page's messages:
//   { module, url }  first: the module, and the address of its script. The answer
//                    is { ready: true }, or { ready: false, why }.
//   { id, rank, name, settings, numbers, alone, views }  a piece to measure:
//                    see `measure_piece` in src/measure/worker.rs. The answer is
//                    { id, piece, ms }. No `piece`: it can't be done here.
//   { change: id, rank }  how urgent that piece is now. The lowest rank goes
//                    first. -1: it is not needed any more.
// Other answers: { ready: false, why } after a crash, and { alive: true } about
// every second while a long piece is measured.
//
// Several pieces can be under way. A long one pauses every SLICE_MS, so a short
// one that comes meanwhile is measured first. Of the long ones, the most urgent
// goes on until it is done.
const SLICE_MS = 10;
const ALIVE_MS = 1000;
let app;
/** Pieces under way, by id, in the order they were sent. */
const pieces = new Map();
let told = 0;

/** A message to this port starts the most urgent paused piece again. Only one is
 * under way, so that a message of the page waits for one slice at most. */
const { port1, port2 } = new MessageChannel();
let due = false;
function goOnSoon() {
  if (due) return;
  due = true;
  port2.postMessage(0);
}
port1.onmessage = () => {
  due = false;
  const now = performance.now();
  if (now - told > ALIVE_MS) {
    told = now;
    self.postMessage({ alive: true });
  }
  let next;
  for (const piece of pieces.values()) {
    if (piece.goOn && !(next && next.rank <= piece.rank)) next = piece;
  }
  if (!next) return;
  const goOn = next.goOn;
  next.goOn = undefined;
  next.began = now;
  goOn(next.rank >= 0);
};

/** Called by a long piece about every ms: a promise when its slice is over,
 * which gives false when the piece is not needed any more. */
function rest(piece) {
  const now = performance.now();
  if (now - piece.began < SLICE_MS) return undefined;
  piece.ms += now - piece.began;
  return new Promise((goOn) => {
    piece.goOn = goOn;
    goOnSoon();
  });
}

function crashed(why) {
  // The module can't be used after a crash, so the page ends this worker.
  self.postMessage({ ready: false, why: String(why) });
}

// `measure_piece` is async, so a crash in it is no error of the call.
self.onerror = (why) => {
  crashed(why);
  return true;
};

self.onmessage = async ({ data }) => {
  if (data.module) {
    try {
      const script = await import(data.url);
      script.initSync({ module: data.module });
      app = script;
      self.postMessage({ ready: true });
    } catch (e) {
      crashed(e);
    }
    return;
  }
  if (data.change !== undefined) {
    const piece = pieces.get(data.change);
    if (piece) piece.rank = data.rank;
    return;
  }
  const { id, rank, name, settings, numbers, alone, views } = data;
  const piece = { rank, began: performance.now(), ms: 0, goOn: undefined };
  pieces.set(id, piece);
  try {
    const made = await app.measure_piece(name, settings, numbers, alone, views, () => rest(piece));
    const ms = piece.ms + performance.now() - piece.began;
    pieces.delete(id);
    self.postMessage({ id, piece: made, ms }, made ? [made.buffer] : []);
    // For those that paused before this one.
    goOnSoon();
  } catch (e) {
    crashed(e);
  }
};
