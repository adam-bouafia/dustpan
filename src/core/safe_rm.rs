//! Deletion through directory file descriptors, for folders that other users can write
//! (`/tmp`, `/var/tmp`, `/var/crash` on Ubuntu).
//!
//! Why: a path-based walk lists `/var/tmp/a/b/x`, and before the unlink another user can
//! replace `a` with a symlink to `/etc`; root then deletes `/etc/b/x`. Here every folder is
//! opened relative to its parent with `O_NOFOLLOW`, so a swapped-in symlink makes the open
//! fail instead of redirecting the delete. Entries are checked with `fstatat(..,
//! AT_SYMLINK_NOFOLLOW)` and removed with `unlinkat` on the same folder descriptor.
//! The walk never leaves the filesystem it started on.

use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::fsutil::{self, Removed};

/// When a folder that the walk emptied is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirRule {
    /// Remove it if it is empty (a failed rmdir just means something inside was kept).
    WhenEmpty,
    /// Remove it only if it is empty and its own modification time is older than the cutoff.
    WhenEmptyAndOld,
}

#[derive(Debug, Clone)]
pub struct Opts<'a> {
    pub exclusions: &'a [PathBuf],
    /// Only entries modified before this many seconds since the epoch.
    pub older_than: Option<i64>,
    /// Only entries owned by this user id.
    pub owner: Option<u32>,
    /// Depth of the deepest entry visited; children of the start folder are depth 1.
    pub max_depth: usize,
    /// Only regular files (no symlinks, sockets, pipes or devices).
    pub regular_only: bool,
    /// Whether folders directly inside the start folder may be removed.
    pub remove_top_dirs: bool,
    pub dir_rule: DirRule,
    /// Count only, delete nothing.
    pub dry_run: bool,
}

impl Default for Opts<'_> {
    fn default() -> Self {
        Self {
            exclusions: &[],
            older_than: None,
            owner: None,
            max_depth: usize::MAX,
            regular_only: false,
            remove_top_dirs: true,
            dir_rule: DirRule::WhenEmpty,
            dry_run: false,
        }
    }
}

/// Seconds since the epoch, `days` ago.
pub fn days_ago(days: u64) -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    now.saturating_sub(days.saturating_mul(86_400)) as i64
}

fn cstr(name: &[u8]) -> Option<CString> {
    CString::new(name).ok()
}

fn last_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

fn open_dir_at(parent: RawFd, name: &CStr) -> std::io::Result<OwnedFd> {
    let fd = unsafe { libc::openat(parent, name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd < 0 { Err(last_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) }
}

fn stat_at(dir: RawFd, name: &CStr) -> std::io::Result<libc::stat> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(dir, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(last_error());
    }
    Ok(st)
}

fn fstat(fd: RawFd) -> std::io::Result<libc::stat> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return Err(last_error());
    }
    Ok(st)
}

/// Names in a folder (without `.` and `..`), read through a duplicate of its descriptor.
fn names(dir: RawFd) -> Vec<CString> {
    let dup = unsafe { libc::fcntl(dir, libc::F_DUPFD_CLOEXEC, 0) };
    if dup < 0 {
        return Vec::new();
    }
    let d = unsafe { libc::fdopendir(dup) };
    if d.is_null() {
        unsafe { libc::close(dup) };
        return Vec::new();
    }
    let mut out = Vec::new();
    loop {
        let e = unsafe { libc::readdir(d) };
        if e.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*e).d_name.as_ptr()) };
        let b = name.to_bytes();
        if b != b"." && b != b".." {
            out.push(name.to_owned());
        }
    }
    unsafe { libc::closedir(d) };
    out
}

fn is_dir(st: &libc::stat) -> bool {
    st.st_mode & libc::S_IFMT == libc::S_IFDIR
}

fn is_regular(st: &libc::stat) -> bool {
    st.st_mode & libc::S_IFMT == libc::S_IFREG
}

fn disk_bytes(st: &libc::stat) -> u64 {
    let allocated = (st.st_blocks as u64).saturating_mul(512);
    if allocated == 0 { (st.st_size as u64).min(4096) } else { allocated }
}

/// Deletes what `opts` allows inside `dir`, keeping `dir` itself.
pub fn remove_contents(dir: &Path, opts: &Opts) -> Removed {
    let mut out = Removed::default();
    // `/tmp` is the one short path whose contents may be cleaned; `/`, `/home`, `$HOME` and
    // the other protected folders never are.
    if fsutil::is_protected(dir) && dir != Path::new("/tmp") {
        out.errors.push(format!("refused to clean protected path {}", dir.display()));
        return out;
    }
    let Some(c) = cstr(dir.as_os_str().as_bytes()) else { return out };
    let fd = match open_dir_at(libc::AT_FDCWD, &c) {
        Ok(fd) => fd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        // A folder replaced by a symlink is left alone: cleaning it would clean the link's target.
        Err(_) if std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) => return out,
        Err(e) => {
            out.errors.push(format!("{}: {e}", dir.display()));
            return out;
        }
    };
    let Ok(st) = fstat(fd.as_raw_fd()) else { return out };
    walk(fd.as_raw_fd(), dir, 1, st.st_dev, opts, &mut out);
    out
}

fn walk(dir: RawFd, path: &Path, depth: usize, dev: libc::dev_t, opts: &Opts, out: &mut Removed) {
    for name in names(dir) {
        let child = path.join(std::ffi::OsStr::from_bytes(name.to_bytes()));
        if fsutil::is_excluded(&child, opts.exclusions) {
            continue;
        }
        let Ok(st) = stat_at(dir, &name) else { continue };
        if st.st_dev != dev {
            continue;
        }
        let owned = opts.owner.is_none_or(|u| st.st_uid == u);
        let old = |st: &libc::stat| opts.older_than.is_none_or(|c| st.st_mtime < c);
        if is_dir(&st) {
            if depth < opts.max_depth
                && let Ok(sub) = open_dir_at(dir, &name)
            {
                walk(sub.as_raw_fd(), &child, depth + 1, dev, opts, out);
            }
            if opts.dry_run || !owned || (depth == 1 && !opts.remove_top_dirs) {
                continue;
            }
            if opts.dir_rule == DirRule::WhenEmptyAndOld {
                // Re-read: the walk above may have changed it.
                match stat_at(dir, &name) {
                    Ok(now) if is_dir(&now) && old(&now) => {}
                    _ => continue,
                }
            }
            // Fails quietly when something inside was kept.
            unsafe { libc::unlinkat(dir, name.as_ptr(), libc::AT_REMOVEDIR) };
            continue;
        }
        if !owned || (opts.regular_only && !is_regular(&st)) || !old(&st) {
            continue;
        }
        if !opts.dry_run && unsafe { libc::unlinkat(dir, name.as_ptr(), 0) } != 0 {
            let e = last_error();
            if e.kind() != std::io::ErrorKind::NotFound {
                out.errors.push(format!("{}: {e}", child.display()));
            }
            continue;
        }
        out.bytes += disk_bytes(&st);
        out.files += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::fsutil::testdir;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn removes_everything_but_keeps_the_folder() {
        let d = testdir::new("saferm-all");
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::write(d.join("a/b/f"), b"1").unwrap();
        fs::write(d.join("top"), b"1").unwrap();
        let r = remove_contents(&d, &Opts::default());
        assert_eq!(r.files, 2);
        assert!(d.exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn does_not_follow_symlinked_folders() {
        let d = testdir::new("saferm-link");
        let outside = testdir::new("saferm-outside");
        fs::write(outside.join("precious"), b"keep").unwrap();
        fs::create_dir_all(d.join("sub")).unwrap();
        symlink(&outside, d.join("sub/escape")).unwrap();
        symlink(&outside, d.join("escape-top")).unwrap();
        remove_contents(&d, &Opts::default());
        assert!(outside.join("precious").exists(), "the target of a symlink must survive");
        assert!(fs::symlink_metadata(d.join("escape-top")).is_err(), "the link itself goes");
        fs::remove_dir_all(d).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn keeps_excluded_paths_and_their_parents() {
        let d = testdir::new("saferm-ex");
        fs::create_dir_all(d.join("keep/inner")).unwrap();
        fs::write(d.join("keep/inner/f"), b"1").unwrap();
        fs::write(d.join("gone"), b"1").unwrap();
        let ex = vec![d.join("keep/inner")];
        remove_contents(&d, &Opts { exclusions: &ex, ..Opts::default() });
        assert!(d.join("keep/inner/f").exists());
        assert!(!d.join("gone").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn age_filter_and_top_folders() {
        let d = testdir::new("saferm-age");
        fs::create_dir_all(d.join("top/deep")).unwrap();
        fs::write(d.join("top/new"), b"1").unwrap();
        // Nothing is older than one day, so nothing goes, and top folders stay.
        let r = remove_contents(&d, &Opts { older_than: Some(days_ago(1)), remove_top_dirs: false, ..Opts::default() });
        assert_eq!(r.files, 0);
        assert!(d.join("top/new").exists());
        // The empty deep folder is not at the top, so it may go.
        assert!(!d.join("top/deep").exists());
        assert!(d.join("top").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn regular_only_and_dry_run() {
        let d = testdir::new("saferm-dry");
        fs::write(d.join("f"), b"12345").unwrap();
        symlink("/nonexistent", d.join("l")).unwrap();
        let r = remove_contents(&d, &Opts { regular_only: true, dry_run: true, ..Opts::default() });
        assert_eq!(r.files, 1);
        assert!(d.join("f").exists());
        let r = remove_contents(&d, &Opts { regular_only: true, ..Opts::default() });
        assert_eq!(r.files, 1);
        assert!(fs::symlink_metadata(d.join("l")).is_ok(), "regular_only leaves links alone");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn refuses_protected_roots() {
        let r = remove_contents(Path::new("/"), &Opts { dry_run: true, ..Opts::default() });
        assert!(!r.errors.is_empty());
    }
}
