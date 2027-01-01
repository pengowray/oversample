import type { Page } from "@playwright/test";
import type { MockDrive } from "./drive_mock";

/** The "System default" row in the mic chooser. The mic button has the same name once it is chosen. */
export const systemDefault = (page: Page) =>
  page.locator(".mic-chooser-device-name", { hasText: /^System default$/ });

/** The sample rate of the fake mics. */
export const RATE = 48_000;

/**
 * Runs the page as if inside the Tauri app, with a fake `__TAURI_INTERNALS__`
 * that keeps which mic is open, as the native side does: closing takes
 * `__closeDelay` ms and then closes whatever is open, and only an open mic gives
 * audio. Call it before the page is opened. A spec that needs more commands can
 * wrap `__TAURI_INTERNALS__.invoke` in an init script of its own.
 */
export async function stubApp(page: Page) {
  await page.addInitScript((rate) => {
    const w = window as any;
    w.__calls = [] as string[];
    // The app's handlers of native events, by event name.
    w.__callbacks = [] as any[];
    w.__listeners = {} as Record<string, (event: any) => void>;
    w.__closeDelay = 0;
    w.__saveDelay = 0;
    w.__listenDelay = 0;
    // A promise that a save waits for, in place of `__saveDelay`.
    w.__saveEnds = null;
    const saved = () => w.__saveEnds ?? new Promise((r) => setTimeout(r, w.__saveDelay));
    // "To file": the WAV that the native side has written, 1 s at `rate`.
    w.__toFile = false;
    w.__savedPath = "/rec/batcap_saved.wav";
    // Whether Android makes a saved recording visible in shared storage.
    w.__entryFinished = true;
    // The native side's own copies that the app has said it no longer needs.
    w.__copiesDeleted = [] as string[];
    // Shared storage: the entries made, those made visible and those deleted.
    w.__entries = { made: 0, finished: [] as string[], cancelled: [] as string[] };
    // A promise that reading a saved file waits for.
    w.__readEnds = null;
    // Whether Android shows the app's notifications.
    w.__notifications = true;
    // What the native side says of the recording's mic, and of sound that is
    // missing from it (`RecordingResult::mic` and `lost`).
    w.__mic = null;
    w.__lost = null;
    // The mics ("cpal", "usb") whose recording was stopped.
    w.__stopped = [] as string[];
    // What the mics hear in place of a 4 kHz tone: the value at `t` seconds of
    // the recording. `t` is below 0 while nothing is recorded.
    w.__sound = null as ((t: number) => number) | null;
    // A 16-bit mono WAV of the sound, `frames` long.
    const wavOf = (frames: number) => {
      const out = new Uint8Array(44 + frames * 2);
      const v = new DataView(out.buffer);
      const text = (at: number, s: string) => [...s].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
      text(0, "RIFF"); v.setUint32(4, 36 + frames * 2, true); text(8, "WAVEfmt ");
      v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
      v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
      text(36, "data"); v.setUint32(40, frames * 2, true);
      const at = (i: number) => (w.__sound ? 32_767 * w.__sound(i / rate) : 8000 * Math.sin((2 * Math.PI * 4000 * i) / rate));
      for (let i = 0; i < frames; i++) v.setInt16(44 + i * 2, at(i), true);
      return out;
    };
    let written = wavOf(w.__startFrames ?? rate);
    // Recordings that the page wrote to a file itself, by name, and the parts of
    // the one being written. `__fileWritten`: a promise that its end waits for.
    w.__saved = [] as string[];
    w.__fileWritten = null;
    let parts: Uint8Array[] = [];
    // The bytes of the last recording that was saved to a file.
    w.__writtenWav = () => written;
    // Frames queued for the page since each mic opened, as the native side
    // counts them. A cpal mic queues frames while it listens or records, a USB
    // mic always. The pre-roll ring holds the frames queued since Monitor while
    // nothing was recorded.
    w.__served = { cpal: 0, usb: 0 };
    w.__ring = { cpal: 0, usb: 0 };
    w.__recording = { cpal: false, usb: false };
    w.__streaming = false;
    // The place of the last recording's first frame, which the start answers.
    // `__noFirstFrame`: the answer leaves it out, as an older native side does.
    w.__firstFrame = null;
    w.__noFirstFrame = false;
    // The saved recording is as long as what was recorded, not 1 s.
    w.__exactWav = false;
    // The annotation sets written: central ones by key, and every write.
    w.__central = {} as Record<string, string>;
    w.__annotationWrites = [] as { key: string; yaml: string }[];
    const startsRecording = (source: "cpal" | "usb", preroll: number | null) => {
      const seeded = Math.min(preroll ?? 0, w.__ring[source]);
      w.__ring[source] = 0;
      w.__recording[source] = true;
      w.__firstFrame = w.__served[source] - seeded;
      return w.__noFirstFrame ? null : { first_frame: w.__firstFrame };
    };
    // What is open on the native side. A page before this one can have left mics
    // open.
    w.__open ??= { usb: false, cpal: false };
    // Recordings that were not saved, which start-up brings back, and the names of
    // the files in the app's own folder before that.
    w.__recovered ??= [] as string[];
    w.__appFolder ??= [] as string[];
    // The names that can't be copied to shared storage.
    w.__copyFails ??= [] as string[];
    // Android 10 uses another folder. "asks": Android 8 and 9 without the storage
    // permission, which the user then allows ("once") or denies ("no").
    w.__folder ??= "Recordings/Oversample";
    w.__asks ??= null;
    // Files of the app's own folder: copied to shared storage, and deleted.
    w.__copied = [] as string[];
    w.__deleted = [] as string[];
    let phase = 0;
    const tone = (frames: number, first = 0) => {
      const out = new Float32Array(frames);
      for (let i = 0; i < frames; i++) {
        out[i] = w.__sound ? w.__sound((first + i) / rate) : Math.sin(phase) * 0.25;
        phase += (2 * Math.PI * 4000) / rate;
      }
      return out.buffer;
    };
    const later = (f: () => void) => new Promise((r) => setTimeout(() => { f(); r(null); }, w.__closeDelay));
    const answers: Record<string, (args: any) => any> = {
      google_status: () => ({ available: false, signedIn: false, persistent: true }),
      mic_recover_recordings: async () => {
        await w.__recoverEnds;
        return w.__recovered.map((filename: string) => ({
          filename, path: `/rec/${filename}`, had_sidecar: true, sample_count: rate, sample_rate: rate,
          duration_secs: 1, file_size_bytes: written.length,
        }));
      },
      app_folder_recordings: () => [...w.__appFolder],
      copy_to_shared_storage: ({ name }) => {
        if (w.__copyFails.includes(name)) return Promise.reject("No space left on device");
        w.__copied.push(name);
        return null;
      },
      delete_app_folder_recording: ({ name }) => { w.__deleted.push(name); return null; },
      list_central_annotations: () => [],
      read_folder_settings: () => ({ annotations_beside: false }),
      mic_list_devices: () => ({
        devices: [{
          name: "Built-in mic", is_default: true, is_usb: false, manufacturer: null, source_name: null,
          sample_rate_ranges: [{ min: rate, max: rate, channels: 1, format: "I16" }],
        }],
        host_name: "ALSA",
      }),
      mic_open: () => {
        w.__open.cpal = true;
        w.__served.cpal = 0;
        w.__ring.cpal = 0;
        w.__streaming = false;
        return {
          device_name: "Built-in mic", sample_rate: rate, bits_per_sample: 16, is_float: false, format: "I16",
          supported_sample_rates: [rate], host_name: "ALSA", channels: 1, device_channels: 1, is_usb: false,
          manufacturer: null,
        };
      },
      mic_close: () => later(() => { w.__open.cpal = false; }),
      "plugin:usb-audio|listUsbDevices": () => ({
        devices: [{
          deviceName: "/dev/usb/1", vendorId: 1, productId: 2, productName: "Bat USB mic", manufacturerName: "Test",
          deviceClass: 0, hasPermission: true, isAudioDevice: true,
        }],
      }),
      "plugin:usb-audio|openUsbDevice": () => ({
        fd: 3, endpointAddress: 129, maxPacketSize: 1000, sampleRate: rate, numChannels: 1, bitResolution: 16,
        subslotSize: 2, isFloat: false, interfaceNumber: 1, alternateSetting: 1, deviceName: "/dev/usb/1",
        productName: "Bat USB mic", uacVersion: 1, isEmt2: false,
      }),
      usb_start_stream: () => {
        w.__open.usb = true;
        w.__served.usb = 0;
        w.__ring.usb = 0;
        return null;
      },
      // Answers after `__listenDelay` ms, as the native side can.
      mic_set_listening: ({ listening }) => {
        w.__streaming = listening;
        if (listening) w.__ring.cpal = 0;
        return w.__listenDelay ? new Promise((r) => setTimeout(() => r(null), w.__listenDelay)) : null;
      },
      write_central_annotations: ({ fileKey, yaml }) => {
        w.__central[fileKey] = yaml;
        w.__annotationWrites.push({ key: fileKey, yaml });
        return null;
      },
      read_central_annotations: ({ fileKey }) => w.__central[fileKey] ?? null,
      write_sidecar: ({ path, yaml }) => {
        w.__annotationWrites.push({ key: path, yaml });
        return null;
      },
      usb_stop_stream: () => later(() => { w.__open.usb = false; }),
      "plugin:usb-audio|closeUsbDevice": () => { w.__open.usb = false; return null; },
      "plugin:usb-audio|requestAudioPermission": () => ({ granted: true }),
      "plugin:audio-service|isNotificationPermissionGranted": () => ({ granted: true, runtimeRequired: true }),
      "plugin:audio-service|areCaptureNotificationsShown": () => ({ shown: w.__notifications }),
      "plugin:media-store|createRecordingEntry": () => {
        if (w.__asks === "no") return Promise.reject({ message: "Storage permission denied" });
        if (w.__asks === "once") {
          w.__asks = null;
          return { permissionGranted: true, retry: true };
        }
        return { fd: 7, uri: `content://media/recording/${++w.__entries.made}`, folder: w.__folder };
      },
      "plugin:media-store|finalizeRecordingEntry": ({ uri }) => {
        w.__entries.finished.push(uri);
        return { ok: w.__entryFinished };
      },
      "plugin:media-store|cancelRecordingEntry": ({ uri }) => { w.__entries.cancelled.push(uri); return null; },
      // Without a `NativeUploads`, nothing is queued.
      "plugin:drive-uploads|state": () => ({ entries: [], current: null, hold: "none", unreachable: false, done: [] }),
      models_sizes: () => Object.entries(w.__models ?? {}),
      models_read: ({ file }) => new ArrayBuffer(w.__models[file]),
      "plugin:media-store|openRecordingForRead": () => ({ fd: 9 }),
      shared_copy_is_visible: ({ part }) => { w.__copiesDeleted.push(part); return null; },
      read_fd_range: ({ offset, length }) => written.slice(offset, offset + length).buffer,
      mic_pull_audio: ({ source }) => {
        const queues = source === "usb" || w.__streaming || w.__recording[source];
        if (!w.__open[source] || !queues) return new ArrayBuffer(0);
        const frames = rate / 10;
        const first = w.__recording[source] ? w.__served[source] - w.__firstFrame : w.__served[source] - 3600 * rate;
        w.__served[source] += frames;
        if (!w.__recording[source]) w.__ring[source] += frames;
        return tone(frames, first);
      },
      // The recording is 1 s long, unless `__exactWav`, and saving it takes
      // `__saveDelay` ms.
      mic_start_recording: ({ prerollSamples }) => startsRecording("cpal", prerollSamples),
      usb_start_recording: ({ prerollSamples }) => startsRecording("usb", prerollSamples),
      stop_recording: ({ args }) => {
        w.__stopped.push(args.source);
        w.__recording[args.source] = false;
        if (!w.__open[args.source]) {
          return Promise.reject(args.source === "usb" ? "USB stream not open" : "Microphone not open");
        }
        // The mic gave no sound since the start of the recording.
        if (w.__noSound) return Promise.reject("No samples recorded");
        // `__unpulled`: frames at the end that the page has not been given.
        const frames = w.__exactWav ? w.__served[args.source] - w.__firstFrame + (w.__unpulled ?? 0) : rate;
        w.__wavFrames = frames;
        written = wavOf(frames);
        const result = {
          filename: "", saved_path: "", sample_rate: rate, bits_per_sample: 16, is_float: false,
          duration_secs: frames / rate, num_samples: frames, channels: 1, has_memory_samples: true,
          file_size_bytes: 0, mic: w.__mic, preroll_frames: 0, lost: w.__lost,
        };
        if (!w.__toFile) return result;
        Object.assign(result, {
          filename: "batcap_saved.wav", saved_path: w.__savedPath, has_memory_samples: false,
          file_size_bytes: written.length,
          kept_part: w.__savedPath.startsWith("shared:") ? "batcap_saved.wav.part" : null,
        });
        return saved().then(() => result);
      },
      read_file_range: async ({ offset, length }) => {
        await w.__readEnds;
        return written.slice(offset, offset + length).buffer;
      },
      save_open_recording: ({ filename }) => {
        w.__saved.push(filename);
        parts = [];
        return { id: 7, path: `/rec/${filename}` };
      },
      "plugin:media-store|createExportEntry": ({ filename }) => {
        // Android 8 and 9: the user has just allowed storage access.
        if (w.__justAllowed) {
          w.__justAllowed = false;
          return { fd: null, uri: "", path: "", folder: "" };
        }
        w.__saved.push(filename);
        parts = [];
        const uri = `content://media/export/${filename}`;
        return { fd: 5, uri, path: uri, folder: "Recordings/Oversample" };
      },
      save_adopt_fd: () => 8,
      save_write: (part) => {
        parts.push(part instanceof Uint8Array ? part.slice() : Uint8Array.from(atob(part.base64), (c) => c.charCodeAt(0)));
        return null;
      },
      save_close: async () => {
        await w.__fileWritten;
        written = new Uint8Array(await new Blob(parts as BlobPart[]).arrayBuffer());
        return null;
      },
      mic_take_recorded_samples: () => saved().then(() => tone(w.__noSamples ? 0 : (w.__wavFrames ?? rate))),
    };
    w.__TAURI_INTERNALS__ = {
      transformCallback: (f: any) => w.__callbacks.push(f) - 1,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string, args: any) => {
        w.__calls.push(cmd);
        if (cmd === "plugin:event|listen") w.__listeners[args.event] = w.__callbacks[args.handler];
        const uploads = /^plugin:drive-uploads\|(\w+)$/.exec(cmd);
        if (uploads && w.__driveUploads) return w.__driveUploads(uploads[1], args);
        return Promise.resolve(answers[cmd]?.(args) ?? null);
      },
    };
  }, RATE);
}

type NativeSource = { kind: "path"; path: string } | { kind: "shared"; uri: string };
/** What the page sends with `add`. */
type NativeAdd = {
  id: string;
  account: string;
  name: string;
  size: number;
  source: NativeSource;
  queuedMs: number;
  tried: boolean;
  seconds: string | null;
  sampleRate: string | null;
};
type NativeEntry = NativeAdd & { stopped: "full" | "refused" | "unreadable" | null; news: boolean };

/**
 * The Android app's own uploader of recordings (the plugin `drive-uploads`, and
 * what `google-auth` tells it). It is on the test's side, so that it goes on
 * while the page is reloaded or closed, as the app's does. It uploads to `drive`
 * only when the test calls `run`. Use it with `stubApp` and `addGoogleCommands`.
 */
export class NativeUploads {
  entries: NativeEntry[] = [];
  done: { id: string; driveId: string; link: string | null }[] = [];
  current: { id: string; percent: number } | null = null;
  hold: "none" | "needsSignIn" | "folderNeeded" | "folderMissing" = "none";
  unreachable = false;
  signedIn = true;
  /** The signed-in account's id. Empty: not known yet. */
  account = "";
  mobileData = false;
  folder: { id: string; account: string } | null = null;
  /** The commands in the order in which they came. */
  calls: { command: string; args: any }[] = [];
  /** What happens to a command: it is rejected, it does not arrive, or its
   * answer does not. */
  faults = new Map<string, "reject" | "lose request" | "lose answer">();
  /** A command that comes now is done at once, but its answer waits for this. */
  late = new Map<string, Promise<unknown>>();

  constructor(private readonly drive: MockDrive) {}

  /** Call it before the page is opened. */
  async connect(page: Page) {
    await page.exposeBinding("__driveUploads", async (_source, command: string, args: any) => {
      const fault = this.faults.get(command);
      const late = this.late.get(command);
      if (fault === "reject") throw new Error("The queue can't be written");
      const never = new Promise(() => {});
      if (fault === "lose request") return never;
      this.calls.push({ command, args });
      const answer = structuredClone(this.answer(command, args));
      await late;
      return fault === "lose answer" ? never : answer;
    });
  }

  called(command: string): any[] {
    return this.calls.filter((c) => c.command === command).map((c) => c.args);
  }

  private answer(command: string, args: any): unknown {
    switch (command) {
      case "state":
        return {
          entries: this.entries.map(({ id, name, account, stopped, news }) => ({ id, name, account, stopped, news })),
          current: this.current,
          hold: this.hold,
          unreachable: this.unreachable,
          done: this.done,
        };
      case "add":
        return this.add(args);
      case "remove": {
        const entry = this.entries.find((e) => e.id === args.id);
        const mayBeInDrive = !!entry?.tried || this.done.some((d) => d.id === args.id);
        this.entries = this.entries.filter((e) => e.id !== args.id);
        this.done = this.done.filter((d) => d.id !== args.id);
        if (this.current?.id === args.id) this.current = null;
        return { mayBeInDrive };
      }
      case "retry":
        for (const e of this.entries) Object.assign(e, { stopped: null, news: false });
        return {};
      case "moved":
        for (const e of this.entries) {
          if (e.source.kind === "path" && e.source.path.endsWith(`/${args.name}`)) {
            e.source = { kind: "shared", uri: args.uri };
          }
        }
        return {};
      case "configure":
        if (args.mobileData !== undefined) this.mobileData = args.mobileData;
        if (args.folderMissing) this.hold = "folderMissing";
        if (args.folderId !== undefined) {
          this.folder = { id: args.folderId, account: args.account };
          if (this.hold !== "needsSignIn") this.hold = "none";
        }
        return {};
      case "seen":
        this.done = this.done.filter((d) => !args.ids.includes(d.id));
        for (const e of this.entries) if (args.ids.includes(e.id)) e.news = false;
        return {};
      case "signIn":
        this.signedIn = true;
        this.account = "";
        return {};
      case "setAccount":
        this.account = args.accountId;
        for (const e of this.entries) e.account ||= args.accountId;
        if (this.hold === "needsSignIn") this.hold = "none";
        return {};
      case "signOut":
        Object.assign(this, { signedIn: false, account: "", folder: null, hold: "none", current: null });
        this.entries = this.entries.filter((e) => e.account);
        return {};
      default:
        throw new Error(`No such command: ${command}`);
    }
  }

  private add(entry: NativeAdd) {
    if (this.done.some((d) => d.id === entry.id)) return { result: "done", id: entry.id };
    const same = this.entries.find(
      (e) => e.id === entry.id || JSON.stringify(e.source) === JSON.stringify(entry.source),
    );
    if (same) {
      same.tried ||= entry.tried;
      return { result: "queued", id: same.id };
    }
    if (!entry.account && !this.signedIn) return { result: "dropped", id: entry.id };
    this.entries.push({ ...entry, account: entry.account || this.account, stopped: null, news: false });
    return { result: "added", id: entry.id };
  }

  /** The upload of `name` has begun: Drive can have it from now on. */
  begin(name: string, percent: number) {
    const entry = this.entries.find((e) => e.name === name)!;
    entry.tried = true;
    this.current = { id: entry.id, percent };
  }

  /** Uploads all that can be uploaded now. */
  run() {
    this.current = null;
    for (const e of [...this.entries]) {
      if (!this.signedIn || !this.account || e.account !== this.account || e.stopped) continue;
      if (this.hold !== "none") return;
      const folder = this.folder?.account === this.account && this.drive.files.get(this.folder.id);
      if (!folder || this.drive.inTrash(folder)) {
        this.hold = "folderNeeded";
        return;
      }
      const earlier = e.tried && this.drive.recordings().find((f) => f.appProperties.osUpload === e.id);
      const sound: Record<string, string> = {};
      if (e.seconds !== null) sound.osSeconds = e.seconds;
      if (e.sampleRate !== null) sound.osRate = e.sampleRate;
      const file = earlier || this.drive.add({
        name: e.name,
        mimeType: "audio/wav",
        parents: [folder.id],
        appProperties: { osKind: "recording", osUpload: e.id, ...sound },
        data: Buffer.alloc(e.size),
      });
      this.entries = this.entries.filter((other) => other !== e);
      this.done.push({ id: e.id, driveId: file.id, link: `https://drive.google.com/file/d/${file.id}/view` });
    }
  }
}
