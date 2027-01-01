// Adds lighter copies of the models to js/garden/parts.glb, for the quality levels of phones
// (js/garden/stage.js). Run it after pack_models.py, which writes the file without them:
//
//   npm install --no-save meshoptimizer
//   node research/salience/lighten_models.mjs [-v]     -v: each model's triangles and error
//
// A lighter copy has the points of its model and only a list of triangles of its own, so it
// takes little room. Its node has the model's name and "_lite". Its surface is at most ERROR
// of the model's size away from the model's.
import fs from 'node:fs'
import {MeshoptSimplifier} from 'meshoptimizer'

const ERROR = .02
// How much a change of the colour or of the way that the surface faces counts.
const LOOKS = .3
// How much of its surface a model keeps at least.
const KEEPS = .9
const FILE = new URL('../../js/garden/parts.glb', import.meta.url)
const READ = {5120: ['readInt8', 1, 127], 5121: ['readUInt8', 1, 255], 5122: ['readInt16LE', 2, 32767], 5123: ['readUInt16LE', 2], 5125: ['readUInt32LE', 4]}

await MeshoptSimplifier.ready
const file = fs.readFileSync(FILE), size = file.readUInt32LE(12), g = JSON.parse(file.subarray(20, 20 + size))
let data = file.subarray(28 + size)
if (g.nodes.some(n => n.name.endsWith('_lite'))) throw Error('parts.glb has the lighter copies already: run pack_models.py first')
// `wide`: how many numbers of each point are wanted.
const read = (i, wide) => {
  const a = g.accessors[i], v = g.bufferViews[a.bufferView], [f, bytes, one] = READ[a.componentType], step = v.byteStride || bytes * wide, out = []
  for (let k = 0; k < a.count; k++) for (let c = 0; c < wide; c++) { const x = data[f]((v.byteOffset || 0) + (a.byteOffset || 0) + k * step + c * bytes); out.push(a.normalized ? x / one : x) }
  return out
}
const area = (p, list) => {
  let sum = 0
  for (let i = 0; i < list.length; i += 3) {
    const [a, b, c] = [0, 1, 2].map(k => list[i + k] * 3), [x, y, z] = [0, 1, 2].map(k => p[b + k] - p[a + k]), [u, v, w] = [0, 1, 2].map(k => p[c + k] - p[a + k])
    sum += Math.hypot(y * w - z * v, z * u - x * w, x * v - y * u) / 2
  }
  return sum
}
const more = []
let all = 0, left = 0, at = data.length
for (const node of [...g.nodes]) {
  const mesh = g.meshes[node.mesh]
  const primitives = mesh.primitives.map(p => {
    const A = p.attributes, points = Float32Array.from(read(A.POSITION, 3)), faces = read(A.NORMAL, 3), dyes = read(A.COLOR_0, 3), n = points.length / 3
    const looks = Float32Array.from({length: n * 6}, (_, i) => { const k = Math.floor(i / 6) * 3, c = i % 6; return c < 3 ? faces[k + c] : dyes[k + c - 3] })
    const full = Uint32Array.from(read(p.indices, 1))
    // The models have hard edges nearly everywhere: without `Permissive` they stay as they are.
    const lighter = error => MeshoptSimplifier.simplifyWithAttributes(full, points, 3, looks, 6, Array(6).fill(LOOKS), null, 0, error, ['Permissive'])[0]
    let error = ERROR, less = lighter(error)
    // Flat and small pieces, such as the pools of the hot springs, can go without an error.
    while (area(points, less) < KEEPS * area(points, full)) less = (error /= 2) > 1e-4 ? lighter(error) : full
    all += full.length / 3; left += less.length / 3
    if (process.argv.includes('-v')) console.log(node.name, full.length / 3, less.length / 3, error)
    const raw = Buffer.from(Uint16Array.from(less).buffer)
    if (n > 65535) throw Error(`${node.name} has too many points`)
    g.bufferViews.push({buffer: 0, byteOffset: at, byteLength: raw.length, target: 34963})
    const pad = Buffer.alloc(-raw.length & 3)
    more.push(raw, pad); at += raw.length + pad.length
    g.accessors.push({bufferView: g.bufferViews.length - 1, componentType: 5123, count: less.length, type: 'SCALAR'})
    return {...p, indices: g.accessors.length - 1}
  })
  g.meshes.push({...mesh, name: `${mesh.name}_lite`, primitives})
  g.scenes[0].nodes.push(g.nodes.length)
  g.nodes.push({...node, name: `${node.name}_lite`, mesh: g.meshes.length - 1})
}
data = Buffer.concat([data, ...more])
g.buffers[0].byteLength = data.length
let head = Buffer.from(JSON.stringify(g))
head = Buffer.concat([head, Buffer.alloc(-head.length & 3, ' ')])
const part = (length, kind) => { const b = Buffer.alloc(8); b.writeUInt32LE(length, 0); b.write(kind, 4, 'latin1'); return b }
const top = Buffer.alloc(12)
top.write('glTF'); top.writeUInt32LE(2, 4); top.writeUInt32LE(28 + head.length + data.length, 8)
fs.writeFileSync(FILE, Buffer.concat([top, part(head.length, 'JSON'), head, part(data.length, 'BIN\0'), data]))
console.log(`${all} triangles, ${left} in the lighter copies, ${(file.length / 1e6).toFixed(2)} MB before, ${((28 + head.length + data.length) / 1e6).toFixed(2)} MB now`)
