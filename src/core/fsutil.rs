//! File system helpers: sizes, safe deletion, the freedesktop trash, running commands.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use walkdir::WalkDir;

/// The user's home directory.
pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/nonexistent"))
}

/// `~/.cache` (or `$XDG_CACHE_HOME`).
pub fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| home().join(".cache"))
}

/// `~/.config` (or `$XDG_CONFIG_HOME`).
pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| home().join(".config"))
}

/// `~/.local/share` (or `$XDG_DATA_HOME`).
pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| home().join(".local/share"))
}

/// Bytes a file really takes on disk (allocated blocks), not its apparent length.
pub fn disk_bytes(meta: &fs::Metadata) -> u64 {
    let allocated = meta.blocks().saturating_mul(512);
    if allocated == 0 { meta.len().min(4096) } else { allocated }
}

/// Human-readable size with binary units, e.g. `1.4 GB`.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Parses `500M`, `2G`, `1024`, `1.5GB` into bytes.
pub fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_uppercase();
    let t = t.trim_end_matches('B').trim_end_matches('I');
    let (num, mult) = match t.chars().last()? {
        'K' => (&t[..t.len() - 1], 1u64 << 10),
        'M' => (&t[..t.len() - 1], 1 << 20),
        'G' => (&t[..t.len() - 1], 1 << 30),
        'T' => (&t[..t.len() - 1], 1 << 40),
        _ => (t, 1),
    };
    let n: f64 = num.trim().parse().ok()?;
    (n >= 0.0).then_some((n * mult as f64) as u64)
}

/// True if `path` is inside one of the excluded prefixes.
pub fn is_excluded(path: &Path, exclusions: &[PathBuf]) -> bool {
    exclusions.iter().any(|e| path.starts_with(e))
}

/// Paths that must never be the root of a delete, whatever a target says.
pub fn is_protected(path: &Path) -> bool {
    let home = home();
    let protected: [&Path; 14] = [
        Path::new("/"),
        Path::new("/home"),
        Path::new("/usr"),
        Path::new("/etc"),
        Path::new("/var"),
        Path::new("/boot"),
        Path::new("/bin"),
        Path::new("/lib"),
        Path::new("/lib64"),
        Path::new("/opt"),
        Path::new("/root"),
        Path::new("/srv"),
        home.as_path(),
        Path::new("/var/lib"),
    ];
    !path.is_absolute() || protected.contains(&path) || path.components().count() < 3
}

/// Size and file count of a file or a directory tree. Never follows symlinks.
pub fn tree_size(path: &Path, exclusions: &[PathBuf]) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else { return (0, 0) };
    if !meta.is_dir() {
        return if is_excluded(path, exclusions) { (0, 0) } else { (disk_bytes(&meta), 1) };
    }
    let mut bytes = 0;
    let mut files = 0;
    let walker = WalkDir::new(path).follow_links(false).into_iter();
    for entry in walker.filter_entry(|e| !is_excluded(e.path(), exclusions)).flatten() {
        if let Ok(m) = entry.metadata()
            && !m.is_dir()
        {
            bytes += disk_bytes(&m);
            files += 1;
        }
    }
    (bytes, files)
}

/// Outcome of a delete.
#[derive(Debug, Default, Clone)]
pub struct Removed {
    pub bytes: u64,
    pub files: u64,
    pub errors: Vec<String>,
}

impl Removed {
    pub fn add(&mut self, other: Removed) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.errors.extend(other.errors);
    }
}

/// Deletes a file, a symlink (never its target) or a directory tree on one drive.
/// Excluded paths survive, and so do the directories that hold them.
pub fn remove_tree(path: &Path, exclusions: &[PathBuf]) -> Removed {
    let mut out = Removed::default();
    if is_protected(path) {
        out.errors.push(format!("refused to delete protected path {}", path.display()));
        return out;
    }
    let Ok(meta) = fs::symlink_metadata(path) else { return out };
    if !meta.is_dir() {
        if !is_excluded(path, exclusions) {
            match fs::remove_file(path) {
                Ok(()) => {
                    out.bytes += disk_bytes(&meta);
                    out.files += 1;
                }
                Err(e) => out.errors.push(format!("{}: {e}", path.display())),
            }
        }
        return out;
    }
    let walker = WalkDir::new(path).follow_links(false).same_file_system(true).contents_first(true).into_iter();
    for entry in walker.filter_entry(|e| !is_excluded(e.path(), exclusions)) {
        let Ok(entry) = entry else { continue };
        let Ok(m) = entry.metadata() else { continue };
        if m.is_dir() {
            // Fails quietly when something inside was kept.
            let _ = fs::remove_dir(entry.path());
        } else {
            match fs::remove_file(entry.path()) {
                Ok(()) => {
                    out.bytes += disk_bytes(&m);
                    out.files += 1;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => out.errors.push(format!("{}: {e}", entry.path().display())),
            }
        }
    }
    out
}

/// Percent-encodes a path for a `.trashinfo` file.
fn url_encode_path(path: &Path) -> String {
    let mut out = String::new();
    for b in path.as_os_str().as_encoded_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Moves a file or folder to the trash (freedesktop.org Trash spec).
/// Same-filesystem moves are done here; other mounts go through `gio trash`.
pub fn trash(path: &Path) -> anyhow::Result<()> {
    trash_in(path, &data_dir().join("Trash"))
}

/// `trash` with an explicit trash folder (tests use a temporary one).
fn trash_in(path: &Path, trash: &Path) -> anyhow::Result<()> {
    // Resolve the folder, never the item: canonicalizing a symlink would trash its target.
    let path = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            parent.canonicalize().map(|p| p.join(name)).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    };
    fs::symlink_metadata(&path)?;
    let files = trash.join("files");
    let info = trash.join("info");
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&info)?;
    let taken = |p: &Path| fs::symlink_metadata(p).is_ok();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let mut candidate = name.clone();
    let mut n = 1;
    while taken(&files.join(&candidate)) || taken(&info.join(format!("{candidate}.trashinfo"))) {
        n += 1;
        candidate = format!("{name}.{n}");
    }
    let info_path = info.join(format!("{candidate}.trashinfo"));
    let stamp = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    fs::write(&info_path, format!("[Trash Info]\nPath={}\nDeletionDate={stamp}\n", url_encode_path(&path)))?;
    match fs::rename(&path, files.join(&candidate)) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let _ = fs::remove_file(&info_path);
            if which("gio").is_some() && run("gio", &["trash", &path.to_string_lossy()]).is_ok() {
                return Ok(());
            }
            if which("trash-put").is_some() && run("trash-put", &[&path.to_string_lossy()]).is_ok() {
                return Ok(());
            }
            anyhow::bail!("{} is on another drive and no trash tool (gio, trash-put) is available", path.display())
        }
        Err(e) => {
            let _ = fs::remove_file(&info_path);
            Err(e.into())
        }
    }
}

/// Finds a program on `PATH`.
pub fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let p = PathBuf::from(program);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(program)).find(|p| p.is_file())
}

/// Runs a command, returns stdout. Fails with stderr on a non-zero exit.
pub fn run(program: &str, args: &[&str]) -> anyhow::Result<String> {
    let out = output(program, args, RUN_LIMIT)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("{program} failed ({}): {}", out.status, err.trim())
    }
}

/// Puts a plain next step in front of the common failures of system tools.
pub fn friendly(err: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    let hint =
        if has(&["transaction lock", "could not get lock", "unable to lock database", "is locked by", "waiting for process with pid"]) {
            tr!("Another program is installing or updating software. Wait until it is done, then try again.")
        } else if has(&[
            "could not resolve",
            "couldn't resolve",
            "temporary failure",
            "network is unreachable",
            "curl error",
            "failed to download",
        ]) {
            tr!("The software servers could not be reached. Check your internet connection, then try again.")
        } else if e.contains("no space left on device") {
            tr!("The disk is full. Free some space, then try again.")
        } else {
            return err.to_string();
        };
    format!("{hint} ({err})")
}

/// Longest a query may take. A stuck daemon (docker, snapd) or a held package lock then fails
/// with a readable error instead of hanging a scan or the command line for ever. Installs and
/// removals (`run_lines`, the helper's `stream`) get no limit: killing a package transaction can
/// break the package database.
const RUN_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);

fn output(program: &str, args: &[&str], limit: std::time::Duration) -> anyhow::Result<std::process::Output> {
    let mut child =
        Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    // Read both pipes on their own threads, so a chatty program cannot fill one and stall.
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("{program} gave no answer within {} s", limit.as_secs_f32());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    Ok(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

fn drain<R: io::Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

/// Runs a command and hands each non-empty stdout line to `on_line` as it arrives.
/// Returns the last 40 lines, or an error with stderr when the command fails.
pub fn run_lines(program: &str, args: &[&str], mut on_line: impl FnMut(&str)) -> anyhow::Result<String> {
    use std::io::{BufRead, BufReader, Read};
    // Through a pipe, C programs (dnf, flatpak) keep their output until they exit; stdbuf makes
    // them send each line at once so the progress can follow.
    let mut cmd = match which("stdbuf") {
        Some(sb) => {
            let mut c = Command::new(sb);
            c.arg("-oL").arg(program);
            c
        }
        None => Command::new(program),
    };
    let mut child = cmd.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    // Read stderr on its own thread so a chatty stderr cannot fill its pipe and stall the child.
    let mut stderr = child.stderr.take().expect("piped");
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut tail: Vec<String> = Vec::new();
    for line in BufReader::new(child.stdout.take().expect("piped")).lines().map_while(Result::ok) {
        let line = line.trim_end();
        if !line.trim().is_empty() {
            on_line(line);
            tail.push(line.to_string());
            if tail.len() > 40 {
                tail.remove(0);
            }
        }
    }
    let status = child.wait()?;
    let err = err.join().unwrap_or_default();
    if status.success() { Ok(tail.join("\n")) } else { anyhow::bail!("{program} failed: {}", err.trim()) }
}

/// Runs a command and returns stdout and the exit code, whatever the code is.
pub fn run_any(program: &str, args: &[&str]) -> anyhow::Result<(String, i32)> {
    let out = output(program, args, RUN_LIMIT)?;
    Ok((String::from_utf8_lossy(&out.stdout).into_owned(), out.status.code().unwrap_or(-1)))
}

/// Opens a path or URL with the desktop's default handler.
pub fn open(target: &str) {
    let _ = Command::new("xdg-open").arg(target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Free and total bytes of the filesystem holding `path`.
pub fn fs_space(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    let c = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    Some((st.f_bavail as u64 * frsize, st.f_blocks as u64 * frsize))
}

/// Filesystem type of the mount holding `path`, from /proc/mounts.
pub fn fs_type(path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let mounts = fs::read_to_string("/proc/mounts").ok()?;
    mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let _dev = f.next()?;
            let mnt = f.next()?.replace("\\040", " ");
            let ty = f.next()?.to_string();
            Some((PathBuf::from(mnt), ty))
        })
        .filter(|(m, _)| path.starts_with(m))
        .max_by_key(|(m, _)| m.components().count())
        .map(|(_, t)| t)
}

/// Mount point of the filesystem holding `path`, from /proc/mounts.
pub fn mount_point(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    fs::read_to_string("/proc/mounts")
        .ok()?
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1).map(|m| PathBuf::from(m.replace("\\040", " "))))
        .filter(|m| path.starts_with(m))
        .max_by_key(|m| m.components().count())
}

/// Current user id.
pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Path to run DustPan again (for pkexec and systemd units). Inside an AppImage the
/// binary sits on a FUSE mount that root and later sessions cannot reach, so the
/// AppImage file itself is used.
pub fn self_exe() -> std::io::Result<PathBuf> {
    if let Some(p) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(p);
    }
    std::env::current_exe()
}

#[cfg(test)]
pub mod testdir {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    /// A fresh directory under the system temp folder (deep enough to pass `is_protected`).
    pub fn new(tag: &str) -> PathBuf {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("dustpan-test-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_formats_units() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    #[test]
    fn parse_size_accepts_suffixes() {
        assert_eq!(parse_size("500M"), Some(500 << 20));
        assert_eq!(parse_size("2G"), Some(2 << 30));
        assert_eq!(parse_size("1.5GB"), Some((1.5 * (1u64 << 30) as f64) as u64));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("abc"), None);
    }

    #[test]
    fn protected_paths_are_refused() {
        assert!(is_protected(Path::new("/")));
        assert!(is_protected(&home()));
        assert!(is_protected(Path::new("relative/path")));
        assert!(!is_protected(&home().join(".cache/thumbnails")));
    }

    #[test]
    fn common_failures_get_a_next_step() {
        let locked = friendly("dnf failed (exit status: 1): Failed to obtain rpm transaction lock.");
        assert!(locked.ends_with("(dnf failed (exit status: 1): Failed to obtain rpm transaction lock.)"), "{locked}");
        assert_ne!(locked, friendly("Temporary failure resolving 'deb.debian.org'"));
        assert_eq!(friendly("something else"), "something else");
    }

    #[test]
    fn a_stuck_command_is_stopped() {
        let err = output("sleep", &["5"], std::time::Duration::from_millis(200)).unwrap_err();
        assert!(err.to_string().contains("no answer"), "{err}");
        assert_eq!(run("echo", &["hi"]).unwrap(), "hi\n");
        assert!(run("false", &[]).is_err());
    }

    #[test]
    fn remove_tree_deletes_symlink_not_target() {
        let dir = testdir::new("link");
        fs::write(dir.join("target"), b"data").unwrap();
        fs::create_dir(dir.join("sub")).unwrap();
        std::os::unix::fs::symlink(dir.join("target"), dir.join("sub/link")).unwrap();
        remove_tree(&dir.join("sub"), &[]);
        assert!(dir.join("target").exists());
        assert!(!dir.join("sub").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trash_moves_a_symlink_not_its_target() {
        let dir = testdir::new("trash-link");
        let bin = dir.join("bin");
        fs::write(dir.join("target"), b"keep").unwrap();
        std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
        trash_in(&dir.join("link"), &bin).unwrap();
        assert_eq!(fs::read(dir.join("target")).unwrap(), b"keep");
        assert!(fs::symlink_metadata(dir.join("link")).is_err());
        assert!(fs::symlink_metadata(bin.join("files/link")).unwrap().file_type().is_symlink());
        assert!(bin.join("info/link.trashinfo").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn url_encoding_escapes_spaces() {
        assert_eq!(url_encode_path(Path::new("/a b/c%")), "/a%20b/c%25");
    }
}
