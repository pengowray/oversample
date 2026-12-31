#!/usr/bin/env node
// How long "New live recording" takes on a phone when it is pressed while the
// app starts. Starts the app from cold, taps the button once it is on the screen,
// chooses "System default" and prints the time of each step and of each call to
// the native side (`CallTimes` in src/tauri_bridge.rs).
//
//   node scripts/android-start-times.mjs [--wait ms] [--package name] [--serial id]
//
// --wait: ms from when the page has the button to the tap (1000). The button is on
// the screen only after the page's first full frame, which took 450 ms to draw on a
// Pixel 6a. With a shorter wait, that frame is counted as time after the tap.
//
// Don't run it within some seconds of an install: Android restarts the app then.
//
// Needs a phone with USB debugging, and an app whose webview can be debugged:
//   ORG_GRADLE_PROJECT_testInstall=1 cargo tauri android build --apk --target aarch64 --features tauri/devtools
// That one is "Oversample test", which installs beside the app from the Play
// Store. The script allows it to use the microphone.
import { execFileSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";

const { values: options } = parseArgs({
  options: {
    wait: { type: "string", default: "1000" },
    package: { type: "string", default: "com.oversample.app.test" },
    serial: { type: "string" },
  },
});
const ADB = process.env.ADB ?? `${process.env.ANDROID_HOME ?? `${process.env.HOME}/Android/Sdk`}/platform-tools/adb`;
const adb = (...args) =>
  execFileSync(ADB, [...(options.serial ? ["-s", options.serial] : []), ...args], { encoding: "utf8" }).trim();

/** Runs `probe` until it gives a value, for 60 s. */
async function until(what, probe) {
  for (const end = Date.now() + 60_000; Date.now() < end; await sleep(20)) {
    const found = await probe();
    if (found) return found;
  }
  throw new Error(`No ${what} after 60 s`);
}

/** The app's page, over the webview's debugging port. */
async function openPage() {
  const pid = await until("process", () => {
    try {
      return adb("shell", "pidof", options.package);
    } catch {
      return "";
    }
  });
  const socket = `webview_devtools_remote_${pid}`;
  await until("webview that can be debugged", () => adb("shell", "cat", "/proc/net/unix").includes(socket));
  const port = adb("forward", "tcp:0", `localabstract:${socket}`);
  const target = await until("page", async () => {
    const list = await fetch(`http://127.0.0.1:${port}/json`).then((r) => r.json()).catch(() => []);
    return list.find((t) => t.type === "page");
  });
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((ok, no) => {
    ws.addEventListener("open", ok);
    ws.addEventListener("error", no);
  });
  const waiting = new Map();
  ws.addEventListener("message", ({ data }) => {
    const { id, result } = JSON.parse(data);
    waiting.get(id)?.(result);
    waiting.delete(id);
  });
  let last = 0;
  const run = (expression) =>
    new Promise((ok, no) => {
      const id = ++last;
      waiting.set(id, ({ result, exceptionDetails }) =>
        exceptionDetails ? no(new Error(JSON.stringify(exceptionDetails))) : ok(result.value));
      ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } }));
    });
  return { run, close: () => { ws.close(); adb("forward", "--remove", `tcp:${port}`); } };
}

// In the page: when each thing was first there, and each tap (when the finger
// was down, and when the page got it).
const WATCH = `(() => {
  if (window.__seen) return;
  const seen = (window.__seen = []);
  const note = (what, at = performance.now()) => { if (!seen.some((s) => s[0] === what)) seen.push([what, at]); };
  const button = () => [...document.querySelectorAll(".file-actions button")].find((b) => b.querySelector(".icon") && /live|mic/i.test(b.textContent));
  const text = button()?.textContent;
  const look = () => {
    if (window.__pressed && (button()?.textContent !== text || button()?.getAttribute("aria-busy") === "true")) note("the button changes");
    if (document.querySelector(".mic-chooser-device-name")) note("the mic chooser has mics");
    if (document.querySelector(".modal-narrow")) note("the mic chooser opens");
    if (document.querySelector(".file-item:not(.loading)")) note("the live file opens");
  };
  new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
  addEventListener("pointerdown", (e) => {
    window.__pressed = true;
    const n = seen.filter((s) => s[0].endsWith("finger down")).length + 1;
    note("tap " + n + ": finger down", e.timeStamp);
    note("tap " + n + ": the page gets it");
  }, true);
})()`;
/** The middle of the first element of `selector` whose text matches, in the screen's pixels. */
const middle = (selector, text) => `(() => {
  const e = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) => ${text}.test(e.textContent));
  const r = e?.getBoundingClientRect();
  return r?.width ? [(r.x + r.width / 2) * devicePixelRatio, (r.y + r.height / 2) * devicePixelRatio] : null;
})()`;
const tap = ([x, y]) => adb("shell", "input", "tap", String(Math.round(x)), String(Math.round(y)));

adb("shell", "pm", "grant", options.package, "android.permission.RECORD_AUDIO");
adb("shell", "am", "force-stop", options.package);
await sleep(1000);
adb("shell", "am", "start", "-n", `${options.package}/com.oversample.app.MainActivity`);
const page = await openPage();
try {
  const button = () => page.run(middle(".file-actions button", "/New live recording/"));
  await until("button", button);
  await page.run(WATCH);
  // While Android's UI thread is blocked, neither the position nor the tap gets
  // through, so the times count from when the tap was due.
  const due = (await page.run("performance.now()")) + Number(options.wait);
  await sleep(Number(options.wait));
  tap(await button());
  tap(await until("System default", () => page.run(middle(".mic-chooser-device-name", "/^System default$/"))));
  const { seen, calls, start } = await until("live file", () =>
    page.run(`window.__seen.some((s) => s[0] === "the live file opens") &&
      ({ seen: window.__seen, calls: window.__oversampleCalls ?? [], start: window.__oversampleStartup ?? [] })`));

  const ms = (n) => (n === undefined ? "-" : n.toFixed(0)).padStart(7);
  console.log(`Start: wasm ready ${ms(start[0])}, screen built ${ms(start[1])}, first frame ${ms(start[2])} ms`);
  console.log("\n     at   after tap 1 was due");
  for (const [what, t] of seen) console.log(`${ms(t)} ${ms(t - due)} ms  ${what}`);
  console.log("\n  asked   page still   answer");
  for (const [cmd, asked, on, answered] of calls) {
    console.log(`${ms(asked)} ${ms(on - asked)} ms ${ms(answered === undefined ? undefined : answered - asked)} ms  ${cmd}`);
  }
} finally {
  page.close();
}
