//! Tags: each person's own names and colours for files. Tagging needs only to be able to see a file, and nobody else
//! sees the tags.

use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    access::{self, READ},
    api::App,
    auth::{Auth, User},
    error::{AppResult, bad, conflict, not_found},
};

pub const COLORS: [&str; 7] = ["grey", "red", "orange", "yellow", "green", "blue", "purple"];
pub const PER_FILE: i64 = 20;
const LONGEST: usize = 50;

pub fn clean(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > LONGEST || name.chars().any(char::is_control) {
        return Err(bad("bad_tag"));
    }
    Ok(name)
}

fn color(c: &str) -> AppResult<&str> {
    if COLORS.contains(&c) { Ok(c) } else { Err(bad("bad_request")) }
}

/// The tag meant by `name`: the one with these letters in this or another case, if there is one.
async fn existing(db: &mut PgConnection, user: Uuid, name: &str) -> sqlx::Result<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT name FROM labels WHERE user_id = $1 AND lower(name) = lower($2) ORDER BY name <> $2, name LIMIT 1")
        .bind(user)
        .bind(name)
        .fetch_optional(db)
        .await?;
    Ok(row.map(|r| r.0))
}

/// The same, making it if need be.
pub async fn ensure(db: &mut PgConnection, user: Uuid, name: &str) -> sqlx::Result<String> {
    if let Some(found) = existing(db, user, name).await? {
        return Ok(found);
    }
    sqlx::query("INSERT INTO labels (user_id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(user).bind(name).execute(db).await?;
    Ok(name.to_string())
}

pub async fn list(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT name, color FROM labels WHERE user_id = $1 ORDER BY lower(name), name")
        .bind(u.id)
        .fetch_all(&app.db)
        .await?;
    Ok(Json(rows.into_iter().map(|(name, color)| json!({ "name": name, "color": color })).collect()))
}

#[derive(Deserialize)]
pub struct New {
    name: String,
    color: Option<String>,
}

pub async fn create(State(app): State<App>, Auth(u): Auth, Json(r): Json<New>) -> AppResult<Json<Value>> {
    let (name, color) = (clean(&r.name)?, color(r.color.as_deref().unwrap_or("grey"))?);
    let mut db = app.db.acquire().await?;
    if existing(&mut db, u.id, name).await?.is_some() {
        return Err(conflict("tag_exists"));
    }
    sqlx::query("INSERT INTO labels (user_id, name, color) VALUES ($1, $2, $3)").bind(u.id).bind(name).bind(color).execute(&mut *db).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Change {
    name: String,
    to: Option<String>,
    color: Option<String>,
    /// renaming onto another tag joins the two
    #[serde(default)]
    merge: bool,
}

pub async fn change(State(app): State<App>, Auth(u): Auth, Json(r): Json<Change>) -> AppResult<Json<Value>> {
    let new_color = r.color.as_deref().map(color).transpose()?;
    let mut tx = app.db.begin().await?;
    let found: Option<(String,)> = sqlx::query_as("SELECT name FROM labels WHERE user_id = $1 AND name = $2 FOR UPDATE")
        .bind(u.id)
        .bind(&r.name)
        .fetch_optional(&mut *tx)
        .await?;
    let mut name = found.ok_or_else(not_found)?.0;
    if let Some(to) = r.to.as_deref() {
        let to = clean(to)?;
        let other: Option<(String,)> = sqlx::query_as("SELECT name FROM labels WHERE user_id = $1 AND lower(name) = lower($2) AND name <> $3 ORDER BY name <> $2 LIMIT 1")
            .bind(u.id)
            .bind(to)
            .bind(&name)
            .fetch_optional(&mut *tx)
            .await?;
        match other {
            Some(_) if !r.merge => return Err(conflict("tag_exists")),
            Some((other,)) => {
                sqlx::query("INSERT INTO tags (user_id, node_id, tag) SELECT user_id, node_id, $3 FROM tags WHERE user_id = $1 AND tag = $2 ON CONFLICT DO NOTHING")
                    .bind(u.id)
                    .bind(&name)
                    .bind(&other)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM labels WHERE user_id = $1 AND name = $2").bind(u.id).bind(&name).execute(&mut *tx).await?;
                name = other;
            }
            None => {
                sqlx::query("UPDATE labels SET name = $3 WHERE user_id = $1 AND name = $2").bind(u.id).bind(&name).bind(to).execute(&mut *tx).await?;
                name = to.to_string();
            }
        }
    }
    if let Some(c) = new_color {
        sqlx::query("UPDATE labels SET color = $3 WHERE user_id = $1 AND name = $2").bind(u.id).bind(&name).bind(c).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "name": name })))
}

#[derive(Deserialize)]
pub struct Gone {
    name: String,
}

pub async fn delete(State(app): State<App>, Auth(u): Auth, Json(r): Json<Gone>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM labels WHERE user_id = $1 AND name = $2").bind(u.id).bind(&r.name).execute(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Apply {
    nodes: Vec<Uuid>,
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
}

/// Which of these this person may see. Gone and hidden ones are left out.
async fn visible(app: &App, u: &User, nodes: &[Uuid]) -> AppResult<Vec<Uuid>> {
    let mut out = Vec::new();
    for id in nodes {
        let Ok(n) = app.lib.by_id(*id).await else { continue };
        if access::access(app, u, &n.path).await? & READ != 0 {
            out.push(*id);
        }
    }
    Ok(out)
}

/// Adds and removes tags on several files at once, leaving their other tags alone.
pub async fn apply(State(app): State<App>, Auth(u): Auth, Json(r): Json<Apply>) -> AppResult<Json<Value>> {
    if r.nodes.len() > 10_000 || r.add.len() > PER_FILE as usize || r.remove.len() > 100 {
        return Err(bad("bad_request"));
    }
    let nodes = visible(&app, &u, &r.nodes).await?;
    if nodes.is_empty() {
        return Err(not_found());
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM tags WHERE user_id = $1 AND node_id = ANY($2) AND tag = ANY($3)").bind(u.id).bind(&nodes).bind(&r.remove).execute(&mut *tx).await?;
    for name in &r.add {
        let name = ensure(&mut tx, u.id, clean(name)?).await?;
        sqlx::query("INSERT INTO tags (user_id, node_id, tag) SELECT $1, id, $3 FROM unnest($2::uuid[]) AS id ON CONFLICT DO NOTHING")
            .bind(u.id)
            .bind(&nodes)
            .bind(name)
            .execute(&mut *tx)
            .await?;
    }
    if !r.add.is_empty() {
        let (most,): (i64,) = sqlx::query_as("SELECT COALESCE(max(n), 0) FROM (SELECT count(*) AS n FROM tags WHERE user_id = $1 AND node_id = ANY($2) GROUP BY node_id) c")
            .bind(u.id)
            .bind(&nodes)
            .fetch_one(&mut *tx)
            .await?;
        if most > PER_FILE {
            return Err(bad("too_many_tags"));
        }
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
