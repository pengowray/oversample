// The same measurements as the app takes, for a recording of this page: what the programs
// garden_dump (oversample-core/examples) and garden_who (birdnet-worker/examples) wrote for
// its sound, given to js/garden/listen.js as the app gives them. And, when there is one, what
// garden_players wrote. `sides`: the second file of garden_dump, for a stereo sound.
// As in js/garden/kit.js, which is a link here that some checkouts don't have.
const KEYS = 107, ROWS = 96

const LEN = 24 * 18 + 18 * 12 + 18 * (2 * 12 + 16), DETAILS = 58, TEXTURES = 2 * 4 * 12, STEPS = 9
export const EACH = 1 + LEN + STEPS * (DETAILS + TEXTURES)

// `beds`, `who`, `players`: the files. `labels`: birdnet-v3-labels.tsv. Returns the end in s.
export function give(listen, beds, who, labels, players, sides) {
  const v = new DataView(beds)
  listen.hears(!!who, !!players)
  if (players) listen.players(0, new Uint8Array(players))
  listen.labels = labels
  let i = 0, k = 0, cols = 0, j = 0
  for (; i < beds.byteLength; k++) {
    const n = v.getUint32(i, true), e = v.getUint32(i + 4, true)
    i += 8
    const take = m => new Uint8Array(beds.slice(i, i += m)), level = take(ROWS * n), keys = take(KEYS * n), starts = new Float32Array(beds.slice(i, i += 20 * e)), wave = new Int16Array(beds.slice(i, i += 640 * n))
    listen.bed(k, n, level, keys, starts, wave, sides && new Uint8Array(sides, j, 96 * n))
    j += 96 * n
    cols += n
  }
  if (!who) return cols / 100
  const w = new Float32Array(who), count = w.length / EACH, last = (count - 1), at = j => w[j * EACH]
  // As the app does: a moment is read from the window that has it among its middle.
  const middle = new Map()
  for (let j = 0; j < count; j++) {
    const m = at(j), heard = w.slice(j * EACH + 1, j * EACH + 1 + LEN)
    listen.window(m, heard)
    for (let s = 0; s < STEPS; s++) {
      const off = Math.abs(s - 4), old = middle.get(m + s)
      if (old && old.off <= off) continue
      middle.set(m + s, {off})
      const p = j * EACH + 1 + LEN + s * (DETAILS + TEXTURES)
      listen.reading(m + s, w.slice(p, p + DETAILS), w.slice(p + DETAILS, p + DETAILS + TEXTURES), m)
    }
  }
  return cols / 100
}
