// Files to save: a WAV of samples, and a zip around it for websites that do not
// save WAV files. The app's worker (app/worker.js) uses this file too.
(function (root) {
  const text = s => new TextEncoder().encode(s);
  // 16-bit WAV with the loudest sample at -1 dB, a comment that a player or an editor can
  // show, and GUANO metadata.
  function wav(x, rate, comment, guano) {
    let peak = 1e-9;
    for (const v of x) peak = Math.max(peak, Math.abs(v));
    const c = text(comment), g = text(guano), pad = c.length + 1 + ((c.length + 1) & 1), info = 20 + pad, n = x.length * 2, b = new Uint8Array(44 + n + info + 8 + g.length + (g.length & 1)), d = new DataView(b.buffer);
    const put = (p, s) => b.set(text(s), p), gain = 0.89 * 32767 / peak;
    put(0, 'RIFF'); d.setUint32(4, b.length - 8, true); put(8, 'WAVEfmt '); d.setUint32(16, 16, true);
    d.setUint16(20, 1, true); d.setUint16(22, 1, true); d.setUint32(24, rate, true); d.setUint32(28, rate * 2, true);
    d.setUint16(32, 2, true); d.setUint16(34, 16, true); put(36, 'data'); d.setUint32(40, n, true);
    for (let i = 0; i < x.length; i++) d.setInt16(44 + i * 2, Math.round(x[i] * gain), true);
    const at = 44 + n, end = at + info;
    put(at, 'LIST'); d.setUint32(at + 4, info - 8, true); put(at + 8, 'INFOICMT'); d.setUint32(at + 16, c.length + 1, true); b.set(c, at + 20);
    put(end, 'guan'); d.setUint32(end + 4, g.length, true); b.set(g, end + 8);
    return b;
  }
  // A zip with one file, which is not compressed.
  function zip(name, data) {
    let crc = -1;
    for (const v of data) { crc ^= v; for (let k = 0; k < 8; k++) crc = crc >>> 1 ^ (crc & 1 ? 0xedb88320 : 0); }
    crc = ~crc >>> 0;
    const f = text(name), t = new Date(), time = t.getHours() << 11 | t.getMinutes() << 5 | t.getSeconds() >> 1, day = t.getFullYear() - 1980 << 9 | t.getMonth() + 1 << 5 | t.getDate();
    const start = 30 + f.length + data.length, b = new Uint8Array(start + 46 + f.length + 22), d = new DataView(b.buffer);
    // The same fields are in the file's own header and in the list at the end.
    const about = p => { d.setUint16(p, 20, true); d.setUint16(p + 2, 0x800, true); d.setUint16(p + 6, time, true); d.setUint16(p + 8, day, true); d.setUint32(p + 10, crc, true); d.setUint32(p + 14, data.length, true); d.setUint32(p + 18, data.length, true); d.setUint16(p + 22, f.length, true); };
    d.setUint32(0, 0x04034b50, true); about(4); b.set(f, 30); b.set(data, 30 + f.length);
    d.setUint32(start, 0x02014b50, true); d.setUint16(start + 4, 20, true); about(start + 6); b.set(f, start + 46);
    const end = start + 46 + f.length;
    d.setUint32(end, 0x06054b50, true); d.setUint16(end + 8, 1, true); d.setUint16(end + 10, 1, true); d.setUint32(end + 12, 46 + f.length, true); d.setUint32(end + 16, start, true);
    return b;
  }
  // The 3 s and the echo after them, up to where it stays under 1/1000 of the peak.
  function whole(wave, tail) {
    const loud = wave.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    let n = tail.length;
    while (n > 0 && Math.abs(tail[n - 1]) < loud / 1000) n--;
    const x = new Float32Array(wave.length + n);
    x.set(wave);
    x.set(tail.subarray(0, n), wave.length);
    return x;
  }
  // build_app.py puts a hash of the synthesizer (synth.js and its noise) here.
  const BUILD = 'dc2e454f';
  // The file of a song: {file, data}. z: its settings. What else is known about it:
  //   an unchanged song of a species: row, name, latin, and sure, the score of BirdNET+ V3.0 in percent
  //   a place in the latent space: place, its name
  //   a changed or blended song: from ("Blue Jay with 50% Snowy Owl"), and called, the names in it
  // The species is only in Oversample|Synth|Imitates, and in the settings of a changed song. It is
  // not in a Species field, the comment or the note, and a scientific name is not in the file name
  // either: a program that collects recordings by species must not take this sound for one.
  function song(wave, tail, { z, row, name, latin, sure, place, from, called }) {
    const x = whole(wave, tail), v = new URLSearchParams(root.location ? root.location.search : '').get('v') || undefined;
    const settings = { synth: 'birdnet-dream', synth_version: Synth.VERSION, synth_build: BUILD || undefined, oversample_version: v, song: row, birdnet_v3_percent: sure, latent_place: place, changed_from: from, settings: z };
    const guano = [
      'GUANO|Version:1.0', `Samplerate:${Synth.RATE}`, `Length:${(x.length / Synth.RATE).toFixed(6)}`,
      'Note:Synthetic sound (not a recording).',
      'Oversample|Synth|Name:BirdNET dream',
      ...(row === undefined ? [] : [`Oversample|Synth|Imitates:${latin && latin !== name ? `${name} (${latin})` : name}`]),
      `Oversample|Synth|Settings:${JSON.stringify(settings)}`,
    ].join('\n');
    // Two different songs never have the same name: the app selects an open file of that name.
    const code = () => hash(text(z.map(k => k.toFixed(3)).join())).toString(36).slice(-5);
    const what = place ? [`${place} (latent place)`, ''] : row === undefined ? [called, ` changed ${code()}`] : [latin && latin !== name ? name : '', ` ${row}`];
    const file = `${what[0] ? what[0] + ', ' : ''}BirdNET dream${what[1]} (synthetic)`.replace(/[\\/:*?"<>|]/g, '') + '.wav';
    return { file, data: wav(x, Synth.RATE, 'Synthetic sound (not a recording), made by BirdNET dream.', guano) };
  }
  // FNV-1a, 32 bit, of bytes.
  const hash = b => { let h = 0x811c9dc5; for (const v of b) h = Math.imul(h ^ v, 0x01000193); return h >>> 0; };
  root.Save = { zip, song, hash, BUILD };
})(typeof module === 'object' ? module.exports : globalThis);
