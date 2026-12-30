// How much the plant of each instrument and kind of sound moves in the Garden, for whole
// recordings. Needs a graphics card, like walk_check.cjs, and takes the same files.
//
//   node motion_check.cjs [folder with ID.bin, ID.f32 and ID.tags] [IDs]
//
// The numbers of a plant are means over the time in which it is heard:
//   moves    how fast its parts go, in plant sizes a second, without trembling. The mean of
//            all parts, then the tenth that moves most
//   trembles what is left: how far a part is from where it is on average in 0.12 s
//   loud     how loud the source is, and its loudest note, 0 to 1
//   starts   how many a second, and how much they stand out
//   loose    seeds in the air
//   size     of the plant, of 1 when it has all of the attention
const {chromium} = require('playwright'), fs = require('fs'), path = require('path'), os = require('os')
const root = path.join(__dirname, '../..'), dir = process.argv[2] || path.join(os.homedir(), '.cache/oversample-research/salience/who')
const ids = process.argv.length > 3 ? process.argv.slice(3) : fs.readdirSync(dir).filter(f => f.endsWith('.bin')).map(f => f.slice(0, -4)).sort()
const PAGE = `<!doctype html><meta charset=utf8><link rel=stylesheet href=/css/garden.css><div class="pip-box large"><div class=pip-garden><div id=box style="width:480px;height:320px"></div></div></div>
<script type=module>
import {openBox} from '/js/garden/app.js'
import {give} from '/research/salience/viewer/heard.js'
const get = async u => { const r = await fetch(u); return r.ok ? r.arrayBuffer() : null }, box = await openBox(document.getElementById('box')), labels = await (await fetch('/birdnet-v3-labels.tsv')).text()
import {Copies} from '/js/garden/kit.js'
box.g.stage.time = () => {}; box.g.stage.level = 0
// The places of the parts of the plant that is drawn now: foot, tip and side of each.
// They are from the plant's foot, so that a plant that goes to another place doesn't count.
let parts = null, root = null
const raw = Copies.prototype.raw, P = box.g.scene.plants, draw = P.draw
Copies.prototype.raw = function (...m) { if (parts) { let l = parts.get(this); if (!l) parts.set(this, l = []); const x = m[9] - root.x, y = m[10] - root.foot, z = m[11] - root.z; l.push(x, y, z, x + m[3], y + m[4], z + m[5], x + m[0], y + m[1], z + m[2]) } return raw.apply(this, m) }
let seen = null
const loose = new Set([box.g.scene.kit.seed])
P.draw = function (b, s, now, here, ...more) {
  parts = new Map(); root = b
  draw.call(this, b, s, now, here, ...more)
  let top = 0
  for (let k = 0; k < 107; k++) top = Math.max(top, b.K[k * b.S + now])
  seen.set(b, {parts, here, size: this.size / b.size, loud: b.loudNow, top, unit: b.size})
  parts = null
}
window.walk = async id => {
  const [beds, who, tags, notes] = await Promise.all(['bin', 'f32', 'tags', 'notes'].map(x => get('/sounds/' + id + '.' + x))), v = new DataView(beds)
  let cols = 0
  for (let i = 0; i < beds.byteLength;) { const k = v.getUint32(i, true); i += 8 + (96 + 107 + 640) * k + 20 * v.getUint32(i + 4, true); cols += k }
  const end = Math.min(60, cols / 100), all = {}, last = []
  box.sound(cols / 100, 1); box.at(1)
  give(box.listen, beds, who, labels, tags)
  if (notes) box.notes(0, cols / 100, new Float32Array(notes))
  for (let t = 2, n = 0; t < end - .5; t += .04, n++) {
    seen = new Map()
    for (let i = 0; i < 400 && box.g.ready < t; i++) { box.at(t); box.frame(t, false) }
    seen.clear()
    box.g.film(t)
    last.push(seen)
    if (last.length > 4) last.shift()
    if (last.length === 4) for (const [b, q] of last[2]) {
      const Q = last.map(m => m.get(b))
      if (Q.some(x => !x || x.here < .5)) continue
      const name = b.s.player || b.s.name || b.s.group || 'no name', A = all[name] ||= {n: 0, moves: 0, most: 0, trembles: 0, loud: 0, top: 0, size: 0, starts: 0, sal: 0, loose: 0}, far = []
      let shake = 0
      for (const [kit, l] of q.parts) {
        const [a, b_, c, d] = Q.map(x => x.parts.get(kit))
        if ([a, b_, d].some(x => x?.length !== l.length)) continue
        for (let i = 0; i < l.length; i += 3) {
          let m = 0, w = 0
          for (let k = 0; k < 3; k++) { const j = i + k; m += ((d[j] - a[j]) / 3) ** 2; w += (c[j] - (b_[j] + c[j] + d[j]) / 3) ** 2 }
          far.push(Math.sqrt(m) / .04 / q.unit); shake += Math.sqrt(w) / q.unit
        }
      }
      if (!far.length) continue
      far.sort((a, b) => a - b)
      A.n++; A.loose += [...q.parts].reduce((a, [k, l]) => a + (loose.has(k) ? l.length / 9 : 0), 0); A.moves += far.reduce((a, v) => a + v, 0) / far.length; const top = far.slice(Math.floor(far.length * .9)); A.most += top.reduce((a, v) => a + v, 0) / top.length; A.trembles += shake / far.length
      A.loud += q.loud; A.top += q.top; A.size += q.size
      const s = t - .04 - box.g.scene.sound.D.base
      for (const [at, sal, e] of b.hits) if (!e.soft && at <= s && at > s - .04) { A.starts++; A.sal += sal }
    }
    if (n % 25 === 0) await new Promise(requestAnimationFrame)
  }
  return all
}
</script>`
const TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.glb': 'model/gltf-binary'}

;(async () => {
  const browser = await chromium.launch({args: ['--use-angle=gl-egl', '--enable-gpu', '--ignore-gpu-blocklist']}), page = await browser.newPage()
  await page.route('**/*', async route => {
    const url = decodeURIComponent(new URL(route.request().url()).pathname)
    if (url === '/') return route.fulfill({contentType: 'text/html', body: PAGE})
    const file = url.startsWith('/sounds/') ? path.join(dir, url.slice(8)) : url.endsWith('birdnet-v3-labels.tsv') ? path.join(root, 'research/birdnet-v3-bench/birdnet-v3-labels.tsv') : path.join(root, url)
    return fs.existsSync(file) ? route.fulfill({contentType: TYPES[path.extname(file)] || 'application/octet-stream', body: fs.readFileSync(file)}) : route.fulfill({status: 404})
  })
  page.on('pageerror', e => console.log('page:', e.message))
  await page.goto('http://localhost/')
  await page.waitForFunction(() => window.walk)
  const sum = {}
  for (const id of ids) {
    const all = await page.evaluate(id => window.walk(id), id)
    for (const k in all) { const S = sum[k] ||= {}; for (const q in all[k]) S[q] = (S[q] || 0) + all[k][q] }
  }
  await browser.close()
  console.log('plant             s   moves  most  trembles  loud  note  starts/s  each  loose  size')
  for (const [k, S] of Object.entries(sum).filter(([, S]) => S.n > 100).sort((a, b) => b[1].most / b[1].n - a[1].most / a[1].n)) {
    const m = q => (S[q] / S.n).toFixed(2).padStart(6)
    console.log(k.slice(0, 14).padEnd(14), String(Math.round(S.n / 25)).padStart(4), m('moves'), m('most'), '  ' + (S.trembles / S.n).toFixed(3).padStart(6), m('loud'), m('top'), '  ' + (S.starts / S.n * 25).toFixed(2).padStart(6), (S.sal / Math.max(1, S.starts)).toFixed(2).padStart(6), (S.loose / S.n).toFixed(0).padStart(5), m('size'))
  }
})()
