import type { Page, Route } from "@playwright/test";

/**
 * A mock of the Oversample API's `/google/*` routes and of the parts of the
 * Google Drive REST API the app uses, for e2e specs (google_drive.spec.ts).
 */

export const EMAIL = "bat.person@example.com";
/** The mock account's Drive `permissionId` (its cache folder on this device). */
export const ACCOUNT_ID = "04512345678901234567";

type DriveFile = {
  id: string;
  name: string;
  mimeType: string;
  parents: string[];
  appProperties: Record<string, string>;
  content: string;
  createdTime: string;
  modifiedTime: string;
  headRevisionId: string;
  trashed: boolean;
  /** The contents of a recording. */
  data?: Buffer;
  /** Earlier contents by revision id (Drive's version history). */
  revisions: Record<string, string>;
};

/** A resumable upload that has started. */
type UploadSession = {
  meta: Record<string, unknown>;
  size: number;
  data: Buffer;
  /** The finished file. */
  file: DriveFile | null;
};

/** What the mock does with the next PUT of an upload: takes it and loses the
 * answer, loses the request, never answers it, or answers with a status. */
export type PutFault = "lose answer" | "lose request" | "silent" | { status: number; body?: string };

/** What the mock does with a request for a part of a recording: loses it, never
 * answers it, sends half of the part, or answers with a status. */
export type ReadFault = "lose" | "silent" | "half" | { status: number; body?: string };

type Upload = { at: number; method: string; name: string; appProperties: Record<string, string>; content: string };

export class MockDrive {
  files = new Map<string, DriveFile>();
  uploads: Upload[] = [];
  logouts = 0;
  signedIn = true;
  configured = true;
  /** Answer uploads with 503 (Drive unreachable). */
  failUploads = false;
  /** Answer uploads with 503 once this many more have succeeded. */
  failUploadsAfter: number | null = null;
  /** Revision ids the mock Drive no longer keeps. */
  purgedRevisions = new Set<string>();
  /** Called for each file query that names an `osKey`, before filtering. */
  onKeyQuery: ((kind: string, key: string) => void) | null = null;
  /** Resumable uploads by their id. */
  sessions = new Map<string, UploadSession>();
  /** Every PUT of a resumable upload: its `Content-Range`. */
  puts: string[] = [];
  /** Taken from the front, one for each PUT. */
  putFaults: PutFault[] = [];
  /** At most this many bytes of each part are kept, as Drive may do. */
  keepPerPart = Infinity;
  /** Milliseconds that each PUT of an upload takes. */
  putDelay = 0;
  /** The Drive storage is full. */
  full = false;
  /** Drive can't be reached at all. */
  offline = false;
  /** Looking for folders fails with 503. */
  failFolderSearch = false;
  /** Milliseconds that looking for a folder takes. */
  folderSearchDelay = 0;
  /** Milliseconds until a new folder is found, as in the real Drive. */
  folderFoundAfter = 0;
  /** When the app made each folder, by its id. */
  foldersMade = new Map<string, number>();
  /** So many requests for the sign-in state get 503. */
  statusFaults = 0;
  /** The account that is signed in. */
  accountId = ACCOUNT_ID;
  /** The access token that Google gives out and takes. */
  token = "test-token";
  /** So many times the page asked for an access token, and how long that takes. */
  tokensAsked = 0;
  tokenDelay = 0;
  /** So many of these requests, and of those for a list of files, are never answered. */
  silentTokens = 0;
  silentLists = 0;
  /** Drive says whose account it is once this settles. */
  accountKnown: Promise<void> | null = null;
  /** The most files in one page of a list. */
  pageSize = Infinity;
  /** The lists of files that were asked for: the query. */
  lists: string[] = [];
  /** Every request for a part of a recording that had the right token: the file, the
   * `Range` and the token. */
  reads: { id: string; range: string; token: string }[] = [];
  /** Taken from the front, one for each of those requests. */
  readFaults: ReadFault[] = [];
  /** Milliseconds that each of them takes. */
  readDelay = 0;
  /** They are answered once this settles. */
  readsHeld: Promise<void> | null = null;
  /** The answer to the last part of an upload has only the fields that the app asked for
   * before it had the list of recordings. */
  oldUploadAnswers = false;
  private n = 0;

  /** The recordings in Drive. */
  recordings(): DriveFile[] {
    return [...this.files.values()].filter((f) => f.appProperties.osKind === "recording" && !this.inTrash(f));
  }

  /** Whether the file or one of its folders is in the trash. */
  inTrash(f: DriveFile): boolean {
    return f.trashed || f.parents.some((id) => this.files.has(id) && this.inTrash(this.files.get(id)!));
  }

  add(f: Partial<DriveFile> & { name: string }): DriveFile {
    const now = new Date(Date.now() - 60_000).toISOString();
    const file: DriveFile = {
      id: `f${++this.n}`,
      mimeType: "text/yaml",
      parents: [],
      appProperties: {},
      content: "",
      createdTime: now,
      modifiedTime: now,
      headRevisionId: `r${this.n}`,
      trashed: false,
      revisions: {},
      ...f,
    };
    this.files.set(file.id, file);
    return file;
  }

  meta(f: DriveFile) {
    const { content: _content, revisions: _revisions, data, ...rest } = f;
    const size = data && { size: String(data.length) };
    return { ...rest, ...size, trashed: this.inTrash(f), webViewLink: `https://drive.google.com/file/d/${f.id}/view` };
  }

  /** Contents of a file's revisions, oldest first, ending with the current one. */
  history(id: string): string[] {
    const f = this.files.get(id)!;
    return [...Object.values(f.revisions), f.content];
  }
}

const CORS = {
  "access-control-allow-origin": "*",
  "access-control-allow-headers": "*",
  "access-control-allow-methods": "GET, POST, PUT, PATCH, OPTIONS",
  "access-control-expose-headers": "Location, Range",
};

function json(route: Route, status: number, body: unknown) {
  return route.fulfill({ status, contentType: "application/json", headers: CORS, body: JSON.stringify(body) });
}

/** The `key='…' and value='…'` pairs of a Drive query. */
function queryProps(q: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of q.matchAll(/key='((?:[^'\\]|\\.)*)' and value='((?:[^'\\]|\\.)*)'/g)) {
    out[m[1].replace(/\\(.)/g, "$1")] = m[2].replace(/\\(.)/g, "$1");
  }
  return out;
}

function parseMultipart(body: string, contentType: string): { meta: Record<string, unknown>; content: string } {
  const boundary = /boundary=(.+)$/.exec(contentType)![1];
  const parts = body.split(`--${boundary}`).slice(1, -1);
  const partBody = (p: string) => p.slice(p.indexOf("\r\n\r\n") + 4).replace(/\r\n$/, "");
  return { meta: JSON.parse(partBody(parts[0])), content: partBody(parts[1]) };
}

/** The part of a recording that `Range` asks for. */
async function sendPart(route: Route, drive: MockDrive, file: DriveFile) {
  const headers = route.request().headers();
  const range = headers["range"] ?? "";
  drive.reads.push({ id: file.id, range, token: headers["authorization"].replace("Bearer ", "") });
  const fault = drive.readFaults.shift();
  if (drive.readDelay) await new Promise((r) => setTimeout(r, drive.readDelay));
  await drive.readsHeld;
  if (fault === "silent") return;
  if (fault === "lose") return route.abort("connectionreset");
  if (typeof fault === "object") {
    return route.fulfill({ status: fault.status, headers: CORS, body: fault.body ?? "" });
  }
  const data = file.data!;
  const part = /^bytes=(\d+)-(\d+)$/.exec(range);
  if (!part) return route.fulfill({ status: 200, contentType: "audio/wav", headers: CORS, body: data });
  const [start, end] = part.slice(1).map(Number);
  if (start >= data.length) return route.fulfill({ status: 416, headers: CORS, body: "" });
  const bytes = data.subarray(start, fault === "half" ? start + Math.floor((end - start) / 2) : end + 1);
  const contentRange = `bytes ${start}-${start + bytes.length - 1}/${data.length}`;
  return route.fulfill({
    status: 206,
    contentType: "audio/wav",
    headers: { ...CORS, "content-range": contentRange },
    body: bytes,
  });
}

/** A PUT of a resumable upload: a part, or the question how much Drive has. */
async function putPart(route: Route, drive: MockDrive, id: string) {
  const req = route.request();
  const range = req.headers()["content-range"];
  drive.puts.push(range);
  if (drive.putDelay) await new Promise((r) => setTimeout(r, drive.putDelay));
  const fault = drive.putFaults.shift();
  if (fault === "silent") return;
  if (fault === "lose request") return route.abort("connectionreset");
  if (typeof fault === "object") {
    return route.fulfill({ status: fault.status, headers: CORS, body: fault.body ?? "" });
  }
  const session = drive.sessions.get(id);
  // Drive's answer to the CORS question about an unknown upload has no headers,
  // so the page gets no answer at all.
  if (!session) return route.abort("failed");
  const part = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(range);
  if (part && !session.file) {
    const [start, end, size] = part.slice(1).map(Number);
    const body = req.postDataBuffer() ?? Buffer.alloc(0);
    if (size !== session.size || body.length !== end - start + 1 || start > session.data.length) {
      return json(route, 400, { error: `bad part ${range} of ${body.length} bytes` });
    }
    const fresh = body.subarray(session.data.length - start).subarray(0, drive.keepPerPart);
    session.data = Buffer.concat([session.data, fresh]);
    if (session.data.length === session.size) {
      const { meta } = session;
      session.file = drive.add({
        name: String(meta.name),
        mimeType: String(meta.mimeType),
        parents: meta.parents as string[],
        appProperties: meta.appProperties as Record<string, string>,
        data: session.data,
      });
    }
  }
  if (fault === "lose answer") return route.abort("connectionreset");
  if (session.file) {
    const { id, size, webViewLink, trashed, ...rest } = drive.meta(session.file);
    return json(route, 200, { id, size, webViewLink, trashed, ...(drive.oldUploadAnswers ? {} : rest) });
  }
  const held: Record<string, string> = session.data.length ? { range: `bytes=0-${session.data.length - 1}` } : {};
  return route.fulfill({ status: 308, headers: { ...CORS, ...held }, body: "" });
}

export async function mockServer(page: Page, drive: MockDrive) {
  // Same-origin API base: see the note at the top.
  await page.addInitScript(() => localStorage.setItem("oversample_xc_api_base", location.origin));

  await page.route("**/google/*", async (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (path.endsWith("/google/status")) {
      if (drive.statusFaults > 0) {
        drive.statusFaults--;
        return route.fulfill({ status: 503, body: "" });
      }
      if (!drive.configured) return route.fulfill({ status: 404, body: "" });
      return json(route, 200, { configured: true, signed_in: drive.signedIn });
    }
    if (path.endsWith("/google/token")) {
      drive.tokensAsked++;
      if (drive.silentTokens-- > 0) return;
      if (drive.tokenDelay) await new Promise((r) => setTimeout(r, drive.tokenDelay));
      if (!drive.signedIn) return route.fulfill({ status: 401, body: "" });
      return json(route, 200, { access_token: drive.token, expires_in: 3600 });
    }
    if (path.endsWith("/google/logout")) {
      drive.logouts++;
      drive.signedIn = false;
      return route.fulfill({ status: 204, body: "" });
    }
    return route.fulfill({ status: 404, body: "" });
  });

  await page.route("https://www.googleapis.com/**", async (route) => {
    const req = route.request();
    const method = req.method();
    if (drive.offline) return route.abort("internetdisconnected");
    if (method === "OPTIONS") return route.fulfill({ status: 204, headers: CORS, body: "" });
    const url = new URL(req.url());
    const uploadId = url.searchParams.get("upload_id");
    // The address of an upload is enough for its parts.
    if (method === "PUT" && uploadId) return putPart(route, drive, uploadId);
    if (req.headers()["authorization"] !== `Bearer ${drive.token}`) return json(route, 401, { error: "no token" });
    const path = url.pathname;

    if (path === "/drive/v3/about") {
      await drive.accountKnown;
      return json(route, 200, { user: { emailAddress: EMAIL, displayName: "Bat Person", permissionId: drive.accountId } });
    }

    const rev = /\/files\/([^/]+)\/revisions\/([^/]+)$/.exec(path);
    if (rev && method === "GET") {
      const file = drive.files.get(decodeURIComponent(rev[1]));
      const rid = decodeURIComponent(rev[2]);
      if (!file || drive.purgedRevisions.has(rid)) return json(route, 404, { error: "not found" });
      const body = rid === file.headRevisionId ? file.content : file.revisions[rid];
      if (body === undefined) return json(route, 404, { error: "not found" });
      return route.fulfill({ status: 200, contentType: "text/yaml", headers: CORS, body });
    }

    const upload = path.startsWith("/upload/drive/v3/files");
    const idMatch = /\/files\/([^/]+)$/.exec(path);
    const id = idMatch ? decodeURIComponent(idMatch[1]) : null;

    if (upload && url.searchParams.get("uploadType") === "resumable") {
      if (drive.full) return json(route, 403, { error: { errors: [{ reason: "storageQuotaExceeded" }] } });
      const meta = JSON.parse(req.postData() ?? "{}");
      const parent = drive.files.get(meta.parents?.[0]);
      if (!parent) return json(route, 404, { error: "no such folder" });
      const size = Number(req.headers()["x-upload-content-length"]);
      const session = `u${drive.sessions.size + 1}`;
      drive.sessions.set(session, { meta, size, data: Buffer.alloc(0), file: null });
      const location = `https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&upload_id=${session}`;
      return route.fulfill({ status: 200, headers: { ...CORS, location }, body: "" });
    }

    if (upload) {
      if (drive.failUploads) return json(route, 503, { error: "unavailable" });
      if (drive.failUploadsAfter !== null) {
        if (drive.failUploadsAfter <= 0) return json(route, 503, { error: "unavailable" });
        drive.failUploadsAfter--;
      }
      const { meta, content } = parseMultipart(req.postData() ?? "", req.headers()["content-type"]);
      const props = (meta.appProperties ?? {}) as Record<string, string>;
      drive.uploads.push({ at: Date.now(), method, name: String(meta.name), appProperties: props, content });
      let file: DriveFile;
      if (id) {
        file = drive.files.get(id)!;
        file.revisions[file.headRevisionId] = file.content;
        file.content = content;
        file.name = String(meta.name);
        file.appProperties = { ...file.appProperties, ...props };
        file.modifiedTime = new Date().toISOString();
        file.headRevisionId = `${file.headRevisionId}+`;
      } else {
        file = drive.add({ name: String(meta.name), parents: (meta.parents as string[]) ?? [], appProperties: props, content });
        file.modifiedTime = new Date().toISOString();
      }
      return json(route, 200, drive.meta(file));
    }

    if (!id && method === "GET") {
      const q = url.searchParams.get("q") ?? "";
      drive.lists.push(q);
      if (drive.silentLists-- > 0) return;
      const props = queryProps(q);
      if (props.osKey && drive.onKeyQuery) drive.onKeyQuery(props.osKind, props.osKey);
      const wantFolder = q.includes("mimeType='application/vnd.google-apps.folder'");
      if (wantFolder && drive.failFolderSearch) return json(route, 503, { error: "unavailable" });
      if (wantFolder && drive.folderSearchDelay) await new Promise((r) => setTimeout(r, drive.folderSearchDelay));
      const tooNew = (f: DriveFile) => Date.now() - (drive.foldersMade.get(f.id) ?? 0) < drive.folderFoundAfter;
      const files = [...drive.files.values()].filter(
        (f) =>
          !drive.inTrash(f) &&
          !tooNew(f) &&
          (!wantFolder || f.mimeType === "application/vnd.google-apps.folder") &&
          Object.entries(props).every(([k, v]) => f.appProperties[k] === v),
      );
      const from = Number(url.searchParams.get("pageToken") ?? 0);
      const page = files.slice(from, from + drive.pageSize);
      const more = from + page.length < files.length && { nextPageToken: String(from + page.length) };
      return json(route, 200, { files: page.map((f) => drive.meta(f)), ...more });
    }
    if (!id && method === "POST") {
      const meta = JSON.parse(req.postData() ?? "{}");
      const folder = drive.add({ name: meta.name, mimeType: meta.mimeType, parents: meta.parents ?? [], appProperties: meta.appProperties ?? {} });
      drive.foldersMade.set(folder.id, Date.now());
      return json(route, 200, drive.meta(folder));
    }
    if (id && method === "GET") {
      const file = drive.files.get(id);
      if (!file) return json(route, 404, { error: "not found" });
      if (url.searchParams.get("alt") === "media") {
        if (file.data) return sendPart(route, drive, file);
        return route.fulfill({ status: 200, contentType: "text/yaml", headers: CORS, body: file.content });
      }
      return json(route, 200, drive.meta(file));
    }
    if (id && method === "PATCH") {
      const file = drive.files.get(id);
      if (!file) return json(route, 404, { error: "not found" });
      Object.assign(file, JSON.parse(req.postData() ?? "{}"));
      return json(route, 200, drive.meta(file));
    }
    return json(route, 400, { error: `unexpected ${method} ${path}` });
  });
}

/** The desktop app's Google commands, stubbed (google_drive_desktop.spec.ts). */
export type Stub = {
  available: boolean;
  signedIn: boolean;
  persistent: boolean;
  /** How the next google_sign_in ends: "ok" or an error code. */
  nextSignIn: string;
  signInCalls: number;
  central: Record<string, string>;
};

/** Run the page as if inside the desktop app, with the Google commands and
 * the central annotations folder answered by a stub. */
export async function desktopApp(page: Page, stub: Partial<Stub>) {
  await page.addInitScript((initial) => {
    const st = {
      available: true,
      signedIn: false,
      persistent: true,
      nextSignIn: "ok",
      signInCalls: 0,
      central: {} as Record<string, string>,
      cancel: null as null | (() => void),
      ...initial,
    };
    (window as unknown as { __googleStub: typeof st }).__googleStub = st;
    const status = () => ({ available: st.available, signedIn: st.signedIn, persistent: st.persistent });
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string, args: Record<string, string>) => {
        switch (cmd) {
          case "google_status":
            return Promise.resolve(status());
          case "google_sign_in":
            st.signInCalls++;
            return new Promise((resolve, reject) => {
              st.cancel = () => reject("cancelled");
              if (st.nextSignIn === "wait") return;
              setTimeout(() => {
                if (st.nextSignIn === "ok") {
                  st.signedIn = true;
                  resolve(status());
                } else reject(st.nextSignIn);
              }, 300);
            });
          case "google_sign_in_cancel":
            st.cancel?.();
            return Promise.resolve(null);
          case "google_access_token":
            return st.signedIn
              ? Promise.resolve({ accessToken: "test-token", expiresIn: 3600 })
              : Promise.reject("signed_out");
          case "google_sign_out":
            st.signedIn = false;
            return Promise.resolve(null);
          case "list_central_annotations":
            return Promise.resolve(Object.keys(st.central));
          case "read_central_annotations":
            return Promise.resolve(st.central[args.fileKey] ?? null);
          case "write_central_annotations":
            st.central[args.fileKey] = args.yaml;
            return Promise.resolve(null);
          default:
            return Promise.resolve(null);
        }
      },
    };
  }, stub);
}

/**
 * Adds the Google commands to the app of `stubApp` (native_app.ts), signed in or
 * not, and the size of the saved recording. Call it after `stubApp`. The app's
 * uploader (`NativeUploads`), if there is one, is told what `google-auth` tells it.
 */
export async function addGoogleCommands(page: Page, signedIn: boolean) {
  await page.addInitScript((signedIn) => {
    const w = window as any;
    // The sign-in outlives a reload, as it does in the app.
    w.__signedIn = JSON.parse(sessionStorage.getItem("test_signed_in") ?? String(signedIn));
    const keep = (on: boolean) => {
      w.__signedIn = on;
      sessionStorage.setItem("test_signed_in", String(on));
    };
    const status = () => ({ available: true, signedIn: w.__signedIn, persistent: true });
    const other = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd: string, args: any) => {
      const told = /^plugin:google-auth\|(signIn|setAccount|signOut)$/.exec(cmd);
      if (told && !w.__signInFails) await w.__driveUploads?.(told[1], args);
      switch (cmd) {
        case "google_status":
        case "plugin:google-auth|status":
          return Promise.resolve(status());
        case "google_sign_in":
        case "plugin:google-auth|signIn":
          if (w.__signInFails) return Promise.reject(w.__signInFails);
          keep(true);
          return Promise.resolve(status());
        case "google_access_token":
        case "plugin:google-auth|accessToken":
          return w.__signedIn
            ? Promise.resolve({ accessToken: "test-token", expiresIn: 3600 })
            : Promise.reject("signed_out");
        case "google_sign_out":
        case "plugin:google-auth|signOut":
          keep(false);
          return Promise.resolve(null);
        case "file_size":
          return w.__fileGone ? Promise.reject("No such file") : Promise.resolve(w.__writtenWav().length);
        default:
          return other(cmd, args);
      }
    };
  }, signedIn);
}
