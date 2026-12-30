// Draws the Garden for whole recordings, a picture every 0.2 s, and prints an error if there is
// one, or else which plants there were. Needs a graphics card.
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
window.walk = async id => {
  const [beds, who, tags, notes] = await Promise.all(['bin', 'f32', 'tags', 'notes'].map(x => get('/sounds/' + id + '.' + x))), v = new DataView(beds)
  let cols = 0, n = 0
  for (let i = 0; i < beds.byteLength;) { const k = v.getUint32(i, true); i += 8 + (96 + 107 + 640) * k + 20 * v.getUint32(i + 4, true); cols += k }
  const end = cols / 100, plants = new Set()
  box.sound(end, 1); box.at(1)
  give(box.listen, beds, who, labels, tags)
  if (notes) box.notes(0, end, new Float32Array(notes))
  for (let t = 1; t < end - .5; t += .2, n++) { box.at(t); box.frame(t, false); for (const b of box.g.scene.all) plants.add(b.s.name || 'no name'); if (n % 5 === 0) await new Promise(requestAnimationFrame) }
  return n + ' pictures: ' + [...plants].join(', ')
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
  for (const id of ids) {
    const said = await page.evaluate(id => window.walk(id).catch(e => 'ERROR ' + e.stack.split('\n').slice(0, 3).join(' | ')), id)
    wrong += said.startsWith('ERROR')
    console.log(id.padEnd(12), said)
  }
  await browser.close()
  console.log(`${ids.length} recordings, ${wrong} with an error`)
  process.exit(wrong ? 1 : 0)
})()
