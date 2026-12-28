//! Sharing with people and groups, team folders, quotas, public links (management), favourites and tags.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    access::{self, READ, SHARE, TEAM, to_bits, to_names, top_of},
    activity, inbox,
    public,
    api::App,
    auth::{Auth, User, hash_password, random_token, token_hash},
    error::{AppResult, bad, conflict, forbidden, not_found},
    library::Node,
    storage::{FILES, valid_name},
};

fn admin(u: &User) -> AppResult<()> {
    if u.is_admin { Ok(()) } else { Err(forbidden()) }
}

async fn user_id(app: &App, name: &str) -> AppResult<Uuid> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE username = $1 AND NOT disabled").bind(name).fetch_optional(&app.db).await?;
    row.map(|r| r.0).ok_or_else(|| bad("no_such_user"))
}

async fn group_id(app: &App, name: &str) -> AppResult<Uuid> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM groups WHERE name = $1").bind(name).fetch_optional(&app.db).await?;
    row.map(|r| r.0).ok_or_else(|| bad("no_such_group"))
}

fn item(n: &Node, root: Option<Uuid>, path: String, perms: u8) -> Value {
    json!({ "id": n.id, "root": root, "path": path, "name": n.name, "is_dir": n.is_dir, "size": n.size,
            "modified": n.mtime_ns / 1_000_000, "perms": to_names(perms) })
}

/// The files this person can see that arrived or changed here last, newest first.
pub async fn recent(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    // one's own folder and what has been shared
    let mut reach: Vec<(String,)> = sqlx::query_as(
        "SELECT s.path FROM grants g JOIN nodes s ON s.id = g.node_id
         WHERE s.trash_id IS NULL AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))",
    )
    .bind(u.id)
    .fetch_all(&app.db)
    .await?;
    reach.push((u.username.clone(),));
    let reach: Vec<String> = reach.into_iter().map(|r| r.0).collect();
    // ~>=~ and ~<~ compare bytes, which the index is kept in: everything from "p/" up to "p0" is inside p
    let rows: Vec<(Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "WITH found AS MATERIALIZED (
             SELECT n.id, n.changed_at FROM unnest($1::text[]) AS r(p)
             JOIN nodes n ON n.trash_id IS NULL AND (n.path = r.p OR (n.path ~>=~ (r.p || '/') AND n.path ~<~ (r.p || '0')))
             WHERE NOT n.is_dir AND NOT starts_with(n.path, $2 || '/Private.encrypted/'))
         SELECT DISTINCT id, changed_at FROM found ORDER BY changed_at DESC, id DESC LIMIT 100",
    )
    .bind(&reach)
    .bind(&u.username)
    .fetch_all(&app.db)
    .await?;
    let mut out = Vec::new();
    for (id, changed) in rows {
        let Ok(n) = app.lib.by_id(id).await else { continue };
        let perms = access::access(&app, &u, &n.path).await?;
        if perms & READ == 0 {
            continue;
        }
        if let Some((root, path)) = access::locate(&app, &u, &n).await? {
            let mut v = item(&n, root, path, perms);
            v["changed"] = changed.timestamp_millis().into();
            let owner = top_of(&n.path);
            if owner != u.username {
                v["owner"] = if owner.starts_with(TEAM) { Value::Null } else { owner.into() };
            }
            out.push(v);
        }
    }
    Ok(Json(Value::Array(out)))
}

/// Everything others (or a team folder) have given this person.
pub async fn shared_with_me(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT n.id FROM grants g JOIN nodes n ON n.id = g.node_id
         WHERE n.trash_id IS NULL AND (g.user_id = $1 OR g.group_id IN (SELECT group_id FROM group_members WHERE user_id = $1))",
    )
    .bind(u.id)
    .fetch_all(&app.db)
    .await?;
    let mut out = Vec::new();
    for (id,) in rows {
        let n = app.lib.by_id(id).await?;
        if access::is_under(&n.path, &u.username) {
            continue;
        }
        let perms = access::access(&app, &u, &n.path).await?;
        let owner = top_of(&n.path);
        let mut v = item(&n, Some(n.id), String::new(), perms);
        v["owner"] = if owner.starts_with(TEAM) { Value::Null } else { owner.into() };
        out.push(v);
    }
    out.sort_by_key(|v| v["name"].as_str().unwrap_or("").to_lowercase());
    Ok(Json(Value::Array(out)))
}

pub async fn grants(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>) -> AppResult<Json<Value>> {
    access::node(&app, &u, node, SHARE).await?;
    let rows: Vec<(Uuid, Option<String>, Option<String>, Vec<String>, Option<String>)> = sqlx::query_as(
        "SELECT g.id, u.username, gr.name, g.perms, ro.name FROM grants g
         LEFT JOIN users u ON u.id = g.user_id LEFT JOIN groups gr ON gr.id = g.group_id LEFT JOIN roles ro ON ro.id = g.role_id
         WHERE g.node_id = $1 ORDER BY u.username, gr.name",
    )
    .bind(node)
    .fetch_all(&app.db)
    .await?;
    let links: Vec<(Uuid, String, String, bool, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT id, access, name, password_hash IS NOT NULL, expires_at FROM links WHERE node_id = $1 ORDER BY created_at",
    )
    .bind(node)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({
        "grants": rows.into_iter().map(|(id, user, group, perms, role)| json!({ "id": id, "user": user, "group": group, "perms": perms, "role": role })).collect::<Vec<_>>(),
        "links": links.into_iter().map(|(id, access, name, password, expires)| json!({ "id": id, "access": access, "name": name, "password": password, "expires": expires.map(|e| e.timestamp_millis()) })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct GrantReq {
    user: Option<String>,
    group: Option<String>,
    #[serde(default)]
    perms: Vec<String>,
    /// A custom role, instead of `perms`.
    role: Option<Uuid>,
}

/// Answers the rights actually given.
async fn put_grant(app: &App, by: &User, node: &Node, r: &GrantReq, limit: u8) -> AppResult<Vec<&'static str>> {
    // one's own folder as a whole holds the private one
    if node.path == by.username || crate::private::is_private(&node.path) {
        return Err(bad("cant_share_this"));
    }
    let (user, group) = match (&r.user, &r.group) {
        (Some(name), None) => (Some(user_id(app, name).await?), None),
        (None, Some(name)) => (None, Some(group_id(app, name).await?)),
        _ => return Err(bad("bad_request")),
    };
    let asked = match r.role {
        Some(id) => {
            let (names,): (Vec<String>,) = sqlx::query_as("SELECT perms FROM roles WHERE id = $1").bind(id).fetch_optional(&app.db).await?.ok_or_else(|| bad("no_such_role"))?;
            to_bits(&names)
        }
        None => to_bits(&r.perms),
    };
    // nobody hands out more than they have
    let perms = asked & limit;
    if perms & READ == 0 {
        return Err(bad("bad_request"));
    }
    let names: Vec<String> = to_names(perms).into_iter().map(String::from).collect();
    sqlx::query(
        "INSERT INTO grants (id, node_id, user_id, group_id, perms, role_id, ceiling) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (node_id, user_id, group_id) DO UPDATE SET perms = $5, role_id = $6, ceiling = $7",
    )
    .bind(Uuid::now_v7())
    .bind(node.id)
    .bind(user)
    .bind(group)
    .bind(names)
    .bind(r.role)
    .bind(to_names(limit))
    .execute(&app.db)
    .await?;
    let with = r.user.as_deref().or(r.group.as_deref()).unwrap_or_default();
    activity::record(&app.db, node, "shared", with).await;
    let people: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE id = $1 UNION SELECT user_id FROM group_members WHERE group_id = $2")
        .bind(user)
        .bind(group)
        .fetch_all(&app.db)
        .await?;
    for (id,) in people {
        if id != by.id {
            inbox::tell(app, id, "shared", &by.username, node).await?;
        }
    }
    Ok(to_names(perms))
}

pub async fn add_grant(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<GrantReq>) -> AppResult<Json<Value>> {
    // admins manage who is in a team folder, without needing to be in it
    let n = app.lib.by_id(node).await?;
    let limit = if u.is_admin && top_of(&n.path) == n.path && n.path.starts_with("Shared/") {
        access::ALL
    } else {
        access::require(&app, &u, &n.path, SHARE).await?;
        // a view-only lock doesn't lower what may be given: it lifts again
        access::granted(&app, &u, &n.path).await?
    };
    let given = put_grant(&app, &u, &n, &r, limit).await?;
    let whom = r.user.clone().unwrap_or_else(|| format!("group {}", r.group.as_deref().unwrap_or_default()));
    crate::audit::log(&app.db, "share_added", &n.path, &format!("with {whom}: {}", given.join(", "))).await;
    Ok(Json(json!({ "ok": true })))
}

async fn may_manage(app: &App, u: &User, node: Uuid) -> AppResult<()> {
    let n = app.lib.by_id(node).await?;
    if !(u.is_admin && n.path.starts_with("Shared/")) {
        access::require(app, u, &n.path, SHARE).await?;
    }
    Ok(())
}

pub async fn remove_grant(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let (node,): (Uuid,) = sqlx::query_as("SELECT node_id FROM grants WHERE id = $1").bind(id).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    may_manage(&app, &u, node).await?;
    let (path, whom): (String, String) = sqlx::query_as(
        "SELECT n.path, COALESCE(u.username, 'group ' || g.name, '') FROM grants x JOIN nodes n ON n.id = x.node_id
         LEFT JOIN users u ON u.id = x.user_id LEFT JOIN groups g ON g.id = x.group_id WHERE x.id = $1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    sqlx::query("DELETE FROM grants WHERE id = $1").bind(id).execute(&app.db).await?;
    crate::audit::log(&app.db, "share_removed", &path, &format!("from {whom}")).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct LinkReq {
    #[serde(default = "download")]
    access: String,
    /// for the owner's list; visitors don't see it
    #[serde(default)]
    name: String,
    #[serde(default)]
    password: String,
    days: Option<i32>,
}

fn download() -> String {
    "download".into()
}

/// The item, if this person may offer it through a link of this level: handing something out takes having it.
async fn linkable(app: &App, u: &User, node: Uuid, level: &str) -> AppResult<Node> {
    if !public::LEVELS.contains(&level) {
        return Err(bad("bad_request"));
    }
    let n = access::node(app, u, node, SHARE | public::rights(level)).await?;
    if n.path == u.username || crate::private::is_private(&n.path) {
        return Err(bad("cant_share_this"));
    }
    let document = n.name.rsplit_once('.').is_some_and(|(_, e)| ["docx", "xlsx", "pptx"].contains(&e.to_ascii_lowercase().as_str()));
    // adding needs a folder; of single files only documents can be changed in the browser
    if !n.is_dir && (level == "upload" || level == "contribute" || (level == "edit" && !document)) {
        return Err(bad("not_a_folder"));
    }
    Ok(n)
}

pub async fn add_link(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<LinkReq>) -> AppResult<Json<Value>> {
    let n = linkable(&app, &u, node, &r.access).await?;
    let name = r.name.trim();
    if name.chars().count() > 100 || r.days.is_some_and(|d| !(1..=3650).contains(&d)) {
        return Err(bad("bad_request"));
    }
    let password = if r.password.is_empty() { None } else { Some(hash_password(r.password).await?) };
    let token = random_token();
    sqlx::query(
        "INSERT INTO links (id, token_hash, node_id, created_by, access, name, password_hash, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(days => $8))",
    )
    .bind(Uuid::now_v7())
    .bind(token_hash(&token))
    .bind(node)
    .bind(u.id)
    .bind(&r.access)
    .bind(name)
    .bind(password)
    .bind(r.days)
    .execute(&app.db)
    .await?;
    activity::record(&app.db, &n, "link_created", "").await;
    crate::audit::log(&app.db, "link_created", &n.path, &r.access).await;
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
pub struct LinkChange {
    access: String,
}

/// Changes what an existing link allows. Its address, password and end date stay.
pub async fn change_link(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>, Json(r): Json<LinkChange>) -> AppResult<Json<Value>> {
    let (node,): (Uuid,) = sqlx::query_as("SELECT node_id FROM links WHERE id = $1").bind(id).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    let n = linkable(&app, &u, node, &r.access).await?;
    // it now rests on the rights of the person who set this level
    sqlx::query("UPDATE links SET access = $2, created_by = $3 WHERE id = $1").bind(id).bind(&r.access).bind(u.id).execute(&app.db).await?;
    crate::audit::log(&app.db, "link_changed", &n.path, &r.access).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove_link(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let (node,): (Uuid,) = sqlx::query_as("SELECT node_id FROM links WHERE id = $1").bind(id).fetch_optional(&app.db).await?.ok_or_else(not_found)?;
    let n = access::node(&app, &u, node, SHARE).await?;
    sqlx::query("DELETE FROM links WHERE id = $1").bind(id).execute(&app.db).await?;
    crate::audit::log(&app.db, "link_removed", &n.path, "").await;
    Ok(Json(json!({ "ok": true })))
}

// Groups and team folders (admin).

pub async fn groups(State(app): State<App>, Auth(_): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT g.name, COALESCE(array_agg(u.username ORDER BY u.username) FILTER (WHERE u.id IS NOT NULL), '{}')
         FROM groups g LEFT JOIN group_members m ON m.group_id = g.id LEFT JOIN users u ON u.id = m.user_id
         GROUP BY g.name ORDER BY g.name",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows.into_iter().map(|(name, members)| json!({ "name": name, "members": members })).collect()))
}

#[derive(Deserialize)]
pub struct GroupReq {
    name: String,
    members: Vec<String>,
}

/// Creates a group or sets who is in it.
pub async fn put_group(State(app): State<App>, Auth(u): Auth, Json(r): Json<GroupReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let name = r.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(bad("bad_name"));
    }
    let mut ids = Vec::new();
    for m in &r.members {
        ids.push(user_id(&app, m).await?);
    }
    sqlx::query("INSERT INTO groups (id, name) VALUES ($1, $2) ON CONFLICT (name) DO NOTHING").bind(Uuid::now_v7()).bind(name).execute(&app.db).await?;
    let group = group_id(&app, name).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM group_members WHERE group_id = $1").bind(group).execute(&mut *tx).await?;
    for id in ids {
        sqlx::query("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(group).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    crate::audit::log(&app.db, "group_saved", name, &r.members.join(", ")).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove_group(State(app): State<App>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<Json<Value>> {
    admin(&u)?;
    sqlx::query("DELETE FROM groups WHERE name = $1").bind(&name).execute(&app.db).await?;
    crate::audit::log(&app.db, "group_deleted", &name, "").await;
    Ok(Json(json!({ "ok": true })))
}

/// Team folders and people's folders with their limits (admin).
pub async fn spaces(State(app): State<App>, Auth(u): Auth) -> AppResult<Json<Value>> {
    admin(&u)?;
    let teams: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM nodes WHERE parent = $1 AND is_dir AND trash_id IS NULL ORDER BY name")
        .bind(TEAM)
        .fetch_all(&app.db)
        .await?;
    let quotas: Vec<(String, i64)> = sqlx::query_as("SELECT top, bytes FROM quotas").fetch_all(&app.db).await?;
    Ok(Json(json!({
        "teams": teams.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "quotas": quotas.into_iter().map(|(top, bytes)| json!({ "top": top, "bytes": bytes })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct TeamReq {
    name: String,
}

pub async fn add_team(State(app): State<App>, Auth(u): Auth, Json(r): Json<TeamReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let name = r.name.trim();
    if !valid_name(name) {
        return Err(bad("bad_name"));
    }
    if app.lib.root.stat(&format!("{FILES}/{TEAM}")).is_err() {
        app.lib.mkdir(TEAM).await?;
    }
    let n = app.lib.mkdir(&format!("{TEAM}/{name}")).await?;
    // whoever makes it starts as its manager
    let perms: Vec<String> = to_names(access::ALL).into_iter().map(String::from).collect();
    put_grant(&app, &u, &n, &GrantReq { user: Some(u.username.clone()), group: None, perms, role: None }, access::ALL).await?;
    crate::audit::log(&app.db, "team_created", &n.path, "").await;
    Ok(Json(json!({ "id": n.id })))
}

#[derive(Deserialize)]
pub struct QuotaReq {
    top: String,
    /// none = no limit
    bytes: Option<i64>,
}

pub async fn set_quota(State(app): State<App>, Auth(u): Auth, Json(r): Json<QuotaReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    match r.bytes {
        Some(b) if b >= 0 => {
            sqlx::query("INSERT INTO quotas (top, bytes) VALUES ($1, $2) ON CONFLICT (top) DO UPDATE SET bytes = $2")
                .bind(&r.top)
                .bind(b)
                .execute(&app.db)
                .await?;
        }
        Some(_) => return Err(bad("bad_request")),
        None => {
            sqlx::query("DELETE FROM quotas WHERE top = $1").bind(&r.top).execute(&app.db).await?;
        }
    }
    crate::audit::log(&app.db, "quota_set", &r.top, &r.bytes.map_or("no limit".to_string(), |b| format!("{b} bytes"))).await;
    Ok(Json(json!({ "ok": true })))
}

// Favourites and tags are each person's own.

#[derive(Deserialize)]
pub struct MarkReq {
    favourite: Option<bool>,
    tags: Option<Vec<String>>,
}

pub async fn mark(State(app): State<App>, Auth(u): Auth, Path(node): Path<Uuid>, Json(r): Json<MarkReq>) -> AppResult<Json<Value>> {
    access::node(&app, &u, node, READ).await?;
    if let Some(f) = r.favourite {
        let sql = if f {
            "INSERT INTO favourites (user_id, node_id) VALUES ($1, $2) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM favourites WHERE user_id = $1 AND node_id = $2"
        };
        sqlx::query(sql).bind(u.id).bind(node).execute(&app.db).await?;
    }
    if let Some(tags) = r.tags {
        if tags.len() > crate::tags::PER_FILE as usize {
            return Err(bad("too_many_tags"));
        }
        let mut tx = app.db.begin().await?;
        sqlx::query("DELETE FROM tags WHERE user_id = $1 AND node_id = $2").bind(u.id).bind(node).execute(&mut *tx).await?;
        for t in tags {
            let name = crate::tags::ensure(&mut tx, u.id, crate::tags::clean(&t)?).await?;
            sqlx::query("INSERT INTO tags (user_id, node_id, tag) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
                .bind(u.id)
                .bind(node)
                .bind(name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct MarkedQuery {
    #[serde(default)]
    tag: String,
}

/// Favourites, or everything with a tag.
pub async fn marked(State(app): State<App>, Auth(u): Auth, Query(q): Query<MarkedQuery>) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid,)> = if q.tag.is_empty() {
        sqlx::query_as("SELECT node_id FROM favourites WHERE user_id = $1").bind(u.id).fetch_all(&app.db).await?
    } else {
        sqlx::query_as("SELECT node_id FROM tags WHERE user_id = $1 AND tag = $2").bind(u.id).bind(&q.tag).fetch_all(&app.db).await?
    };
    let mut out = Vec::new();
    for (id,) in rows {
        let Ok(n) = app.lib.by_id(id).await else { continue };
        // access may have been taken away since it was marked
        let perms = access::access(&app, &u, &n.path).await?;
        if perms & READ == 0 {
            continue;
        }
        if let Some((root, path)) = access::locate(&app, &u, &n).await? {
            out.push(item(&n, root, path, perms));
        }
    }
    out.sort_by_key(|v| v["name"].as_str().unwrap_or("").to_lowercase());
    Ok(Json(Value::Array(out)))
}

// ---------- custom roles ----------

/// Everyone who can share picks from these.
pub async fn roles(State(app): State<App>, Auth(_): Auth) -> AppResult<Json<Value>> {
    let rows: Vec<(Uuid, String, Vec<String>)> = sqlx::query_as("SELECT id, name, perms FROM roles ORDER BY name").fetch_all(&app.db).await?;
    Ok(Json(rows.into_iter().map(|(id, name, perms)| json!({ "id": id, "name": name, "perms": perms })).collect()))
}

#[derive(Deserialize)]
pub struct RoleReq {
    id: Option<Uuid>,
    name: String,
    perms: Vec<String>,
}

/// A new role, or a change to one, which changes what everyone holding it can do.
pub async fn put_role(State(app): State<App>, Auth(u): Auth, Json(r): Json<RoleReq>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let name = r.name.trim();
    let bits = to_bits(&r.perms);
    if name.is_empty() || name.chars().count() > 40 || bits & READ == 0 {
        return Err(bad("bad_request"));
    }
    let perms: Vec<String> = to_names(bits).into_iter().map(String::from).collect();
    let mut tx = app.db.begin().await?;
    let saved = match r.id {
        Some(id) => sqlx::query("UPDATE roles SET name = $2, perms = $3 WHERE id = $1").bind(id).bind(name).bind(&perms).execute(&mut *tx).await,
        None => sqlx::query("INSERT INTO roles (id, name, perms) VALUES ($1, $2, $3)").bind(Uuid::now_v7()).bind(name).bind(&perms).execute(&mut *tx).await,
    };
    match saved {
        Ok(done) if done.rows_affected() == 1 => {}
        Ok(_) => return Err(not_found()),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Err(conflict("already_exists")),
        Err(e) => return Err(e.into()),
    }
    if let Some(id) = r.id {
        sqlx::query("UPDATE grants SET perms = ARRAY(SELECT p FROM unnest($2::text[]) AS p WHERE p = ANY(grants.ceiling)) WHERE role_id = $1")
            .bind(id)
            .bind(&perms)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    crate::audit::log(&app.db, "role_saved", name, &perms.join(", ")).await;
    Ok(Json(json!({ "ok": true })))
}

/// Those who have it keep the rights they have now.
pub async fn remove_role(State(app): State<App>, Auth(u): Auth, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    admin(&u)?;
    let gone: Option<(String,)> = sqlx::query_as("DELETE FROM roles WHERE id = $1 RETURNING name").bind(id).fetch_optional(&app.db).await?;
    if let Some((name,)) = gone {
        crate::audit::log(&app.db, "role_removed", &name, "").await;
    }
    Ok(Json(json!({ "ok": true })))
}
