//! Files plus their index: listing, uploads, moves, trash, versions, and picking up changes made on the server.
//!
//! One lock serialises every change and the rescan, so a rescan never mistakes a half-finished operation of our own
//! for an outside edit. A crash between the disk step and the database step is repaired by the next rescan.

use crate::private;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::activity::{record, record_server};
use crate::storage::{FILES, Meta, Root, SHADOW, TMP, TRASH, VERSIONS, valid_rel};

#[derive(Debug, thiserror::Error)]
pub enum LibError {
    #[error("not found")]
    NotFound,
    #[error("already exists")]
    Exists,
    #[error("that name can't be used (empty, reserved, or longer than 255 bytes)")]
    BadName,
    #[error("the data folder's marker is missing: is the disk mounted?")]
    NotMounted,
    #[error("the private folder only holds encrypted files, and nothing moves into or out of it")]
    Private,
    #[error("it is locked, or holds something that is")]
    Locked,
    #[error("it is locked as view only")]
    ViewOnly,
    #[error(transparent)]
    Io(std::io::Error),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<std::io::Error> for LibError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::NotFound | K::NotADirectory => LibError::NotFound,
            K::AlreadyExists | K::DirectoryNotEmpty | K::IsADirectory => LibError::Exists,
            K::InvalidFilename | K::InvalidInput => LibError::BadName,
            _ => LibError::Io(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, LibError>;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Node {
    pub id: Uuid,
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub ino: i64,
    pub mtime_ns: i64,
    pub btime_ns: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Version {
    pub id: Uuid,
    pub size: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Trashed {
    pub id: Uuid,
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub deleted_at: DateTime<Utc>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    pub removed: usize,
    /// still being written; look again shortly
    pub unsettled: usize,
    /// names Cloudy can't show (not UTF-8)
    pub skipped: usize,
    /// folders that couldn't be read; what is known about their contents is kept as it was
    pub unreadable: usize,
}

pub struct Library {
    pub db: PgPool,
    pub root: Arc<Root>,
    lock: Mutex<()>,
    /// versions kept per file
    pub keep_versions: i64,
    /// a file modified more recently than this is assumed to be still being written
    pub settle: Duration,
}

fn disk(path: &str) -> String {
    format!("{FILES}/{path}")
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, n)| n)
}

fn check_path(path: &str) -> Result<()> {
    if valid_rel(path) { Ok(()) } else { Err(LibError::BadName) }
}

const NODE_COLUMNS_BY_PATH: &str =
    "SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes WHERE path = $1 AND trash_id IS NULL";

impl Library {
    pub async fn open(db: PgPool, root: Root, keep_versions: i64, settle: Duration) -> Result<Library> {
        if !root.has_marker() {
            let (known,): (i64,) = sqlx::query_as("SELECT count(*) FROM nodes").fetch_one(&db).await?;
            if known > 0 {
                return Err(LibError::NotMounted);
            }
            root.write_marker()?;
        }
        let library = Library { db, root: Arc::new(root), lock: Mutex::new(()), keep_versions, settle };
        library.recover().await?;
        Ok(library)
    }

    pub async fn get(&self, path: &str) -> Result<Node> {
        sqlx::query_as(NODE_COLUMNS_BY_PATH).bind(path).fetch_optional(&self.db).await?.ok_or(LibError::NotFound)
    }

    pub async fn by_id(&self, id: Uuid) -> Result<Node> {
        sqlx::query_as("SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes WHERE id = $1 AND trash_id IS NULL")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(LibError::NotFound)
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Node>> {
        Ok(sqlx::query_as(
            "SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes WHERE parent = $1 AND trash_id IS NULL
             ORDER BY is_dir DESC, lower(name), name",
        )
        .bind(dir)
        .fetch_all(&self.db)
        .await?)
    }

    /// Every indexed folder with its inode.
    pub async fn folders(&self) -> Result<Vec<(String, i64)>> {
        Ok(sqlx::query_as("SELECT path, ino FROM nodes WHERE is_dir AND trash_id IS NULL").fetch_all(&self.db).await?)
    }

    pub async fn mkdir(&self, path: &str) -> Result<Node> {
        check_path(path)?;
        if private::is_private(path) {
            return Err(LibError::Private);
        }
        let _guard = self.lock.lock().await;
        self.thawed(path).await?;
        self.root.mkdir(&disk(path))?;
        let meta = self.root.stat(&disk(path))?;
        let node = self.insert(path, meta).await?;
        record(&self.db, &node, "added", "").await;
        Ok(node)
    }

    /// Makes `tmp` (a finished file in the tmp folder) the content of `path`. An existing file's content becomes a
    /// version.
    pub async fn commit(&self, tmp: &str, path: &str, modified_ms: Option<i64>) -> Result<Node> {
        check_path(path)?;
        let tmp = format!("{TMP}/{tmp}");
        if let Some(ms) = modified_ms {
            self.root.set_modified(&tmp, ms)?;
        }
        let file = self.root.open_read(&tmp)?;
        tokio::task::spawn_blocking(move || file.sync_all()).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        let existed = self.root.stat(&disk(path)).is_ok();
        let node = self.commit_locked(&tmp, path, true).await?;
        record(&self.db, &node, if existed { "updated" } else { "added" }, "").await;
        Ok(node)
    }

    /// Saves an edit of the file `node` that started from the given (mtime_ns, size). None, with `tmp` still there, if
    /// the file has changed or gone since. `keep` = the old content becomes a version.
    pub async fn commit_edit(&self, tmp: &str, node: Uuid, from: (i64, i64), keep: bool) -> Result<Option<Node>> {
        let tmp = format!("{TMP}/{tmp}");
        let file = self.root.open_read(&tmp)?;
        tokio::task::spawn_blocking(move || file.sync_all()).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        let Ok(known) = self.by_id(node).await else { return Ok(None) };
        // the disk decides, not the index: an edit on the server may not have been picked up yet
        match self.root.stat(&disk(&known.path)) {
            Ok(meta) if (meta.mtime_ns, meta.size) == from => {}
            _ => return Ok(None),
        }
        let saved = self.commit_locked(&tmp, &known.path, keep).await?;
        record(&self.db, &saved, "edited", "").await;
        Ok(Some(saved))
    }

    /// Stores `tmp` beside `path` as "name (word).ext", never replacing anything.
    pub async fn commit_copy(&self, tmp: &str, path: &str, word: &str) -> Result<Node> {
        check_path(path)?;
        let tmp = format!("{TMP}/{tmp}");
        let file = self.root.open_read(&tmp)?;
        tokio::task::spawn_blocking(move || file.sync_all()).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        let mut attempt = 1;
        let mut target = numbered(path, word, attempt);
        while self.root.stat(&disk(&target)).is_ok() {
            attempt += 1;
            target = numbered(path, word, attempt);
        }
        let node = self.commit_locked(&tmp, &target, true).await?;
        record(&self.db, &node, "added", "").await;
        Ok(node)
    }

    /// The one folder `mkdir` won't make (see `private`).
    pub async fn make_private_folder(&self, path: &str) -> Result<()> {
        let _guard = self.lock.lock().await;
        self.ensure_parents(&format!("{path}/x")).await
    }

    async fn commit_locked(&self, tmp: &str, path: &str, keep: bool) -> Result<Node> {
        // every way a file arrives ends here
        self.thawed(path).await?;
        if private::is_private(path) {
            let mut start = [0; 8];
            let encrypted = std::io::Read::read_exact(&mut self.root.open_read(tmp)?, &mut start).is_ok() && &start == private::MAGIC;
            if !private::takes(path) || !encrypted {
                return Err(LibError::Private);
            }
        }
        // the folder may have been deleted or moved while the upload ran
        self.ensure_parents(path).await?;
        // first record any edit made on the server, so it isn't silently overwritten
        self.sync_one(path).await?;
        // a file put there on the server that no scan has seen yet: index it, so it becomes a version
        if let Ok(meta) = self.root.stat(&disk(path))
            && matches!(self.get(path).await, Err(LibError::NotFound))
        {
            let node = self.insert(path, meta).await?;
            self.remember(&node);
        }
        let existing = match self.get(path).await {
            Ok(n) if n.is_dir => return Err(LibError::Exists),
            Ok(n) => Some(n),
            Err(LibError::NotFound) => None,
            Err(e) => return Err(e),
        };
        let target = disk(path);
        if let Some(n) = &existing
            && n.size > 0
            && keep
        {
            // the old content stays reachable through a second link, then the new file replaces the name atomically
            let version = Uuid::now_v7();
            self.root.hard_link(&target, &format!("{VERSIONS}/{version}"))?;
            self.add_version(version, n.id, n.size).await?;
        }
        if existing.is_some() {
            self.root.rename(tmp, &target)?;
        } else {
            self.root.rename_new(tmp, &target)?;
        }
        self.root.sync_dir(&disk(parent_of(path)).trim_end_matches('/'))?;
        let meta = self.root.stat(&target)?;
        let node = match existing {
            Some(n) => {
                self.update_meta(n.id, meta).await?;
                self.by_id(n.id).await?
            }
            None => self.insert(path, meta).await?,
        };
        self.remember(&node);
        self.prune_versions(node.id).await?;
        Ok(node)
    }

    async fn ensure_parents(&self, path: &str) -> Result<()> {
        let mut made = String::new();
        for part in parent_of(path).split('/').filter(|p| !p.is_empty()) {
            if !made.is_empty() {
                made.push('/');
            }
            made.push_str(part);
            if self.root.stat(&disk(&made)).is_err() {
                self.root.mkdir(&disk(&made))?;
            }
            if matches!(self.get(&made).await, Err(LibError::NotFound)) {
                let meta = self.root.stat(&disk(&made))?;
                self.insert(&made, meta).await?;
            }
        }
        Ok(())
    }

    /// Like `commit`, but never replaces: a taken name gets a number.
    pub async fn commit_new(&self, tmp: &str, path: &str) -> Result<Node> {
        check_path(path)?;
        let tmp = format!("{TMP}/{tmp}");
        let file = self.root.open_read(&tmp)?;
        tokio::task::spawn_blocking(move || file.sync_all()).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        let mut target = path.to_string();
        let mut attempt = 1;
        while self.root.stat(&disk(&target)).is_ok() {
            target = numbered(path, "", attempt);
            attempt += 1;
        }
        let node = self.commit_locked(&tmp, &target, true).await?;
        record(&self.db, &node, "added", "").await;
        Ok(node)
    }

    /// Like `commit`, but refuses a taken name.
    async fn commit_absent(&self, tmp: &str, path: &str, modified_ms: i64) -> Result<()> {
        let tmp = format!("{TMP}/{tmp}");
        self.root.set_modified(&tmp, modified_ms)?;
        let file = self.root.open_read(&tmp)?;
        tokio::task::spawn_blocking(move || file.sync_all()).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        if self.root.stat(&disk(path)).is_ok() {
            return Err(LibError::Exists);
        }
        let node = self.commit_locked(&tmp, path, true).await?;
        record(&self.db, &node, "added", "").await;
        Ok(())
    }

    /// A move that leaves the owner something to fall back on: a copy arrives at `to`, and the original, with its
    /// versions, tags and shares, goes to the trash of where it was. For someone moving another's things away.
    pub async fn hand_over(&self, from: &str, to: &str) -> Result<()> {
        check_path(from)?;
        check_path(to)?;
        if private::is_private(from) || private::is_private(to) {
            return Err(LibError::Private);
        }
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(LibError::BadName);
        }
        let node = self.get(from).await?;
        // taking it away would be deleting it from where it is: said before anything is copied
        if self.held(from).await? {
            return Err(LibError::Locked);
        }
        // refused here, a taken name is not something this made and may clean up
        if self.root.stat(&disk(to)).is_ok() {
            return Err(LibError::Exists);
        }
        if node.is_dir {
            self.mkdir(to).await?;
        }
        if let Err(e) = self.copy_tree(&node, to).await {
            // The original has not been touched. An unfinished folder, which only this call can have made, is set
            // aside (not destroyed: someone may have put things in it meanwhile). A single file that failed left
            // nothing, and whatever has that name now is someone else's.
            if node.is_dir {
                self.trash(to).await?;
            }
            return Err(e);
        }
        self.trash(from).await?;
        Ok(())
    }

    /// Copies what is on disk, which may be more than the index has seen yet. A folder `to` must already exist.
    async fn copy_tree(&self, node: &Node, to: &str) -> Result<()> {
        let mut left = vec![(node.path.clone(), to.to_string(), self.root.stat(&disk(&node.path))?)];
        while let Some((from, to, meta)) = left.pop() {
            if meta.is_dir {
                for (name, meta) in self.root.read_dir(&disk(&from))?.0 {
                    let (from, to) = (format!("{from}/{name}"), format!("{to}/{name}"));
                    if meta.is_dir {
                        self.mkdir(&to).await?;
                    }
                    left.push((from, to, meta));
                }
            } else {
                let id = Uuid::new_v4().to_string();
                let (root, source, tmp) = (self.root.clone(), disk(&from), format!("{TMP}/{id}"));
                let copied = tokio::task::spawn_blocking(move || root.copy_file(&source, &tmp)).await.map_err(std::io::Error::other)?;
                let done = match copied {
                    Ok(()) => self.commit_absent(&id, &to, meta.mtime_ns / 1_000_000).await,
                    Err(e) => Err(e.into()),
                };
                if done.is_err() {
                    let _ = self.root.remove_file(&format!("{TMP}/{id}"));
                }
                done?;
            }
        }
        Ok(())
    }

    /// Everything under a folder, folders before their contents.
    pub async fn descendants(&self, dir: &str) -> Result<Vec<Node>> {
        Ok(sqlx::query_as(
            "SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes
             WHERE starts_with(path, $1 || '/') AND trash_id IS NULL ORDER BY path",
        )
        .bind(dir)
        .fetch_all(&self.db)
        .await?)
    }

    /// Moves a person's whole top folder into another's, for an account that is being removed. Locks and versions go
    /// with it, and so does what is in their trash, which the new owner can then restore. Returns the folder's new name.
    pub async fn adopt(&self, from: &str, to: &str) -> Result<String> {
        check_path(from)?;
        check_path(to)?;
        let _guard = self.lock.lock().await;
        if from.contains('/') || to.contains('/') || from == to {
            return Err(LibError::BadName);
        }
        self.thawed(to).await?;
        let mut name = format!("Files from {from}");
        let mut n = 1;
        while self.root.stat(&disk(&format!("{to}/{name}"))).is_ok() {
            n += 1;
            name = format!("Files from {from} ({n})");
        }
        let target = format!("{to}/{name}");
        if self.get(from).await.is_ok() {
            self.root.rename_new(&disk(from), &disk(&target))?;
            self.move_rows(from, &target).await?;
            record(&self.db, &self.get(&target).await?, "moved", "").await;
        }
        let mut tx = self.db.begin().await?;
        for sql in [
            "UPDATE nodes SET path = $2 || substr(path, length($1) + 1), parent = $2 || substr(parent, length($1) + 1)
             WHERE starts_with(path, $1 || '/') AND trash_id IS NOT NULL",
            "UPDATE trash SET path = $2 || substr(path, length($1) + 1) WHERE starts_with(path, $1 || '/')",
        ] {
            sqlx::query(sql).bind(from).bind(&target).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(name)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        check_path(from)?;
        check_path(to)?;
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(LibError::BadName);
        }
        if private::is_private(from) || private::is_private(to) {
            return Err(LibError::Private);
        }
        let _guard = self.lock.lock().await;
        self.get(from).await?;
        if self.held(from).await? {
            return Err(LibError::Locked);
        }
        self.thawed(to).await?;
        self.root.rename_new(&disk(from), &disk(to))?;
        self.move_rows(from, to).await?;
        // names only: where something was may be none of the reader's business
        let (action, detail) = if parent_of(from) == parent_of(to) { ("renamed", name_of(from)) } else { ("moved", "") };
        record(&self.db, &self.get(to).await?, action, detail).await;
        Ok(())
    }

    async fn move_rows(&self, from: &str, to: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "UPDATE nodes SET path = $2 || substr(path, length($1) + 1), parent = $2 || substr(parent, length($1) + 1)
             WHERE starts_with(path, $1 || '/') AND trash_id IS NULL",
        )
        .bind(from)
        .bind(to)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE nodes SET path = $2, parent = $3, name = $4 WHERE path = $1 AND trash_id IS NULL")
            .bind(from)
            .bind(to)
            .bind(parent_of(to))
            .bind(name_of(to))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether this may not be moved or deleted: it, a folder above it or anything inside it is locked.
    pub async fn held(&self, path: &str) -> Result<bool> {
        let (held,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM nodes WHERE locked AND trash_id IS NULL
                            AND (path = $1 OR starts_with(path, $1 || '/') OR starts_with($1, path || '/')))",
        )
        .bind(path)
        .fetch_one(&self.db)
        .await?;
        Ok(held)
    }

    /// Whether this is inside a locked folder, or locked itself.
    pub async fn covered(&self, path: &str) -> Result<bool> {
        let (covered,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM nodes WHERE locked AND trash_id IS NULL AND (path = $1 OR starts_with($1, path || '/')))",
        )
        .bind(path)
        .fetch_one(&self.db)
        .await?;
        Ok(covered)
    }

    pub async fn locked_itself(&self, id: Uuid) -> Result<bool> {
        let row: Option<(bool,)> = sqlx::query_as("SELECT locked FROM nodes WHERE id = $1").bind(id).fetch_optional(&self.db).await?;
        Ok(row.is_some_and(|r| r.0))
    }

    /// Whether nothing here may be written: this, or a folder above it, is locked as view only.
    pub async fn frozen(&self, path: &str) -> Result<bool> {
        let (frozen,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM nodes WHERE locked AND read_only AND trash_id IS NULL
                            AND (path = $1 OR starts_with($1, path || '/')))",
        )
        .bind(path)
        .fetch_one(&self.db)
        .await?;
        Ok(frozen)
    }

    async fn thawed(&self, path: &str) -> Result<()> {
        if self.frozen(path).await? { Err(LibError::ViewOnly) } else { Ok(()) }
    }

    pub async fn set_locked(&self, id: Uuid, locked: bool, view_only: bool) -> Result<()> {
        // not while something is being moved or deleted
        let _guard = self.lock.lock().await;
        sqlx::query("UPDATE nodes SET locked = $2, read_only = $3 WHERE id = $1 AND trash_id IS NULL")
            .bind(id)
            .bind(locked)
            .bind(locked && view_only)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn trash(&self, path: &str) -> Result<Uuid> {
        self.trash_unless_held(path, true).await
    }

    /// For the temporary file a program saved through, which has to go even from inside a locked folder.
    pub async fn trash_temporary(&self, path: &str) -> Result<Uuid> {
        self.trash_unless_held(path, false).await
    }

    async fn trash_unless_held(&self, path: &str, check: bool) -> Result<Uuid> {
        check_path(path)?;
        // what is in it can be deleted; the folder itself stays where it is
        if private::is_private(path) && (path.split('/').count() == 2 || private::is_keys(path)) {
            return Err(LibError::Private);
        }
        let _guard = self.lock.lock().await;
        let node = self.get(path).await?;
        if check && self.held(path).await? {
            return Err(LibError::Locked);
        }
        let (size,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(sum(size), 0)::bigint FROM nodes WHERE (path = $1 OR starts_with(path, $1 || '/')) AND trash_id IS NULL",
        )
        .bind(path)
        .fetch_one(&self.db)
        .await?;
        let id = Uuid::now_v7();
        // recorded before the move: after a crash in between, `recover` can tell what happened
        let mut tx = self.db.begin().await?;
        sqlx::query("INSERT INTO trash (id, path, name, is_dir, size) VALUES ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(path)
            .bind(&node.name)
            .bind(node.is_dir)
            .bind(size)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE nodes SET trash_id = $2 WHERE (path = $1 OR starts_with(path, $1 || '/')) AND trash_id IS NULL")
            .bind(path)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Err(e) = self.root.rename_new(&disk(path), &format!("{TRASH}/{id}")) {
            self.untrash_rows(id).await?;
            return Err(e.into());
        }
        record(&self.db, &node, "deleted", "").await;
        Ok(id)
    }

    /// Takes back a trash record whose item is not in the trash folder.
    async fn untrash_rows(&self, id: Uuid) -> Result<()> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, path FROM nodes WHERE trash_id = $1").bind(id).fetch_all(&self.db).await?;
        for (node, path) in rows {
            // if something else has the path now, park the row under another one; the rescan finds it by inode
            let taken = self.get(&path).await.is_ok();
            let path = if taken { format!("{path} (recovered {node})") } else { path };
            sqlx::query("UPDATE nodes SET path = $2, trash_id = NULL WHERE id = $1").bind(node).bind(path).execute(&self.db).await?;
        }
        sqlx::query("DELETE FROM trash WHERE id = $1").bind(id).execute(&self.db).await?;
        Ok(())
    }

    /// Repairs a crash during trashing or restoring. The rescan that follows puts paths right.
    async fn recover(&self) -> Result<()> {
        let items: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM trash").fetch_all(&self.db).await?;
        for (id,) in items {
            if let Err(e) = self.root.stat(&format!("{TRASH}/{id}"))
                && e.kind() == std::io::ErrorKind::NotFound
            {
                tracing::warn!(%id, "an interrupted trash or restore was found; repairing");
                self.untrash_rows(id).await?;
            }
        }
        // left over from an interrupted purge
        let (entries, _) = self.root.read_dir(TRASH)?;
        for (name, _) in entries {
            let Ok(id) = Uuid::parse_str(&name) else { continue };
            if matches!(self.trash_item(id).await, Err(LibError::NotFound)) {
                self.root.remove_tree(&format!("{TRASH}/{name}"))?;
            }
        }
        Ok(())
    }

    /// Newest first. The caller decides who sees which.
    pub async fn all_trashed(&self) -> Result<Vec<Trashed>> {
        Ok(sqlx::query_as("SELECT id, path, name, is_dir, size, deleted_at FROM trash ORDER BY deleted_at DESC").fetch_all(&self.db).await?)
    }

    /// `home` limits the list to one folder.
    pub async fn trashed(&self, home: &str) -> Result<Vec<Trashed>> {
        Ok(self.all_trashed().await?.into_iter().filter(|t| t.path.starts_with(&format!("{home}/"))).collect())
    }

    pub async fn trash_item(&self, id: Uuid) -> Result<Trashed> {
        sqlx::query_as("SELECT id, path, name, is_dir, size, deleted_at FROM trash WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(LibError::NotFound)
    }

    /// Puts an item back where it was; if that name is taken, as "name (restored)".
    pub async fn restore(&self, id: Uuid) -> Result<String> {
        let _guard = self.lock.lock().await;
        self.thawed(&self.trash_item(id).await?.path).await?;
        let item = self.trash_item(id).await?;
        // the folder it lived in may be gone too
        self.ensure_parents(&item.path).await?;
        let mut target = item.path.clone();
        let mut attempt = 1;
        while self.root.stat(&disk(&target)).is_ok() {
            target = numbered(&item.path, "restored", attempt);
            attempt += 1;
        }
        self.root.rename_new(&format!("{TRASH}/{id}"), &disk(&target))?;
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "UPDATE nodes SET
               path = $3 || substr(path, length($2) + 1),
               parent = CASE WHEN path = $2 THEN $4 ELSE $3 || substr(parent, length($2) + 1) END,
               name = CASE WHEN path = $2 THEN $5 ELSE name END,
               trash_id = NULL
             WHERE trash_id = $1",
        )
        .bind(id)
        .bind(&item.path)
        .bind(&target)
        .bind(parent_of(&target))
        .bind(name_of(&target))
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM trash WHERE id = $1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        record(&self.db, &self.get(&target).await?, "restored", "").await;
        Ok(target)
    }

    /// Deletes a trashed item for good, with its versions.
    pub async fn purge(&self, id: Uuid) -> Result<()> {
        let _guard = self.lock.lock().await;
        self.trash_item(id).await?;
        let versions: Vec<(Uuid,)> =
            sqlx::query_as("SELECT v.id FROM versions v JOIN nodes n ON n.id = v.node_id WHERE n.trash_id = $1")
                .bind(id)
                .fetch_all(&self.db)
                .await?;
        let nodes: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE trash_id = $1").bind(id).fetch_all(&self.db).await?;
        // forgotten first: a crash in between leaves unused data on disk (removed at the next start), never an item
        // that comes back
        let mut tx = self.db.begin().await?;
        sqlx::query("DELETE FROM nodes WHERE trash_id = $1").bind(id).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM trash WHERE id = $1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        match self.root.remove_tree(&format!("{TRASH}/{id}")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        for (v,) in versions {
            let _ = self.root.remove_file(&format!("{VERSIONS}/{v}"));
        }
        for (n,) in nodes {
            let _ = self.root.remove_file(&format!("{SHADOW}/{n}"));
        }
        Ok(())
    }

    pub async fn purge_older_than(&self, days: i32) -> Result<usize> {
        let old: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM trash WHERE deleted_at < now() - make_interval(days => $1)")
            .bind(days)
            .fetch_all(&self.db)
            .await?;
        for (id,) in &old {
            self.purge(*id).await?;
        }
        Ok(old.len())
    }

    pub async fn versions(&self, node: Uuid) -> Result<Vec<Version>> {
        Ok(sqlx::query_as("SELECT id, size, created_at FROM versions WHERE node_id = $1 ORDER BY created_at DESC, id DESC")
            .bind(node)
            .fetch_all(&self.db)
            .await?)
    }

    /// The path (relative to the data folder) holding a version of `node`.
    pub async fn version_path(&self, node: Uuid, version: Uuid) -> Result<String> {
        sqlx::query_as::<_, (Uuid,)>("SELECT id FROM versions WHERE id = $1 AND node_id = $2")
            .bind(version)
            .bind(node)
            .fetch_optional(&self.db)
            .await?
            .ok_or(LibError::NotFound)?;
        Ok(format!("{VERSIONS}/{version}"))
    }

    /// Makes a version current again; what was current becomes a version.
    pub async fn restore_version(&self, node: Uuid, version: Uuid) -> Result<Node> {
        let source = self.version_path(node, version).await?;
        let path = self.by_id(node).await?.path;
        let tmp = format!("{TMP}/{}", Uuid::new_v4());
        let (root, to) = (self.root.clone(), tmp.clone());
        tokio::task::spawn_blocking(move || root.copy_file(&source, &to)).await.map_err(std::io::Error::other)??;
        let _guard = self.lock.lock().await;
        let node = self.commit_locked(&tmp, &path, true).await?;
        record(&self.db, &node, "restored_version", "").await;
        Ok(node)
    }

    async fn insert(&self, path: &str, m: Meta) -> Result<Node> {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO nodes (id, path, parent, name, is_dir, size, ino, mtime_ns, btime_ns) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(id)
            .bind(path)
            .bind(parent_of(path))
            .bind(name_of(path))
            .bind(m.is_dir)
            .bind(m.size)
            .bind(m.ino)
            .bind(m.mtime_ns)
            .bind(m.btime_ns)
            .execute(&self.db)
            .await?;
        self.by_id(id).await
    }

    async fn insert_many(&self, entries: &[(String, Meta)]) -> Result<Vec<Node>> {
        let ids: Vec<Uuid> = entries.iter().map(|_| Uuid::now_v7()).collect();
        let paths: Vec<&str> = entries.iter().map(|e| e.0.as_str()).collect();
        let parents: Vec<&str> = entries.iter().map(|e| parent_of(&e.0)).collect();
        let names: Vec<&str> = entries.iter().map(|e| name_of(&e.0)).collect();
        let dirs: Vec<bool> = entries.iter().map(|e| e.1.is_dir).collect();
        let column = |f: fn(&Meta) -> i64| entries.iter().map(|e| f(&e.1)).collect::<Vec<i64>>();
        Ok(sqlx::query_as(
            "INSERT INTO nodes (id, path, parent, name, is_dir, size, ino, mtime_ns, btime_ns)
             SELECT * FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $5::bool[], $6::bigint[], $7::bigint[], $8::bigint[], $9::bigint[])
             RETURNING id, path, name, is_dir, size, ino, mtime_ns, btime_ns",
        )
        .bind(&ids)
        .bind(&paths)
        .bind(&parents)
        .bind(&names)
        .bind(&dirs)
        .bind(column(|m| m.size))
        .bind(column(|m| m.ino))
        .bind(column(|m| m.mtime_ns))
        .bind(column(|m| m.btime_ns))
        .fetch_all(&self.db)
        .await?)
    }

    async fn update_meta(&self, id: Uuid, m: Meta) -> Result<()> {
        sqlx::query("UPDATE nodes SET is_dir = $2, size = $3, ino = $4, mtime_ns = $5, btime_ns = $6 WHERE id = $1")
            .bind(id)
            .bind(m.is_dir)
            .bind(m.size)
            .bind(m.ino)
            .bind(m.mtime_ns)
            .bind(m.btime_ns)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Keeps a reflink of what a file holds now. Failure only costs the ability to undo an outside edit.
    fn remember(&self, node: &Node) {
        if !self.root.reflinks || node.is_dir {
            return;
        }
        let tmp = format!("{TMP}/{}", Uuid::new_v4());
        let result = self
            .root
            .clone_file(&disk(&node.path), &tmp)
            .and_then(|()| self.root.rename(&tmp, &format!("{SHADOW}/{}", node.id)));
        if let Err(e) = result {
            tracing::warn!(path = %node.path, error = %e, "could not keep a copy of the current state");
        }
    }

    async fn add_version(&self, id: Uuid, node: Uuid, size: i64) -> Result<()> {
        sqlx::query("INSERT INTO versions (id, node_id, size) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(node)
            .bind(size)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn prune_versions(&self, node: Uuid) -> Result<()> {
        let extra: Vec<(Uuid,)> =
            sqlx::query_as("SELECT id FROM versions WHERE node_id = $1 ORDER BY created_at DESC, id DESC OFFSET $2")
                .bind(node)
                .bind(self.keep_versions)
                .fetch_all(&self.db)
                .await?;
        for (id,) in extra {
            let _ = self.root.remove_file(&format!("{VERSIONS}/{id}"));
            sqlx::query("DELETE FROM versions WHERE id = $1").bind(id).execute(&self.db).await?;
        }
        Ok(())
    }

    fn settled(&self, m: &Meta) -> bool {
        if m.is_dir || self.settle.is_zero() {
            return true;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as i64;
        // a timestamp in the future (copied from another machine) counts as settled
        let age = now.saturating_sub(m.mtime_ns);
        age < 0 || age as u128 >= self.settle.as_nanos()
    }

    /// An existing file was edited on the server: its last known content becomes a version.
    async fn outside_edit(&self, node: &Node, meta: Meta) -> Result<()> {
        let shadow = format!("{SHADOW}/{}", node.id);
        if self.root.reflinks
            && let Ok(before) = self.root.stat(&shadow)
            && before.size > 0
        {
            let version = Uuid::now_v7();
            self.root.rename(&shadow, &format!("{VERSIONS}/{version}"))?;
            self.add_version(version, node.id, before.size).await?;
        }
        self.update_meta(node.id, meta).await?;
        self.remember(&Node { size: meta.size, ..node.clone() });
        self.prune_versions(node.id).await
    }

    async fn sync_one(&self, path: &str) -> Result<()> {
        let (Ok(node), Ok(meta)) = (self.get(path).await, self.root.stat(&disk(path))) else { return Ok(()) };
        if !node.is_dir && !meta.is_dir && (node.size, node.ino, node.mtime_ns) != (meta.size, meta.ino, meta.mtime_ns) {
            self.outside_edit(&node, meta).await?;
        }
        Ok(())
    }

    /// Brings the whole index in line with the disk.
    pub async fn scan(&self) -> Result<ScanReport> {
        self.scan_in(None).await
    }

    /// Looks only at these folders (relative to files/; "" is files/ itself), and at everything inside folders that
    /// are new to them.
    pub async fn scan_folders(&self, folders: BTreeSet<String>) -> Result<ScanReport> {
        self.scan_in(Some(folders)).await
    }

    async fn scan_in(&self, scope: Option<BTreeSet<String>>) -> Result<ScanReport> {
        let _guard = self.lock.lock().await;
        if !self.root.has_marker() {
            return Err(LibError::NotMounted);
        }
        let full = scope.is_none();
        let mut report = ScanReport::default();
        let mut known: HashMap<String, Node> = HashMap::new();
        if full {
            let rows: Vec<Node> =
                sqlx::query_as("SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes WHERE trash_id IS NULL")
                    .fetch_all(&self.db)
                    .await?;
            known = rows.into_iter().map(|n| (n.path.clone(), n)).collect();
        }
        // parents come before their contents
        let mut found: Vec<(String, Meta)> = Vec::new();
        let mut queue: Vec<String> = match scope {
            None => vec![String::new()],
            // popped from the end, so reversed: parents first
            Some(folders) => folders.into_iter().rev().collect(),
        };
        let mut visited = HashSet::new();
        // folders we couldn't look into: they must not look emptied
        let mut blind: Vec<String> = Vec::new();
        while let Some(dir) = queue.pop() {
            if !visited.insert(dir.clone()) {
                continue;
            }
            let (entries, unreadable) = match self.root.read_dir(format!("{FILES}/{dir}").trim_end_matches('/')) {
                Ok(listing) => listing,
                Err(e) if dir.is_empty() => return Err(e.into()),
                // gone since the event: its parent reports that
                Err(e) if !full && matches!(e.kind(), std::io::ErrorKind::NotFound) => continue,
                Err(e) => {
                    tracing::warn!(folder = %dir, error = %e, "can't read a folder");
                    report.unreadable += 1;
                    blind.push(format!("{dir}/"));
                    continue;
                }
            };
            report.skipped += unreadable.len();
            let mut here: HashMap<String, Node> = HashMap::new();
            if !full {
                let rows: Vec<Node> = sqlx::query_as(
                    "SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes WHERE parent = $1 AND trash_id IS NULL",
                )
                .bind(&dir)
                .fetch_all(&self.db)
                .await?;
                here = rows.into_iter().map(|n| (n.path.clone(), n)).collect();
            }
            for (name, meta) in entries {
                let path = if dir.is_empty() { name } else { format!("{dir}/{name}") };
                if !valid_rel(&path) {
                    report.skipped += 1;
                    continue;
                }
                // a partial scan only goes into folders that are new here
                if meta.is_dir && (full || here.get(&path).is_none_or(|n| !n.is_dir || n.ino != meta.ino)) {
                    queue.push(path.clone());
                }
                found.push((path, meta));
            }
            known.extend(here);
            tokio::task::yield_now().await;
        }
        if !full {
            // what was inside a folder that is no longer where it was
            let present: HashSet<&str> = found.iter().map(|(p, _)| p.as_str()).collect();
            let gone: Vec<String> =
                known.values().filter(|n| n.is_dir && !present.contains(n.path.as_str())).map(|n| n.path.clone()).collect();
            for dir in gone {
                let rows: Vec<Node> = sqlx::query_as(
                    "SELECT id, path, name, is_dir, size, ino, mtime_ns, btime_ns FROM nodes
                     WHERE starts_with(path, $1 || '/') AND trash_id IS NULL",
                )
                .bind(&dir)
                .fetch_all(&self.db)
                .await?;
                known.extend(rows.into_iter().map(|n| (n.path.clone(), n)));
            }
        }
        known.retain(|path, _| !blind.iter().any(|b| path.starts_with(b)));

        let mut new = Vec::new();
        let mut replaced = Vec::new();
        for (path, meta) in found {
            match known.remove(&path) {
                Some(node) if node.is_dir == meta.is_dir => {
                    if (node.size, node.ino, node.mtime_ns) == (meta.size, meta.ino, meta.mtime_ns) {
                        if node.btime_ns == 0 && meta.btime_ns != 0 {
                            self.update_meta(node.id, meta).await?;
                        }
                        continue;
                    }
                    if meta.is_dir {
                        self.update_meta(node.id, meta).await?;
                    } else if self.settled(&meta) {
                        self.outside_edit(&node, meta).await?;
                        record_server(&self.db, &node, "updated").await;
                        report.changed += 1;
                    } else {
                        report.unsettled += 1;
                    }
                }
                // a file replaced by a folder of the same name, or the reverse
                Some(node) => {
                    replaced.push(node);
                    new.push((path, meta));
                }
                None => new.push((path, meta)),
            }
        }
        if !replaced.is_empty() {
            self.trash_removed(replaced).await?;
        }

        // what disappeared, by inode: the same inode under a new name is a move, and keeps its history
        let mut gone: HashMap<i64, Node> = known.into_values().map(|n| (n.ino, n)).collect();
        let mut fresh: Vec<(String, Meta)> = Vec::new();
        for (path, meta) in new {
            // a parent folder's move may already have carried this entry along
            if report.moved > 0 && self.get(&path).await.is_ok() {
                continue;
            }
            let same = |old: &Node| {
                // inode numbers are reused: the creation time tells a moved item from a new one
                old.is_dir == meta.is_dir
                    && (old.btime_ns == 0 || meta.btime_ns == 0 || old.btime_ns == meta.btime_ns)
                    && (meta.is_dir || (old.size, old.mtime_ns) == (meta.size, meta.mtime_ns))
            };
            match gone.remove(&meta.ino) {
                Some(old) if same(&old) => {
                    // the row may have moved with its parent since `gone` was read
                    let current = self.by_id(old.id).await?.path;
                    self.move_rows(&current, &path).await?;
                    record_server(&self.db, &self.get(&path).await?, "moved").await;
                    report.moved += 1;
                }
                other => {
                    if let Some(old) = other {
                        gone.insert(old.ino, old);
                    }
                    if !self.settled(&meta) {
                        report.unsettled += 1;
                        continue;
                    }
                    fresh.push((path, meta));
                }
            }
        }
        for batch in fresh.chunks(1000) {
            for node in self.insert_many(batch).await? {
                self.remember(&node);
                // not the thousands found by the first look at a folder
                if !full {
                    record_server(&self.db, &node, "added").await;
                }
                report.added += 1;
            }
        }
        let mut removed = Vec::new();
        for node in gone.into_values() {
            // skip rows that moved with their parent folder
            if let Ok(current) = self.by_id(node.id).await
                && self.root.stat(&disk(&current.path)).is_err()
            {
                removed.push(current);
            }
        }
        report.removed = removed.len();
        self.trash_removed(removed).await?;
        Ok(report)
    }

    /// Removed on the server (not through Cloudy). What Cloudy still has of it goes to the trash: with reflinks the
    /// last state of every file, otherwise the newest earlier version. One trash item per topmost removed path.
    async fn trash_removed(&self, mut removed: Vec<Node>) -> Result<()> {
        removed.sort_by(|a, b| a.path.cmp(&b.path));
        let mut items: Vec<(Node, Vec<Node>)> = Vec::new();
        for node in removed {
            match items.iter_mut().find(|(top, _)| node.path.starts_with(&format!("{}/", top.path))) {
                Some((_, inside)) => inside.push(node),
                None => items.push((node, Vec::new())),
            }
        }
        for (top, inside) in items {
            self.trash_one_removed(top, inside).await?;
        }
        Ok(())
    }

    async fn trash_one_removed(&self, top: Node, inside: Vec<Node>) -> Result<()> {
        let id = Uuid::now_v7();
        let base = format!("{TRASH}/{id}");
        let mut size = 0i64;
        let mut kept = Vec::new();
        let mut lost = Vec::new();
        for node in std::iter::once(&top).chain(&inside) {
            let at = format!("{base}{}", &node.path[top.path.len()..]);
            if node.is_dir {
                match self.root.mkdir(&at) {
                    Ok(()) => kept.push(node.id),
                    Err(_) => lost.push(node.id),
                }
                continue;
            }
            let shadow = format!("{SHADOW}/{}", node.id);
            let newest: Option<(Uuid, i64)> =
                sqlx::query_as("SELECT id, size FROM versions WHERE node_id = $1 ORDER BY created_at DESC, id DESC LIMIT 1")
                    .bind(node.id)
                    .fetch_optional(&self.db)
                    .await?;
            let saved = if let Ok(meta) = self.root.stat(&shadow)
                && self.root.rename(&shadow, &at).is_ok()
            {
                Some(meta.size)
            } else if let Some((version, length)) = newest
                && self.root.hard_link(&format!("{VERSIONS}/{version}"), &at).is_ok()
            {
                Some(length)
            } else {
                None
            };
            match saved {
                Some(length) => {
                    size += length;
                    kept.push(node.id);
                }
                None => lost.push(node.id),
            }
        }
        for node in lost {
            let _ = self.root.remove_file(&format!("{SHADOW}/{node}"));
            sqlx::query("DELETE FROM nodes WHERE id = $1").bind(node).execute(&self.db).await?;
        }
        // nothing of it survives
        if self.root.stat(&base).is_err() {
            return Ok(());
        }
        let mut tx = self.db.begin().await?;
        sqlx::query("INSERT INTO trash (id, path, name, is_dir, size) VALUES ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(&top.path)
            .bind(&top.name)
            .bind(top.is_dir)
            .bind(size)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE nodes SET trash_id = $2 WHERE id = ANY($1)").bind(&kept).bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        if kept.contains(&top.id) {
            record_server(&self.db, &top, "deleted").await;
        }
        Ok(())
    }
}

/// "a/b.txt" -> "a/b (restored).txt", then "(restored 2)" (or "(1)" without a word), within the name length limit.
fn numbered(path: &str, word: &str, attempt: u32) -> String {
    let name = name_of(path);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 20 => name.split_at(i),
        _ => (name, ""),
    };
    let tag = match (word, attempt) {
        ("", n) => format!(" ({n})"),
        (w, 1) => format!(" ({w})"),
        (w, n) => format!(" ({w} {n})"),
    };
    let mut keep = stem.len().min(crate::storage::MAX_NAME_BYTES - tag.len() - ext.len());
    while !stem.is_char_boundary(keep) {
        keep -= 1;
    }
    let new = format!("{}{tag}{ext}", &stem[..keep]);
    match parent_of(path) {
        "" => new,
        p => format!("{p}/{new}"),
    }
}
