//! Optional copies of annotation (.batm) files, project (.batproj) files and
//! recordings in the user's Google Drive. The desktop app copies recordings
//! only.
//!
//! - `rules`: the comparison of a local copy and a Drive copy (pure, tested).
//! - `google_auth`: sign-in state and access tokens from the Oversample API.
//! - `drive`: a thin client for the Drive REST API.
//! - `sync`: when to compare, upload and download, and the state the settings
//!   block shows.
//! - `recordings`: the uploads of recordings made in the app.
//! - `drive_library`: the list of the recordings in Drive, and opening them.
//! - `native_uploads`: on Android, the recordings that the app uploads by itself.

pub mod drive;
pub mod drive_library;
pub mod google_auth;
pub mod http;
pub mod native_uploads;
pub mod recordings;
pub mod rules;
pub mod store;
pub mod sync;
