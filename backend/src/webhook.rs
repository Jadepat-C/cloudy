//! Telling other programs about changes. An administrator adds an address; it is sent a signed JSON message for each
//! entry in the history of a file that administrator can see. Permission is checked when a message is sent, so
//! nothing is said about files they have lost access to in the meantime.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    access::{self, READ, SHARE},
    api::App,
    auth::{self, Auth, admin, random_token},
    error::{AppResult, bad, not_found},
};

const MAX_HOOKS: i64 = 10;
/// Seconds to wait after each failure; then the message is given up.
const WAITS: [i32; 5] = [30, 120, 600, 3600, 21600];

/// Notes an event for every hook. Who may hear of it is decided when it is sent.
pub async fn queue(db: &PgPool, node: Uuid, actor: &str, action: &str, detail: &str) -> sqlx::Result<()> {
    let hooks: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM webhooks").fetch_all(db).await?;
    for (hook,) in hooks {
        sqlx::query("INSERT INTO webhook_queue (id, hook_id, node_id, actor, action, detail) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(Uuid::now_v7())
            .bind(hook)
            .bind(node)
            .bind(actor)
            .bind(action)
            .bind(detail)
            .execute(db)
            .await?;
    }
    Ok(())
}

pub fn signature(secret: &str, timestamp: i64, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(format!("{timestamp}.{body}").as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// Err says in a few words what went wrong.
async fn post(url: &str, sealed: &str, event: &str, body: Value) -> Result<(), String> {
    let secret = crate::crypto::open(sealed).map_err(|e| e.to_string())?;
    let (body, now) = (body.to_string(), Utc::now().timestamp());
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .user_agent("Cloudy")
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .post(url)
        .header("content-type", "application/json")
        .header("x-cloudy-event", event)
        .header("x-cloudy-timestamp", now)
        .header("x-cloudy-signature", signature(&secret, now, &body))
        .body(body)
        .send()
        .await
        .map_err(|_| "could not connect".to_string())?;
    if response.status().is_success() { Ok(()) } else { Err(format!("answered {}", response.status().as_u16())) }
}

#[derive(sqlx::FromRow)]
struct Waiting {
    id: Uuid,
    hook_id: Uuid,
    node_id: Uuid,
    actor: String,
    action: String,
    detail: String,
    at: DateTime<Utc>,
    tries: i32,
    url: String,
    secret: String,
    user_id: Uuid,
}

/// The message for one waiting event, or nothing if the hook's owner may no longer hear of it.
async fn message(app: &App, w: &Waiting) -> AppResult<Option<Value>> {
    let Some(owner) = auth::user_by_id(app, w.user_id).await?.filter(|u| u.is_admin) else { return Ok(None) };
    let node = app.lib.by_id(w.node_id).await?;
    let may = access::access(app, &owner, &node.path).await?;
    // who else has access is only for those who manage it, as in the file's history
    let need = if matches!(w.action.as_str(), "shared" | "link_created") { READ | SHARE } else { READ };
    if may & need != need {
        return Ok(None);
    }
    let Some((root, path)) = access::locate(app, &owner, &node).await? else { return Ok(None) };
    Ok(Some(json!({
        "id": w.id, "event": w.action, "actor": w.actor, "detail": w.detail, "at": w.at.timestamp_millis(),
        "file": { "id": node.id, "name": node.name, "path": path, "shared_root": root, "is_dir": node.is_dir, "size": node.size },
    })))
}

/// Sends the next message that is due. False when there is none.
async fn send_next(app: &App) -> AppResult<bool> {
    let due: Option<Waiting> = sqlx::query_as(
        "SELECT q.id, q.hook_id, q.node_id, q.actor, q.action, q.detail, q.at, q.tries, h.url, h.secret, h.user_id
         FROM webhook_queue q JOIN webhooks h ON h.id = q.hook_id WHERE q.next_try <= now() ORDER BY q.next_try, q.id LIMIT 1",
    )
    .fetch_optional(&app.db)
    .await?;
    let Some(w) = due else { return Ok(false) };
    let drop = || sqlx::query("DELETE FROM webhook_queue WHERE id = $1").bind(w.id).execute(&app.db);
    let Some(body) = message(app, &w).await.unwrap_or_default() else {
        drop().await?;
        return Ok(true);
    };
    let result = post(&w.url, &w.secret, &w.action, body).await;
    sqlx::query("UPDATE webhooks SET last_result = $2 WHERE id = $1")
        .bind(w.hook_id)
        .bind(result.as_ref().err().map_or("delivered", String::as_str))
        .execute(&app.db)
        .await?;
    match (result, WAITS.get(w.tries as usize)) {
        (Ok(()), _) | (Err(_), None) => {
            drop().await?;
        }
        (Err(_), Some(wait)) => {
            sqlx::query("UPDATE webhook_queue SET tries = tries + 1 WHERE id = $1").bind(w.id).execute(&app.db).await?;
            // the address is in trouble: everything for it waits, so other hooks aren't held up
            sqlx::query("UPDATE webhook_queue SET next_try = now() + make_interval(secs => $2) WHERE hook_id = $1")
                .bind(w.hook_id)
                .bind(f64::from(*wait))
                .execute(&app.db)
                .await?;
        }
    }
    Ok(true)
}

pub async fn run(app: App) {
    loop {
        match send_next(&app).await {
            Ok(true) => {}
            Ok(false) => tokio::time::sleep(Duration::from_secs(2)).await,
            Err(e) => {
                tracing::warn!(error = %e, "webhooks");
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    }
}

// ---------- managing them: each administrator has their own ----------

pub async fn list(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let rows: Vec<(Uuid, String, Option<String>)> =
        sqlx::query_as("SELECT id, url, last_result FROM webhooks WHERE user_id = $1 ORDER BY created_at").bind(u.id).fetch_all(&app.db).await?;
    Ok(Json(rows.into_iter().map(|(id, url, last)| json!({ "id": id, "url": url, "last_result": last })).collect()))
}

#[derive(Deserialize)]
pub struct New {
    url: String,
}

pub async fn add(State(app): State<App>, Auth(u): Auth, Json(r): Json<New>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let url = r.url.trim();
    if url.len() > 2000 || !reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
        return Err(bad("bad_url"));
    }
    let (have,): (i64,) = sqlx::query_as("SELECT count(*) FROM webhooks WHERE user_id = $1").bind(u.id).fetch_one(&app.db).await?;
    if have >= MAX_HOOKS {
        return Err(bad("bad_request"));
    }
    let secret = random_token();
    sqlx::query("INSERT INTO webhooks (id, user_id, url, secret) VALUES ($1, $2, $3, $4)")
        .bind(Uuid::now_v7())
        .bind(u.id)
        .bind(url)
        .bind(crate::crypto::seal(&secret))
        .execute(&app.db)
        .await?;
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    crate::audit::log(&app.db, "webhook_added", &host, "").await;
    // shown once, for the receiving end to check signatures with
    Ok(Json(json!({ "secret": secret })))
}

pub async fn remove(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    admin(&u)?;
    sqlx::query("DELETE FROM webhooks WHERE id = $1 AND user_id = $2").bind(id).bind(u.id).execute(&app.db).await?;
    crate::audit::log(&app.db, "webhook_removed", "", "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Sends a "ping" now and says how it went.
pub async fn test(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let (url, secret): (String, String) = sqlx::query_as("SELECT url, secret FROM webhooks WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(u.id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(not_found)?;
    let result = post(&url, &secret, "ping", json!({ "event": "ping", "at": Utc::now().timestamp_millis() })).await;
    Ok(Json(json!({ "ok": result.is_ok(), "result": result.err().unwrap_or("delivered".into()) })))
}
