//! Single sign-on with OpenID Connect (Google, Microsoft, Authentik, Keycloak, Authelia and others), as in Kanb.
//!
//! Authorization code flow with PKCE, `state` and `nonce`, tied to the browser by a short-lived cookie. The ID token
//! comes straight from the provider's token endpoint over TLS, which OpenID Connect Core 3.1.3.7 (6) allows in place
//! of checking its signature; issuer, audience, expiry and nonce are checked.
//!
//! Who a sign-in is:
//! 1. the account already connected to this provider account (issuer + subject), else
//! 2. the account with the same email address, when both the provider and Cloudy know it to be the person's (`by_email`),
//!    else
//! 3. with an invite or open sign-up, a new account with no password, else
//! 4. nobody. People can also connect a provider from their Profile while signed in.
//!
//! An address somebody only typed in is never trusted: anyone could enter someone else's and receive that person's
//! sign-in.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64ct::{Base64UrlUnpadded, Encoding};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    api::App,
    auth::{self, Auth, admin, random_token, token_hash},
    error::{AppError, AppResult, bad, conflict, not_found},
    signin, throttle,
};

const FLOW_COOKIE: &str = "cloudy_sso";
const FLOW_PATH: &str = "/api/auth/sso";
const FLOW_MINUTES: i64 = 10;
const MAX_PROVIDERS: usize = 10;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Provider {
    /// stable id, in sign-in links and on connected accounts
    pub id: String,
    pub enabled: bool,
    pub issuer: String,
    pub client_id: String,
    /// stored encrypted; never sent to the browser
    pub client_secret: String,
    /// the button text: "Sign in with {label}"
    pub label: String,
    /// new accounts only from these email domains (empty = any)
    pub allowed_domains: Vec<String>,
    /// treat every address from this provider as verified (one your organisation controls)
    pub trust_email: bool,
}

impl Provider {
    pub fn ready(&self) -> bool {
        self.enabled && !self.issuer.trim().is_empty() && !self.client_id.trim().is_empty() && !self.client_secret.is_empty()
    }
    fn label(&self) -> String {
        if self.label.trim().is_empty() { "SSO".into() } else { self.label.trim().into() }
    }
}

/// The providers, with their secrets opened.
pub async fn load(db: &PgPool) -> AppResult<Vec<Provider>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = 'sso'").fetch_optional(db).await?;
    let mut all: Vec<Provider> = row.and_then(|r| serde_json::from_str(&r.0).ok()).unwrap_or_default();
    for p in &mut all {
        p.client_secret = crate::crypto::open(&p.client_secret)?;
    }
    Ok(all)
}

async fn store(db: &PgPool, all: &[Provider]) -> AppResult<()> {
    let sealed: Vec<Provider> = all.iter().map(|p| Provider { client_secret: crate::crypto::seal(&p.client_secret), ..p.clone() }).collect();
    signin::put(db, "sso", &serde_json::to_string(&sealed).map_err(anyhow::Error::from)?).await?;
    Ok(())
}

/// For the sign-in page.
pub async fn buttons(db: &PgPool) -> AppResult<Value> {
    Ok(load(db).await?.iter().filter(|p| p.ready()).map(|p| json!({ "id": p.id, "label": p.label() })).collect())
}

/// For the admin page.
pub async fn view(app: &App) -> AppResult<Value> {
    Ok(load(&app.db)
        .await?
        .into_iter()
        .map(|p| json!({ "id": p.id, "enabled": p.enabled, "issuer": p.issuer, "client_id": p.client_id, "label": p.label,
                         "allowed_domains": p.allowed_domains, "trust_email": p.trust_email, "has_secret": !p.client_secret.is_empty() }))
        .collect())
}

/// Entered in the provider's settings; the same for all of them.
pub fn redirect_uri(app: &App) -> String {
    format!("{}{FLOW_PATH}/callback", app.cfg.origins().first().map(String::as_str).unwrap_or(""))
}

// ---------- talking to a provider ----------

#[derive(Deserialize, Clone)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

impl Discovery {
    /// One issuer for many tenants (Microsoft "common" / "organizations"): `…/{tenantid}/…`.
    fn multi_tenant(&self) -> bool {
        self.issuer.contains("{tenantid}")
    }
}

/// by the configured issuer URL
static DISCOVERY: Mutex<Option<HashMap<String, (Instant, Discovery)>>> = Mutex::new(None);

fn forget(issuer: &str) {
    if let Some(m) = DISCOVERY.lock().unwrap().as_mut() {
        m.remove(issuer.trim());
    }
}

/// https, or plain http to this machine only (development and tests): the ID token's trust rests on TLS.
fn check_url(u: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(u.trim()).map_err(|_| format!("not a valid URL: {u}"))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match url.scheme() {
        "https" => Ok(url),
        "http" if local => Ok(url),
        _ => Err(format!("{u} must start with https://")),
    }
}

/// The issuer a provider reports is the one we typed, or another one on the same host (Microsoft turns
/// `…/consumers/v2.0` or `…/contoso.onmicrosoft.com/v2.0` into the tenant's id).
fn same_issuer(configured: &str, reported: &str) -> bool {
    let (a, b) = (configured.trim().trim_end_matches('/'), reported.trim().trim_end_matches('/'));
    if a == b {
        return true;
    }
    match (reqwest::Url::parse(a), reqwest::Url::parse(b)) {
        (Ok(x), Ok(y)) => x.scheme() == y.scheme() && x.host_str() == y.host_str() && x.port_or_known_default() == y.port_or_known_default(),
        _ => false,
    }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .user_agent("Cloudy")
        .build()
        .expect("http client")
}

async fn get_json(req: reqwest::RequestBuilder) -> Result<Value, String> {
    let r = req.header(reqwest::header::ACCEPT, "application/json").send().await.map_err(|e| format!("can't reach the provider: {e}"))?;
    let status = r.status();
    let body = r.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let text = String::from_utf8_lossy(&body);
        return Err(format!("the provider answered {status}: {}", text.chars().take(300).collect::<String>()));
    }
    serde_json::from_slice(&body).map_err(|_| "the provider's answer isn't JSON".to_string())
}

async fn discover(issuer: &str) -> Result<Discovery, String> {
    let issuer = issuer.trim();
    if let Some((at, d)) = DISCOVERY.lock().unwrap().as_ref().and_then(|m| m.get(issuer))
        && at.elapsed() < Duration::from_secs(3600)
    {
        return Ok(d.clone());
    }
    check_url(issuer)?;
    let url = format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/'));
    let v = get_json(http().get(&url)).await?;
    let d: Discovery = serde_json::from_value(v).map_err(|e| format!("{url} is missing something: {e}"))?;
    if !same_issuer(issuer, &d.issuer) {
        return Err(format!("the provider calls itself {}, not {issuer}", d.issuer));
    }
    check_url(&d.authorization_endpoint)?;
    check_url(&d.token_endpoint)?;
    if let Some(u) = &d.userinfo_endpoint {
        check_url(u)?;
    }
    DISCOVERY.lock().unwrap().get_or_insert_with(HashMap::new).insert(issuer.to_string(), (Instant::now(), d.clone()));
    Ok(d)
}

/// application/x-www-form-urlencoded value
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What the provider says about the person.
#[derive(Debug, Default)]
struct Claims {
    /// the token's issuer (with a multi-tenant provider: the person's tenant)
    issuer: String,
    subject: String,
    email: Option<String>,
    email_verified: bool,
    name: Option<String>,
    username: Option<String>,
}

fn str_claim(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn is_guid(s: &str) -> bool {
    s.len() == 36 && s.chars().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// The token's `iss` is the provider's issuer (for a multi-tenant one: the template with the token's own tenant).
fn issuer_ok(expected: &str, v: &Value) -> bool {
    let Some(iss) = v.get("iss").and_then(Value::as_str) else { return false };
    if expected.contains("{tenantid}") {
        return v.get("tid").and_then(Value::as_str).is_some_and(|tid| is_guid(tid) && iss == expected.replace("{tenantid}", tid));
    }
    iss == expected
}

/// Checks the ID token (from the token endpoint over TLS: no signature check needed, see the module comment).
fn id_token_claims(token: &str, d: &Discovery, client_id: &str, nonce: &str, now: i64) -> Result<Value, &'static str> {
    let mut parts = token.split('.');
    let (Some(_), Some(payload), Some(_), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err("bad_token");
    };
    let bytes = Base64UrlUnpadded::decode_vec(payload.trim_end_matches('=')).map_err(|_| "bad_token")?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "bad_token")?;
    if !issuer_ok(&d.issuer, &v) {
        return Err("wrong_issuer");
    }
    let aud_ok = match v.get("aud") {
        Some(Value::String(a)) => a == client_id,
        Some(Value::Array(a)) => {
            a.iter().any(|x| x.as_str() == Some(client_id))
                && (a.len() == 1 || v.get("azp").and_then(Value::as_str) == Some(client_id))
        }
        _ => false,
    };
    if !aud_ok {
        return Err("wrong_audience");
    }
    // a minute's leeway for clocks that differ a little
    if v.get("exp").and_then(Value::as_i64).is_none_or(|exp| exp < now - 60) {
        return Err("expired_token");
    }
    if v.get("nonce").and_then(Value::as_str) != Some(nonce) {
        return Err("bad_nonce");
    }
    if str_claim(&v, "sub").is_none() {
        return Err("bad_token");
    }
    Ok(v)
}

fn verified(v: &Value) -> bool {
    match v.get("email_verified") {
        Some(Value::Bool(b)) => *b,
        // some providers send it as a string
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

/// The code from the callback → who signed in. Err: a short code for the sign-in page (details are logged).
async fn exchange(p: &Provider, d: &Discovery, redirect_uri: &str, code: &str, verifier: &str, nonce: &str) -> Result<Claims, &'static str> {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("redirect_uri", redirect_uri.to_string()),
        ("code_verifier", verifier.to_string()),
    ];
    let methods = &d.token_endpoint_auth_methods_supported;
    // client_secret_basic is the default when the provider doesn't say
    let basic = methods.is_empty() || methods.iter().any(|m| m == "client_secret_basic");
    let mut req = http().post(&d.token_endpoint).header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if basic {
        req = req.basic_auth(enc(&p.client_id), Some(enc(&p.client_secret)));
    } else {
        form.push(("client_id", p.client_id.clone()));
        form.push(("client_secret", p.client_secret.clone()));
    }
    let body = form.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let tokens = get_json(req.body(body)).await.map_err(|e| {
        tracing::warn!(error = %e, provider = %p.label(), "single sign-on: token request failed");
        "token_failed"
    })?;
    let id_token = tokens.get("id_token").and_then(Value::as_str).ok_or("token_failed")?;
    let v = id_token_claims(id_token, d, &p.client_id, nonce, chrono::Utc::now().timestamp()).inspect_err(|e| {
        tracing::warn!(problem = e, provider = %p.label(), "single sign-on: ID token refused");
    })?;
    let mut c = Claims {
        issuer: str_claim(&v, "iss").unwrap_or_default(),
        subject: str_claim(&v, "sub").unwrap_or_default(),
        email: str_claim(&v, "email"),
        email_verified: verified(&v),
        name: str_claim(&v, "name"),
        username: str_claim(&v, "preferred_username"),
    };
    // many providers put the email (and name) only in the userinfo answer
    if (c.email.is_none() || c.name.is_none())
        && let (Some(url), Some(access)) = (&d.userinfo_endpoint, tokens.get("access_token").and_then(Value::as_str))
    {
        match get_json(http().get(url).bearer_auth(access)).await {
            Ok(u) if str_claim(&u, "sub").as_deref() == Some(c.subject.as_str()) => {
                if c.email.is_none() {
                    c.email = str_claim(&u, "email");
                    c.email_verified = verified(&u);
                }
                c.name = c.name.or_else(|| str_claim(&u, "name"));
                c.username = c.username.or_else(|| str_claim(&u, "preferred_username"));
            }
            Ok(_) => tracing::warn!("single sign-on: userinfo is about someone else; ignored"),
            Err(e) => tracing::warn!(error = %e, "single sign-on: userinfo request failed"),
        }
    }
    // never on a multi-tenant issuer: any tenant could claim any address
    if p.trust_email && !d.multi_tenant() && c.email.is_some() {
        c.email_verified = true;
    }
    c.email = c.email.filter(|e| e.len() <= 254 && e.parse::<lettre::Address>().is_ok());
    Ok(c)
}

// ---------- signing in ----------

/// A new flow: the row, the cookie that ties it to this browser, and the provider's sign-in address.
async fn begin(app: &App, id: &str, link_user: Option<Uuid>, invite: Option<String>) -> AppResult<(Cookie<'static>, String)> {
    let p = load(&app.db).await?.into_iter().find(|p| p.id == id && p.ready()).ok_or_else(|| bad("sso_off"))?;
    let d = discover(&p.issuer).await.map_err(|e| {
        tracing::warn!(error = %e, "single sign-on: provider unreachable");
        bad("sso_unreachable")
    })?;
    let (cookie, state, nonce, verifier) = (random_token(), random_token(), random_token(), random_token());
    sqlx::query("DELETE FROM sso_flows WHERE expires_at < now()").execute(&app.db).await?;
    sqlx::query(
        "INSERT INTO sso_flows (token_hash, state, nonce, verifier, provider, link_user, invite, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(mins => $8))",
    )
    .bind(token_hash(&cookie))
    .bind(&state)
    .bind(&nonce)
    .bind(&verifier)
    .bind(&p.id)
    .bind(link_user)
    .bind(invite.map(|i| token_hash(&i)))
    .bind(FLOW_MINUTES as i32)
    .execute(&app.db)
    .await?;
    let challenge = Base64UrlUnpadded::encode_string(&Sha256::digest(verifier.as_bytes()));
    let mut url = reqwest::Url::parse(&d.authorization_endpoint).map_err(anyhow::Error::from)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &p.client_id)
        .append_pair("redirect_uri", &redirect_uri(app))
        .append_pair("scope", "openid email profile")
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    // Lax: the provider's redirect back is a cross-site navigation, which must carry it
    let cookie = Cookie::build((FLOW_COOKIE, cookie))
        .http_only(true)
        .secure(app.cfg.cookie_secure)
        .same_site(SameSite::Lax)
        .path(FLOW_PATH)
        .max_age(time::Duration::minutes(FLOW_MINUTES))
        .build();
    Ok((cookie, url.to_string()))
}

/// Back to the web page with a short code it turns into words.
fn back(code: &str) -> Response {
    Redirect::to(&format!("/#/sso/{code}")).into_response()
}

#[derive(Deserialize)]
pub struct Start {
    provider: String,
    #[serde(default)]
    invite: String,
}

/// A "Sign in with …" button.
pub async fn start(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Query(q): Query<Start>) -> Response {
    let ip = throttle::ip_key("sso", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    if app.limiter.check(&ip, throttle::TOKEN_IP).is_err() {
        return back("too_many_attempts");
    }
    app.limiter.hit(&ip, throttle::TOKEN_IP);
    match begin(&app, &q.provider, None, Some(q.invite).filter(|i| !i.is_empty())).await {
        Ok((cookie, url)) => (CookieJar::new().add(cookie), Redirect::to(&url)).into_response(),
        Err(e) => {
            tracing::info!(error = %e, "single sign-on: could not start");
            back("sso_unreachable")
        }
    }
}

#[derive(Deserialize)]
pub struct Link {
    provider: String,
}

/// Connect a provider to the signed-in account. Answers the address to open.
pub async fn link(State(app): State<App>, Auth(u): Auth, Json(r): Json<Link>) -> AppResult<Response> {
    let (cookie, url) = begin(&app, &r.provider, Some(u.id), None).await?;
    Ok((CookieJar::new().add(cookie), Json(json!({ "url": url }))).into_response())
}

#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Flow {
    state: String,
    nonce: String,
    verifier: String,
    provider: String,
    link_user: Option<Uuid>,
    invite: Option<String>,
}

/// The provider sends the browser back here.
pub async fn callback(State(app): State<App>, jar: CookieJar, Query(q): Query<Callback>) -> Response {
    let cookie = jar.get(FLOW_COOKIE).map(|c| c.value().to_string());
    let used = jar.remove(Cookie::build(FLOW_COOKIE).path(FLOW_PATH));
    match finish(&app, cookie, q).await {
        Ok(Some(session)) => (used, session, Redirect::to("/")).into_response(),
        Ok(None) => (used, back("linked")).into_response(),
        Err(e) => {
            let code = match e {
                AppError::Code(_, code) => code,
                e => {
                    tracing::warn!(error = %e, "single sign-on failed");
                    "sso_failed"
                }
            };
            // "expired" is what anyone calling this address out of the blue gets: writing those down would let a
            // stranger fill the log. Later failures need a sign-in that was started, which is rate limited.
            if !matches!(code, "cancelled" | "expired") {
                crate::audit::write(&app.db, "", "sign_in_failed", "", &format!("single sign-on: {code}")).await;
            }
            (used, back(code)).into_response()
        }
    }
}

/// A session for someone signing in; None after connecting a provider.
async fn finish(app: &App, cookie: Option<String>, q: Callback) -> AppResult<Option<CookieJar>> {
    // one use only, and only in the browser that started it
    let flow: Flow = sqlx::query_as(
        "DELETE FROM sso_flows WHERE token_hash = $1 AND expires_at > now() RETURNING state, nonce, verifier, provider, link_user, invite",
    )
    .bind(token_hash(&cookie.ok_or_else(|| bad("expired"))?))
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| bad("expired"))?;
    if q.error.is_some() {
        return Err(bad("cancelled"));
    }
    if q.state.as_deref() != Some(flow.state.as_str()) {
        return Err(bad("invalid_state"));
    }
    let code = q.code.filter(|c| !c.is_empty()).ok_or_else(|| bad("invalid_state"))?;
    let p = load(&app.db).await?.into_iter().find(|p| p.id == flow.provider && p.ready()).ok_or_else(|| bad("sso_off"))?;
    let d = discover(&p.issuer).await.map_err(|_| bad("sso_unreachable"))?;
    let c = exchange(&p, &d, &redirect_uri(app), &code, &flow.verifier, &flow.nonce).await.map_err(bad)?;

    let _one_at_a_time = app.setup_lock.lock().await;
    let known: Option<(Uuid,)> = sqlx::query_as("SELECT user_id FROM identities WHERE issuer = $1 AND subject = $2")
        .bind(&c.issuer)
        .bind(&c.subject)
        .fetch_optional(&app.db)
        .await?;
    if let Some(me) = flow.link_user {
        match known {
            Some((other,)) if other != me => return Err(conflict("linked_elsewhere")),
            Some(_) => {}
            None => {
                connect(app, me, &p, &c).await?;
                let name = auth::user_by_id(app, me).await?.map(|u| u.username).unwrap_or_default();
                crate::audit::write(&app.db, &name, "sso_linked", &name, &p.label).await;
            }
        }
        return Ok(None);
    }
    let id = match known {
        Some((id,)) => {
            auth::user_by_id(app, id).await?.ok_or_else(|| bad("account_disabled"))?;
            id
        }
        None => match by_email(app, &d, &c).await? {
            Some(id) => {
                connect(app, id, &p, &c).await?;
                let name = auth::user_by_id(app, id).await?.map(|u| u.username).unwrap_or_default();
                crate::audit::write(&app.db, &name, "sso_linked", &name, &format!("{}, same email address", p.label)).await;
                id
            }
            None => create(app, &p, &c, flow.invite).await?,
        },
    };
    Ok(Some(auth::start_session(app, id, "single sign-on").await?))
}

/// The account this provider sign-in may be joined to on the strength of its address: both sides must vouch for it.
/// Not for accounts with two-factor codes (this way in would go around them), not from a provider shared by many
/// organisations (any of them could claim any address), and not where another of its accounts is connected already.
async fn by_email(app: &App, d: &Discovery, c: &Claims) -> AppResult<Option<Uuid>> {
    let Some(email) = c.email.as_deref().filter(|_| c.email_verified && !d.multi_tenant()) else { return Ok(None) };
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users u WHERE email_verified AND lower(email) = lower($1) AND NOT disabled AND totp_secret IS NULL
         AND NOT EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id AND i.issuer = $2)",
    )
    .bind(email)
    .bind(&c.issuer)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|r| r.0))
}

async fn connect(app: &App, user: Uuid, p: &Provider, c: &Claims) -> AppResult<()> {
    sqlx::query("INSERT INTO identities (id, user_id, issuer, subject, email, provider) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(Uuid::now_v7())
        .bind(user)
        .bind(&c.issuer)
        .bind(&c.subject)
        .bind(&c.email)
        .bind(&p.id)
        .execute(&app.db)
        .await?;
    Ok(())
}

/// A valid username from what the provider calls the person. Usernames are folder names: plain ASCII only.
fn username_base(raw: &str) -> String {
    let cleaned: String = raw
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(*c))
        .skip_while(|c| *c == '.')
        .take(28)
        .collect();
    if cleaned.len() >= 2 && cleaned != "shared" { cleaned } else { "user".into() }
}

/// An account for someone new, if an invite or open sign-up allows it.
async fn create(app: &App, p: &Provider, c: &Claims, invite: Option<String>) -> AppResult<Uuid> {
    let switches = signin::switches(&app.db).await?;
    let invited: Option<(String,)> = sqlx::query_as("SELECT token_hash FROM invites WHERE token_hash = $1 AND expires_at > now()")
        .bind(&invite)
        .fetch_optional(&app.db)
        .await?;
    let invited = invited.filter(|_| switches.invites);
    if (invited.is_none() && !switches.open_signup) || auth::no_users(app).await? {
        return Err(bad("no_account"));
    }
    let verified = c.email.as_deref().filter(|_| c.email_verified);
    if !p.allowed_domains.is_empty() {
        let domain = verified.and_then(|e| e.rsplit_once('@')).map(|(_, d)| d.to_lowercase()).ok_or_else(|| bad("email_unverified"))?;
        if !p.allowed_domains.contains(&domain) {
            return Err(bad("domain_not_allowed"));
        }
    }
    let wanted = c.username.as_deref().filter(|u| !u.contains('@')).or_else(|| verified.and_then(|e| e.split('@').next()));
    let base = username_base(wanted.unwrap_or_default());
    for n in 1..50 {
        let name = if n == 1 { base.clone() } else { format!("{base}{n}") };
        // taken by an account, or by a folder that must not be handed to a stranger
        if auth::name_taken(app, &name).await? {
            continue;
        }
        let id = auth::create_user(app, &name, None, false).await?;
        sqlx::query("UPDATE users SET email = $2 WHERE id = $1").bind(id).bind(verified).execute(&app.db).await?;
        connect(app, id, p, c).await?;
        sqlx::query("DELETE FROM invites WHERE token_hash = $1").bind(invited.map(|i| i.0)).execute(&app.db).await?;
        return Ok(id);
    }
    Err(conflict("already_exists"))
}

// ---------- one's own connections ----------

pub async fn mine(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid, Option<String>, String)> =
        sqlx::query_as("SELECT id, email, provider FROM identities WHERE user_id = $1 ORDER BY created_at").bind(u.id).fetch_all(&app.db).await?;
    let all = load(&app.db).await?;
    Ok(Json(json!({
        "providers": all.iter().filter(|p| p.ready()).map(|p| json!({ "id": p.id, "label": p.label() })).collect::<Vec<_>>(),
        "identities": rows.iter().map(|(id, email, provider)| json!({ "id": id, "email": email, "provider": provider,
            "label": all.iter().find(|p| &p.id == provider).map(Provider::label) })).collect::<Vec<_>>(),
    })))
}

pub async fn unlink(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let _one_at_a_time = app.setup_lock.lock().await;
    let mut tx = app.db.begin().await?;
    let done = sqlx::query("DELETE FROM identities WHERE id = $1 AND user_id = $2").bind(id).bind(u.id).execute(&mut *tx).await?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    signin::still_reachable(&app.db, &mut tx, u.id).await?;
    tx.commit().await?;
    crate::audit::log(&app.db, "sso_unlinked", &u.username, "").await;
    Ok(Json(json!({ "ok": true })))
}

// ---------- admin ----------

#[derive(Deserialize)]
pub struct ProviderReq {
    #[serde(default)]
    enabled: bool,
    issuer: String,
    client_id: String,
    /// empty = keep the stored one
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    allowed_domains: Vec<String>,
    #[serde(default)]
    trust_email: bool,
}

/// Google's downloaded credentials file lists its sign-in and token addresses, which are easy to take for the issuer.
fn issuer_typed(issuer: &str) -> String {
    let issuer = issuer.trim();
    match issuer.strip_prefix("https://accounts.google.com/") {
        Some(_) => "https://accounts.google.com".into(),
        None => issuer.into(),
    }
}

async fn provider_from(r: ProviderReq, id: String, old: Option<&Provider>) -> AppResult<Provider> {
    let secret = Some(r.client_secret).filter(|x| !x.is_empty()).or_else(|| old.map(|o| o.client_secret.clone())).unwrap_or_default();
    let p = Provider {
        id,
        enabled: r.enabled,
        issuer: issuer_typed(&r.issuer),
        client_id: r.client_id.trim().into(),
        client_secret: secret,
        label: r.label.trim().chars().take(40).collect(),
        allowed_domains: r.allowed_domains.iter().map(|d| d.trim().trim_start_matches('@').to_lowercase()).filter(|d| !d.is_empty()).collect(),
        trust_email: r.trust_email,
    };
    check_url(&p.issuer).map_err(|_| bad("sso_issuer_https"))?;
    if p.enabled {
        if !p.ready() {
            return Err(bad("sso_incomplete"));
        }
        forget(&p.issuer);
        let d = discover(&p.issuer).await.map_err(|e| {
            tracing::warn!(error = %e, "single sign-on: provider check failed");
            bad("sso_bad_issuer")
        })?;
        if p.trust_email && d.multi_tenant() {
            return Err(bad("sso_trust_multitenant"));
        }
    }
    Ok(p)
}

async fn save(app: &App, all: Vec<Provider>) -> AppResult<Json<Value>> {
    let _one_at_a_time = app.setup_lock.lock().await;
    if !signin::admin_can_sign_in(&app.db, &signin::switches(&app.db).await?, &all).await? {
        return Err(bad("would_lock_out"));
    }
    store(&app.db, &all).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn add(State(app): State<App>, Auth(u): Auth, Json(r): Json<ProviderReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let mut all = load(&app.db).await?;
    if all.len() >= MAX_PROVIDERS {
        return Err(bad("bad_request"));
    }
    all.push(provider_from(r, random_token()[..12].to_string(), None).await?);
    let label = all.last().map(|p| p.label.clone()).unwrap_or_default();
    let saved = save(&app, all).await?;
    crate::audit::log(&app.db, "sso_provider_saved", &label, "added").await;
    Ok(saved)
}

pub async fn change(State(app): State<App>, Auth(u): Auth, Path(id): Path<String>, Json(r): Json<ProviderReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let mut all = load(&app.db).await?;
    let i = all.iter().position(|p| p.id == id).ok_or_else(not_found)?;
    all[i] = provider_from(r, id, Some(&all[i])).await?;
    let label = all[i].label.clone();
    let saved = save(&app, all).await?;
    crate::audit::log(&app.db, "sso_provider_saved", &label, "changed").await;
    Ok(saved)
}

pub async fn remove(State(app): State<App>, Auth(u): Auth, Path(id): Path<String>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let mut all = load(&app.db).await?;
    let label = all.iter().find(|p| p.id == id).map(|p| p.label.clone()).unwrap_or_default();
    all.retain(|p| p.id != id);
    let saved = save(&app, all).await?;
    crate::audit::log(&app.db, "sso_provider_removed", &label, "").await;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(issuer: &str) -> Discovery {
        Discovery {
            issuer: issuer.into(),
            authorization_endpoint: "https://idp.example.com/auth".into(),
            token_endpoint: "https://idp.example.com/token".into(),
            userinfo_endpoint: None,
            token_endpoint_auth_methods_supported: vec![],
        }
    }

    fn token(v: Value) -> String {
        format!("eyJhbGciOiJSUzI1NiJ9.{}.c2ln", Base64UrlUnpadded::encode_string(v.to_string().as_bytes()))
    }

    #[test]
    fn googles_other_addresses_mean_its_issuer() {
        assert_eq!(super::issuer_typed(" https://accounts.google.com/o/oauth2/auth "), "https://accounts.google.com");
        assert_eq!(super::issuer_typed("https://accounts.google.com"), "https://accounts.google.com");
        assert_eq!(super::issuer_typed("https://id.example.com/realms/home"), "https://id.example.com/realms/home");
    }

    #[test]
    fn checks_the_id_token() {
        let d = disc("https://idp.example.com");
        let ok = json!({ "iss": "https://idp.example.com", "aud": "cloudy", "exp": 2000, "nonce": "n1", "sub": "123" });
        assert!(id_token_claims(&token(ok.clone()), &d, "cloudy", "n1", 1000).is_ok());
        let with = |k: &str, v: Value| {
            let mut t = ok.clone();
            t[k] = v;
            id_token_claims(&token(t), &d, "cloudy", "n1", 1000)
        };
        assert_eq!(with("iss", json!("https://evil.example.com")).unwrap_err(), "wrong_issuer");
        assert_eq!(with("aud", json!("other")).unwrap_err(), "wrong_audience");
        assert!(with("aud", json!(["cloudy"])).is_ok());
        // several audiences: the token must have been issued to us (azp)
        assert_eq!(with("aud", json!(["cloudy", "other"])).unwrap_err(), "wrong_audience");
        let mut multi = ok.clone();
        multi["aud"] = json!(["cloudy", "other"]);
        multi["azp"] = json!("cloudy");
        assert!(id_token_claims(&token(multi), &d, "cloudy", "n1", 1000).is_ok());
        assert_eq!(with("exp", json!(900)).unwrap_err(), "expired_token");
        assert_eq!(with("nonce", json!("n2")).unwrap_err(), "bad_nonce");
        assert_eq!(with("sub", json!("")).unwrap_err(), "bad_token");
        assert_eq!(id_token_claims("not-a-token", &d, "cloudy", "n1", 1000).unwrap_err(), "bad_token");
    }

    /// Microsoft's "common" endpoint: issuer https://login.microsoftonline.com/{tenantid}/v2.0, filled in from `tid`.
    #[test]
    fn multi_tenant_issuers() {
        let d = disc("https://login.microsoftonline.com/{tenantid}/v2.0");
        assert!(d.multi_tenant());
        let tid = "9188040d-6c67-4c5b-b112-36a304b66dad";
        let t = |iss: &str, tid: Value| {
            token(json!({ "iss": iss, "tid": tid, "aud": "cloudy", "exp": 2000, "nonce": "n", "sub": "s" }))
        };
        let good = format!("https://login.microsoftonline.com/{tid}/v2.0");
        assert!(id_token_claims(&t(&good, json!(tid)), &d, "cloudy", "n", 1000).is_ok());
        // the tenant in iss must be the token's own tid
        let other = "72f988bf-86f1-41af-91ab-2d7cd011db47";
        assert_eq!(id_token_claims(&t(&good, json!(other)), &d, "cloudy", "n", 1000).unwrap_err(), "wrong_issuer");
        // no tid, a tid that isn't a GUID, the template itself, another host
        assert_eq!(id_token_claims(&t(&good, Value::Null), &d, "cloudy", "n", 1000).unwrap_err(), "wrong_issuer");
        let evil = "x/../evil";
        assert_eq!(id_token_claims(&t(&format!("https://login.microsoftonline.com/{evil}/v2.0"), json!(evil)), &d, "cloudy", "n", 1000).unwrap_err(), "wrong_issuer");
        assert_eq!(id_token_claims(&t("https://login.microsoftonline.com/{tenantid}/v2.0", json!(tid)), &d, "cloudy", "n", 1000).unwrap_err(), "wrong_issuer");
        assert_eq!(id_token_claims(&t(&format!("https://evil.example.com/{tid}/v2.0"), json!(tid)), &d, "cloudy", "n", 1000).unwrap_err(), "wrong_issuer");
    }

    #[test]
    fn issuer_aliases_on_the_same_host() {
        // Microsoft reports the tenant id for "consumers" or a domain name
        assert!(same_issuer("https://login.microsoftonline.com/consumers/v2.0", "https://login.microsoftonline.com/9188040d-6c67-4c5b-b112-36a304b66dad/v2.0"));
        assert!(same_issuer("https://accounts.google.com/", "https://accounts.google.com"));
        assert!(!same_issuer("https://login.microsoftonline.com/common/v2.0", "https://evil.example.com/common/v2.0"));
        assert!(!same_issuer("https://idp.example.com", "http://idp.example.com"));
    }

    #[test]
    fn urls_must_be_https_except_this_machine() {
        assert!(check_url("https://accounts.google.com").is_ok());
        assert!(check_url("http://127.0.0.1:9000/realms/x").is_ok());
        assert!(check_url("http://localhost:9000").is_ok());
        assert!(check_url("http://idp.lan:9000").is_err());
        assert!(check_url("ftp://idp.example.com").is_err());
    }

    #[test]
    fn usernames_from_the_provider() {
        assert_eq!(username_base("Somchai.K"), "somchai.k");
        assert_eq!(username_base("John Smith!"), "johnsmith");
        assert_eq!(username_base("../.hidden"), "hidden");
        assert_eq!(username_base("ใจดี"), "user");
        assert_eq!(username_base(&"a".repeat(60)).len(), 28);
    }

    #[test]
    fn form_encoding() {
        assert_eq!(enc("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    }
}
