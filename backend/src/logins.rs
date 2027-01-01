//! Where an account is signed in, its sign-in history and its device (WebDAV) passwords: for the person, and for an
//! admin looking after them.

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use axum_extra::extract::cookie::CookieJar;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    api::App,
    auth::{self, Auth, admin, token_hash},
    error::{AppResult, not_found},
};

const SHOWN: i64 = 50;

fn this_session(headers: &HeaderMap) -> String {
    CookieJar::from_headers(headers).get(auth::COOKIE).map(|c| token_hash(c.value())).unwrap_or_default()
}

/// `current` is the hash of the asking browser's own session.
async fn report(app: &App, user: Uuid, current: &str) -> AppResult<Value> {
    type Session = (Uuid, String, DateTime<Utc>, Option<DateTime<Utc>>, Option<String>, Option<String>);
    let sessions: Vec<Session> = sqlx::query_as(
        "SELECT id, token_hash, created_at, last_seen, ip, agent FROM sessions WHERE user_id = $1 AND expires_at > now()
         ORDER BY COALESCE(last_seen, created_at) DESC",
    )
    .bind(user)
    .fetch_all(&app.db)
    .await?;
    // not from before this account: a name can be used again after a deletion
    let log: Vec<(DateTime<Utc>, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT a.at, a.kind, a.detail, a.ip, a.agent FROM audit a JOIN users u ON a.target = u.username AND a.at >= u.created_at
         WHERE u.id = $1 AND a.kind IN ('sign_in', 'sign_out', 'sign_in_failed', 'password_reset') ORDER BY a.id DESC LIMIT $2",
    )
    .bind(user)
    .bind(SHOWN)
    .fetch_all(&app.db)
    .await?;
    let passwords: Vec<(Uuid, String, DateTime<Utc>, Option<DateTime<Utc>>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used FROM app_passwords WHERE user_id = $1 ORDER BY created_at")
            .bind(user)
            .fetch_all(&app.db)
            .await?;
    let ms = |t: DateTime<Utc>| t.timestamp_millis();
    Ok(json!({
        "sessions": sessions.into_iter().map(|(id, hash, created, seen, ip, agent)|
            json!({ "id": id, "created": ms(created), "seen": seen.map(ms), "ip": ip, "agent": agent, "current": hash == current })).collect::<Vec<_>>(),
        "log": log.into_iter().map(|(at, kind, detail, ip, agent)|
            json!({ "at": ms(at), "kind": kind, "detail": detail, "ip": ip, "agent": agent })).collect::<Vec<_>>(),
        "passwords": passwords.into_iter().map(|(id, name, created, used)|
            json!({ "id": id, "name": name, "created": ms(created), "used": used.map(ms) })).collect::<Vec<_>>(),
    }))
}

async fn end_session(app: &App, user: Uuid, id: Uuid) -> AppResult<()> {
    let done = sqlx::query("DELETE FROM sessions WHERE id = $1 AND user_id = $2").bind(id).bind(user).execute(&app.db).await?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(())
}

async fn end_passwords(app: &App, user: Uuid, only: Option<Uuid>) -> AppResult<u64> {
    let done = sqlx::query("DELETE FROM app_passwords WHERE user_id = $1 AND ($2::uuid IS NULL OR id = $2)")
        .bind(user)
        .bind(only)
        .execute(&app.db)
        .await?;
    if only.is_some() && done.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(done.rows_affected())
}

pub async fn mine(State(app): State<App>, Auth(u): Auth, headers: HeaderMap) -> AppResult<Json<Value>> {
    Ok(Json(report(&app, u.id, &this_session(&headers)).await?))
}

pub async fn end_mine(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    end_session(&app, u.id, id).await?;
    crate::audit::log(&app.db, "session_ended", &u.username, "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Every other browser, keeping this one.
pub async fn end_others(State(app): State<App>, Auth(u): Auth, headers: HeaderMap) -> AppResult<Json<Value>> {
    let done = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2").bind(u.id).bind(this_session(&headers)).execute(&app.db).await?;
    crate::audit::log(&app.db, "session_ended", &u.username, "all other browsers").await;
    Ok(Json(json!({ "ok": true, "ended": done.rows_affected() })))
}

pub async fn end_my_passwords(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let ended = end_passwords(&app, u.id, None).await?;
    crate::audit::log(&app.db, "app_password_removed", "all", "").await;
    Ok(Json(json!({ "ok": true, "ended": ended })))
}

async fn person(app: &App, name: &str) -> AppResult<Uuid> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE username = $1").bind(name).fetch_optional(&app.db).await?;
    Ok(row.ok_or_else(not_found)?.0)
}

pub async fn theirs(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Path(name): Path<String>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let id = person(&app, &name).await?;
    Ok(Json(report(&app, id, &this_session(&headers)).await?))
}

pub async fn end_theirs(State(app): State<App>, Auth(u): Auth, Path((name, id)): Path<(String, Uuid)>) -> AppResult<Json<Value>> {
    admin(&u)?;
    end_session(&app, person(&app, &name).await?, id).await?;
    crate::audit::log(&app.db, "user_updated", &name, "one browser signed out").await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn end_their_password(State(app): State<App>, Auth(u): Auth, Path((name, id)): Path<(String, Uuid)>) -> AppResult<Json<Value>> {
    admin(&u)?;
    end_passwords(&app, person(&app, &name).await?, Some(id)).await?;
    crate::audit::log(&app.db, "user_updated", &name, "device password removed").await;
    Ok(Json(json!({ "ok": true })))
}
