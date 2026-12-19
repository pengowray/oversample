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

function opfs_audio_supported() {
    return typeof FileSystemFileHandle !== "undefined"
        && "createWritable" in FileSystemFileHandle.prototype
        && !!(navigator.storage && navigator.storage.getDirectory);
}

// Takes the lock `name` and keeps it until the tab closes. Resolves once the
// lock is held.
function opfs_audio_hold_lock(name) {
    if (!navigator.locks) return Promise.resolve();
    return new Promise((held) => {
        navigator.locks.request(name, () => { held(); return new Promise(() => {}); });
    });
}

// Deletes every folder in `dir` whose lock (`prefix` and the folder's name)
// is free, which means the tab that made it has closed.
async function opfs_audio_sweep(dir, prefix, own) {
    if (!navigator.locks) return;
    const names = [];
    for await (const name of dir.keys()) names.push(name);
    for (const name of names) {
        if (name === own) continue;
        await navigator.locks.request(prefix + name, { ifAvailable: true }, async (lock) => {
            if (lock) await dir.removeEntry(name, { recursive: true }).catch(() => {});
        });
    }
}

async function opfs_audio_remove(dir, name) {
    await dir.removeEntry(name, { recursive: true }).catch(() => {});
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

// Keeps the screen on until the returned WakeLockSentinel is released or the
// page is hidden. Resolves to null when the browser refuses.
async function screen_wake_lock() {
    if (!navigator.wakeLock) return null;
    return navigator.wakeLock.request('screen').catch(() => null);
}
