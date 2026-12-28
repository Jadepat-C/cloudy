//! Who may do what. Every route that touches a file goes through here.
//!
//! A person has everything in their own folder. Anything else comes from grants on the item or a folder above it.
//! Team folders live in `Shared/<name>` (no username has a capital) and are only reachable through grants.

use uuid::Uuid;

use crate::{
    api::App,
    auth::User,
    error::{AppError, AppResult, bad, forbidden, not_found},
    library::Node,
    storage::valid_rel,
};

pub const TEAM: &str = "Shared";

/// See the listing.
pub const READ: u8 = 1;
/// Get the content.
pub const DOWNLOAD: u8 = 2;
/// Change what is in a file that exists.
pub const WRITE: u8 = 4;
/// Give others access.
pub const SHARE: u8 = 8;
/// Comment on documents without changing them.
pub const COMMENT: u8 = 16;
/// Add files and folders, rename, move and delete.
pub const MANAGE: u8 = 32;
pub const ALL: u8 = READ | DOWNLOAD | WRITE | SHARE | COMMENT | MANAGE;

pub const NAMES: [(&str, u8); 6] =
    [("read", READ), ("download", DOWNLOAD), ("comment", COMMENT), ("write", WRITE), ("manage", MANAGE), ("share", SHARE)];

pub fn to_bits(names: &[String]) -> u8 {
    NAMES.iter().filter(|(n, _)| names.iter().any(|x| x == n)).fold(0, |a, (_, b)| a | b)
}

pub fn to_names(bits: u8) -> Vec<&'static str> {
    NAMES.iter().filter(|(_, b)| bits & b != 0).map(|(n, _)| *n).collect()
}

/// The folder that owns a path: a person's, or a team folder.
pub fn top_of(path: &str) -> &str {
    let mut ends = path.match_indices('/').map(|(i, _)| i);
    let first = ends.next();
    match first {
        Some(i) if &path[..i] == TEAM => &path[..ends.next().unwrap_or(path.len())],
        Some(i) => &path[..i],
        None => path,
    }
}

pub fn is_under(path: &str, folder: &str) -> bool {
    path == folder || path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// What someone may do right now: their rights, less any writing under a view-only lock.
pub async fn access(app: &App, u: &User, path: &str) -> AppResult<u8> {
    let have = granted(app, u, path).await?;
    if have & (WRITE | COMMENT | MANAGE) != 0 && app.lib.frozen(path).await? {
        return Ok(have & !(WRITE | COMMENT | MANAGE));
    }
    Ok(have)
}

/// Their rights as given, whatever is locked: for handing them on, and for what a lock doesn't take away.
pub async fn granted(app: &App, u: &User, path: &str) -> AppResult<u8> {
    if is_under(path, &u.username) {
        return Ok(ALL);
    }
    // nobody else gets at a private folder, however they came by rights on something around it
    if crate::private::is_private(path) {
        return Ok(0);
    }
    let rows: Vec<(Vec<String>,)> = sqlx::query_as(
        "SELECT g.perms FROM grants g JOIN nodes n ON n.id = g.node_id
         WHERE n.trash_id IS NULL AND (n.path = $2 OR starts_with($2, n.path || '/'))
           AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))",
    )
    .bind(u.id)
    .bind(path)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.iter().fold(0, |a, (names,)| a | to_bits(names)))
}

/// "Not found" for what someone may not even see; "forbidden" for what they see but may not do.
pub async fn require(app: &App, u: &User, path: &str, need: u8) -> AppResult<u8> {
    let have = access(app, u, path).await?;
    if have & READ == 0 {
        return Err(not_found());
    }
    if have & need != need {
        // say it is the lock, when that is all that stands in the way
        let locked = granted(app, u, path).await? & need == need;
        return Err(if locked { crate::library::LibError::ViewOnly.into() } else { forbidden() });
    }
    Ok(have)
}

/// What putting content at `path` takes: changing a file that is there, or adding one that isn't.
pub async fn saving(app: &App, path: &str) -> u8 {
    if app.lib.get(path).await.is_ok() { WRITE } else { MANAGE }
}

/// A place as the browser names it: a root (a shared item's id, or none for the person's own folder) and a path
/// inside it.
pub struct Place {
    pub path: String,
    base: String,
}

impl Place {
    /// The browser's name for something at or under the same root.
    pub fn relative(&self, path: &str) -> String {
        path.strip_prefix(&self.base).map(|p| p.trim_start_matches('/')).unwrap_or("").to_string()
    }

    /// The root itself can't be moved or deleted from inside it.
    pub fn inside(self) -> AppResult<Place> {
        if self.path == self.base { Err(bad("bad_name")) } else { Ok(self) }
    }
}

pub async fn place(app: &App, u: &User, root: Option<Uuid>, rel: &str) -> AppResult<Place> {
    if !rel.is_empty() && !valid_rel(rel) {
        return Err(bad("bad_name"));
    }
    let base = match root {
        None => u.username.clone(),
        Some(id) => {
            let n = app.lib.by_id(id).await?;
            require(app, u, &n.path, READ).await?;
            n.path
        }
    };
    let path = if rel.is_empty() { base.clone() } else { format!("{base}/{rel}") };
    Ok(Place { path, base })
}

/// A node by id, if this person may do `need` with it.
pub async fn node(app: &App, u: &User, id: Uuid, need: u8) -> AppResult<Node> {
    let n = app.lib.by_id(id).await?;
    require(app, u, &n.path, need).await?;
    Ok(n)
}

/// How to open a node: (root, path inside it). None if this person can't reach it.
pub async fn locate(app: &App, u: &User, n: &Node) -> AppResult<Option<(Option<Uuid>, String)>> {
    if is_under(&n.path, &u.username) {
        return Ok(Some((None, n.path.strip_prefix(&u.username).unwrap_or("").trim_start_matches('/').to_string())));
    }
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT n.id, n.path FROM grants g JOIN nodes n ON n.id = g.node_id
         WHERE n.trash_id IS NULL AND (n.path = $2 OR starts_with($2, n.path || '/'))
           AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))
         ORDER BY length(n.path) LIMIT 1",
    )
    .bind(u.id)
    .bind(&n.path)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|(id, base)| (Some(id), n.path.strip_prefix(&base).unwrap_or("").trim_start_matches('/').to_string())))
}

/// Room left in the folder that owns `path`, if it has a limit. Counts files, earlier versions, trash and uploads
/// still in progress (other than `except`).
pub async fn room(app: &App, path: &str, except: Option<Uuid>) -> AppResult<Option<u64>> {
    let top = top_of(path);
    let Some((limit,)): Option<(i64,)> = sqlx::query_as("SELECT bytes FROM quotas WHERE top = $1").bind(top).fetch_optional(&app.db).await? else {
        return Ok(None);
    };
    let (used,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(size), 0) FROM nodes WHERE starts_with(path, $1 || '/') AND trash_id IS NULL)::bigint
              + (SELECT COALESCE(sum(size), 0) FROM trash WHERE starts_with(path, $1 || '/'))::bigint
              + (SELECT COALESCE(sum(v.size), 0) FROM versions v JOIN nodes n ON n.id = v.node_id WHERE starts_with(n.path, $1 || '/'))::bigint
              + (SELECT COALESCE(sum(length), 0) FROM uploads WHERE starts_with(target, $1 || '/') AND id IS DISTINCT FROM $2)::bigint",
    )
    .bind(top)
    .bind(except)
    .fetch_one(&app.db)
    .await?;
    Ok(Some(limit.saturating_sub(used).max(0) as u64))
}

/// Refuses something that would not fit on the disk or in the folder's limit.
pub async fn fits(app: &App, path: &str, bytes: u64, except: Option<Uuid>) -> AppResult<()> {
    let full = || AppError::Code(axum::http::StatusCode::PAYLOAD_TOO_LARGE, "storage_full");
    if bytes > i64::MAX as u64 || bytes > app.free_space()? {
        return Err(full());
    }
    if room(app, path, except).await?.is_some_and(|r| bytes > r) {
        return Err(full());
    }
    Ok(())
}

/// Moves something into another owner's folder. An owner's own things are simply moved, and lose their shares and
/// links; anyone else leaves the original in the owner's trash and gets a copy.
pub async fn move_out(app: &App, u: &User, from: &str, to: &str) -> AppResult<()> {
    if is_under(from, &u.username) {
        app.lib.rename(from, to).await?;
        return drop_shares(app, to).await;
    }
    // copying can take far longer than a rename: a closed tab must not leave it half done
    let (lib, from, to) = (app.lib.clone(), from.to_string(), to.to_string());
    crate::activity::detached(async move { lib.hand_over(&from, &to).await }).await.map_err(anyhow::Error::from)??;
    Ok(())
}

/// Something moved to another owner takes no shares or links with it.
pub async fn drop_shares(app: &App, path: &str) -> AppResult<()> {
    for sql in [
        "DELETE FROM grants WHERE node_id IN (SELECT id FROM nodes WHERE (path = $1 OR starts_with(path, $1 || '/')) AND trash_id IS NULL)",
        "DELETE FROM links WHERE node_id IN (SELECT id FROM nodes WHERE (path = $1 OR starts_with(path, $1 || '/')) AND trash_id IS NULL)",
    ] {
        sqlx::query(sql).bind(path).execute(&app.db).await?;
    }
    Ok(())
}
