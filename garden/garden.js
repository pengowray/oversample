// The Garden in a box of the page: a picture of a sound as plants in water. scene.js says
// what is drawn, follow.js what it is worked out from.
//
//   const g = await openGarden(box)
//   g.reset(12.5)          the next sound begins 12.5 s into the recording
//   g.add(part, now)       the next part of the sound, in order (follow.js says what is in it)
//   g.draw(14.2)           the picture of a moment, `g.ready` at most
//   g.dispose()
import {BufferAttribute, GLTFLoader} from './three-0.188.min.js'
import {Garden} from './scene.js'
import {Stage} from './stage.js'

let models
// The models are kept: a box that is opened again needs no second download.
const load = () => models ||= new GLTFLoader().loadAsync(new URL('parts.glb', import.meta.url).href).then(g => models_(g.scene.children), e => { models = null; throw e })

// Each model has its lighter copy's list of triangles in `userData.lite` of its geometry
// (research/salience/lighten_models.mjs).
function models_(nodes) {
  const meshes = o => { const all = []; o.traverse(m => { if (m.isMesh) all.push(m) }); return all }
  const lite = new Map(nodes.filter(o => o.name.endsWith('_lite')).map(o => [o.name.slice(0, -5), meshes(o)]))
  return nodes.filter(o => !o.name.endsWith('_lite')).map(o => { meshes(o).forEach((m, i) => { m.geometry.userData = {lite: lite.get(o.name)?.[i].geometry.index} }); return full(o) })
}

// The positions in the file are whole numbers and the model's size is its node's scale
// (research/salience/pack_models.py). The copies of a model have a place and size of their own.
function full(node) {
  node.traverse(o => {
    if (!o.isMesh) return
    const p = o.geometry.attributes.position, q = new Float32Array(p.count * 3), k = node.scale.x
    for (let i = 0; i < p.count; i++) { q[i * 3] = p.getX(i) * k; q[i * 3 + 1] = p.getY(i) * k; q[i * 3 + 2] = p.getZ(i) * k }
    o.geometry.setAttribute('position', new BufferAttribute(q, 3))
  })
  node.scale.setScalar(1)
  node.updateMatrix()
  return node
}

// `ratio`: as in stage.js.
export async function openGarden(box, ratio) {
  const parts = await load(), stage = new Stage(box, ratio), scene = new Garden(stage, parts)
  await scene.warm()
  let last = 0, shown = null
  return {
    stage, scene,
    reset: (base, slower, same, live) => { shown = null; scene.sound.reset(base, slower, live) },
    add: (part, now) => scene.sound.add(part, now),
    get ready() { return scene.sound.ready },
    // Where the next part has to begin, and the first moment that there is a picture of.
    get end() { return scene.sound.D.base + scene.sound.end / 25 },
    get base() { return scene.sound.D.base },
    // Before this moment the picture lacks sources that have been dropped since.
    get kept() { return scene.sound.kept },
    // False: there is nothing new to draw, or it is too soon. At most 60 pictures a second.
    draw(s, playing = true) {
      const now = performance.now(), gap = now - last
      // `still` also ends the name of a tapped plant, so it is asked for each picture.
      if (gap < stage.quality.gap || stage.still && shown === s) return false
      if (playing) stage.time(gap)
      last = now
      shown = s
      stage.moved = false
      scene.draw(s)
      return true
    },
    // The picture of a moment in a video: drawn each time, with a zoom that is done.
    film(s) { stage.zoomAt = stage.zoomTo; scene.draw(s) },
    dispose() { scene.dispose(); stage.dispose() },
  }
}
