//! Brings files (and shares between people) over from a Nextcloud data folder. The source is only ever read.
//!
//! Safe to run again: files that are already the same are left alone, a file that is newer in Nextcloud becomes a new
//! version, and a file that is newer in Cloudy is kept. The server must be stopped.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use anyhow::Context;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

use crate::{
    library::{LibError, Library},
    storage::{FILES, Root, TMP, valid_name},
};

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Nextcloud's data folder (the one holding one folder per person). Mount it read-only.
    #[arg(long)]
    pub source: PathBuf,
    /// Only look and report; change nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Nextcloud name to Cloudy name, as old=new. Same names need no mapping.
    #[arg(long = "user", value_name = "OLD=NEW")]
    pub users: Vec<String>,
    /// Shares exported from Nextcloud's database (see docs/IMPORT.md).
    #[arg(long)]
    pub shares: Option<PathBuf>,
    #[arg(long, env = "DATABASE_URL")]
    pub database_url: String,
    #[arg(long, env = "DATA_DIR")]
    pub data_dir: PathBuf,
    #[arg(long, env = "KEEP_VERSIONS", default_value_t = 10)]
    pub keep_versions: i64,
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: u64,
    pub bytes: u64,
    pub copied: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub verified: u64,
    pub shares: u64,
    /// everything that did not come over as it was
    pub problems: Vec<String>,
}

struct Entry {
    rel: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
    /// whole seconds, which is all Nextcloud keeps
    mtime: i64,
}

/// Everything below `dir`, folders before their contents. Links and unusable names are reported, not followed.
fn walk(dir: &Path, rel: &str, out: &mut Vec<Entry>, problems: &mut Vec<String>) {
    let entries = match fs::read_dir(dir).and_then(|r| r.collect::<io::Result<Vec<_>>>()) {
        Ok(e) => e,
        Err(e) => return problems.push(format!("can't read folder {}: {e}", dir.display())),
    };
    for entry in entries {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().filter(|n| valid_name(n)).map(str::to_string) else {
            problems.push(format!("skipped, the name can't be used: {}", path.display()));
            continue;
        };
        // half-finished uploads
        if name.ends_with(".part") && name.contains(".ocTransferId") {
            continue;
        }
        let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() || m.is_dir() => m,
            Ok(_) => {
                problems.push(format!("skipped, not a plain file or folder: {}", path.display()));
                continue;
            }
            Err(e) => {
                problems.push(format!("can't read {}: {e}", path.display()));
                continue;
            }
        };
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        let is_dir = meta.is_dir();
        out.push(Entry { rel: rel.clone(), path: path.clone(), is_dir, size: if is_dir { 0 } else { meta.len() }, mtime });
        if is_dir {
            walk(&path, &rel, out, problems);
        }
    }
}

fn digest(mut file: File) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().into());
        }
        hash.update(&buf[..n]);
    }
}

pub async fn run(args: &Args) -> anyhow::Result<Report> {
    let db = PgPoolOptions::new().max_connections(5).connect(&args.database_url).await.context("connecting to the database")?;
    sqlx::migrate!("./migrations").run(&db).await.context("running migrations")?;
    let _only_me = crate::api::exclusive(&db).await?;
    let source = fs::canonicalize(&args.source).context("opening the source folder")?;
    let data = fs::canonicalize(&args.data_dir).context("opening DATA_DIR")?;
    anyhow::ensure!(!source.starts_with(&data) && !data.starts_with(&source), "the source and DATA_DIR must be separate folders");

    let lib = Library::open(db.clone(), Root::open(&data).context("opening DATA_DIR")?, args.keep_versions, Duration::ZERO).await?;
    if !args.dry_run {
        lib.scan().await?;
    }

    let mut names = BTreeMap::new();
    for pair in &args.users {
        let (old, new) = pair.split_once('=').with_context(|| format!("--user {pair}: expected old=new"))?;
        names.insert(old.to_string(), new.to_string());
    }
    let mut report = Report::default();
    // Nextcloud name -> Cloudy name
    let mut people: BTreeMap<String, String> = BTreeMap::new();
    let mut folders: Vec<_> = fs::read_dir(&source)?.collect::<io::Result<_>>()?;
    folders.sort_by_key(|e| e.file_name());
    for folder in folders {
        let Some(old) = folder.file_name().to_str().map(str::to_string) else { continue };
        if old == "__groupfolders" {
            report.problems.push("group folders are not imported; copy them into a team folder by hand".into());
            continue;
        }
        if !folder.path().join("files").is_dir() {
            continue;
        }
        if folder.path().join("files_encryption").is_dir() {
            report.problems.push(format!("{old}: Nextcloud server-side encryption is on; turn it off and decrypt first"));
            continue;
        }
        let wanted = names.get(&old).unwrap_or(&old);
        let found: Option<(String,)> =
            sqlx::query_as("SELECT username FROM users WHERE lower(username) = lower($1)").bind(wanted).fetch_optional(&db).await?;
        match found {
            Some((new,)) => {
                people.insert(old, new);
            }
            None => report.problems.push(format!("{old}: no Cloudy account called {wanted} (create it, or use --user {old}=name)")),
        }
    }
    anyhow::ensure!(!people.is_empty() || !report.problems.is_empty(), "no Nextcloud accounts found: is --source the data folder?");

    for (old, new) in &people {
        let mut entries = Vec::new();
        walk(&source.join(old).join("files"), "", &mut entries, &mut report.problems);
        let (files, bytes) = (entries.iter().filter(|e| !e.is_dir).count(), entries.iter().map(|e| e.size).sum::<u64>());
        tracing::info!("{old} -> {new}: {files} files, {bytes} bytes");
        report.files += files as u64;
        report.bytes += bytes;
        if args.dry_run {
            continue;
        }
        for (i, entry) in entries.iter().enumerate() {
            let path = format!("{new}/{}", entry.rel);
            if let Err(e) = import_one(&lib, entry, &path, &mut report).await {
                // one bad file must not stop the rest; a missing disk must
                if matches!(e.downcast_ref::<LibError>(), Some(LibError::NotMounted | LibError::Db(_))) {
                    return Err(e);
                }
                report.problems.push(format!("failed: {path}: {e:#}"));
            }
            if (i + 1) % 1000 == 0 {
                tracing::info!("{old}: {} of {}", i + 1, entries.len());
            }
        }
    }

    if args.dry_run {
        let free = rustix::fs::statvfs(&data).map(|s| s.f_bavail.saturating_mul(s.f_frsize))?;
        if report.bytes > free {
            report.problems.push(format!("needs {} bytes but only {free} are free", report.bytes));
        }
    }
    if let Some(file) = &args.shares {
        shares(&db, &lib, file, &people, args.dry_run, &mut report).await?;
    }
    Ok(report)
}

async fn import_one(lib: &Library, entry: &Entry, path: &str, report: &mut Report) -> anyhow::Result<()> {
    let disk = format!("{FILES}/{path}");
    let there = match lib.root.stat(&disk) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if let Some(meta) = &there {
        anyhow::ensure!(meta.is_dir == entry.is_dir, "a file and a folder have the same name");
    }
    if entry.is_dir {
        if there.is_none() {
            lib.mkdir(path).await?;
        }
        return Ok(());
    }
    let source = File::open(&entry.path)?;
    let want = digest(source.try_clone()?)?;
    if let Some(meta) = &there {
        if meta.size as u64 == entry.size && digest(lib.root.open_read(&disk)?)? == want {
            report.unchanged += 1;
            report.verified += 1;
            return Ok(());
        }
        if meta.mtime_ns / 1_000_000_000 >= entry.mtime {
            report.problems.push(format!("kept Cloudy's copy, which is as new or newer and differs: {path}"));
            return Ok(());
        }
    }
    let id = Uuid::new_v4().to_string();
    let tmp = format!("{TMP}/{id}");
    let copied: anyhow::Result<()> = async {
        // reopened, so that reading starts at the beginning
        let mut from = File::open(&entry.path)?;
        let mut to = lib.root.create_new(&tmp)?;
        io::copy(&mut from, &mut to)?;
        drop(to);
        anyhow::ensure!(digest(lib.root.open_read(&tmp)?)? == want, "the copy differs from the original (changed while copying?)");
        lib.commit(&id, path, Some(entry.mtime.saturating_mul(1000))).await?;
        Ok(())
    }
    .await;
    if copied.is_err() {
        let _ = lib.root.remove_file(&tmp);
    }
    copied?;
    report.verified += 1;
    if there.is_some() {
        report.updated += 1;
    } else {
        report.copied += 1;
    }
    Ok(())
}

/// One share per line, tab separated: type, owner, shared with, permissions, path (files/...), attributes.
async fn shares(
    db: &PgPool,
    lib: &Library,
    file: &Path,
    people: &BTreeMap<String, String>,
    dry_run: bool,
    report: &mut Report,
) -> anyhow::Result<()> {
    let text = fs::read_to_string(file).context("reading the shares file")?;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let (Some(kind), Some(owner), Some(with), Some(bits), Some(path)) = (f.first(), f.get(1), f.get(2), f.get(3), f.get(4)) else {
            report.problems.push(format!("share not understood: {line}"));
            continue;
        };
        let what = format!("{owner}: {path} shared with {with}");
        if *kind != "0" && *kind != "1" {
            report.problems.push(format!("not imported (public link or other kind of share, make it again): {owner}: {path}"));
            continue;
        }
        let (Some(new_owner), Some(rel), Ok(bits)) = (people.get(*owner), path.strip_prefix("files/"), bits.parse::<u32>()) else {
            report.problems.push(format!("share not imported, its owner or path isn't part of this import: {what}"));
            continue;
        };
        let (mut user, mut group): (Option<Uuid>, Option<Uuid>) = (None, None);
        if *kind == "0" {
            let name = people.get(*with).map_or(*with, String::as_str);
            user = sqlx::query_as::<_, (Uuid,)>("SELECT id FROM users WHERE lower(username) = lower($1)")
                .bind(name)
                .fetch_optional(db)
                .await?
                .map(|r| r.0);
        } else {
            group = sqlx::query_as::<_, (Uuid,)>("SELECT id FROM groups WHERE lower(name) = lower($1)")
                .bind(with)
                .fetch_optional(db)
                .await?
                .map(|r| r.0);
        }
        if user.is_none() && group.is_none() {
            report.problems.push(format!("share not imported, no such account or group in Cloudy: {what}"));
            continue;
        }
        if dry_run {
            report.shares += 1;
            continue;
        }
        let Ok(node) = lib.get(&format!("{new_owner}/{rel}")).await else {
            report.problems.push(format!("share not imported, the file isn't there: {what}"));
            continue;
        };
        let mut perms = vec!["read"];
        // Nextcloud: 1 read, 2 update, 4 create, 8 delete, 16 reshare
        let no_download = f.get(5).is_some_and(|a| a.contains("download") && a.contains("false"));
        if !no_download {
            perms.push("download");
        }
        if bits & (2 | 4 | 8) != 0 {
            perms.push("write");
        }
        // resharing is not carried over: managing access in Cloudy also allows removing other people's
        sqlx::query("INSERT INTO grants (id, node_id, user_id, group_id, perms) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING")
            .bind(Uuid::now_v7())
            .bind(node.id)
            .bind(user)
            .bind(group)
            .bind(&perms)
            .execute(db)
            .await?;
        report.shares += 1;
    }
    Ok(())
}
