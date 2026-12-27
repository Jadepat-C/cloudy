//! The only code that touches the data folder. Every path is relative to it and resolved by the kernel with
//! openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS), so neither ".." nor a symlink planted on the server can lead
//! outside.
//!
//!   files/            what people see (ordinary files; `cat` works)
//!   .cloudy/tmp/      uploads in progress
//!   .cloudy/trash/    deleted items
//!   .cloudy/versions/ earlier contents
//!   .cloudy/shadow/   reflinks of the last state Cloudy saw, so edits made on the server can be undone
//!
//! All of it must be one mount: renames between these folders have to be atomic.

use std::{
    ffi::OsString,
    fs::File,
    io,
    os::{fd::OwnedFd, unix::ffi::OsStringExt},
    path::Path,
};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, ResolveFlags, StatxFlags};

pub const FILES: &str = "files";
pub const TMP: &str = ".cloudy/tmp";
pub const TRASH: &str = ".cloudy/trash";
pub const VERSIONS: &str = ".cloudy/versions";
pub const SHADOW: &str = ".cloudy/shadow";
const MARKER: &str = ".cloudy/marker";

/// Longest file name Linux filesystems accept, in bytes (about 85 Thai characters).
pub const MAX_NAME_BYTES: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub is_dir: bool,
    pub size: i64,
    pub ino: i64,
    pub mtime_ns: i64,
    /// creation time; 0 where the filesystem doesn't record it
    pub btime_ns: i64,
}

/// A relative path made only of ordinary names.
pub fn valid_rel(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= 4000
        && rel.split('/').all(valid_name)
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.len() <= MAX_NAME_BYTES && !name.contains(['/', '\0'])
}

pub struct Root {
    fd: OwnedFd,
    /// the filesystem can clone files without copying their data (btrfs, XFS)
    pub reflinks: bool,
}

fn split(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

impl Root {
    pub fn open(dir: &Path) -> io::Result<Root> {
        for sub in [FILES, TMP, TRASH, VERSIONS, SHADOW] {
            std::fs::create_dir_all(dir.join(sub))?;
        }
        let fd = rustix::fs::open(dir, OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        let mut root = Root { fd, reflinks: false };
        root.reflinks = root.probe_reflinks()?;
        Ok(root)
    }

    fn probe_reflinks(&self) -> io::Result<bool> {
        let (a, b) = (format!("{TMP}/probe-a"), format!("{TMP}/probe-b"));
        let _ = self.remove_file(&a);
        let _ = self.remove_file(&b);
        io::Write::write_all(&mut self.create_new(&a)?, b"probe")?;
        let ok = self.clone_file(&a, &b).is_ok();
        let _ = self.remove_file(&a);
        let _ = self.remove_file(&b);
        Ok(ok)
    }

    /// The marker tells a real data folder from an empty mount point.
    pub fn has_marker(&self) -> bool {
        self.stat(MARKER).is_ok()
    }

    pub fn write_marker(&self) -> io::Result<()> {
        if !self.has_marker() {
            self.create_new(MARKER)?.sync_all()?;
        }
        Ok(())
    }

    fn open_at(&self, rel: &str, flags: OFlags) -> io::Result<OwnedFd> {
        let rel = if rel.is_empty() { "." } else { rel };
        Ok(rustix::fs::openat2(
            &self.fd,
            rel,
            flags | OFlags::CLOEXEC,
            if flags.contains(OFlags::CREATE) { Mode::from_raw_mode(0o644) } else { Mode::empty() },
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
        )?)
    }

    fn parent<'a>(&self, rel: &'a str) -> io::Result<(OwnedFd, &'a str)> {
        if !valid_rel(rel) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let (dir, name) = split(rel);
        Ok((self.open_at(dir, OFlags::DIRECTORY | OFlags::RDONLY)?, name))
    }

    pub fn open_read(&self, rel: &str) -> io::Result<File> {
        Ok(File::from(self.open_at(rel, OFlags::RDONLY | OFlags::NONBLOCK)?))
    }

    pub fn create_new(&self, rel: &str) -> io::Result<File> {
        Ok(File::from(self.open_at(rel, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL)?))
    }

    pub fn open_write(&self, rel: &str) -> io::Result<File> {
        Ok(File::from(self.open_at(rel, OFlags::WRONLY)?))
    }

    /// None for anything that is neither a plain file nor a folder (symlinks, sockets, devices).
    fn meta_at(dir: &OwnedFd, name: &std::ffi::CStr) -> io::Result<Option<Meta>> {
        let st = rustix::fs::statx(dir, name, AtFlags::SYMLINK_NOFOLLOW, StatxFlags::BASIC_STATS | StatxFlags::BTIME)?;
        let is_dir = match FileType::from_raw_mode(st.stx_mode.into()) {
            FileType::Directory => true,
            FileType::RegularFile => false,
            _ => return Ok(None),
        };
        let ns = |t: rustix::fs::StatxTimestamp| t.tv_sec.wrapping_mul(1_000_000_000).wrapping_add(t.tv_nsec.into());
        Ok(Some(Meta {
            is_dir,
            size: if is_dir { 0 } else { st.stx_size as i64 },
            ino: st.stx_ino as i64,
            mtime_ns: ns(st.stx_mtime),
            btime_ns: if st.stx_mask & StatxFlags::BTIME.bits() != 0 { ns(st.stx_btime) } else { 0 },
        }))
    }

    pub fn stat(&self, rel: &str) -> io::Result<Meta> {
        let (dir, name) = self.parent(rel)?;
        Self::meta_at(&dir, std::ffi::CString::new(name)?.as_c_str())?.ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))
    }

    /// Sets the modification time, e.g. to the one the uploaded file had.
    pub fn set_modified(&self, rel: &str, unix_ms: i64) -> io::Result<()> {
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_millis(unix_ms.max(0) as u64);
        self.open_read(rel)?.set_modified(when)
    }

    /// Plain files and folders in `rel`, and the raw names of anything whose name is not UTF-8.
    pub fn read_dir(&self, rel: &str) -> io::Result<(Vec<(String, Meta)>, Vec<OsString>)> {
        let fd = self.open_at(rel, OFlags::DIRECTORY | OFlags::RDONLY)?;
        let mut entries = Vec::new();
        let mut unreadable = Vec::new();
        for entry in rustix::fs::Dir::read_from(&fd)? {
            let entry = entry?;
            let raw = entry.file_name().to_bytes();
            if raw == b"." || raw == b".." {
                continue;
            }
            let Ok(Some(meta)) = Self::meta_at(&fd, entry.file_name()) else { continue };
            match std::str::from_utf8(raw) {
                Ok(name) => entries.push((name.to_string(), meta)),
                Err(_) => unreadable.push(OsString::from_vec(raw.to_vec())),
            }
        }
        Ok((entries, unreadable))
    }

    pub fn mkdir(&self, rel: &str) -> io::Result<()> {
        let (dir, name) = self.parent(rel)?;
        Ok(rustix::fs::mkdirat(&dir, name, Mode::from_raw_mode(0o755))?)
    }

    /// Atomically replaces `to`.
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let (a, an) = self.parent(from)?;
        let (b, bn) = self.parent(to)?;
        Ok(rustix::fs::renameat(&a, an, &b, bn)?)
    }

    /// Fails if `to` exists.
    pub fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        let (a, an) = self.parent(from)?;
        let (b, bn) = self.parent(to)?;
        Ok(rustix::fs::renameat_with(&a, an, &b, bn, RenameFlags::NOREPLACE)?)
    }

    pub fn hard_link(&self, from: &str, to: &str) -> io::Result<()> {
        let (a, an) = self.parent(from)?;
        let (b, bn) = self.parent(to)?;
        Ok(rustix::fs::linkat(&a, an, &b, bn, AtFlags::empty())?)
    }

    /// Copy-on-write clone; an error where the filesystem can't.
    pub fn clone_file(&self, from: &str, to: &str) -> io::Result<()> {
        let src = self.open_read(from)?;
        let dst = self.create_new(to)?;
        if let Err(e) = rustix::fs::ioctl_ficlone(&dst, &src) {
            let _ = self.remove_file(to);
            return Err(e.into());
        }
        Ok(())
    }

    /// Clone where possible, otherwise a full copy.
    pub fn copy_file(&self, from: &str, to: &str) -> io::Result<()> {
        if self.clone_file(from, to).is_ok() {
            return Ok(());
        }
        let mut src = self.open_read(from)?;
        let mut dst = self.create_new(to)?;
        io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    }

    pub fn remove_file(&self, rel: &str) -> io::Result<()> {
        let (dir, name) = self.parent(rel)?;
        Ok(rustix::fs::unlinkat(&dir, name, AtFlags::empty())?)
    }

    /// Removes a file or a whole folder. Symlinks are removed, never followed.
    pub fn remove_tree(&self, rel: &str) -> io::Result<()> {
        let (dir, name) = self.parent(rel)?;
        remove_at(&dir, std::ffi::CString::new(name)?.as_c_str())
    }

    /// Flushes a folder so a rename into it survives a power cut.
    pub fn sync_dir(&self, rel: &str) -> io::Result<()> {
        let fd = self.open_at(rel, OFlags::DIRECTORY | OFlags::RDONLY)?;
        Ok(rustix::fs::fsync(&fd)?)
    }
}

fn remove_at(dir: &OwnedFd, name: &std::ffi::CStr) -> io::Result<()> {
    let st = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::Directory {
        return Ok(rustix::fs::unlinkat(dir, name, AtFlags::empty())?);
    }
    let sub = rustix::fs::openat(dir, name, OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
    for entry in rustix::fs::Dir::read_from(&sub)? {
        let entry = entry?;
        let n = entry.file_name();
        if n.to_bytes() != b"." && n.to_bytes() != b".." {
            remove_at(&sub, n)?;
        }
    }
    Ok(rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR)?)
}
