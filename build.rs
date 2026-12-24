use std::path::Path;
use std::process::Command;

/// Standard output of a git command, or None when it fails or prints nothing.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// Passes the app's version to `src/version.rs` as `OVERSAMPLE_VERSION`.
/// `src-tauri/build.rs` does the same for the desktop app.
fn app_version() {
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        "0.0.0",
        "leave the version in Cargo.toml at 0.0.0 and run scripts/bump-version.sh instead"
    );
    const CONF: &str = "src-tauri/tauri.conf.json";
    println!("cargo:rerun-if-changed={CONF}");
    let conf = std::fs::read_to_string(CONF).expect("read src-tauri/tauri.conf.json");
    let version = conf
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("\"version\": \"")?
                .split('"')
                .next()
        })
        .expect("a line with \"version\" in src-tauri/tauri.conf.json");
    println!("cargo:rustc-env=OVERSAMPLE_VERSION={version}");
}

/// Passes the commit hash to the About dialog as `GIT_HASH`.
///
/// Cargo compiles the whole app again each time this script runs, and it runs
/// the script on every build if a `rerun-if-changed` path does not exist. In
/// a git worktree `.git` is a file, so `.git/HEAD` does not exist there: ask
/// git for the path, and print only paths that exist.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    app_version();

    // Tests and `cargo check` have no use for the hash. Without it, a commit
    // does not make them compile the app again.
    if std::env::var("PROFILE").as_deref() == Ok("debug") {
        println!("cargo:rustc-env=GIT_HASH=debug");
        return;
    }

    let hash = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=GIT_HASH={hash}");

    // Git adds a line to logs/HEAD at each commit and checkout. Every worktree
    // has its own, so a commit in another worktree does not count here.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        if Path::new(&log).exists() {
            println!("cargo:rerun-if-changed={log}");
        }
    }
}
