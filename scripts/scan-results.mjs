#!/usr/bin/env node
// Opens recordings in a build of the app and writes down what its readings of
// the whole file gave, as hashes of every bit (window.__oversample_results):
// levels, envelopes, overview columns, low-gain stretches, noise, calls. Run it
// against two builds and compare the files, before and after a change to
// src/level_pass.rs, src/low_gain_scan.rs, src/classifier/noise_scan.rs or
// src/call_scan.rs.
//
//   node scripts/scan-results.mjs record http://127.0.0.1:21410/ before.json a.wav b.flac:stream
//   node scripts/scan-results.mjs compare before.json after.json
//
// ":stream" after a file name opens it as a file too long for memory.

import fs from "fs";
import path from "path";
import { createRequire } from "module";

const [what, ...args] = process.argv.slice(2);

/** Times and speeds differ between two runs of one build. */
const same = (v) => JSON.stringify(v, (k, x) => (k === "ms" || k === "took" || k === "decodes" ? undefined : x), 1);

if (what === "compare") {
  const [a, b] = args.map((f) => JSON.parse(fs.readFileSync(f, "utf8")));
  let differ = 0;
  for (const name of new Set([...Object.keys(a), ...Object.keys(b)])) {
    for (const part of new Set([...Object.keys(a[name] ?? {}), ...Object.keys(b[name] ?? {})])) {
      const [x, y] = [a[name]?.[part], b[name]?.[part]];
      if (same(x) !== same(y)) {
        differ++;
        console.log(`DIFFERENT ${name} ${part}\n  ${same(x)}\n  ${same(y)}`);
      }
    }
  }
  console.log(differ ? `${differ} results differ` : `All results of ${Object.keys(a).length} files are the same.`);
  process.exit(differ ? 1 : 0);
}

if (what !== "record" || args.length < 3) {
  console.error("record <url> <out.json> <file[:stream]>... | compare <a.json> <b.json>");
  process.exit(2);
}

const { chromium } = createRequire(import.meta.url)("@playwright/test");
const [url, out, ...files] = args;
const all = {};
const browser = await chromium.launch({ args: ["--autoplay-policy=no-user-gesture-required"] });
for (const arg of files) {
  const [file, streamed] = arg.endsWith(":stream") ? [arg.slice(0, -7), true] : [arg, false];
  const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
  page.on("pageerror", (e) => console.log("PAGE ERROR", e.message));
  // No models are downloaded.
  await page.route(
    (u) => u.hostname !== new URL(url).hostname,
    (r) => r.abort(),
  );
  await page.goto(url);
  await page.locator(".app").first().waitFor({ timeout: 60_000 });
  const results = () => page.evaluate(() => JSON.parse(window.__oversample_results()));
  const until = async (name, is) => {
    const from = Date.now();
    for (;;) {
      const r = await results();
      if (is(r)) return { r, took: Date.now() - from };
      if (Date.now() - from > 900_000) throw new Error(`${file}: no ${name}`);
      await page.waitForTimeout(200);
    }
  };
  const tab = async (name) => {
    const tabs = page.locator(".sidebar-tab-dropdown").last();
    if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  };
  const method = async (name) => {
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  };
  if (streamed) await page.evaluate(() => window.__oversample_set_stream_threshold(1));
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(file);
  const took = {};
  const step = async (name, is) => {
    const u = await until(name, is);
    took[name] = u.took;
    return u.r;
  };
  let r = await step("levels", (r) => r?.levels?.done);
  // A streamed file's overview image is given to the file just after.
  if (r.columns) r = await step("overview", (r) => r.columns.every((c) => c.done === c.columns));
  const got = { levels: r.levels, waves: r.waves, columns: r.columns, fullPeakDb: r.fullPeakDb };
  got.overviewImage = r.columns ? r.overviewImage : null;
  await tab("Data analysis");
  const text = () => page.locator(".data-analysis").innerText();
  while (!/Bit depth/i.test(await text())) await page.waitForTimeout(200);
  if (r.floatFile) got.lowGain = (await step("low gain", (r) => r.lowGain)).lowGain;
  await tab("Call detection");
  await method("In-built bat call detection");
  got.detected = (await step("detector", (r) => r.detected)).detected;
  // Pressing Analyse starts the noise scan; the models cannot be downloaded.
  await method("Birds and bats");
  await page.locator(".right-sidebar button", { hasText: /Analyse|Download/ }).first().click();
  r = await step("noise", (r) => r.noise);
  got.noise = r.noise;
  got.digital = r.digital;
  got.took = { ms: took, decodes: await page.evaluate(() => window.__oversample_test().streamChunkDecodes) };
  all[path.basename(file) + (streamed ? " streamed" : "")] = got;
  console.log(path.basename(file), streamed ? "streamed" : "", JSON.stringify(got.took), "calls", got.detected.calls, "noise", got.noise.events, got.digital.events, "low gain", JSON.stringify(got.lowGain?.stretches ?? null));
  fs.writeFileSync(out, JSON.stringify(all, null, 1));
  await page.context().close();
}
await browser.close();
