//! Audio files the app makes itself and is too large to hold in memory,
//! written to the browser's Origin Private File System a piece at a time.
//! The denoised copy of a long recording is one (`crate::denoise`), and the
//! pieces of a long recording that is being made are others
//! (`crate::audio::long_recording`).
//!
//! The files are working copies, not saved documents: the file list is not
//! kept between visits, so a file is deleted when its entry in the file list
//! is closed, and what a closed tab left behind is deleted by the next tab
//! that writes a file.
//!
//! Layout: `oversample-audio/<tab>/<n>/<file name>`. Each file has a folder
//! of its own so that it keeps its real name, which the file list shows. Each
//! tab holds a Web Lock named after its folder for as long as it is open, and
//! a tab deletes the folders whose lock nobody holds.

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
const WORKER_URL: &str = concat!("opfs-writer.js?v=", env!("OVERSAMPLE_VERSION"));

// Defined in js/app-glue.js.
#[wasm_bindgen]
extern "C" {
    fn opfs_audio_has_storage() -> bool;
    fn opfs_audio_supported() -> bool;
    fn opfs_audio_write(
        url: &str,
        path: &js_sys::Array,
        bytes: &js_sys::Uint8Array,
    ) -> js_sys::Promise;
    fn opfs_audio_hold_lock(name: &str) -> js_sys::Promise;
    fn opfs_audio_sweep(
        dir: &FileSystemDirectoryHandle,
        prefix: &str,
        own: &str,
        download_ms: f64,
    ) -> js_sys::Promise;
    fn opfs_audio_remove(dir: &FileSystemDirectoryHandle, name: &str) -> js_sys::Promise;
    fn opfs_audio_free_bytes() -> js_sys::Promise;
}

thread_local! {
    /// This tab's folder name, and a promise that is kept once the tab holds its
    /// lock and old folders are gone.
    static TAB: RefCell<Option<(String, js_sys::Promise)>> = const { RefCell::new(None) };
    /// Numbers the files this tab has written.
    static NEXT_FILE: Cell<u32> = const { Cell::new(0) };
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

/// Bytes the site may still store. `None` when the browser does not say.
/// What closed tabs left behind is deleted first, so it does not count.
pub async fn free_bytes() -> Option<u64> {
    let _ = tab_dir().await;
    let bytes = JsFuture::from(opfs_audio_free_bytes())
        .await
        .ok()?
        .as_f64()?;
    (bytes >= 0.0).then_some(bytes as u64)
}

fn js_err(what: &str, e: JsValue) -> String {
    let message = e
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .unwrap_or_else(|| format!("{e:?}"));
    format!("{what}: {message}")
}

/// The name of this tab's folder. The first call takes the tab's lock and deletes
/// the folders of tabs that have closed.
async fn tab() -> String {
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
                    if let Ok(root) = crate::opfs::get_opfs_subdir(AUDIO_DIR).await {
                        let sweep = opfs_audio_sweep(&root, LOCK_PREFIX, &own, DOWNLOAD_MS);
                        let _ = JsFuture::from(sweep).await;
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

/// This tab's folder.
async fn tab_dir() -> Result<FileSystemDirectoryHandle, String> {
    let tab = tab().await;
    let root = crate::opfs::get_opfs_subdir(AUDIO_DIR).await?;
    let opts = web_sys::FileSystemGetDirectoryOptions::new();
    opts.set_create(true);
    Ok(
        JsFuture::from(root.get_directory_handle_with_options(&tab, &opts))
            .await
            .map_err(|e| js_err("storage folder", e))?
            .unchecked_into(),
    )
}

/// The name of a new folder in this tab's folder, for one file.
fn new_folder() -> String {
    NEXT_FILE.with(|n| {
        n.set(n.get() + 1);
        n.get().to_string()
    })
}

/// Writes `bytes` to the new file `name`, in a worker where the browser can, so that
/// it goes on while the page is busy. Returns the file, and where it is stored.
pub async fn write_file(
    name: &str,
    bytes: &js_sys::Uint8Array,
) -> Result<(web_sys::File, StoredFile), String> {
    let folder = new_folder();
    let path = [AUDIO_DIR, &tab().await, &folder, name].map(JsValue::from_str);
    let path = js_sys::Array::from_iter(path);
    let e = match JsFuture::from(opfs_audio_write(WORKER_URL, &path, bytes)).await {
        Ok(file) => return Ok((file.unchecked_into(), StoredFile { folder })),
        Err(e) => js_err("write", e),
    };
    delete(&StoredFile { folder }).await;
    if !supported() {
        return Err(e);
    }
    log::warn!("File written by the page: {e}");
    let writer = Writer::create(name).await?;
    if let Err(e) = writer.write(bytes).await {
        writer.discard().await;
        return Err(e);
    }
    writer.finish().await
}

/// Where a written file is, for [`delete`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    /// The file's own folder inside this tab's folder.
    folder: String,
}

/// A file being written. [`Writer::finish`] keeps it and [`Writer::discard`]
/// deletes it; a writer that is dropped leaves its folder for the next sweep.
pub struct Writer {
    tab: FileSystemDirectoryHandle,
    folder: String,
    handle: FileSystemFileHandle,
    stream: FileSystemWritableFileStream,
}

impl Writer {
    /// Starts the file `name`.
    pub async fn create(name: &str) -> Result<Writer, String> {
        let tab = tab_dir().await?;
        let folder = new_folder();
        let dir_opts = web_sys::FileSystemGetDirectoryOptions::new();
        dir_opts.set_create(true);
        let dir: FileSystemDirectoryHandle =
            JsFuture::from(tab.get_directory_handle_with_options(&folder, &dir_opts))
                .await
                .map_err(|e| js_err("storage folder", e))?
                .unchecked_into();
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
            tab,
            folder,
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
            let _ = JsFuture::from(opfs_audio_remove(&self.tab, &self.folder)).await;
            return Err(js_err("write", e));
        }
        let file = JsFuture::from(self.handle.get_file())
            .await
            .map_err(|e| js_err("read back", e))?
            .unchecked_into();
        Ok((
            file,
            StoredFile {
                folder: self.folder,
            },
        ))
    }

    /// Stops writing and deletes what was written.
    pub async fn discard(self) {
        let stream: &WritableStream = self.stream.unchecked_ref();
        let _ = JsFuture::from(stream.abort()).await;
        let _ = JsFuture::from(opfs_audio_remove(&self.tab, &self.folder)).await;
    }
}

/// Deletes a file that [`Writer::finish`] or [`write_file`] returned.
pub async fn delete(file: &StoredFile) {
    if let Ok(tab) = tab_dir().await {
        let _ = JsFuture::from(opfs_audio_remove(&tab, &file.folder)).await;
    }
}

/// Stored files that belong together. They are deleted when it is dropped.
#[derive(Default)]
pub struct StoredFiles(RefCell<Vec<StoredFile>>);

impl StoredFiles {
    pub fn of(file: StoredFile) -> Rc<Self> {
        Rc::new(Self(RefCell::new(vec![file])))
    }

    pub fn add(&self, file: StoredFile) {
        self.0.borrow_mut().push(file);
    }
}

impl Drop for StoredFiles {
    fn drop(&mut self) {
        let files = std::mem::take(&mut *self.0.borrow_mut());
        if !files.is_empty() {
            wasm_bindgen_futures::spawn_local(async move {
                for file in &files {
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
    /// When the last download of it began (ms).
    download_began: Option<f64>,
}

thread_local! {
    static OF_ENTRIES: RefCell<Vec<EntryFiles>> = const { RefCell::new(Vec::new()) };
}

/// Entry `file_id` of the file list reads its sound from `files`: they are kept
/// until it is closed.
pub fn keep_for_entry(file_id: u64, files: Rc<StoredFiles>) {
    OF_ENTRIES.with(|e| {
        let mut entries = e.borrow_mut();
        if !entries.iter().any(|e| Rc::ptr_eq(&e.files, &files)) {
            entries.push(EntryFiles {
                file_id,
                files,
                download_began: None,
            });
        }
    });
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

/// Tells the next page load that the browser is downloading a file of this tab's
/// folder, which it goes on with when the tab is closed or loaded again.
pub fn note_download() {
    if let Some(tab) = TAB.with(|t| t.borrow().as_ref().map(|(tab, _)| tab.clone())) {
        let now = js_sys::Date::now().to_string();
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
    OF_ENTRIES.with(|e| {
        for entry in e.borrow_mut().iter_mut().filter(|e| e.file_id == file_id) {
            entry.download_began = Some(js_sys::Date::now());
        }
    });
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
        let since = entry.download_began.map(|t| js_sys::Date::now() - t);
        if since.is_some_and(|s| s < DOWNLOAD_MS) {
            keep_for_download(entry.files);
        }
    }
}

/// At page load: deletes what closed tabs left behind, which can be some GB.
pub fn sweep_at_start() {
    if has_storage() {
        wasm_bindgen_futures::spawn_local(async {
            tab().await;
        });
    }
}
