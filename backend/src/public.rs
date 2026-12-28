//! What a public link opens, without an account. A download link shows and serves one file or folder; an upload-only
//! link accepts files into a folder and shows nothing.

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
    access::{self, DOWNLOAD, SHARE, WRITE},
    api::App,
    auth::{token_hash, verify_password},
    error::{AppError, AppResult, bad, forbidden, not_found, unauthorized},
    files,
    library::Node,
    storage::{FILES, TMP, valid_name, valid_rel},
    throttle,
};

#[derive(sqlx::FromRow)]
struct Link {
    id: Uuid,
    node_id: Uuid,
    created_by: Uuid,
    upload_only: bool,
    password_hash: Option<String>,
}

/// The link and what it points at, if it still works: not expired, and its maker may still share that item.
async fn find(app: &App, token: &str) -> AppResult<(Link, Node)> {
    let link: Link = sqlx::query_as(
        "SELECT id, node_id, created_by, upload_only, password_hash FROM links
         WHERE token_hash = $1 AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(token_hash(token))
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(not_found)?;
    let node = app.lib.by_id(link.node_id).await?;
    let maker = crate::auth::user_by_id(app, link.created_by).await?.ok_or_else(not_found)?;
    let need = SHARE | if link.upload_only { WRITE } else { DOWNLOAD };
    if access::access(app, &maker, &node.path).await? & need != need {
        return Err(not_found());
    }
    Ok((link, node))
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

pub async fn info(State(app): State<App>, Path(token): Path<String>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let (link, node) = find(&app, &token).await?;
    if !unlocked(&link, &token, &headers) {
        return Ok(Json(json!({ "locked": true })));
    }
    Ok(Json(json!({ "locked": false, "name": node.name, "is_dir": node.is_dir, "size": node.size, "upload_only": link.upload_only })))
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
    let (link, node) = find(&app, &token).await?;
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

/// An item inside what a download link points at.
async fn inside(app: &App, token: &str, headers: &HeaderMap, rel: &str) -> AppResult<Node> {
    let (link, node) = find(app, token).await?;
    if !unlocked(&link, token, headers) {
        return Err(unauthorized("locked"));
    }
    if link.upload_only {
        return Err(forbidden());
    }
    if rel.is_empty() {
        return Ok(node);
    }
    if !valid_rel(rel) || !node.is_dir {
        return Err(not_found());
    }
    Ok(app.lib.get(&format!("{}/{rel}", node.path)).await?)
}

pub async fn list(State(app): State<App>, Path(token): Path<String>, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let dir = inside(&app, &token, &headers, &q.path).await?;
    let base = if q.path.is_empty() { String::new() } else { format!("{}/", q.path) };
    Ok(Json(app
        .lib
        .list(&dir.path)
        .await?
        .into_iter()
        .map(|n| json!({ "path": format!("{base}{}", n.name), "name": n.name, "is_dir": n.is_dir, "size": n.size }))
        .collect()))
}

pub async fn content(State(app): State<App>, Path(token): Path<String>, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Response> {
    let n = inside(&app, &token, &headers, &q.path).await?;
    if n.is_dir {
        return files::zip(&app, &n).await;
    }
    files::send(&app, &format!("{FILES}/{}", n.path), &n.name, &headers).await
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

/// One file as the request body. Never replaces anything: a taken name gets a number.
pub async fn upload(State(app): State<App>, Path(token): Path<String>, Query(q): Query<Named>, headers: HeaderMap, body: Body) -> AppResult<Response> {
    crate::activity::set_actor(None, "public link");
    let (link, node) = find(&app, &token).await?;
    if !unlocked(&link, &token, &headers) {
        return Err(unauthorized("locked"));
    }
    if !link.upload_only {
        return Err(forbidden());
    }
    if !valid_name(&q.name) {
        return Err(bad("bad_name"));
    }
    let length: u64 = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| bad("bad_upload"))?;
    let target = format!("{}/{}", node.path, q.name);
    access::fits(&app, &target, length, None).await?;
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
        app.lib.commit_new(&id, &target).await.map_err(AppError::from)?;
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = app.lib.root.remove_file(&tmp);
    }
    result?;
    Ok(StatusCode::CREATED.into_response())
}
