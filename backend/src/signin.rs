//! Which ways of signing in are switched on, and the rule that an admin can always get back in.

use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    api::App,
    auth::{Auth, admin},
    error::{AppResult, bad},
    sso,
};

#[derive(Debug, Clone, Copy)]
pub struct Switches {
    pub password: bool,
    pub passkeys: bool,
    /// Whether people may turn two-factor sign-in on. Those who have it keep being asked either way.
    pub totp: bool,
    pub invites: bool,
    pub open_signup: bool,
    /// Whether people may set or change their own email address, which they can then sign in with.
    pub own_email: bool,
}

async fn flag(db: &PgPool, key: &str, unset: bool) -> sqlx::Result<bool> {
    let v: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = $1").bind(key).fetch_optional(db).await?;
    Ok(v.map_or(unset, |v| v.0 == "true"))
}

pub async fn put(db: &PgPool, key: &str, value: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2")
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn switches(db: &PgPool) -> sqlx::Result<Switches> {
    Ok(Switches {
        password: flag(db, "password_login", true).await?,
        passkeys: flag(db, "passkey_login", true).await?,
        totp: flag(db, "totp", true).await?,
        invites: flag(db, "invites", true).await?,
        open_signup: flag(db, "open_signup", false).await?,
        own_email: flag(db, "own_email", true).await?,
    })
}

/// Would some active administrator still be able to sign in with these switches and providers?
pub async fn admin_can_sign_in(db: &PgPool, s: &Switches, providers: &[sso::Provider]) -> sqlx::Result<bool> {
    let ready: Vec<String> = providers.iter().filter(|p| p.ready()).map(|p| p.id.clone()).collect();
    let (found,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM users u WHERE u.is_admin AND NOT u.disabled AND (
            ($1 AND u.password_hash IS NOT NULL)
            OR ($2 AND EXISTS (SELECT 1 FROM passkeys k WHERE k.user_id = u.id))
            OR EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id AND i.provider = ANY($3))))",
    )
    .bind(s.password)
    .bind(s.passkeys)
    .bind(&ready)
    .fetch_one(db)
    .await?;
    Ok(found)
}

/// Refuses, inside `tx`, to take away someone's only way of signing in.
pub async fn still_reachable(db: &PgPool, tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, user: Uuid) -> AppResult<()> {
    let s = switches(db).await?;
    let (password, identities, keys): (bool, i64, i64) = sqlx::query_as(
        "SELECT password_hash IS NOT NULL, (SELECT count(*) FROM identities WHERE user_id = $1),
                (SELECT count(*) FROM passkeys WHERE user_id = $1) FROM users WHERE id = $1",
    )
    .bind(user)
    .fetch_one(&mut **tx)
    .await?;
    if password && s.password || identities > 0 || keys > 0 && s.passkeys { Ok(()) } else { Err(bad("last_way_in")) }
}

/// Also the `cloudy reset-signin` command: password sign-in comes back on.
pub async fn rescue(db: &PgPool) -> sqlx::Result<()> {
    put(db, "password_login", "true").await
}

pub async fn get(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let s = switches(&app.db).await?;
    Ok(Json(json!({ "password": s.password, "passkeys": s.passkeys, "totp": s.totp, "invites": s.invites, "open_signup": s.open_signup, "own_email": s.own_email,
                    "providers": sso::view(&app).await?, "redirect_uri": sso::redirect_uri(&app) })))
}

#[derive(Deserialize)]
pub struct Change {
    password: Option<bool>,
    passkeys: Option<bool>,
    totp: Option<bool>,
    invites: Option<bool>,
    open_signup: Option<bool>,
    own_email: Option<bool>,
}

pub async fn set(State(app): State<App>, Auth(u): Auth, Json(c): Json<Change>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let _one_at_a_time = app.setup_lock.lock().await;
    let mut s = switches(&app.db).await?;
    s.password = c.password.unwrap_or(s.password);
    s.passkeys = c.passkeys.unwrap_or(s.passkeys);
    if !admin_can_sign_in(&app.db, &s, &sso::load(&app.db).await?).await? {
        return Err(bad("would_lock_out"));
    }
    for (key, value) in [("password_login", c.password), ("passkey_login", c.passkeys), ("totp", c.totp), ("invites", c.invites), ("open_signup", c.open_signup), ("own_email", c.own_email)] {
        if let Some(v) = value {
            put(&app.db, key, &v.to_string()).await?;
            crate::audit::log(&app.db, "signin_settings", key, if v { "on" } else { "off" }).await;
        }
    }
    Ok(Json(json!({ "ok": true })))
}
