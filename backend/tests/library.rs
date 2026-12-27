//! Runs against the dev database (dev/compose.yaml); each test gets its own schema and data folder.

use std::{io::Read, path::PathBuf, time::Duration};

use cloudy::{library::{LibError, Library, ScanReport}, storage::{Root, TMP}};
use sqlx::{AssertSqlSafe, postgres::PgPoolOptions};

struct Env {
    lib: Library,
    dir: tempfile::TempDir,
}

impl Env {
    /// `base` chooses the filesystem: btrfs for reflinks, /dev/shm (tmpfs) for none.
    async fn on(base: &str) -> Env {
        // a database of its own, so tests never touch the one `dev/run.sh` uses
        let url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://cloudy:cloudy@127.0.0.1:55433/cloudy_test".into());
        if let Ok(dev) = sqlx::PgPool::connect("postgres://cloudy:cloudy@127.0.0.1:55433/cloudy").await {
            let _ = sqlx::query("CREATE DATABASE cloudy_test").execute(&dev).await;
        }
        let schema = format!("t_{}", uuid::Uuid::new_v4().simple());
        let admin = sqlx::PgPool::connect(&url).await.expect("is dev/compose.yaml up?");
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}"))).execute(&admin).await.unwrap();
        let set = format!("SET search_path TO {schema}");
        let db = PgPoolOptions::new()
            .max_connections(4)
            .after_connect(move |c, _| {
                let set = set.clone();
                Box::pin(async move { sqlx::query(AssertSqlSafe(set)).execute(c).await.map(|_| ()) })
            })
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let dir = tempfile::tempdir_in(base).unwrap();
        let lib = Library::open(db, Root::open(dir.path()).unwrap(), 3, Duration::ZERO).await.unwrap();
        lib.mkdir("alice").await.unwrap();
        Env { lib, dir }
    }

    async fn new() -> Env {
        Env::on(env!("CARGO_TARGET_TMPDIR")).await
    }

    /// Where a shell on the server would find it.
    fn real(&self, path: &str) -> PathBuf {
        self.dir.path().join("files").join(path)
    }

    async fn upload(&self, path: &str, content: &str) -> cloudy::library::Node {
        let tmp = uuid::Uuid::new_v4().to_string();
        std::fs::write(self.dir.path().join(TMP).join(&tmp), content).unwrap();
        self.lib.commit(&tmp, path, None).await.unwrap()
    }

    fn read(&self, rel: &str) -> String {
        let mut s = String::new();
        self.lib.root.open_read(rel).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    async fn version_contents(&self, node: uuid::Uuid) -> Vec<String> {
        let mut out = Vec::new();
        for v in self.lib.versions(node).await.unwrap() {
            out.push(self.read(&self.lib.version_path(node, v.id).await.unwrap()));
        }
        out
    }
}

#[tokio::test]
async fn uploads_are_plain_files_with_versions() {
    let e = Env::new().await;
    let first = e.upload("alice/note.txt", "one").await;
    assert_eq!(std::fs::read_to_string(e.real("alice/note.txt")).unwrap(), "one");
    for c in ["two", "three", "four", "five"] {
        assert_eq!(e.upload("alice/note.txt", c).await.id, first.id);
    }
    // keeps the last 3
    assert_eq!(e.version_contents(first.id).await, ["four", "three", "two"]);
    let oldest = e.lib.versions(first.id).await.unwrap()[2].id;
    e.lib.restore_version(first.id, oldest).await.unwrap();
    assert_eq!(std::fs::read_to_string(e.real("alice/note.txt")).unwrap(), "two");
    assert_eq!(e.version_contents(first.id).await, ["five", "four", "three"]);
}

#[tokio::test]
async fn shell_edits_are_picked_up_and_undoable() {
    let e = Env::new().await;
    assert!(e.lib.root.reflinks, "run the tests on btrfs or XFS");
    let n = e.upload("alice/note.txt", "original").await;
    // in place, the way `echo >` writes
    std::fs::write(e.real("alice/note.txt"), "edited in a shell").unwrap();
    assert_eq!(e.lib.scan().await.unwrap().changed, 1);
    assert_eq!(e.version_contents(n.id).await, ["original"]);
    // replaced, the way editors save
    std::fs::write(e.real("alice/.swp"), "saved by an editor").unwrap();
    std::fs::rename(e.real("alice/.swp"), e.real("alice/note.txt")).unwrap();
    e.lib.scan().await.unwrap();
    assert_eq!(e.version_contents(n.id).await, ["edited in a shell", "original"]);
    assert_eq!(e.lib.get("alice/note.txt").await.unwrap().id, n.id);
}

#[tokio::test]
async fn upload_over_an_unseen_shell_edit_keeps_both_old_states() {
    let e = Env::new().await;
    let n = e.upload("alice/note.txt", "original").await;
    std::fs::write(e.real("alice/note.txt"), "shell").unwrap();
    e.upload("alice/note.txt", "uploaded").await;
    assert_eq!(e.version_contents(n.id).await, ["shell", "original"]);
}

#[tokio::test]
async fn shell_adds_moves_and_removes() {
    let e = Env::new().await;
    let n = e.upload("alice/a.txt", "a").await;
    e.upload("alice/a.txt", "a2").await;
    std::fs::create_dir_all(e.real("alice/sub/deeper")).unwrap();
    std::fs::write(e.real("alice/sub/deeper/ไฟล์.txt"), "thai").unwrap();
    assert_eq!(e.lib.scan().await.unwrap().added, 3);
    std::fs::rename(e.real("alice/a.txt"), e.real("alice/sub/b.txt")).unwrap();
    std::fs::rename(e.real("alice/sub"), e.real("alice/moved")).unwrap();
    let r = e.lib.scan().await.unwrap();
    assert_eq!((r.added, r.removed), (0, 0), "{r:?}");
    assert_eq!(e.lib.get("alice/moved/b.txt").await.unwrap().id, n.id);
    assert_eq!(e.version_contents(n.id).await, ["a"]);
    assert!(e.lib.get("alice/moved/deeper/ไฟล์.txt").await.is_ok());
    std::fs::remove_dir_all(e.real("alice/moved")).unwrap();
    assert!(e.lib.scan().await.unwrap().removed >= 1);
    assert_eq!(e.lib.list("alice").await.unwrap().len(), 0);
    assert_eq!(e.lib.scan().await.unwrap(), ScanReport::default());
    // removed on the server, but not lost
    let trashed = e.lib.trashed("alice").await.unwrap();
    assert_eq!(trashed.len(), 1, "{trashed:?}");
    e.lib.restore(trashed[0].id).await.unwrap();
    assert_eq!(std::fs::read_to_string(e.real("alice/moved/b.txt")).unwrap(), "a2");
    assert_eq!(std::fs::read_to_string(e.real("alice/moved/deeper/ไฟล์.txt")).unwrap(), "thai");
    assert_eq!(e.version_contents(n.id).await, ["a"]);
}

#[tokio::test]
async fn trash_restore_and_purge() {
    let e = Env::new().await;
    e.lib.mkdir("alice/dir").await.unwrap();
    let n = e.upload("alice/dir/f.txt", "v1").await;
    e.upload("alice/dir/f.txt", "v2").await;
    let t = e.lib.trash("alice/dir").await.unwrap();
    assert!(!e.real("alice/dir").exists());
    assert_eq!(e.lib.scan().await.unwrap(), ScanReport::default());
    e.lib.mkdir("alice/dir").await.unwrap();
    assert_eq!(e.lib.restore(t).await.unwrap(), "alice/dir (restored)");
    assert_eq!(e.lib.by_id(n.id).await.unwrap().path, "alice/dir (restored)/f.txt");
    assert_eq!(e.version_contents(n.id).await, ["v1"]);
    assert_eq!(e.lib.scan().await.unwrap(), ScanReport::default());
    let t = e.lib.trash("alice/dir (restored)").await.unwrap();
    e.lib.purge(t).await.unwrap();
    assert!(e.lib.trashed("alice").await.unwrap().is_empty());
    assert_eq!(std::fs::read_dir(e.dir.path().join(".cloudy/versions")).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(e.dir.path().join(".cloudy/trash")).unwrap().count(), 0);
}

#[tokio::test]
async fn nothing_escapes_the_data_folder() {
    let e = Env::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), e.real("alice/link")).unwrap();
    assert!(e.lib.root.open_read("files/alice/link/secret").is_err());
    assert!(e.lib.mkdir("alice/link/x").await.is_err());
    for bad in ["../x", "alice/../../x", "/etc/passwd", "alice//x", "alice/.", ""] {
        assert!(matches!(e.lib.mkdir(bad).await, Err(LibError::BadName)), "{bad}");
    }
    assert!(matches!(e.lib.mkdir(&format!("alice/{}", "ก".repeat(86))).await, Err(LibError::BadName)));
    // the symlink is ignored, not followed
    assert_eq!(e.lib.scan().await.unwrap(), ScanReport::default());
}

#[tokio::test]
async fn refuses_to_run_on_an_unmounted_folder() {
    let e = Env::new().await;
    e.upload("alice/a.txt", "a").await;
    std::fs::remove_file(e.dir.path().join(".cloudy/marker")).unwrap();
    assert!(matches!(e.lib.scan().await, Err(LibError::NotMounted)));
    assert!(e.lib.get("alice/a.txt").await.is_ok());
}

#[tokio::test]
async fn works_without_reflinks() {
    let e = Env::on("/dev/shm").await;
    assert!(!e.lib.root.reflinks);
    let n = e.upload("alice/a.txt", "one").await;
    e.upload("alice/a.txt", "two").await;
    assert_eq!(e.version_contents(n.id).await, ["one"]);
    std::fs::write(e.real("alice/a.txt"), "shell edit").unwrap();
    assert_eq!(e.lib.scan().await.unwrap().changed, 1);
    let v = e.lib.versions(n.id).await.unwrap()[0].id;
    e.lib.restore_version(n.id, v).await.unwrap();
    assert_eq!(std::fs::read_to_string(e.real("alice/a.txt")).unwrap(), "one");
}

#[tokio::test]
async fn commit_survives_a_deleted_folder_and_an_unseen_file() {
    let e = Env::new().await;
    e.lib.mkdir("alice/dir").await.unwrap();
    e.lib.trash("alice/dir").await.unwrap();
    e.upload("alice/dir/sub/f.txt", "arrived").await;
    assert_eq!(std::fs::read_to_string(e.real("alice/dir/sub/f.txt")).unwrap(), "arrived");
    std::fs::write(e.real("alice/unseen.txt"), "made on the server").unwrap();
    let n = e.upload("alice/unseen.txt", "uploaded").await;
    assert_eq!(e.version_contents(n.id).await, ["made on the server"]);
}

#[tokio::test]
async fn an_unreadable_folder_keeps_what_was_known() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::new().await;
    e.lib.mkdir("alice/locked").await.unwrap();
    let n = e.upload("alice/locked/f.txt", "one").await;
    e.upload("alice/locked/f.txt", "two").await;
    let mode = |m| std::fs::set_permissions(e.real("alice/locked"), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    std::fs::write(e.real("alice/other.txt"), "x").unwrap();
    let r = e.lib.scan().await;
    mode(0o755);
    let r = r.unwrap();
    assert_eq!((r.unreadable, r.added, r.removed), (1, 1, 0), "{r:?}");
    assert_eq!(e.version_contents(n.id).await, ["one"]);
}

#[tokio::test]
async fn crashes_during_trash_and_restore_are_repaired() {
    let e = Env::new().await;
    let n = e.upload("alice/a.txt", "one").await;
    e.upload("alice/a.txt", "two").await;
    let reopen = || async {
        Library::open(e.lib.db.clone(), Root::open(e.dir.path()).unwrap(), 3, Duration::ZERO).await.unwrap()
    };
    // recorded as trashed, but the file never moved
    let id = e.lib.trash("alice/a.txt").await.unwrap();
    let trash = e.dir.path().join(".cloudy/trash").join(id.to_string());
    std::fs::rename(&trash, e.real("alice/a.txt")).unwrap();
    let lib = reopen().await;
    lib.scan().await.unwrap();
    assert_eq!(lib.get("alice/a.txt").await.unwrap().id, n.id);
    assert!(lib.trashed("alice").await.unwrap().is_empty());
    // restored under another name, but the record never updated, and the old name is taken again
    let id = lib.trash("alice/a.txt").await.unwrap();
    let new = e.upload("alice/a.txt", "newcomer").await;
    std::fs::rename(e.dir.path().join(".cloudy/trash").join(id.to_string()), e.real("alice/a (restored).txt")).unwrap();
    let lib = reopen().await;
    lib.scan().await.unwrap();
    assert_eq!(lib.get("alice/a (restored).txt").await.unwrap().id, n.id);
    assert_eq!(lib.get("alice/a.txt").await.unwrap().id, new.id);
    assert_eq!(e.version_contents(n.id).await, ["one"]);
}

#[tokio::test]
async fn scanning_only_changed_folders_finds_the_same() {
    let e = Env::new().await;
    let set = |d: &[&str]| d.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>();
    e.lib.mkdir("alice/a").await.unwrap();
    e.lib.mkdir("alice/b").await.unwrap();
    let n = e.upload("alice/a/f.txt", "1").await;
    e.upload("alice/a/f.txt", "2").await;
    std::fs::create_dir(e.real("alice/a/sub")).unwrap();
    std::fs::write(e.real("alice/a/sub/g.txt"), "g").unwrap();
    assert_eq!(e.lib.scan_folders(set(&["alice/a"])).await.unwrap().added, 2);
    // a folder moved between two folders keeps the history of what is inside
    std::fs::rename(e.real("alice/a"), e.real("alice/b/a")).unwrap();
    let r = e.lib.scan_folders(set(&["alice", "alice/b"])).await.unwrap();
    assert_eq!((r.added, r.removed, r.moved), (0, 0, 1), "{r:?}");
    assert_eq!(e.lib.get("alice/b/a/f.txt").await.unwrap().id, n.id);
    assert!(e.lib.get("alice/b/a/sub/g.txt").await.is_ok());
    std::fs::remove_dir_all(e.real("alice/b/a")).unwrap();
    assert_eq!(e.lib.scan_folders(set(&["alice/b", "alice/b/a"])).await.unwrap().removed, 4);
    assert_eq!(e.lib.trashed("alice").await.unwrap().len(), 1);
    assert_eq!(e.lib.scan().await.unwrap(), ScanReport::default());
}

#[tokio::test]
async fn an_interrupted_purge_stays_purged() {
    let e = Env::new().await;
    e.upload("alice/a.txt", "a").await;
    let id = e.lib.trash("alice/a.txt").await.unwrap();
    // the records are gone, the data is still in the trash folder
    sqlx::query("DELETE FROM nodes WHERE trash_id = $1").bind(id).execute(&e.lib.db).await.unwrap();
    sqlx::query("DELETE FROM trash WHERE id = $1").bind(id).execute(&e.lib.db).await.unwrap();
    let lib = Library::open(e.lib.db.clone(), Root::open(e.dir.path()).unwrap(), 3, Duration::ZERO).await.unwrap();
    lib.scan().await.unwrap();
    assert!(lib.list("alice").await.unwrap().is_empty());
    assert_eq!(std::fs::read_dir(e.dir.path().join(".cloudy/trash")).unwrap().count(), 0);
}
