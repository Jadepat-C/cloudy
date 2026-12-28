//! Bringing files over from Google Drive. Each person signs in to Google and allows reading their Drive; the files
//! they own are copied into "Google Drive" in their own folder. Nothing in the Drive is changed: only read access is
//! asked for. Google documents, spreadsheets and slides arrive as Office files.
//!
//! No Google token is kept once an import ends.

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Query, State},
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64ct::{Base64UrlUnpadded, Encoding};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{
    access,
    api::App,
    auth::{self, Auth, User, admin, random_token, token_hash},
    error::{AppResult, bad},
    library::LibError,
    signin,
    storage::{FILES, TMP, valid_name},
};

const FOLDER: &str = "Google Drive";
const COOKIE: &str = "cloudy_google";
const PATH: &str = "/api/import/google";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";
const DIR: &str = "application/vnd.google-apps.folder";

/// Google's own formats and what they are exported as.
const EXPORTS: &[(&str, &str, &str)] = &[
    ("application/vnd.google-apps.document", "docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("application/vnd.google-apps.spreadsheet", "xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    ("application/vnd.google-apps.presentation", "pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("application/vnd.google-apps.drawing", "png", "image/png"),
];

/// Where Google is; tests point all of these at a stand-in.
struct Endpoints {
    sign_in: String,
    token: String,
    files: String,
}

fn endpoints(app: &App) -> Endpoints {
    let (accounts, oauth, api) = match &app.cfg.google_base {
        Some(b) => (b.clone(), b.clone(), b.clone()),
        None => ("https://accounts.google.com".into(), "https://oauth2.googleapis.com".into(), "https://www.googleapis.com".into()),
    };
    Endpoints { sign_in: format!("{accounts}/o/oauth2/v2/auth"), token: format!("{oauth}/token"), files: format!("{api}/drive/v3/files") }
}

#[derive(Default, Clone, Serialize)]
pub struct Progress {
    running: bool,
    found: usize,
    copied: usize,
    already_there: usize,
    problems: Vec<String>,
}

#[derive(Default)]
pub struct Imports {
    /// sign-ins under way: cookie hash -> (person, state, PKCE verifier, started)
    pending: Mutex<HashMap<String, (Uuid, String, String, Instant)>>,
    progress: Mutex<HashMap<Uuid, Progress>>,
}

impl Imports {
    fn update(&self, user: Uuid, change: impl FnOnce(&mut Progress)) {
        change(self.progress.lock().unwrap_or_else(|e| e.into_inner()).entry(user).or_default());
    }
}

async fn client_of(app: &App) -> AppResult<Option<(String, String)>> {
    let get = async |key: &str| -> AppResult<Option<String>> {
        let v: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = $1").bind(key).fetch_optional(&app.db).await?;
        Ok(v.map(|v| v.0).filter(|v| !v.is_empty()))
    };
    let (Some(id), Some(secret)) = (get("google_client_id").await?, get("google_client_secret").await?) else { return Ok(None) };
    Ok(Some((id, crate::crypto::open(&secret)?)))
}

fn redirect_uri(app: &App) -> String {
    format!("{}{PATH}/callback", app.cfg.origins().first().map(String::as_str).unwrap_or(""))
}

pub async fn status(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let progress = app.imports.progress.lock().unwrap_or_else(|e| e.into_inner()).get(&u.id).cloned();
    let configured = client_of(&app).await?;
    Ok(Json(json!({ "configured": configured.is_some(), "progress": progress,
                    "client_id": configured.filter(|_| u.is_admin).map(|c| c.0), "redirect_uri": redirect_uri(&app) })))
}

#[derive(Deserialize)]
pub struct Client {
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

/// The OAuth client an administrator made in Google's console. An empty id removes it.
pub async fn configure(State(app): State<App>, Auth(u): Auth, Json(r): Json<Client>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let id = r.client_id.trim();
    signin::put(&app.db, "google_client_id", id).await?;
    if !r.client_secret.is_empty() || id.is_empty() {
        signin::put(&app.db, "google_client_secret", &crate::crypto::seal(&r.client_secret)).await?;
    }
    crate::audit::log(&app.db, "google_client_set", "", "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Answers the Google address to open.
pub async fn start(State(app): State<App>, Auth(u): Auth) -> AppResult<Response> {
    let (client_id, _) = client_of(&app).await?.ok_or_else(|| bad("google_not_set_up"))?;
    if app.imports.progress.lock().unwrap_or_else(|e| e.into_inner()).get(&u.id).is_some_and(|p| p.running) {
        return Err(bad("import_running"));
    }
    let (cookie, state, verifier) = (random_token(), random_token(), random_token());
    {
        let mut pending = app.imports.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|_, p| p.3.elapsed() < Duration::from_secs(600) && p.0 != u.id);
        pending.insert(token_hash(&cookie), (u.id, state.clone(), verifier.clone(), Instant::now()));
    }
    let challenge = Base64UrlUnpadded::encode_string(&Sha256::digest(verifier.as_bytes()));
    let mut url = reqwest::Url::parse(&endpoints(&app).sign_in).map_err(anyhow::Error::from)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri(&app))
        .append_pair("scope", SCOPE)
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        // a long import outlives the first token
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");
    let cookie = Cookie::build((COOKIE, cookie)).http_only(true).secure(app.cfg.cookie_secure).same_site(SameSite::Lax).path(PATH).build();
    Ok((CookieJar::new().add(cookie), Json(json!({ "url": url.to_string() }))).into_response())
}

#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
}

/// Google sends the browser back here; the import then runs on its own.
pub async fn callback(State(app): State<App>, jar: CookieJar, Query(q): Query<Callback>) -> Response {
    let back = |code: &str| Redirect::to(&format!("/#/sso/{code}")).into_response();
    let cookie = jar.get(COOKIE).map(|c| token_hash(c.value())).unwrap_or_default();
    let Some((user, state, verifier, _)) = app.imports.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&cookie) else { return back("expired") };
    let (Some(code), true) = (q.code, q.state.as_deref() == Some(state.as_str())) else { return back("cancelled") };
    let Ok(Some(user)) = auth::user_by_id(&app, user).await else { return back("expired") };
    let tokens = async {
        let client = client_of(&app).await?.ok_or_else(|| bad("google_not_set_up"))?;
        let form = [("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &redirect_uri(&app)), ("code_verifier", &verifier)];
        Google::sign_in(&app, client, &form).await
    };
    match tokens.await {
        Ok(google) => {
            app.imports.update(user.id, |p| *p = Progress { running: true, ..Progress::default() });
            let app = app.clone();
            tokio::spawn(async move {
                let id = user.id;
                if let Err(e) = import(&app, &user, google).await {
                    tracing::warn!(error = %e, "Google Drive import stopped");
                    app.imports.update(id, |p| p.problems.push(format!("The import stopped: {e}")));
                }
                app.imports.update(id, |p| p.running = false);
            });
            back("import_started")
        }
        Err(e) => {
            tracing::warn!(error = %e, "Google sign-in failed");
            back("sso_failed")
        }
    }
}

/// A signed-in connection to one person's Drive.
struct Google {
    http: reqwest::Client,
    client: (String, String),
    token: String,
    refresh: Option<String>,
    until: Instant,
}

impl Google {
    async fn token(app: &App, http: &reqwest::Client, client: &(String, String), form: &[(&str, &str)]) -> anyhow::Result<(String, Option<String>, Instant)> {
        let mut all = vec![("client_id", client.0.as_str()), ("client_secret", client.1.as_str())];
        all.extend_from_slice(form);
        let body = reqwest::Url::parse_with_params("http://form", &all)?.query().unwrap_or_default().to_string();
        let r: Value = http
            .post(endpoints(app).token)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let token = r["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("Google gave no token"))?.to_string();
        let until = Instant::now() + Duration::from_secs(r["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120));
        Ok((token, r["refresh_token"].as_str().map(str::to_string), until))
    }

    async fn sign_in(app: &App, client: (String, String), form: &[(&str, &str)]) -> AppResult<Google> {
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).read_timeout(Duration::from_secs(120)).build().map_err(anyhow::Error::from)?;
        let (token, refresh, until) = Google::token(app, &http, &client, form).await?;
        Ok(Google { http, client, token, refresh, until })
    }

    /// GET, waiting when Google says to slow down.
    async fn get(&mut self, app: &App, url: &str, query: &[(&str, &str)]) -> anyhow::Result<reqwest::Response> {
        let url = if query.is_empty() { reqwest::Url::parse(url)? } else { reqwest::Url::parse_with_params(url, query)? };
        for attempt in 0.. {
            if Instant::now() >= self.until
                && let Some(refresh) = self.refresh.clone()
            {
                (self.token, _, self.until) = Google::token(app, &self.http, &self.client, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).await?;
            }
            let r = self.http.get(url.clone()).bearer_auth(&self.token).send().await?;
            let status = r.status();
            if status.is_success() {
                return Ok(r);
            }
            let said: Value = r.json().await.unwrap_or_default();
            let reason = said["error"]["errors"][0]["reason"].as_str().unwrap_or_default().to_string();
            let slow = status == 429 || status.is_server_error() || reason.ends_with("RateLimitExceeded");
            if !slow || attempt == 5 {
                anyhow::bail!("Google answered {} {reason}", status.as_u16());
            }
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
        }
        unreachable!()
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    name: String,
    mime_type: String,
    #[serde(default)]
    parents: Vec<String>,
    /// Google sends it as a string; its own documents have none
    size: Option<String>,
    sha256_checksum: Option<String>,
    modified_time: Option<DateTime<Utc>>,
}

/// A name as Drive allows it, made into one a file can have.
fn safe_name(name: &str, extension: Option<&str>) -> String {
    let mut name: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect::<String>().trim().to_string();
    if let Some(ext) = extension
        && !name.to_lowercase().ends_with(&format!(".{ext}"))
    {
        name = format!("{name}.{ext}");
    }
    if name.is_empty() || name == "." || name == ".." {
        name = "unnamed".into();
    }
    // shortened from the middle, keeping the extension
    let dot = name.rfind('.').filter(|&i| i > 0 && name.len() - i <= 10).unwrap_or(name.len());
    let (mut stem, ext) = (name[..dot].to_string(), name[dot..].to_string());
    while stem.len() + ext.len() > 230 {
        stem.pop();
    }
    format!("{stem}{ext}")
}

/// Drive lets two things in a folder share a name; files can't. The order of ids keeps the choice the same each run.
fn unique(taken: &mut HashSet<String>, dir: &str, name: &str) -> String {
    let dot = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
    let (stem, ext) = name.split_at(dot);
    let mut path = format!("{dir}/{name}");
    let mut n = 2;
    while !taken.insert(path.to_lowercase()) {
        path = format!("{dir}/{stem} ({n}){ext}");
        n += 1;
    }
    path
}

async fn import(app: &App, user: &User, mut google: Google) -> anyhow::Result<()> {
    let files = endpoints(app).files;
    let mut all: Vec<Entry> = Vec::new();
    let mut page = String::new();
    loop {
        let mut query = vec![
            ("q", "trashed = false and 'me' in owners"),
            ("fields", "nextPageToken,files(id,name,mimeType,parents,size,sha256Checksum,modifiedTime)"),
            ("pageSize", "1000"),
        ];
        if !page.is_empty() {
            query.push(("pageToken", &page));
        }
        let r: Value = google.get(app, &files, &query).await?.json().await?;
        all.extend(serde_json::from_value::<Vec<Entry>>(r["files"].clone())?);
        match r["nextPageToken"].as_str() {
            Some(next) => page = next.to_string(),
            None => break,
        }
    }
    all.sort_by(|a, b| a.id.cmp(&b.id));
    app.imports.update(user.id, |p| p.found = all.iter().filter(|e| e.mime_type != DIR).count());

    // folders first, outermost first; a folder whose parent isn't one of ours sits at the top
    let top = format!("{}/{FOLDER}", user.username);
    let folders: HashMap<&str, &Entry> = all.iter().filter(|e| e.mime_type == DIR).map(|e| (e.id.as_str(), e)).collect();
    let mut taken = HashSet::new();
    let mut placed: HashMap<String, String> = HashMap::new();
    make_folder(app, &top).await?;
    for e in all.iter().filter(|e| e.mime_type == DIR) {
        // the chain up to the nearest folder already made; `seen` guards against loops
        let (mut chain, mut seen, mut at) = (Vec::new(), HashSet::new(), Some(e));
        while let Some(f) = at.filter(|f| !placed.contains_key(&f.id) && seen.insert(f.id.clone())) {
            chain.push(f);
            at = f.parents.first().and_then(|p| folders.get(p.as_str()).copied());
        }
        for f in chain.into_iter().rev() {
            let parent = f.parents.first().and_then(|p| placed.get(p)).unwrap_or(&top).clone();
            let path = unique(&mut taken, &parent, &safe_name(&f.name, None));
            make_folder(app, &path).await?;
            placed.insert(f.id.clone(), path);
        }
    }

    for e in all.iter().filter(|e| e.mime_type != DIR) {
        let export = EXPORTS.iter().find(|x| x.0 == e.mime_type);
        if export.is_none() && e.mime_type.starts_with("application/vnd.google-apps.") {
            let kind = e.mime_type.rsplit('.').next().unwrap_or_default();
            app.imports.update(user.id, |p| p.problems.push(format!("{}: a Google {kind} can't be exported", e.name)));
            continue;
        }
        let parent = e.parents.first().and_then(|p| placed.get(p)).unwrap_or(&top);
        let path = unique(&mut taken, parent, &safe_name(&e.name, export.map(|x| x.1)));
        match copy(app, &mut google, &files, e, export.map(|x| x.2), &path).await {
            Ok(true) => app.imports.update(user.id, |p| p.copied += 1),
            Ok(false) => app.imports.update(user.id, |p| p.already_there += 1),
            Err(why) => {
                let full = why.to_string().contains("storage_full");
                app.imports.update(user.id, |p| p.problems.push(format!("{}: {why}", e.name)));
                anyhow::ensure!(!full, "there is no more room");
            }
        }
    }
    Ok(())
}

async fn make_folder(app: &App, path: &str) -> anyhow::Result<()> {
    anyhow::ensure!(path.split('/').all(valid_name), "a folder name can't be used");
    match app.lib.mkdir(path).await {
        Ok(_) | Err(LibError::Exists) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// False if it was brought over before and hasn't changed since.
async fn copy(app: &App, google: &mut Google, files: &str, e: &Entry, export: Option<&str>, path: &str) -> anyhow::Result<bool> {
    let modified = e.modified_time.map(|t| t.timestamp_millis());
    let size: Option<u64> = e.size.as_deref().and_then(|s| s.parse().ok());
    if let Ok(meta) = app.lib.root.stat(&format!("{FILES}/{path}"))
        && let Some(theirs) = modified
    {
        let ours = meta.mtime_ns / 1_000_000;
        if ours == theirs && (export.is_some() || size.is_none_or(|s| s == meta.size as u64)) {
            return Ok(false);
        }
        // changed here since: the older copy in Drive must not replace it
        anyhow::ensure!(ours <= theirs, "not copied: the file here is newer than the one in Drive");
    }
    if let Some(size) = size {
        access::fits(app, path, size, None).await?;
    }
    let url = format!("{files}/{}", e.id);
    let mut response = match export {
        Some(format) => google.get(app, &format!("{url}/export"), &[("mimeType", format)]).await.map_err(|why| {
            if why.to_string().contains("exportSizeLimitExceeded") { anyhow::anyhow!("too large for Google to export (10 MB limit); download it from Drive") } else { why }
        })?,
        None => google.get(app, &url, &[("alt", "media")]).await?,
    };
    let tmp = Uuid::now_v7().simple().to_string();
    let result = async {
        let mut file = tokio::fs::File::from_std(app.lib.root.create_new(&format!("{TMP}/{tmp}"))?);
        let (mut hash, mut written) = (Sha256::new(), 0u64);
        while let Some(chunk) = response.chunk().await? {
            written += chunk.len() as u64;
            // exports don't say their size beforehand
            anyhow::ensure!(app.free_space()? > 1 << 28, "storage_full");
            hash.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        anyhow::ensure!(size.is_none_or(|s| s == written), "arrived incomplete");
        if let Some(expected) = &e.sha256_checksum {
            anyhow::ensure!(hex::encode(hash.finalize()).eq_ignore_ascii_case(expected), "arrived damaged (checksum differs)");
        }
        access::fits(app, path, written, None).await?;
        app.lib.commit(&tmp, path, modified).await?;
        Ok(true)
    }
    .await;
    let _ = app.lib.root.remove_file(&format!("{TMP}/{tmp}"));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_names_become_file_names() {
        assert_eq!(safe_name("a/b\n", None), "a_b_");
        assert_eq!(safe_name("..", None), "unnamed");
        assert_eq!(safe_name("Plan", Some("docx")), "Plan.docx");
        assert_eq!(safe_name("Plan.DOCX", Some("docx")), "Plan.DOCX");
        let long = safe_name(&"ก".repeat(200), Some("xlsx"));
        assert!(long.len() <= 230 && long.ends_with("ก.xlsx"));
        let mut taken = HashSet::new();
        assert_eq!(unique(&mut taken, "d", "x.txt"), "d/x.txt");
        assert_eq!(unique(&mut taken, "d", "X.txt"), "d/X (2).txt");
    }
}
