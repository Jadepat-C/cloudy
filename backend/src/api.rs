//! Server setup: configuration, routes and the background jobs (watching the disk, cleaning up).

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{HeaderName, HeaderValue, header},
    middleware,
    routing::{delete, get, patch, post},
};
use notify::{EventKind, RecursiveMode, Watcher};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};
use uuid::Uuid;

use crate::{accounts, logins, system, activity, auth, dav, error::AppResult, files, index, inbox, mail, gdrive, notes, office, private, profile, passkey, public, share, signin, sso, library::Library, storage::{FILES, Root, TMP}, throttle::Limiter, webhook};

#[derive(clap::Args, Debug, Clone)]
pub struct Config {
    #[arg(long, env = "DATABASE_URL")]
    pub database_url: String,
    /// Where files, versions and trash live. One mount.
    #[arg(long, env = "DATA_DIR")]
    pub data_dir: PathBuf,
    #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1:8090")]
    pub bind_addr: String,
    /// Public origin(s) of the site, comma separated.
    #[arg(long, env = "PUBLIC_ORIGIN", default_value = "http://localhost:8090")]
    pub public_origin: String,
    /// Set true when served over HTTPS.
    #[arg(long, env = "COOKIE_SECURE", default_value_t = false, action = clap::ArgAction::Set)]
    pub cookie_secure: bool,
    #[arg(long, env = "TRUST_PROXY", default_value_t = true, action = clap::ArgAction::Set)]
    pub trust_proxy: bool,
    /// The built web app.
    #[arg(long, env = "STATIC_DIR", default_value = "")]
    pub static_dir: String,
    /// Asked for when creating the first admin; a random one is logged if unset.
    #[arg(long, env = "SETUP_CODE", hide_env_values = true)]
    pub setup_code: Option<String>,
    /// 64 hex characters (`cloudy gen-key`): encrypts 2FA secrets in the database.
    #[arg(long, env = "SECRET_KEY", hide_env_values = true)]
    pub secret_key: Option<String>,
    #[arg(long, env = "KEEP_VERSIONS", default_value_t = 10, value_parser = clap::value_parser!(i64).range(0..))]
    pub keep_versions: i64,
    /// Days before trashed items are deleted for good; 0 = keep until emptied.
    #[arg(long, env = "TRASH_DAYS", default_value_t = 30)]
    pub trash_days: i32,
    /// Where browsers reach the OnlyOffice Document Server; unset = no document editing.
    #[arg(long, env = "ONLYOFFICE_URL")]
    pub onlyoffice_url: Option<String>,
    /// Where this server reaches it, if different.
    #[arg(long, env = "ONLYOFFICE_INTERNAL_URL")]
    pub onlyoffice_internal_url: Option<String>,
    /// Where the document server reaches this server, if not at PUBLIC_ORIGIN.
    #[arg(long, env = "ONLYOFFICE_CLOUDY_URL")]
    pub onlyoffice_cloudy_url: Option<String>,
    #[arg(long, env = "ONLYOFFICE_JWT_SECRET", hide_env_values = true)]
    pub onlyoffice_jwt_secret: Option<String>,
    #[arg(long, env = "ONLYOFFICE_JWT_HEADER", default_value = "Authorization")]
    pub onlyoffice_jwt_header: String,
    /// Outgoing mail, e.g. smtps://user:password@host or smtp://host:587?tls=required; unset = no email.
    #[arg(long, env = "SMTP_URL", hide_env_values = true)]
    pub smtp_url: Option<String>,
    #[arg(long, env = "SMTP_FROM", default_value = "Cloudy <cloudy@localhost>")]
    pub smtp_from: String,
    /// The `cloudy worker` that makes thumbnails and searchable text; unset = search by name only, no thumbnails.
    #[arg(long, env = "WORKER_URL")]
    pub worker_url: Option<String>,
    /// Where the worker reaches this server.
    #[arg(long, env = "WORKER_CLOUDY_URL", default_value = "http://app:8090")]
    pub worker_cloudy_url: String,
    /// Where thumbnails are kept; default DATA_DIR/cache.
    #[arg(long, env = "CACHE_DIR")]
    pub cache: Option<PathBuf>,
    /// Let people convert videos their browser can't play. Takes a lot of processor time.
    #[arg(long, env = "VIDEO_CONVERT", default_value_t = false, action = clap::ArgAction::Set)]
    pub video_convert: bool,
    /// Ask GitHub whether a newer release exists, for Admin → System. Nothing about this server is sent.
    #[arg(long, env = "UPDATE_CHECK", default_value_t = true, action = clap::ArgAction::Set)]
    pub update_check: bool,
    /// For tests: a stand-in for Google's servers.
    #[arg(long, env = "GOOGLE_BASE_URL", hide = true)]
    pub google_base: Option<String>,
    /// Languages for reading text in scans and photos, as tesseract names them.
    #[arg(long, env = "OCR_LANGUAGES", default_value = "eng+tha")]
    pub ocr_languages: String,
    /// Seconds a file must have been left alone before it is read.
    #[arg(long, env = "INDEX_QUIET", default_value_t = 60)]
    pub index_quiet: u64,
    /// Seconds between looks for new files when there is nothing to do.
    #[arg(long, env = "INDEX_EVERY", default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..))]
    pub index_every: u64,
}

impl Config {
    pub fn cache_dir(&self) -> PathBuf {
        self.cache.clone().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| self.data_dir.join("cache"))
    }
    pub fn origins(&self) -> Vec<String> {
        self.public_origin.split(',').map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()).collect()
    }
}

#[derive(Clone)]
pub struct App {
    pub cfg: Arc<Config>,
    pub db: PgPool,
    pub lib: Arc<Library>,
    pub limiter: Arc<Limiter>,
    pub setup_code: Arc<str>,
    pub(crate) dav_locks: Arc<dav::Locks>,
    pub setup_lock: Arc<tokio::sync::Mutex<()>>,
    pub dummy_hash: String,
    busy_uploads: Arc<Mutex<HashSet<Uuid>>>,
    pub(crate) office: Option<Arc<office::Office>>,
    /// from SMTP_URL; used until email is set up in the app
    pub(crate) env_mailer: Option<Arc<mail::Mailer>>,
    pub(crate) offered: Arc<index::Offered>,
    pub(crate) converting: Arc<index::Converting>,
    pub(crate) editing: Arc<notes::Editing>,
    pub(crate) imports: Arc<gdrive::Imports>,
}

/// Releases an upload when dropped.
pub struct Claim(Arc<Mutex<HashSet<Uuid>>>, Uuid);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

impl App {
    pub fn claim_upload(&self, id: Uuid) -> Option<Claim> {
        self.busy_uploads.lock().unwrap_or_else(|e| e.into_inner()).insert(id).then(|| Claim(self.busy_uploads.clone(), id))
    }

    pub fn free_space(&self) -> AppResult<u64> {
        let s = rustix::fs::statvfs(&self.cfg.data_dir).map_err(std::io::Error::from)?;
        Ok(s.f_bavail.saturating_mul(s.f_frsize))
    }
}

/// How long a file must be left alone before a change made on the server is recorded.
const SETTLE: Duration = Duration::from_secs(2);
const FULL_SCAN_EVERY: Duration = Duration::from_secs(600);

/// One watch per folder, so a folder that can't be read costs only itself. (One recursive watch fails as a whole.)
struct Watches {
    watcher: notify::RecommendedWatcher,
    /// folder -> inode it had when watched; a folder replaced under the same name needs a new watch
    watched: HashMap<PathBuf, i64>,
}

impl Watches {
    /// Follows the folders in the index. Returns the newly watched ones (relative to files/): something may have
    /// changed there before the watch was set, so they need another look.
    async fn update(&mut self, app: &App) -> Vec<String> {
        let base = app.cfg.data_dir.join(FILES);
        let Ok(folders) = app.lib.folders().await else { return Vec::new() };
        let mut wanted: HashMap<PathBuf, i64> = folders.into_iter().map(|(p, ino)| (base.join(p), ino)).collect();
        wanted.insert(base.clone(), 0);
        let gone: Vec<PathBuf> =
            self.watched.iter().filter(|(p, ino)| wanted.get(*p) != Some(*ino)).map(|(p, _)| p.clone()).collect();
        for path in gone {
            let _ = self.watcher.unwatch(&path);
            self.watched.remove(&path);
        }
        let mut added = Vec::new();
        for (path, ino) in wanted {
            if self.watched.contains_key(&path) {
                continue;
            }
            match self.watcher.watch(&path, RecursiveMode::NonRecursive) {
                Ok(()) => added.extend(path.strip_prefix(&base).ok().and_then(|p| p.to_str()).map(str::to_string)),
                Err(e) => tracing::warn!(folder = %path.display(), error = %e, "can't watch a folder; checked every 10 minutes"),
            }
            // remembered even on failure, so it isn't retried (and logged) after every change
            self.watched.insert(path, ino);
        }
        added
    }
}

/// Rescans shortly after anything changes on disk, and periodically in case an event was missed.
async fn watch(app: App) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
    // folders (relative to files/) something happened in; `None` = look at everything
    let dirty: Arc<Mutex<Option<BTreeSet<String>>>> = Arc::new(Mutex::new(Some(BTreeSet::new())));
    let (seen, base) = (dirty.clone(), app.cfg.data_dir.join(FILES));
    let mut watches = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // reading a file is not a change; an error (queue overflow) means "look at everything"
        let mut dirty = seen.lock().unwrap_or_else(|e| e.into_inner());
        match e {
            Ok(e) if matches!(e.kind, EventKind::Access(_)) => return,
            Ok(e) if !e.need_rescan() => {
                for path in &e.paths {
                    let parent = path.parent().and_then(|p| p.strip_prefix(&base).ok()).and_then(|p| p.to_str());
                    if let (Some(dirty), Some(parent)) = (dirty.as_mut(), parent) {
                        dirty.insert(parent.to_string());
                    }
                }
            }
            _ => *dirty = None,
        }
        let _ = tx.try_send(());
    })
    .map(|watcher| Watches { watcher, watched: HashMap::new() })
    .map_err(|e| tracing::warn!(error = %e, "can't watch the data folder; changes made on the server show up every 10 minutes"))
    .ok();
    // folders to look at again: newly watched, or with files still being written
    let mut retry = BTreeSet::new();
    if let Some(w) = &mut watches {
        retry.extend(w.update(&app).await);
    }
    let mut again = !retry.is_empty();
    loop {
        let mut periodic = false;
        tokio::select! {
            Some(()) = rx.recv() => {
                // wait for a burst to end, but not forever
                let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
                while tokio::time::Instant::now() < deadline
                    && tokio::time::timeout(Duration::from_secs(1), rx.recv()).await.is_ok_and(|m| m.is_some()) {}
            }
            () = tokio::time::sleep(if again { SETTLE } else { FULL_SCAN_EVERY }) => periodic = !again,
        }
        let changed = dirty.lock().unwrap_or_else(|e| e.into_inner()).replace(BTreeSet::new());
        let result = match changed {
            Some(folders) if !periodic => {
                retry.extend(folders);
                app.lib.scan_folders(retry.clone()).await.inspect(|r| {
                    if r.unsettled == 0 {
                        retry.clear();
                    }
                })
            }
            _ => app.lib.scan().await,
        };
        again = match result {
            Ok(r) => {
                if r.skipped > 0 {
                    tracing::warn!(count = r.skipped, "files with names that aren't valid UTF-8 are not shown");
                }
                r.unsettled > 0
            }
            Err(e) => {
                tracing::error!(error = %e, "rescan failed");
                false
            }
        };
        if let Some(w) = &mut watches {
            let added = w.update(&app).await;
            again |= !added.is_empty();
            retry.extend(added);
        }
    }
}

async fn housekeeping(app: App) {
    let mut tick = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tick.tick().await;
        if app.cfg.trash_days > 0
            && let Err(e) = app.lib.purge_older_than(app.cfg.trash_days).await
        {
            tracing::error!(error = %e, "emptying old trash failed");
        }
        if let Err(e) = clean_uploads(&app).await {
            tracing::error!(error = %e, "removing stale uploads failed");
        }
        if let Err(e) = index::clean_cache(&app).await {
            tracing::error!(error = %e, "removing old thumbnails failed");
        }
        if let Err(e) = crate::audit::forget_old(&app.db).await {
            tracing::error!(error = %e, "removing old audit entries failed");
        }
        if let Err(e) = office::forget_old(&app.db).await {
            tracing::error!(error = %e, "removing old editing sessions failed");
        }
        if let Err(e) = sqlx::query("DELETE FROM sessions WHERE expires_at < now()").execute(&app.db).await {
            tracing::error!(error = %e, "removing old sessions failed");
        }
    }
}

/// Uploads nobody has added to for a day, and leftover temporary files.
async fn clean_uploads(app: &App) -> anyhow::Result<()> {
    let (entries, _) = app.lib.root.read_dir(TMP)?;
    let cutoff = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.saturating_sub(Duration::from_secs(86_400));
    for (name, meta) in entries {
        if (meta.mtime_ns as u128) < cutoff.as_nanos() {
            let _ = app.lib.root.remove_file(&format!("{TMP}/{name}"));
            if let Ok(id) = Uuid::parse_str(&name) {
                sqlx::query("DELETE FROM uploads WHERE id = $1").bind(id).execute(&app.db).await?;
            }
        }
    }
    Ok(())
}

/// Built files under /assets carry their content in their name and never change. The page that names them must be
/// checked each time, or an upgrade leaves browsers asking for files that are gone.
async fn cache_headers(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let path = req.uri().path();
    let value = if path.starts_with("/api/") || path.starts_with("/office/") || path.starts_with("/worker/") || path == "/dav" || path.starts_with("/dav/") {
        None
    } else if path.starts_with("/assets/") {
        Some("public, max-age=31536000, immutable")
    } else {
        Some("no-cache")
    };
    let mut res = next.run(req).await;
    if let Some(v) = value
        && (res.status().is_success() || res.status() == axum::http::StatusCode::NOT_MODIFIED)
    {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(v));
    }
    res
}

/// Held by whatever is changing the data folder: the server or an import, one at a time.
pub(crate) async fn exclusive(db: &PgPool) -> anyhow::Result<sqlx::pool::PoolConnection<sqlx::Postgres>> {
    let mut conn = db.acquire().await?;
    // a server that was just killed lets go within moments
    for _ in 0..50 {
        let (held,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock(727_100_001)").fetch_one(&mut *conn).await?;
        if held {
            return Ok(conn);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!("Cloudy (or an import) is already running on this database: stop it first")
}

pub async fn serve(cfg: Config) -> anyhow::Result<()> {
    crate::crypto::init(cfg.secret_key.as_deref())?;
    let db = PgPoolOptions::new().max_connections(10).connect(&cfg.database_url).await.context("connecting to the database")?;
    sqlx::migrate!("./migrations").run(&db).await.context("running migrations")?;
    let _only_me = exclusive(&db).await?;
    let root = Root::open(&cfg.data_dir).context("opening DATA_DIR")?;
    if !root.reflinks {
        tracing::warn!("this filesystem has no reflinks: edits made directly on the server can't be undone");
    }
    let lib = Library::open(db.clone(), root, cfg.keep_versions, SETTLE).await?;
    let setup_code: Arc<str> = match cfg.setup_code.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => c.into(),
        None => {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).context("random")?;
            let code = hex::encode(b);
            let (users,): (i64,) = sqlx::query_as("SELECT count(*) FROM users").fetch_one(&db).await?;
            if users == 0 {
                tracing::info!("first run: open the site and use setup code {code}");
            }
            code.into()
        }
    };
    let dummy_hash = argon2::password_hash::PasswordHasher::hash_password(&argon2::Argon2::default(), Uuid::new_v4().as_bytes())
        .map_err(|e| anyhow::anyhow!("hash: {e}"))?
        .to_string();
    let office = office::Office::from_config(&cfg).context("document server settings")?;
    let env_mailer = match cfg.smtp_url.as_deref().filter(|u| !u.trim().is_empty()) {
        Some(url) => Some(Arc::new(mail::Mailer::from_url(url, &cfg.smtp_from).context("SMTP_URL / SMTP_FROM")?)),
        None => None,
    };
    system::started();
    let app = App {
        office,
        env_mailer,
        cfg: Arc::new(cfg),
        db,
        lib: Arc::new(lib),
        limiter: Arc::new(Limiter::new()),
        setup_code,
        dav_locks: Default::default(),
        setup_lock: Default::default(),
        dummy_hash,
        busy_uploads: Default::default(),
        offered: Default::default(),
        converting: Default::default(),
        editing: Default::default(),
        imports: Default::default(),
    };
    let report = app.lib.scan().await?;
    tracing::info!(?report, "scanned the data folder");
    tokio::spawn(watch(app.clone()));
    tokio::spawn(housekeeping(app.clone()));
    tokio::spawn(index::run(app.clone()));
    tokio::spawn(webhook::run(app.clone()));
    let collecting = app.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        for minute in 0u64.. {
            tick.tick().await;
            // the document server may be starting, or down: try again next time
            if let Err(e) = office::save_open_documents(&collecting).await {
                tracing::debug!(error = %e, "can't ask the document server to save");
            }
            if minute % 15 == 0
                && let Err(e) = office::collect_forgotten(&collecting).await
            {
                tracing::warn!(error = %e, "can't ask the document server for unsaved documents");
            }
        }
    });

    let api = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/setup", get(auth::setup_status).post(auth::setup))
        .route("/login", post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/me", get(auth::me))
        .route("/me/password", post(auth::change_password))
        .route("/me/email", post(inbox::set_email))
        .route("/notifications", get(inbox::list))
        .route("/notifications/read", post(inbox::read))
        .route("/activity/{node}", get(activity::list))
        .route("/office/new", post(office::create))
        .route("/office/{node}", get(office::open))
        .route("/office/{node}/users", get(office::users))
        .route("/office/{node}/mention", post(office::mention))
        .route("/me/app-passwords", get(auth::app_passwords).post(auth::add_app_password).delete(logins::end_my_passwords))
        .route("/me/app-passwords/{id}", delete(auth::remove_app_password))
        .route("/me/2fa/setup", post(auth::totp_setup))
        .route("/me/2fa/enable", post(auth::totp_enable))
        .route("/me/2fa/disable", post(auth::totp_disable))
        .route("/users", get(auth::list_users))
        .route("/auth/forgot", post(accounts::forgot))
        .route("/me/logins", get(logins::mine))
        .route("/me/sessions/{id}", delete(logins::end_mine))
        .route("/me/sessions/end-others", post(logins::end_others))
        .route("/admin/users/{name}/logins", get(logins::theirs))
        .route("/admin/users/{name}/sessions/{id}", delete(logins::end_theirs))
        .route("/admin/users/{name}/app-passwords/{id}", delete(logins::end_their_password))
        .route("/admin/storage", get(system::storage))
        .route("/admin/system", get(system::system))
        .route("/announcement", get(system::announcement))
        .route("/admin/announcement", post(system::save_announcement))
        .route("/notifications/clear", post(inbox::clear))
        .route("/trash/empty", post(files::empty_trash))
        .route("/auth/reset", post(accounts::reset))
        .route("/auth/confirm-email", post(accounts::confirm_email))
        .route("/me/email/confirm", post(accounts::resend_confirm))
        .route("/admin/users/{name}/send-link", post(accounts::send_password_link))
        .route("/admin/users/{name}/delete", post(accounts::delete_user))
        .route("/admin/email", get(mail::get_settings).post(mail::save_settings))
        .route("/admin/email/test", post(mail::test))
        .route("/me/profile", post(profile::save))
        .route("/me/avatar", axum::routing::put(profile::set_picture).delete(profile::remove_picture).layer(DefaultBodyLimit::max(profile::MAX_PICTURE)))
        .route("/avatars/{id}", get(profile::picture))
        .route("/admin/users", post(auth::add_user))
        .route("/admin/users/{name}", post(auth::edit_user))
        .route("/admin/audit", get(crate::audit::list))
        .route("/admin/signin", get(signin::get).post(signin::set))
        .route("/admin/sso", post(sso::add))
        .route("/admin/sso/{id}", post(sso::change).delete(sso::remove))
        .route("/auth/sso/start", get(sso::start))
        .route("/auth/sso/callback", get(sso::callback))
        .route("/me/sso", get(sso::mine).post(sso::link))
        .route("/me/sso/{id}", delete(sso::unlink))
        .route("/me/passkeys", get(passkey::mine).post(passkey::add_finish))
        .route("/me/passkeys/begin", post(passkey::add_begin))
        .route("/me/passkeys/{id}", delete(passkey::remove))
        .route("/auth/passkey/begin", post(passkey::login_begin))
        .route("/auth/passkey", post(passkey::login_finish))
        .route("/admin/invites", post(auth::invite))
        .route("/signup", post(auth::signup))
        .route("/shared", get(share::shared_with_me))
        .route("/nodes/{node}/shares", get(share::grants).post(share::add_grant))
        .route("/nodes/{node}/links", post(share::add_link))
        .route("/nodes/{node}/mark", post(share::mark))
        .route("/nodes/{node}/lock", post(files::lock))
        .route("/marked", get(share::marked))
        .route("/recent", get(share::recent))
        .route("/tags", get(crate::tags::list).post(crate::tags::create))
        .route("/tags/change", post(crate::tags::change))
        .route("/tags/delete", post(crate::tags::delete))
        .route("/tags/apply", post(crate::tags::apply))
        .route("/grants/{id}", delete(share::remove_grant))
        .route("/roles", get(share::roles))
        .route("/private", get(private::list).post(private::set_keys))
        .route("/private/{node}", axum::routing::put(private::rename))
        .route("/import/google", get(gdrive::status).post(gdrive::start))
        .route("/import/google/client", post(gdrive::configure))
        .route("/import/google/callback", get(gdrive::callback))
        .route("/pdf/{node}", get(notes::pdf_open).put(notes::pdf_save).layer(DefaultBodyLimit::disable()))
        .route("/notes", get(index::notes).post(notes::create))
        // room for the largest note once written as JSON
        .route("/notes/{node}", get(notes::open).put(notes::save).layer(DefaultBodyLimit::max(14 << 20)))
        .route("/admin/webhooks", get(webhook::list).post(webhook::add))
        .route("/admin/webhooks/{id}", delete(webhook::remove))
        .route("/admin/webhooks/{id}/test", post(webhook::test))
        .route("/admin/roles", post(share::put_role))
        .route("/admin/roles/{id}", delete(share::remove_role))
        .route("/links/{id}", delete(share::remove_link).patch(share::change_link))
        .route("/groups", get(share::groups).post(share::put_group))
        .route("/groups/{name}", delete(share::remove_group))
        .route("/admin/spaces", get(share::spaces))
        .route("/admin/teams", post(share::add_team))
        .route("/admin/quota", post(share::set_quota))
        .route("/public/{token}", get(public::info))
        .route("/public/{token}/unlock", post(public::unlock))
        .route("/public/{token}/files", get(public::list))
        .route("/public/{token}/content", get(public::content))
        .route("/public/{token}/thumb", get(public::thumb))
        .route("/public/{token}/office", get(public::document))
        .route("/public/{token}/replace", axum::routing::put(public::replace).layer(DefaultBodyLimit::disable()))
        .route("/public/{token}/upload", axum::routing::put(public::upload).layer(DefaultBodyLimit::disable()))
        .route("/files", get(files::list))
        .route("/thumb/{node}", get(index::thumb))
        .route("/search", get(index::search))
        .route("/video/{node}", get(index::video).post(index::start_convert))
        .route("/photos", get(index::photos))
        .route("/videos", get(index::videos))
        .route("/folders", post(files::new_folder))
        .route("/move", post(files::rename))
        .route("/content", get(files::content))
        .route("/trash", get(files::trash_list).post(files::trash))
        .route("/trash/{id}", delete(files::purge))
        .route("/trash/{id}/restore", post(files::restore))
        .route("/versions/{node}", get(files::versions))
        .route("/versions/{node}/{version}/restore", post(files::restore_version))
        .route("/versions/{node}/{version}/content", get(files::version_content))
        .route("/uploads", post(files::create_upload))
        .route(
            "/uploads/{id}",
            patch(files::upload_chunk).head(files::upload_status).delete(files::cancel_upload).layer(DefaultBodyLimit::disable()),
        )
        .layer(middleware::from_fn_with_state(app.clone(), auth::csrf_guard))
        .layer(SetResponseHeaderLayer::if_not_present(header::CACHE_CONTROL, HeaderValue::from_static("no-store")))
        .with_state(app.clone());

    // WebDAV signs in with its own passwords, so the cookie checks above don't apply to it
    let dav = Router::new()
        .route("/dav", axum::routing::any(dav::handle))
        .route("/dav/", axum::routing::any(dav::handle))
        .route("/dav/{*path}", axum::routing::any(dav::handle))
        .with_state(app.clone());
    // the document server's own requests, which carry its signature instead of a cookie
    let editor = Router::new()
        .route("/office/file/{node}", get(office::file))
        .route("/office/callback/{key}", post(office::callback))
        // and the worker's, which carry a one-time name for one file
        .route("/worker/file/{token}", get(index::file))
        .with_state(app.clone());
    let mut router = Router::new().nest("/api", api).merge(dav).merge(editor);
    if !app.cfg.static_dir.is_empty() {
        let index = PathBuf::from(&app.cfg.static_dir).join("index.html");
        // a missing script must be a 404, not the page under another name
        let assets = ServeDir::new(PathBuf::from(&app.cfg.static_dir).join("assets"));
        router = router
            .nest_service("/assets", assets)
            .fallback_service(ServeDir::new(&app.cfg.static_dir).fallback(ServeFile::new(index)));
    }
    let router = router.layer(axum::middleware::from_fn(cache_headers)).layer(axum::middleware::from_fn(activity::track))
        .layer(axum::middleware::from_fn_with_state(app.clone(), crate::audit::address));
    // the editor's script and frame come from the document server
    let editor_origin = app.office.as_ref().map_or(String::new(), |o| format!(" {}", o.browser_origin()));
    let policy = HeaderValue::from_str(&format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'{editor_origin}; frame-src 'self'{editor_origin}; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
    ))
    .context("ONLYOFFICE_URL")?;
    let header = |name: HeaderName, value: &'static str| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    let router = router
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(header::REFERRER_POLICY, "same-origin"))
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, policy))
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&app.cfg.bind_addr).await?;
    tracing::info!("listening on http://{}", app.cfg.bind_addr);
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
