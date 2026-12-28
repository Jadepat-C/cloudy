//! The history of each file, and in-app notifications about other people's changes.

use std::sync::{Arc, OnceLock};

use axum::{
    Json,
    extract::{Path, Request, State},
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    access::{self, READ, SHARE, top_of},
    api::App,
    auth::Auth,
    error::AppResult,
    library::Node,
};

tokio::task_local! {
    static ACTOR: Arc<OnceLock<(Option<Uuid>, String)>>;
}

/// Gives each request a place to note who is acting, so that the library can record it.
pub async fn track(req: Request, next: Next) -> Response {
    ACTOR.scope(Default::default(), next.run(req)).await
}

/// Runs something to its end even if the request is dropped, still in the name of whoever asked.
pub fn detached<T: Send + 'static>(task: impl Future<Output = T> + Send + 'static) -> tokio::task::JoinHandle<T> {
    let who = ACTOR.try_with(|a| a.clone()).unwrap_or_default();
    tokio::spawn(ACTOR.scope(who, task))
}

pub fn set_actor(id: Option<Uuid>, name: &str) {
    let _ = ACTOR.try_with(|a| a.set((id, name.to_string())));
}

/// Who is acting; outside a request, the server itself.
pub fn actor() -> (Option<Uuid>, String) {
    ACTOR.try_with(|a| a.get().cloned()).ok().flatten().unwrap_or((None, "server".into()))
}

/// Records something done in the current request. A failure to record never fails the action itself.
pub async fn record(db: &PgPool, node: &Node, action: &str, detail: &str) {
    let (id, name) = actor();
    write(db, node, id, &name, action, detail).await;
}

/// Records a change found on disk.
pub async fn record_server(db: &PgPool, node: &Node, action: &str) {
    write(db, node, None, "server", action, "").await;
}

async fn write(db: &PgPool, node: &Node, actor_id: Option<Uuid>, actor: &str, action: &str, detail: &str) {
    let result = async {
        // open documents are saved every minute or so: one line for a spell of editing, not one per save
        if action == "edited" {
            let again = sqlx::query("UPDATE activity SET at = now() WHERE node_id = $1 AND actor = $2 AND action = $3 AND at > now() - interval '10 minutes'")
                .bind(node.id)
                .bind(actor)
                .bind(action)
                .execute(db)
                .await?;
            if again.rows_affected() > 0 {
                return Ok(());
            }
        }
        sqlx::query("INSERT INTO activity (id, node_id, actor, action, detail) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::now_v7())
            .bind(node.id)
            .bind(actor)
            .bind(action)
            .bind(detail)
            .execute(db)
            .await?;
        crate::webhook::queue(db, node.id, actor, action, detail).await?;
        // someone else changed a file in your folder
        if let Some(actor_id) = actor_id
            && !matches!(action, "shared" | "link_created")
            // (their folder itself is made by whoever creates the account)
            && node.path != top_of(&node.path)
        {
            let owner: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE username = $1 AND id <> $2")
                .bind(top_of(&node.path))
                .bind(actor_id)
                .fetch_optional(db)
                .await?;
            if let Some((owner,)) = owner {
                crate::inbox::store(db, owner, "changed", actor, node.id).await?;
            }
        }
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if let Err(e) = result {
        tracing::warn!(error = %e, "can't record activity");
    }
}

/// The history of a file, or of everything in a folder.
pub async fn list(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    let n = app.lib.by_id(node).await?;
    let have = access::require(&app, &u, &n.path, READ).await?;
    let rows: Vec<(String, String, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT a.actor, a.action, a.detail, n.name, a.at FROM activity a JOIN nodes n ON n.id = a.node_id
         WHERE (n.path = $1 OR starts_with(n.path, $1 || '/')) AND ($2 OR a.action NOT IN ('shared', 'link_created'))
         ORDER BY a.at DESC, a.id DESC LIMIT 50",
    )
    .bind(&n.path)
    // who else has access is only for those who manage it
    .bind(have & SHARE != 0)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(actor, action, detail, name, at)| json!({ "actor": actor, "action": action, "detail": detail, "name": name, "at": at.timestamp_millis() }))
            .collect(),
    ))
}
