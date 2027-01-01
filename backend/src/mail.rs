//! Outgoing mail. An admin sets the server under Admin → Email; until then SMTP_URL and SMTP_FROM are used.

use std::time::Duration;

use axum::{extract::State, Json};
use lettre::{
    message::Mailbox, transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    api::App,
    auth::{admin, Auth},
    error::{bad, AppResult},
    signin,
};

const KEY: &str = "smtp";

#[derive(Serialize, Deserialize, Default)]
pub struct Settings {
    enabled: bool,
    host: String,
    port: u16,
    /// starttls | tls | none
    security: String,
    username: String,
    /// sealed with SECRET_KEY; never sent to the browser
    password: String,
    from_email: String,
    from_name: String,
}

static LAST: std::sync::Mutex<Option<(chrono::DateTime<chrono::Utc>, Option<String>)>> = std::sync::Mutex::new(None);

/// When mail was last tried since the server started, and what went wrong.
pub fn last_send() -> Option<(chrono::DateTime<chrono::Utc>, Option<String>)> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl Mailer {
    /// `url` as lettre reads it: smtps://user:password@host, or smtp://host:587?tls=required
    pub fn from_url(url: &str, from: &str) -> anyhow::Result<Mailer> {
        Ok(Mailer { transport: AsyncSmtpTransport::<Tokio1Executor>::from_url(url)?.build(), from: from.parse()? })
    }

    fn from_settings(s: &Settings) -> anyhow::Result<Mailer> {
        let mut builder = match s.security.as_str() {
            "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&s.host)?,
            // required: never falls back to sending the password in the clear
            "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&s.host)?,
            _ => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host),
        }
        .port(s.port)
        .timeout(Some(Duration::from_secs(20)));
        if !s.username.is_empty() {
            builder = builder.credentials(Credentials::new(s.username.clone(), crate::crypto::open(&s.password)?));
        }
        let name = Some(s.from_name.clone()).filter(|n| !n.is_empty());
        Ok(Mailer { transport: builder.build(), from: Mailbox::new(name, s.from_email.parse()?) })
    }

    pub async fn send(&self, to: &str, subject: &str, body: String) -> anyhow::Result<()> {
        let message = Message::builder().from(self.from.clone()).to(to.parse()?).subject(subject).body(body)?;
        let sent = self.transport.send(message).await;
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((chrono::Utc::now(), sent.as_ref().err().map(|e| e.to_string())));
        sent?;
        Ok(())
    }
}

async fn saved(app: &App) -> AppResult<Option<Settings>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = $1").bind(KEY).fetch_optional(&app.db).await?;
    Ok(row.and_then(|(v,)| serde_json::from_str(&v).ok()))
}

/// How to send right now, if mail is on. What was saved in the app wins over the environment, off included.
pub async fn mailer(app: &App) -> AppResult<Option<std::sync::Arc<Mailer>>> {
    Ok(match saved(app).await? {
        Some(s) if s.enabled => Mailer::from_settings(&s).inspect_err(|e| tracing::warn!(error = %e, "email settings")).ok().map(Into::into),
        Some(_) => None,
        None => app.env_mailer.clone(),
    })
}

pub async fn get_settings(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let stored = saved(&app).await?;
    let from_environment = stored.is_none() && app.env_mailer.is_some();
    let s = stored.unwrap_or_else(|| Settings { port: 587, security: "starttls".into(), ..Default::default() });
    Ok(Json(json!({ "enabled": s.enabled, "host": s.host, "port": s.port, "security": s.security, "username": s.username,
                    "has_password": !s.password.is_empty(), "from_email": s.from_email, "from_name": s.from_name,
                    "from_environment": from_environment })))
}

#[derive(Deserialize)]
pub struct SaveReq {
    enabled: bool,
    host: String,
    port: u16,
    security: String,
    username: String,
    /// left out = keep the stored one
    password: Option<String>,
    from_email: String,
    from_name: String,
}

pub async fn save_settings(State(app): State<App>, Auth(u): Auth, Json(r): Json<SaveReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let old = saved(&app).await?.unwrap_or_default();
    let (host, username) = (r.host.trim().to_string(), r.username.trim().to_string());
    let (from_email, from_name) = (r.from_email.trim().to_string(), r.from_name.trim().to_string());
    let plain = |s: &str| s.len() <= 254 && !s.chars().any(char::is_control);
    if !["starttls", "tls", "none"].contains(&r.security.as_str()) || r.port == 0 || ![&host, &username, &from_name].into_iter().all(|s| plain(s)) {
        return Err(bad("bad_request"));
    }
    if r.enabled && host.is_empty() {
        return Err(bad("smtp_host"));
    }
    if (r.enabled || !from_email.is_empty()) && from_email.parse::<lettre::Address>().is_err() {
        return Err(bad("bad_email"));
    }
    let password = match r.password {
        Some(p) => crate::crypto::seal(&p),
        // the stored password is for one server and account: it is not sent to another, or with less protection
        None if !old.password.is_empty() && !username.is_empty() => {
            if (&host, r.port, &r.security, &username) != (&old.host, old.port, &old.security, &old.username) {
                return Err(bad("smtp_password_again"));
            }
            old.password
        }
        None => String::new(),
    };
    let s = Settings { enabled: r.enabled, host, port: r.port, security: r.security, username, password, from_email, from_name };
    signin::put(&app.db, KEY, &serde_json::to_string(&s).map_err(anyhow::Error::from)?).await?;
    crate::audit::log(&app.db, "email_settings", &s.host, if s.enabled { "on" } else { "off" }).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TestReq {
    to: String,
}

/// Sends one message and says what the server answered, so that settings can be put right.
pub async fn test(State(app): State<App>, Auth(u): Auth, Json(r): Json<TestReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let to = r.to.trim();
    if to.parse::<lettre::Address>().is_err() {
        return Err(bad("bad_email"));
    }
    let Some(mailer) = mailer(&app).await? else { return Ok(Json(json!({ "ok": false, "error": "Email is off. Turn it on and save first." }))) };
    let sent = tokio::time::timeout(Duration::from_secs(30), mailer.send(to, "Cloudy test email", "Email from Cloudy works.\n".into())).await;
    Ok(Json(match sent {
        Ok(Ok(())) => json!({ "ok": true }),
        Ok(Err(e)) => json!({ "ok": false, "error": format!("{e:#}") }),
        Err(_) => json!({ "ok": false, "error": "The server did not answer in time." }),
    }))
}
