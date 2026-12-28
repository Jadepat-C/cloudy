//! Passkeys (WebAuthn). The person must be verified by their device (PIN, fingerprint or face), so a passkey is two
//! factors by itself and no further code is asked for. No attestation is requested: which make of authenticator
//! someone uses is not our business, so only the signatures that prove they hold the key are checked.
//!
//! The browser hands over the public key in a standard form (`getPublicKey()`), so there is no CBOR to read here.

use std::net::SocketAddr;

use aws_lc_rs::signature::{self, UnparsedPublicKey, VerificationAlgorithm};
use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64ct::{Base64UrlUnpadded, Encoding};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    api::App,
    auth::{self, Auth, random_token, token_hash},
    error::{AppResult, bad, conflict, not_found, unauthorized},
    signin, throttle,
};

const COOKIE: &str = "cloudy_passkey";
const PATH: &str = "/api";
const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
const HAS_CREDENTIAL: u8 = 0x40;
const ALGORITHMS: [i64; 3] = [-7, -8, -257];
const MAX_EACH: i64 = 20;

/// The site passkeys belong to: the host of the first public address.
fn rp_id(app: &App) -> AppResult<String> {
    app.cfg
        .origins()
        .first()
        .and_then(|o| reqwest::Url::parse(o).ok())
        .and_then(|u| u.host_str().map(str::to_string))
        .ok_or_else(|| bad("bad_request"))
}

fn decode(s: &str) -> AppResult<Vec<u8>> {
    Base64UrlUnpadded::decode_vec(s.trim_end_matches('=')).map_err(|_| bad("passkey_refused"))
}

async fn challenge(app: &App, user: Option<Uuid>) -> AppResult<(Cookie<'static>, String)> {
    let cookie = random_token();
    let mut challenge = [0u8; 32];
    getrandom::fill(&mut challenge).expect("os rng");
    sqlx::query("DELETE FROM passkey_challenges WHERE expires_at < now()").execute(&app.db).await?;
    sqlx::query("INSERT INTO passkey_challenges (token_hash, challenge, user_id, expires_at) VALUES ($1, $2, $3, now() + interval '5 minutes')")
        .bind(token_hash(&cookie))
        .bind(&challenge[..])
        .bind(user)
        .execute(&app.db)
        .await?;
    let cookie = Cookie::build((COOKIE, cookie)).http_only(true).secure(app.cfg.cookie_secure).same_site(SameSite::Strict).path(PATH).build();
    Ok((cookie, Base64UrlUnpadded::encode_string(&challenge)))
}

/// The challenge this browser was given. It is gone afterwards, whatever happens next.
async fn take(app: &App, headers: &HeaderMap, user: Option<Uuid>) -> AppResult<Vec<u8>> {
    let cookie = CookieJar::from_headers(headers).get(COOKIE).map(|c| c.value().to_string()).ok_or_else(|| bad("expired"))?;
    let row: Option<(Vec<u8>,)> = sqlx::query_as(
        "DELETE FROM passkey_challenges WHERE token_hash = $1 AND expires_at > now() AND user_id IS NOT DISTINCT FROM $2 RETURNING challenge",
    )
    .bind(token_hash(&cookie))
    .bind(user)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.ok_or_else(|| bad("expired"))?.0)
}

/// What the browser says it did, and where.
fn check_client(json: &[u8], kind: &str, challenge: &[u8], origins: &[String]) -> Option<()> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let sent = Base64UrlUnpadded::decode_vec(v.get("challenge")?.as_str()?).ok()?;
    let origin = v.get("origin")?.as_str()?;
    (v.get("type")?.as_str()? == kind && sent == challenge && origins.iter().any(|o| o == origin) && v.get("crossOrigin") != Some(&Value::Bool(true))).then_some(())
}

/// What the authenticator says: for which site, that it checked who was there, and its use counter.
fn check_authenticator<'a>(data: &'a [u8], rp: &str) -> Option<(u8, u32, &'a [u8])> {
    let (hash, rest) = data.split_at_checked(32)?;
    let (&flags, rest) = rest.split_first()?;
    let (count, rest) = rest.split_at_checked(4)?;
    if hash != Sha256::digest(rp.as_bytes()).as_slice() || flags & (PRESENT | VERIFIED) != PRESENT | VERIFIED {
        return None;
    }
    Some((flags, u32::from_be_bytes(count.try_into().ok()?), rest))
}

/// The credential's id, from the data an authenticator sends when the credential is made.
fn credential_of(flags: u8, rest: &[u8]) -> Option<&[u8]> {
    if flags & HAS_CREDENTIAL == 0 {
        return None;
    }
    // 16 bytes naming the authenticator, then the id's length
    let rest = rest.get(16..)?;
    let length = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
    rest.get(2..2 + length).filter(|id| !id.is_empty() && id.len() <= 1023)
}

fn verify(alg: i64, public_key: &[u8], authenticator: &[u8], client: &[u8], signed: &[u8]) -> bool {
    let algorithm: &'static dyn VerificationAlgorithm = match alg {
        -7 => &signature::ECDSA_P256_SHA256_ASN1,
        -8 => &signature::ED25519,
        -257 => &signature::RSA_PKCS1_2048_8192_SHA256,
        _ => return false,
    };
    let mut message = authenticator.to_vec();
    message.extend_from_slice(&Sha256::digest(client));
    UnparsedPublicKey::new(algorithm, public_key).verify(&message, signed).is_ok()
}

#[derive(Deserialize)]
pub struct Begin {
    #[serde(default)]
    password: String,
}

/// Options for making a passkey for the signed-in account.
pub async fn add_begin(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Json(r): Json<Begin>) -> AppResult<Response> {
    if !signin::switches(&app.db).await?.passkeys {
        return Err(bad("passkeys_off"));
    }
    auth::confirm(&app, &u, &headers, r.password).await?;
    let have: Vec<(Vec<u8>,)> = sqlx::query_as("SELECT credential FROM passkeys WHERE user_id = $1").bind(u.id).fetch_all(&app.db).await?;
    if have.len() as i64 >= MAX_EACH {
        return Err(bad("bad_request"));
    }
    let (cookie, challenge) = challenge(&app, Some(u.id)).await?;
    Ok((
        CookieJar::new().add(cookie),
        Json(json!({ "challenge": challenge, "rp": rp_id(&app)?, "user": Base64UrlUnpadded::encode_string(u.id.as_bytes()), "name": u.username,
                     "algorithms": ALGORITHMS, "exclude": have.iter().map(|h| Base64UrlUnpadded::encode_string(&h.0)).collect::<Vec<_>>() })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct Made {
    name: String,
    client: String,
    authenticator: String,
    public_key: String,
    alg: i64,
}

pub async fn add_finish(State(app): State<App>, Auth(u): Auth, headers: HeaderMap, Json(r): Json<Made>) -> AppResult<Json<Value>> {
    let sent = take(&app, &headers, Some(u.id)).await?;
    let (client, data, key) = (decode(&r.client)?, decode(&r.authenticator)?, decode(&r.public_key)?);
    let refused = || bad("passkey_refused");
    check_client(&client, "webauthn.create", &sent, &app.cfg.origins()).ok_or_else(refused)?;
    let (flags, count, rest) = check_authenticator(&data, &rp_id(&app)?).ok_or_else(refused)?;
    let credential = credential_of(flags, rest).ok_or_else(refused)?;
    if !ALGORITHMS.contains(&r.alg) || key.is_empty() || key.len() > 1000 {
        return Err(refused());
    }
    let name: String = r.name.trim().chars().take(100).collect();
    let done = sqlx::query(
        "INSERT INTO passkeys (id, user_id, name, credential, public_key, alg, sign_count) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (credential) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(u.id)
    .bind(if name.is_empty() { "Passkey" } else { &name })
    .bind(credential)
    .bind(&key)
    .bind(r.alg as i32)
    .bind(i64::from(count))
    .execute(&app.db)
    .await?;
    if done.rows_affected() == 0 {
        return Err(conflict("already_exists"));
    }
    crate::audit::log(&app.db, "passkey_added", &u.username, if name.is_empty() { "Passkey" } else { &name }).await;
    Ok(Json(json!({ "ok": true })))
}

/// Options for signing in. No account is named: the device offers the passkeys it has for this site.
pub async fn login_begin(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> AppResult<Response> {
    if !signin::switches(&app.db).await?.passkeys {
        return Err(bad("passkeys_off"));
    }
    let ip = throttle::ip_key("passkey", throttle::client_ip(peer, &headers, app.cfg.trust_proxy));
    app.limiter.check(&ip, throttle::TOKEN_IP)?;
    app.limiter.hit(&ip, throttle::TOKEN_IP);
    let (cookie, challenge) = challenge(&app, None).await?;
    Ok((CookieJar::new().add(cookie), Json(json!({ "challenge": challenge, "rp": rp_id(&app)? }))).into_response())
}

#[derive(Deserialize)]
pub struct Signed {
    id: String,
    client: String,
    authenticator: String,
    signature: String,
    user: String,
}

pub async fn login_finish(State(app): State<App>, headers: HeaderMap, Json(r): Json<Signed>) -> AppResult<Response> {
    if !signin::switches(&app.db).await?.passkeys {
        return Err(bad("passkeys_off"));
    }
    let sent = take(&app, &headers, None).await?;
    let (credential, client, data, signed, user) = (decode(&r.id)?, decode(&r.client)?, decode(&r.authenticator)?, decode(&r.signature)?, decode(&r.user)?);
    let refused = || unauthorized("passkey_refused");
    let (id, owner, key, alg, last): (Uuid, Uuid, Vec<u8>, i32, i64) = sqlx::query_as(
        "SELECT k.id, k.user_id, k.public_key, k.alg, k.sign_count FROM passkeys k JOIN users u ON u.id = k.user_id
         WHERE k.credential = $1 AND NOT u.disabled",
    )
    .bind(&credential)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(refused)?;
    if user != owner.as_bytes() {
        return Err(refused());
    }
    check_client(&client, "webauthn.get", &sent, &app.cfg.origins()).ok_or_else(refused)?;
    let (_, count, _) = check_authenticator(&data, &rp_id(&app)?).ok_or_else(refused)?;
    if !verify(alg.into(), &key, &data, &client, &signed) {
        crate::audit::write(&app.db, "", "sign_in_failed", "", "passkey").await;
        return Err(refused());
    }
    // a counter that goes backwards means the key was copied; many authenticators always say 0
    let count = i64::from(count);
    if (count != 0 || last != 0) && count <= last {
        tracing::warn!("a passkey's counter went backwards; refused");
        return Err(refused());
    }
    sqlx::query("UPDATE passkeys SET sign_count = $2, last_used = now() WHERE id = $1").bind(id).bind(count).execute(&app.db).await?;
    Ok((auth::start_session(&app, owner, "passkey").await?, Json(json!({ "ok": true }))).into_response())
}

pub async fn mine(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid, String, chrono::DateTime<chrono::Utc>, Option<chrono::DateTime<chrono::Utc>>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used FROM passkeys WHERE user_id = $1 ORDER BY created_at").bind(u.id).fetch_all(&app.db).await?;
    Ok(Json(rows.into_iter().map(|(id, name, created, used)| json!({ "id": id, "name": name, "created": created.timestamp_millis(), "used": used.map(|u| u.timestamp_millis()) })).collect()))
}

pub async fn remove(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let _one_at_a_time = app.setup_lock.lock().await;
    let mut tx = app.db.begin().await?;
    let done = sqlx::query("DELETE FROM passkeys WHERE id = $1 AND user_id = $2").bind(id).bind(u.id).execute(&mut *tx).await?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    signin::still_reachable(&app.db, &mut tx, u.id).await?;
    tx.commit().await?;
    crate::audit::log(&app.db, "passkey_removed", &u.username, "").await;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair},
    };

    use super::*;

    fn authenticator(rp: &str, flags: u8, count: u32) -> Vec<u8> {
        let mut d = Sha256::digest(rp.as_bytes()).to_vec();
        d.push(flags);
        d.extend(count.to_be_bytes());
        d
    }

    #[test]
    fn the_browser_must_have_done_this_here() {
        let origins = ["https://cloud.example".to_string()];
        let json = |kind: &str, challenge: &[u8], origin: &str| {
            json!({ "type": kind, "challenge": Base64UrlUnpadded::encode_string(challenge), "origin": origin }).to_string().into_bytes()
        };
        assert!(check_client(&json("webauthn.get", b"abc", "https://cloud.example"), "webauthn.get", b"abc", &origins).is_some());
        assert!(check_client(&json("webauthn.create", b"abc", "https://cloud.example"), "webauthn.get", b"abc", &origins).is_none());
        assert!(check_client(&json("webauthn.get", b"old", "https://cloud.example"), "webauthn.get", b"abc", &origins).is_none());
        assert!(check_client(&json("webauthn.get", b"abc", "https://evil.example"), "webauthn.get", b"abc", &origins).is_none());
    }

    #[test]
    fn the_person_must_have_been_verified() {
        let ok = authenticator("cloud.example", PRESENT | VERIFIED, 7);
        assert_eq!(check_authenticator(&ok, "cloud.example").map(|x| x.1), Some(7));
        assert!(check_authenticator(&authenticator("cloud.example", PRESENT, 7), "cloud.example").is_none());
        assert!(check_authenticator(&authenticator("cloud.example", VERIFIED, 7), "cloud.example").is_none());
        assert!(check_authenticator(&ok, "evil.example").is_none());
        assert!(check_authenticator(&ok[..36], "cloud.example").is_none());
    }

    #[test]
    fn signatures_are_checked() {
        let (data, client) = (authenticator("x", PRESENT | VERIFIED, 1), b"{}".to_vec());
        let mut message = data.clone();
        message.extend(Sha256::digest(&client));
        let rng = SystemRandom::new();
        let ec = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap();
        let signed = ec.sign(&rng, &message).unwrap();
        // the forms browsers hand over: SubjectPublicKeyInfo
        let spki = |prefix: &str, raw: &[u8]| [hex::decode(prefix).unwrap(), raw.to_vec()].concat();
        let key = spki("3059301306072a8648ce3d020106082a8648ce3d030107034200", ec.public_key().as_ref());
        assert!(verify(-7, &key, &data, &client, signed.as_ref()));
        assert!(!verify(-7, &key, &data, b"{ }", signed.as_ref()));
        assert!(!verify(-99, &key, &data, &client, signed.as_ref()));
        let ed = Ed25519KeyPair::generate().unwrap();
        let key = spki("302a300506032b6570032100", ed.public_key().as_ref());
        assert!(verify(-8, &key, &data, &client, ed.sign(&message).as_ref()));
    }
}
