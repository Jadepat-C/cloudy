//! Display name, colour, theme and profile picture.
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    api::App,
    auth::Auth,
    error::{bad, not_found, AppResult},
};

/// The browser sends a 256 px square; this is plenty for one.
pub const MAX_PICTURE: usize = 200 * 1024;

/// A name as shown: trimmed, one line, not too long. Empty means "use the username".
pub fn display_name(s: &str) -> AppResult<&str> {
    let s = s.trim();
    if s.chars().count() > 64 || s.chars().any(char::is_control) {
        return Err(bad("bad_display_name"));
    }
    Ok(s)
}

#[derive(Deserialize)]
pub struct ProfileReq {
    display_name: Option<String>,
    color: Option<String>,
    theme: Option<String>,
}

pub async fn save(State(app): State<App>, Auth(u): Auth, Json(r): Json<ProfileReq>) -> AppResult<Json<Value>> {
    let name = r.display_name.as_deref().map(display_name).transpose()?;
    // it ends up in a style attribute: nothing but a hex colour
    let hex = |c: &str| c.is_empty() || (c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()));
    if r.color.as_deref().is_some_and(|c| !hex(c)) || r.theme.as_deref().is_some_and(|t| !["system", "light", "dark"].contains(&t)) {
        return Err(bad("bad_request"));
    }
    sqlx::query("UPDATE users SET display_name = COALESCE($2, display_name), color = COALESCE($3, color), theme = COALESCE($4, theme) WHERE id = $1")
        .bind(u.id)
        .bind(name)
        .bind(r.color)
        .bind(r.theme)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn set_picture(State(app): State<App>, Auth(u): Auth, body: Bytes) -> AppResult<Json<Value>> {
    if body.len() > MAX_PICTURE || !body.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(bad("bad_picture"));
    }
    sqlx::query("UPDATE users SET avatar = $2, avatar_id = $3 WHERE id = $1").bind(u.id).bind(&body[..]).bind(Uuid::new_v4()).execute(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove_picture(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    sqlx::query("UPDATE users SET avatar = NULL, avatar_id = NULL WHERE id = $1").bind(u.id).execute(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn picture(State(app): State<App>, Auth(_): Auth, Path(id): Path<Uuid>) -> AppResult<Response> {
    let (bytes,): (Vec<u8>,) = sqlx::query_as("SELECT avatar FROM users WHERE avatar_id = $1").bind(id).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")], bytes).into_response())
}
