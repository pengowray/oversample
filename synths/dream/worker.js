// Makes the unchanged song of one species as a WAV file, for the preview and Load in the
// app's Recordings library. A classic worker; one job for each.
//
//   in   {row, name, latin}: the row of the song, from names.bin, and the library's names of the
//        species (name: the English one, or empty)
//   out  {wav: ArrayBuffer, fileName} or {error: "text"}
//
// The file: 3 s and the echo after them, 32 kHz, mono, 16 bit, the peak at -1 dB, with
// metadata that says what it is (save.js). It has the same bytes as the file that the page
// (index.html) sends for a song that was not changed.
importScripts('synth.js?v=3a5c3b88', 'noise.js?v=99b4610a', 'save.js?v=37d062aa', 'songs.js?v=2aaf43c3');
onmessage = async ({ data: { row, name, latin } }) => {
  try {
    const { n, labels, z, v3 } = await Songs.songs();
    if (!(row >= 0 && row < n)) throw Error(`no song in row ${row}`);
    const [ownLatin, ownName] = (await Songs.labels(labels))[row], settings = Array.from(new Int8Array(z.buffer, row * Synth.SIZE, Synth.SIZE), v => v * (4.5 / 127));
    const tail = new Float32Array(Synth.WIN), wave = Synth(Synth.unpack(NOISE)).play(settings, tail);
    const { file, data } = Save.song(wave, tail, { z: settings, row, name: name || (latin ? latin : ownName), latin: latin || ownLatin, sure: v3[row] });
    postMessage({ wav: data.buffer, fileName: file }, [data.buffer]);
  } catch (e) {
    postMessage({ error: e.message });
  }
};
