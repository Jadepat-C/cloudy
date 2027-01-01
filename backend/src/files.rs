//! File API. Paths from the browser are relative to the person's own folder; `home` adds the prefix, and nothing
//! reaches the library without it.

use std::{collections::HashSet, io::SeekFrom, os::unix::fs::FileExt, sync::Arc};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64ct::{Base64, Encoding};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::{
    api::App,
    access::{self, DOWNLOAD, MANAGE, Place, READ, SHARE, WRITE, place},
    auth::{Auth, User},
    error::{AppError, AppResult, bad, conflict, forbidden, not_found},
    library::Node,
    storage::{FILES, TMP},
};

/// A root (a shared item's id; none = the person's own folder) and a path inside it.
#[derive(Deserialize)]
pub struct At {
    root: Option<Uuid>,
    #[serde(default)]
    path: String,
}

fn view(at: &Place, n: &Node) -> Value {
    json!({ "id": n.id, "path": at.relative(&n.path), "name": n.name, "is_dir": n.is_dir, "size": n.size,
            "modified": n.mtime_ns / 1_000_000 })
}

/// JSON with an ETag of its content, so a poll that finds nothing new sends nothing.
fn unchanged_or(headers: &HeaderMap, value: Value) -> Response {
    let body = value.to_string();
    let etag = format!("\"{}\"", hex::encode(&Sha256::digest(body.as_bytes())[..12]));
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let head = [(header::ETAG, etag), (header::CONTENT_TYPE, "application/json".into()), (header::CACHE_CONTROL, "private, no-cache".into())];
    (head, body).into_response()
}

/// A folder's entries, with what the person may do there and their own marks.
pub async fn list(State(app): State<App>, Auth(u): Auth, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Response> {
    let at = place(&app, &u, q.root, &q.path).await?;
    let perms = access::require(&app, &u, &at.path, READ).await?;
    let dir = app.lib.get(&at.path).await?;
    if !dir.is_dir {
        return Err(not_found());
    }
    let nodes = app.lib.list(&at.path).await?;
    let ids: Vec<Uuid> = nodes.iter().map(|n| n.id).collect();
    let favourites: Vec<(Uuid,)> = sqlx::query_as("SELECT node_id FROM favourites WHERE user_id = $1 AND node_id = ANY($2)")
        .bind(u.id)
        .bind(&ids)
        .fetch_all(&app.db)
        .await?;
    let favourites: HashSet<Uuid> = favourites.into_iter().map(|r| r.0).collect();
    let tags: Vec<(Uuid, String)> = sqlx::query_as("SELECT node_id, tag FROM tags WHERE user_id = $1 AND node_id = ANY($2) ORDER BY tag")
        .bind(u.id)
        .bind(&ids)
        .fetch_all(&app.db)
        .await?;
    let thumbs = crate::index::with_thumbnail(&app, &ids).await?;
    let locks: Vec<(Uuid, bool)> = sqlx::query_as("SELECT id, read_only FROM nodes WHERE locked AND id = ANY($1)").bind(&ids).fetch_all(&app.db).await?;
    let locked: HashSet<Uuid> = locks.iter().map(|r| r.0).collect();
    let view_only: HashSet<Uuid> = locks.iter().filter(|r| r.1).map(|r| r.0).collect();
    let entries: Vec<Value> = nodes
        .iter()
        .map(|n| {
            let mut v = view(&at, n);
            v["favourite"] = favourites.contains(&n.id).into();
            v["thumb"] = thumbs.contains(&n.id).into();
            v["locked"] = locked.contains(&n.id).into();
            v["view_only"] = view_only.contains(&n.id).into();
            v["tags"] = tags.iter().filter(|t| t.0 == n.id).map(|t| Value::from(t.1.clone())).collect();
            v
        })
        .collect();
    Ok(unchanged_or(&headers, json!({
        "id": dir.id, "perms": access::to_names(perms), "entries": entries,
        // inside a locked folder, and whether this person is one who locks and unlocks here
        "locked": app.lib.covered(&at.path).await?, "may_lock": may_purge(&app, &u, &at.path).await?,
    })))
}

pub async fn new_folder(State(app): State<App>, Auth(u): Auth, Json(r): Json<At>) -> AppResult<Json<Value>> {
    let at = place(&app, &u, r.root, &r.path).await?.inside()?;
    access::require(&app, &u, &at.path, MANAGE).await?;
    let n = app.lib.mkdir(&at.path).await?;
    Ok(Json(view(&at, &n)))
}

#[derive(Deserialize)]
pub struct MoveReq {
    root: Option<Uuid>,
    from: String,
    /// the destination's root; the same as `root` when absent and `to_home` isn't set
    to_root: Option<Uuid>,
    #[serde(default)]
    to_home: bool,
    to: String,
}

pub async fn rename(State(app): State<App>, Auth(u): Auth, Json(r): Json<MoveReq>) -> AppResult<Json<Value>> {
    let from = place(&app, &u, r.root, &r.from).await?.inside()?;
    let to_root = if r.to_home { None } else { r.to_root.or(r.root) };
    let to = place(&app, &u, to_root, &r.to).await?.inside()?;
    // moving takes it away from here and adds it there
    access::require(&app, &u, &from.path, MANAGE).await?;
    access::require(&app, &u, &to.path, MANAGE).await?;
    let other_owner = access::top_of(&from.path) != access::top_of(&to.path);
    if other_owner {
        // otherwise "may edit but not download" could be undone by moving the file into one's own folder
        access::require(&app, &u, &from.path, DOWNLOAD).await?;
        let n = app.lib.get(&from.path).await?;
        let size = n.size + app.lib.descendants(&from.path).await?.iter().map(|c| c.size).sum::<i64>();
        access::fits(&app, &to.path, size as u64, None).await?;
    }
    if other_owner {
        access::move_out(&app, &u, &from.path, &to.path).await?;
    } else {
        app.lib.rename(&from.path, &to.path).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn trash(State(app): State<App>, Auth(u): Auth, Json(r): Json<At>) -> AppResult<Json<Value>> {
    let at = place(&app, &u, r.root, &r.path).await?.inside()?;
    access::require(&app, &u, &at.path, MANAGE).await?;
    let id = app.lib.trash(&at.path).await?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

/// What was deleted from places this person can change.
pub async fn trash_list(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let mut out = Vec::new();
    for t in app.lib.all_trashed().await? {
        if access::granted(&app, &u, &t.path).await? & (READ | MANAGE) == READ | MANAGE {
            let shown = t.path.strip_prefix(&format!("{}/", u.username)).unwrap_or(&t.path);
            out.push(json!({ "id": t.id, "path": shown, "name": t.name, "is_dir": t.is_dir, "size": t.size,
                             "deleted": t.deleted_at.timestamp_millis(), "purge": may_purge(&app, &u, &t.path).await? }));
        }
    }
    Ok(Json(Value::Array(out)))
}

/// Destroying what is in a trash is for whoever the folder belongs to: its owner, or a team folder's managers. Others
/// who may manage can only put things back.
pub(crate) async fn may_purge(app: &App, u: &User, path: &str) -> AppResult<bool> {
    let top = access::top_of(path);
    Ok(top == u.username || (access::is_under(top, access::TEAM) && access::access(app, u, top).await? & SHARE != 0))
}

async fn own_trash(app: &App, u: &User, id: Uuid) -> AppResult<String> {
    let path = app.lib.trash_item(id).await?.path;
    let have = access::granted(app, u, &path).await?;
    if have & READ == 0 {
        return Err(not_found());
    }
    if have & MANAGE == 0 {
        return Err(forbidden());
    }
    Ok(path)
}

#[derive(Deserialize)]
pub struct LockReq {
    locked: bool,
    #[serde(default)]
    view_only: bool,
}

/// Locking is for the folder's owner, or a team folder's managers, and holds for them too until they unlock.
pub async fn lock(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<LockReq>) -> AppResult<Json<Value>> {
    let n = access::node(&app, &u, node, READ).await?;
    if !may_purge(&app, &u, &n.path).await? {
        return Err(forbidden());
    }
    app.lib.set_locked(n.id, r.locked, r.view_only).await?;
    let how = if r.locked && r.view_only { "view only" } else { "" };
    crate::audit::log(&app.db, if r.locked { "locked" } else { "unlocked" }, &n.path, how).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn restore(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    own_trash(&app, &u, id).await?;
    let path = app.lib.restore(id).await?;
    Ok(Json(json!({ "name": path.rsplit('/').next() })))
}

pub async fn purge(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let path = own_trash(&app, &u, id).await?;
    if !may_purge(&app, &u, &path).await? {
        return Err(forbidden());
    }
    app.lib.purge(id).await?;
    crate::audit::log(&app.db, "trash_purged", &path, "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Destroys everything in the trash that this person may destroy. What others deleted from folders they only manage
/// stays.
pub async fn empty_trash(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let mut mine = Vec::new();
    for t in app.lib.all_trashed().await? {
        if access::granted(&app, &u, &t.path).await? & (READ | MANAGE) == READ | MANAGE && may_purge(&app, &u, &t.path).await? {
            mine.push((t.id, t.path));
        }
    }
    let count = mine.len();
    // a closed tab must not leave it half done
    let (lib, ids): (_, Vec<Uuid>) = (app.lib.clone(), mine.iter().map(|m| m.0).collect());
    crate::activity::detached(async move {
        for id in ids {
            match lib.purge(id).await {
                // restored or purged meanwhile
                Ok(()) | Err(crate::library::LibError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    for (_, path) in &mine {
        crate::audit::log(&app.db, "trash_purged", path, "").await;
    }
    Ok(Json(json!({ "ok": true, "removed": count })))
}

pub async fn versions(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    access::node(&app, &u, node, READ).await?;
    let list = app.lib.versions(node).await?;
    Ok(Json(list.into_iter().map(|v| json!({ "id": v.id, "size": v.size, "created": v.created_at.timestamp_millis() })).collect()))
}

pub async fn restore_version(State(app): State<App>, Auth(u): Auth, Path((node, version)): Path<(Uuid, Uuid)>) -> AppResult<Json<Value>> {
    let n = access::node(&app, &u, node, WRITE).await?;
    let source = app.lib.version_path(node, version).await?;
    access::fits(&app, &n.path, app.lib.root.stat(&source)?.size as u64, None).await?;
    app.lib.restore_version(node, version).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn version_content(
    State(app): State<App>,
    Auth(u): Auth,
    Path((node, version)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let n = access::node(&app, &u, node, DOWNLOAD).await?;
    let path = app.lib.version_path(node, version).await?;
    send(&app, &path, &n.name, &headers).await
}

/// A file's content, or a folder as a zip.
pub async fn content(State(app): State<App>, Auth(u): Auth, Query(q): Query<At>, headers: HeaderMap) -> AppResult<Response> {
    let at = place(&app, &u, q.root, &q.path).await?;
    access::require(&app, &u, &at.path, DOWNLOAD).await?;
    let n = app.lib.get(&at.path).await?;
    if n.is_dir {
        return zip(&app, &n).await;
    }
    send(&app, &format!("{FILES}/{}", n.path), &n.name, &headers).await
}

/// Hands a blocking writer's bytes to the response.
struct ToResponse(tokio::sync::mpsc::Sender<std::io::Result<Vec<u8>>>);

impl std::io::Write for ToResponse {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.blocking_send(Ok(buf.to_vec())).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn attachment(name: &str) -> String {
    let encoded: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    format!("attachment; filename*=UTF-8''{encoded}")
}

/// A folder as a zip, made while it is sent. Not compressed: it costs little and most large files are already.
pub async fn zip(app: &App, folder: &Node) -> AppResult<Response> {
    let entries = app.lib.descendants(&folder.path).await?;
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(4);
    let (root, base, top) = (app.lib.root.clone(), folder.path.clone(), folder.name.clone());
    let errors = tx.clone();
    tokio::task::spawn_blocking(move || {
        let write = || -> anyhow::Result<()> {
            let buffered = std::io::BufWriter::with_capacity(256 * 1024, ToResponse(tx));
            let mut zip = zip::ZipWriter::new_stream(buffered);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
            for n in entries {
                let name = format!("{top}{}", &n.path[base.len()..]);
                if n.is_dir {
                    zip.add_directory(name, options)?;
                } else {
                    // gone or replaced since the listing: leave it out rather than fail the whole download
                    let Ok(mut file) = root.open_read(&format!("{FILES}/{}", n.path)) else { continue };
                    zip.start_file(name, options)?;
                    std::io::copy(&mut file, &mut zip)?;
                }
            }
            std::io::Write::flush(&mut zip.finish()?.into_inner())?;
            Ok(())
        };
        if let Err(e) = write() {
            // ends the response with an error, so a partial zip isn't mistaken for a whole one
            let _ = errors.blocking_send(Err(std::io::Error::other(e.to_string())));
        }
    });
    let stream = futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    let head = [
        (header::CONTENT_TYPE, "application/zip".to_string()),
        (header::CONTENT_DISPOSITION, attachment(&format!("{}.zip", folder.name))),
    ];
    Ok((head, Body::from_stream(stream)).into_response())
}

/// "bytes=a-b", "bytes=a-", "bytes=-n" as inclusive offsets. None = send everything.
fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = h.strip_prefix("bytes=")?.split_once('-')?;
    let last = len.checked_sub(1)?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 {
            return None;
        }
        (len.saturating_sub(n), last)
    } else {
        (a.parse().ok()?, if b.is_empty() { last } else { b.parse::<u64>().ok()?.min(last) })
    };
    (start <= end && start <= last).then_some((start, end))
}

/// Always a download: a user's HTML or SVG must never run as a page on our origin.
pub async fn send(app: &App, rel: &str, name: &str, headers: &HeaderMap) -> AppResult<Response> {
    let mut file = tokio::fs::File::from_std(app.lib.root.open_read(rel)?);
    let meta = file.metadata().await?;
    let len = meta.len();
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    let etag = format!("\"{:x}-{:x}\"", stamp.as_nanos(), len);
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == etag.as_bytes()) {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response());
    }
    let base = [
        (header::CONTENT_TYPE, mime_guess::from_path(name).first_or_octet_stream().to_string()),
        (header::CONTENT_DISPOSITION, attachment(name)),
        (header::ACCEPT_RANGES, "bytes".to_string()),
        (header::ETAG, etag.clone()),
    ];
    // a resumed download of a file that has changed since starts over
    let same = headers.get(header::IF_RANGE).is_none_or(|v| v.as_bytes() == etag.as_bytes());
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).filter(|_| same).and_then(|h| parse_range(h, len));
    Ok(match range {
        Some((start, end)) => {
            file.seek(SeekFrom::Start(start)).await?;
            let n = end - start + 1;
            (
                StatusCode::PARTIAL_CONTENT,
                base,
                [(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}")), (header::CONTENT_LENGTH, n.to_string())],
                Body::from_stream(ReaderStream::with_capacity(file.take(n), 64 * 1024)),
            )
                .into_response()
        }
        None => (base, [(header::CONTENT_LENGTH, len.to_string())], Body::from_stream(ReaderStream::with_capacity(file.take(len), 64 * 1024)))
            .into_response(),
    })
}

// Resumable uploads: the parts of the tus 1.0 protocol (creation, termination) that tus-js-client uses.

const TUS: (HeaderName, &str) = (HeaderName::from_static("tus-resumable"), "1.0.0");
const OFFSET: HeaderName = HeaderName::from_static("upload-offset");
const LENGTH: HeaderName = HeaderName::from_static("upload-length");

fn number(headers: &HeaderMap, name: &HeaderName) -> AppResult<u64> {
    headers.get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| bad("bad_upload"))
}

/// An entry of Upload-Metadata ("key base64,key base64").
fn metadata(headers: &HeaderMap, key: &str) -> Option<String> {
    let meta = headers.get("upload-metadata")?.to_str().ok()?;
    let value = meta.split(',').find_map(|kv| kv.trim().strip_prefix(key)?.strip_prefix(' '))?;
    String::from_utf8(Base64::decode_vec(value).ok()?).ok()
}

pub async fn create_upload(State(app): State<App>, Auth(u): Auth, headers: HeaderMap) -> AppResult<Response> {
    let length = number(&headers, &LENGTH)?;
    let root = metadata(&headers, "root").and_then(|v| v.parse().ok());
    let at = place(&app, &u, root, &metadata(&headers, "path").ok_or_else(|| bad("bad_upload"))?).await?.inside()?;
    access::require(&app, &u, &at.path, access::saving(&app, &at.path).await).await?;
    let target = at.path;
    // the file's own modification time, so it isn't replaced by the time of the upload
    let modified: Option<i64> = metadata(&headers, "modified").and_then(|v| v.parse().ok());
    if app.lib.get(&target).await.is_ok_and(|n| n.is_dir) {
        return Err(conflict("already_exists"));
    }
    // fail now rather than after hours of uploading
    access::fits(&app, &target, length, None).await?;
    let id = Uuid::new_v4();
    app.lib.root.create_new(&format!("{TMP}/{id}"))?;
    if length == 0 {
        app.lib.commit(&id.to_string(), &target, modified).await?;
    } else {
        sqlx::query("INSERT INTO uploads (id, user_id, target, length, modified_ms) VALUES ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(u.id)
            .bind(&target)
            .bind(length as i64)
            .bind(modified)
            .execute(&app.db)
            .await?;
    }
    Ok((StatusCode::CREATED, [TUS], [(header::LOCATION, format!("/api/uploads/{id}"))]).into_response())
}

/// Turns a fully received upload into the file. Any failure is a 5xx, so the client keeps the data and tries again
/// (on a 4xx it would start over).
async fn finish(app: &App, u: &User, id: Uuid, target: &str, length: u64) -> AppResult<()> {
    // access may have been taken away, or the folder filled up, while the upload ran
    access::require(app, u, target, access::saving(app, target).await).await?;
    access::fits(app, target, 0, Some(id)).await?;
    if access::room(app, target, Some(id)).await?.is_some_and(|r| length > r) {
        return Err(AppError::Code(StatusCode::PAYLOAD_TOO_LARGE, "storage_full"));
    }
    let (modified,): (Option<i64>,) = sqlx::query_as("SELECT modified_ms FROM uploads WHERE id = $1").bind(id).fetch_one(&app.db).await?;
    if let Err(e) = app.lib.commit(&id.to_string(), target, modified).await {
        tracing::warn!(error = %e, path = %target, "could not save a finished upload");
        return Err(AppError::Code(StatusCode::SERVICE_UNAVAILABLE, "commit_failed"));
    }
    sqlx::query("DELETE FROM uploads WHERE id = $1").bind(id).execute(&app.db).await?;
    Ok(())
}

async fn upload_row(app: &App, u: &User, id: Uuid) -> AppResult<(String, u64)> {
    let row: Option<(Uuid, String, i64)> =
        sqlx::query_as("SELECT user_id, target, length FROM uploads WHERE id = $1").bind(id).fetch_optional(&app.db).await?;
    match row {
        Some((owner, target, length)) if owner == u.id => Ok((target, length as u64)),
        Some(_) => Err(forbidden()),
        None => Err(not_found()),
    }
}

fn uploaded(app: &App, id: Uuid) -> AppResult<u64> {
    Ok(app.lib.root.stat(&format!("{TMP}/{id}"))?.size as u64)
}

/// A client that is told everything arrived reports success, so the file must be saved before saying so.
pub async fn upload_status(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Response> {
    let (target, length) = upload_row(&app, &u, id).await?;
    let _busy = app.claim_upload(id).ok_or_else(|| AppError::Code(StatusCode::LOCKED, "upload_busy"))?;
    let offset = match app.lib.root.stat(&format!("{TMP}/{id}")) {
        Ok(m) => {
            let offset = m.size as u64;
            if offset == length {
                finish(&app, &u, id, &target, length).await?;
            }
            offset
        }
        // already moved into place; only the record was left behind
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            sqlx::query("DELETE FROM uploads WHERE id = $1").bind(id).execute(&app.db).await?;
            length
        }
        Err(e) => return Err(e.into()),
    };
    Ok((
        StatusCode::OK,
        [TUS],
        [(OFFSET, offset.to_string()), (LENGTH, length.to_string()), (header::CACHE_CONTROL, "no-store".into())],
    )
        .into_response())
}

pub async fn upload_chunk(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>, headers: HeaderMap, body: Body) -> AppResult<Response> {
    let (target, length) = upload_row(&app, &u, id).await?;
    // one writer per upload; a client that reconnects waits for the dropped request to end
    let _busy = app.claim_upload(id).ok_or_else(|| AppError::Code(StatusCode::LOCKED, "upload_busy"))?;
    let mut offset = uploaded(&app, id)?;
    if number(&headers, &OFFSET)? != offset {
        return Err(conflict("wrong_offset"));
    }
    // written at explicit positions: a write still in flight from an abandoned request can't land anywhere else
    let file = Arc::new(app.lib.root.open_write(&format!("{TMP}/{id}"))?);
    let mut stream = body.into_data_stream();
    // whatever arrives before a dropped connection is kept
    let mut failed = None;
    loop {
        let chunk = match tokio::time::timeout(std::time::Duration::from_secs(60), stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(None) => break,
            Ok(Some(Err(_))) | Err(_) => {
                failed = Some(bad("upload_interrupted"));
                break;
            }
        };
        if offset + chunk.len() as u64 > length {
            failed = Some(bad("too_long"));
            break;
        }
        let (f, len) = (file.clone(), chunk.len() as u64);
        tokio::task::spawn_blocking(move || f.write_all_at(&chunk, offset)).await.map_err(anyhow::Error::from)??;
        offset += len;
    }
    tokio::task::spawn_blocking(move || file.sync_data()).await.map_err(anyhow::Error::from)??;
    if let Some(e) = failed {
        return Err(e);
    }
    if offset == length && uploaded(&app, id)? == length {
        finish(&app, &u, id, &target, length).await?;
    }
    Ok((StatusCode::NO_CONTENT, [TUS], [(OFFSET, offset.to_string())]).into_response())
}

pub async fn cancel_upload(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Response> {
    upload_row(&app, &u, id).await?;
    let _busy = app.claim_upload(id).ok_or_else(|| AppError::Code(StatusCode::LOCKED, "upload_busy"))?;
    let _ = app.lib.root.remove_file(&format!("{TMP}/{id}"));
    sqlx::query("DELETE FROM uploads WHERE id = $1").bind(id).execute(&app.db).await?;
    Ok((StatusCode::NO_CONTENT, [TUS]).into_response())
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-4", 10), Some((0, 4)));
        assert_eq!(parse_range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=-30", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=4-99", 10), Some((4, 9)));
        assert_eq!(parse_range("bytes=10-", 10), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }
}
