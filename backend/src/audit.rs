//! A record for administrators of sign-ins (and failed ones) and of changes to accounts, access and settings.
//! Writing never fails a request. Nothing secret goes in: no passwords, tokens, links or keys.
//! What happens to a file is in that file's own activity (activity.rs).

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, Query, Request, State},
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{activity, api::App, auth, auth::Auth, error::AppResult, throttle};

pub const KEEP_DAYS: i32 = 365;
const PAGE: i64 = 100;

tokio::task_local! {
    static ADDRESS: String;
    static AGENT: String;
}

/// Where the current request comes from, and with what.
pub fn from_ip() -> Option<String> {
    ADDRESS.try_with(Clone::clone).ok()
}
pub fn from_agent() -> Option<String> {
    AGENT.try_with(Clone::clone).ok().filter(|a| !a.is_empty())
}

/// Notes where each request comes from, by the same proxy rules as the rate limits.
pub async fn address(State(app): State<App>, req: Request, next: Next) -> Response {
    match req.extensions().get::<ConnectInfo<SocketAddr>>() {
        Some(peer) => {
            let ip = throttle::client_ip(peer.0, req.headers(), app.cfg.trust_proxy).to_string();
            let agent = req.headers().get(axum::http::header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
            let agent: String = agent.chars().take(300).collect();
            ADDRESS.scope(ip, AGENT.scope(agent, next.run(req))).await
        }
        None => next.run(req).await,
    }
}

/// Records something done in the current request by whoever is signed in.
pub async fn log(db: &PgPool, kind: &str, target: &str, detail: &str) {
    write(db, &activity::actor().1, kind, target, detail).await;
}

pub async fn write(db: &PgPool, actor: &str, kind: &str, target: &str, detail: &str) {
    let cut = |s: &str| s.chars().take(500).collect::<String>();
    let done = sqlx::query("INSERT INTO audit (id, actor, kind, target, detail, ip, agent) VALUES ($1, $2, $3, $4, $5, $6, $7)")
        .bind(Uuid::now_v7())
        .bind(cut(actor))
        .bind(kind)
        .bind(cut(target))
        .bind(cut(detail))
        .bind(from_ip())
        .bind(from_agent())
        .execute(db)
        .await;
    if let Err(e) = done {
        tracing::warn!(error = %e, kind, "couldn't write the audit log");
    }
}

/// A sign-in that was turned away. The name is kept only if there is such an account: people type passwords into the
/// wrong box.
pub async fn failed(db: &PgPool, name: &str, method: &str) {
    let known: Option<(String,)> = sqlx::query_as("SELECT username FROM users WHERE lower(username) = lower($1)")
        .bind(name.trim())
        .fetch_optional(db)
        .await
        .unwrap_or_default();
    write(db, "", "sign_in_failed", known.as_ref().map_or("(no such account)", |k| &k.0), method).await;
}

pub async fn forget_old(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM audit WHERE at < now() - make_interval(days => $1)").bind(KEEP_DAYS).execute(db).await?;
    Ok(())
}

fn topic(name: &str) -> &'static [&'static str] {
    match name {
        "signin" => &["sign_in", "sign_out", "sign_in_failed", "link_password_failed"],
        "failed" => &["sign_in_failed", "link_password_failed"],
        "account" => &[
            "password_changed", "twofa_enabled", "twofa_disabled", "recovery_code_used", "passkey_added", "passkey_removed", "sso_linked",
            "sso_unlinked", "session_ended", "app_password_created", "app_password_removed", "private_passphrase_set",
        ],
        "people" => &["user_created", "user_updated", "invite_created", "group_saved", "group_deleted", "quota_set", "team_created"],
        "sharing" => &["share_added", "share_removed", "link_created", "link_changed", "link_removed", "trash_purged", "locked", "unlocked"],
        "settings" => &["signin_settings", "sso_provider_saved", "sso_provider_removed", "role_saved", "role_removed", "announcement_saved", "webhook_added", "webhook_removed", "google_client_set"],
        _ => &[],
    }
}

#[derive(Deserialize)]
pub struct List {
    #[serde(default)]
    topic: String,
    /// the id of the last entry already shown
    before: Option<Uuid>,
}

pub async fn list(State(app): State<App>, Auth(u): Auth, Query(q): Query<List>) -> AppResult<Json<Value>> {
    auth::admin(&u)?;
    let rows: Vec<(Uuid, DateTime<Utc>, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, at, actor, kind, target, detail, ip FROM audit
         WHERE ($1::uuid IS NULL OR id < $1) AND (cardinality($2::text[]) = 0 OR kind = ANY($2))
         ORDER BY id DESC LIMIT $3",
    )
    .bind(q.before)
    .bind(topic(&q.topic))
    .bind(PAGE + 1)
    .fetch_all(&app.db)
    .await?;
    let more = rows.len() as i64 > PAGE;
    let entries: Vec<Value> = rows
        .into_iter()
        .take(PAGE as usize)
        .map(|(id, at, actor, kind, target, detail, ip)| {
            json!({ "id": id, "at": at.timestamp_millis(), "actor": actor, "kind": kind, "target": target, "detail": detail, "ip": ip })
        })
        .collect();
    Ok(Json(json!({ "entries": entries, "more": more })))
}
