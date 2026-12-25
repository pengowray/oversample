//! Google sign-in, from one of three providers:
//!
//! - Web: the Oversample API keeps the Google sign-in (a cookie on its own
//!   site) and hands out short-lived Drive access tokens.
//! - Desktop: the app's own Rust side signs in through the system browser
//!   (`src-tauri/src/google_auth.rs`) and hands out access tokens through
//!   Tauri commands. Builds with no client id report the feature as
//!   unavailable.
//! - Android: Google Play services signs in (`GoogleAuthPlugin.kt`, the
//!   `google-auth` plugin) and hands out access tokens. Phones without Play
//!   services report the feature as unavailable.
//!
//! Desktop and Android ("native") answer with the same shapes, so the code
//! below treats them alike apart from the command names.
//!
//! The app keeps the current access token in memory only, never in
//! localStorage, and asks for a new one shortly before it expires or when
//! Drive answers 401.

use super::http::{self, Request};
use crate::web_util::within;
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsValue;

/// Header the API asks for on its POST routes, so that a plain form on
/// another site cannot call them.
const REQUEST_HEADER: &str = "X-Oversample-Request";

/// Ask for a new token this long before the current one expires.
const RENEW_MARGIN_MS: f64 = 60_000.0;

/// The longest that a renewal may take. Every request to Drive waits for it.
const RENEWAL_LIMIT_MS: i32 = 30_000;

/// Where sign-in and tokens come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Web,
    Desktop,
    Android,
}

impl Provider {
    /// Signs in inside the app (desktop or Android), not through the API.
    pub fn is_native(self) -> bool {
        self != Provider::Web
    }
}

thread_local! {
    static TOKEN: RefCell<Option<Token>> = const { RefCell::new(None) };
    /// The account of the running session (see [`expect_account`]).
    static ACCOUNT: RefCell<Option<String>> = const { RefCell::new(None) };
    static PROVIDER: Cell<Provider> = const { Cell::new(Provider::Web) };
    /// Drive refused the last token: the next renewal must get a new one from
    /// the native side, not its cached one.
    static FORCE_RENEW: Cell<bool> = const { Cell::new(false) };
    /// The renewal that is running.
    static RENEWAL: RefCell<Option<Renewal>> = const { RefCell::new(None) };
    static RENEWALS: Cell<u64> = const { Cell::new(0) };
}

struct Renewal {
    number: u64,
    /// Everyone who asked for a token since it began.
    waiting: Vec<oneshot::Sender<Result<String, TokenError>>>,
}

/// Choose the provider (once, at start).
pub fn set_provider(p: Provider) {
    PROVIDER.with(|c| c.set(p));
}

pub fn provider() -> Provider {
    PROVIDER.with(|c| c.get())
}

struct Token {
    value: String,
    expires_at_ms: f64,
}

fn base() -> String {
    crate::xc_client::proxy_base()
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// The sign-in state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub signed_in: bool,
    /// The sign-in is kept after the app closes. Always true on the web;
    /// false on a desktop with no credential store.
    pub persistent: bool,
}

/// The native commands, by their desktop names.
#[derive(Clone, Copy)]
enum Cmd {
    Status,
    SignIn,
    CancelSignIn,
    AccessToken,
    SignOut,
}

impl Cmd {
    fn name(self, provider: Provider) -> &'static str {
        match (provider, self) {
            (Provider::Android, Cmd::Status) => "plugin:google-auth|status",
            (Provider::Android, Cmd::SignIn) => "plugin:google-auth|signIn",
            (Provider::Android, Cmd::CancelSignIn) => "plugin:google-auth|cancelSignIn",
            (Provider::Android, Cmd::AccessToken) => "plugin:google-auth|accessToken",
            (Provider::Android, Cmd::SignOut) => "plugin:google-auth|signOut",
            (_, Cmd::Status) => "google_status",
            (_, Cmd::SignIn) => "google_sign_in",
            (_, Cmd::CancelSignIn) => "google_sign_in_cancel",
            (_, Cmd::AccessToken) => "google_access_token",
            (_, Cmd::SignOut) => "google_sign_out",
        }
    }
}

/// Call a native command; `Err` holds its error code ("signed_out",
/// "cancelled", ...), or "unavailable" when the command does not exist.
/// Desktop commands fail with the code; the Android plugin answers
/// `{ "error": code }`.
async fn native<T: serde::de::DeserializeOwned>(cmd: Cmd, args: JsValue) -> Result<T, String> {
    let v = crate::tauri_bridge::tauri_invoke_js(cmd.name(provider()), &args)
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| "unavailable".into()))?;
    if let Some(code) = js_sys::Reflect::get(&v, &"error".into())
        .ok()
        .and_then(|e| e.as_string())
    {
        return Err(code);
    }
    serde_wasm_bindgen::from_value(v).map_err(|_| "failed".into())
}

fn no_args() -> JsValue {
    js_sys::Object::new().into()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeStatus {
    available: bool,
    signed_in: bool,
    persistent: bool,
}

/// [`ask_status`], with "no answer" as `None` too.
pub async fn status() -> Option<Status> {
    ask_status().await.ok().flatten()
}

/// Whether Google sign-in is offered, and the sign-in state. `None` means
/// the feature is unavailable: on the web the route is missing or the server
/// has no Google set-up; on the desktop no client id is baked in; on Android
/// there is no Google Play services. An error: the server did not answer.
pub async fn ask_status() -> Result<Option<Status>, http::NoResponse> {
    if provider().is_native() {
        let s = native::<NativeStatus>(Cmd::Status, no_args()).await.ok();
        return Ok(s.filter(|s| s.available).map(|s| Status {
            signed_in: s.signed_in,
            persistent: s.persistent,
        }));
    }
    #[derive(serde::Deserialize)]
    struct WebStatus {
        #[serde(default)]
        configured: bool,
        #[serde(default)]
        signed_in: bool,
    }
    let url = format!("{}/google/status", base());
    let mut req = Request::new("GET", &url);
    req.with_cookies = true;
    let reply = http::send(req).await?;
    if reply.status >= 500 {
        return Err(http::NoResponse);
    }
    if !reply.ok() {
        return Ok(None);
    }
    let status = serde_json::from_str::<WebStatus>(&reply.body).ok();
    Ok(status.filter(|s| s.configured).map(|s| Status {
        signed_in: s.signed_in,
        persistent: true,
    }))
}

/// Why no access token could be had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenError {
    /// Not signed in (or Google access was withdrawn).
    SignedOut,
    /// No answer, or an answer that is not a token.
    Unreachable,
}

/// A Drive access token: the cached one, or a new one. Several requests can
/// need a new one at the same time. They all wait for one renewal.
pub async fn access_token() -> Result<String, TokenError> {
    let cached = TOKEN.with(|t| {
        t.borrow()
            .as_ref()
            .filter(|t| t.expires_at_ms - now_ms() > RENEW_MARGIN_MS)
            .map(|t| t.value.clone())
    });
    if let Some(token) = cached {
        return Ok(token);
    }
    let (tx, rx) = oneshot::channel();
    let started = RENEWAL.with(|r| {
        let mut running = r.borrow_mut();
        if let Some(running) = running.as_mut() {
            running.waiting.push(tx);
            return None;
        }
        let number = RENEWALS.get() + 1;
        RENEWALS.set(number);
        *running = Some(Renewal {
            number,
            waiting: vec![tx],
        });
        Some(number)
    });
    if let Some(number) = started {
        // A task of its own, so that it ends also when nobody waits any more.
        wasm_bindgen_futures::spawn_local(renew(number));
    }
    // No answer: the session ended (`end_session`).
    rx.await.unwrap_or(Err(TokenError::SignedOut))
}

fn is_running(number: u64) -> bool {
    RENEWAL.with(|r| r.borrow().as_ref().is_some_and(|r| r.number == number))
}

async fn renew(number: u64) {
    let result = loop {
        let force = FORCE_RENEW.replace(false);
        let result = within(RENEWAL_LIMIT_MS, new_token(force))
            .await
            .unwrap_or(Err(TokenError::Unreachable));
        // Drive refused the old token in the meantime, and the native side can
        // have answered with the same one.
        if result.is_ok() && !force && FORCE_RENEW.get() && is_running(number) {
            continue;
        }
        break result;
    };
    // A token of a session that has ended is not kept for the next one.
    let Some(ended) = RENEWAL.with(|r| r.borrow_mut().take_if(|r| r.number == number)) else {
        return;
    };
    let answer = result.map(|token| {
        let value = token.value.clone();
        TOKEN.with(|t| *t.borrow_mut() = Some(token));
        value
    });
    for caller in ended.waiting {
        let _ = caller.send(answer.clone());
    }
}

async fn new_token(force: bool) -> Result<Token, TokenError> {
    let (value, expires_in) = match provider() {
        Provider::Desktop | Provider::Android => native_token(force).await?,
        Provider::Web => web_token().await?,
    };
    if provider() == Provider::Web && !is_expected(&value).await? {
        log::warn!("Another Google account is signed in now");
        return Err(TokenError::SignedOut);
    }
    let lifetime_ms = if expires_in > 0.0 {
        expires_in * 1000.0
    } else {
        // No lifetime given: assume Google's usual hour.
        3_600_000.0
    };
    Ok(Token {
        value,
        expires_at_ms: now_ms() + lifetime_ms,
    })
}

/// The session's account (its Drive `permissionId`). On the web the sign-in is
/// shared by all tabs, and another tab can change its account: a new token for
/// another account then ends the session, so that nothing goes to the wrong
/// Drive.
pub(super) fn expect_account(id: &str) {
    ACCOUNT.with(|a| *a.borrow_mut() = Some(id.to_string()));
}

async fn is_expected(token: &str) -> Result<bool, TokenError> {
    let Some(expected) = ACCOUNT.with(|a| a.borrow().clone()) else {
        return Ok(true);
    };
    let owner = super::drive::owner_of(token)
        .await
        .map_err(|_| TokenError::Unreachable)?;
    Ok(owner == expected)
}

async fn native_token(force: bool) -> Result<(String, f64), TokenError> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        access_token: String,
        expires_in: f64,
    }
    let args = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&args, &"force".into(), &JsValue::from_bool(force));
    match native::<Reply>(Cmd::AccessToken, args.into()).await {
        Ok(r) => Ok((r.access_token, r.expires_in)),
        Err(code) if code == "signed_out" || code == "unavailable" => Err(TokenError::SignedOut),
        Err(_) => Err(TokenError::Unreachable),
    }
}

async fn web_token() -> Result<(String, f64), TokenError> {
    #[derive(serde::Deserialize)]
    struct Reply {
        access_token: String,
        #[serde(default)]
        expires_in: f64,
    }
    let url = format!("{}/google/token", base());
    let mut req = Request::new("POST", &url).header(REQUEST_HEADER, "1");
    req.with_cookies = true;
    let reply = http::send(req).await.map_err(|_| TokenError::Unreachable)?;
    if reply.status == 401 {
        drop_token();
        return Err(TokenError::SignedOut);
    }
    if !reply.ok() {
        return Err(TokenError::Unreachable);
    }
    let parsed: Reply = serde_json::from_str(&reply.body).map_err(|_| TokenError::Unreachable)?;
    Ok((parsed.access_token, parsed.expires_in))
}

/// Drive refused the token `refused`: the next request gets a new one, also from
/// the native side. Nothing happens when a newer token is cached already, because
/// another request that was refused at the same time had it renewed.
pub fn forget_token(refused: &str) {
    let current = TOKEN.with(|t| t.borrow().as_ref().is_some_and(|t| t.value == refused));
    if current {
        drop_token();
    }
}

/// [`forget_token`] for any token, when it is not known which one was refused.
pub(super) fn drop_token() {
    TOKEN.with(|t| *t.borrow_mut() = None);
    FORCE_RENEW.with(|c| c.set(true));
}

/// The session ended. Whoever waits for a token gets [`TokenError::SignedOut`].
pub(super) fn end_session() {
    drop_token();
    ACCOUNT.with(|a| *a.borrow_mut() = None);
    RENEWAL.with(|r| r.borrow_mut().take());
}

/// End the sign-in: on the web the server forgets it; on the desktop the
/// app revokes its access and deletes the stored sign-in (Android: through
/// Play services). Returns whether that was done.
pub async fn logout() -> bool {
    TOKEN.with(|t| *t.borrow_mut() = None);
    if provider().is_native() {
        // Android's reply carries no fields, so it is read as a unit only
        // when it is not an error.
        return native::<serde::de::IgnoredAny>(Cmd::SignOut, no_args())
            .await
            .is_ok();
    }
    let url = format!("{}/google/logout", base());
    let mut req = Request::new("POST", &url).header(REQUEST_HEADER, "1");
    req.with_cookies = true;
    http::send(req).await.is_ok()
}

/// The page that starts the Google sign-in, for a pop-up window (web).
pub fn login_url() -> String {
    let origin = web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default();
    format!("{}/google/login?origin={}", base(), http::encode(&origin))
}

/// How a native sign-in ended without signing in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInEnd {
    /// The user pressed Cancel in the app.
    Cancelled,
    /// The user declined on Google's page (Android: closed Google's screen).
    Denied,
    /// Android: Google does not know the app's package name and signing key.
    NotRegistered,
    /// The browser did not come back within the time limit.
    TimedOut,
    /// Anything else (no network, a refused request).
    Failed,
}

/// Native: open Google's sign-in (desktop: the system browser; Android:
/// Play services' account and consent screen) and wait until it ends.
pub async fn native_sign_in() -> Result<Status, SignInEnd> {
    match native::<NativeStatus>(Cmd::SignIn, no_args()).await {
        Ok(s) => Ok(Status {
            signed_in: s.signed_in,
            persistent: s.persistent,
        }),
        Err(code) => Err(match code.as_str() {
            "cancelled" => SignInEnd::Cancelled,
            "denied" => SignInEnd::Denied,
            "not_registered" => SignInEnd::NotRegistered,
            "timed_out" => SignInEnd::TimedOut,
            _ => SignInEnd::Failed,
        }),
    }
}

/// Android: tell Play services which Google account signed in (the email
/// Drive reports), so that token renewal and sign-out ask that account on a
/// phone with several. Google's own reply does not name the account when
/// only `drive.file` is asked for. The uploads of recordings start with
/// `account_id`, its Drive `permissionId`. Does nothing elsewhere.
pub fn remember_account(email: &str, account_id: &str) {
    if provider() != Provider::Android {
        return;
    }
    let args = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&args, &"email".into(), &JsValue::from_str(email));
    let _ = js_sys::Reflect::set(&args, &"accountId".into(), &JsValue::from_str(account_id));
    let turn = super::native_uploads::turn();
    wasm_bindgen_futures::spawn_local(async move {
        let _turn = turn.await;
        let _ = crate::tauri_bridge::tauri_invoke_js("plugin:google-auth|setAccount", &args.into())
            .await;
    });
}

/// Native: stop a sign-in that is still waiting.
pub fn native_cancel_sign_in() {
    let cmd = Cmd::CancelSignIn.name(provider());
    wasm_bindgen_futures::spawn_local(async move {
        let _ = crate::tauri_bridge::tauri_invoke_js(cmd, &no_args()).await;
    });
}
