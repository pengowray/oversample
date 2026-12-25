//! A thin client for the parts of the Google Drive REST API (v3) the app
//! uses. The app has the `drive.file` scope, so Drive shows it only the
//! files and folders it created itself.
//!
//! The app's files are found by their `appProperties`, not by name: Drive
//! allows several files of one name in a folder.
//! - Folders: `osFolder` = `root` (the "Oversample" folder), `annotations`
//!   or `projects`.
//! - Files: `osKind` = `batm` or `batproj`, and `osKey` = the local key
//!   (see `rules::drive_key`).
//! - Recordings: `osKind` = `recording`, with the length and the sample rate
//!   (`rules::upload::Sound`).

use super::google_auth::{self, TokenError};
use super::http::{self, Body, Reply, Request};
use super::rules::upload::{self, PartReply};
use super::sync;
use serde::Deserialize;
use std::collections::BTreeMap;

const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD_API: &str = "https://www.googleapis.com/upload/drive/v3";
const FILE_FIELDS: &str =
    "id,name,createdTime,modifiedTime,headRevisionId,appProperties,webViewLink";
/// The fields of a recording.
const RECORDING_FIELDS: &str = "id,name,size,createdTime,appProperties,webViewLink,trashed";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// Type given to uploaded files, so Drive shows them as text.
const FILE_MIME: &str = "text/yaml";

pub const KIND_PROPERTY: &str = "osKind";
pub const FOLDER_PROPERTY: &str = "osFolder";

/// A Drive file or folder, with the fields the app asks for.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub created_time: String,
    #[serde(default)]
    pub modified_time: String,
    #[serde(default)]
    pub head_revision_id: Option<String>,
    #[serde(default)]
    pub app_properties: BTreeMap<String, String>,
    /// The file or its folder is in the trash.
    #[serde(default)]
    pub trashed: bool,
    /// Asked for with recordings only. Drive gives it as text.
    #[serde(default)]
    size: String,
    /// The file's page in Google Drive.
    #[serde(default)]
    pub web_view_link: Option<String>,
}

impl DriveFile {
    pub fn property(&self, name: &str) -> Option<&str> {
        self.app_properties.get(name).map(String::as_str)
    }

    pub fn size(&self) -> Option<u64> {
        self.size.parse().ok()
    }
}

/// Why a Drive call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveError {
    /// Not signed in any more (the token was refused twice, or the server
    /// would not give one).
    SignedOut,
    /// No answer, a server error or rate limiting: worth trying later.
    Unreachable,
    /// The user's Drive storage is full.
    Full,
    /// Drive refused the request with this status.
    Refused(u16),
}

/// Send a request with the access token. On 401 the token is renewed and the
/// request sent once more.
async fn call(
    method: &str,
    url: &str,
    content_type: Option<&str>,
    body: Option<&str>,
) -> Result<Reply, DriveError> {
    let headers: Vec<(&str, String)> = content_type
        .map(|ct| ("Content-Type", ct.to_string()))
        .into_iter()
        .collect();
    call_with(method, url, &headers, body, &[]).await
}

/// [`call`] with any headers, and the names of the reply's headers to keep.
async fn call_with(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
    read_headers: &[&str],
) -> Result<Reply, DriveError> {
    send_signed_in(|| {
        let mut req = Request::new(method, url);
        for (name, value) in headers {
            req = req.header(name, value.clone());
        }
        if let Some(b) = body {
            req = req.body(b.to_string());
        }
        req.read_headers = read_headers;
        req.keepalive = method != "GET";
        req
    })
    .await
}

/// Send the request that `request` makes, with the access token. On 401 the
/// token is renewed and the request sent once more. When the session ends in
/// the meantime, nothing more is sent: the next token can be another account's.
async fn send_signed_in<'a>(request: impl Fn() -> Request<'a>) -> Result<Reply, DriveError> {
    let session = sync::generation();
    for attempt in 0..2 {
        let token = google_auth::access_token().await.map_err(|e| match e {
            TokenError::SignedOut => DriveError::SignedOut,
            TokenError::Unreachable => DriveError::Unreachable,
        })?;
        if sync::generation() != session {
            return Err(DriveError::SignedOut);
        }
        let req = request().header("Authorization", format!("Bearer {token}"));
        let reply = http::send(req).await.map_err(|_| DriveError::Unreachable)?;
        if reply.status == 401 {
            google_auth::forget_token(&token);
            if attempt == 0 {
                continue;
            }
            return Err(DriveError::SignedOut);
        }
        return classify(reply);
    }
    Err(DriveError::SignedOut)
}

fn classify(reply: Reply) -> Result<Reply, DriveError> {
    match reply.status {
        s if (200..300).contains(&s) => Ok(reply),
        403 if reply.body.contains("storageQuotaExceeded") => Err(DriveError::Full),
        403 if upload::is_rate_limit(&reply.body) => Err(DriveError::Unreachable),
        429 | 500..=599 => Err(DriveError::Unreachable),
        s => Err(DriveError::Refused(s)),
    }
}

fn parse<T: for<'de> Deserialize<'de>>(reply: &Reply) -> Result<T, DriveError> {
    serde_json::from_str(&reply.body).map_err(|e| {
        log::warn!("Google Drive reply not understood: {e}");
        DriveError::Refused(reply.status)
    })
}

/// The signed-in account's email address.
pub async fn account_email() -> Result<String, DriveError> {
    Ok(account().await?.0)
}

/// The signed-in account's email address and its stable Drive id
/// (`permissionId`, which stays the same if the email changes).
pub async fn account() -> Result<(String, String), DriveError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        #[serde(default)]
        email_address: String,
        #[serde(default)]
        permission_id: String,
    }
    #[derive(Deserialize)]
    struct About {
        user: User,
    }
    let url = format!(
        "{API}/about?fields={}",
        http::encode("user(emailAddress,displayName,permissionId)")
    );
    let reply = call("GET", &url, None, None).await?;
    let about: About = parse(&reply)?;
    Ok((about.user.email_address, about.user.permission_id))
}

/// The `permissionId` of the account that access token `token` is for.
pub(super) async fn owner_of(token: &str) -> Result<String, http::NoResponse> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        permission_id: String,
    }
    #[derive(Deserialize)]
    struct About {
        user: User,
    }
    let url = format!("{API}/about?fields={}", http::encode("user(permissionId)"));
    let req = Request::new("GET", &url).header("Authorization", format!("Bearer {token}"));
    let reply = http::send(req).await?;
    let about: About = serde_json::from_str(&reply.body).map_err(|_| http::NoResponse)?;
    Ok(about.user.permission_id)
}

/// A Drive query string literal: in single quotes, with `\` and `'` escaped.
fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn has_property(name: &str, value: &str) -> String {
    format!(
        "appProperties has {{ key={} and value={} }}",
        quoted(name),
        quoted(value)
    )
}

/// Every file matching the query `q`, page by page.
async fn query(q: &str) -> Result<Vec<DriveFile>, DriveError> {
    query_fields(q, FILE_FIELDS).await
}

/// [`query`], asking for the fields `file_fields` of each file.
async fn query_fields(q: &str, file_fields: &str) -> Result<Vec<DriveFile>, DriveError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        #[serde(default)]
        files: Vec<DriveFile>,
        #[serde(default)]
        next_page_token: Option<String>,
    }
    let fields = format!("nextPageToken,files({file_fields})");
    let mut out = Vec::new();
    let mut page_token: Option<String> = None;
    loop {
        let mut url = format!(
            "{API}/files?spaces=drive&pageSize=1000&q={}&fields={}",
            http::encode(q),
            http::encode(&fields)
        );
        if let Some(t) = &page_token {
            url.push_str(&format!("&pageToken={}", http::encode(t)));
        }
        let reply = call("GET", &url, None, None).await?;
        let page: Page = parse(&reply)?;
        out.extend(page.files);
        match page.next_page_token {
            Some(t) if !t.is_empty() => page_token = Some(t),
            _ => break,
        }
    }
    Ok(out)
}

/// The app's files of one kind (`batm` or `batproj`), not in the trash.
pub async fn files_of_kind(kind: &str) -> Result<Vec<DriveFile>, DriveError> {
    query(&format!(
        "{} and trashed=false",
        has_property(KIND_PROPERTY, kind)
    ))
    .await
}

/// The app's files of one kind with the key property `drive_key`.
pub async fn files_with_key(kind: &str, drive_key: &str) -> Result<Vec<DriveFile>, DriveError> {
    query(&format!(
        "{} and {} and trashed=false",
        has_property(KIND_PROPERTY, kind),
        has_property(super::rules::KEY_PROPERTY, drive_key)
    ))
    .await
}

/// The app's folders with `osFolder` = `marker` that this client can see.
/// Creates nothing.
pub async fn find_folders(marker: &str) -> Result<Vec<DriveFile>, DriveError> {
    query(&format!(
        "mimeType={} and {} and trashed=false",
        quoted(FOLDER_MIME),
        has_property(FOLDER_PROPERTY, marker)
    ))
    .await
}

/// The id of the app's folder with `osFolder` = `marker`, creating it (in
/// `parent`, or in My Drive) if there is none. Of several, the oldest is
/// used, so that every device picks the same one.
pub async fn folder(marker: &str, name: &str, parent: Option<&str>) -> Result<String, DriveError> {
    let found = find_folders(marker).await?;
    if let Some(oldest) = found
        .iter()
        .min_by(|a, b| a.created_time.cmp(&b.created_time))
    {
        return Ok(oldest.id.clone());
    }
    let mut meta = serde_json::json!({
        "name": name,
        "mimeType": FOLDER_MIME,
        "appProperties": { FOLDER_PROPERTY: marker },
    });
    if let Some(p) = parent {
        meta["parents"] = serde_json::json!([p]);
    }
    let url = format!("{API}/files?fields={}", http::encode(FILE_FIELDS));
    let reply = call(
        "POST",
        &url,
        Some("application/json; charset=UTF-8"),
        Some(&meta.to_string()),
    )
    .await?;
    let created: DriveFile = parse(&reply)?;
    Ok(created.id)
}

/// A file's current metadata, or `None` if it is gone or in the trash.
pub async fn metadata(id: &str) -> Result<Option<DriveFile>, DriveError> {
    let fields = format!("{FILE_FIELDS},trashed");
    let url = format!(
        "{API}/files/{}?fields={}",
        http::encode(id),
        http::encode(&fields)
    );
    match call("GET", &url, None, None).await {
        Ok(reply) => {
            let file: DriveFile = parse(&reply)?;
            Ok((!file.trashed).then_some(file))
        }
        Err(DriveError::Refused(404)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// A file's content as text.
pub async fn download(id: &str) -> Result<String, DriveError> {
    let url = format!("{API}/files/{}?alt=media", http::encode(id));
    Ok(call("GET", &url, None, None).await?.body)
}

/// The content of one earlier revision of a file, or `None` if Drive no
/// longer keeps it (old revisions of uploaded files are removed after a
/// while).
pub async fn revision(id: &str, revision_id: &str) -> Result<Option<String>, DriveError> {
    let url = format!(
        "{API}/files/{}/revisions/{}?alt=media",
        http::encode(id),
        http::encode(revision_id)
    );
    match call("GET", &url, None, None).await {
        Ok(reply) => Ok(Some(reply.body)),
        Err(DriveError::Refused(404)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The text of a multipart upload: JSON metadata, then the file content.
pub fn multipart_body(boundary: &str, metadata_json: &str, content: &str) -> String {
    format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata_json}\r\n\
         --{boundary}\r\nContent-Type: {FILE_MIME}; charset=UTF-8\r\n\r\n{content}\r\n--{boundary}--"
    )
}

/// A boundary that does not occur in `content`.
fn boundary_for(content: &str) -> String {
    let mut n = 0u32;
    loop {
        let b = format!("oversample-part-{n}");
        if !content.contains(&b) {
            return b;
        }
        n += 1;
    }
}

async fn upload(
    method: &str,
    url_path: &str,
    metadata: serde_json::Value,
    content: &str,
) -> Result<DriveFile, DriveError> {
    let boundary = boundary_for(content);
    let body = multipart_body(&boundary, &metadata.to_string(), content);
    let url = format!(
        "{UPLOAD_API}/{url_path}?uploadType=multipart&fields={}",
        http::encode(FILE_FIELDS)
    );
    let reply = call(
        method,
        &url,
        Some(&format!("multipart/related; boundary={boundary}")),
        Some(&body),
    )
    .await?;
    parse(&reply)
}

/// Create a file named `name` in folder `parent`.
pub async fn create(
    parent: &str,
    name: &str,
    properties: &BTreeMap<String, String>,
    content: &str,
) -> Result<DriveFile, DriveError> {
    let meta = serde_json::json!({
        "name": name,
        "mimeType": FILE_MIME,
        "parents": [parent],
        "appProperties": properties,
    });
    upload("POST", "files", meta, content).await
}

/// Replace the content of file `id` (and set its name and properties).
pub async fn update(
    id: &str,
    name: &str,
    properties: &BTreeMap<String, String>,
    content: &str,
) -> Result<DriveFile, DriveError> {
    let meta = serde_json::json!({
        "name": name,
        "appProperties": properties,
    });
    upload(
        "PATCH",
        &format!("files/{}", http::encode(id)),
        meta,
        content,
    )
    .await
}

// ── Recordings: uploads in parts (see `rules::upload`) ──────────────────

const WAV_MIME: &str = "audio/wav";

/// Property of an uploaded recording that names its entry in the upload queue,
/// so that the app finds a file whose upload ended without an answer.
const UPLOAD_PROPERTY: &str = "osUpload";
const RECORDING_KIND: &str = "recording";

/// The recording that queue entry `upload_id` made in Drive, if it is there.
pub async fn uploaded(upload_id: &str) -> Result<Option<DriveFile>, DriveError> {
    let q = format!(
        "{} and trashed=false",
        has_property(UPLOAD_PROPERTY, upload_id)
    );
    let found = query_fields(&q, RECORDING_FIELDS).await?;
    Ok(found.into_iter().next())
}

/// Start the upload of queue entry `upload_id`: a WAV of `size` bytes, as the
/// new file `name` in folder `parent`. Returns the address for its parts.
pub async fn start_upload(
    upload_id: &str,
    parent: &str,
    name: &str,
    size: u64,
    sound: Option<upload::Sound>,
) -> Result<String, DriveError> {
    let mut meta = serde_json::json!({
        "name": name,
        "mimeType": WAV_MIME,
        "parents": [parent],
        "appProperties": { KIND_PROPERTY: RECORDING_KIND, UPLOAD_PROPERTY: upload_id },
    });
    for (key, value) in sound.iter().flat_map(|s| s.properties()) {
        meta["appProperties"][key] = value.into();
    }
    let url = format!(
        "{UPLOAD_API}/files?uploadType=resumable&fields={}",
        http::encode(RECORDING_FIELDS)
    );
    let headers = [
        (
            "Content-Type",
            "application/json; charset=UTF-8".to_string(),
        ),
        ("X-Upload-Content-Type", WAV_MIME.to_string()),
        ("X-Upload-Content-Length", size.to_string()),
    ];
    let reply = call_with(
        "POST",
        &url,
        &headers,
        Some(&meta.to_string()),
        &["Location"],
    )
    .await?;
    reply.header("Location").map(str::to_string).ok_or_else(|| {
        log::warn!("Google Drive: an upload was started, but its address can't be read");
        DriveError::Refused(reply.status)
    })
}

/// Send one part to the upload's address, or with no `part` ask how much
/// Drive has. `range` is the request's `Content-Range`. The address alone
/// gives the right to upload, so no access token is sent. The text is the
/// file's details once it is complete (see [`uploaded_from`]). `signal` stops
/// the request; Drive can have all of the part even then.
pub async fn send_part(
    session_url: &str,
    range: String,
    part: Option<Body>,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<(PartReply, String), http::NoResponse> {
    let mut req = Request::new("PUT", session_url).header("Content-Range", range);
    req.body = part;
    req.signal = signal;
    req.read_headers = &["Range"];
    let reply = http::send(req).await?;
    let meaning = upload::part_reply(reply.status, reply.header("Range"), &reply.body);
    Ok((meaning, reply.body))
}

/// The details in the answer to an upload's last part.
pub fn uploaded_from(body: &str) -> Option<DriveFile> {
    serde_json::from_str(body).ok()
}

/// The recordings that the app saved to Drive, not in the trash. They are found
/// by what they are, not by their folder: the user can move them.
pub async fn recordings() -> Result<Vec<DriveFile>, DriveError> {
    let q = format!(
        "{} and trashed=false",
        has_property(KIND_PROPERTY, RECORDING_KIND)
    );
    query_fields(&q, RECORDING_FIELDS).await
}

/// The details of the recording that is file `id`.
pub async fn recording(id: &str) -> Result<DriveFile, DriveError> {
    let url = format!(
        "{API}/files/{}?fields={}",
        http::encode(id),
        http::encode(RECORDING_FIELDS)
    );
    parse(&call("GET", &url, None, None).await?)
}

/// `len` bytes from `start` of file `id`, which has `size` bytes. `signal`
/// stops the request.
pub async fn read_range(
    id: &str,
    start: u64,
    len: u64,
    size: u64,
    signal: &web_sys::AbortSignal,
) -> Result<web_sys::Blob, DriveError> {
    let url = format!("{API}/files/{}?alt=media", http::encode(id));
    // 200 is the whole file, from a server that did not look at `Range`.
    let blob_for: &[u16] = if len == size { &[206, 200] } else { &[206] };
    let reply = send_signed_in(|| {
        let mut req =
            Request::new("GET", &url).header("Range", format!("bytes={start}-{}", start + len - 1));
        req.blob_for = blob_for;
        req.signal = Some(signal);
        req
    })
    .await?;
    // The page can't read `Content-Range`, so only the length can be checked.
    let blob = reply.blob.ok_or(DriveError::Refused(reply.status))?;
    if blob.size() == len as f64 {
        Ok(blob)
    } else {
        Err(DriveError::Unreachable)
    }
}

/// Move file `id` to the Drive trash.
pub async fn trash(id: &str) -> Result<(), DriveError> {
    let url = format!("{API}/files/{}?fields=id", http::encode(id));
    match call(
        "PATCH",
        &url,
        Some("application/json; charset=UTF-8"),
        Some(r#"{"trashed":true}"#),
    )
    .await
    {
        Ok(_) | Err(DriveError::Refused(404)) => Ok(()),
        Err(e) => Err(e),
    }
}
