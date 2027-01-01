//! The server's side of previews and search: decides what needs doing, hands one file at a time to the worker, keeps
//! what comes back, and serves it to people who may see the file.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64ct::{Base64, Encoding};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::{
    access::{self, READ},
    api::App,
    auth::{Auth, User},
    error::{AppResult, not_found},
    files, kinds,
    library::Node,
    office,
    storage::{FILES, TMP},
    text,
    worker::{Job, Made},
};

/// Files currently offered to the worker: one-time token to path on disk.
pub type Offered = Mutex<HashMap<String, (String, String)>>;

const TRIES: i16 = 3;
/// What a thumbnail or preview may weigh, and a whole answer.
const MAX_ANSWER: usize = 16 << 20;
/// Larger documents are not drawn.
const MAX_OFFICE: i64 = 50 << 20;

fn cache_file(app: &App, node: Uuid, what: &str) -> PathBuf {
    let id = node.simple().to_string();
    // ids made at the same time start alike, so file them by how they end
    app.cfg.cache_dir().join(&id[id.len() - 2..]).join(format!("{id}.{what}.webp"))
}

/// Notes every file that is new or has changed since something was last made from it.
async fn catch_up(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO derived (node_id, mtime_ns, size, thumb, text_state, slow)
         SELECT n.id, n.mtime_ns, n.size,
                CASE WHEN lower(substring(n.name from '\\.([^.]*)$')) = ANY($1) THEN 0 ELSE 2 END,
                CASE WHEN lower(substring(n.name from '\\.([^.]*)$')) = ANY($2) THEN 0 ELSE 2 END,
                COALESCE(lower(substring(n.name from '\\.([^.]*)$')) = ANY($3), false)
         FROM nodes n LEFT JOIN derived d ON d.node_id = n.id
         WHERE NOT n.is_dir AND n.trash_id IS NULL AND split_part(n.path, '/', 2) <> 'Private.encrypted' AND (d.node_id IS NULL OR d.mtime_ns <> n.mtime_ns OR d.size <> n.size)
         ON CONFLICT (node_id) DO UPDATE SET mtime_ns = excluded.mtime_ns, size = excluded.size, thumb = excluded.thumb,
            text_state = excluded.text_state, slow = excluded.slow, thumb_tries = 0, text_tries = 0, body = NULL, ocr = false, taken = NULL,
            width = NULL, height = NULL",
    )
    .bind(kinds::with_thumbnail(app.office.is_some()))
    .bind(kinds::with_text())
    .bind(kinds::IMAGE)
    .execute(&app.db)
    .await?;
    // documents seen before there was a document server to draw them: never tried, so try now
    if app.office.is_some() {
        sqlx::query(
            "UPDATE derived d SET thumb = 0 FROM nodes n
             WHERE n.id = d.node_id AND d.thumb = 2 AND d.thumb_tries = 0 AND n.trash_id IS NULL AND split_part(n.path, '/', 2) <> 'Private.encrypted'
               AND lower(substring(n.name from '\\.([^.]*)$')) = ANY($1)",
        )
        .bind(kinds::OFFICE)
        .execute(&app.db)
        .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Next {
    node_id: Uuid,
    path: String,
    name: String,
    mtime_ns: i64,
    size: i64,
    tries: i16,
}

/// The next thing to do: thumbnails, then the text of documents, then reading photos (slow, and least often wanted).
/// Within each, what someone is looking at first, then the newest.
async fn next(app: &App, quiet: i64, not_now: &[&str]) -> sqlx::Result<Option<(Next, &'static str)>> {
    for (what, state, tries, order) in [("thumb", "thumb", "thumb_tries", ""), ("text", "text_state", "text_tries", "d.slow, ")] {
        // the order matches the queue's index, so a long queue costs no more than a short one
        let sql = format!(
            "SELECT d.node_id, n.path, n.name, d.mtime_ns, d.size, d.{tries} AS tries FROM derived d CROSS JOIN LATERAL
                (SELECT path, name FROM nodes WHERE id = d.node_id AND trash_id IS NULL AND mtime_ns = d.mtime_ns AND size = d.size
                    AND NOT COALESCE(lower(substring(name from '\\.([^.]*)$')), '') = ANY($2) OFFSET 0) n
             WHERE d.{state} = 0 AND d.mtime_ns <= $1
             ORDER BY {order}d.wanted DESC NULLS LAST, d.mtime_ns DESC LIMIT 1"
        );
        if let Some(n) = sqlx::query_as::<_, Next>(sqlx::AssertSqlSafe(sql)).bind(quiet).bind(if what == "thumb" { not_now } else { &[] }).fetch_optional(&app.db).await? {
            return Ok(Some((n, what)));
        }
    }
    Ok(None)
}

enum Failed {
    /// the worker can't be reached: not this file's fault
    Away(reqwest::Error),
    File(String),
}

async fn ask(app: &App, client: &reqwest::Client, worker: &str, rel: String, name: &str, what: &str) -> Result<Made, Failed> {
    let token = crate::crypto::new_key();
    let offered = (rel, name.to_string());
    app.offered.lock().unwrap_or_else(|e| e.into_inner()).insert(token.clone(), offered);
    let job = Job {
        url: format!("{}/worker/file/{token}", app.cfg.worker_cloudy_url.trim_end_matches('/')),
        ext: kinds::extension(name),
        what: what.to_string(),
        languages: app.cfg.ocr_languages.clone(),
    };
    let answer = async {
        let mut response = client.post(format!("{}/job", worker.trim_end_matches('/'))).json(&job).send().await.map_err(Failed::Away)?;
        let status = response.status();
        // the worker is the part that may have been broken into: take only so much from it
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| Failed::File(e.to_string()))? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_ANSWER {
                return Err(Failed::File("the answer was too large".into()));
            }
        }
        if !status.is_success() {
            return Err(Failed::File(String::from_utf8_lossy(&body).chars().take(300).collect()));
        }
        serde_json::from_slice::<Made>(&body).map_err(|e| Failed::File(e.to_string()))
    }
    .await;
    app.offered.lock().unwrap_or_else(|e| e.into_inner()).remove(&token);
    answer
}

async fn keep(app: &App, n: &Next, what: &str, made: Made) -> anyhow::Result<()> {
    // changed while it was being worked on: what was made belongs to the old content
    let same: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE id = $1 AND mtime_ns = $2 AND size = $3")
        .bind(n.node_id)
        .bind(n.mtime_ns)
        .bind(n.size)
        .fetch_optional(&app.db)
        .await?;
    if same.is_none() {
        return Ok(());
    }
    if what == "thumb" {
        for (kind, data) in [("thumb", &made.thumb), ("preview", &made.preview)] {
            let data = data.as_deref().ok_or_else(|| anyhow::anyhow!("no picture came back"))?;
            let bytes = Base64::decode_vec(data).map_err(|_| anyhow::anyhow!("not base64"))?;
            anyhow::ensure!(bytes.len() > 12 && &bytes[8..12] == b"WEBP", "not a WebP picture");
            let to = cache_file(app, n.node_id, kind);
            tokio::fs::create_dir_all(to.parent().unwrap_or(&app.cfg.data_dir)).await?;
            let tmp = to.with_extension("tmp");
            tokio::fs::write(&tmp, bytes).await?;
            tokio::fs::rename(&tmp, &to).await?;
        }
        let taken = made.taken.as_deref().and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y:%m:%d %H:%M:%S").ok());
        sqlx::query("UPDATE derived SET thumb = 1, taken = $2, width = $3, height = $4 WHERE node_id = $1")
            .bind(n.node_id)
            .bind(taken)
            .bind(made.width)
            .bind(made.height)
            .execute(&app.db)
            .await?;
    } else {
        // cleaned here too: the database refuses a NUL, and nothing longer than agreed gets in
        let body: String = text::normalize(made.text.as_deref().unwrap_or_default()).chars().take(crate::worker::MAX_TEXT).collect();
        sqlx::query("UPDATE derived SET text_state = 1, body = $2, ocr = $3 WHERE node_id = $1")
            .bind(n.node_id)
            .bind(Some(body).filter(|b| !b.is_empty()))
            .bind(made.ocr)
            .execute(&app.db)
            .await?;
    }
    Ok(())
}

/// Does one piece of work. False = there was nothing to do.
async fn step(app: &App, client: &reqwest::Client, worker: &str, office_away: &mut Option<Instant>) -> anyhow::Result<bool> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let quiet = now.saturating_sub(Duration::from_secs(app.cfg.index_quiet)).as_nanos() as i64;
    // while the document server is away, its files wait and everything else carries on
    let not_now = if office_away.is_some_and(|since| since.elapsed() < Duration::from_secs(app.cfg.index_every.max(60))) { kinds::OFFICE } else { &[] };
    let Some((n, what)) = next(app, quiet, not_now).await? else { return Ok(false) };
    let (state, tries) = if what == "thumb" { ("thumb", "thumb_tries") } else { ("text_state", "text_tries") };
    let mark = async |set: String| {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE derived SET {set} WHERE node_id = $1"))).bind(n.node_id).execute(&app.db).await
    };
    if n.tries >= TRIES {
        mark(format!("{state} = 2")).await?;
        return Ok(true);
    }
    let drawn = what == "thumb" && kinds::kind(&kinds::extension(&n.name)) == Some(kinds::Kind::Office);
    if drawn {
        if app.office.is_none() {
            // never tried, so that it is once there is a document server
            mark("thumb = 2, thumb_tries = 0".into()).await?;
            return Ok(true);
        }
        if n.size > MAX_OFFICE {
            mark("thumb = 2, thumb_tries = 1".into()).await?;
            return Ok(true);
        }
    }
    // counted before starting, so a file that takes the worker down is not tried for ever
    mark(format!("{tries} = {tries} + 1")).await?;
    // a file we can't read ourselves would look like a server that can't fetch, and hold up all the others
    if drawn && let Err(e) = app.lib.root.open_read(&format!("{FILES}/{}", n.path)) {
        tracing::warn!(file = %n.path, error = %e, "couldn't work on a file");
        return Ok(true);
    }
    let made = match app.office.as_ref().filter(|_| drawn) {
        None => ask(app, client, worker, format!("{FILES}/{}", n.path), &n.name, what).await,
        // the document server draws the page; the worker makes it into thumbnails like any picture
        Some(server) => match office::first_page(server, n.node_id, n.mtime_ns, n.size, &n.name).await {
            office::Picture::Away(why) => {
                mark(format!("{tries} = {tries} - 1")).await?;
                *office_away = Some(Instant::now());
                tracing::warn!(why, "the document server can't draw thumbnails just now");
                return Ok(true);
            }
            office::Picture::Refused(why) => Err(Failed::File(why)),
            office::Picture::Made(png) => {
                let page = format!("{TMP}/{}", Uuid::new_v4());
                let mut file = tokio::fs::File::from_std(app.lib.root.create_new(&page)?);
                file.write_all(&png).await?;
                file.flush().await?;
                let made = ask(app, client, worker, page.clone(), "page.png", what).await;
                let _ = app.lib.root.remove_file(&page);
                made
            }
        },
    };
    match made {
        Ok(made) => {
            if let Err(e) = keep(app, &n, what, made).await {
                tracing::warn!(file = %n.path, error = %e, "couldn't keep what the worker made");
            }
        }
        Err(Failed::Away(e)) => {
            mark(format!("{tries} = {tries} - 1")).await?;
            return Err(anyhow::Error::new(e.without_url()).context("the worker can't be reached"));
        }
        Err(Failed::File(why)) => tracing::warn!(file = %n.path, what, why, "couldn't work on a file"),
    }
    Ok(true)
}

/// The background job: one file at a time, with a breath between, so browsing stays quick.
pub async fn run(app: App) {
    let Some(worker) = app.cfg.worker_url.clone().filter(|w| !w.is_empty()) else { return };
    let client = reqwest::Client::builder().timeout(Duration::from_secs(1200)).redirect(reqwest::redirect::Policy::none()).build();
    let Ok(client) = client else { return };
    let mut idle = 0u32;
    let mut office_away = None;
    loop {
        // looking for new files costs a pass over them all, so not after every job
        let result = async {
            if idle.is_multiple_of(50) {
                catch_up(&app).await?;
            }
            step(&app, &client, &worker, &mut office_away).await
        }
        .await;
        match result {
            Ok(true) => {
                idle = idle.wrapping_add(1);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok(false) => {
                idle = 0;
                tokio::time::sleep(Duration::from_secs(app.cfg.index_every)).await;
            }
            Err(e) => {
                tracing::warn!("{e:#}");
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    }
}

/// Removes cached pictures of files that no longer exist.
pub async fn clean_cache(app: &App) -> anyhow::Result<()> {
    let rows: Vec<(Uuid, i16, i64)> = sqlx::query_as("SELECT node_id, thumb, mtime_ns FROM derived").fetch_all(&app.db).await?;
    let known: HashMap<String, (bool, i64)> = rows.into_iter().map(|(id, thumb, mtime)| (id.simple().to_string(), (thumb == 1, mtime))).collect();
    let dir = app.cfg.cache_dir();
    tokio::task::spawn_blocking(move || {
        for sub in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                if !still_wanted(&file.file_name().to_string_lossy(), &known) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    })
    .await?;
    Ok(())
}

/// `known` says of each file whether it has a thumbnail, and when it was last changed.
/// Thumbnails are `<id>.<size>.webp`; converted videos are `<id>.<changed>.mp4`, or `.tmp` while being made.
fn still_wanted(name: &str, known: &HashMap<String, (bool, i64)>) -> bool {
    let mut parts = name.split('.');
    let (id, middle, ext) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    known.get(id).is_some_and(|&(thumb, changed)| if ext == "webp" { thumb } else { middle.parse() == Ok(changed) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outdated_copies_are_not_kept() {
        let known = HashMap::from([("a".to_string(), (true, 5)), ("b".to_string(), (false, 7))]);
        assert!(still_wanted("a.thumb.webp", &known) && still_wanted("a.5.mp4", &known) && still_wanted("b.7.tmp", &known));
        assert!(!still_wanted("a.4.mp4", &known) && !still_wanted("b.thumb.webp", &known) && !still_wanted("c.5.mp4", &known));
    }
}

/// The worker's way to the one file it has been asked about.
pub async fn file(State(app): State<App>, Path(token): Path<String>, headers: HeaderMap) -> AppResult<Response> {
    let offered = app.offered.lock().unwrap_or_else(|e| e.into_inner()).get(&token).cloned();
    let (path, name) = offered.ok_or_else(not_found)?;
    files::send(&app, &path, &name, &headers).await
}

#[derive(Deserialize)]
pub struct Size {
    #[serde(default)]
    size: String,
}

/// A thumbnail or larger preview. Seeing the file in the list is enough: these are reduced copies, never the original.
pub async fn thumb(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Query(q): Query<Size>) -> AppResult<Response> {
    access::node(&app, &u, node, READ).await?;
    picture(&app, node, &q.size).await
}

/// The stored thumbnail ("preview" = the larger one), for someone already allowed to see the file.
pub async fn picture(app: &App, node: Uuid, size: &str) -> AppResult<Response> {
    let ready: Option<(i16,)> = sqlx::query_as(
        "SELECT d.thumb FROM derived d JOIN nodes n ON n.id = d.node_id WHERE d.node_id = $1 AND d.mtime_ns = n.mtime_ns AND d.size = n.size",
    )
    .bind(node)
    .fetch_optional(&app.db)
    .await?;
    match ready {
        Some((1,)) => {}
        Some((0,)) => {
            sqlx::query("UPDATE derived SET wanted = now() WHERE node_id = $1").bind(node).execute(&app.db).await?;
            return Err(not_found());
        }
        _ => return Err(not_found()),
    }
    let what = if size == "preview" { "preview" } else { "thumb" };
    let bytes = tokio::fs::read(cache_file(app, node, what)).await.map_err(|_| not_found())?;
    Ok(([(header::CONTENT_TYPE, "image/webp"), (header::CACHE_CONTROL, "private, max-age=86400")], bytes).into_response())
}

/// Which of these have a thumbnail.
pub async fn with_thumbnail(app: &App, ids: &[Uuid]) -> sqlx::Result<HashSet<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as("SELECT node_id FROM derived WHERE thumb = 1 AND node_id = ANY($1)").bind(ids).fetch_all(&app.db).await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// The folders a person can see into: their own and everything shared with them. Narrowing happens in the query, so
/// that other people's files never crowd out one's own results.
async fn readable(app: &App, u: &User) -> sqlx::Result<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT n.path FROM grants g JOIN nodes n ON n.id = g.node_id
         WHERE n.trash_id IS NULL AND 'read' = ANY(g.perms)
           AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))",
    )
    .bind(u.id)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).chain([u.username.clone()]).collect())
}

/// SQL for "this node is in one of the folders in $1", leaving out the top folders themselves.
const VISIBLE: &str = "n.trash_id IS NULL AND strpos(n.path, '/') > 0 AND split_part(n.path, '/', 2) <> 'Private.encrypted'
    AND EXISTS (SELECT 1 FROM unnest($1::text[]) AS r(p) WHERE n.path = r.p OR starts_with(n.path, r.p || '/'))";

#[derive(sqlx::FromRow)]
struct Found {
    #[sqlx(flatten)]
    node: Node,
    thumb: bool,
    body: Option<String>,
}

async fn show(app: &App, u: &User, n: &Node, thumb: bool) -> AppResult<Option<Value>> {
    let may = access::access(app, u, &n.path).await?;
    Ok(access::locate(app, u, n).await?.map(|(root, path)| {
        json!({ "download": may & access::DOWNLOAD != 0, "id": n.id, "name": n.name, "is_dir": n.is_dir, "size": n.size, "modified": n.mtime_ns / 1_000_000,
                "root": root, "path": path, "thumb": thumb })
    }))
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

/// By name and by content.
pub async fn search(State(app): State<App>, Auth(u): Auth, Query(s): Query<Search>) -> AppResult<Json<Value>> {
    let typed: String = s.q.trim().chars().take(200).collect();
    let query = text::normalize(&typed);
    if query.is_empty() {
        return Ok(Json(json!([])));
    }
    let readings = text::ocr_readings(&query);
    // names are kept as they are on disk, so they are matched both as typed and cleaned up
    let names = vec![text::contains(&typed), text::contains(&query)];
    let loose: Vec<String> = readings.iter().map(|r| text::contains(r)).collect();
    let sql = format!(
        "SELECT n.id, n.path, n.parent, n.name, n.is_dir, n.size, n.ino, n.mtime_ns, n.btime_ns,
                COALESCE(d.thumb = 1, false) AS thumb, d.body
         FROM nodes n LEFT JOIN derived d ON d.node_id = n.id AND d.mtime_ns = n.mtime_ns AND d.size = n.size
         WHERE {VISIBLE} AND (n.name ILIKE ANY($2) OR d.body ILIKE $3 OR (d.ocr AND d.body ILIKE ANY($4)))
         ORDER BY (n.name ILIKE ANY($2)) DESC, n.mtime_ns DESC LIMIT 100"
    );
    let rows: Vec<Found> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(readable(&app, &u).await?)
        .bind(&names)
        .bind(text::contains(&query))
        .bind(&loose)
        .fetch_all(&app.db)
        .await?;
    let mut out = Vec::new();
    for f in rows {
        if let Some(mut v) = show(&app, &u, &f.node, f.thumb).await? {
            v["snippet"] = f.body.as_deref().and_then(|b| text::snippet(b, &readings)).into();
            out.push(v);
        }
    }
    Ok(Json(Value::Array(out)))
}

#[derive(Deserialize)]
pub struct Page {
    #[serde(default)]
    offset: i64,
}

/// Pictures and videos, newest first by when they were taken.
pub async fn photos(State(app): State<App>, Auth(u): Auth, Query(p): Query<Page>) -> AppResult<Json<Value>> {
    gallery(&app, &u, "Photos", kinds::pictures(), p.offset).await
}

pub async fn videos(State(app): State<App>, Auth(u): Auth, Query(p): Query<Page>) -> AppResult<Json<Value>> {
    gallery(&app, &u, "Videos", kinds::videos(), p.offset).await
}

/// What a gallery shows: files of its kinds in the person's own folder of that name, not the rest of their files.
/// One without a thumbnail yet is listed too, so that a new upload doesn't seem lost.
async fn gallery(app: &App, u: &User, folder: &str, extensions: Vec<String>, offset: i64) -> AppResult<Json<Value>> {
    let sql = format!(
        "SELECT n.id, n.path, n.parent, n.name, n.is_dir, n.size, n.ino, n.mtime_ns, n.btime_ns,
                COALESCE(d.thumb = 1, false) AS thumb, NULL::text AS body
         FROM nodes n LEFT JOIN derived d ON d.node_id = n.id
         WHERE {VISIBLE} AND NOT n.is_dir AND lower(substring(n.name from '\\.([^.]*)$')) = ANY($2)
         ORDER BY COALESCE(d.taken, to_timestamp(n.mtime_ns / 1000000000) AT TIME ZONE 'UTC') DESC, n.id LIMIT 120 OFFSET $3"
    );
    let rows: Vec<Found> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(vec![format!("{}/{folder}", u.username)])
        .bind(extensions)
        .bind(offset.max(0))
        .fetch_all(&app.db)
        .await?;
    let mut out = Vec::new();
    for f in rows {
        if let Some(v) = show(app, u, &f.node, f.thumb).await? {
            out.push(v);
        }
    }
    Ok(Json(Value::Array(out)))
}

/// Videos being converted now (false) or that could not be (true).
pub type Converting = Mutex<HashMap<Uuid, bool>>;

/// The converted copy of this video, as it is now.
fn converted(app: &App, n: &Node) -> PathBuf {
    cache_file(app, n.id, "thumb").with_file_name(format!("{}.{}.mp4", n.id.simple(), n.mtime_ns))
}

async fn video_node(app: &App, u: &User, node: Uuid) -> AppResult<Node> {
    // the converted copy is the whole film, so it takes the same right as the original
    let n = access::node(app, u, node, access::DOWNLOAD).await?;
    if !app.cfg.video_convert || kinds::kind(&kinds::extension(&n.name)) != Some(kinds::Kind::Video) {
        return Err(not_found());
    }
    Ok(n)
}

/// The converted video, or how far along it is.
pub async fn video(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, request: Request) -> AppResult<Response> {
    let n = video_node(&app, &u, node).await?;
    let file = converted(&app, &n);
    if tokio::fs::try_exists(&file).await? {
        let served = ServeFile::new(file).try_call(request).await?;
        return Ok(served.into_response());
    }
    let state = match app.converting.lock().unwrap_or_else(|e| e.into_inner()).get(&node) {
        Some(false) => "converting",
        Some(true) => "failed",
        None => "none",
    };
    Ok((StatusCode::ACCEPTED, Json(json!({ "state": state }))).into_response())
}

async fn convert(app: &App, worker: &str, n: &Node, to: &PathBuf) -> anyhow::Result<()> {
    // one at a time: it takes a whole core for minutes
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _turn = ONE.acquire().await?;
    let token = crate::crypto::new_key();
    app.offered.lock().unwrap_or_else(|e| e.into_inner()).insert(token.clone(), (format!("{FILES}/{}", n.path), n.name.clone()));
    let tmp = to.with_extension("tmp");
    let result = async {
        let url = format!("{}/worker/file/{token}", app.cfg.worker_cloudy_url.trim_end_matches('/'));
        let mut response = reqwest::Client::new()
            .post(format!("{}/convert", worker.trim_end_matches('/')))
            .json(&crate::worker::Convert { url })
            .send()
            .await?
            .error_for_status()?;
        tokio::fs::create_dir_all(to.parent().unwrap_or(&app.cfg.data_dir)).await?;
        let mut file = tokio::fs::File::create(&tmp).await?;
        let mut written = 0u64;
        while let Some(chunk) = response.chunk().await? {
            written += chunk.len() as u64;
            anyhow::ensure!(written < 20 << 30 && app.free_space().is_ok_and(|f| f > 1 << 30), "no room for the converted video");
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        tokio::fs::rename(&tmp, to).await?;
        Ok(())
    }
    .await;
    app.offered.lock().unwrap_or_else(|e| e.into_inner()).remove(&token);
    if result.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    result
}

pub async fn start_convert(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    let n = video_node(&app, &u, node).await?;
    let worker = app.cfg.worker_url.clone().filter(|w| !w.is_empty()).ok_or_else(not_found)?;
    let to = converted(&app, &n);
    if !tokio::fs::try_exists(&to).await? && app.converting.lock().unwrap_or_else(|e| e.into_inner()).insert(node, false) != Some(false) {
        let app = app.clone();
        tokio::spawn(async move {
            let done = convert(&app, &worker, &n, &to).await;
            let mut all = app.converting.lock().unwrap_or_else(|e| e.into_inner());
            match done {
                Ok(()) => drop(all.remove(&n.id)),
                Err(e) => {
                    tracing::warn!(file = %n.path, error = %e, "couldn't convert a video");
                    all.insert(n.id, true);
                }
            }
        });
    }
    Ok(Json(json!({ "ok": true })))
}

/// The Markdown files in the person's own Notes folder, the latest first.
pub async fn notes(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let sql = format!(
        "SELECT n.id, n.path, n.parent, n.name, n.is_dir, n.size, n.ino, n.mtime_ns, n.btime_ns, false AS thumb, NULL::text AS body
         FROM nodes n WHERE {VISIBLE} AND NOT n.is_dir AND lower(n.name) LIKE '%.md' ORDER BY n.mtime_ns DESC LIMIT 500"
    );
    let rows: Vec<Found> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(vec![format!("{}/Notes", u.username)]).fetch_all(&app.db).await?;
    let mut out = Vec::new();
    for f in rows {
        if let Some(v) = show(&app, &u, &f.node, false).await?.filter(|v| v["download"] == true) {
            out.push(v);
        }
    }
    Ok(Json(Value::Array(out)))
}
