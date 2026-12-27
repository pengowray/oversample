// The Garden in a box of the page: a picture of a sound as plants in water. scene.js says
// what is drawn, follow.js what it is worked out from.
//
//   const g = await openGarden(box)
//   g.reset(12.5)          the next sound begins 12.5 s into the recording
//   g.add(part, now)       the next part of the sound, in order (follow.js says what is in it)
//   g.draw(14.2)           the picture of a moment, `g.ready` at most
//   g.dispose()
import {GLTFLoader} from './three-0.188.min.js'
import {Garden} from './scene.js'
import {Stage} from './stage.js'

let models
// The models are kept: a box that is opened again needs no second download.
const load = () => models ||= new GLTFLoader().loadAsync(new URL('parts.glb', import.meta.url).href).then(g => g.scene.children, e => { models = null; throw e })

export async function openGarden(box) {
  const parts = await load(), stage = new Stage(box), scene = new Garden(stage, parts)
  let last = 0, shown = null
  return {
    stage, scene,
    reset: (base, slower, same) => { shown = null; scene.reset(base, slower, same) },
    add: (part, now) => scene.add(part, now),
    get ready() { return scene.ready },
    // Where the next part has to begin, and the first moment that there is a picture of.
    get end() { return scene.D.base + scene.end / 25 },
    get base() { return scene.D.base },
    // False: there is nothing new to draw, or it is too soon. At most 60 pictures a second.
    draw(s, playing = true) {
      const now = performance.now(), gap = now - last
      if (gap < 14 || shown === s && stage.still) return false
      if (playing) stage.time(gap)
      last = now
      shown = s
      stage.moved = false
      scene.draw(s)
      return true
    },
    dispose() { scene.dispose(); stage.dispose() },
  }
}
