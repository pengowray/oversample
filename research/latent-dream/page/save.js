// Files to save: a WAV of samples, and a zip around it for websites that do not
// save WAV files.
(function (root) {
  const text = s => new TextEncoder().encode(s);
  // 16-bit WAV with the loudest sample at -1 dB, and a comment that a player or an
  // editor can show.
  function wav(x, rate, comment) {
    let peak = 1e-9;
    for (const v of x) peak = Math.max(peak, Math.abs(v));
    const c = text(comment), pad = c.length + 1 + ((c.length + 1) & 1), info = 20 + pad, n = x.length * 2, b = new Uint8Array(44 + n + info), d = new DataView(b.buffer);
    const put = (p, s) => b.set(text(s), p), g = 0.89 * 32767 / peak;
    put(0, 'RIFF'); d.setUint32(4, b.length - 8, true); put(8, 'WAVEfmt '); d.setUint32(16, 16, true);
    d.setUint16(20, 1, true); d.setUint16(22, 1, true); d.setUint32(24, rate, true); d.setUint32(28, rate * 2, true);
    d.setUint16(32, 2, true); d.setUint16(34, 16, true); put(36, 'data'); d.setUint32(40, n, true);
    for (let i = 0; i < x.length; i++) d.setInt16(44 + i * 2, Math.round(x[i] * g), true);
    const at = 44 + n;
    put(at, 'LIST'); d.setUint32(at + 4, info - 8, true); put(at + 8, 'INFOICMT'); d.setUint32(at + 16, c.length + 1, true); b.set(c, at + 20);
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
  root.Save = { wav, zip };
})(typeof module === 'object' ? module.exports : globalThis);
