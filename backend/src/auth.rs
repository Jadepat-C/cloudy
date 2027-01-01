//! Local accounts, cookie sessions (stored hashed), TOTP two-factor and the CSRF origin check.

use std::net::SocketAddr;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json,
    extract::{ConnectInfo, FromRequestParts, Path, Request, State},
    http::{HeaderMap, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use totp_rs::{Builder, Secret, Totp};
use uuid::Uuid;

use crate::{
    api::App,
    error::{AppError, AppResult, bad, conflict, forbidden, not_found, unauthorized},
    signin, sso, throttle,
};

pub(crate) const COOKIE: &str = "cloudy_session";

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub is_admin: bool,
    pub totp_on: bool,
}

pub(crate) async fn user_by_id(app: &App, id: Uuid) -> AppResult<Option<User>> {
    Ok(sqlx::query_as("SELECT id, username, is_admin, totp_secret IS NOT NULL AS totp_on FROM users WHERE id = $1 AND NOT disabled")
        .bind(id)
        .fetch_optional(&app.db)
        .await?)
}

/// The signed-in user.
pub struct Auth(pub User);

impl FromRequestParts<App> for Auth {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(COOKIE).ok_or_else(|| unauthorized("unauthorized"))?.value().to_string();
        let u: User = sqlx::query_as(
            "SELECT u.id, u.username, u.is_admin, u.totp_secret IS NOT NULL AS totp_on
             FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1 AND s.expires_at > now() AND NOT u.disabled",
        )
        .bind(token_hash(&token))
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| unauthorized("unauthorized"))?;
        crate::activity::set_actor(Some(u.id), &u.username);
        // for the list of signed-in browsers; a few minutes' precision is enough
        sqlx::query(
            "UPDATE sessions SET last_seen = now(), ip = COALESCE($2, ip), agent = COALESCE($3, agent)
             WHERE token_hash = $1 AND (last_seen IS NULL OR last_seen < now() - interval '5 minutes')",
        )
        .bind(token_hash(&token))
        .bind(crate::audit::from_ip())
        .bind(crate::audit::from_agent())
        .execute(&app.db)
        .await?;
        // with a password someone else chose, there is nothing to do but choose another
        let path = parts.uri.path();
        if !path.ends_with("/me") && !path.ends_with("/me/password") {
            let (must,): (bool,) = sqlx::query_as("SELECT must_change_password FROM users WHERE id = $1").bind(u.id).fetch_one(&app.db).await?;
            if must {
                return Err(crate::error::AppError::Code(axum::http::StatusCode::FORBIDDEN, "password_change_required"));
            }
        }
        Ok(Auth(u))
    }
}

pub(crate) fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub(crate) fn random_token() -> String {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).expect("os rng");
    hex::encode(buf)
}

/// Each Argon2 check takes about 19 MB; a burst of attempts must not exhaust a small server.
static PASSWORD_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub(crate) async fn hash_password(password: String) -> AppResult<String> {
    let _slot = PASSWORD_SLOTS.acquire().await.map_err(anyhow::Error::from)?;
    let hash = tokio::task::spawn_blocking(move || Argon2::default().hash_password(password.as_bytes()).map(|h| h.to_string()))
        .await
        .map_err(anyhow::Error::from)?;
    Ok(hash.map_err(|e| anyhow::anyhow!("hash: {e}"))?)
}

pub(crate) async fn verify_password(password: String, hash: String) -> AppResult<bool> {
    let _slot = PASSWORD_SLOTS.acquire().await.map_err(anyhow::Error::from)?;
    Ok(tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    })
    .await
    .map_err(anyhow::Error::from)?)
}

/// A username is also a folder name on disk.
fn check_new_account(username: &str, password: &str) -> AppResult<()> {
    check_name(username)?;
    check_password(password)
}

fn check_name(username: &str) -> AppResult<()> {
    let ok = (2..=32).contains(&username.len())
        && username.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        && !username.starts_with('.')
        // the folder for team folders
        && username != "shared";
    if !ok {
        return Err(bad("bad_username"));
    }
    Ok(())
}

/// By an account, or by a folder someone left or put there, which must not be claimed by whoever picks the name.
pub(crate) async fn name_taken(app: &App, username: &str) -> AppResult<bool> {
    let (account,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM users WHERE lower(username) = lower($1))").bind(username).fetch_one(&app.db).await?;
    Ok(account || app.lib.root.stat(&format!("{}/{username}", crate::storage::FILES)).is_ok())
}

pub(crate) fn check_password(password: &str) -> AppResult<()> {
    if password.chars().count() < 8 || password.len() > 200 {
        return Err(bad("password_length"));
    }
    Ok(())
}

pub(crate) async fn create_user(app: &App, username: &str, password: Option<String>, is_admin: bool) -> AppResult<Uuid> {
    check_name(username)?;
    let id = Uuid::now_v7();
    let hash = match password {
        Some(p) => {
            check_password(&p)?;
            Some(hash_password(p).await?)
        }
        None => None,
    };
    sqlx::query("INSERT INTO users (id, username, password_hash, is_admin) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(username)
        .bind(hash)
        .bind(is_admin)
        .execute(&app.db)
        .await?;
    // the folder may already be there (files copied in before the account was made)
    if app.lib.get(username).await.is_err() {
        match app.lib.mkdir(username).await {
            Ok(_) | Err(crate::library::LibError::Exists) => {}
            Err(e) => return Err(e.into()),
        }
        app.lib.scan().await?;
    }
    let by = crate::activity::actor();
    let by = if by.0.is_some() { by.1.as_str() } else { username };
    crate::audit::write(&app.db, by, "user_created", username, if is_admin { "administrator" } else { "" }).await;
    Ok(id)
}

pub(crate) async fn start_session(app: &App, user: Uuid, method: &str) -> AppResult<CookieJar> {
    let (name,): (String,) = sqlx::query_as("SELECT username FROM users WHERE id = $1").bind(user).fetch_one(&app.db).await?;
    crate::activity::set_actor(Some(user), &name);
    crate::audit::write(&app.db, &name, "sign_in", &name, method).await;
    let token = random_token();
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at, ip, agent) VALUES ($1, $2, now() + interval '30 days', $3, $4)")
        .bind(token_hash(&token))
        .bind(user)
        .bind(crate::audit::from_ip())
        .bind(crate::audit::from_agent())
        .execute(&app.db)
        .await?;
    let cookie = Cookie::build((COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(app.cfg.cookie_secure)
        .max_age(time::Duration::days(30));
    Ok(CookieJar::new().add(cookie))
}

pub(crate) async fn no_users(app: &App) -> AppResult<bool> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users").fetch_one(&app.db).await?;
    Ok(n == 0)
}

pub async fn setup_status(State(app): State<App>) -> AppResult<Json<Value>> {
    let s = signin::switches(&app.db).await?;
    Ok(Json(json!({ "needed": no_users(&app).await?, "signup": s.open_signup, "password": s.password, "passkeys": s.passkeys,
                    "invites": s.invites, "providers": sso::buttons(&app.db).await?,
                    "reset": s.password && crate::mail::mailer(&app).await?.is_some() })))
}

#[derive(Deserialize)]
pub struct SetupReq {
    code: String,
    username: String,
    password: String,
}

/// Creates the first administrator; needs the code from SETUP_CODE or the server log.
pub async fn setup(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(r): Json<SetupReq>,
) -> AppResult<Response> {
    let ip = throttle::ip_key("setup", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    app.limiter.check(&ip, throttle::TOKEN_IP)?;
    let _one_at_a_time = app.setup_lock.lock().await;
    if !no_users(&app).await? {
        return Err(conflict("already_set_up"));
    }
    if token_hash(r.code.trim()) != token_hash(&app.setup_code) {
        app.limiter.hit(&ip, throttle::TOKEN_IP);
        return Err(unauthorized("bad_setup_code"));
    }
    let id = create_user(&app, &r.username.trim().to_lowercase(), Some(r.password), true).await?;
    Ok((start_session(&app, id, "the setup code").await?, Json(json!({ "ok": true }))).into_response())
}

#[derive(Deserialize)]
pub struct LoginReq {
    username: String,
    password: String,
    #[serde(default)]
    code: String,
}

fn totp(secret: &str, account: &str) -> AppResult<Totp> {
    let secret = Secret::try_from_base32(secret).map_err(|_| anyhow::anyhow!("bad totp secret"))?;
    Ok(Builder::new()
        .with_secret(secret)
        .with_account_name(account)
        .with_issuer(Some("Cloudy"))
        .build()
        .map_err(|e| anyhow::anyhow!("totp: {e:?}"))?)
}

/// The time step a code is valid for, if it is and that step hasn't been used.
fn matching_step(sealed: &str, account: &str, code: &str, last: Option<i64>) -> AppResult<Option<i64>> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let secret = crate::crypto::open(sealed)?;
    Ok(totp(&secret, account)?
        .check(&code, now)
        .map(|s| s as i64)
        .filter(|s| last.is_none_or(|l| *s > l)))
}

fn normalize_code(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase()
}

/// 8 codes like "k7m2x-9qp4d" (no look-alike characters).
fn recovery_codes() -> Vec<String> {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    (0..8)
        .map(|_| {
            let mut buf = [0u8; 10];
            getrandom::fill(&mut buf).expect("os rng");
            let s: String = buf.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect();
            format!("{}-{}", &s[..5], &s[5..])
        })
        .collect()
}

pub async fn login(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(r): Json<LoginReq>,
) -> AppResult<Response> {
    let ip = throttle::ip_key("login", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    // username or a confirmed address; both count against the one account
    let typed = r.username.trim();
    let name: Option<(String,)> = sqlx::query_as(
        "SELECT username FROM users WHERE lower(username) = lower($1) OR (email_verified AND lower(email) = lower($1))
         ORDER BY lower(username) = lower($1) DESC LIMIT 1",
    )
    .bind(typed)
    .fetch_optional(&app.db)
    .await?;
    let login = name.map_or_else(|| typed.to_string(), |n| n.0);
    let account = throttle::account_key("login", &login);
    app.limiter.check(&ip, throttle::LOGIN_IP)?;
    app.limiter.check(&account, throttle::LOGIN_ACCOUNT)?;
    let fail = |code| {
        app.limiter.hit(&ip, throttle::LOGIN_IP);
        app.limiter.hit(&account, throttle::LOGIN_ACCOUNT);
        unauthorized(code)
    };
    if !signin::switches(&app.db).await?.password {
        return Err(bad("password_off"));
    }
    let row: Option<(Uuid, String, Option<String>, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, username, password_hash, totp_secret, totp_last_step FROM users WHERE lower(username) = lower($1) AND NOT disabled",
    )
    .bind(&login)
    .fetch_optional(&app.db)
    .await?;
    // an unknown name costs the same time as a wrong password
    let hash = row.as_ref().and_then(|r| r.2.clone()).unwrap_or_else(|| app.dummy_hash.clone());
    let ok = verify_password(r.password, hash).await?;
    let Some((id, username, _, secret, last)) = row.filter(|_| ok) else {
        crate::audit::failed(&app.db, &r.username, "password").await;
        return Err(fail("bad_login"));
    };
    if let Some(secret) = secret {
        if r.code.trim().is_empty() {
            return Err(unauthorized("totp_required"));
        }
        let Some(step) = matching_step(&secret, &username, &r.code, last)? else {
            // a recovery code works once
            let used = sqlx::query("UPDATE users SET totp_recovery = array_remove(totp_recovery, $2) WHERE id = $1 AND $2 = ANY(totp_recovery)")
                .bind(id)
                .bind(token_hash(&normalize_code(&r.code)))
                .execute(&app.db)
                .await?;
            if used.rows_affected() != 1 {
                crate::audit::failed(&app.db, &username, "two-factor code").await;
                return Err(fail("totp_invalid"));
            }
            app.limiter.clear(&account);
            crate::audit::write(&app.db, &username, "recovery_code_used", &username, "").await;
            return Ok((start_session(&app, id, "password and recovery code").await?, Json(json!({ "ok": true }))).into_response());
        };
        let claimed = sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)")
            .bind(id)
            .bind(step)
            .execute(&app.db)
            .await?;
        if claimed.rows_affected() != 1 {
            crate::audit::failed(&app.db, &username, "two-factor code").await;
            return Err(fail("totp_invalid"));
        }
    }
    app.limiter.clear(&account);
    Ok((start_session(&app, id, "password").await?, Json(json!({ "ok": true }))).into_response())
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> AppResult<Response> {
    let jar = CookieJar::from_headers(&headers);
    if let Some(c) = jar.get(COOKIE) {
        let gone: Option<(String,)> = sqlx::query_as("DELETE FROM sessions s USING users u WHERE s.token_hash = $1 AND u.id = s.user_id RETURNING u.username")
            .bind(token_hash(c.value()))
            .fetch_optional(&app.db)
            .await?;
        if let Some((name,)) = gone {
            crate::audit::write(&app.db, &name, "sign_out", &name, "").await;
        }
    }
    Ok((jar.remove(Cookie::build(COOKIE).path("/")), Json(json!({ "ok": true }))).into_response())
}

pub async fn me(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    type Row = (Option<String>, bool, bool, String, String, String, Option<Uuid>, bool, bool);
    let (email, notify, has_password, display_name, color, theme, avatar, email_verified, must_change): Row = sqlx::query_as(
        "SELECT email, notify_email, password_hash IS NOT NULL, display_name, color, theme, avatar_id, email_verified, must_change_password
         FROM users WHERE id = $1",
    )
    .bind(u.id)
    .fetch_one(&app.db)
    .await?;
    let s = signin::switches(&app.db).await?;
    Ok(Json(json!({ "email_verified": email_verified, "must_change": must_change, "display_name": display_name, "color": color, "theme": theme, "avatar": avatar,
                    "username": u.username, "is_admin": u.is_admin, "totp": u.totp_on, "email": email, "notify_email": notify,
                    "office": app.office.is_some(), "video_convert": app.cfg.video_convert, "mail": crate::mail::mailer(&app).await?.is_some(),
                    "has_password": has_password, "password_login": s.password, "passkey_login": s.passkeys, "totp_allowed": s.totp,
                    "own_email": u.is_admin || s.own_email })))
}

/// Before changing how an account is protected. One without a password must have signed in just now.
pub(crate) async fn confirm(app: &App, user: &User, headers: &HeaderMap, password: String) -> AppResult<()> {
    let (hash,): (Option<String>,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = $1").bind(user.id).fetch_one(&app.db).await?;
    let Some(hash) = hash else {
        let token = CookieJar::from_headers(headers).get(COOKIE).map(|c| token_hash(c.value())).unwrap_or_default();
        let (fresh,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM sessions WHERE token_hash = $1 AND created_at > now() - interval '10 minutes')")
            .bind(token)
            .fetch_one(&app.db)
            .await?;
        return if fresh { Ok(()) } else { Err(bad("sign_in_again")) };
    };
    let key = throttle::account_key("confirm", &user.username);
    app.limiter.check(&key, throttle::LOGIN_ACCOUNT)?;
    if !verify_password(password, hash).await? {
        app.limiter.hit(&key, throttle::LOGIN_ACCOUNT);
        return Err(bad("wrong_password"));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct PasswordReq {
    #[serde(default)]
    current: String,
    new: String,
}

/// Also signs out every other device.
pub async fn change_password(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Json(r): Json<PasswordReq>) -> AppResult<Json<Value>> {
    check_password(&r.new)?;
    // signed in with a password an admin chose: choosing one's own is the only step left
    let (must,): (bool,) = sqlx::query_as("SELECT must_change_password FROM users WHERE id = $1").bind(u.id).fetch_one(&app.db).await?;
    if !must {
        confirm(&app, &u, &headers, r.current).await?;
    }
    let hash = hash_password(r.new).await?;
    sqlx::query("UPDATE users SET password_hash = $2, must_change_password = false WHERE id = $1").bind(u.id).bind(hash).execute(&app.db).await?;
    let keep = CookieJar::from_headers(&headers).get(COOKIE).map(|c| token_hash(c.value())).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2").bind(u.id).bind(keep).execute(&app.db).await?;
    crate::audit::log(&app.db, "password_changed", &u.username, "").await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn totp_setup(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    if u.totp_on {
        return Err(conflict("totp_already_on"));
    }
    if !signin::switches(&app.db).await?.totp {
        return Err(bad("totp_off"));
    }
    let secret = Secret::generate().to_base32();
    sqlx::query("UPDATE users SET totp_pending = $2 WHERE id = $1")
        .bind(u.id)
        .bind(crate::crypto::seal(&secret))
        .execute(&app.db)
        .await?;
    let url = totp(&secret, &u.username)?.to_url().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let qr = qrcode::QrCode::new(url.as_bytes())
        .map_err(|e| anyhow::anyhow!("qr: {e:?}"))?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .build();
    Ok(Json(json!({ "secret": secret, "url": url, "qr": qr })))
}

#[derive(Deserialize)]
pub struct CodeReq {
    code: String,
}

pub async fn totp_enable(State(app): State<App>, Auth(u): Auth, Json(r): Json<CodeReq>) -> AppResult<Json<Value>> {
    let (pending,): (Option<String>,) = sqlx::query_as("SELECT totp_pending FROM users WHERE id = $1").bind(u.id).fetch_one(&app.db).await?;
    let pending = pending.ok_or_else(|| bad("totp_no_setup"))?;
    let step = matching_step(&pending, &u.username, &r.code, None)?.ok_or_else(|| bad("totp_invalid"))?;
    let codes = recovery_codes();
    let hashes: Vec<String> = codes.iter().map(|c| token_hash(&normalize_code(c))).collect();
    sqlx::query("UPDATE users SET totp_secret = totp_pending, totp_pending = NULL, totp_last_step = $2, totp_recovery = $3 WHERE id = $1")
        .bind(u.id)
        .bind(step)
        .bind(hashes)
        .execute(&app.db)
        .await?;
    crate::audit::log(&app.db, "twofa_enabled", &u.username, "").await;
    Ok(Json(json!({ "recovery": codes })))
}

#[derive(Deserialize)]
pub struct DisableReq {
    #[serde(default)]
    password: String,
}

pub async fn totp_disable(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Json(r): Json<DisableReq>) -> AppResult<Json<Value>> {
    confirm(&app, &u, &headers, r.password).await?;
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL, totp_recovery = '{}' WHERE id = $1")
        .bind(u.id)
        .execute(&app.db)
        .await?;
    crate::audit::log(&app.db, "twofa_disabled", &u.username, "").await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn app_passwords(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid, String, chrono::DateTime<chrono::Utc>, Option<chrono::DateTime<chrono::Utc>>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used FROM app_passwords WHERE user_id = $1 ORDER BY created_at")
            .bind(u.id)
            .fetch_all(&app.db)
            .await?;
    Ok(Json(rows
        .into_iter()
        .map(|(id, name, created, used)| json!({ "id": id, "name": name, "created": created.timestamp_millis(), "used": used.map(|u| u.timestamp_millis()) }))
        .collect()))
}

#[derive(Deserialize)]
pub struct AppPasswordReq {
    name: String,
}

/// A new password for one device or program. Shown once.
pub async fn add_app_password(State(app): State<App>, Auth(u): Auth, Json(r): Json<AppPasswordReq>) -> AppResult<Json<Value>> {
    let name = r.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(bad("bad_name"));
    }
    let password = random_token()[..32].to_string();
    sqlx::query("INSERT INTO app_passwords (id, user_id, name, hash) VALUES ($1, $2, $3, $4)")
        .bind(Uuid::now_v7())
        .bind(u.id)
        .bind(name)
        .bind(token_hash(&password))
        .execute(&app.db)
        .await?;
    crate::audit::log(&app.db, "app_password_created", name, "").await;
    Ok(Json(json!({ "password": password })))
}

pub async fn remove_app_password(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let gone: Option<(String,)> = sqlx::query_as("DELETE FROM app_passwords WHERE id = $1 AND user_id = $2 RETURNING name").bind(id).bind(u.id).fetch_optional(&app.db).await?;
    if let Some((name,)) = gone {
        crate::audit::log(&app.db, "app_password_removed", &name, "").await;
    }
    Ok(Json(json!({ "ok": true })))
}

pub(crate) fn admin(u: &User) -> AppResult<()> {
    if u.is_admin { Ok(()) } else { Err(forbidden()) }
}

/// Everyone's username: needed to pick who to share with.
pub async fn list_users(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        username: String,
        is_admin: bool,
        disabled: bool,
        totp: bool,
        display_name: String,
        color: String,
        avatar: Option<Uuid>,
        email: Option<String>,
        email_verified: bool,
        created: i64,
        passkeys: i64,
        seen: Option<i64>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT username, is_admin, disabled, totp_secret IS NOT NULL AS totp, display_name, color, avatar_id AS avatar, email, email_verified,
                (extract(epoch FROM created_at) * 1000)::bigint AS created, (SELECT count(*) FROM passkeys p WHERE p.user_id = users.id) AS passkeys,
                (extract(epoch FROM greatest(
                    (SELECT max(s.last_seen) FROM sessions s WHERE s.user_id = users.id),
                    (SELECT max(a.at) FROM audit a WHERE a.kind = 'sign_in' AND a.target = users.username AND a.at >= users.created_at)
                )) * 1000)::bigint AS seen
         FROM users ORDER BY username",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows
        .into_iter()
        .filter(|r| u.is_admin || !r.disabled)
        .map(|r| {
            if u.is_admin {
                json!({ "username": r.username, "is_admin": r.is_admin, "disabled": r.disabled, "totp": r.totp, "display_name": r.display_name,
                        "color": r.color, "avatar": r.avatar, "email": r.email, "email_verified": r.email_verified, "created": r.created, "passkeys": r.passkeys, "seen": r.seen })
            } else {
                json!({ "username": r.username })
            }
        })
        .collect()))
}

#[derive(Deserialize)]
pub struct NewUserReq {
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    email: String,
    /// email them a link to choose the password, instead of setting one
    #[serde(default)]
    send_link: bool,
    #[serde(default)]
    must_change: bool,
    #[serde(default)]
    display_name: String,
}

pub async fn add_user(State(app): State<App>, Auth(u): Auth, Json(r): Json<NewUserReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let username = r.username.trim().to_lowercase();
    let name = crate::profile::display_name(&r.display_name)?;
    // everything is checked before the account is made
    let email = crate::accounts::address(&r.email)?;
    if !email.is_empty() {
        let (taken,): (bool,) =
            sqlx::query_as("SELECT EXISTS (SELECT 1 FROM users WHERE email_verified AND lower(email) = lower($1))").bind(email).fetch_one(&app.db).await?;
        if taken {
            return Err(conflict("email_taken"));
        }
    }
    let password = if r.send_link {
        if email.is_empty() {
            return Err(bad("bad_email"));
        }
        if crate::mail::mailer(&app).await?.is_none() {
            return Err(bad("no_mail"));
        }
        None
    } else {
        Some(r.password)
    };
    let must = r.must_change && password.is_some();
    let id = create_user(&app, &username, password, false).await?;
    sqlx::query("UPDATE users SET display_name = $2, must_change_password = $3 WHERE id = $1").bind(id).bind(name).bind(must).execute(&app.db).await?;
    // an admin typed it: known to be theirs
    crate::accounts::set_address(&app, id, email, true).await?;
    if r.send_link {
        crate::accounts::send_link(&app, id, "reset", 7 * 24).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct EditUserReq {
    password: Option<String>,
    disabled: Option<bool>,
    is_admin: Option<bool>,
    display_name: Option<String>,
    email: Option<String>,
    #[serde(default)]
    reset_2fa: bool,
    #[serde(default)]
    sign_out: bool,
    #[serde(default)]
    must_change: bool,
}

/// An admin helping someone else: name, role, new password, 2FA off, account off. Anything about getting in ends
/// their sessions.
pub async fn edit_user(State(app): State<App>, Auth(u): Auth, Path(name): Path<String>, Json(r): Json<EditUserReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let (id,): (Uuid,) = sqlx::query_as("SELECT id FROM users WHERE username = $1").bind(&name).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    if id == u.id {
        return Err(bad("not_yourself"));
    }
    let shown = r.display_name.as_deref().map(crate::profile::display_name).transpose()?;
    let sign_out = r.sign_out || r.password.is_some() || r.reset_2fa || r.disabled == Some(true);
    let email = r.email.as_deref().map(crate::accounts::address).transpose()?;
    let changed = [
        shown.map(|_| "name"),
        email.map(|_| "email"),
        r.sign_out.then_some("signed out everywhere"),
        r.is_admin.map(|a| if a { "made admin" } else { "no longer admin" }),
        r.password.is_some().then_some("new password"),
        r.reset_2fa.then_some("2FA turned off"),
        r.disabled.map(|d| if d { "deactivated" } else { "activated" }),
    ];
    if let Some(email) = email {
        crate::accounts::set_address(&app, id, email, true).await?;
    }
    if let Some(password) = r.password {
        check_password(&password)?;
        let hash = hash_password(password).await?;
        sqlx::query("UPDATE users SET password_hash = $2, must_change_password = $3 WHERE id = $1").bind(id).bind(hash).bind(r.must_change).execute(&app.db).await?;
        sqlx::query("DELETE FROM email_tokens WHERE user_id = $1").bind(id).execute(&app.db).await?;
        // recovering an account: whatever someone else may have added to it goes too
        sqlx::query("DELETE FROM passkeys WHERE user_id = $1").bind(id).execute(&app.db).await?;
        sqlx::query("DELETE FROM identities WHERE user_id = $1").bind(id).execute(&app.db).await?;
    }
    if r.reset_2fa {
        reset_2fa(&app.db, &name).await?;
    }
    if let Some(disabled) = r.disabled {
        sqlx::query("UPDATE users SET disabled = $2 WHERE id = $1").bind(id).bind(disabled).execute(&app.db).await?;
    }
    if shown.is_some() || r.is_admin.is_some() {
        sqlx::query("UPDATE users SET display_name = COALESCE($2, display_name), is_admin = COALESCE($3, is_admin) WHERE id = $1")
            .bind(id)
            .bind(shown)
            .bind(r.is_admin)
            .execute(&app.db)
            .await?;
    }
    if sign_out {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&app.db).await?;
        sqlx::query("DELETE FROM app_passwords WHERE user_id = $1").bind(id).execute(&app.db).await?;
    }
    crate::audit::log(&app.db, "user_updated", &name, &changed.into_iter().flatten().collect::<Vec<_>>().join(", ")).await;
    Ok(Json(json!({ "ok": true })))
}

/// Also the `cloudy reset-2fa` command. False if there is no such account.
pub async fn reset_2fa(db: &sqlx::PgPool, username: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL, totp_recovery = '{}' WHERE lower(username) = lower($1)",
    )
    .bind(username)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// A link that lets one person make an account, for 7 days.
pub async fn invite(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    if !signin::switches(&app.db).await?.invites {
        return Err(bad("invites_off"));
    }
    let token = random_token();
    sqlx::query("INSERT INTO invites (token_hash, expires_at) VALUES ($1, now() + interval '7 days')")
        .bind(token_hash(&token))
        .execute(&app.db)
        .await?;
    crate::audit::log(&app.db, "invite_created", "", "").await;
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
pub struct SignupReq {
    username: String,
    password: String,
    #[serde(default)]
    invite: String,
}

pub async fn signup(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(r): Json<SignupReq>,
) -> AppResult<Response> {
    let ip = throttle::ip_key("signup", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    app.limiter.check(&ip, throttle::TOKEN_IP)?;
    app.limiter.hit(&ip, throttle::TOKEN_IP);
    let username = r.username.trim().to_lowercase();
    check_new_account(&username, &r.password)?;
    let _one_at_a_time = app.setup_lock.lock().await;
    if no_users(&app).await? {
        return Err(forbidden());
    }
    let invite = token_hash(&r.invite);
    let invited: Option<(String,)> = sqlx::query_as("SELECT token_hash FROM invites WHERE token_hash = $1 AND expires_at > now()")
        .bind(&invite)
        .fetch_optional(&app.db)
        .await?;
    let s = signin::switches(&app.db).await?;
    if !s.password || (invited.filter(|_| s.invites).is_none() && !s.open_signup) {
        return Err(forbidden());
    }
    // a folder left by someone else (or put there by hand) must not be claimed by whoever picks the name
    if app.lib.root.stat(&format!("{}/{username}", crate::storage::FILES)).is_ok() {
        return Err(conflict("already_exists"));
    }
    let id = create_user(&app, &username, Some(r.password), false).await?;
    sqlx::query("DELETE FROM invites WHERE token_hash = $1").bind(&invite).execute(&app.db).await?;
    Ok((start_session(&app, id, "a new account").await?, Json(json!({ "ok": true }))).into_response())
}

/// Cookie requests that change something must come from our own pages.
pub async fn csrf_guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let headers = req.headers();
    let ok = safe
        || match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            Some(origin) => app.cfg.origins().iter().any(|a| a == origin),
            None => headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()).is_none_or(|s| s == "same-origin" || s == "none"),
        };
    if ok { next.run(req).await } else { forbidden().into_response() }
}
