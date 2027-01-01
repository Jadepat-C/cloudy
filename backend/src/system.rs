//! For administrators: how full the disk is and who fills it, how the server is doing, and a notice for everyone.

use std::{
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    api::App,
    auth::{Auth, admin},
    error::{AppResult, bad},
    signin,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://api.github.com/repos/Jadepat-C/cloudy/releases/latest";
const ANNOUNCEMENT: &str = "announcement";
const MAX_TEXT: usize = 500;

static STARTED: OnceLock<DateTime<Utc>> = OnceLock::new();

pub fn started() {
    STARTED.get_or_init(Utc::now);
}

pub async fn storage(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let disk = rustix::fs::statvfs(&app.cfg.data_dir).map_err(std::io::Error::from)?;
    let (files, trash, versions): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(size), 0)::bigint FROM nodes WHERE NOT is_dir AND trash_id IS NULL),
                (SELECT COALESCE(sum(size), 0)::bigint FROM trash),
                (SELECT COALESCE(sum(size), 0)::bigint FROM versions)",
    )
    .fetch_one(&app.db)
    .await?;
    // by person's folder, or team folder ("Shared/name")
    let folders: Vec<(String, i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT t.top, t.bytes, t.files, q.bytes FROM
           (SELECT CASE WHEN split_part(path, '/', 1) = 'Shared' THEN 'Shared/' || split_part(path, '/', 2) ELSE split_part(path, '/', 1) END AS top,
                   sum(size)::bigint AS bytes, count(*) AS files
            FROM nodes WHERE NOT is_dir AND trash_id IS NULL GROUP BY 1) t
         LEFT JOIN quotas q ON q.top = t.top ORDER BY t.bytes DESC LIMIT 50",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({
        "disk_total": disk.f_blocks.saturating_mul(disk.f_frsize),
        "disk_free": disk.f_bavail.saturating_mul(disk.f_frsize),
        "files": files, "trash": trash, "versions": versions,
        "folders": folders.into_iter().map(|(name, bytes, files, limit)| json!({ "name": name, "bytes": bytes, "files": files, "limit": limit })).collect::<Vec<_>>(),
    })))
}

/// The newest release, asked of GitHub at most hourly. Nothing about this server is sent.
async fn latest_release() -> Option<Value> {
    static SEEN: LazyLock<Mutex<Option<(Instant, Option<Value>)>>> = LazyLock::new(Default::default);
    if let Some((at, v)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && at.elapsed() < Duration::from_secs(3600)
    {
        return v.clone();
    }
    let ask = async {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).user_agent("cloudy").build().ok()?;
        let r: Value = client.get(RELEASES).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
        let version = r["tag_name"].as_str()?.trim_start_matches('v').to_string();
        Some(json!({ "version": version, "url": r["html_url"].as_str()? }))
    };
    let v = ask.await;
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
    v
}

async fn answers(url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(3)).build() else { return false };
    client.get(url).send().await.is_ok_and(|r| r.status().is_success())
}

pub async fn system(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let (database, postgres, migrations): (i64, String, i64) = sqlx::query_as(
        "SELECT pg_database_size(current_database()), current_setting('server_version'), (SELECT count(*) FROM _sqlx_migrations)",
    )
    .fetch_one(&app.db)
    .await?;
    let (users, active, files): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users WHERE NOT disabled),
                (SELECT count(*) FROM users u WHERE NOT disabled AND EXISTS
                   (SELECT 1 FROM sessions s WHERE s.user_id = u.id AND COALESCE(s.last_seen, s.created_at) > now() - interval '30 days')),
                (SELECT count(*) FROM nodes WHERE NOT is_dir AND trash_id IS NULL)",
    )
    .fetch_one(&app.db)
    .await?;
    let worker = async {
        match &app.cfg.worker_url {
            Some(url) => Some(answers(&format!("{}/api/health", url.trim_end_matches('/'))).await),
            None => None,
        }
    };
    let office = async {
        match app.cfg.onlyoffice_internal_url.as_ref().or(app.cfg.onlyoffice_url.as_ref()) {
            Some(url) => Some(answers(&format!("{}/healthcheck", url.trim_end_matches('/'))).await),
            None => None,
        }
    };
    let latest = async {
        if app.cfg.update_check { latest_release().await } else { None }
    };
    let (worker, office, latest) = tokio::join!(worker, office, latest);
    let email = crate::mail::mailer(&app).await?.is_some();
    let last = crate::mail::last_send().map(|(at, error)| json!({ "at": at.timestamp_millis(), "ok": error.is_none(), "error": error }));
    Ok(Json(json!({
        "version": VERSION, "latest": latest, "started": STARTED.get().map(|t| t.timestamp_millis()),
        "email": { "enabled": email, "last": last },
        "users": users, "active": active, "files": files,
        "database": database, "postgres": postgres, "migrations": migrations,
        // null: not set up
        "worker": worker, "office": office,
    })))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Announcement {
    /// new on every save, so a new notice shows again to people who closed the old one
    id: Uuid,
    text: String,
    /// info | warning
    level: String,
    /// milliseconds; not shown after this
    until: Option<i64>,
}

async fn load(app: &App) -> AppResult<Option<Announcement>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = $1").bind(ANNOUNCEMENT).fetch_optional(&app.db).await?;
    Ok(row.and_then(|r| serde_json::from_str::<Announcement>(&r.0).ok()).filter(|a| !a.text.is_empty()))
}

/// For everyone signed in.
pub async fn announcement(State(app): State<App>, Auth(_): Auth) -> AppResult<Json<Option<Announcement>>> {
    Ok(Json(load(&app).await?.filter(|a| a.until.is_none_or(|t| t > Utc::now().timestamp_millis()))))
}

#[derive(Deserialize)]
pub struct Save {
    /// empty = take it down
    text: String,
    level: String,
    until: Option<i64>,
}

pub async fn save_announcement(State(app): State<App>, Auth(u): Auth, Json(r): Json<Save>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let text = r.text.trim();
    if text.chars().count() > MAX_TEXT || !["info", "warning"].contains(&r.level.as_str()) {
        return Err(bad("bad_announcement"));
    }
    let a = Announcement { id: Uuid::now_v7(), text: text.into(), level: r.level, until: r.until };
    signin::put(&app.db, ANNOUNCEMENT, &serde_json::to_string(&a).map_err(anyhow::Error::from)?).await?;
    crate::audit::log(&app.db, "announcement_saved", "", if text.is_empty() { "removed" } else { "" }).await;
    Ok(Json(json!({ "ok": true })))
}
