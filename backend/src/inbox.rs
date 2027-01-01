//! Notifications, in the app and (for shares and mentions) by email.

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    access::{self, is_under},
    api::App,
    auth::{Auth, User},
    error::AppResult,
    library::Node,
};

pub async fn store(db: &PgPool, user: Uuid, kind: &str, actor: &str, node: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, actor, node_id) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, node_id, kind) WHERE read_at IS NULL DO UPDATE SET actor = $4, created_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(user)
    .bind(kind)
    .bind(actor)
    .bind(node)
    .execute(db)
    .await?;
    Ok(())
}

/// Tells someone, in the app and by email if they want that.
pub async fn tell(app: &App, user: Uuid, kind: &'static str, actor: &str, node: &Node) -> AppResult<()> {
    store(&app.db, user, kind, actor, node.id).await?;
    let Some(mailer) = crate::mail::mailer(app).await? else { return Ok(()) };
    let to: Option<(String,)> = sqlx::query_as("SELECT email FROM users WHERE id = $1 AND notify_email AND email IS NOT NULL AND NOT disabled")
        .bind(user)
        .fetch_optional(&app.db)
        .await?;
    if let Some((to,)) = to {
        // names are other people's text: no line breaks in a header
        let what: String = node.name.chars().filter(|c| !c.is_control()).collect();
        let subject = match kind {
            "mention" => format!("{actor} mentioned you in “{what}”"),
            _ => format!("{actor} shared “{what}” with you"),
        };
        let body = format!("{subject}\n\n{}\n", app.cfg.origins().first().cloned().unwrap_or_default());
        tokio::spawn(async move {
            if let Err(e) = mailer.send(&to, &subject, body).await {
                tracing::warn!(error = %e, "can't send email");
            }
        });
    }
    Ok(())
}

pub async fn list(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid, String, String, Uuid, DateTime<Utc>, bool)> = sqlx::query_as(
        "SELECT id, kind, actor, node_id, created_at, read_at IS NULL FROM notifications WHERE user_id = $1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(u.id)
    .fetch_all(&app.db)
    .await?;
    let mut out = Vec::new();
    let mut unread = 0;
    for (id, kind, actor, node, at, new) in rows {
        // what someone can no longer see is not named
        let Some((n, root, path)) = visible(&app, &u, node).await? else {
            // deleted from one's own folder: that is worth knowing too
            let gone: Option<(String, bool)> = sqlx::query_as("SELECT name, is_dir FROM nodes WHERE id = $1 AND trash_id IS NOT NULL AND starts_with(path, $2 || '/')")
                .bind(node)
                .bind(&u.username)
                .fetch_optional(&app.db)
                .await?;
            if let Some((name, is_dir)) = gone {
                unread += i32::from(new);
                out.push(json!({ "id": id, "kind": kind, "actor": actor, "node": node, "name": name, "is_dir": is_dir, "trashed": true,
                                 "own": true, "at": at.timestamp_millis(), "unread": new }));
            }
            continue;
        };
        unread += i32::from(new);
        out.push(json!({ "id": id, "kind": kind, "actor": actor, "node": node, "name": n.name, "is_dir": n.is_dir, "root": root, "path": path,
                         "own": is_under(&n.path, &u.username), "at": at.timestamp_millis(), "unread": new }));
    }
    Ok(Json(json!({ "unread": unread, "items": out })))
}

async fn visible(app: &App, u: &User, node: Uuid) -> AppResult<Option<(Node, Option<Uuid>, String)>> {
    let Ok(n) = app.lib.by_id(node).await else { return Ok(None) };
    Ok(access::locate(app, u, &n).await?.map(|(root, path)| (n, root, path)))
}

/// Which notifications: one, or all of one's own.
#[derive(Deserialize)]
pub struct Which {
    id: Option<Uuid>,
}

pub async fn read(State(app): State<App>, Auth(u): Auth, Json(w): Json<Which>) -> AppResult<Json<Value>> {
    sqlx::query("UPDATE notifications SET read_at = now() WHERE user_id = $1 AND read_at IS NULL AND ($2::uuid IS NULL OR id = $2)")
        .bind(u.id)
        .bind(w.id)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn clear(State(app): State<App>, Auth(u): Auth, Json(w): Json<Which>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM notifications WHERE user_id = $1 AND ($2::uuid IS NULL OR id = $2)").bind(u.id).bind(w.id).execute(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct EmailReq {
    email: String,
    notify: bool,
}

pub async fn set_email(State(app): State<App>, Auth(u): Auth, Json(r): Json<EmailReq>) -> AppResult<Json<Value>> {
    let email = crate::accounts::address(&r.email)?;
    let (old, verified): (Option<String>, bool) =
        sqlx::query_as("SELECT email, email_verified FROM users WHERE id = $1").bind(u.id).fetch_one(&app.db).await?;
    let changed = !old.unwrap_or_default().eq_ignore_ascii_case(email);
    if changed && !u.is_admin && !crate::signin::switches(&app.db).await?.own_email {
        return Err(crate::error::bad("email_by_admin"));
    }
    // an admin's word is enough for their own; anyone else proves a new one by the link sent to it
    crate::accounts::set_address(&app, u.id, email, u.is_admin || (verified && !changed)).await?;
    sqlx::query("UPDATE users SET notify_email = $2 WHERE id = $1").bind(u.id).bind(r.notify).execute(&app.db).await?;
    let sent = changed && !email.is_empty() && !u.is_admin && crate::accounts::send_link(&app, u.id, "confirm", 24).await?;
    Ok(Json(json!({ "ok": true, "confirm_sent": sent })))
}
