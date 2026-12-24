// Collects the browser mic's sound on the audio thread and posts it to the page
// in blocks (src/audio/web_capture.rs). While the page is busy its blocks wait in
// the port's queue, so none are lost. A ScriptProcessorNode has room for two
// blocks and writes over them.
//
// Options: `channels` (1 or 2) and `frames` (the length of a block).
// To the page: { samples, end, at }. `samples` is a Float32Array, L and R in turn
// for 2 channels, `end` the context's frame number after its last frame, and `at`
// the computer's clock then (ms).
// From the page: any message asks for the sound collected so far. It is posted as
// a shorter block, then the same message is posted back.
registerProcessor(
  "mic-capture",
  class extends AudioWorkletProcessor {
    constructor(options) {
      super();
      const { channels, frames } = options.processorOptions;
      this.channels = channels;
      this.frames = frames;
      this.next();
      this.port.onmessage = (event) => {
        this.post();
        this.port.postMessage(event.data);
      };
    }

    next() {
      this.samples = new Float32Array(this.frames * this.channels);
      this.filled = 0;
    }

    post() {
      if (this.filled === 0) return;
      const samples =
        this.filled === this.frames ? this.samples : this.samples.slice(0, this.filled * this.channels);
      this.port.postMessage({ samples, end: this.end, at: Date.now() }, [samples.buffer]);
      this.next();
    }

    process(inputs, outputs) {
      // No channels: the mic gives no sound just now. Silence keeps the time.
      const input = inputs[0];
      const length = input[0]?.length ?? outputs[0][0].length;
      for (let c = 0; c < this.channels; c++) {
        const from = input[c] ?? input[0];
        if (!from) continue;
        let to = this.filled * this.channels + c;
        for (let i = 0; i < length; i++, to += this.channels) this.samples[to] = from[i];
      }
      this.filled += length;
      this.end = currentFrame + length;
      if (this.filled + length > this.frames) this.post();
      return true;
    }
  },
);
