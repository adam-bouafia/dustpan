//! Startup manager: XDG autostart entries, systemd user and system units, cron, boot time.

use std::path::{Path, PathBuf};

use super::fsutil::{self, config_dir, run, run_any};
use super::pkgmgr::read_desktop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// ~/.config/autostart or /etc/xdg/autostart
    Autostart,
    /// systemctl --user
    UserUnit,
    /// systemctl (system-wide, needs password to change)
    SystemUnit,
    /// crontab -l (read only)
    Cron,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: Kind,
    /// File name (autostart) or unit name.
    pub id: String,
    pub name: String,
    pub command: String,
    pub enabled: bool,
    /// Set outside the user's own files: an autostart file in /etc/xdg/autostart (we disable it
    /// with a user override), a system unit, or a user unit enabled for every account, which
    /// `systemctl --user disable` cannot switch off.
    pub system_file: bool,
    pub path: Option<PathBuf>,
}

const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart";

fn user_autostart() -> PathBuf {
    config_dir().join("autostart")
}

fn is_enabled(map: &std::collections::BTreeMap<String, String>) -> bool {
    map.get("Hidden").is_none_or(|v| v != "true") && map.get("X-GNOME-Autostart-enabled").is_none_or(|v| v != "false")
}

/// Desktop names of this session (`XDG_CURRENT_DESKTOP` is a colon-separated list such as `ubuntu:GNOME`).
fn current_desktops() -> Vec<String> {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(str::to_string).collect()
}

/// False for an entry this desktop never starts (`OnlyShowIn` / `NotShowIn`). Unknown desktop: every entry counts.
fn runs_here(map: &std::collections::BTreeMap<String, String>, desktops: &[String]) -> bool {
    let lists = |key: &str| map.get(key).is_some_and(|v| v.split(';').any(|x| desktops.iter().any(|d| d.eq_ignore_ascii_case(x))));
    desktops.is_empty() || ((!map.contains_key("OnlyShowIn") || lists("OnlyShowIn")) && !lists("NotShowIn"))
}

/// Login apps from both autostart folders that this desktop starts. A user file overrides a system file of the same
/// name. It leaves out entries for other desktops: their switch would show On for something that never starts.
pub fn autostart_entries() -> Vec<Entry> {
    let desktops = current_desktops();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Entry> = Vec::new();
    for (dir, system) in [(user_autostart(), false), (PathBuf::from(SYSTEM_AUTOSTART), true)] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let id = e.file_name().to_string_lossy().into_owned();
            if !seen.insert(id.clone()) {
                if let Some(o) = out.iter_mut().find(|o| o.id == id) {
                    o.system_file |= system;
                }
                continue;
            }
            let d = read_desktop(&p);
            if !runs_here(&d, &desktops) {
                continue;
            }
            out.push(Entry {
                kind: Kind::Autostart,
                name: d.get("Name").cloned().unwrap_or_else(|| id.trim_end_matches(".desktop").to_string()),
                command: d.get("Exec").cloned().unwrap_or_default(),
                enabled: is_enabled(&d),
                system_file: system,
                path: Some(p),
                id,
            });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Turns a login app on or off. System entries are switched off by a user copy with Hidden=true.
pub fn set_autostart(entry: &Entry, enabled: bool) -> anyhow::Result<()> {
    set_autostart_in(&user_autostart(), Path::new(SYSTEM_AUTOSTART), entry, enabled)
}

fn set_autostart_in(user_dir: &Path, system_dir: &Path, entry: &Entry, enabled: bool) -> anyhow::Result<()> {
    let user_file = user_dir.join(&entry.id);
    std::fs::create_dir_all(user_dir)?;
    let source = if user_file.exists() { user_file.clone() } else { entry.path.clone().ok_or_else(|| anyhow::anyhow!("no file"))? };
    let text = std::fs::read_to_string(&source)?;
    let mut lines: Vec<String> = Vec::new();
    let mut in_main = false;
    let mut wrote = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_main && !wrote {
                lines.push(format!("Hidden={}", !enabled));
                wrote = true;
            }
            in_main = t == "[Desktop Entry]";
        } else if in_main && (t.starts_with("Hidden=") || t.starts_with("X-GNOME-Autostart-enabled=")) {
            continue;
        }
        lines.push(line.to_string());
    }
    if !wrote {
        lines.push(format!("Hidden={}", !enabled));
    }
    if enabled && entry.system_file && source == user_file {
        // The override only existed to hide the system entry: removing it restores the default.
        let original = system_dir.join(&entry.id);
        if original.exists() && is_enabled(&read_desktop(&original)) {
            std::fs::remove_file(&user_file)?;
            return Ok(());
        }
    }
    std::fs::write(&user_file, lines.join("\n") + "\n")?;
    Ok(())
}

/// Deletes a user login entry (system ones can only be disabled).
pub fn delete_autostart(entry: &Entry) -> anyhow::Result<()> {
    let user_file = user_autostart().join(&entry.id);
    if entry.system_file { set_autostart(entry, false) } else { fsutil::trash(&user_file) }
}

/// Adds a login app.
pub fn add_autostart(name: &str, command: &str) -> anyhow::Result<PathBuf> {
    let (file, text) = autostart_entry(name, command);
    let dir = user_autostart();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file);
    if path.exists() {
        anyhow::bail!("{} already exists", path.display());
    }
    std::fs::write(&path, text)?;
    Ok(path)
}

/// File name and text of a login entry. Values stay on one line: a newline would start a new key.
fn autostart_entry(name: &str, command: &str) -> (String, String) {
    let (name, command) = (name.replace(['\n', '\r'], " "), command.replace(['\n', '\r'], " "));
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let slug = match slug.trim_matches('-') {
        "" => "login-app",
        s => s,
    };
    (format!("{slug}.desktop"), format!("[Desktop Entry]\nType=Application\nName={name}\nExec={command}\nX-GNOME-Autostart-enabled=true\n"))
}

/// Unit names the user enabled themselves: symlinks in ~/.config/systemd/user and its *.wants folders.
fn user_links() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let root = config_dir().join("systemd/user");
    let mut dirs = vec![root.clone()];
    if let Ok(rd) = std::fs::read_dir(&root) {
        dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    for dir in dirs {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_symlink()) {
                out.insert(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    out
}

fn units(user: bool) -> Vec<Entry> {
    let links = if user { user_links() } else { Default::default() };
    let mut args = vec!["list-unit-files", "--type=service,timer", "--no-legend", "--no-pager"];
    if user {
        args.insert(0, "--user");
    }
    let Ok(text) = run("systemctl", &args) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (unit, state) = (*f.first()?, *f.get(1)?);
            if !matches!(state, "enabled" | "disabled") || unit.contains('@') {
                return None;
            }
            Some(Entry {
                kind: if user { Kind::UserUnit } else { Kind::SystemUnit },
                id: unit.to_string(),
                name: unit.trim_end_matches(".service").to_string(),
                command: String::new(),
                enabled: state == "enabled",
                system_file: !user || (state == "enabled" && !links.contains(unit)),
                path: None,
            })
        })
        .collect()
}

/// Adds the Description= of each unit in one systemctl call.
fn describe(entries: &mut [Entry], user: bool) {
    if entries.is_empty() {
        return;
    }
    let mut args: Vec<String> = vec!["show".into(), "-p".into(), "Id,Description".into()];
    if user {
        args.insert(0, "--user".into());
    }
    args.extend(entries.iter().map(|e| e.id.clone()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let Ok((text, _)) = run_any("systemctl", &refs) else { return };
    let mut id = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Id=") {
            id = v.to_string();
        } else if let Some(v) = line.strip_prefix("Description=")
            && let Some(e) = entries.iter_mut().find(|e| e.id == id)
        {
            e.command = v.to_string();
        }
    }
}

pub fn user_units() -> Vec<Entry> {
    let mut v = units(true);
    describe(&mut v, true);
    v
}

pub fn system_units() -> Vec<Entry> {
    let mut v = units(false);
    describe(&mut v, false);
    v
}

/// Enables or disables a user unit at login (does not stop it now).
pub fn set_user_unit(unit: &str, enabled: bool) -> anyhow::Result<()> {
    if !super::privilege::valid_name(unit) {
        anyhow::bail!("bad unit name");
    }
    run("systemctl", &["--user", if enabled { "enable" } else { "disable" }, unit]).map(|_| ())
}

/// The user's crontab lines (read only).
pub fn cron_entries() -> Vec<Entry> {
    if fsutil::which("crontab").is_none() {
        return Vec::new();
    }
    run_any("crontab", &["-l"])
        .map(|(o, _)| {
            o.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .enumerate()
                .map(|(i, l)| Entry {
                    kind: Kind::Cron,
                    id: format!("cron-{i}"),
                    name: l.to_string(),
                    command: l.to_string(),
                    enabled: true,
                    system_file: false,
                    path: None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `systemd-analyze` total plus the slowest units.
pub fn boot_time() -> (String, Vec<(String, String)>) {
    let total = run("systemd-analyze", &[]).map(|s| s.lines().next().unwrap_or("").to_string()).unwrap_or_default();
    let blame = run("systemd-analyze", &["blame", "--no-pager"])
        .unwrap_or_default()
        .lines()
        .take(12)
        .filter_map(|l| {
            let l = l.trim();
            let (time, unit) = l.rsplit_once(' ')?;
            Some((unit.to_string(), time.trim().to_string()))
        })
        .collect();
    (total, blame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_entries_stay_one_key_per_line() {
        let (file, text) = autostart_entry("Ура!\nExec=evil", "tool --x\r\nHidden=true");
        assert_eq!(file, "exec-evil.desktop");
        assert_eq!(text.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
        assert!(!text.lines().any(|l| l.starts_with("Hidden=")));
        assert_eq!(autostart_entry("Ура", "x").0, "login-app.desktop");
    }

    #[test]
    fn enabled_flags_are_read() {
        let mut m = std::collections::BTreeMap::new();
        assert!(is_enabled(&m));
        m.insert("Hidden".to_string(), "true".to_string());
        assert!(!is_enabled(&m));
        m.clear();
        m.insert("X-GNOME-Autostart-enabled".to_string(), "false".to_string());
        assert!(!is_enabled(&m));
    }

    #[test]
    fn entries_for_other_desktops_are_left_out() {
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let gnome = ["ubuntu".to_string(), "GNOME".to_string()];
        assert!(runs_here(&map(&[]), &gnome));
        assert!(runs_here(&map(&[("OnlyShowIn", "GNOME;KDE;")]), &gnome));
        assert!(!runs_here(&map(&[("OnlyShowIn", "KDE;XFCE;")]), &gnome));
        assert!(!runs_here(&map(&[("NotShowIn", "GNOME;")]), &gnome));
        assert!(runs_here(&map(&[("NotShowIn", "KDE;LXQt;")]), &gnome));
        assert!(runs_here(&map(&[("NotShowIn", "GNOME;")]), &[]));
    }

    #[test]
    fn system_entry_switches_off_and_back_on() {
        let dir = fsutil::testdir::new("autostart");
        let (user, system) = (dir.join("user"), dir.join("system"));
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("a.desktop"), "[Desktop Entry]\nName=A\nExec=a\nX-GNOME-Autostart-enabled=true\n").unwrap();
        let mut e = Entry {
            kind: Kind::Autostart,
            id: "a.desktop".into(),
            name: "A".into(),
            command: "a".into(),
            enabled: true,
            system_file: true,
            path: Some(system.join("a.desktop")),
        };
        set_autostart_in(&user, &system, &e, false).unwrap();
        assert!(!is_enabled(&read_desktop(&user.join("a.desktop"))));
        e.path = Some(user.join("a.desktop"));
        set_autostart_in(&user, &system, &e, true).unwrap();
        assert!(!user.join("a.desktop").exists(), "switching back on removes the override");
        assert!(std::fs::read_to_string(system.join("a.desktop")).unwrap().contains("Exec=a"), "system file untouched");
    }

    #[test]
    fn user_entry_disabled_by_gnome_key_switches_on() {
        let dir = fsutil::testdir::new("autostart-user");
        let user = dir.join("user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            user.join("b.desktop"),
            "[Desktop Entry]\nName=B\nExec=b\nX-GNOME-Autostart-enabled=false\n[Desktop Action x]\nName=X\n",
        )
        .unwrap();
        let e = Entry {
            kind: Kind::Autostart,
            id: "b.desktop".into(),
            name: "B".into(),
            command: "b".into(),
            enabled: false,
            system_file: false,
            path: Some(user.join("b.desktop")),
        };
        set_autostart_in(&user, &dir.join("none"), &e, true).unwrap();
        let text = std::fs::read_to_string(user.join("b.desktop")).unwrap();
        assert!(is_enabled(&read_desktop(&user.join("b.desktop"))));
        assert!(!text.contains("X-GNOME-Autostart-enabled"));
        assert!(text.contains("[Desktop Action x]\nName=X"), "other sections kept");
    }
}
