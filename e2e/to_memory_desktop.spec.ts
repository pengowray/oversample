import { test, expect, type Page } from "@playwright/test";
import { systemDefault } from "./native_app";

/**
 * A "To memory" recording in the desktop app: it is kept in memory, shown as
 * unsaved, and written only when Save is pressed (src/audio/live_recording.rs
 * `save_unsaved_recording`, src/components/toolbar.rs).
 *
 * The page runs with a fake `__TAURI_INTERNALS__` that plays the cpal mic: a
 * 4 kHz tone at 48 kHz, 16-bit mono. Its `stop_recording` answers as the
 * native side does for "To memory" (no saved path, the samples stashed, the
 * GUANO mic fields). Nothing here runs the native side (src-tauri/src/recording.rs
 * has its own tests).
 */

const RATE = 48_000;
const SAVED = "/home/ann/Music/Oversample/batcap_test.wav";

async function desktopWithMic(page: Page) {
  await page.addInitScript(
    ({ rate, saved }) => {
      const w = window as any;
      w.__calls = [] as { cmd: string; args: any }[];
      w.__written = [] as number[];
      let phase = 0;
      const tone = (frames: number) => {
        const out = new Float32Array(frames);
        for (let i = 0; i < frames; i++) {
          out[i] = Math.round(Math.sin(phase) * 8000) / 32768;
          phase += (2 * Math.PI * 4000) / rate;
        }
        return out;
      };
      let recorded: number[] = [];
      let recording = false;
      // Frames queued for the page since the mic opened, and those of them
      // queued while nothing was recorded (the pre-roll ring).
      let queued = 0;
      let ring = 0;
      w.__TAURI_INTERNALS__ = {
        transformCallback: () => 0,
        metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
        invoke: (cmd: string, args: any, options: any) => {
          w.__calls.push({ cmd, args: args instanceof Uint8Array ? `${args.length} bytes` : args, headers: options?.headers });
          switch (cmd) {
            case "google_status":
              return Promise.resolve({ available: false, signedIn: false, persistent: true });
            case "mic_recover_recordings":
            case "list_central_annotations":
              return Promise.resolve([]);
            case "read_folder_settings":
              return Promise.resolve({ annotations_beside: false });
            case "recording_folder_get":
              return Promise.resolve({
                path: "/home/ann/Music/Oversample",
                short_path: "~/Music/Oversample",
                default_path: "/home/ann/Music/Oversample",
                is_custom: false,
                unusable_custom: null,
                music_missing: false,
              });
            case "mic_list_devices":
              return Promise.resolve({
                devices: [
                  {
                    name: "DUO-CAPTURE EX",
                    is_default: true,
                    sample_rate_ranges: [{ min: rate, max: rate, channels: 1, format: "I16" }],
                    is_usb: true,
                    manufacturer: "Roland",
                    source_name: null,
                  },
                ],
                host_name: "ALSA",
              });
            case "mic_open":
              queued = 0;
              ring = 0;
              return Promise.resolve({
                device_name: "DUO-CAPTURE EX",
                sample_rate: rate,
                bits_per_sample: 16,
                is_float: false,
                format: "I16",
                supported_sample_rates: [rate],
                host_name: "ALSA",
                channels: 1,
                device_channels: 1,
                is_usb: true,
                manufacturer: "Roland",
              });
            case "mic_pull_audio": {
              const chunk = tone(rate / 10);
              queued += chunk.length;
              if (!recording) ring += chunk.length;
              if (recording) recorded.push(...chunk);
              return Promise.resolve(chunk.buffer);
            }
            case "mic_get_status":
              return Promise.resolve({
                is_open: true,
                is_recording: recording,
                is_streaming: false,
                samples_recorded: recorded.length,
                sample_rate: rate,
                effective_bits: null,
              });
            case "mic_start_recording": {
              recording = true;
              recorded = [];
              const seeded = Math.min(args?.prerollSamples ?? 0, ring);
              ring = 0;
              return Promise.resolve({ first_frame: queued - seeded });
            }
            case "stop_recording":
              recording = false;
              if (w.__failStop) return Promise.reject("The recording was lost");
              return Promise.resolve({
                filename: "",
                saved_path: "",
                sample_rate: rate,
                bits_per_sample: 16,
                is_float: false,
                duration_secs: recorded.length / rate,
                num_samples: recorded.length,
                channels: 1,
                has_memory_samples: recorded.length > 0,
                file_size_bytes: 0,
                mic: { interface: "USB", name: "DUO-CAPTURE EX", make: "Roland" },
                preroll_frames: 0,
              });
            case "mic_take_recorded_samples":
              return Promise.resolve(Float32Array.from(recorded).buffer);
            case "save_open_recording": {
              const answer = () =>
                w.__failSave
                  ? Promise.reject(`Couldn't save ${args.filename}: ${saved}: Permission denied`)
                  : Promise.resolve({ id: 7, path: saved });
              if (!w.__saveDelay) return answer();
              return new Promise((r) => setTimeout(r, w.__saveDelay)).then(answer);
            }
            case "save_write":
              for (const b of args as Uint8Array) w.__written.push(b);
              return Promise.resolve(null);
            case "save_close":
              return Promise.resolve(null);
            default:
              return Promise.resolve(null);
          }
        },
      };
    },
    { rate: RATE, saved: SAVED },
  );
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
}

/** Record about a second "To memory" and stop. */
async function recordToMemory(page: Page) {
  await page.getByTitle("Record settings").first().click();
  await page.getByRole("button", { name: "To memory", exact: true }).click();
  await page.keyboard.press("Escape");
  const record = page.getByTitle("Record", { exact: true }).first();
  await record.click();
  // The first press asks which mic to use, opens it, and asks to record.
  await systemDefault(page).click();
  await expect(page.getByText("Ready to record")).toBeVisible();
  await page.locator('button:text-is("Record")').click();
  await expect
    .poll(async () => (await calls(page)).find((c) => c.cmd === "mic_start_recording")?.args, { timeout: 10_000 })
    .toMatchObject({ toMemory: true, enableRecovery: false });
  await page.waitForTimeout(1000);
  // While recording, Save is not offered.
  await expect(page.locator(".badge-btn.unsaved")).toHaveCount(0);
  await record.click();
  await expect(page.locator(".badge-btn.unsaved")).toBeVisible({ timeout: 15_000 });
}

const calls = (page: Page) => page.evaluate(() => (window as any).__calls as { cmd: string; args: any }[]);

test.use({ viewport: { width: 1440, height: 900 } });

test("a To memory recording writes no file until Save, then saves with the mic's GUANO fields", async ({
  page,
}) => {
  await desktopWithMic(page);
  await recordToMemory(page);

  // Stopped: shown as unsaved, and nothing was written or said to be saving.
  await expect(page.locator(".toolbar .badge-fact.unsaved")).toHaveText("* File unsaved");
  await expect(page.getByText("Saving recording")).toHaveCount(0);
  await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(1);
  expect((await calls(page)).filter((c) => c.cmd.startsWith("save_"))).toEqual([]);
  await page.getByRole("button", { name: "Info" }).click();
  await expect(page.getByTestId("info-path-row")).toHaveCount(0);

  await page.locator(".badge-btn.unsaved").click();
  await expect(page.locator(".badge-btn.unsaved")).toHaveCount(0, { timeout: 15_000 });
  const cmds = (await calls(page)).map((c) => c.cmd);
  expect(cmds).toContain("save_open_recording");
  expect(cmds).toContain("save_close");
  const text = await page.evaluate(() => new TextDecoder().decode(Uint8Array.from((window as any).__written)));
  expect(text.startsWith("RIFF")).toBe(true);
  expect(text).toContain("Oversample|Mic|Interface: USB\n");
  expect(text).toContain("Oversample|Mic|Name: DUO-CAPTURE EX\n");
  expect(text).toContain("Make: Roland\n");
  await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(0);
  await expect(page.getByTestId("info-path-row").locator(".path-row-value")).toHaveText(SAVED);
});

test("a failed save keeps the recording unsaved and says why", async ({ page }) => {
  await desktopWithMic(page);
  await page.evaluate(() => ((window as any).__failSave = true));
  await recordToMemory(page);
  await page.locator(".badge-btn.unsaved").click();
  await expect(page.locator(".status-toast")).toHaveText(
    /^Recording not saved: Couldn't save batcap_\d{8}_\d{6}\.wav: \/home\/ann\/Music\/Oversample\/batcap_test\.wav: Permission denied$/,
    { timeout: 2_000 },
  );
  await expect(page.locator(".badge-btn.unsaved")).toBeVisible();
  expect((await calls(page)).map((c) => c.cmd)).not.toContain("save_write");
  const opens = async () => (await calls(page)).filter((c) => c.cmd === "save_open_recording").length;
  expect(await opens()).toBe(1);

  // Save can be pressed again after a failed save. The second message keeps
  // its own 8 seconds: the first message's timer, which ends 6 seconds after
  // the second press, leaves it alone.
  await page.waitForTimeout(2000);
  await page.locator(".badge-btn.unsaved").click();
  await expect.poll(opens).toBe(2);
  await page.waitForTimeout(6500);
  await expect(page.locator(".status-toast")).toHaveText(/^Recording not saved: /);
  await expect(page.locator(".status-toast")).toHaveCount(0, { timeout: 3_000 });
});

test("a recording whose stop fails keeps its sound, drawn over the whole time axis", async ({ page }) => {
  await desktopWithMic(page);
  await page.evaluate(() => ((window as any).__failStop = true));
  await recordToMemory(page);
  await page.mouse.move(700, 20);
  // The live picture's columns are half as long as those of a file.
  const full = () => page.evaluate(() => (window as any).__oversample_view_tiles(40)?.full);
  await expect.poll(full, { timeout: 15_000 }).toBe(40);
  const lit = () =>
    page
      .locator(".main-view .chart-stage > canvas")
      .first()
      .evaluate((canvas: HTMLCanvasElement) => {
        const ctx = canvas.getContext("2d")!;
        // Tenths of the width that have the 4 kHz tone.
        return Array.from({ length: 10 }, (_, i) => {
          const x = Math.round((canvas.width * (i + 0.5)) / 10);
          const px = ctx.getImageData(x, 0, 1, canvas.height).data;
          return px.some((v, k) => k % 4 < 3 && v > 100);
        });
      });
  await expect.poll(lit, { timeout: 10_000 }).toEqual(Array(10).fill(true));
});

test("pressing Save twice writes one file, and Save is disabled while it runs", async ({ page }) => {
  await desktopWithMic(page);
  await page.evaluate(() => ((window as any).__saveDelay = 800));
  await recordToMemory(page);
  // Two presses in the same moment, without waiting for the button.
  await page.locator(".badge-btn.unsaved").evaluate((b: HTMLButtonElement) => {
    b.click();
    b.click();
  });
  await expect(page.locator(".badge-btn.unsaved")).toBeDisabled();
  await page.locator(".badge-btn.unsaved").evaluate((b: HTMLButtonElement) => b.click());
  await expect(page.locator(".badge-btn.unsaved")).toHaveCount(0, { timeout: 15_000 });
  const cmds = (await calls(page)).map((c) => c.cmd);
  expect(cmds.filter((c) => c === "save_open_recording")).toHaveLength(1);
  expect(cmds.filter((c) => c === "save_close")).toHaveLength(1);
  await expect(page.locator(".status-toast")).toHaveText("Recording saved");
});

test("the desktop app is told which recordings are unsaved, for its close warning", async ({ page }) => {
  await desktopWithMic(page);
  const lastList = async () =>
    (await calls(page)).filter((c) => c.cmd === "set_unsaved_recordings").at(-1)?.args?.names;
  // At startup: nothing unsaved.
  await expect.poll(lastList).toEqual([]);
  await recordToMemory(page);
  await expect.poll(lastList).toEqual([expect.stringMatching(/^batcap_\d{8}_\d{6}\.wav$/)]);
  await page.locator(".badge-btn.unsaved").click();
  await expect.poll(lastList).toEqual([]);

  // After a reload the page's lists still count as the newest ones.
  const lastSeq = async () =>
    (await calls(page)).filter((c) => c.cmd === "set_unsaved_recordings").at(-1)?.args?.seq as number;
  const before = await lastSeq();
  await page.reload();
  await expect.poll(async () => (await lastSeq()) ?? 0).toBeGreaterThan(before);
});

test("a To memory recording under way stays unsaved for the close warning when the Record menu changes", async ({ page }) => {
  await desktopWithMic(page);
  const running = async () =>
    (await calls(page)).filter((c) => c.cmd === "set_unsaved_recordings").at(-1)?.args?.running ?? null;
  await page.getByTitle("Record settings").first().click();
  await page.getByRole("button", { name: "To memory", exact: true }).click();
  await page.keyboard.press("Escape");
  await page.getByTitle("Record", { exact: true }).first().click();
  await systemDefault(page).click();
  await page.locator('button:text-is("Record")').click();
  await expect.poll(running, { timeout: 10_000 }).toMatch(/^batcap_/);
  await page.getByTitle("Record settings").first().click();
  await page.getByRole("button", { name: /^To file/ }).click();
  await page.keyboard.press("Escape");
  await page.waitForTimeout(500);
  expect(await running()).toMatch(/^batcap_/);

  // "To file" when it stops: the recording gets a file.
  await page.getByTitle("Record", { exact: true }).first().click();
  await expect.poll(async () => (await calls(page)).map((c) => c.cmd), { timeout: 15_000 }).toContain("save_close");
  await expect(page.locator(".toolbar .badge-fact.unsaved")).toHaveCount(0);
  await expect.poll(running).toBeNull();
});

test("a To memory recording started while listening is in the close warning", async ({ page }) => {
  await desktopWithMic(page);
  const last = async () =>
    (await calls(page)).filter((c) => c.cmd === "set_unsaved_recordings").at(-1)?.args;
  await page.getByTitle("Record settings").first().click();
  await page.getByRole("button", { name: "To memory", exact: true }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("l");
  await systemDefault(page).click();
  await expect(page.locator(".file-item", { hasText: "Listening" })).toHaveCount(1, { timeout: 15_000 });
  await page.waitForTimeout(500);
  expect((await last())?.running ?? null).toBeNull();
  await page.keyboard.press("r");
  const confirm = page.locator('button:text-is("Record")');
  await expect
    .poll(async () => {
      if (await confirm.isVisible()) await confirm.click().catch(() => {});
      return (await last())?.running ?? null;
    }, { timeout: 15_000 })
    .toMatch(/^batcap_/);
});
