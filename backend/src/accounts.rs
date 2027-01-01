//! Email addresses as a way in: confirming them, links to choose a password, and removing an account.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Path, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    api::App,
    auth::{self, admin, random_token, token_hash, Auth},
    error::{bad, conflict, not_found, AppResult},
    signin, throttle,
};

/// A usable address, trimmed; empty means none.
pub fn address(s: &str) -> AppResult<&str> {
    let s = s.trim();
    if !s.is_empty() && (s.len() > 254 || s.parse::<lettre::Address>().is_err()) {
        return Err(bad("bad_email"));
    }
    Ok(s)
}

/// Gives someone an address, known to be theirs or not. One known address can only be one person's.
pub async fn set_address(app: &App, user: Uuid, email: &str, verified: bool) -> AppResult<()> {
    let done = sqlx::query("UPDATE users SET email = NULLIF($2, ''), email_verified = $3 AND $2 <> '' WHERE id = $1")
        .bind(user)
        .bind(email)
        .bind(verified)
        .execute(&app.db)
        .await;
    match done {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(conflict("email_taken")),
        other => Ok(other.map(drop)?),
    }
}

/// Emails a link. The mail goes in the background: how long it takes says nothing to whoever asked.
pub async fn send_link(app: &App, user: Uuid, kind: &'static str, hours: i32) -> AppResult<bool> {
    let Some(mailer) = crate::mail::mailer(app).await? else { return Ok(false) };
    let row: Option<(String, String)> = sqlx::query_as("SELECT username, email FROM users WHERE id = $1 AND email IS NOT NULL AND NOT disabled")
        .bind(user)
        .fetch_optional(&app.db)
        .await?;
    let Some((username, email)) = row else { return Ok(false) };
    let token = random_token();
    sqlx::query("DELETE FROM email_tokens WHERE expires_at < now() OR (user_id = $1 AND kind = $2)").bind(user).bind(kind).execute(&app.db).await?;
    sqlx::query("INSERT INTO email_tokens (token_hash, user_id, kind, email, expires_at) VALUES ($1, $2, $3, $4, now() + make_interval(hours => $5))")
        .bind(token_hash(&token))
        .bind(user)
        .bind(kind)
        .bind(&email)
        .bind(hours)
        .execute(&app.db)
        .await?;
    let origin = app.cfg.origins().first().cloned().unwrap_or_default();
    let (subject, page, what) = match kind {
        "reset" => ("Choose your Cloudy password", "reset", "Choose a password"),
        _ => ("Confirm your email address for Cloudy", "confirm", "Confirm this address"),
    };
    let body = format!(
        "{what} for the account “{username}”:\n\n{origin}/#/{page}/{token}\n\nThe link works once, for {hours} hours. If you did not expect this, ignore it.\n"
    );
    tokio::spawn(async move {
        if let Err(e) = mailer.send(&email, subject, body).await {
            tracing::warn!(error = %e, "can't send email");
        }
    });
    Ok(true)
}

/// Uses a link up. It is worth nothing if the account's address has changed since it was sent.
async fn redeem(app: &App, token: &str, kind: &str) -> AppResult<(Uuid, String)> {
    sqlx::query_as(
        "DELETE FROM email_tokens t USING users u WHERE t.token_hash = $1 AND t.kind = $2 AND t.expires_at > now()
         AND u.id = t.user_id AND lower(u.email) = lower(t.email) AND NOT u.disabled RETURNING u.id, u.username",
    )
    .bind(token_hash(token))
    .bind(kind)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| bad("link_expired"))
}

fn limit(app: &App, what: &str, peer: SocketAddr, headers: &HeaderMap) -> AppResult<()> {
    let ip = throttle::ip_key(what, throttle::client_ip(peer, headers, app.cfg.trust_proxy));
    app.limiter.check(&ip, throttle::TOKEN_IP)?;
    app.limiter.hit(&ip, throttle::TOKEN_IP);
    Ok(())
}

#[derive(Deserialize)]
pub struct ForgotReq {
    login: String,
}

/// The same answer whoever asks: it must not tell which accounts or addresses exist.
pub async fn forgot(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<ForgotReq>) -> AppResult<Json<Value>> {
    limit(&app, "forgot", peer, &headers)?;
    let login = r.login.trim().to_string();
    if !signin::switches(&app.db).await?.password || crate::mail::mailer(&app).await?.is_none() {
        return Err(bad("reset_off"));
    }
    tokio::spawn(async move {
        let found: Result<Option<(Uuid,)>, _> = sqlx::query_as(
            "SELECT id FROM users WHERE (lower(username) = lower($1) OR lower(email) = lower($1)) AND email_verified AND NOT disabled
             ORDER BY lower(username) = lower($1) DESC LIMIT 1",
        )
        .bind(&login)
        .fetch_optional(&app.db)
        .await;
        let Ok(Some((id,))) = found else { return };
        // not more than a few a quarter hour into one inbox
        let account = throttle::account_key("forgot", &id.to_string());
        if app.limiter.check(&account, throttle::LINK).is_ok() {
            app.limiter.hit(&account, throttle::LINK);
            if let Err(e) = send_link(&app, id, "reset", 1).await {
                tracing::warn!(error = ?e, "can't send a reset link");
            }
        }
    });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ResetReq {
    token: String,
    password: String,
}

/// Choosing a password from a link. Sessions and device passwords end; two-factor sign-in stays as it was.
pub async fn reset(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<ResetReq>) -> AppResult<Json<Value>> {
    limit(&app, "reset", peer, &headers)?;
    if !signin::switches(&app.db).await?.password {
        return Err(bad("reset_off"));
    }
    // before the link is used up
    auth::check_password(&r.password)?;
    let (id, username) = redeem(&app, &r.token, "reset").await?;
    let hash = auth::hash_password(r.password).await?;
    sqlx::query("UPDATE users SET password_hash = $2, must_change_password = false WHERE id = $1").bind(id).bind(hash).execute(&app.db).await?;
    // whoever can read the mail there has now shown it is theirs
    let _ = sqlx::query("UPDATE users SET email_verified = true WHERE id = $1").bind(id).execute(&app.db).await;
    sign_out_everywhere(&app, id).await?;
    crate::audit::log(&app.db, "password_reset", &username, "by email link").await;
    Ok(Json(json!({ "ok": true, "username": username })))
}

pub async fn sign_out_everywhere(app: &App, user: Uuid) -> AppResult<()> {
    for sql in ["DELETE FROM sessions WHERE user_id = $1", "DELETE FROM app_passwords WHERE user_id = $1"] {
        sqlx::query(sql).bind(user).execute(&app.db).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct TokenReq {
    token: String,
}

pub async fn confirm_email(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<TokenReq>) -> AppResult<Json<Value>> {
    limit(&app, "confirm", peer, &headers)?;
    let (id, username) = redeem(&app, &r.token, "confirm").await?;
    let email: (String,) = sqlx::query_as("SELECT email FROM users WHERE id = $1").bind(id).fetch_one(&app.db).await?;
    set_address(&app, id, &email.0, true).await?;
    crate::audit::log(&app.db, "email_confirmed", &username, "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Sends the signed-in person the link that confirms their address.
pub async fn resend_confirm(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let key = throttle::account_key("confirm", &u.username);
    app.limiter.check(&key, throttle::LINK)?;
    app.limiter.hit(&key, throttle::LINK);
    if !send_link(&app, u.id, "confirm", 24).await? {
        return Err(bad("no_mail"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn other(app: &App, u: &auth::User, name: &str) -> AppResult<Uuid> {
    let (id,): (Uuid,) = sqlx::query_as("SELECT id FROM users WHERE username = $1").bind(name).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    if id == u.id {
        return Err(bad("not_yourself"));
    }
    Ok(id)
}

/// A link to choose a password, sent to an address known to be that person's.
pub async fn send_password_link(State(app): State<App>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let id = other(&app, &u, &name).await?;
    let (verified,): (bool,) = sqlx::query_as("SELECT email_verified FROM users WHERE id = $1").bind(id).fetch_one(&app.db).await?;
    if !verified {
        return Err(bad("email_unconfirmed"));
    }
    if !send_link(&app, id, "reset", 24).await? {
        return Err(bad("no_mail"));
    }
    crate::audit::log(&app.db, "user_updated", &name, "password link sent").await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct DeleteReq {
    /// who gets their files
    give_to: String,
}

/// Removes an account. Nothing they had is erased: their whole folder moves into someone else's.
pub async fn delete_user(State(app): State<App>, Auth(u): Auth, Path(name): Path<String>, Json(r): Json<DeleteReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let id = other(&app, &u, &name).await?;
    let heir: Option<(String,)> =
        sqlx::query_as("SELECT username FROM users WHERE username = $1 AND id <> $2 AND NOT disabled").bind(&r.give_to).bind(id).fetch_optional(&app.db).await?;
    let (heir,) = heir.ok_or_else(|| bad("choose_heir"))?;
    // out first, so that nothing is added while their things move
    sqlx::query("UPDATE users SET disabled = true WHERE id = $1").bind(id).execute(&app.db).await?;
    sign_out_everywhere(&app, id).await?;
    let (lib, from, to) = (app.lib.clone(), name.clone(), heir.clone());
    // a closed tab must not leave it half done
    let moved = crate::activity::detached(async move { lib.adopt(&from, &to).await }).await.map_err(anyhow::Error::from)??;
    sqlx::query("DELETE FROM quotas WHERE top = $1").bind(&name).execute(&app.db).await?;
    sqlx::query("DELETE FROM users WHERE id = $1").bind(id).execute(&app.db).await?;
    crate::audit::log(&app.db, "user_deleted", &name, &format!("files given to {heir}")).await;
    Ok(Json(json!({ "ok": true, "folder": moved })))
}
