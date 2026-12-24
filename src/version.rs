//! The app's version, from `src-tauri/tauri.conf.json` through `build.rs`.
//!
//! `CARGO_PKG_VERSION` is always 0.0.0 here. Cargo compiles a package from
//! scratch when the version in its `Cargo.toml` changes, and this app's
//! version changes many times a day.

pub const APP_VERSION: &str = env!("OVERSAMPLE_VERSION");
