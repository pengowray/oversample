//! Audio files the app makes itself, written to the browser's Origin Private File
//! System a piece at a time. The denoised copy of a long recording is one, which is too
//! large to hold in memory (`crate::denoise`), and the pieces of a recording that is
//! being made are others (`crate::audio::long_recording`).
//!
//! The files are working copies, not saved documents: the file list is not
//! kept between visits, so a file is deleted when its entry in the file list
//! is closed, and what a closed tab left behind is deleted by the next page
//! that is loaded. A recording that was not saved is the exception: its folder
//! has the file [`MARK`] until it is saved, and the next page takes it over
//! (`crate::audio::long_recovery`).
//!
//! Layout: `oversample-audio/<tab>/<n>/<file name>`. A file has a folder
//! of its own so that it keeps its real name, which the file list shows, and
//! a recording has one for all of its files. Each tab holds a Web Lock named
//! after its folder for as long as it is open. A page takes over only folders
//! whose lock nobody holds.

use leptos::prelude::{ArcRwSignal, ArcTrigger, Get, Notify, Set, Track};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemWritableFileStream, WritableStream,
};

const AUDIO_DIR: &str = "oversample-audio";
/// Start of the name of each tab's Web Lock; the tab's folder name follows.
const LOCK_PREFIX: &str = "oversample-audio-";
/// The file in a recording's folder that says what the recording is. It is there
/// until the recording is saved.
pub const MARK: &str = "recording.json";
/// How long a new page waits for the locks of tabs that are open. The page before a
/// reload has let go of its lock by then.
const RELOAD_MS: f64 = 10_000.0;
const WORKER: &str = include_str!("../js/opfs-writer.js");

// Defined in js/app-glue.js.
#[wasm_bindgen]
extern "C" {
    fn opfs_audio_has_storage() -> bool;
    fn opfs_audio_supported() -> bool;
    fn opfs_audio_write(
        script: &str,
        path: &js_sys::Array,
        bytes: &js_sys::Uint8Array,
    ) -> js_sys::Promise;
    fn opfs_audio_hold_lock(name: &str) -> js_sys::Promise;
    fn opfs_audio_lock_lost(name: &str) -> bool;
    fn opfs_audio_lock_back(name: &str) -> js_sys::Promise;
    fn opfs_audio_take_over(
        dir: &FileSystemDirectoryHandle,
        prefix: &str,
        tab: &str,
        mark: &str,
        wait_ms: f64,
        download_ms: f64,
    ) -> js_sys::Promise;
    fn opfs_audio_recordings(tab: &FileSystemDirectoryHandle, mark: &str) -> js_sys::Promise;
    fn opfs_audio_names(dir: &FileSystemDirectoryHandle) -> js_sys::Promise;
    fn opfs_audio_remove(dir: &FileSystemDirectoryHandle, name: &str) -> js_sys::Promise;
    fn opfs_audio_remove_folder(
        dir: &FileSystemDirectoryHandle,
        name: &str,
        lock: &str,
    ) -> js_sys::Promise;
    fn opfs_audio_free_bytes() -> js_sys::Promise;
}

thread_local! {
    /// This tab's folder name, and a promise that is kept once the tab holds its
    /// lock and old folders are gone.
    static TAB: RefCell<Option<(String, js_sys::Promise)>> = const { RefCell::new(None) };
    /// Numbers the files this tab has written.
    static NEXT_FILE: Cell<u32> = const { Cell::new(0) };
    static OTHER_TABS: RefCell<OtherTabs> = const { RefCell::new(OtherTabs::new()) };
    static REFUSED: ArcRwSignal<bool> = ArcRwSignal::new(false);
    /// Changes when an entry's files are all written, for [`is_kept`].
    static KEPT: ArcTrigger = ArcTrigger::new();
}

/// The folders of other tabs, as this page found them when it was loaded.
struct OtherTabs {
    /// Taken over: this page has their locks.
    taken: Vec<String>,
    /// Those of `taken` whose recordings have not been listed yet.
    unlisted: Vec<String>,
    in_use: Vec<String>,
}

impl OtherTabs {
    const fn new() -> Self {
        Self {
            taken: Vec::new(),
            unlisted: Vec::new(),
            in_use: Vec::new(),
        }
    }
}

/// True when this browser can write a file a piece at a time ([`Writer`]).
pub fn supported() -> bool {
    opfs_audio_supported()
}

/// True when this browser has storage for files. All but very old ones that do can
/// write a whole file ([`write_file`]).
pub fn has_storage() -> bool {
    opfs_audio_has_storage()
}

/// Whether the browser keeps recordings until they are saved: it has storage, and no
/// private window that refuses it. Reactive.
pub fn keeps_recordings() -> bool {
    has_storage() && !REFUSED.with(|refused| refused.clone()).get()
}

/// Call once, when the page loads: finds out whether the browser refuses its storage, as
/// Firefox does in a private window.
pub async fn check_storage() {
    if let Err(e) = crate::opfs::get_opfs_subdir(AUDIO_DIR).await {
        log::warn!("No storage for recordings: {e}");
        REFUSED.with(|refused| refused.clone()).set(true);
    }
}

/// Bytes the site may still store. `None` when the browser does not say.
/// What closed tabs left behind is deleted first, so it does not count.
pub async fn free_bytes() -> Option<u64> {
    tab().await;
    let bytes = JsFuture::from(opfs_audio_free_bytes())
        .await
        .ok()?
        .as_f64()?;
    (bytes >= 0.0).then_some(bytes as u64)
}

/// `bytes` bytes that are all 0.
pub fn silence(bytes: u64) -> Result<web_sys::Blob, String> {
    let zeros = js_sys::Uint8Array::new_with_length(bytes as u32);
    web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&zeros))
        .map_err(|e| js_err("silence", e))
}

fn js_err(what: &str, e: JsValue) -> String {
    let message = e
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .unwrap_or_else(|| format!("{e:?}"));
    format!("{what}: {message}")
}

/// Whether another page can have taken over the folder of `tab`, which was this page's:
/// nothing in it may be changed until that page has closed.
fn is_lost(tab: &str) -> bool {
    opfs_audio_lock_lost(&format!("{LOCK_PREFIX}{tab}"))
}

/// Waits until the folder of `tab` is this page's again.
async fn until_ours(tab: &str) {
    let back = opfs_audio_lock_back(&format!("{LOCK_PREFIX}{tab}"));
    let _ = JsFuture::from(back).await;
}

/// Whether another page can have taken over files of entry `file_id`.
pub fn is_entry_lost(file_id: u64) -> bool {
    files_of(file_id)
        .iter()
        .any(|files| files.files.borrow().iter().any(|f| is_lost(&f.tab)))
}

/// Waits until the files of entry `file_id` are this page's again.
pub async fn until_entry_ours(file_id: u64) {
    for files in files_of(file_id) {
        let stored = files.files.borrow().clone();
        for file in &stored {
            until_ours(&file.tab).await;
        }
    }
}

/// Calls `does` with the unsaved recordings (the ids of their entries) of this page that
/// another page can have taken over since the browser took this page's lock away.
pub fn on_files_lost(does: impl Fn(Vec<u64>) + 'static) {
    on_lost("oversample-files-lost", does);
}

/// Calls `does` with those that another page has.
pub fn on_files_taken(does: impl Fn(Vec<u64>) + 'static) {
    on_lost("oversample-files-taken", does);
}

/// `event`: sent by js/app-glue.js.
fn on_lost(event: &str, does: impl Fn(Vec<u64>) + 'static) {
    let _ = leptos::prelude::window_event_listener_untyped(event, move |_| {
        let lost: Vec<u64> = OF_ENTRIES.with_borrow(|entries| {
            entries
                .iter()
                .filter(|e| !e.files.is_settled())
                .filter(|e| e.files.files.borrow().iter().any(|f| is_lost(&f.tab)))
                .map(|e| e.file_id)
                .collect()
        });
        if !lost.is_empty() {
            does(lost);
        }
    });
}

/// The name of this tab's folder. The first call takes the tab's lock, and takes over
/// the folders of tabs that have closed.
async fn tab() -> String {
    // Another page has this tab's folder, so it gets a new one.
    let first = TAB.with_borrow_mut(|t| {
        let lost = t.take_if(|(tab, _)| is_lost(tab));
        lost.is_none()
    });
    // Two calls at the same time use one folder.
    let (tab, ready) = TAB.with(|t| {
        t.borrow_mut()
            .get_or_insert_with(|| {
                let tab = format!(
                    "{:x}-{:x}",
                    js_sys::Date::now() as u64,
                    (js_sys::Math::random() * 4e9) as u64
                );
                let own = tab.clone();
                let ready = wasm_bindgen_futures::future_to_promise(async move {
                    let lock = opfs_audio_hold_lock(&format!("{LOCK_PREFIX}{own}"));
                    let _ = JsFuture::from(lock).await;
                    let others = if first { tab_names().await } else { Vec::new() };
                    for name in others {
                        if name != own {
                            take_over(name, 0.0).await;
                        }
                    }
                    Ok(JsValue::UNDEFINED)
                });
                (tab, ready)
            })
            .clone()
    });
    let _ = JsFuture::from(ready).await;
    tab
}

/// The names of all tabs' folders.
async fn tab_names() -> Vec<String> {
    let Ok(root) = crate::opfs::get_opfs_subdir(AUDIO_DIR).await else {
        return Vec::new();
    };
    match JsFuture::from(opfs_audio_names(&root)).await {
        Ok(names) => js_sys::Array::from(&names)
            .iter()
            .filter_map(|name| name.as_string())
            .collect(),
        Err(e) => {
            log::warn!("{}", js_err("stored audio", e));
            Vec::new()
        }
    }
}

/// Takes over the folder of `tab` if the tab closes within `wait_ms`: deletes what is
/// of no use, and keeps recordings that were not saved.
async fn take_over(tab: String, wait_ms: f64) {
    let Ok(root) = crate::opfs::get_opfs_subdir(AUDIO_DIR).await else {
        return;
    };
    let found = opfs_audio_take_over(&root, LOCK_PREFIX, &tab, MARK, wait_ms, DOWNLOAD_MS);
    let found = JsFuture::from(found).await.ok().and_then(|f| f.as_string());
    OTHER_TABS.with_borrow_mut(|tabs| match found.as_deref() {
        Some("recordings") => {
            tabs.taken.push(tab.clone());
            tabs.unlisted.push(tab);
        }
        Some("nothing") => {}
        _ => tabs.in_use.push(tab),
    });
}

/// A recording that a closed tab had not saved.
pub struct LeftRecording {
    stored: StoredFile,
    pub files: Vec<web_sys::File>,
    /// When that tab last began to download one of its files (ms).
    download_began: Option<f64>,
}

impl LeftRecording {
    /// Its files. They are deleted when this is dropped.
    pub fn stored(&self) -> Rc<StoredFiles> {
        let files = StoredFiles::of(self.stored.clone());
        files.download_began.set(self.download_began);
        files
    }
}

/// The recordings of closed tabs that were not saved. Each is given once.
pub async fn left_recordings() -> Vec<LeftRecording> {
    tab().await;
    let tabs = OTHER_TABS.with_borrow_mut(|tabs| std::mem::take(&mut tabs.unlisted));
    let mut left = Vec::new();
    for tab in tabs {
        match recordings_in(&tab).await {
            Ok(found) => left.extend(found),
            Err(e) => log::error!("Unsaved recordings can't be read: {e}"),
        }
    }
    left
}

/// Those of the tabs that were still open when this page was loaded, and close
/// within some seconds: the page before a reload can be one.
pub async fn left_by_closing_tabs() -> Vec<LeftRecording> {
    tab().await;
    let in_use = OTHER_TABS.with_borrow_mut(|tabs| std::mem::take(&mut tabs.in_use));
    // All at the same time.
    let waits = in_use.into_iter().map(|tab| {
        wasm_bindgen_futures::future_to_promise(async move {
            take_over(tab, RELOAD_MS).await;
            Ok(JsValue::UNDEFINED)
        })
    });
    let waits = js_sys::Array::from_iter(waits);
    let _ = JsFuture::from(js_sys::Promise::all(&waits)).await;
    left_recordings().await
}

async fn recordings_in(tab: &str) -> Result<Vec<LeftRecording>, String> {
    let get = |of: &JsValue, key: &str| {
        js_sys::Reflect::get(of, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    };
    let found = JsFuture::from(opfs_audio_recordings(&dir_of(tab).await?, MARK))
        .await
        .map_err(|e| js_err("read", e))?;
    let download_began = crate::settings::get_raw(&format!("{LOCK_PREFIX}{tab}"));
    let download_began = download_began.and_then(|began| began.parse().ok());
    let recording = |found: JsValue| {
        Some(LeftRecording {
            download_began,
            stored: StoredFile {
                tab: tab.to_string(),
                folder: get(&found, "folder").as_string()?,
            },
            files: js_sys::Array::from(&get(&found, "files"))
                .iter()
                .map(|file| file.unchecked_into())
                .collect(),
        })
    };
    Ok(js_sys::Array::from(&found)
        .iter()
        .filter_map(recording)
        .collect())
}

/// The folder of `tab`.
async fn dir_of(tab: &str) -> Result<FileSystemDirectoryHandle, String> {
    let root = crate::opfs::get_opfs_subdir(AUDIO_DIR).await?;
    folder_in(&root, tab, true).await
}

/// The folder `name` in `dir`. `make`: also when it is not there yet.
async fn folder_in(
    dir: &FileSystemDirectoryHandle,
    name: &str,
    make: bool,
) -> Result<FileSystemDirectoryHandle, String> {
    let opts = web_sys::FileSystemGetDirectoryOptions::new();
    opts.set_create(make);
    let folder = JsFuture::from(dir.get_directory_handle_with_options(name, &opts)).await;
    Ok(folder
        .map_err(|e| js_err("storage folder", e))?
        .unchecked_into())
}

/// The name of a new folder in this tab's folder, for one file.
fn new_folder() -> String {
    NEXT_FILE.with(|n| {
        n.set(n.get() + 1);
        n.get().to_string()
    })
}

/// Writes `bytes` to the new file `name` in the folder `stored`, in a worker where the
/// browser can, so that it goes on while the page is busy.
pub async fn write_file(
    stored: &StoredFile,
    name: &str,
    bytes: &js_sys::Uint8Array,
) -> Result<web_sys::File, String> {
    if is_lost(&stored.tab) {
        return Err("another tab has the folder".to_string());
    }
    let path = [AUDIO_DIR, &stored.tab, &stored.folder, name].map(JsValue::from_str);
    let path = js_sys::Array::from_iter(path);
    let e = match JsFuture::from(opfs_audio_write(WORKER, &path, bytes)).await {
        Ok(file) => return Ok(file.unchecked_into()),
        Err(e) => js_err("write", e),
    };
    remove_file(stored, name).await;
    if !supported() {
        return Err(e);
    }
    log::warn!("File written by the page: {e}");
    let writer = match Writer::create_in(stored, name).await {
        Ok(writer) => writer,
        Err(e) => {
            // It can have made an empty file.
            remove_file(stored, name).await;
            return Err(e);
        }
    };
    if let Err(e) = writer.write(bytes).await {
        writer.discard().await;
        return Err(e);
    }
    writer.finish().await.map(|(file, _)| file)
}

/// The text in the file `name` of the folder `stored`. `None` when it can't be read.
pub async fn read_text(stored: &StoredFile, name: &str) -> Option<String> {
    let tab = dir_of(&stored.tab).await.ok()?;
    let dir = folder_in(&tab, &stored.folder, false).await.ok()?;
    let handle = JsFuture::from(dir.get_file_handle(name)).await.ok()?;
    let handle: web_sys::FileSystemFileHandle = handle.unchecked_into();
    let file: web_sys::File = JsFuture::from(handle.get_file())
        .await
        .ok()?
        .unchecked_into();
    JsFuture::from(file.text()).await.ok()?.as_string()
}

/// Deletes the file `name` in the folder `stored`, if it is there.
async fn remove_file(stored: &StoredFile, name: &str) {
    if is_lost(&stored.tab) {
        return;
    }
    if let Ok(tab) = dir_of(&stored.tab).await {
        if let Ok(dir) = folder_in(&tab, &stored.folder, false).await {
            let _ = JsFuture::from(opfs_audio_remove(&dir, name)).await;
        }
    }
}

/// Where a written file is, for [`delete`]: a folder with it alone, or with all files
/// of a recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    tab: String,
    /// In the tab's folder.
    folder: String,
}

impl StoredFile {
    /// A new folder of this tab.
    async fn new() -> StoredFile {
        StoredFile {
            tab: tab().await,
            folder: new_folder(),
        }
    }
}

/// A file being written. [`Writer::finish`] keeps it and [`Writer::discard`]
/// deletes it; a writer that is dropped leaves its folder for the next page.
pub struct Writer {
    stored: StoredFile,
    /// What to delete when the file is not kept: a name in a folder.
    made: (FileSystemDirectoryHandle, String),
    handle: FileSystemFileHandle,
    stream: FileSystemWritableFileStream,
}

impl Writer {
    /// Starts the file `name` in a folder of its own.
    pub async fn create(name: &str) -> Result<Writer, String> {
        let stored = StoredFile::new().await;
        let tab = dir_of(&stored.tab).await?;
        let mut writer = Self::create_in(&stored, name).await?;
        writer.made = (tab, stored.folder);
        Ok(writer)
    }

    /// Starts the file `name` in the folder `stored`, which can have others.
    async fn create_in(stored: &StoredFile, name: &str) -> Result<Writer, String> {
        let dir = folder_in(&dir_of(&stored.tab).await?, &stored.folder, true).await?;
        let file_opts = web_sys::FileSystemGetFileOptions::new();
        file_opts.set_create(true);
        let handle: FileSystemFileHandle =
            JsFuture::from(dir.get_file_handle_with_options(name, &file_opts))
                .await
                .map_err(|e| js_err("new file", e))?
                .unchecked_into();
        let stream: FileSystemWritableFileStream = JsFuture::from(handle.create_writable())
            .await
            .map_err(|e| js_err("new file", e))?
            .unchecked_into();
        Ok(Writer {
            stored: stored.clone(),
            made: (dir, name.to_string()),
            handle,
            stream,
        })
    }

    /// Adds `data` (an `ArrayBuffer` or a typed array) to the end of the file.
    pub async fn write(&self, data: &js_sys::Object) -> Result<(), String> {
        let written = self
            .stream
            .write_with_buffer_source(data)
            .map_err(|e| js_err("write", e))?;
        JsFuture::from(written)
            .await
            .map(|_| ())
            .map_err(|e| js_err("write", e))
    }

    /// Closes the file and returns it for reading, with where it is stored.
    pub async fn finish(self) -> Result<(web_sys::File, StoredFile), String> {
        let stream: &WritableStream = self.stream.unchecked_ref();
        if let Err(e) = JsFuture::from(stream.close()).await {
            self.remove().await;
            return Err(js_err("write", e));
        }
        let file = JsFuture::from(self.handle.get_file())
            .await
            .map_err(|e| js_err("read back", e))?
            .unchecked_into();
        Ok((file, self.stored))
    }

    /// Stops writing and deletes what was written.
    pub async fn discard(self) {
        let stream: &WritableStream = self.stream.unchecked_ref();
        let _ = JsFuture::from(stream.abort()).await;
        self.remove().await;
    }

    async fn remove(&self) {
        let (dir, name) = &self.made;
        let _ = JsFuture::from(opfs_audio_remove(dir, name)).await;
    }
}

/// Deletes a file that [`Writer::finish`] returned, or a recording's folder.
pub async fn delete(file: &StoredFile) {
    if is_lost(&file.tab) {
        return;
    }
    if let Ok(tab) = dir_of(&file.tab).await {
        let lock = format!("{LOCK_PREFIX}{}", file.tab);
        let _ = JsFuture::from(opfs_audio_remove_folder(&tab, &file.folder, &lock)).await;
    }
}

/// Stored files that belong together. They are deleted when it is dropped.
#[derive(Default)]
pub struct StoredFiles {
    files: RefCell<Vec<StoredFile>>,
    settled: Cell<bool>,
    /// See [`StoredFiles::mark_kept`].
    kept: Cell<bool>,
    /// When the last download that reads them began (ms).
    download_began: Cell<Option<f64>>,
}

impl StoredFiles {
    pub fn of(file: StoredFile) -> Rc<Self> {
        let files = Self::default();
        files.add(file);
        Rc::new(files)
    }

    pub fn add(&self, file: StoredFile) {
        self.files.borrow_mut().push(file);
    }

    /// The folder of a recording's files. The first call makes one.
    pub async fn folder(&self) -> StoredFile {
        let known = self.files.borrow().first().cloned();
        if let Some(folder) = known {
            return folder;
        }
        let tab = tab().await;
        // Another call can have made one since.
        let mut files = self.files.borrow_mut();
        if files.is_empty() {
            files.push(StoredFile {
                tab,
                folder: new_folder(),
            });
        }
        files[0].clone()
    }

    /// The next page need not bring back the recording in these files: the user has it
    /// somewhere else now, or has closed it.
    pub fn settle(&self) {
        self.settled.set(true);
        let files = self.files.borrow().clone();
        wasm_bindgen_futures::spawn_local(async move {
            for file in &files {
                until_ours(&file.tab).await;
                remove_file(file, MARK).await;
            }
        });
    }

    /// All of the recording is in these files, so that the next page can bring it back.
    pub fn mark_kept(&self) {
        self.kept.set(true);
        KEPT.with(|kept| kept.clone()).notify();
    }

    pub fn is_settled(&self) -> bool {
        self.settled.get()
    }

    /// Leaves the files where they are when this is dropped, for the next page.
    pub fn leave(&self) {
        self.files.borrow_mut().clear();
    }
}

impl Drop for StoredFiles {
    fn drop(&mut self) {
        let files = std::mem::take(&mut *self.files.borrow_mut());
        if !files.is_empty() {
            wasm_bindgen_futures::spawn_local(async move {
                for file in &files {
                    until_ours(&file.tab).await;
                    delete(file).await;
                }
            });
        }
    }
}

/// The browser gives no sign when a download of a stored file ends. The files of an
/// entry that is closed this soon after a download began stay this much longer.
const DOWNLOAD_MS: f64 = 15.0 * 60_000.0;

/// The stored files of an entry in the file list.
struct EntryFiles {
    file_id: u64,
    files: Rc<StoredFiles>,
    /// The entry has its sound in memory. The files are only for the next page.
    is_copy: bool,
}

thread_local! {
    static OF_ENTRIES: RefCell<Vec<EntryFiles>> = const { RefCell::new(Vec::new()) };
}

/// Entry `file_id` of the file list reads its sound from `files`: they are kept
/// until it is closed.
pub fn keep_for_entry(file_id: u64, files: Rc<StoredFiles>) {
    keep(file_id, files, false);
}

/// `files` are a copy of the recording in entry `file_id`, which is not saved: they are
/// kept until it is saved or closed.
pub fn keep_copy_for_entry(file_id: u64, files: Rc<StoredFiles>) {
    keep(file_id, files, true);
}

fn keep(file_id: u64, files: Rc<StoredFiles>, is_copy: bool) {
    OF_ENTRIES.with(|e| {
        let mut entries = e.borrow_mut();
        if !entries.iter().any(|e| Rc::ptr_eq(&e.files, &files)) {
            entries.push(EntryFiles {
                file_id,
                files,
                is_copy,
            });
        }
    });
    KEPT.with(|kept| kept.clone()).notify();
}

/// Whether the recording in entry `file_id` comes back at the next visit if the user
/// does nothing with it. Reactive.
pub fn is_kept(file_id: u64) -> bool {
    KEPT.with(|kept| kept.clone()).track();
    let files = files_of(file_id);
    files.iter().any(|f| f.kept.get() && !f.is_settled())
}

/// The stored files of entry `file_id`. A task that reads the entry's sound for some
/// time holds them, so that closing the entry does not delete them under it.
pub fn files_of(file_id: u64) -> Vec<Rc<StoredFiles>> {
    OF_ENTRIES.with(|e| {
        let entries = e.borrow();
        let of_file = entries.iter().filter(|e| e.file_id == file_id);
        of_file.map(|e| e.files.clone()).collect()
    })
}

/// The recording in entry `file_id` was downloaded, or Drive has all of it.
pub fn recording_saved(file_id: u64) {
    for files in files_of(file_id) {
        files.settle();
    }
    let copies: Vec<EntryFiles> = OF_ENTRIES.with_borrow_mut(|entries| {
        entries
            .extract_if(.., |e| e.file_id == file_id && e.is_copy)
            .collect()
    });
    // Deletes them.
    drop(copies);
}

/// Tells the next page load that the browser is downloading a file of this page's
/// folders, which it goes on with when the tab is closed or loaded again.
pub fn note_download() {
    let own = TAB.with_borrow(|t| t.as_ref().map(|(tab, _)| tab.clone()));
    let taken = OTHER_TABS.with_borrow(|tabs| tabs.taken.clone());
    let now = js_sys::Date::now().to_string();
    for tab in own.into_iter().chain(taken) {
        crate::settings::set_raw(&format!("{LOCK_PREFIX}{tab}"), &now);
    }
}

/// The browser has started to download a file that is made of `files`: keeps them
/// for a while, also when their entry is closed.
pub fn keep_for_download(files: Rc<StoredFiles>) {
    note_download();
    wasm_bindgen_futures::spawn_local(async move {
        crate::web_util::sleep_ms(DOWNLOAD_MS as i32).await;
        drop(files);
    });
}

/// The browser starts to download the file of entry `file_id`.
pub fn download_began(file_id: u64) {
    note_download();
    for files in files_of(file_id) {
        files.download_began.set(Some(js_sys::Date::now()));
    }
}

/// Call when entry `file_id` leaves the file list: deletes the files that it has
/// in the browser's storage.
pub fn entry_closed(file_id: u64) {
    let (closed, open) = OF_ENTRIES.with(|e| {
        let entries = std::mem::take(&mut *e.borrow_mut());
        entries
            .into_iter()
            .partition::<Vec<_>, _>(|e| e.file_id == file_id)
    });
    OF_ENTRIES.with(|e| *e.borrow_mut() = open);
    for entry in closed {
        let began = entry.files.download_began.get();
        let since = began.map(|t| js_sys::Date::now() - t);
        entry.files.settle();
        if since.is_some_and(|s| s < DOWNLOAD_MS) {
            keep_for_download(entry.files);
        }
    }
}
