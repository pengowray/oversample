// Small browser helpers the Rust code calls by name (plain `extern "C"`
// imports in src/opfs_audio.rs and src/components/xc_browser.rs).
//
// They are global functions in this one file, not wasm-bindgen `inline_js`
// blocks. An inline block becomes a file in a snippets folder, wasm-bindgen
// keeps the folders of earlier builds, and Trunk has the page preload every
// file in all of them (382 requests at start-up after a few weeks of builds).

// English name of a language code ("de" gives "German"); the code itself if
// the browser doesn't know it.
function language_name(code) {
    try { return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) || code; }
    catch (e) { return code; }
}

// A language's name in that language ("de" gives "Deutsch").
function language_autonym(code) {
    try { return new Intl.DisplayNames([code], { type: 'language' }).of(code) || code; }
    catch (e) { return code; }
}

function opfs_audio_has_storage() {
    return !!(navigator.storage && navigator.storage.getDirectory);
}

function opfs_audio_supported() {
    return typeof FileSystemFileHandle !== "undefined"
        && "createWritable" in FileSystemFileHandle.prototype
        && opfs_audio_has_storage();
}

// The worker of opfs_audio_write: `null` before the first file, and `false` for
// some minutes after it failed.
let opfs_writer = null;

// Writes `bytes` to a new file in a worker (`script`: the text of
// js/opfs-writer.js, which must also start without a network). `path` has the
// names of its folders and its own. Resolves to the File.
function opfs_audio_write(script, path, bytes) {
    if (opfs_writer === null) {
        const worker = new Worker(URL.createObjectURL(new Blob([script], { type: 'text/javascript' })));
        const waiting = new Map();
        const stop = (error) => {
            if (opfs_writer?.worker !== worker) return;
            opfs_writer = false;
            setTimeout(() => { opfs_writer = null; }, 5 * 60_000);
            worker.terminate();
            for (const file of waiting.values()) {
                clearTimeout(file.timer);
                file.reject(error);
            }
        };
        worker.onerror = (e) => stop(new Error(e.message || 'the worker did not start'));
        worker.onmessage = ({ data: { id, file, error } }) => {
            const asked = waiting.get(id);
            waiting.delete(id);
            clearTimeout(asked?.timer);
            if (file) asked?.resolve(file);
            else asked?.reject(error);
        };
        opfs_writer = { worker, waiting, stop, next: 0 };
    }
    if (!opfs_writer) return Promise.reject(new Error('the worker did not start'));
    const { worker, waiting, stop } = opfs_writer;
    const id = opfs_writer.next++;
    return new Promise((resolve, reject) => {
        const timer = setTimeout(() => stop(new Error('no answer from the worker')), 30_000);
        waiting.set(id, { resolve, reject, timer });
        worker.postMessage({ id, path, bytes });
    });
}

// Locks that were taken away from this page, and that another page can have now, by
// name: `has` is called when this page has the lock again, and `back` is a promise
// that is kept then.
const opfs_audio_lost_locks = new Map();

function opfs_audio_lock_lost(name) {
    return opfs_audio_lost_locks.has(name);
}

// Resolves once this page has the lock `name` again: at once when it was never lost.
function opfs_audio_lock_back(name) {
    return opfs_audio_lost_locks.get(name)?.back ?? Promise.resolve();
}

// Takes the lock `name` and keeps it until the tab closes. Resolves once the
// lock is held, or refused.
function opfs_audio_hold_lock(name) {
    if (!navigator.locks) return Promise.resolve();
    return new Promise((answer) => {
        let had = false;
        navigator.locks.request(name, () => {
            answer();
            had = true;
            return new Promise(() => {});
        }).catch(() => {
            answer();
            if (had) opfs_audio_lock_taken_away(name);
        });
    });
}

// Safari takes a page's locks away when the user goes to another page, also when
// they come back to it with Back. Another tab can have taken over the folder by then.
// Until this page has the lock again, it changes nothing in the folder, and holds a
// second lock that tells the other page not to delete files there
// (opfs_audio_if_unread).
async function opfs_audio_lock_taken_away(name) {
    let lost = opfs_audio_lost_locks.get(name);
    if (!lost) {
        lost = { reading: [] };
        const got = new Promise((has) => { lost.has = has; });
        lost.got = got;
        // After the second lock is free: this page can delete files then.
        lost.back = got.then(() => Promise.all(lost.reading));
        opfs_audio_lost_locks.set(name, lost);
        window.dispatchEvent(new Event('oversample-files-lost'));
    }
    const reading = navigator.locks.request(`${name}-read`, { mode: 'shared' }, () => lost.got);
    lost.reading.push(reading.catch(() => {}));
    const hold = (how) => navigator.locks.request(name, how, (lock) => {
        if (!lock) return 'refused';
        opfs_audio_lost_locks.delete(name);
        lost.has();
        return new Promise(() => {});
    });
    try {
        if (await hold({ ifAvailable: true }) === 'refused') {
            window.dispatchEvent(new Event('oversample-files-taken'));
            await hold({});
        }
    } catch (e) {
        // The user left the page again.
        if (e.name === 'AbortError') opfs_audio_lock_taken_away(name);
    }
}

// The last deletion of this page in each folder, by the name of the folder's lock.
const opfs_audio_removals = new Map();

// Runs `remove`, which deletes files in the folder with the lock `name`, unless
// another page still reads files there. The deletions of this page wait for each
// other: without that, the second of two would take the first one for such a page.
function opfs_audio_if_unread(name, remove) {
    if (!navigator.locks) return remove();
    const free = { ifAvailable: true };
    const removed = (opfs_audio_removals.get(name) ?? Promise.resolve()).then(() =>
        navigator.locks.request(`${name}-read`, free, (lock) => (lock ? remove() : undefined)));
    opfs_audio_removals.set(name, removed.catch(() => {}));
    return removed;
}

// Takes over the folder `name` in `dir` from its tab. Its lock (`prefix` and the
// name) is free once the tab has closed. Waits up to `waitMs` for that: a page that
// is loaded again can start before the old one has let go of its lock.
//
// Resolves to
// - 'in use': the tab is open, or the folder can't be read. It is left alone.
// - 'recordings': it has recordings that were not saved (a folder with the file
//   `mark`). This page keeps the lock, and what else was in it is deleted.
// - 'nothing': it had none, and is deleted.
//
// Nothing is deleted while the browser may still read it for a download, which began
// less than `downloadMs` ago: localStorage has the time under the lock's name
// (note_download in src/opfs_audio.rs).
function opfs_audio_take_over(dir, prefix, name, mark, waitMs, downloadMs) {
    if (!navigator.locks) return Promise.resolve('in use');
    const late = new AbortController();
    const timer = waitMs ? setTimeout(() => late.abort(), waitMs) : 0;
    const how = waitMs ? { signal: late.signal } : { ifAvailable: true };
    return new Promise((done) => {
        let kept = false;
        navigator.locks.request(prefix + name, how, async (lock) => {
            clearTimeout(timer);
            if (!lock) return done('in use');
            const downloading = Date.now() - Number(localStorage.getItem(prefix + name)) < downloadMs;
            const tab = await dir.getDirectoryHandle(name);
            const other = [];
            let recordings = 0;
            for await (const [entry, handle] of tab.entries()) {
                if (handle.kind === 'directory' && await opfs_audio_has_file(handle, mark)) recordings++;
                else other.push(entry);
            }
            if (!recordings) {
                if (!downloading) {
                    await opfs_audio_if_unread(prefix + name, async () => {
                        await opfs_audio_remove(dir, name);
                        localStorage.removeItem(prefix + name);
                    });
                }
                return done('nothing');
            }
            if (!downloading) {
                await opfs_audio_if_unread(prefix + name, async () => {
                    for (const entry of other) await opfs_audio_remove(tab, entry);
                });
            }
            kept = true;
            done('recordings');
            return new Promise(() => {});
        }).catch(() => {
            done('in use');
            if (kept) opfs_audio_lock_taken_away(prefix + name);
        });
    });
}

async function opfs_audio_names(dir) {
    const names = [];
    for await (const name of dir.keys()) names.push(name);
    return names;
}

async function opfs_audio_has_file(dir, name) {
    try {
        await dir.getFileHandle(name);
        return true;
    } catch (e) {
        if (e.name === 'NotFoundError') return false;
        throw e;
    }
}

// The folders in `tab` that have the file `mark`, as {folder, files}, with a File
// for each file in them.
async function opfs_audio_recordings(tab, mark) {
    const found = [];
    for await (const [folder, handle] of tab.entries()) {
        if (handle.kind !== 'directory' || !await opfs_audio_has_file(handle, mark)) continue;
        const files = [];
        for await (const file of handle.values()) {
            if (file.kind === 'file') files.push(await file.getFile());
        }
        found.push({ folder, files });
    }
    return found;
}

// Deletes the folder `name` in the folder with the lock `lock`.
function opfs_audio_remove_folder(dir, name, lock) {
    return opfs_audio_if_unread(lock, () => opfs_audio_remove(dir, name));
}

async function opfs_audio_remove(dir, name) {
    // Chromium locks a file for some milliseconds after its writer was aborted.
    for (let wait = 10; wait < 3000; wait *= 2) {
        try {
            return await dir.removeEntry(name, { recursive: true });
        } catch (e) {
            if (e.name !== 'NoModificationAllowedError') return;
        }
        await new Promise((go) => setTimeout(go, wait));
    }
}

// Bytes the site may still store, or -1 when the browser does not say.
async function opfs_audio_free_bytes() {
    if (!navigator.storage || !navigator.storage.estimate) return -1;
    const e = await navigator.storage.estimate();
    if (typeof e.quota !== "number" || typeof e.usage !== "number") return -1;
    return Math.max(0, e.quota - e.usage);
}

// The WebUSB client for the Batchi Bat Mic (src/audio/webusb_mic.rs), an ES
// module. Loaded only in a browser that has WebUSB.
function webusb_mic_module() {
    return import(new URL('bat-mic-usb.js', document.baseURI).href);
}

// The Garden box (src/components/pip/garden.rs), an ES module with three.js. Loaded when the
// box is first opened.
function garden_module() {
    return import(new URL('garden/app.js', document.baseURI).href);
}

// Keeps the screen on until the returned WakeLockSentinel is released or the
// page is hidden. Resolves to null when the browser refuses.
async function screen_wake_lock() {
    if (!navigator.wakeLock) return null;
    return navigator.wakeLock.request('screen').catch(() => null);
}
