// Finds the beats of music with aubio (vendor/aubiojs-0.2.1.js, 0.2 MB), which is
// loaded when it is first needed. src/beats.rs gives it the sound.
//
//   oversampleBeats.load()        a promise: the finder can be used
//   oversampleBeats.start(rate)   a new sound. Gives a finder:
//     finder.hear(samples)        the next samples. Gives the times of the beats in
//                                 them, in seconds from the finder's first sample
//     finder.end()                frees its memory
(function () {
  const SRC = 'aubiojs-0.2.1.js';
  // aubio's own steps: 12 ms at 44.1 kHz, with a window of two.
  const HOP = 512;
  let loading = null, lib = null;

  function load() {
    loading ||= new Promise((resolve, reject) => {
      const s = document.createElement('script');
      s.src = SRC; s.async = true;
      s.onload = () => resolve(window.aubio());
      s.onerror = () => reject(new Error(SRC + ' is missing or blocked'));
      document.head.appendChild(s);
    }).then((l) => { lib = l; }, (e) => { loading = null; throw e; });
    return loading;
  }

  function start(rate) {
    const tempo = new lib.Tempo(2 * HOP, HOP, rate);
    let at = 0, rest = new Float32Array(0);
    return {
      hear(samples) {
        const x = new Float32Array(rest.length + samples.length), beats = []; x.set(rest); x.set(samples, rest.length);
        let i = 0;
        for (; i + HOP <= x.length; i += HOP, at += HOP) {
          // How far into this step the beat is, 0 for none.
          const part = tempo.do(x.subarray(i, i + HOP));
          if (part) beats.push((at + part * HOP) / rate);
        }
        rest = x.slice(i);
        return Float64Array.from(beats);
      },
      end() { tempo.delete(); },
    };
  }

  window.oversampleBeats = { load, start };
})();
