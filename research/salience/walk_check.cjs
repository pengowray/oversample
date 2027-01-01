// Draws the Garden for whole recordings, a picture every 0.2 s, and prints an error if there is
// one, or else which plants there were. After each recording it goes back through it, 3 s at a
// time: there must be all the plants that were there the first time and that a jump to the moment
// gives too. (One of the two alone can have a plant more: how loud a sound is depends on what was
// heard before.) At the end it draws the first recording again: one Garden draws all recordings,
// and nothing may stay from the one before.
// Needs a graphics card.
//
//   node walk_check.cjs [folder with ID.bin, ID.f32 and ID.tags] [IDs]
//
// research/salience/README.md says how to make the files. The page and its files are given to
// the browser from here, without a server.
const {chromium} = require('playwright'), fs = require('fs'), path = require('path'), os = require('os')
const root = path.join(__dirname, '../..'), dir = process.argv[2] || path.join(os.homedir(), '.cache/oversample-research/salience/who')
const ids = process.argv.length > 3 ? process.argv.slice(3) : fs.readdirSync(dir).filter(f => f.endsWith('.bin')).map(f => f.slice(0, -4)).sort()
const PAGE = `<!doctype html><meta charset=utf8><link rel=stylesheet href=/css/garden.css><div class="pip-box large"><div class=pip-garden><div id=box style="width:480px;height:320px"></div></div></div>
<script type=module>
import {openBox} from '/js/garden/app.js'
import {give} from '/research/salience/viewer/heard.js'
const get = async u => { const r = await fetch(u); return r.ok ? r.arrayBuffer() : null }, box = await openBox(document.getElementById('box')), labels = await (await fetch('/birdnet-v3-labels.tsv')).text()
// So that a picture depends only on its moment.
box.g.stage.time = () => {}; box.g.stage.level = 0
const small = document.createElement('canvas'), pen = small.getContext('2d', {willReadFrequently: true})
small.width = 480; small.height = 320
const was = {}
function differs(t) {
  for (let i = 0; i < 400 && box.g.ready < t; i++) { box.at(t); box.frame(t, false) }
  box.g.film(t)
  pen.drawImage(box.g.stage.r.domElement, 0, 0, 480, 320)
  const now = pen.getImageData(0, 0, 480, 320).data, old = was[t] ||= now
  return now.reduce((sum, v, i) => sum + Math.abs(v - old[i]), 0) / now.length
}
// With \`short\`, how much pictures of the first seconds differ from the first time, 0 to 255.
window.walk = async (id, short) => {
  const [beds, who, tags, notes, sides] = await Promise.all(['bin', 'f32', 'tags', 'notes', 'side'].map(x => get('/sounds/' + id + '.' + x))), v = new DataView(beds)
  let cols = 0, n = 0
  for (let i = 0; i < beds.byteLength;) { const k = v.getUint32(i, true); i += 8 + (96 + 107 + 640) * k + 20 * v.getUint32(i + 4, true); cols += k }
  const end = cols / 100, plants = new Set()
  box.sound(end, 1); box.at(1)
  give(box.listen, beds, who, labels, tags, sides)
  if (notes) box.notes(0, end, new Float32Array(notes))
  if (short) { const all = []; for (let t = 2; t < Math.min(end - .5, 16); t += 2) all.push(differs(t)); return all }
  // The sources that are heard at a moment and have a plant.
  const sound = box.g.scene.sound, heard = (t, from = t) => sound.all.filter(b => [from, t].every(t => b.s.here[Math.floor((t - sound.D.base) * 25)] > 127)).map(b => b.s.id), stops = [], jumps = [], lost = []
  for (let t = 1; t < end - .5; t += .2, n++) {
    box.at(t); box.frame(t, false)
    for (const b of sound.all) plants.add(b.s.name || 'no name')
    // Not those that came in just now: a frame earlier they are not there.
    if (n % 15 === 0) stops.push([t, heard(t, t - .2)])
    if (n % 5 === 0) await new Promise(requestAnimationFrame)
  }
  // The app gives the sound again that the script has forgotten.
  const until = t => { give(box.listen, beds, who, labels, tags, sides); for (let i = 0; i < 400 && (i < 1 || box.g.ready < t); i++) { box.at(t); box.frame(t, false) } return heard(t) }
  for (const [t, first] of stops.reverse()) {
    // It starts over a little after the last step back.
    box.at(t); await new Promise(done => setTimeout(done, 200)); box.at(t)
    jumps.push([t, first, until(t)])
  }
  for (const [t, first, was] of jumps) {
    box.begin(t)
    const gone = until(t).filter(id => first.includes(id) && !was.includes(id))
    if (gone.length) lost.push(t.toFixed(1) + ' s without ' + gone.map(id => box.listen.sources.find(q => q.id === id)?.name || 'no name').join(' and '))
  }
  return (lost.length ? 'ERROR after going back: ' + lost.join(', ') + '. ' : '') + n + ' pictures: ' + [...plants].join(', ')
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
  let wrong = 0
  const first = () => page.evaluate(id => window.walk(id, true), ids[0])
  await first()
  for (const id of ids) {
    const said = await page.evaluate(id => window.walk(id).catch(e => 'ERROR ' + e.stack.split('\n').slice(0, 3).join(' | ')), id)
    wrong += said.startsWith('ERROR')
    console.log(id.padEnd(12), said)
  }
  // A graphics card can draw a few pixels in another way.
  const again = await first(), same = Math.max(...again) < .005
  console.log(same ? `${ids[0]} has the same pictures after the others` : `ERROR ${ids[0]} has other pictures after the others: ${again.map(v => v.toFixed(3)).join(' ')}`)
  await browser.close()
  console.log(`${ids.length} recordings, ${wrong} with an error`)
  process.exit(wrong || !same ? 1 : 0)
})()
