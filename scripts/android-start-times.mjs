#!/usr/bin/env node
// How long "New live recording", Monitor or Record takes on a phone when it is
// pressed while the app starts. Starts the app from cold, taps the button once it is
// on the screen, chooses "System default" and prints the time of each step and of
// each call to the native side (`CallTimes` in src/tauri_bridge.rs). Monitor and
// Record are then turned off and tapped once more, with the mic already chosen.
//
//   node scripts/android-start-times.mjs [--button live|monitor|record] [--wait ms]
//     [--package name] [--serial id]
//
// Monitor plays the mic's sound for 2 s each time: turn the phone's volume down.
// Record makes two recordings of 2 s, where the Record menu says ("To file" at the
// start), and leaves them there. The script also answers "Ready to record".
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
    button: { type: "string", default: "live" },
    wait: { type: "string", default: "1000" },
    package: { type: "string", default: "com.oversample.app.test" },
    serial: { type: "string" },
  },
});

/**
 * The three buttons. `find`, `on` and `asks` are expressions in the page: the button,
 * whether what it starts is there, and the button of the window "Ready to record".
 */
const BUTTONS = {
  live: {
    find: `[...document.querySelectorAll(".file-actions button")].find((b) => b.querySelector(".icon") && /live|mic/i.test(b.textContent))`,
    on: `document.querySelector(".file-item:not(.loading)")`,
    onText: "the live file opens",
  },
  monitor: {
    find: `document.querySelector(".listen-btn")`,
    on: `document.querySelector(".listen-action.on")`,
    onText: "the sound is on",
    turnsOff: true,
  },
  record: {
    find: `document.querySelector(".rec-btn")`,
    on: `document.querySelector(".rec-btn.mic-recording")`,
    onText: "it records",
    asks: `[...document.querySelectorAll(".setting-btn")].find((b) => b.textContent === "Record")`,
    turnsOff: true,
  },
};
const button = BUTTONS[options.button];
if (!button) throw new Error(`--button is one of ${Object.keys(BUTTONS).join(", ")}`);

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

// In the page: each time that something appears, and each tap (when the finger was
// down, and when the page got it).
const WATCH = `(() => {
  const seen = (window.__seen = []);
  const button = () => ${button.find};
  const text = button()?.textContent;
  let taps = 0;
  let there = {};
  const look = () => {
    const now = {
      "the button changes": taps > 0 && (button()?.textContent !== text || button()?.getAttribute("aria-busy") === "true"),
      "the mic chooser opens": !!document.querySelector(".modal-narrow"),
      "the mic chooser has mics": !!document.querySelector(".mic-chooser-device-name"),
      "the app asks whether to record": !!(${button.asks ?? null}),
      ${JSON.stringify(button.onText)}: !!(${button.on}),
    };
    for (const what in now) if (now[what] && !there[what]) seen.push([what, performance.now()]);
    there = now;
  };
  new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
  addEventListener("pointerdown", (e) => {
    taps += 1;
    seen.push(["tap " + taps + ": finger down", e.timeStamp], ["tap " + taps + ": the page gets it", performance.now()]);
  }, true);
})()`;
/** The middle of the element that the expression `find` gives, in the screen's pixels. */
const middle = (find) => `(() => {
  const r = (${find})?.getBoundingClientRect();
  return r?.width ? [(r.x + r.width / 2) * devicePixelRatio, (r.y + r.height / 2) * devicePixelRatio] : null;
})()`;
const tap = ([x, y]) => adb("shell", "input", "tap", String(Math.round(x)), String(Math.round(y)));

adb("shell", "pm", "grant", options.package, "android.permission.RECORD_AUDIO");
adb("shell", "am", "force-stop", options.package);
await sleep(1000);
adb("shell", "am", "start", "-n", `${options.package}/com.oversample.app.MainActivity`);
const page = await openPage();
try {
  const place = () => page.run(middle(button.find));
  await until("button", place);
  // The Files panel is over the buttons of the bottom bar.
  if (button.turnsOff) await page.run(`document.querySelector(".toolbar-sidebar-tab-left.active")?.click()`);
  await page.run(WATCH);
  const isOn = () => page.run(`!!(${button.on})`);
  const starts = async () => {
    if (button.asks) tap(await until("question", () => page.run(middle(button.asks))));
    await until(button.onText, isOn);
  };
  // While Android's UI thread is blocked, neither the position nor the tap gets
  // through, so the times count from when the tap was due.
  const due = (await page.run("performance.now()")) + Number(options.wait);
  await sleep(Number(options.wait));
  tap(await place());
  const systemDefault = `[...document.querySelectorAll(".mic-chooser-device-name")].find((e) => e.textContent === "System default")`;
  tap(await until("System default", () => page.run(middle(systemDefault))));
  await starts();
  if (button.turnsOff) {
    await sleep(2000);
    tap(await place());
    await until("end", async () => !(await isOn()));
    await sleep(2000);
    tap(await place());
    await starts();
    await sleep(2000);
    tap(await place());
    await until("end", async () => !(await isOn()));
    await sleep(2000);
  }
  const { seen, calls, start } = await page.run(
    `({ seen: window.__seen, calls: window.__oversampleCalls ?? [], start: window.__oversampleStartup ?? [] })`);

  const ms = (n) => (n === undefined ? "-" : n.toFixed(0)).padStart(7);
  console.log(`Start: wasm ready ${ms(start[0])}, screen built ${ms(start[1])}, first frame ${ms(start[2])} ms`);
  console.log(`\nTap 1 was due at ${ms(due).trim()} ms.\n\n     at   after the tap`);
  let tapped = due;
  for (const [what, t] of seen) {
    if (/^tap [^1].*finger down/.test(what)) tapped = t;
    console.log(`${ms(t)} ${ms(t - tapped)} ms  ${what}`);
  }
  console.log("\n  asked   page still   answer");
  for (const [cmd, asked, on, answered] of calls) {
    console.log(`${ms(asked)} ${ms(on - asked)} ms ${ms(answered === undefined ? undefined : answered - asked)} ms  ${cmd}`);
  }
} finally {
  page.close();
}
