//! Notes are ordinary Markdown files: `cat`, search, sharing and WebDAV work on them as on any other.
//!
//! Each save says which state of the file it started from. If the file has changed since (someone else, or a shell),
//! the text goes into a copy beside it, so nothing is lost either way.

use std::{
    collections::HashMap,
    io::Write,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{
    access::{self, DOWNLOAD, MANAGE, WRITE},
    api::App,
    auth::{Auth, User},
    error::{AppResult, bad, not_found},
    library::{LibError, Node},
    storage::{FILES, TMP, valid_name},
};

const MAX: usize = 2 << 20;
const FOLDER: &str = "Notes";
/// While one person keeps typing, the file as it was is kept this often, not on every save.
const VERSION_EVERY: Duration = Duration::from_secs(600);

/// Who is editing each note: (person, the state they last saved, when a version was last kept).
pub type Editing = Mutex<HashMap<Uuid, (Uuid, String, Instant)>>;

fn rev(n: &Node) -> String {
    format!("{}-{}", n.mtime_ns, n.size)
}

fn parse_rev(rev: &str) -> AppResult<(i64, i64)> {
    rev.split_once('-').and_then(|(m, s)| Some((m.parse().ok()?, s.parse().ok()?))).ok_or_else(|| bad("bad_request"))
}

fn is_note(n: &Node) -> bool {
    !n.is_dir && n.name.to_ascii_lowercase().ends_with(".md")
}

async fn note(app: &App, u: &User, id: Uuid, need: u8) -> AppResult<Node> {
    let n = access::node(app, u, id, need).await?;
    if !is_note(&n) {
        return Err(not_found());
    }
    Ok(n)
}

/// The text as it is on disk now, with the matching state.
pub async fn open(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let n = note(&app, &u, id, DOWNLOAD).await?;
    let mut file = tokio::fs::File::from_std(app.lib.root.open_read(&format!("{FILES}/{}", n.path))?);
    let meta = file.metadata().await?;
    if meta.len() > MAX as u64 {
        return Err(bad("too_big_to_edit"));
    }
    let mut bytes = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut file, &mut bytes).await?;
    // saving would change the bytes of a file in another encoding
    let text = String::from_utf8(bytes).map_err(|_| bad("not_utf8"))?;
    let now = {
        use std::os::unix::fs::MetadataExt;
        format!("{}-{}", meta.mtime() * 1_000_000_000 + meta.mtime_nsec(), meta.len())
    };
    let may = access::access(&app, &u, &n.path).await?;
    Ok(Json(json!({ "id": n.id, "name": n.name, "text": text, "rev": now, "writable": may & WRITE != 0 })))
}

fn write_tmp(app: &App, text: &str) -> AppResult<String> {
    let id = Uuid::now_v7().simple().to_string();
    app.lib.root.create_new(&format!("{TMP}/{id}"))?.write_all(text.as_bytes())?;
    Ok(id)
}

#[derive(Deserialize)]
pub struct Save {
    text: String,
    rev: String,
}

pub async fn save(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>, Json(r): Json<Save>) -> AppResult<Json<Value>> {
    let n = note(&app, &u, id, WRITE | DOWNLOAD).await?;
    if r.text.len() > MAX {
        return Err(bad("too_big_to_edit"));
    }
    let from = parse_rev(&r.rev)?;
    access::fits(&app, &n.path, r.text.len() as u64, Some(n.id)).await?;
    let keep = {
        let editing = app.editing.lock().unwrap_or_else(|e| e.into_inner());
        !matches!(editing.get(&id), Some((who, last, kept)) if *who == u.id && *last == r.rev && kept.elapsed() < VERSION_EVERY)
    };
    let tmp = write_tmp(&app, &r.text)?;
    if let Some(saved) = app.lib.commit_edit(&tmp, n.id, from, keep).await? {
        let mut editing = app.editing.lock().unwrap_or_else(|e| e.into_inner());
        let kept = editing.get(&id).filter(|_| !keep).map_or_else(Instant::now, |e| e.2);
        editing.insert(id, (u.id, rev(&saved), kept));
        return Ok(Json(json!({ "rev": rev(&saved) })));
    }
    beside(&app, &u, &n, &tmp, r.text.len() as u64, FOLDER).await
}

/// The file changed elsewhere, or is gone: what was about to be saved goes beside it if they may add there,
/// otherwise into their own `folder`.
async fn beside(app: &App, u: &User, n: &Node, tmp: &str, size: u64, folder: &str) -> AppResult<Json<Value>> {
    let parent = n.path.rsplit_once('/').map_or("", |p| p.0);
    let beside = app.lib.get(&n.path).await.is_ok() && access::access(app, u, parent).await? & MANAGE != 0;
    let wanted = if beside { n.path.clone() } else { format!("{}/{folder}/{}", u.username, n.name) };
    access::fits(app, &wanted, size, None).await?;
    let copy = app.lib.commit_copy(tmp, &wanted, "conflict").await?;
    Ok(Json(json!({ "conflict": true, "id": copy.id, "name": copy.name, "rev": rev(&copy) })))
}

// ---------- PDF files changed in the browser: saved the same way ----------

const MAX_PDF: u64 = 200 << 20;

async fn pdf(app: &App, u: &User, id: Uuid, need: u8) -> AppResult<Node> {
    let n = access::node(app, u, id, need).await?;
    if n.is_dir || !n.name.to_ascii_lowercase().ends_with(".pdf") {
        return Err(not_found());
    }
    Ok(n)
}

/// What the editor needs before fetching the bytes. Read first: a change in between then shows as a conflict.
pub async fn pdf_open(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let n = pdf(&app, &u, id, DOWNLOAD).await?;
    let meta = app.lib.root.stat(&format!("{FILES}/{}", n.path))?;
    let may = access::access(&app, &u, &n.path).await?;
    let (root, path) = access::locate(&app, &u, &n).await?.ok_or_else(not_found)?;
    Ok(Json(json!({ "name": n.name, "root": root, "path": path, "rev": format!("{}-{}", meta.mtime_ns, meta.size), "writable": may & WRITE != 0 })))
}

#[derive(Deserialize)]
pub struct From {
    rev: String,
}

/// The whole new file as the body; the old one becomes a version.
pub async fn pdf_save(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>, Query(q): Query<From>, body: Body) -> AppResult<Json<Value>> {
    let n = pdf(&app, &u, id, WRITE | DOWNLOAD).await?;
    let from = parse_rev(&q.rev)?;
    let tmp = Uuid::now_v7().simple().to_string();
    let written = async {
        let mut file = tokio::fs::File::from_std(app.lib.root.create_new(&format!("{TMP}/{tmp}"))?);
        let mut data = body.into_data_stream();
        let mut size = 0u64;
        while let Some(chunk) = data.next().await {
            let chunk = chunk.map_err(|_| bad("upload_interrupted"))?;
            if size == 0 && !chunk.starts_with(b"%PDF-") {
                return Err(bad("bad_request"));
            }
            size += chunk.len() as u64;
            if size > MAX_PDF {
                return Err(bad("too_big_to_edit"));
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        if size == 0 {
            return Err(bad("bad_request"));
        }
        access::fits(&app, &n.path, size, Some(n.id)).await?;
        Ok(size)
    }
    .await;
    let result = match written {
        Ok(size) => match app.lib.commit_edit(&tmp, n.id, from, true).await {
            Ok(Some(saved)) => Ok(Json(json!({ "rev": rev(&saved) }))),
            Ok(None) => beside(&app, &u, &n, &tmp, size, "PDF").await,
            Err(e) => Err(e.into()),
        },
        Err(e) => Err(e),
    };
    // gone already if it was saved
    let _ = app.lib.root.remove_file(&format!("{TMP}/{tmp}"));
    result
}

#[derive(Deserialize)]
pub struct New {
    name: String,
}

/// A new note in one's own Notes folder.
pub async fn create(State(app): State<App>, Auth(u): Auth, Json(r): Json<New>) -> AppResult<Json<Value>> {
    let name = format!("{}.md", r.name.trim().trim_end_matches(".md"));
    if r.name.trim().is_empty() || !valid_name(&name) {
        return Err(bad("bad_name"));
    }
    let folder = format!("{}/{FOLDER}", u.username);
    match app.lib.mkdir(&folder).await {
        Ok(_) | Err(LibError::Exists) => {}
        Err(e) => return Err(e.into()),
    }
    let path = format!("{folder}/{name}");
    if app.lib.root.stat(&format!("{FILES}/{path}")).is_ok() {
        return Err(LibError::Exists.into());
    }
    let tmp = write_tmp(&app, "")?;
    let n = app.lib.commit(&tmp, &path, None).await?;
    Ok(Json(json!({ "id": n.id })))
}
