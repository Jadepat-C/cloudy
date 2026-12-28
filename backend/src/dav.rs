//! WebDAV at /dav/, for mounting as a drive and for sync tools. Signs in with an app password only (never the account
//! password or a cookie). Everything goes through the same library and permission checks as the web app.
//!
//! `/dav/` is the person's own folder, plus "Shared with me/" when others have shared something.

use std::{
    net::SocketAddr,
    os::unix::fs::FileExt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64ct::{Base64, Encoding};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use uuid::Uuid;

use crate::{
    access::{self, DOWNLOAD, MANAGE, READ, WRITE},
    api::App,
    auth::{User, token_hash},
    error::{AppError, AppResult, bad, conflict, forbidden, not_found},
    files,
    library::{LibError, Node},
    storage::{FILES, TMP, valid_name},
    throttle,
};

const PREFIX: &str = "/dav";
const SHARED: &str = "Shared with me";
const LOCK_TIME: Duration = Duration::from_secs(3600);

/// Write locks asked for by clients (Finder and Windows won't write without them). Kept in memory.
#[derive(Default)]
pub struct Locks(Mutex<Vec<Lock>>);

#[derive(Clone)]
struct Lock {
    path: String,
    token: String,
    exclusive: bool,
    /// covers everything inside a folder too
    deep: bool,
    until: Instant,
}

impl Lock {
    fn covers(&self, path: &str) -> bool {
        self.path == path || (self.deep && access::is_under(path, &self.path))
    }
}

/// The lists of an If header, each a set of (negated, condition) that must all hold. Resource tags are skipped.
fn if_lists(headers: &HeaderMap) -> Vec<Vec<(bool, String)>> {
    let text = headers.get("if").and_then(|v| v.to_str().ok()).unwrap_or("");
    text.split('(')
        .skip(1)
        .filter_map(|part| part.split_once(')'))
        .map(|(list, _)| {
            let mut out = Vec::new();
            let mut rest = list.trim();
            while !rest.is_empty() {
                let negated = rest.starts_with("Not");
                rest = rest.trim_start_matches("Not").trim_start();
                let end = match rest.chars().next() {
                    Some('<') => '>',
                    Some('[') => ']',
                    _ => break,
                };
                let Some(i) = rest.find(end) else { break };
                out.push((negated, rest[..=i].to_string()));
                rest = rest[i + 1..].trim_start();
            }
            out
        })
        .collect()
}

impl Locks {
    fn live(&self) -> std::sync::MutexGuard<'_, Vec<Lock>> {
        let mut locks = self.0.lock().unwrap_or_else(|e| e.into_inner());
        locks.retain(|l| l.until > Instant::now());
        locks
    }

    /// For a change to `path` (and, with `tree`, everything in it): the client's conditions must hold, and it must
    /// have sent the token of every lock in the way.
    fn check(&self, path: &str, headers: &HeaderMap, etag: Option<&str>, tree: bool) -> AppResult<()> {
        let locks = self.live();
        let lists = if_lists(headers);
        let holds = |condition: &str| match condition.as_bytes()[0] {
            b'<' => locks.iter().any(|l| l.covers(path) && condition[1..condition.len() - 1] == l.token),
            _ => etag == Some(&condition[1..condition.len() - 1]),
        };
        if !lists.is_empty() && !lists.iter().any(|list| list.iter().all(|(not, c)| holds(c) != *not)) {
            return Err(AppError::Code(StatusCode::PRECONDITION_FAILED, "condition_failed"));
        }
        let sent: Vec<&str> = lists.iter().flatten().filter(|(not, _)| !not).map(|(_, c)| c.trim_matches(['<', '>'])).collect();
        let in_the_way = |l: &&Lock| l.covers(path) || (tree && access::is_under(&l.path, path));
        // of several shared locks on one thing, holding any one is enough
        let blocked = locks
            .iter()
            .filter(in_the_way)
            .any(|l| !locks.iter().any(|other| other.path == l.path && sent.contains(&other.token.as_str())));
        if blocked { Err(AppError::Code(StatusCode::LOCKED, "locked")) } else { Ok(()) }
    }

    fn take(&self, path: &str, exclusive: bool, deep: bool) -> AppResult<String> {
        let mut locks = self.live();
        let clash = locks
            .iter()
            .any(|l| (l.covers(path) || (deep && access::is_under(&l.path, path))) && (exclusive || l.exclusive));
        if clash {
            return Err(AppError::Code(StatusCode::LOCKED, "locked"));
        }
        let token = format!("opaquelocktoken:{}", Uuid::new_v4());
        locks.push(Lock { path: path.to_string(), token: token.clone(), exclusive, deep, until: Instant::now() + LOCK_TIME });
        Ok(token)
    }

    /// Extends the lock the client names, whether it sits on this item or a folder above.
    fn refresh(&self, path: &str, headers: &HeaderMap) -> AppResult<(String, bool)> {
        let lists = if_lists(headers);
        let mut locks = self.live();
        let lock = locks
            .iter_mut()
            .find(|l| l.covers(path) && lists.iter().flatten().any(|(_, c)| c.trim_matches(['<', '>']) == l.token))
            .ok_or_else(|| AppError::Code(StatusCode::PRECONDITION_FAILED, "condition_failed"))?;
        lock.until = Instant::now() + LOCK_TIME;
        Ok((lock.token.clone(), lock.exclusive))
    }

    fn release(&self, path: &str, token: &str) -> AppResult<()> {
        let mut locks = self.live();
        let before = locks.len();
        locks.retain(|l| !(l.covers(path) && token.trim().trim_matches(['<', '>']) == l.token));
        if locks.len() == before { Err(conflict("no_such_lock")) } else { Ok(()) }
    }
}

enum Target {
    /// the "Shared with me" folder itself
    SharedList,
    /// a real place; `root` = the top of what was addressed, which can't be moved or deleted here
    Real { path: String, root: bool },
}

pub async fn handle(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if parts.method == Method::OPTIONS {
        return (
            StatusCode::OK,
            [("dav", "1, 2"), ("ms-author-via", "DAV"), ("allow", "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, COPY, MOVE, PROPFIND, PROPPATCH, LOCK, UNLOCK")],
        )
            .into_response();
    }
    let user = match sign_in(&app, peer, &parts.headers).await {
        Ok(Some(u)) => u,
        Ok(None) => {
            return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"Cloudy\", charset=\"UTF-8\"")]).into_response();
        }
        Err(e) => return e.into_response(),
    };
    let path = parts.uri.path().to_string();
    match serve(&app, &user, &parts.method, &path, &parts.headers, body).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    }
}

/// None = ask for a password.
async fn sign_in(app: &App, peer: SocketAddr, headers: &HeaderMap) -> AppResult<Option<User>> {
    let Some(basic) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Basic ")) else {
        return Ok(None);
    };
    let Some((name, password)) = Base64::decode_vec(basic.trim())
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())))
    else {
        return Ok(None);
    };
    let ip = throttle::ip_key("dav", throttle::client_ip(peer, headers, app.cfg.trust_proxy));
    app.limiter.check(&ip, throttle::LOGIN_IP)?;
    let row: Option<(Uuid, Uuid, String, bool, bool)> = sqlx::query_as(
        "SELECT a.id, u.id, u.username, u.is_admin, u.totp_secret IS NOT NULL FROM app_passwords a
         JOIN users u ON u.id = a.user_id WHERE a.hash = $1 AND lower(u.username) = lower($2) AND NOT u.disabled",
    )
    .bind(token_hash(&password))
    .bind(&name)
    .fetch_optional(&app.db)
    .await?;
    let Some((password_id, id, username, is_admin, totp_on)) = row else {
        app.limiter.hit(&ip, throttle::LOGIN_IP);
        crate::audit::failed(&app.db, &name, "WebDAV app password").await;
        return Ok(None);
    };
    sqlx::query("UPDATE app_passwords SET last_used = now() WHERE id = $1 AND (last_used IS NULL OR last_used < now() - interval '1 hour')")
        .bind(password_id)
        .execute(&app.db)
        .await?;
    crate::activity::set_actor(Some(id), &username);
    Ok(Some(User { id, username, is_admin, totp_on }))
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The names below /dav in a URL path.
fn segments(url_path: &str) -> AppResult<Vec<String>> {
    let rest = url_path.strip_prefix(PREFIX).ok_or_else(forbidden)?;
    rest.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| decode(s).filter(|s| valid_name(s)).ok_or_else(|| bad("bad_name")))
        .collect()
}

/// What others shared with this person, under names that are unique.
async fn shares(app: &App, u: &User) -> AppResult<Vec<(String, Node)>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT n.id FROM grants g JOIN nodes n ON n.id = g.node_id
         WHERE n.trash_id IS NULL AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))",
    )
    .bind(u.id)
    .fetch_all(&app.db)
    .await?;
    let mut nodes = Vec::new();
    for (id,) in rows {
        let n = app.lib.by_id(id).await?;
        if !access::is_under(&n.path, &u.username) {
            nodes.push(n);
        }
    }
    // a stable order, so the same share keeps the same name
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out: Vec<(String, Node)> = Vec::new();
    for n in nodes {
        let mut name = n.name.clone();
        if out.iter().any(|(x, _)| *x == name) {
            name = format!("{} ({})", n.name, access::top_of(&n.path).replace('/', " "));
        }
        out.push((name, n));
    }
    Ok(out)
}

async fn resolve(app: &App, u: &User, segs: &[String]) -> AppResult<Target> {
    if segs.first().is_some_and(|s| s == SHARED) {
        let list = shares(app, u).await?;
        if !list.is_empty() {
            let Some(name) = segs.get(1) else { return Ok(Target::SharedList) };
            let (_, node) = list.iter().find(|(n, _)| n == name).ok_or_else(not_found)?;
            let mut path = node.path.clone();
            for s in &segs[2..] {
                path = format!("{path}/{s}");
            }
            return Ok(Target::Real { path, root: segs.len() == 2 });
        }
    }
    let mut path = u.username.clone();
    for s in segs {
        path = format!("{path}/{s}");
    }
    Ok(Target::Real { path, root: segs.is_empty() })
}

/// A real place that can be changed (not the virtual folder, not a root).
async fn changeable(app: &App, u: &User, segs: &[String]) -> AppResult<String> {
    match resolve(app, u, segs).await? {
        Target::Real { path, root: false } => Ok(path),
        _ => Err(forbidden()),
    }
}

async fn existing(app: &App, path: &str) -> AppResult<Option<Node>> {
    match app.lib.get(path).await {
        Ok(n) => Ok(Some(n)),
        Err(LibError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

async fn parent_exists(app: &App, path: &str) -> AppResult<()> {
    match existing(app, parent(path)).await? {
        Some(n) if n.is_dir => Ok(()),
        _ => Err(conflict("no_parent")),
    }
}

fn etag(n: &Node) -> String {
    format!("\"{:x}-{:x}\"", n.mtime_ns, n.size)
}

async fn serve(app: &App, u: &User, method: &Method, url_path: &str, headers: &HeaderMap, body: Body) -> AppResult<Response> {
    let segs = segments(url_path)?;
    match method.as_str() {
        "PROPFIND" => propfind(app, u, &segs, headers).await,
        "GET" | "HEAD" => {
            let Target::Real { path, .. } = resolve(app, u, &segs).await? else { return Err(forbidden()) };
            access::require(app, u, &path, DOWNLOAD).await?;
            let n = app.lib.get(&path).await?;
            if n.is_dir {
                return Ok((StatusCode::METHOD_NOT_ALLOWED, "a folder").into_response());
            }
            files::send(app, &format!("{FILES}/{}", n.path), &n.name, headers).await
        }
        "PUT" => put(app, u, &segs, headers, body).await,
        "MKCOL" => {
            let path = changeable(app, u, &segs).await?;
            access::require(app, u, &path, MANAGE).await?;
            app.dav_locks.check(&path, headers, None, false)?;
            if existing(app, &path).await?.is_some() {
                return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response());
            }
            if futures::StreamExt::next(&mut body.into_data_stream()).await.is_some() {
                return Ok(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
            }
            parent_exists(app, &path).await?;
            app.lib.mkdir(&path).await?;
            Ok(StatusCode::CREATED.into_response())
        }
        "DELETE" => {
            let path = changeable(app, u, &segs).await?;
            access::require(app, u, &path, MANAGE).await?;
            app.dav_locks.check(&path, headers, existing(app, &path).await?.map(|n| etag(&n)).as_deref(), true)?;
            app.lib.trash(&path).await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        "MOVE" | "COPY" => transfer(app, u, &segs, headers, method.as_str() == "MOVE").await,
        "LOCK" => {
            let path = changeable(app, u, &segs).await?;
            access::require(app, u, &path, access::saving(app, &path).await).await?;
            let asked = axum::body::to_bytes(body, 64 * 1024).await.map_err(|_| bad("bad_request"))?;
            let mut status = StatusCode::OK;
            // no body: keep the lock the client already has
            let (token, exclusive) = if asked.is_empty() {
                app.dav_locks.refresh(&path, headers)?
            } else {
                let exclusive = !String::from_utf8_lossy(&asked).contains("shared");
                let deep = headers.get("depth").is_none_or(|v| v != "0");
                let found = existing(app, &path).await?;
                // locking a name that isn't there yet creates an empty file
                if found.is_none() {
                    parent_exists(app, &path).await?;
                }
                let token = app.dav_locks.take(&path, exclusive, deep)?;
                if found.is_none() {
                    let tmp = Uuid::new_v4().to_string();
                    app.lib.root.create_new(&format!("{TMP}/{tmp}"))?;
                    app.lib.commit(&tmp, &path, None).await?;
                    status = StatusCode::CREATED;
                }
                (token, exclusive)
            };
            let scope = if exclusive { "exclusive" } else { "shared" };
            let xml = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:prop xmlns:D=\"DAV:\"><D:lockdiscovery><D:activelock>\
                 <D:locktype><D:write/></D:locktype><D:lockscope><D:{scope}/></D:lockscope><D:depth>infinity</D:depth>\
                 <D:timeout>Second-{}</D:timeout><D:locktoken><D:href>{token}</D:href></D:locktoken>\
                 </D:activelock></D:lockdiscovery></D:prop>",
                LOCK_TIME.as_secs()
            );
            Ok((status, [(header::CONTENT_TYPE.as_str(), "application/xml; charset=utf-8".to_string()), ("lock-token", format!("<{token}>"))], xml).into_response())
        }
        "UNLOCK" => {
            let path = changeable(app, u, &segs).await?;
            access::require(app, u, &path, WRITE).await?;
            app.dav_locks.release(&path, headers.get("lock-token").and_then(|v| v.to_str().ok()).unwrap_or(""))?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        // Windows and Finder set timestamps and attributes this way; accepted and not kept
        "PROPPATCH" => {
            let Target::Real { path, .. } = resolve(app, u, &segs).await? else { return Err(forbidden()) };
            access::require(app, u, &path, WRITE).await?;
            let n = app.lib.get(&path).await?;
            app.dav_locks.check(&path, headers, Some(&etag(&n)), false)?;
            let xml = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{}</D:href>\
                 <D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>",
                escape(url_path)
            );
            Ok((StatusCode::MULTI_STATUS, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response())
        }
        _ => Ok(StatusCode::METHOD_NOT_ALLOWED.into_response()),
    }
}

async fn put(app: &App, u: &User, segs: &[String], headers: &HeaderMap, body: Body) -> AppResult<Response> {
    let path = changeable(app, u, segs).await?;
    access::require(app, u, &path, access::saving(app, &path).await).await?;
    parent_exists(app, &path).await?;
    let old = existing(app, &path).await?;
    app.dav_locks.check(&path, headers, old.as_ref().map(etag).as_deref(), false)?;
    if old.as_ref().is_some_and(|n| n.is_dir) {
        return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    let text = |name: header::HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let changed_since = text(header::IF_MATCH).is_some_and(|m| m != "*" && old.as_ref().is_none_or(|n| etag(n) != m));
    let already_there = text(header::IF_NONE_MATCH) == Some("*") && old.is_some();
    if changed_since || already_there {
        return Ok(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let length: Option<u64> = text(header::CONTENT_LENGTH).and_then(|v| v.parse().ok());
    access::fits(app, &path, length.unwrap_or(0), None).await?;
    let id = Uuid::new_v4().to_string();
    let tmp = format!("{TMP}/{id}");
    let file = Arc::new(app.lib.root.create_new(&tmp)?);
    // the room left, for clients that don't say how much they send
    let limit = access::room(app, &path, None).await?.unwrap_or(u64::MAX).min(app.free_space()?);
    let written: AppResult<()> = async {
        let mut stream = body.into_data_stream();
        let mut offset = 0u64;
        loop {
            let chunk = tokio::time::timeout(Duration::from_secs(60), stream.next()).await.map_err(|_| bad("upload_interrupted"))?;
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|_| bad("upload_interrupted"))?;
            let len = chunk.len() as u64;
            if offset + len > limit {
                return Err(AppError::Code(StatusCode::INSUFFICIENT_STORAGE, "storage_full"));
            }
            let f = file.clone();
            tokio::task::spawn_blocking(move || f.write_all_at(&chunk, offset)).await.map_err(anyhow::Error::from)??;
            offset += len;
        }
        if length.is_some_and(|l| l != offset) {
            return Err(bad("upload_interrupted"));
        }
        Ok(())
    }
    .await;
    // the modification time sync tools send along (the Nextcloud convention)
    let mtime = headers.get("x-oc-mtime").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
    let result = match written {
        Ok(()) => app.lib.commit(&id, &path, mtime.map(|s| s.saturating_mul(1000))).await.map_err(AppError::from),
        Err(e) => Err(e),
    };
    if result.is_err() {
        let _ = app.lib.root.remove_file(&tmp);
    }
    let node = result?;
    let mut response = (if old.is_some() { StatusCode::NO_CONTENT } else { StatusCode::CREATED }, [(header::ETAG, etag(&node))]).into_response();
    if mtime.is_some() {
        response.headers_mut().insert("x-oc-mtime", axum::http::HeaderValue::from_static("accepted"));
    }
    Ok(response)
}

/// MOVE and COPY.
async fn transfer(app: &App, u: &User, segs: &[String], headers: &HeaderMap, is_move: bool) -> AppResult<Response> {
    let dest = headers.get("destination").and_then(|v| v.to_str().ok()).ok_or_else(|| bad("no_destination"))?;
    // a full URL or a path
    let dest_path = match dest.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("/", |i| &rest[i..]),
        None => dest,
    };
    let to = changeable(app, u, &segments(dest_path)?).await?;
    let from = match resolve(app, u, segs).await? {
        Target::Real { path, root } if !(root && is_move) => path,
        _ => return Err(forbidden()),
    };
    access::require(app, u, &from, if is_move { MANAGE } else { DOWNLOAD }).await?;
    // copying onto a file changes it; anything else adds, moves or replaces whole things
    let over_file = !is_move && app.lib.get(&to).await.is_ok_and(|n| !n.is_dir) && app.lib.get(&from).await.is_ok_and(|n| !n.is_dir);
    access::require(app, u, &to, if over_file { WRITE } else { MANAGE }).await?;
    // the If header speaks about the source for a move, and only tokens matter for the destination
    if is_move {
        let tag = etag(&app.lib.get(&from).await?);
        app.dav_locks.check(&from, headers, Some(&tag), true)?;
    }
    app.dav_locks.check(&to, headers, None, true).or_else(|e| match e {
        AppError::Code(StatusCode::PRECONDITION_FAILED, _) => Ok(()),
        e => Err(e),
    })?;
    // refused before anything is moved aside to make room
    if crate::private::is_private(&from) || crate::private::is_private(&to) {
        return Err(LibError::Private.into());
    }
    let source = app.lib.get(&from).await?;
    if from == to || access::is_under(&to, &from) || access::is_under(&from, &to) {
        return Err(forbidden());
    }
    parent_exists(app, &to).await?;
    let target = existing(app, &to).await?;
    let overwrite = headers.get("overwrite").and_then(|v| v.to_str().ok()) != Some("F");
    if target.is_some() && !overwrite {
        return Ok(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let status = if target.is_some() { StatusCode::NO_CONTENT } else { StatusCode::CREATED };
    let other_owner = access::top_of(&from) != access::top_of(&to);
    if !is_move || other_owner {
        access::require(app, u, &from, DOWNLOAD).await?;
        let size = source.size + app.lib.descendants(&from).await?.iter().map(|c| c.size).sum::<i64>();
        access::fits(app, &to, size as u64, None).await?;
    }
    // A program's temporary file has no past and nobody locked it: it may be moved over another file even inside a
    // locked folder, which is how saving through WebDAV works.
    let saving = is_move && !other_owner && !source.is_dir && target.as_ref().is_some_and(|t| !t.is_dir) && app.lib.versions(source.id).await?.is_empty()
        && !app.lib.locked_itself(source.id).await?;
    if is_move && !saving && app.lib.held(&from).await? {
        return Err(AppError::from(crate::library::LibError::Locked));
    }
    match target {
        // how many programs save: write a temporary file, move it over the original. The original keeps its
        // identity (shares, history) and gets the new content as its next version.
        Some(t) if !t.is_dir && !source.is_dir => {
            copy_one(app, &source, &to).await?;
            if is_move {
                // a program's temporary file has no past and can simply go. Anything with history, or belonging to
                // someone else, stays recoverable in the trash.
                let disposable = !other_owner && app.lib.versions(source.id).await?.is_empty();
                let id = if saving { app.lib.trash_temporary(&from).await? } else { app.lib.trash(&from).await? };
                if disposable {
                    app.lib.purge(id).await?;
                }
            }
        }
        other => {
            if other.is_some() {
                app.lib.trash(&to).await?;
            }
            if is_move && other_owner {
                access::move_out(app, u, &from, &to).await?;
            } else if is_move {
                app.lib.rename(&from, &to).await?;
            } else if source.is_dir {
                app.lib.mkdir(&to).await?;
                for n in app.lib.descendants(&from).await? {
                    let at = format!("{to}{}", &n.path[from.len()..]);
                    if n.is_dir {
                        app.lib.mkdir(&at).await?;
                    } else {
                        copy_one(app, &n, &at).await?;
                    }
                }
            } else {
                copy_one(app, &source, &to).await?;
            }
        }
    }
    Ok(status.into_response())
}

/// Copies a file's content (a reflink where possible), keeping its modification time.
async fn copy_one(app: &App, from: &Node, to: &str) -> AppResult<()> {
    // an encrypted file would pass the check on writing, so copies are refused here
    if crate::private::is_private(&from.path) || crate::private::is_private(to) {
        return Err(LibError::Private.into());
    }
    let id = Uuid::new_v4().to_string();
    let (root, source, tmp) = (app.lib.root.clone(), format!("{FILES}/{}", from.path), format!("{TMP}/{id}"));
    tokio::task::spawn_blocking(move || root.copy_file(&source, &tmp)).await.map_err(anyhow::Error::from)??;
    app.lib.commit(&id, to, Some(from.mtime_ns / 1_000_000)).await?;
    Ok(())
}

fn escape(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

struct Entry {
    href: Vec<String>,
    name: String,
    is_dir: bool,
    size: i64,
    mtime_ns: i64,
}

fn entry(href: Vec<String>, name: &str, n: Option<&Node>) -> Entry {
    Entry {
        href,
        name: name.to_string(),
        is_dir: n.is_none_or(|n| n.is_dir),
        size: n.map_or(0, |n| n.size),
        mtime_ns: n.map_or(0, |n| n.mtime_ns),
    }
}

fn xml_for(e: &Entry, room: Option<u64>) -> String {
    let mut href = String::from(PREFIX);
    for s in &e.href {
        href.push('/');
        href.push_str(&encode(s));
    }
    if e.is_dir {
        href.push('/');
    }
    let date = DateTime::<Utc>::from_timestamp_nanos(e.mtime_ns).format("%a, %d %b %Y %H:%M:%S GMT");
    let kind = if e.is_dir {
        let room = room.map(|r| format!("<D:quota-available-bytes>{r}</D:quota-available-bytes>")).unwrap_or_default();
        format!("<D:resourcetype><D:collection/></D:resourcetype>{room}")
    } else {
        format!(
            "<D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getcontenttype>{}</D:getcontenttype><D:getetag>\"{:x}-{:x}\"</D:getetag>",
            e.size,
            mime_guess::from_path(&e.name).first_or_octet_stream(),
            e.mtime_ns,
            e.size
        )
    };
    format!(
        "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>{kind}\
         <D:getlastmodified>{date}</D:getlastmodified><D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope>\
         <D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock></D:prop><D:status>HTTP/1.1 200 OK</D:status>\
         </D:propstat></D:response>",
        escape(&e.name)
    )
}

async fn propfind(app: &App, u: &User, segs: &[String], headers: &HeaderMap) -> AppResult<Response> {
    let depth = headers.get("depth").and_then(|v| v.to_str().ok()).unwrap_or("infinity");
    if depth != "0" && depth != "1" {
        let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:error xmlns:D=\"DAV:\"><D:propfind-finite-depth/></D:error>";
        return Ok((StatusCode::FORBIDDEN, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response());
    }
    let children = depth == "1";
    let own_name = segs.last().map_or("", String::as_str);
    let below = |name: &str| segs.iter().cloned().chain([name.to_string()]).collect::<Vec<_>>();
    let mut entries = Vec::new();
    let mut room = None;
    match resolve(app, u, segs).await? {
        Target::SharedList => {
            entries.push(entry(segs.to_vec(), SHARED, None));
            if children {
                for (name, n) in shares(app, u).await? {
                    entries.push(entry(below(&name), &name, Some(&n)));
                }
            }
        }
        Target::Real { path, .. } => {
            access::require(app, u, &path, READ).await?;
            let node = app.lib.get(&path).await?;
            entries.push(entry(segs.to_vec(), own_name, Some(&node)));
            if node.is_dir {
                room = access::room(app, &path, None).await?.or_else(|| app.free_space().ok());
                if children {
                    for n in app.lib.list(&path).await? {
                        entries.push(entry(below(&n.name), &n.name, Some(&n)));
                    }
                    if segs.is_empty() && !shares(app, u).await?.is_empty() {
                        entries.retain(|e| e.name != SHARED);
                        entries.push(entry(below(SHARED), SHARED, None));
                    }
                }
            }
        }
    }
    let body: String = entries.iter().map(|e| xml_for(e, room)).collect();
    let xml = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">{body}</D:multistatus>");
    Ok((StatusCode::MULTI_STATUS, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response())
}
