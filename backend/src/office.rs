//! Editing documents with an OnlyOffice Document Server (optional).
//!
//! The browser gets a signed configuration and loads the editor from the document server. The server fetches the file
//! from us and calls back with the result. Both of those requests must carry the server's own signature.
//!
//! A save never overwrites a file that changed elsewhere since it was opened or last saved: it becomes a copy beside it.

use std::{os::unix::fs::FileExt, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64ct::{Base64UrlUnpadded, Encoding};
use futures::StreamExt;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use uuid::Uuid;

use crate::{
    access::{self, COMMENT, DOWNLOAD, MANAGE, READ, WRITE, top_of},
    activity,
    api::{App, Config},
    auth::{Auth, User},
    error::{AppError, AppResult, bad, forbidden, not_found},
    files,
    library::{LibError, Node},
    inbox,
    storage::{FILES, TMP, valid_name},
};

pub struct Office {
    /// where browsers reach the document server
    url: String,
    /// where we reach it
    internal: String,
    /// where it reaches us
    cloudy: String,
    secret: String,
    header: String,
    http: reqwest::Client,
    /// one save at a time
    saving: tokio::sync::Mutex<()>,
}

/// The scheme, host and port of a URL.
pub fn origin(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    Some(url[start..].find('/').map_or(url, |i| &url[..start + i]))
}

impl Office {
    pub fn from_config(cfg: &Config) -> anyhow::Result<Option<Arc<Office>>> {
        let set = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.trim_end_matches('/').to_string());
        let (Some(url), Some(secret)) = (set(&cfg.onlyoffice_url), set(&cfg.onlyoffice_jwt_secret)) else { return Ok(None) };
        anyhow::ensure!(origin(&url).is_some(), "ONLYOFFICE_URL must be a full address (http://… or https://…)");
        anyhow::ensure!(secret.len() >= 32, "ONLYOFFICE_JWT_SECRET must be at least 32 characters");
        let internal = set(&cfg.onlyoffice_internal_url).unwrap_or_else(|| url.clone());
        let cloudy = set(&cfg.onlyoffice_cloudy_url).or_else(|| cfg.origins().first().cloned()).unwrap_or_default();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Some(Arc::new(Office { url, internal, cloudy, secret, header: cfg.onlyoffice_jwt_header.to_lowercase(), http, saving: Default::default() })))
    }

    /// The origin browsers load the editor from, for the content security policy.
    pub fn browser_origin(&self) -> &str {
        origin(&self.url).unwrap_or_default()
    }

    /// Where to fetch what the document server points at. Only ever from the address we have for it, whatever host
    /// the link names (it uses the one the browser came through, which may include a path such as /office).
    fn reachable(&self, url: &str) -> Option<String> {
        let path = &url[origin(url)?.len()..];
        let prefix = &self.url[origin(&self.url)?.len()..];
        let path = path.strip_prefix(prefix).filter(|p| p.starts_with('/')).unwrap_or(path);
        path.starts_with('/').then(|| format!("{}{path}", self.internal))
    }

    async fn healthy(&self) -> bool {
        let answer = self.http.get(format!("{}/healthcheck", self.internal)).timeout(Duration::from_secs(10)).send().await;
        match answer.and_then(|r| r.error_for_status()) {
            Ok(r) => r.text().await.is_ok_and(|t| t.trim() == "true"),
            Err(_) => false,
        }
    }

    fn mac(&self, data: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).expect("any key length");
        mac.update(data.as_bytes());
        mac
    }

    fn sign(&self, claims: &Value) -> String {
        let part = |v: &[u8]| Base64UrlUnpadded::encode_string(v);
        let body = format!("{}.{}", part(br#"{"alg":"HS256","typ":"JWT"}"#), part(claims.to_string().as_bytes()));
        let signature = part(&self.mac(&body).finalize().into_bytes());
        format!("{body}.{signature}")
    }

    /// The claims of a token signed with our shared secret (HS256 only) that has not expired.
    fn verify(&self, token: &str) -> Option<Value> {
        let (body, signature) = token.rsplit_once('.')?;
        let (head, claims) = body.split_once('.')?;
        let decode = |s: &str| Base64UrlUnpadded::decode_vec(s).ok();
        let head: Value = serde_json::from_slice(&decode(head)?).ok()?;
        if head["alg"] != "HS256" {
            return None;
        }
        self.mac(body).verify_slice(&decode(signature)?).ok()?;
        let claims: Value = serde_json::from_slice(&decode(claims)?).ok()?;
        match claims["exp"].as_i64() {
            Some(exp) if exp + 60 < chrono::Utc::now().timestamp() => None,
            _ => Some(claims),
        }
    }

    /// What the document server signed in the header of its own requests. A configuration token, which browsers hold,
    /// has no `payload` and is refused.
    fn from_server(&self, headers: &HeaderMap) -> Option<Value> {
        let token = headers.get(self.header.as_str())?.to_str().ok()?.strip_prefix("Bearer ")?;
        let claims = self.verify(token)?;
        claims.get("payload").filter(|p| p.is_object()).cloned()
    }
}

fn office(app: &App) -> AppResult<&Arc<Office>> {
    app.office.as_ref().ok_or_else(not_found)
}

fn extension(name: &str) -> String {
    name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

/// (the editor's kind of document, whether it can be saved in its own format)
fn kind(ext: &str) -> Option<(&'static str, bool)> {
    Some(match ext {
        "docx" => ("word", true),
        "xlsx" => ("cell", true),
        "pptx" => ("slide", true),
        "doc" | "odt" | "rtf" | "txt" => ("word", false),
        "xls" | "ods" | "csv" => ("cell", false),
        "ppt" | "odp" => ("slide", false),
        "pdf" => ("pdf", true),
        _ => return None,
    })
}

async fn current_session(app: &App, n: &Node) -> AppResult<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT key FROM office_sessions WHERE node_id = $1 AND mtime_ns = $2 AND size = $3 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(n.id)
    .bind(n.mtime_ns)
    .bind(n.size)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|r| r.0))
}

/// Everything the browser needs to open a document.
pub async fn open(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    let office = office(&app)?;
    let n = app.lib.by_id(node).await?;
    let have = access::require(&app, &u, &n.path, READ).await?;
    let ext = extension(&n.name);
    let (_, editable) = kind(&ext).filter(|_| !n.is_dir).ok_or_else(|| bad("not_a_document"))?;
    let write = editable && have & WRITE != 0;
    let comment = editable && (write || have & COMMENT != 0);
    let who = Who { user: Some(u.id), link: None, id: u.id.to_string(), name: u.username.clone() };
    config(&app, office, &n, who, Rights { write, change: write, comment, download: have & DOWNLOAD != 0 }).await
}

/// The same for a visitor of a public link: no account, and no name but "Guest".
pub async fn guest(app: &App, n: &Node, link: Uuid, write: bool, fill_only: bool, download: bool) -> AppResult<Json<Value>> {
    let office = office(app)?;
    let ext = extension(&n.name);
    let (_, editable) = kind(&ext).filter(|_| !n.is_dir).ok_or_else(|| bad("not_a_document"))?;
    let write = editable && write;
    // a PDF can be filled in and signed without being able to change what is printed on it; other documents can't
    let change = write && !(fill_only && ext == "pdf");
    let who = Who { user: None, link: Some(link), id: format!("guest-{}", Uuid::new_v4().simple()), name: "Guest".into() };
    config(app, office, n, who, Rights { write, change, comment: write, download }).await
}

/// Who is opening a document: someone with an account, or a visitor of a link.
struct Who {
    user: Option<Uuid>,
    link: Option<Uuid>,
    id: String,
    name: String,
}

struct Rights {
    /// fill in forms
    write: bool,
    /// change the document itself
    change: bool,
    comment: bool,
    download: bool,
}

async fn config(app: &App, office: &Office, n: &Node, who: Who, may: Rights) -> AppResult<Json<Value>> {
    let Rights { write, change, comment, download } = may;
    let node = n.id;
    let ext = extension(&n.name);
    let (document_type, _) = kind(&ext).ok_or_else(|| bad("not_a_document"))?;
    let editors: Vec<Uuid> = who.user.into_iter().collect();
    let links: Vec<Uuid> = who.link.into_iter().collect();
    let key = if comment {
        let _one_at_a_time = office.saving.lock().await;
        match current_session(app, n).await? {
            Some(key) => {
                sqlx::query(
                    "UPDATE office_sessions SET editors = ARRAY(SELECT unnest(editors || $2) GROUP BY 1),
                                                link_ids = ARRAY(SELECT unnest(link_ids || $3) GROUP BY 1) WHERE key = $1",
                )
                .bind(&key)
                .bind(&editors)
                .bind(&links)
                .execute(&app.db)
                .await?;
                key
            }
            None => {
                let key = Uuid::new_v4().simple().to_string();
                sqlx::query("INSERT INTO office_sessions (key, node_id, path, mtime_ns, size, editors, link_ids) VALUES ($1, $2, $3, $4, $5, $6, $7)")
                    .bind(&key)
                    .bind(n.id)
                    .bind(&n.path)
                    .bind(n.mtime_ns)
                    .bind(n.size)
                    .bind(&editors)
                    .bind(&links)
                    .execute(&app.db)
                    .await?;
                key
            }
        }
    } else {
        // watching: join a running session, else a key that changes with the content
        current_session(app, n).await?.unwrap_or_else(|| format!("v-{}-{}-{}", n.id.simple(), n.mtime_ns, n.size))
    };
    let proof = hex::encode(office.mac(&format!("file:{node}")).finalize().into_bytes());
    let mut config = json!({
        "documentType": document_type,
        "document": {
            "fileType": ext,
            "key": key,
            "title": n.name,
            "url": format!("{}/office/file/{node}?t={proof}", office.cloudy),
            "permissions": {
                "edit": change, "comment": comment, "review": change, "fillForms": write,
                "download": download, "print": download, "copy": download,
            },
        },
        "editorConfig": {
            "mode": if comment { "edit" } else { "view" },
            "callbackUrl": format!("{}/office/callback/{key}", office.cloudy),
            "user": { "id": who.id, "name": who.name },
            "lang": "en",
            "customization": { "forcesave": true, "compactHeader": true },
        },
    });
    let mut signed = config.clone();
    signed["exp"] = (chrono::Utc::now().timestamp() + 12 * 3600).into();
    config["token"] = office.sign(&signed).into();
    Ok(Json(json!({ "script": format!("{}/web-apps/apps/api/documents/api.js", office.url), "config": config, "name": n.name })))
}

#[derive(Deserialize)]
pub struct Proof {
    t: String,
}

/// The document server fetching a file.
pub async fn file(
    State(app): State<App>,
    Path(node): Path<Uuid>,
    axum::extract::Query(q): axum::extract::Query<Proof>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let office = office(&app)?;
    let sent = hex::decode(&q.t).map_err(|_| forbidden())?;
    office.mac(&format!("file:{node}")).verify_slice(&sent).map_err(|_| forbidden())?;
    // the address is visible to whoever opened the document, so it alone must not give out the file
    let payload = office.from_server(&headers).ok_or_else(forbidden)?;
    if !payload["url"].as_str().is_some_and(|u| u.contains(&format!("/office/file/{node}"))) {
        return Err(forbidden());
    }
    let n = app.lib.by_id(node).await?;
    files::send(&app, &format!("{FILES}/{}", n.path), &n.name, &headers).await
}

/// The document server reporting on a session: `{"error":0}` only once what it sent is safely stored.
pub async fn callback(State(app): State<App>, Path(key): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let Ok(office) = office(&app) else { return StatusCode::NOT_FOUND.into_response() };
    let data = office.from_server(&headers).or_else(|| office.verify(body["token"].as_str()?).filter(|c| c.get("status").is_some()));
    let Some(data) = data.filter(|d| d["key"].as_str() == Some(&key)) else {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": 1 }))).into_response();
    };
    let _one_at_a_time = office.saving.lock().await;
    let status = data["status"].as_i64().unwrap_or(0);
    let result = match status {
        // saved on closing (2), or saved while still open (6); 3 and 7 are the server's own save errors, which may
        // still come with the content
        2 | 3 | 6 | 7 if data["url"].is_string() => save(&app, office, &key, &data, status == 2 || status == 3).await,
        // closed without changes (4): the session stays, since someone else may be just opening it with this key
        _ => Ok(()),
    };
    match result {
        Ok(()) => Json(json!({ "error": 0 })).into_response(),
        Err(e) => {
            tracing::error!(error = %e, status, "a document could not be saved");
            // the document server tries again after a 503, not after an answer it takes as final
            let later = match &e {
                AppError::Internal(_) | AppError::TooManyRequests(_) => true,
                AppError::Code(s, _) => s.is_server_error() || *s == StatusCode::PAYLOAD_TOO_LARGE,
            };
            let code = if later { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
            (code, Json(json!({ "error": 1 }))).into_response()
        }
    }
}

#[derive(sqlx::FromRow)]
struct Session {
    node_id: Uuid,
    path: String,
    mtime_ns: i64,
    size: i64,
    versioned: bool,
    editors: Vec<Uuid>,
    link_ids: Vec<Uuid>,
}

/// The owner of a path's top folder, or an admin for a team folder.
async fn keeper(app: &App, path: &str) -> AppResult<User> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE NOT disabled AND (username = $1 OR is_admin) ORDER BY username = $1 DESC, id LIMIT 1")
        .bind(top_of(path))
        .fetch_optional(&app.db)
        .await?;
    let id = row.ok_or_else(not_found)?.0;
    person(app, id).await?.ok_or_else(not_found)
}

async fn person(app: &App, id: Uuid) -> AppResult<Option<User>> {
    Ok(sqlx::query_as("SELECT id, username, is_admin, totp_secret IS NOT NULL AS totp_on FROM users WHERE id = $1 AND NOT disabled")
        .bind(id)
        .fetch_optional(&app.db)
        .await?)
}

async fn save(app: &App, office: &Office, key: &str, data: &Value, last: bool) -> AppResult<()> {
    let session: Session = sqlx::query_as("SELECT node_id, path, mtime_ns, size, versioned, editors, link_ids FROM office_sessions WHERE key = $1")
        .bind(key)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(not_found)?;
    // who typed, as the document server reports it, and anyone else who opened it for editing
    let reported = data["users"].as_array().into_iter().flatten().filter_map(|v| v.as_str()?.parse().ok());
    let mut people = Vec::new();
    for id in reported.chain(session.editors.iter().copied()) {
        if session.editors.contains(&id)
            && let Some(u) = person(app, id).await?
        {
            people.push(u);
        }
    }
    // only "gone" means gone: a database hiccup must not send the work elsewhere
    let node = match app.lib.by_id(session.node_id).await {
        Ok(n) => Some(n),
        Err(LibError::NotFound) => None,
        Err(e) => return Err(e.into()),
    };
    let path = node.as_ref().map_or(session.path.clone(), |n| n.path.clone());
    let mut allowed = None;
    for u in &people {
        if access::access(app, u, &path).await? & (WRITE | COMMENT) != 0 {
            allowed = Some(u);
            break;
        }
    }
    // a visitor of a link has no account: their changes count while the link still lets them change the file
    let mut through_link = None;
    if allowed.is_none() {
        for id in &session.link_ids {
            through_link = crate::public::still_edits(app, *id, &path).await?;
            if through_link.is_some() {
                break;
            }
        }
    }
    let may_save = allowed.is_some() || through_link.is_some();
    // with nobody left who may, the work is kept for whoever the folder belongs to
    let author = match allowed.or(through_link.as_ref()).or(people.first()).cloned() {
        Some(u) => u,
        None => keeper(app, &path).await?,
    };
    match &through_link {
        Some(_) => activity::set_actor(None, "public link"),
        None => activity::set_actor(Some(author.id), &author.username),
    }

    let url = data["url"].as_str().unwrap_or_default();
    let url = office.reachable(url).ok_or_else(forbidden)?;
    let id = Uuid::new_v4().to_string();
    let tmp = format!("{TMP}/{id}");
    let result = async {
        download(app, office, &url, &tmp, &extension(&path)).await?;
        if !may_save {
            // nobody who worked on it may still change it: keep their work in their own folder
            let name = path.rsplit('/').next().unwrap_or("document");
            return Ok(app.lib.commit_copy(&id, &format!("{}/{name}", author.username), "recovered").await?);
        }
        let saved = match &node {
            Some(n) => app.lib.commit_edit(&id, n.id, (session.mtime_ns, session.size), !session.versioned).await?,
            None => None,
        };
        match saved {
            Some(n) => Ok(n),
            None => {
                let when = chrono::Utc::now().format("%Y-%m-%d %H%M UTC");
                // beside the original; if that folder is gone too, at the top of its owner's
                let beside = match &node {
                    Some(_) => path.clone(),
                    None => format!("{}/{}", top_of(&path), path.rsplit('/').next().unwrap_or("document")),
                };
                Ok::<_, AppError>(app.lib.commit_copy(&id, &beside, &format!("conflict {when}")).await?)
            }
        }
    }
    .await;
    if result.is_err() {
        let _ = app.lib.root.remove_file(&tmp);
    }
    let saved = result?;
    if last {
        sqlx::query("DELETE FROM office_sessions WHERE key = $1").bind(key).execute(&app.db).await?;
    } else {
        // the session now follows what it wrote: if that was a copy, later saves go into the same copy
        sqlx::query("UPDATE office_sessions SET node_id = $2, path = $3, mtime_ns = $4, size = $5, versioned = true WHERE key = $1")
            .bind(key)
            .bind(saved.id)
            .bind(&saved.path)
            .bind(saved.mtime_ns)
            .bind(saved.size)
            .execute(&app.db)
            .await?;
    }
    Ok(())
}

async fn download(app: &App, office: &Office, url: &str, tmp: &str, ext: &str) -> AppResult<()> {
    let failed = |e: reqwest::Error| AppError::Internal(anyhow::Error::new(e.without_url()).context("fetching the edited document"));
    let response = office.http.get(url).send().await.map_err(failed)?.error_for_status().map_err(failed)?;
    let file = Arc::new(app.lib.root.create_new(tmp)?);
    let mut stream = response.bytes_stream();
    let mut offset = 0u64;
    let mut start: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(failed)?;
        start.extend(chunk.iter().take(2usize.saturating_sub(start.len())));
        let (f, len) = (file.clone(), chunk.len() as u64);
        tokio::task::spawn_blocking(move || f.write_all_at(&chunk, offset)).await.map_err(anyhow::Error::from)??;
        offset += len;
    }
    // Office files are ZIP archives and PDFs say so; anything else here is an error page, not a document
    let expected: Option<&[u8]> = match ext {
        "docx" | "xlsx" | "pptx" => Some(b"PK"),
        "pdf" => Some(b"%P"),
        _ => None,
    };
    if offset == 0 || expected.is_some_and(|e| start != e) {
        return Err(AppError::Internal(anyhow::anyhow!("the document server sent something that is not a {ext} file")));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct NewReq {
    root: Option<Uuid>,
    #[serde(default)]
    path: String,
    name: String,
    kind: String,
}

/// An empty document, spreadsheet or presentation.
pub async fn create(State(app): State<App>, Auth(u): Auth, Json(r): Json<NewReq>) -> AppResult<Json<Value>> {
    let blank: &[u8] = match r.kind.as_str() {
        "docx" => include_bytes!("../assets/blank.docx"),
        "xlsx" => include_bytes!("../assets/blank.xlsx"),
        "pptx" => include_bytes!("../assets/blank.pptx"),
        _ => return Err(bad("bad_request")),
    };
    let name = format!("{}.{}", r.name.trim(), r.kind);
    if r.name.trim().is_empty() || !valid_name(&name) {
        return Err(bad("bad_name"));
    }
    let folder = access::place(&app, &u, r.root, &r.path).await?;
    access::require(&app, &u, &folder.path, MANAGE).await?;
    access::fits(&app, &folder.path, blank.len() as u64, None).await?;
    let id = Uuid::new_v4().to_string();
    let file = app.lib.root.create_new(&format!("{TMP}/{id}"))?;
    file.write_all_at(blank, 0)?;
    let node = app.lib.commit_new(&id, &format!("{}/{name}", folder.path)).await?;
    Ok(Json(json!({ "id": node.id, "name": node.name })))
}

/// People who can be mentioned in a document: those who can see it.
async fn mentionable(app: &App, n: &Node) -> AppResult<Vec<(User, Option<String>)>> {
    let rows: Vec<(Uuid, Option<String>)> = sqlx::query_as("SELECT id, email FROM users WHERE NOT disabled ORDER BY username").fetch_all(&app.db).await?;
    let mut out = Vec::new();
    for (id, email) in rows {
        if let Some(u) = person(app, id).await?
            && access::access(app, &u, &n.path).await? & READ != 0
        {
            out.push((u, email));
        }
    }
    Ok(out)
}

async fn commentable(app: &App, u: &User, node: Uuid) -> AppResult<Node> {
    let n = app.lib.by_id(node).await?;
    if access::require(app, u, &n.path, READ).await? & (WRITE | COMMENT) == 0 {
        return Err(forbidden());
    }
    Ok(n)
}

fn stand_in(username: &str) -> String {
    format!("{username}@cloudy.invalid")
}

pub async fn users(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    let n = commentable(&app, &u, node).await?;
    Ok(Json(
        mentionable(&app, &n)
            .await?
            .into_iter()
            .filter(|(x, _)| x.id != u.id)
            // the editor only reports mentions of things that look like email addresses; real ones stay private
            .map(|(x, _)| json!({ "name": x.username, "email": stand_in(&x.username) }))
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct MentionReq {
    emails: Vec<String>,
}

pub async fn mention(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<MentionReq>) -> AppResult<Json<Value>> {
    let n = commentable(&app, &u, node).await?;
    for (other, _) in mentionable(&app, &n).await? {
        if other.id != u.id && r.emails.iter().any(|e| e.eq_ignore_ascii_case(&stand_in(&other.username))) {
            inbox::tell(&app, other.id, "mention", &u.username, &n).await?;
        }
    }
    Ok(Json(json!({ "ok": true })))
}

/// Asks the document server for something (its "command service").
pub enum Picture {
    /// PNG
    Made(Vec<u8>),
    /// the document server can't be reached or is set up wrong: not this file's fault
    Away(String),
    /// this file can't be drawn (damaged, or it has a password)
    Refused(String),
}

/// Has the document server draw the first page of a file, for its thumbnail.
pub async fn first_page(office: &Office, node: Uuid, mtime_ns: i64, size: i64, name: &str) -> Picture {
    let proof = hex::encode(office.mac(&format!("file:{node}")).finalize().into_bytes());
    let mut ask = json!({
        "async": false,
        "filetype": extension(name),
        "outputtype": "png",
        // the server keeps results by key and may be shared with other apps: the key names this app and this content
        "key": format!("cloudy-thumb-{}-{mtime_ns}-{size}", node.simple()),
        "title": name,
        "url": format!("{}/office/file/{node}?t={proof}", office.cloudy),
        "thumbnail": { "aspect": 1, "first": true, "width": 1000, "height": 1400 },
    });
    ask["token"] = office.sign(&ask).into();
    let sent = office.http.post(format!("{}/converter", office.internal))
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .timeout(Duration::from_secs(120))
        .body(ask.to_string())
        .send()
        .await;
    let answer: Value = match sent.and_then(|r| r.error_for_status()) {
        // a file that keeps the converter busy for ever is that file's fault
        Err(e) if e.is_timeout() && !e.is_connect() => return Picture::Refused("the conversion took too long".into()),
        // an error from a server that is otherwise well is about this file
        Err(e) if e.is_status() && office.healthy().await => return Picture::Refused(e.without_url().to_string()),
        Err(e) => return Picture::Away(e.without_url().to_string()),
        Ok(r) => match r.bytes().await.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(v) => v,
            None => return Picture::Away("no readable answer".into()),
        },
    };
    match answer["error"].as_i64() {
        // it couldn't fetch the file, its database failed, or it refused our token
        Some(e @ (-4 | -6 | -8)) => return Picture::Away(format!("conversion error {e}")),
        Some(e) => return Picture::Refused(format!("conversion error {e}")),
        None => {}
    }
    let Some(url) = answer["fileUrl"].as_str().and_then(|u| office.reachable(u)) else { return Picture::Refused("no picture came back".into()) };
    let fetched = async {
        let mut response = office.http.get(url).send().await?.error_for_status()?;
        let mut png = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            png.extend_from_slice(&chunk);
            if png.len() > 20 << 20 {
                break;
            }
        }
        Ok::<_, reqwest::Error>(png)
    };
    match fetched.await {
        Ok(png) if png.starts_with(b"\x89PNG") && png.len() <= 20 << 20 => Picture::Made(png),
        Ok(_) => Picture::Refused("what came back is not a picture".into()),
        Err(e) if office.healthy().await => Picture::Refused(e.without_url().to_string()),
        Err(e) => Picture::Away(e.without_url().to_string()),
    }
}

async fn command(office: &Office, mut body: Value) -> anyhow::Result<Value> {
    body["token"] = office.sign(&body).into();
    let response = office.http.post(format!("{}/command", office.internal)).header("content-type", "application/json").body(body.to_string()).send().await?;
    let answer: Value = serde_json::from_slice(&response.error_for_status()?.bytes().await?)?;
    Ok(answer)
}

fn ok(answer: Value) -> anyhow::Result<Value> {
    anyhow::ensure!(answer["error"] == 0, "the document server answered {answer}");
    Ok(answer)
}

/// Has every open document saved now, so that little is ever only in the document server's memory: a restart there can
/// lose a save it still owes us.
pub async fn save_open_documents(app: &App) -> anyhow::Result<()> {
    let Some(office) = &app.office else { return Ok(()) };
    let keys: Vec<(String,)> =
        sqlx::query_as("SELECT key FROM office_sessions WHERE created_at > now() - interval '7 days'").fetch_all(&app.db).await?;
    for (key,) in keys {
        // "no changes" and "not open" are the usual answers
        command(office, json!({ "c": "forcesave", "key": key })).await?;
    }
    Ok(())
}

/// The safety net for saves that never arrived: what the document server gave up handing over, it keeps aside. Those
/// that belong to a session of ours are fetched and stored. Returns how many.
pub async fn collect_forgotten(app: &App) -> anyhow::Result<usize> {
    let Some(office) = &app.office else { return Ok(0) };
    let list = ok(command(office, json!({ "c": "getForgottenList" })).await?)?;
    let mut saved = 0;
    for key in list["keys"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        // the server may also serve other apps: never send it a command about a document that isn't ours
        let ours = || sqlx::query_as::<_, (String,)>("SELECT key FROM office_sessions WHERE key = $1").bind(key).fetch_optional(&app.db);
        if ours().await?.is_none() {
            continue;
        }
        // still open (saved, or nothing to save): it will be handed over the normal way
        let forced = command(office, json!({ "c": "forcesave", "key": key })).await?;
        if forced["error"] != 1 {
            continue;
        }
        let _one_at_a_time = office.saving.lock().await;
        if ours().await?.is_none() {
            continue;
        }
        let data = ok(command(office, json!({ "c": "getForgotten", "key": key })).await?)?;
        // the session stays: someone may be just opening it with this key
        match save(app, office, key, &data, false).await {
            Ok(()) => {
                // but it is not handed out again (the server's copy of that key is out of date), and anything saved
                // under it from now on goes beside the file, never over it
                sqlx::query("UPDATE office_sessions SET size = -1 WHERE key = $1").bind(key).execute(&app.db).await?;
                saved += 1;
                tracing::info!("stored a document the server had not been able to hand over");
                ok(command(office, json!({ "c": "deleteForgotten", "key": key })).await?)?;
            }
            Err(e) => tracing::error!(error = %e, "a document kept by the document server could not be saved"),
        }
    }
    Ok(saved)
}

/// Sessions the document server never reported on.
pub async fn forget_old(db: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM office_sessions WHERE created_at < now() - interval '30 days'").execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_are_only_fetched_from_the_document_server() {
        let office = |url: &str| Office {
            url: url.into(),
            internal: "http://onlyoffice".into(),
            cloudy: String::new(),
            secret: String::new(),
            header: String::new(),
            http: reqwest::Client::new(),
            saving: Default::default(),
        };
        let plain = office("https://office.example.com");
        assert_eq!(plain.reachable("https://office.example.com/cache/a?md5=1").unwrap(), "http://onlyoffice/cache/a?md5=1");
        assert_eq!(plain.reachable("http://169.254.169.254/latest").unwrap(), "http://onlyoffice/latest");
        assert_eq!(plain.reachable("http://evil"), None);
        assert_eq!(plain.reachable("@evil/x"), None);
        let under = office("https://cloud.example.com/ds-vpath");
        assert_eq!(under.reachable("http://cloud.example.com/ds-vpath/cache/a").unwrap(), "http://onlyoffice/cache/a");
    }
}
