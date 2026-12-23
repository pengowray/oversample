// Pictures of the drawings, and a check of each one's size.
//   node shot.mjs <out.png> [query for sheet.html] [page width] [device pixel ratio]
//   node shot.mjs --sizes
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
const root = fileURLToPath(new URL("../../", import.meta.url));
const require = createRequire(path.join(process.env.OVERSAMPLE_MODULES ?? root, "package.json"));
const { chromium } = require("playwright");
const server = createServer(async (req, res) => {
  const p = path.join(root, decodeURIComponent(new URL(req.url, "http://x").pathname));
  try { res.setHeader("content-type", { ".html": "text/html", ".js": "text/javascript" }[path.extname(p)] ?? "application/octet-stream"); res.end(await readFile(p)); } catch { res.statusCode = 404; res.end(); }
}).listen(0, "127.0.0.1");
await new Promise((r) => server.once("listening", r));
const [out, query = "", width = "1100", dpr = "1"] = process.argv.slice(2);
const browser = await chromium.launch({ args: ["--enable-unsafe-swiftshader", "--use-angle=swiftshader"] });
const page = await browser.newPage({ viewport: { width: +width, height: 700 }, deviceScaleFactor: +dpr });
page.on("console", (m) => console.log("page:", m.text()));
page.setDefaultTimeout(300_000); // software WebGL is slow on a busy machine
page.on("pageerror", (e) => console.log("page error:", e.message));
const url = `http://127.0.0.1:${server.address().port}/research/device-drawings/sheet.html?`;
if (out === "--sizes") {
  await page.goto(url + "ids=");
  const rows = await page.evaluate(() => Object.entries(oversampleDeviceModels).map(([id, m]) => {
    const { bounds: [lo, hi], triangles } = oversampleDevices.info(id);
    return { id, stated: m.size, drawn: hi.map((v, k) => Math.round((v - lo[k]) * 10) / 10), triangles };
  }));
  for (const r of rows) console.log(r.id.padEnd(22), "stated", (r.stated ?? ["?"]).join(" x ").padEnd(22), "drawn", r.drawn.join(" x ").padEnd(22), r.triangles, "triangles");
} else {
  await page.goto(url + query);
  await page.waitForTimeout(600);
  await page.screenshot({ path: out, fullPage: true });
}
await browser.close();
server.close();
