// Reads the data files that build_app.py makes for the app: for worker.js, and for
// load.js in the page. Addresses are relative to the script or page that runs this.
(function (root) {
  // The labels of BirdNET+ V3.0, which the app has beside index.html. A song's row is
  // the row of its label.
  const LABELS = '../../birdnet-v3-labels.tsv?v=3732e20e';

  // fresh: past the browser's cache. got: called with the bytes so far.
  async function get(file, { fresh = false, got = () => {} } = {}) {
    let r = await fetch(file, fresh ? { cache: 'reload' } : {});
    if (!r.ok) r = await fetch(file, { cache: 'reload' }); // the browser may have kept an old error
    if (!r.ok) throw Error(`HTTP ${r.status} for ${file.split('/').pop().split('?')[0]}`);
    if (!r.body) return r.arrayBuffer();
    const parts = [], reader = r.body.getReader();
    let n = 0;
    for (let p; !(p = await reader.read()).done;) { parts.push(p.value); n += p.value.length; got(n); }
    const all = new Uint8Array(n);
    n = 0;
    for (const p of parts) { all.set(p, n); n += p.length; }
    return all.buffer;
  }

  const starts = (buffer, magic) => buffer.byteLength >= 12 && String.fromCharCode(...new Uint8Array(buffer, 0, 4)) === magic;

  // songs.bin, little endian: "DRS1", u32 number of songs n, u32 hash of the label file
  // (Save.hash), then n x 80 settings as i8 in steps of 4.5/127, then n x u8, how sure
  // BirdNET+ V3.0 is of each song in percent.
  async function songs(options) {
    const b = await get('songs.bin?v=b6d27746', options);
    if (!starts(b, 'DRS1')) throw Error('songs.bin is not a song file');
    const [n, labels] = new Uint32Array(b.slice(4, 12));
    if (b.byteLength !== 12 + n * 81) throw Error('songs.bin has the wrong length');
    return { n, labels, z: new Uint8Array(b.slice(12, 12 + n * 80)), v3: new Uint8Array(b.slice(12 + n * 80)) };
  }

  // [scientific name, English name] of each row. hash: that of the file the songs were
  // made for, or a promise of it. With other labels the songs would have the names of
  // other species.
  async function labels(hash, options) {
    let b = await get(LABELS, options);
    hash = await hash;
    if (Save.hash(new Uint8Array(b)) !== hash) b = await get(LABELS, { ...options, fresh: true });
    if (Save.hash(new Uint8Array(b)) !== hash) throw Error('birdnet-v3-labels.tsv is not the list that the songs were made for');
    return new TextDecoder().decode(b).trimEnd().split('\n').map(line => line.split('\t').slice(1, 3));
  }

  // page.bin: "DRX1", u32 length of a JSON text, u32 0, the text, then the bytes of its
  // `parts`, [place, length] each. Gives what the text has, with the bytes of each part put
  // in its place ("net.mean").
  async function page(options) {
    const b = await get('page.bin?v=3a79fa43', options);
    if (!starts(b, 'DRX1')) throw Error('page.bin is not a data file of this page');
    let at = 12 + new Uint32Array(b.slice(4, 8))[0];
    const { parts, ...out } = JSON.parse(new TextDecoder().decode(new Uint8Array(b, 12, at - 12)));
    for (const [place, length] of parts) {
      const keys = place.split('.'), last = keys.pop();
      keys.reduce((o, k) => o[k], out)[last] = new Uint8Array(b.slice(at, at + length));
      at += length;
    }
    if (at !== b.byteLength) throw Error('page.bin has the wrong length');
    return out;
  }
  root.Songs = { songs, labels, page };
})(globalThis);
