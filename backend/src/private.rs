//! The private folder: files are encrypted in the browser, and the server only keeps them (docs/PRIVATE-FOLDER.md).
//!
//! One per person, directly in their own folder. The rules that keep it apart are enforced where files are written and
//! moved (`Library`), not by each way in: only encrypted files go in, nothing moves across its edge, nobody else can
//! reach it.

use std::{
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use base64ct::{Base64, Encoding};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    api::App,
    auth::{self, Auth, User},
    error::{AppError, AppResult, bad, conflict, not_found},
    storage::{FILES, TMP},
};

pub const FOLDER: &str = "Private.encrypted";
pub const MAGIC: &[u8; 8] = b"CLDYPRV1";
const KEYS: &str = "keys.json";

/// Is this the private folder of its top folder, or anything inside it?
pub fn is_private(path: &str) -> bool {
    path.split('/').nth(1) == Some(FOLDER)
}

pub fn is_keys(path: &str) -> bool {
    is_private(path) && path.split('/').count() == 3 && path.ends_with("/keys.json")
}

/// The only places a file may be written to in there: directly inside, under a name that nothing else opens.
pub fn takes(path: &str) -> bool {
    path.split('/').count() == 3 && path.ends_with(".enc")
}

fn right_keys(keys: &str) -> bool {
    serde_json::from_str::<Value>(keys).is_ok_and(|k| k["v"] == 1 && k["pass"].is_object() && k["recovery"].is_object())
}

/// The copy on disk goes first: it travels with the files, so it still fits them after the database is restored from an
/// older backup, or lost.
async fn keys_of(app: &App, u: &User) -> AppResult<Option<String>> {
    if let Ok(file) = app.lib.root.open_read(&format!("{FILES}/{}/{FOLDER}/{KEYS}", u.username)) {
        let mut text = String::new();
        if file.take(4097).read_to_string(&mut text).is_ok() && text.len() <= 4096 && right_keys(&text) {
            return Ok(Some(text));
        }
    }
    let kept: Option<(String,)> = sqlx::query_as("SELECT keys FROM private_keys WHERE user_id = $1").bind(u.id).fetch_optional(&app.db).await?;
    Ok(kept.map(|k| k.0))
}

/// What the browser needs to list the folder: the start of each file, where its sealed name and date are.
pub async fn list(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let keys = keys_of(&app, &u).await?;
    let dir = format!("{}/{FOLDER}", u.username);
    let rows: Vec<(Uuid, String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT n.id, n.name, n.path, n.size, p.sealed FROM nodes n LEFT JOIN private_names p ON p.node_id = n.id
         WHERE n.parent = $1 AND n.trash_id IS NULL AND NOT n.is_dir AND n.name <> $2 ORDER BY n.mtime_ns DESC",
    )
    .bind(&dir)
    .bind(KEYS)
    .fetch_all(&app.db)
    .await?;
    let mut files = Vec::new();
    for (id, name, path, size, sealed) in rows {
        let Ok(file) = app.lib.root.open_read(&format!("{FILES}/{path}")) else { continue };
        let size = file.metadata().map_or(size, |m| m.size() as i64);
        // the header, then as much as it says the sealed details take
        let mut file = file;
        let mut head = Vec::new();
        (&mut file).take(44).read_to_end(&mut head)?;
        let details = head.get(10..12).map_or(0, |n| u16::from_be_bytes([n[0], n[1]]));
        file.take(u64::from(details).min(8192)).read_to_end(&mut head)?;
        files.push(json!({ "id": id, "name": name, "size": size, "sealed": sealed, "head": Base64::encode_string(&head) }));
    }
    Ok(Json(json!({ "keys": keys, "folder": FOLDER, "files": files })))
}

#[derive(Deserialize)]
pub struct Keys {
    keys: String,
    #[serde(default)]
    create: bool,
    #[serde(default)]
    password: String,
}

/// Sets the folder up (`create`), or wraps the same key under a new passphrase. The browser says which it means: a
/// set-up page left open elsewhere must never replace the key of files that are already there. Writing wrong keys would
/// lock them for good too, so a change needs the account password again.
pub async fn set_keys(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Json(r): Json<Keys>) -> AppResult<Json<Value>> {
    if r.keys.len() > 4096 || !right_keys(&r.keys) {
        return Err(bad("bad_request"));
    }
    let dir = format!("{}/{FOLDER}", u.username);
    let had = keys_of(&app, &u).await?.is_some();
    if r.create {
        // a folder of that name with ordinary files in it must not become the private one
        let (inside,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM nodes WHERE parent = $1 AND trash_id IS NULL AND name <> $2)")
            .bind(&dir)
            .bind(KEYS)
            .fetch_one(&app.db)
            .await?;
        if had {
            return Err(conflict("private_folder_exists"));
        }
        if inside || app.lib.root.stat(&format!("{FILES}/{dir}/{KEYS}")).is_ok() {
            return Err(conflict("private_folder_in_use"));
        }
        // only one of two at once gets the row
        let made = sqlx::query("INSERT INTO private_keys (user_id, keys) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(u.id)
            .bind(&r.keys)
            .execute(&app.db)
            .await?;
        if made.rows_affected() == 0 {
            return Err(conflict("private_folder_exists"));
        }
    } else {
        if !had {
            return Err(not_found());
        }
        auth::confirm(&app, &u, &headers, r.password).await?;
    }
    app.lib.make_private_folder(&dir).await?;
    // the copy on disk is not versioned: an old one would still open with the old passphrase
    let tmp = format!("{TMP}/{}", Uuid::now_v7().simple());
    let mut file = app.lib.root.create_new(&tmp)?;
    file.write_all(r.keys.as_bytes())?;
    file.sync_all()?;
    app.lib.root.rename(&tmp, &format!("{FILES}/{dir}/{KEYS}"))?;
    sqlx::query("INSERT INTO private_keys (user_id, keys) VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET keys = $2")
        .bind(u.id)
        .bind(&r.keys)
        .execute(&app.db)
        .await?;
    crate::audit::log(&app.db, "private_passphrase_set", &u.username, if r.create { "folder created" } else { "changed" }).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Name {
    sealed: String,
}

/// A new name for a file, sealed by the browser. The file itself is not touched.
pub async fn rename(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<Name>) -> AppResult<Json<Value>> {
    if r.sealed.len() > 8192 {
        return Err(bad("bad_name"));
    }
    let n = app.lib.by_id(node).await.map_err(AppError::from)?;
    if !n.path.starts_with(&format!("{}/{FOLDER}/", u.username)) {
        return Err(not_found());
    }
    sqlx::query("INSERT INTO private_names (node_id, sealed) VALUES ($1, $2) ON CONFLICT (node_id) DO UPDATE SET sealed = $2")
        .bind(node)
        .bind(&r.sealed)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}
