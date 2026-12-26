// An unchanged copy of bat-mic/firmware/web/bat-mic-usb.js in the batchi-hardware repo
// (last changed there in commit ae1ea6e), below this comment. The paths in the next comment
// are in that repo. Change the original, then copy it here again. Used by
// src/audio/webusb_mic.rs.

// Reads the bat mic over WebUSB, when the mic is in its Chrome USB mode. No dependencies,
// so another app (Oversample) can use this file as it is.
//
// The USB requests are described in ../src/usb/usb_web.h and the block format in
// ../src/web_blocks.h.

export const USB_IDS = { vendorId: 0xcafe, productId: 0x4b42 };   // placeholder IDs, see usb_descriptors.c

const REQ_INFO = 0x10, REQ_START = 0x11, REQ_STOP = 0x12;
const INTERFACE = 0, ENDPOINT = 1;
const BLOCK_BYTES = 1024, HEADER_BYTES = 16;
const MAGIC = 0x31574d42;                // "BMW1", little-endian
const TRANSFER_BYTES = 16384;            // 21 ms of stereo
const MAX_LOST_SECONDS = 5;             // the mic stops by itself after 2 s without reads, so a longer gap is a fault
const TRANSFERS = 8;                     // queued at once: 170 ms in which the page may be busy

// Cuts the byte stream into blocks. A transfer can end anywhere in a block.
export class BlockParser {
  #rest = new Uint8Array(0);
  skippedBytes = 0;                      // bytes that were not part of a block

  // Returns the blocks completed by these bytes:
  // { firstFrame, frames, channels, session, samples (Int16Array, interleaved) }
  push(bytes) {
    let data = bytes;
    if (this.#rest.length) {
      data = new Uint8Array(this.#rest.length + bytes.length);
      data.set(this.#rest);
      data.set(bytes, this.#rest.length);
    }
    const view = new DataView(data.buffer, data.byteOffset, data.length);
    const blocks = [];
    let at = 0;
    while (data.length - at >= BLOCK_BYTES) {
      const frames = view.getUint16(at + 8, true), channels = view.getUint8(at + 10);
      if (view.getUint32(at, true) !== MAGIC || HEADER_BYTES + frames * channels * 2 !== BLOCK_BYTES) {
        at++;
        this.skippedBytes++;
        continue;
      }
      const samples = new Int16Array(frames * channels);
      for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(at + HEADER_BYTES + 2 * i, true);
      blocks.push({ firstFrame: view.getUint32(at + 4, true), frames, channels, session: view.getUint8(at + 11), samples });
      at += BLOCK_BYTES;
    }
    this.#rest = data.slice(at);
    return blocks;
  }
}

export class BatMic {
  static get supported() { return typeof navigator !== 'undefined' && 'usb' in navigator; }

  // Opens the browser's device picker. Must be called from a click. Throws a
  // NotFoundError if the user closes the picker.
  static async request() {
    return new BatMic(await navigator.usb.requestDevice({ filters: [USB_IDS] }));
  }

  // The mic the user has already allowed for this site, or null.
  static async known() {
    const found = (await navigator.usb.getDevices())
      .find(d => d.vendorId === USB_IDS.vendorId && d.productId === USB_IDS.productId);
    return found ? new BatMic(found) : null;
  }

  #run = null;                           // the running stream: { session, next, onAudio, onEnd }
  #reading = false;
  #session = Math.floor(Math.random() * 255);
  lostFrames = 0;                        // since start()

  constructor(device) { this.device = device; }

  async open() {
    await this.device.open();
    if (this.device.configuration === null) await this.device.selectConfiguration(1);
    await this.device.claimInterface(INTERFACE);
    const r = await this.device.controlTransferIn(
      { requestType: 'vendor', recipient: 'interface', request: REQ_INFO, value: 0, index: INTERFACE }, 16);
    this.info = {
      version: r.data.getUint8(0),
      maxChannels: r.data.getUint8(1),
      blockBytes: r.data.getUint16(2, true),
      sampleRate: r.data.getUint32(4, true),
      highpassHz: r.data.getUint32(8, true),
    };
    if (this.info.version !== 1 || this.info.blockBytes !== BLOCK_BYTES)
      throw new Error(`Unknown stream version ${this.info.version}`);
  }

  #control(request, value) {
    return this.device.controlTransferOut({ requestType: 'vendor', recipient: 'interface', request, value, index: INTERFACE });
  }

  // Queues reads for as long as the device is open, also between streams: a read that is
  // still waiting when a stream stops gets the first data of the next one.
  async #readLoop() {
    const parser = new BlockParser();
    const read = () => {
      const p = this.device.transferIn(ENDPOINT, TRANSFER_BYTES);
      p.catch(() => {});                 // reported below, in order
      return p;
    };
    this.#reading = true;
    try {
      const queue = Array.from({ length: TRANSFERS }, read);
      for (;;) {
        const r = await queue.shift();
        if (r.status === 'stall') await this.device.clearHalt('in', ENDPOINT);
        queue.push(read());
        if (!r.data) continue;
        for (const b of parser.push(new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength))) {
          const run = this.#run;
          if (b.session !== run?.session) continue;     // left over from an earlier stream
          const lost = (b.firstFrame - run.next) >>> 0;
          if (lost > MAX_LOST_SECONDS * this.info.sampleRate)
            throw new Error(`Frame number ${b.firstFrame} received, expected ${run.next}`);
          run.next = (b.firstFrame + b.frames) >>> 0;
          this.lostFrames += lost;
          run.onAudio(b.samples, b.channels, lost);
        }
      }
    } catch (e) {
      const run = this.#run;
      this.#run = null;
      run?.onEnd(e);
    } finally {
      this.#reading = false;
    }
  }

  // onAudio(samples, channels, lostBefore): interleaved int16 samples, in order.
  // lostBefore is the number of frames missing just before them.
  // onEnd(error): the stream ended without stop(). A DOMException is from the USB
  // connection, usually because the mic was unplugged.
  async start({ channels = 2, onAudio, onEnd = () => {} }) {
    this.#session = this.#session % 255 + 1;                // 1 to 255, different from the last stream's
    this.#run = { session: this.#session, next: 0, onAudio, onEnd };
    this.lostFrames = 0;
    if (!this.#reading) this.#readLoop();
    await this.#control(REQ_START, channels | this.#run.session << 8);
  }

  async stop() {
    if (!this.#run) return;
    this.#run = null;
    await this.#control(REQ_STOP, 0);
  }

  async close() {
    try { await this.stop(); } catch { /* unplugged */ }
    if (this.device.opened) await this.device.close();      // ends the read loop
  }
}

// A WAV file from int16 chunks.
export function wavBlob(chunks, channels, sampleRate) {
  const bytes = chunks.reduce((n, c) => n + c.byteLength, 0);
  const h = new DataView(new ArrayBuffer(44));
  const text = (at, s) => [...s].forEach((c, i) => h.setUint8(at + i, c.charCodeAt(0)));
  text(0, 'RIFF'); h.setUint32(4, 36 + bytes, true); text(8, 'WAVEfmt '); h.setUint32(16, 16, true);
  h.setUint16(20, 1, true); h.setUint16(22, channels, true); h.setUint32(24, sampleRate, true);
  h.setUint32(28, sampleRate * channels * 2, true); h.setUint16(32, channels * 2, true); h.setUint16(34, 16, true);
  text(36, 'data'); h.setUint32(40, bytes, true);
  return new Blob([h, ...chunks], { type: 'audio/wav' });
}
