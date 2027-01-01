//! What a public link opens, without an account. What a visitor may do is the link's level, never more than its maker
//! may do there at that moment (so a view-only lock holds them back too):
//!
//!   view        look: listings, pictures of pages, documents read-only
//!   download    and download
//!   upload      add files to a folder, seeing nothing
//!   contribute  look, download and add; nothing is replaced
//!   edit        look, download and change what is in files; nothing is added, renamed or deleted
//!   collect     edit and contribute together: fill in forms and add files

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Json,
    body::Body,
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::os::unix::fs::FileExt;
use uuid::Uuid;

use crate::{
    access::{self, DOWNLOAD, MANAGE, READ, SHARE, WRITE},
    api::App,
    auth::{token_hash, verify_password},
    error::{AppError, AppResult, bad, conflict, forbidden, not_found, unauthorized},
    auth::User,
    files, index, office,
    library::Node,
    storage::{FILES, TMP, valid_name, valid_rel},
    throttle,
};

pub const LEVELS: [&str; 6] = ["view", "download", "upload", "contribute", "edit", "collect"];

/// The rights a level stands for.
pub fn rights(level: &str) -> u8 {
    match level {
        "view" => READ,
        "download" => READ | DOWNLOAD,
        "upload" => MANAGE,
        "contribute" => READ | DOWNLOAD | MANAGE,
        "collect" => READ | DOWNLOAD | WRITE | MANAGE,
        // as far as "Can edit": change what is in files, not which files there are
        _ => READ | DOWNLOAD | WRITE,
    }
}

#[derive(sqlx::FromRow)]
struct Link {
    id: Uuid,
    node_id: Uuid,
    created_by: Uuid,
    access: String,
    password_hash: Option<String>,
}

/// A link's target and maker, if it still works: its maker may still share that item with these rights.
async fn check(app: &App, link: &Link) -> AppResult<(Node, User)> {
    let node = app.lib.by_id(link.node_id).await?;
    let maker = crate::auth::user_by_id(app, link.created_by).await?.ok_or_else(not_found)?;
    // as given: a view-only lock takes writing away for now, it doesn't break the link
    let need = SHARE | rights(&link.access);
    if access::granted(app, &maker, &node.path).await? & need != need {
        return Err(not_found());
    }
    Ok((node, maker))
}

/// The link and what it points at, if it still works and hasn't expired.
async fn find(app: &App, token: &str) -> AppResult<(Link, Node, User)> {
    let link: Link = sqlx::query_as(
        "SELECT id, node_id, created_by, access, password_hash FROM links
         WHERE token_hash = $1 AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(token_hash(token))
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(not_found)?;
    let (node, maker) = check(app, &link).await?;
    Ok((link, node, maker))
}

/// For saving what a visitor typed: the link's maker, if link `id` still lets visitors change `path`.
pub async fn still_edits(app: &App, id: Uuid, path: &str) -> AppResult<Option<User>> {
    let link: Option<Link> = sqlx::query_as(
        "SELECT id, node_id, created_by, access, password_hash FROM links
         WHERE id = $1 AND access IN ('edit', 'collect') AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(link) = link else { return Ok(None) };
    let (node, maker) = match check(app, &link).await {
        Ok(found) => found,
        Err(AppError::Code(..)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let allowed = access::is_under(path, &node.path) && access::access(app, &maker, path).await? & WRITE != 0;
    Ok(allowed.then_some(maker))
}

fn cookie_name(link: &Link) -> String {
    format!("cloudy_link_{}", link.id.simple())
}

/// What a visitor who gave the password holds; can't be made without the stored hash.
fn proof(link: &Link, token: &str) -> String {
    token_hash(&format!("{token}:{}", link.password_hash.as_deref().unwrap_or("")))
}

fn unlocked(link: &Link, token: &str, headers: &HeaderMap) -> bool {
    link.password_hash.is_none() || CookieJar::from_headers(headers).get(&cookie_name(link)).is_some_and(|c| c.value() == proof(link, token))
}

/// What a visitor may do at `path` right now.
async fn may(app: &App, link: &Link, maker: &User, path: &str) -> AppResult<u8> {
    Ok(rights(&link.access) & access::access(app, maker, path).await?)
}

pub async fn info(State(app): State<App>, Path(token): Path<String>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let (link, node, maker) = find(&app, &token).await?;
    if !unlocked(&link, &token, &headers) {
        return Ok(Json(json!({ "locked": true })));
    }
    let have = may(&app, &link, &maker, &node.path).await?;
    let thumb = !node.is_dir && have & READ != 0 && index::with_thumbnail(&app, &[node.id]).await?.contains(&node.id);
    Ok(Json(json!({
        "locked": false, "name": node.name, "is_dir": node.is_dir, "size": node.size, "access": link.access,
        "rev": rev(&node), "write": have & WRITE != 0, "add": have & MANAGE != 0, "office": app.office.is_some(), "thumb": thumb,
    })))
}

#[derive(Deserialize)]
pub struct Unlock {
    password: String,
}

pub async fn unlock(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Json(r): Json<Unlock>,
) -> AppResult<Response> {
    let (link, node, _) = find(&app, &token).await?;
    let ip = throttle::ip_key("link", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    let key = format!("link:{}", link.id);
    app.limiter.check(&ip, throttle::LOGIN_IP)?;
    app.limiter.check(&key, throttle::LINK)?;
    let Some(hash) = link.password_hash.clone() else { return Err(bad("bad_request")) };
    if !verify_password(r.password, hash).await? {
        crate::audit::write(&app.db, "", "link_password_failed", &node.path, "").await;
        app.limiter.hit(&ip, throttle::LOGIN_IP);
        app.limiter.hit(&key, throttle::LINK);
        return Err(unauthorized("wrong_password"));
    }
    let cookie = Cookie::build((cookie_name(&link), proof(&link, &token))).path("/").http_only(true).same_site(SameSite::Lax).secure(app.cfg.cookie_secure);
    Ok((CookieJar::new().add(cookie), Json(json!({ "ok": true }))).into_response())
}

#[derive(Deserialize)]
pub struct At {
    #[serde(default)]
    path: String,
}

/// The item at `rel` inside what the link points at ("" = that item itself), for a visitor who needs `need` there.
async fn inside(app: &App, token: &str, headers: &HeaderMap, rel: &str, need: u8) -> AppResult<(Link, Node, User)> {
    let (link, root, maker) = find(app, token).await?;
    if !unlocked(&link, token, headers) {
        return Err(unauthorized("locked"));
    }
    if rights(&link.access) & need != need {
        return Err(forbidden());
    }
    let node = if rel.is_empty() {
        root
    } else {
        if !valid_rel(rel) || !root.is_dir {
            return Err(not_found());
        }
        app.lib.get(&format!("{}/{rel}", root.path)).await?
    };
    if may(app, &link, &maker, &node.path).await? & need != need {
        return Err(if app.lib.frozen(&node.path).await? { crate::library::LibError::ViewOnly.into() } else { forbidden() });
    }
    Ok((link, node, maker))
}

pub async fn list(State(app): State<App>, Path(token): Path<String>, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let (link, dir, maker) = inside(&app, &token, &headers, &q.path, READ).await?;
    let base = if q.path.is_empty() { String::new() } else { format!("{}/", q.path) };
    let entries = app.lib.list(&dir.path).await?;
    let ids: Vec<Uuid> = entries.iter().map(|n| n.id).collect();
    let thumbs = index::with_thumbnail(&app, &ids).await?;
    let mut out = Vec::new();
    for n in entries {
        out.push(json!({ "path": format!("{base}{}", n.name), "name": n.name, "is_dir": n.is_dir, "size": n.size, "thumb": thumbs.contains(&n.id), "rev": rev(&n) }));
    }
    let add = may(&app, &link, &maker, &dir.path).await? & MANAGE != 0;
    Ok(Json(json!({ "entries": out, "add": add })))
}

pub async fn content(State(app): State<App>, Path(token): Path<String>, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Response> {
    let (_, n, _) = inside(&app, &token, &headers, &q.path, DOWNLOAD).await?;
    if n.is_dir {
        return files::zip(&app, &n).await;
    }
    files::send(&app, &format!("{FILES}/{}", n.path), &n.name, &headers).await
}

#[derive(Deserialize)]
pub struct Sized {
    #[serde(default)]
    path: String,
    #[serde(default)]
    size: String,
}

/// A reduced picture of a file, which is all a view-only link shows of pictures.
pub async fn thumb(State(app): State<App>, Path(token): Path<String>, Query(q): Query<Sized>, headers: HeaderMap) -> AppResult<Response> {
    let (_, n, _) = inside(&app, &token, &headers, &q.path, READ).await?;
    index::picture(&app, n.id, &q.size).await
}

/// The document editor on a file: changing it for an edit link, otherwise reading.
pub async fn document(State(app): State<App>, Path(token): Path<String>, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let (link, n, maker) = inside(&app, &token, &headers, &q.path, READ).await?;
    let have = may(&app, &link, &maker, &n.path).await?;
    office::guest(&app, &n, link.id, have & WRITE != 0, link.access == "collect", have & DOWNLOAD != 0).await
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
    #[serde(default)]
    path: String,
}

/// One file as the request body. Never replaces anything: a taken name gets a number.
pub async fn upload(State(app): State<App>, Path(token): Path<String>, Query(q): Query<Named>, headers: HeaderMap, body: Body) -> AppResult<Response> {
    crate::activity::set_actor(None, "public link");
    let (link, dir, _) = inside(&app, &token, &headers, &q.path, MANAGE).await?;
    // an upload-only visitor can't see folders, so can't pick one
    if !dir.is_dir || (link.access == "upload" && !q.path.is_empty()) {
        return Err(forbidden());
    }
    if !valid_name(&q.name) {
        return Err(bad("bad_name"));
    }
    let length = length(&headers)?;
    let target = format!("{}/{}", dir.path, q.name);
    access::fits(&app, &target, length, None).await?;
    let id = receive(&app, body, length).await?;
    let result = app.lib.commit_new(&id, &target).await;
    // gone already if it was saved
    let _ = app.lib.root.remove_file(&format!("{TMP}/{id}"));
    result?;
    Ok(StatusCode::CREATED.into_response())
}

/// Stores a request body of `length` bytes as a temporary file, and answers its name.
async fn receive(app: &App, body: Body, length: u64) -> AppResult<String> {
    let id = Uuid::new_v4().to_string();
    let tmp = format!("{TMP}/{id}");
    let file = Arc::new(app.lib.root.create_new(&tmp)?);
    let result: AppResult<()> = async {
        let mut stream = body.into_data_stream();
        let mut offset = 0u64;
        while let Some(chunk) = tokio::time::timeout(std::time::Duration::from_secs(60), stream.next()).await.map_err(|_| bad("upload_interrupted"))? {
            let chunk = chunk.map_err(|_| bad("upload_interrupted"))?;
            let len = chunk.len() as u64;
            if offset + len > length {
                return Err(bad("too_long"));
            }
            let f = file.clone();
            tokio::task::spawn_blocking(move || f.write_all_at(&chunk, offset)).await.map_err(anyhow::Error::from)??;
            offset += len;
        }
        if offset != length {
            return Err(bad("upload_interrupted"));
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = app.lib.root.remove_file(&tmp);
    }
    result?;
    Ok(id)
}

fn length(headers: &HeaderMap) -> AppResult<u64> {
    headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| bad("bad_upload"))
}

/// What a visitor last saw of a file, so that a newer change isn't written over.
fn rev(n: &Node) -> String {
    format!("{}-{}", n.mtime_ns, n.size)
}

#[derive(Deserialize)]
pub struct Replaced {
    #[serde(default)]
    path: String,
    rev: String,
}

/// New contents for a file that is there; the old ones become a version.
pub async fn replace(State(app): State<App>, Path(token): Path<String>, Query(q): Query<Replaced>, headers: HeaderMap, body: Body) -> AppResult<Json<Value>> {
    crate::activity::set_actor(None, "public link");
    let (_, n, _) = inside(&app, &token, &headers, &q.path, WRITE).await?;
    if n.is_dir {
        return Err(forbidden());
    }
    if q.rev != rev(&n) {
        return Err(conflict("changed"));
    }
    let length = length(&headers)?;
    access::fits(&app, &n.path, length, Some(n.id)).await?;
    let id = receive(&app, body, length).await?;
    let result = app.lib.commit_edit(&id, n.id, (n.mtime_ns, n.size), true).await;
    let _ = app.lib.root.remove_file(&format!("{TMP}/{id}"));
    let saved = result?.ok_or_else(|| conflict("changed"))?;
    Ok(Json(json!({ "rev": rev(&saved), "size": saved.size })))
}
