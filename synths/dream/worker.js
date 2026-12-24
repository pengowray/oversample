// Makes the unchanged song of one species as a WAV file, for the preview and Load in the
// app's Recordings library. A classic worker; one job for each.
//
//   in   {row}: the row of the song, from names.bin
//   out  {wav: ArrayBuffer} or {error: "text"}
//
// The file: 3 s and the echo after them, 32 kHz, mono, 16 bit, the peak at -1 dB, with a
// comment that says what it is. It has the same bytes as the file that the page
// (index.html) sends for a song that was not changed.
importScripts('synth.js?v=7d331fa9', 'noise.js?v=99b4610a', 'save.js?v=26c32dc3', 'songs.js?v=2aaf43c3');
onmessage = async ({ data: { row } }) => {
  try {
    const { n, labels, z, v3 } = await Songs.songs();
    if (!(row >= 0 && row < n)) throw Error(`no song in row ${row}`);
    const [latin, name] = (await Songs.labels(labels))[row], settings = Array.from(new Int8Array(z.buffer, row * Synth.SIZE, Synth.SIZE), v => v * (4.5 / 127));
    const tail = new Float32Array(Synth.WIN), wave = Synth(Synth.unpack(NOISE)).play(settings, tail);
    const wav = Save.wav(Save.whole(wave, tail), Synth.RATE, Save.about(name, latin, v3[row])).buffer;
    postMessage({ wav }, [wav]);
  } catch (e) {
    postMessage({ error: e.message });
  }
};
