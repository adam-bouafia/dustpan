//! "Fix issues": the Linux counterpart of a registry cleaner. Linux has no registry, but
//! it does collect broken launchers, dead symlinks, stale file associations, data of
//! removed Flatpaks and failed services. Every fix is backed up first.

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::fsutil::{self, config_dir, data_dir, home, which};
use super::pkgmgr::{self, read_desktop};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    BrokenLauncher,
    BrokenAutostart,
    DeadSymlink,
    StaleAssociation,
    FlatpakLeftover,
    FailedService,
}

impl IssueKind {
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::BrokenLauncher => tr!("Launcher for a missing program"),
            IssueKind::BrokenAutostart => tr!("Login app that no longer exists"),
            IssueKind::DeadSymlink => tr!("Link to a deleted file"),
            IssueKind::StaleAssociation => tr!("File type opens a removed app"),
            IssueKind::FlatpakLeftover => tr!("Data of an uninstalled Flatpak"),
            IssueKind::FailedService => tr!("Failed user service"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub kind: IssueKind,
    pub path: PathBuf,
    pub detail: String,
    pub bytes: u64,
}

/// Splits an Exec= value into words as the Desktop Entry spec says: double quotes group words,
/// and inside them a backslash escapes the next character.
fn exec_words(exec: &str) -> Vec<String> {
    let (mut words, mut cur, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, started) = (!quoted, true),
            '\\' if quoted => cur.extend(chars.next()),
            c if c.is_whitespace() && !quoted => {
                if std::mem::take(&mut started) {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(cur);
    }
    words
}

/// The program an Exec= line runs, without arguments or env wrappers.
fn exec_program(exec: &str) -> Option<String> {
    let mut words = exec_words(exec).into_iter();
    let mut first = words.next()?;
    if first == "env" || first.ends_with("/env") {
        loop {
            first = words.next()?;
            match first.as_str() {
                "-u" | "--unset" | "-C" | "--chdir" => drop(words.next()?),
                "-S" | "--split-string" => return exec_program(&format!("env {}", words.next()?)),
                "--" => return words.next(),
                w if w.starts_with('-') || w.contains('=') => {}
                _ => break,
            }
        }
    }
    Some(first)
}

fn program_exists(prog: &str) -> bool {
    if prog.starts_with('/') { Path::new(prog).exists() } else { which(prog).is_some() }
}

fn broken_desktop(path: &Path) -> Option<String> {
    let d = read_desktop(path);
    if d.get("Type").is_some_and(|t| t != "Application") || d.get("Hidden").is_some_and(|v| v == "true") {
        return None;
    }
    if let Some(tryexec) = d.get("TryExec")
        && !program_exists(tryexec)
    {
        return Some(tr!("TryExec {0} is missing", tryexec));
    }
    let exec = d.get("Exec")?;
    let prog = exec_program(exec)?;
    // flatpak/snap launchers resolve at run time; skip them.
    if prog.ends_with("flatpak") || prog.ends_with("snap") || prog.contains('%') {
        return None;
    }
    (!program_exists(&prog)).then(|| tr!("{0} is missing", prog))
}

fn desktop_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).collect())
        .unwrap_or_default()
}

/// Every installed desktop file id. The id of `applications/wine/x.desktop` is `wine-x.desktop`.
fn all_desktop_ids() -> std::collections::HashSet<String> {
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty());
    let mut dirs: Vec<PathBuf> = std::iter::once(data_dir())
        .chain(system.as_deref().unwrap_or("/usr/local/share:/usr/share").split(':').filter(|d| !d.is_empty()).map(PathBuf::from))
        .map(|d| d.join("applications"))
        .collect();
    // Also where Flatpak and Snap export apps, for sessions whose XDG_DATA_DIRS lacks them.
    dirs.push(data_dir().join("flatpak/exports/share/applications"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
    dirs.iter().flat_map(|d| desktop_ids_in(d)).collect()
}

fn desktop_ids_in(dir: &Path) -> Vec<String> {
    WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "desktop"))
        .filter_map(|e| e.path().strip_prefix(dir).ok().map(|r| r.to_string_lossy().replace('/', "-")))
        .collect()
}

/// Lock links of running apps point at text such as "host-1234", not at a file: Chromium and
/// Electron (Singleton*), Firefox and Thunderbird (lock), Emacs (.#file). Deleting one lets a
/// second copy of the app open the same profile.
fn lock_link(name: &str) -> bool {
    matches!(name, "SingletonLock" | "SingletonCookie" | "SingletonSocket" | "lock") || name.starts_with(".#")
}

fn dead_links(root: &Path) -> Vec<Issue> {
    WalkDir::new(root)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.path_is_symlink() && !lock_link(&e.file_name().to_string_lossy()) && std::fs::metadata(e.path()).is_err())
        .map(|e| {
            let target = std::fs::read_link(e.path()).map(|t| t.display().to_string()).unwrap_or_default();
            Issue { kind: IssueKind::DeadSymlink, path: e.into_path(), detail: tr!("points to {0}", target), bytes: 0 }
        })
        .collect()
}

/// Finds all issues.
pub fn scan() -> Vec<Issue> {
    let mut out = Vec::new();
    for p in desktop_files(&data_dir().join("applications")) {
        if let Some(why) = broken_desktop(&p) {
            out.push(Issue { kind: IssueKind::BrokenLauncher, bytes: 0, detail: why, path: p });
        }
    }
    for p in desktop_files(&config_dir().join("autostart")) {
        if let Some(why) = broken_desktop(&p) {
            out.push(Issue { kind: IssueKind::BrokenAutostart, bytes: 0, detail: why, path: p });
        }
    }
    for root in [home().join(".local/bin"), config_dir(), data_dir().join("applications"), home().join("bin")] {
        out.extend(dead_links(&root));
    }
    let mimeapps = config_dir().join("mimeapps.list");
    if let Ok(text) = std::fs::read_to_string(&mimeapps) {
        let ids = all_desktop_ids();
        let mut stale: Vec<String> = Vec::new();
        for line in text.lines() {
            if let Some((_, apps)) = line.split_once('=') {
                for app in apps.split(';').map(str::trim).filter(|a| !a.is_empty()) {
                    if !ids.contains(app) && !stale.iter().any(|s| s == app) {
                        stale.push(app.to_string());
                    }
                }
            }
        }
        for app in stale {
            out.push(Issue { kind: IssueKind::StaleAssociation, path: mimeapps.clone(), detail: app, bytes: 0 });
        }
    }
    for p in pkgmgr::flatpak_leftovers() {
        let bytes = fsutil::tree_size(&p, &[]).0;
        let id = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(Issue { kind: IssueKind::FlatpakLeftover, path: p, detail: id, bytes });
    }
    if let Ok(text) = fsutil::run("systemctl", &["--user", "--failed", "--no-legend", "--plain"]) {
        for l in text.lines() {
            if let Some(unit) = l.split_whitespace().next() {
                out.push(Issue { kind: IssueKind::FailedService, path: PathBuf::from(unit), detail: l.trim().to_string(), bytes: 0 });
            }
        }
    }
    out
}

/// Where backups of fixed files go.
pub fn backup_dir() -> PathBuf {
    data_dir().join("dustpan/backups").join(chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string())
}

fn backup(file: &Path, dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let rel = file.strip_prefix(home()).unwrap_or(file);
    let dest = dir.join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let meta = std::fs::symlink_metadata(file)?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(file)?, &dest)?;
    } else {
        std::fs::copy(file, &dest)?;
    }
    Ok(())
}

/// Fixes the given issues. Files are backed up (or trashed) first. Returns fixed count and errors.
pub fn fix(issues: &[Issue]) -> (usize, Vec<String>) {
    let dir = backup_dir();
    let mut fixed = 0;
    let mut errors = Vec::new();
    let mut stale_apps: Vec<String> = Vec::new();
    for i in issues {
        let r: anyhow::Result<()> = match i.kind {
            IssueKind::BrokenLauncher | IssueKind::BrokenAutostart | IssueKind::DeadSymlink => {
                backup(&i.path, &dir).and_then(|_| Ok(std::fs::remove_file(&i.path)?))
            }
            IssueKind::FlatpakLeftover => fsutil::trash(&i.path),
            IssueKind::FailedService => fsutil::run("systemctl", &["--user", "reset-failed", &i.path.to_string_lossy()]).map(|_| ()),
            IssueKind::StaleAssociation => {
                stale_apps.push(i.detail.clone());
                Ok(())
            }
        };
        match r {
            Ok(()) => fixed += 1,
            Err(e) => errors.push(format!("{}: {e}", i.path.display())),
        }
    }
    if !stale_apps.is_empty() {
        let mimeapps = config_dir().join("mimeapps.list");
        if let Err(e) = backup(&mimeapps, &dir).and_then(|_| remove_associations(&mimeapps, &stale_apps)) {
            errors.push(tr!("mimeapps.list: {0}", e));
        }
    }
    (fixed, errors)
}

/// Rewrites mimeapps.list without the given desktop ids; drops lines left empty.
fn remove_associations(file: &Path, apps: &[String]) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let mut out = Vec::new();
    for line in text.lines() {
        match line.split_once('=') {
            Some((key, list)) if !line.starts_with('[') && !line.starts_with('#') => {
                let kept: Vec<&str> = list.split(';').map(str::trim).filter(|a| !a.is_empty() && !apps.iter().any(|x| x == a)).collect();
                if !kept.is_empty() {
                    out.push(format!("{key}={};", kept.join(";")));
                }
            }
            _ => out.push(line.to_string()),
        }
    }
    std::fs::write(file, out.join("\n") + "\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_program_skips_env_and_args() {
        assert_eq!(exec_program("env FOO=1 bar --x %U").as_deref(), Some("bar"));
        assert_eq!(exec_program("/usr/bin/foo %F").as_deref(), Some("/usr/bin/foo"));
        assert_eq!(exec_program("/usr/bin/env -u HOME -C /tmp -i A=1 bar").as_deref(), Some("bar"));
        assert_eq!(exec_program(r#"env -S "bar --x""#).as_deref(), Some("bar"));
        assert_eq!(exec_program(r#"env -S "GDK_BACKEND=x11 bar --x""#).as_deref(), Some("bar"));
        assert_eq!(exec_program(r#""/opt/My App/run" %U"#).as_deref(), Some("/opt/My App/run"));
        assert_eq!(exec_program(r#""/opt/a\"b" x"#).as_deref(), Some("/opt/a\"b"));
    }

    #[test]
    fn dead_links_skip_app_lock_links() {
        let dir = fsutil::testdir::new("dead");
        std::os::unix::fs::symlink("host-1234", dir.join("SingletonLock")).unwrap();
        std::os::unix::fs::symlink("/nonexistent/dustpan-test", dir.join("old-tool")).unwrap();
        std::os::unix::fs::symlink(dir.join("old-tool"), dir.join("chain")).unwrap();
        let mut found: Vec<String> = dead_links(&dir).iter().map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        found.sort();
        assert_eq!(found, ["chain", "old-tool"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn desktop_ids_include_subfolders() {
        let dir = fsutil::testdir::new("ids");
        std::fs::create_dir_all(dir.join("wine/Programs")).unwrap();
        std::fs::write(dir.join("a.desktop"), "").unwrap();
        std::fs::write(dir.join("wine/Programs/b.desktop"), "").unwrap();
        let mut ids = desktop_ids_in(&dir);
        ids.sort();
        assert_eq!(ids, ["a.desktop", "wine-Programs-b.desktop"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn detects_a_broken_launcher() {
        let dir = fsutil::testdir::new("hyg");
        let f = dir.join("x.desktop");
        std::fs::write(&f, "[Desktop Entry]\nType=Application\nName=X\nExec=/nonexistent/dustpan-test-bin %U\n").unwrap();
        assert!(broken_desktop(&f).is_some());
        std::fs::write(&f, "[Desktop Entry]\nType=Application\nName=X\nExec=sh -c true\n").unwrap();
        assert!(broken_desktop(&f).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn removes_only_stale_associations() {
        let dir = fsutil::testdir::new("mime");
        let f = dir.join("mimeapps.list");
        std::fs::write(&f, "[Default Applications]\ntext/plain=gone.desktop;org.gnome.TextEditor.desktop;\nimage/png=gone.desktop;\n")
            .unwrap();
        remove_associations(&f, &["gone.desktop".into()]).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("text/plain=org.gnome.TextEditor.desktop;"));
        assert!(!text.contains("image/png"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
