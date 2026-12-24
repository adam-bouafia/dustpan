//! Package managers (dnf, apt, pacman, zypper) and Flatpak / Snap.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::Reporter;
use super::fsutil::{self, run, run_any, which};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pm {
    Dnf,
    Apt,
    Pacman,
    Zypper,
}

/// The system package manager, if a supported one is installed.
pub fn detect() -> Option<Pm> {
    if which("dnf").is_some() || which("dnf5").is_some() {
        Some(Pm::Dnf)
    } else if which("apt-get").is_some() {
        Some(Pm::Apt)
    } else if which("pacman").is_some() {
        Some(Pm::Pacman)
    } else if which("zypper").is_some() {
        Some(Pm::Zypper)
    } else {
        None
    }
}

impl Pm {
    pub fn name(self) -> &'static str {
        match self {
            Pm::Dnf => "DNF",
            Pm::Apt => "APT",
            Pm::Pacman => "pacman",
            Pm::Zypper => "Zypper",
        }
    }

    /// Where downloaded packages and metadata are cached.
    pub fn cache_dirs(self) -> Vec<PathBuf> {
        let dirs: &[&str] = match self {
            Pm::Dnf => &["/var/cache/libdnf5", "/var/cache/dnf"],
            Pm::Apt => &["/var/cache/apt/archives"],
            Pm::Pacman => &["/var/cache/pacman/pkg"],
            Pm::Zypper => &["/var/cache/zypp/packages"],
        };
        dirs.iter().map(PathBuf::from).filter(|p| p.exists()).collect()
    }

    pub fn clean_cache_cmd(self) -> (&'static str, Vec<&'static str>) {
        match self {
            Pm::Dnf => ("dnf", vec!["clean", "all"]),
            Pm::Apt => ("apt-get", vec!["clean"]),
            Pm::Pacman if which("paccache").is_some() => ("paccache", vec!["-rk1"]),
            Pm::Pacman => ("pacman", vec!["-Sc", "--noconfirm"]),
            Pm::Zypper => ("zypper", vec!["clean", "--all"]),
        }
    }

    /// A single command that removes unneeded packages, when the manager has one.
    pub fn autoremove_cmd(self) -> Option<(&'static str, Vec<&'static str>)> {
        match self {
            Pm::Dnf => Some(("dnf", vec!["-y", "autoremove"])),
            Pm::Apt => Some(("apt-get", vec!["-y", "autoremove", "--purge"])),
            Pm::Pacman | Pm::Zypper => None,
        }
    }

    /// Packages that were pulled in as dependencies and are no longer needed.
    pub fn unneeded(self) -> Vec<String> {
        let lines = |out: anyhow::Result<String>| -> Vec<String> {
            out.map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
        };
        match self {
            // Installed packages only: no repository is loaded, so a scan never downloads metadata.
            Pm::Dnf => lines(run("dnf", &["repoquery", "--disablerepo=*", "--unneeded", "-q", "--qf", "%{name}\n"])),
            Pm::Apt => run("apt-get", &["-s", "autoremove"])
                .map(|s| {
                    s.lines()
                        .filter_map(|l| l.strip_prefix("Remv "))
                        .filter_map(|l| l.split_whitespace().next())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            Pm::Pacman => lines(run_any("pacman", &["-Qdtq"]).map(|(o, _)| o)),
            Pm::Zypper => run("zypper", &["-q", "packages", "--unneeded"])
                .map(|s| {
                    s.lines().filter(|l| l.starts_with('i')).filter_map(|l| l.split('|').nth(2).map(|n| n.trim().to_string())).collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Installed kernels other than the running one and the newest one (dnf only).
    pub fn old_kernels(self) -> Vec<String> {
        if self != Pm::Dnf {
            return Vec::new();
        }
        let running = run("uname", &["-r"]).unwrap_or_default().trim().to_string();
        if running.is_empty() {
            return Vec::new();
        }
        run("dnf", &["repoquery", "--disablerepo=*", "--installonly", "--latest-limit=-1", "-q", "--qf", "%{name}-%{evr}.%{arch}\n"])
            .map(|s| s.lines().map(str::trim).filter(|l| l.starts_with("kernel") && !l.contains(&running)).map(String::from).collect())
            .unwrap_or_default()
    }

    pub fn remove_cmd(self, names: &[String]) -> (&'static str, Vec<String>) {
        let (p, base): (&str, &[&str]) = match self {
            Pm::Dnf => ("dnf", &["-y", "remove"]),
            Pm::Apt => ("apt-get", &["-y", "remove"]),
            Pm::Pacman => ("pacman", &["-R", "--noconfirm"]),
            Pm::Zypper => ("zypper", &["-n", "remove"]),
        };
        let mut args: Vec<String> = base.iter().map(|s| s.to_string()).collect();
        args.push("--".into());
        args.extend(names.iter().cloned());
        (p, args)
    }

    /// Installed packages that need one of `names`. dnf, zypper and apt would remove them too,
    /// without asking; pacman -R refuses by itself.
    // shortcut: the helper refuses such removals; a confirm that lists them and removes them all is the upgrade.
    pub fn dependents(self, names: &[String]) -> anyhow::Result<Vec<String>> {
        let with = |base: &[&'static str]| -> Vec<&str> { base.iter().copied().chain(names.iter().map(String::as_str)).collect() };
        match self {
            Pm::Dnf | Pm::Zypper => match run("rpm", &with(&["-e", "--test", "--"])) {
                Ok(_) => Ok(Vec::new()),
                Err(e) => match needed_by(&e.to_string()) {
                    found if found.is_empty() => Err(e),
                    found => Ok(found),
                },
            },
            Pm::Apt => Ok(apt_removals(&run("apt-get", &with(&["-s", "remove", "--"]))?, names)),
            Pm::Pacman => Ok(Vec::new()),
        }
    }

    pub fn upgrade_cmds(self, names: &[String]) -> Vec<(&'static str, Vec<String>)> {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let with = |mut v: Vec<String>| {
            v.extend(names.iter().cloned());
            v
        };
        match self {
            Pm::Dnf => vec![("dnf", with(s(&["-y", "upgrade", "--refresh"])))],
            Pm::Apt if names.is_empty() => vec![("apt-get", s(&["update"])), ("apt-get", s(&["-y", "upgrade"]))],
            Pm::Apt => vec![("apt-get", s(&["update"])), ("apt-get", with(s(&["-y", "install", "--only-upgrade"])))],
            // Partial upgrades are unsupported on Arch, so always do the full one.
            Pm::Pacman => vec![("pacman", s(&["-Syu", "--noconfirm"]))],
            Pm::Zypper => vec![("zypper", with(s(&["-n", "update"])))],
        }
    }

    /// Pending updates as (name, new version, source).
    pub fn updates(self) -> anyhow::Result<Vec<Update>> {
        let mut out = Vec::new();
        match self {
            Pm::Dnf => {
                let (text, code) = run_any("dnf", &["check-upgrade", "-q", "--refresh"])?;
                if code != 0 && code != 100 {
                    anyhow::bail!("dnf check-upgrade failed with code {code}");
                }
                for l in text.lines() {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    if f.len() == 3 && f[0].contains('.') && !l.starts_with(' ') {
                        let name = f[0].rsplit_once('.').map(|(n, _)| n).unwrap_or(f[0]);
                        out.push(Update {
                            name: name.into(),
                            title: name.into(),
                            current: String::new(),
                            version: f[1].into(),
                            source: f[2].into(),
                            kind: UpdateKind::System,
                        });
                    }
                }
            }
            Pm::Apt => {
                for l in run("apt", &["list", "--upgradable"])?.lines() {
                    if let Some((name, rest)) = l.split_once('/') {
                        let f: Vec<&str> = rest.split_whitespace().collect();
                        if f.len() >= 2 {
                            // "foo/stable 1.2 amd64 [upgradable from: 1.1]"
                            let current = rest.split_once("from: ").map(|(_, v)| v.trim_end_matches(']').to_string()).unwrap_or_default();
                            out.push(Update {
                                name: name.into(),
                                title: name.into(),
                                current,
                                version: f[1].into(),
                                source: f[0].into(),
                                kind: UpdateKind::System,
                            });
                        }
                    }
                }
            }
            Pm::Pacman => {
                let text = if which("checkupdates").is_some() { run_any("checkupdates", &[])?.0 } else { run_any("pacman", &["-Qu"])?.0 };
                for l in text.lines() {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    if f.len() >= 4 {
                        out.push(Update {
                            name: f[0].into(),
                            title: f[0].into(),
                            current: f[1].into(),
                            version: f[3].into(),
                            source: "pacman".into(),
                            kind: UpdateKind::System,
                        });
                    }
                }
            }
            Pm::Zypper => {
                for l in run("zypper", &["-q", "list-updates"])?.lines() {
                    let f: Vec<&str> = l.split('|').map(str::trim).collect();
                    if f.len() >= 6 && f[0] == "v" {
                        out.push(Update {
                            name: f[2].into(),
                            title: f[2].into(),
                            current: f[3].into(),
                            version: f[4].into(),
                            source: f[1].into(),
                            kind: UpdateKind::System,
                        });
                    }
                }
            }
        }
        if self == Pm::Dnf {
            let names: Vec<String> = out.iter().map(|u| u.name.clone()).collect();
            let installed = self.package_details(&names);
            for u in &mut out {
                if let Some((_, v)) = installed.get(&u.name) {
                    u.current = v.clone();
                }
            }
        }
        Ok(out)
    }

    /// Owning package of each file, in one call.
    fn owners(self, files: &[PathBuf]) -> HashMap<PathBuf, String> {
        let mut map = HashMap::new();
        if files.is_empty() {
            return map;
        }
        let args: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match self {
            Pm::Dnf | Pm::Zypper => {
                let mut a = vec!["-qf", "--qf", "%{NAME}\n"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("rpm", &a) {
                    for (file, line) in files.iter().zip(out.lines()) {
                        if !line.contains(' ') {
                            map.insert(file.clone(), line.trim().to_string());
                        }
                    }
                }
            }
            Pm::Apt => {
                let mut a = vec!["-S"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("dpkg", &a) {
                    for l in out.lines() {
                        if let Some((pkg, path)) = l.split_once(": ") {
                            map.insert(PathBuf::from(path.trim()), pkg.split(':').next().unwrap_or(pkg).to_string());
                        }
                    }
                }
            }
            Pm::Pacman => {
                let mut a = vec!["-Qoq"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("pacman", &a) {
                    for (file, line) in files.iter().zip(out.lines()) {
                        map.insert(file.clone(), line.trim().to_string());
                    }
                }
            }
        }
        map
    }

    /// Size and version per package name.
    fn package_details(self, names: &[String]) -> HashMap<String, (u64, String)> {
        let mut map = HashMap::new();
        if names.is_empty() {
            return map;
        }
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        match self {
            Pm::Dnf | Pm::Zypper => {
                let mut a = vec!["-q", "--qf", "%{NAME}\t%{SIZE}\t%{VERSION}-%{RELEASE}\n"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("rpm", &a) {
                    for l in out.lines() {
                        let f: Vec<&str> = l.split('\t').collect();
                        if f.len() == 3 {
                            map.insert(f[0].into(), (f[1].parse().unwrap_or(0), f[2].into()));
                        }
                    }
                }
            }
            Pm::Apt => {
                let mut a = vec!["-W", "-f=${Package}\t${Installed-Size}\t${Version}\n"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("dpkg-query", &a) {
                    for l in out.lines() {
                        let f: Vec<&str> = l.split('\t').collect();
                        if f.len() == 3 {
                            map.insert(f[0].into(), (f[1].parse::<u64>().unwrap_or(0) * 1024, f[2].into()));
                        }
                    }
                }
            }
            Pm::Pacman => {
                let mut a = vec!["-Q"];
                a.extend(&refs);
                if let Ok((out, _)) = run_any("pacman", &a) {
                    for l in out.lines() {
                        if let Some((n, v)) = l.split_once(' ') {
                            map.insert(n.into(), (0, v.into()));
                        }
                    }
                }
            }
        }
        map
    }

    /// Every installed package (name, version, size, summary).
    pub fn all_packages(self) -> Vec<App> {
        let mut out = Vec::new();
        let rows: Vec<(String, String, u64, String)> = match self {
            Pm::Dnf | Pm::Zypper => run("rpm", &["-qa", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\t%{SIZE}\t%{SUMMARY}\n"])
                .unwrap_or_default()
                .lines()
                .filter_map(|l| {
                    let f: Vec<&str> = l.splitn(4, '\t').collect();
                    (f.len() == 4).then(|| (f[0].into(), f[1].into(), f[2].parse().unwrap_or(0), f[3].into()))
                })
                .collect(),
            Pm::Apt => run("dpkg-query", &["-W", "-f=${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n"])
                .unwrap_or_default()
                .lines()
                .filter_map(|l| {
                    let f: Vec<&str> = l.splitn(4, '\t').collect();
                    (f.len() == 4).then(|| (f[0].into(), f[1].into(), f[2].parse::<u64>().unwrap_or(0) * 1024, f[3].into()))
                })
                .collect(),
            Pm::Pacman => run("pacman", &["-Q"])
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.split_once(' ').map(|(n, v)| (n.into(), v.into(), 0, String::new())))
                .collect(),
        };
        for (name, version, size, summary) in rows {
            out.push(App {
                id: name.clone(),
                name,
                version,
                size,
                summary,
                source: Source::System,
                desktop_file: None,
                installation: String::new(),
            });
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    System,
    Flatpak,
    Snap,
    Firmware,
}

#[derive(Debug, Clone)]
pub struct Update {
    /// Package name, Flatpak app ID, snap name or device name: what the tool's output mentions.
    pub name: String,
    /// Human name where the source has one (Flatpak), otherwise the same as `name`.
    pub title: String,
    /// Installed version, empty when unknown.
    pub current: String,
    pub version: String,
    pub source: String,
    pub kind: UpdateKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    System,
    Flatpak,
    Snap,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::System => "System package",
            Source::Flatpak => "Flatpak",
            Source::Snap => "Snap",
        }
    }
}

/// An installed application.
#[derive(Debug, Clone)]
pub struct App {
    /// Package name, Flatpak application id or snap name.
    pub id: String,
    pub name: String,
    pub version: String,
    pub size: u64,
    pub summary: String,
    pub source: Source,
    pub desktop_file: Option<PathBuf>,
    /// "user" or "system" for Flatpaks.
    pub installation: String,
}

/// Reads Name=, Comment=, Exec=, NoDisplay= from a .desktop file's main group.
pub fn read_desktop(path: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    let mut in_main = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if in_main && let Some((k, v)) = line.split_once('=') {
            map.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
        }
    }
    map
}

/// The packages in rpm's "x is needed by (installed) pkg" lines.
fn needed_by(text: &str) -> Vec<String> {
    let mut found: Vec<String> =
        text.lines().filter_map(|l| l.split_once(" is needed by (installed) ")).map(|(_, p)| p.trim().to_string()).collect();
    found.sort();
    found.dedup();
    found
}

/// The packages in apt-get's "Remv pkg [version]" lines that were not asked for.
fn apt_removals(text: &str, names: &[String]) -> Vec<String> {
    let base = |p: &str| p.split(':').next().unwrap_or(p).to_string();
    text.lines()
        .filter_map(|l| l.strip_prefix("Remv ")?.split_whitespace().next().map(base))
        .filter(|p| !names.iter().any(|n| base(n) == *p))
        .collect()
}

/// Parses Flatpak's human sizes such as "21.0 MB" or "715.3 kB".
fn parse_flatpak_size(s: &str) -> u64 {
    let s = s.replace('\u{a0}', " ");
    let mut parts = s.split_whitespace();
    let n: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let mult = match parts.next().unwrap_or("B").to_ascii_uppercase().as_str() {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.0,
    };
    (n * mult) as u64
}

/// Installed Flatpak applications.
pub fn flatpak_apps() -> Vec<App> {
    if which("flatpak").is_none() {
        return Vec::new();
    }
    run("flatpak", &["list", "--app", "--columns=application,name,version,size,installation"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 5).then(|| App {
                id: f[0].into(),
                name: f[1].into(),
                version: f[2].into(),
                size: parse_flatpak_size(f[3]),
                summary: String::new(),
                source: Source::Flatpak,
                desktop_file: None,
                installation: f[4].trim().into(),
            })
        })
        .collect()
}

/// Installed snaps (except the base system snaps).
pub fn snap_apps() -> Vec<App> {
    if which("snap").is_none() {
        return Vec::new();
    }
    run("snap", &["list"])
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let base = ["core", "core18", "core20", "core22", "core24", "snapd", "bare"];
            (f.len() >= 2 && !base.contains(&f[0]) && !f[0].starts_with("gnome-") && !f[0].starts_with("gtk-")).then(|| App {
                id: f[0].into(),
                name: f[0].into(),
                version: f[1].into(),
                size: 0,
                summary: String::new(),
                source: Source::Snap,
                desktop_file: None,
                installation: String::new(),
            })
        })
        .collect()
}

/// Applications with a launcher: system packages that own a .desktop file, plus Flatpaks and snaps.
pub fn desktop_apps() -> Vec<App> {
    let mut apps = Vec::new();
    if let Some(pm) = detect() {
        let mut files = Vec::new();
        for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "desktop") {
                        let d = read_desktop(&p);
                        let hidden = d.get("NoDisplay").is_some_and(|v| v == "true") || d.get("Type").is_some_and(|t| t != "Application");
                        if !hidden {
                            files.push(p);
                        }
                    }
                }
            }
        }
        let owners = pm.owners(&files);
        let mut by_pkg: BTreeMap<String, PathBuf> = BTreeMap::new();
        for (file, pkg) in &owners {
            by_pkg.entry(pkg.clone()).or_insert_with(|| file.clone());
        }
        let names: Vec<String> = by_pkg.keys().cloned().collect();
        let details = pm.package_details(&names);
        for (pkg, file) in by_pkg {
            let d = read_desktop(&file);
            let (size, version) = details.get(&pkg).cloned().unwrap_or_default();
            apps.push(App {
                id: pkg.clone(),
                name: d.get("Name").cloned().unwrap_or_else(|| pkg.clone()),
                version,
                size,
                summary: d.get("Comment").cloned().unwrap_or_default(),
                source: Source::System,
                desktop_file: Some(file),
                installation: String::new(),
            });
        }
    }
    apps.extend(flatpak_apps());
    apps.extend(snap_apps());
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// Uninstalls Flatpaks (Flatpak asks for the password itself for system installs).
pub fn remove_flatpaks(apps: &[App], delete_data: bool) -> anyhow::Result<String> {
    let mut log = String::new();
    for inst in ["user", "system"] {
        let ids: Vec<&str> = apps.iter().filter(|a| a.source == Source::Flatpak && a.installation == inst).map(|a| a.id.as_str()).collect();
        if ids.is_empty() {
            continue;
        }
        let flag = format!("--{inst}");
        let mut args = vec!["uninstall", "-y", "--noninteractive", flag.as_str()];
        if delete_data {
            args.push("--delete-data");
        }
        args.extend(ids);
        log.push_str(&run("flatpak", &args)?);
    }
    Ok(log)
}

/// Removes Flatpak runtimes nothing uses any more.
pub fn flatpak_remove_unused() -> anyhow::Result<String> {
    let mut log = run("flatpak", &["uninstall", "--unused", "-y", "--noninteractive", "--user"]).unwrap_or_default();
    log.push_str(&run("flatpak", &["uninstall", "--unused", "-y", "--noninteractive", "--system"])?);
    Ok(log)
}

/// Removes snaps (snapd asks for the password through polkit).
pub fn remove_snaps(apps: &[App]) -> anyhow::Result<String> {
    let names: Vec<&str> = apps.iter().filter(|a| a.source == Source::Snap).map(|a| a.id.as_str()).collect();
    if names.is_empty() {
        return Ok(String::new());
    }
    let mut args = vec!["remove"];
    args.extend(names);
    run("snap", &args)
}

/// Pending Flatpak updates for both installations, as `flatpak update` itself plans them.
/// `remote-ls --updates` is not used for the list: it reports every ref of an OCI remote (Fedora's)
/// as an update for ever, `flatpak update` then has nothing to do, and the page looped.
pub fn flatpak_updates() -> Vec<Update> {
    if which("flatpak").is_none() {
        return Vec::new();
    }
    let mut plan = Vec::new();
    for installation in ["--user", "--system"] {
        // With no terminal flatpak prints its plan and answers its own "Proceed?" with n; --no-deploy
        // keeps it harmless should a future flatpak ever answer yes.
        if let Ok((out, _)) = run_any("flatpak", &["update", installation, "--no-deploy"]) {
            plan.extend(parse_flatpak_plan(&out));
        }
    }
    if plan.is_empty() {
        return Vec::new();
    }
    let table = |args: &[&str]| -> HashMap<String, Vec<String>> {
        run("flatpak", args)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<String> = l.split('\t').map(str::to_string).collect();
                (f.len() >= 2).then(|| (format!("{}/{}", f[0], f[1]), f[2..].to_vec()))
            })
            .collect()
    };
    let installed = table(&["list", "--columns=application,branch,name,version"]);
    let remote = table(&["remote-ls", "--updates", "--columns=application,branch,version"]);
    plan_updates(plan, &installed, &remote)
}

/// (id, branch, remote) of each ref `flatpak update` would update or newly install, from its plan:
/// " 1.\t   \torg.videolan.vlc\tstable\tu\tflathub\t< 12.3 MB".
fn parse_flatpak_plan(out: &str) -> Vec<(String, String, String)> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').map(str::trim).filter(|s| !s.is_empty()).collect();
            let row = f.first()?.strip_suffix('.')?.parse::<u32>().is_ok();
            (row && f.len() >= 5 && matches!(f[3], "u" | "i")).then(|| (f[1].to_string(), f[2].to_string(), f[4].to_string()))
        })
        .collect()
}

fn plan_updates(
    plan: Vec<(String, String, String)>,
    installed: &HashMap<String, Vec<String>>,
    remote: &HashMap<String, Vec<String>>,
) -> Vec<Update> {
    plan.into_iter()
        .map(|(id, branch, origin)| {
            let key = format!("{id}/{branch}");
            let inst = installed.get(&key);
            // A translations extension has no name of its own: borrow its app's ("Pods (translations)").
            let name = inst
                .and_then(|v| v.first())
                .filter(|s| !s.is_empty())
                .cloned()
                .or_else(|| {
                    id.strip_suffix(".Locale")
                        .and_then(|app| installed.get(&format!("{app}/{branch}"))?.first().filter(|s| !s.is_empty()))
                        .map(|n| tr!("{0} (translations)", n))
                })
                .unwrap_or_else(|| id.clone());
            // Runtimes come in several branches with the same name ("Mesa"): say which one.
            let title = if branch == "stable" { name.clone() } else { format!("{name} ({branch})") };
            Update {
                title,
                current: inst.and_then(|v| v.get(1)).cloned().unwrap_or_default(),
                version: remote.get(&key).and_then(|v| v.first()).cloned().unwrap_or_default(),
                source: origin,
                kind: UpdateKind::Flatpak,
                name: id,
            }
        })
        .collect()
}

/// Firmware updates from LVFS through fwupd (the Linux answer to a driver updater).
pub fn firmware_updates() -> Vec<Update> {
    if which("fwupdmgr").is_none() {
        return Vec::new();
    }
    let Ok((out, _)) = run_any("fwupdmgr", &["get-updates", "--json", "--no-unreported-check", "--no-metadata-check"]) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&out) else { return Vec::new() };
    let mut list = Vec::new();
    for dev in json.get("Devices").and_then(|d| d.as_array()).into_iter().flatten() {
        let name = dev.get("Name").and_then(|v| v.as_str()).unwrap_or("Device");
        for rel in dev.get("Releases").and_then(|r| r.as_array()).into_iter().flatten().take(1) {
            let version = rel.get("Version").and_then(|v| v.as_str()).unwrap_or("");
            let current = dev.get("Version").and_then(|v| v.as_str()).unwrap_or("");
            list.push(Update {
                name: name.into(),
                title: name.into(),
                current: current.into(),
                version: version.into(),
                source: "LVFS".into(),
                kind: UpdateKind::Firmware,
            });
        }
    }
    list
}

/// Snap refreshes waiting.
pub fn snap_updates() -> Vec<Update> {
    if which("snap").is_none() {
        return Vec::new();
    }
    run_any("snap", &["refresh", "--list"])
        .map(|(o, _)| {
            o.lines()
                .skip(1)
                .filter_map(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    (f.len() >= 2).then(|| Update {
                        name: f[0].into(),
                        title: f[0].into(),
                        current: String::new(),
                        version: f[1].into(),
                        source: "snap".into(),
                        kind: UpdateKind::Snap,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn flatpak_update_all(r: &dyn Reporter) -> anyhow::Result<String> {
    fsutil::run_lines("flatpak", &["update", "-y", "--noninteractive"], |l| r.report(l, None))
}

pub fn firmware_update_all(r: &dyn Reporter) -> anyhow::Result<String> {
    fsutil::run_lines("fwupdmgr", &["update", "--assume-yes", "--no-reboot-check"], |l| r.report(l, None))
}

pub fn snap_refresh_all(r: &dyn Reporter) -> anyhow::Result<String> {
    fsutil::run_lines("snap", &["refresh"], |l| r.report(l, None))
}

/// True when an output line says `name` is being installed or updated.
/// shortcut: matches the action words of dnf, apt, pacman, zypper, flatpak, snap and fwupd output in
/// English (we run them with LC_ALL=C); a tool that rewords its output only loses the per-item ticks.
pub fn mentions(line: &str, name: &str) -> bool {
    let lower = line.to_lowercase();
    const ACTIONS: [&str; 8] = ["upgrading", "installing", "updating", "setting up", "refreshed", "upgraded", "installed", "writing"];
    if name.is_empty() || !ACTIONS.iter().any(|a| lower.contains(a)) {
        return false;
    }
    // The name must stand alone: "foo-1.2" or "foo (" counts, "foo-libs" does not.
    line.match_indices(name).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let mut after = line[i + name.len()..].chars();
        let ok_before = before.is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '.' || c == '_'));
        let ok_after = match after.next() {
            None => true,
            Some('-') => after.next().is_some_and(|c| c.is_ascii_digit()),
            Some('.') => after.next() == Some('.'),
            Some(c) => c.is_whitespace() || "/:(".contains(c),
        };
        ok_before && ok_after
    })
}

/// Data folders of Flatpaks that are no longer installed (~/.var/app/<id>).
pub fn flatpak_leftovers() -> Vec<PathBuf> {
    // No list, no leftovers: an empty list would make every app's data look orphaned.
    let Ok(list) = run("flatpak", &["list", "--columns=application"]) else { return Vec::new() };
    let installed: Vec<String> = list.lines().map(|s| s.trim().to_string()).collect();
    let root = fsutil::home().join(".var/app");
    let Ok(entries) = std::fs::read_dir(&root) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| p.file_name().map(|n| !installed.iter().any(|i| i.as_str() == n.to_string_lossy())).unwrap_or(false))
        .collect()
}

/// Config, data and cache folders that look like they belong to a removed package.
pub fn leftovers_for(name: &str) -> Vec<PathBuf> {
    let lower = name.to_lowercase();
    let mut found = Vec::new();
    for dir in [fsutil::config_dir(), fsutil::data_dir(), fsutil::cache_dir()] {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n == lower || n == format!("{lower}-desktop") {
                    found.push(e.path());
                }
            }
        }
    }
    let dot = fsutil::home().join(format!(".{lower}"));
    if dot.exists() {
        found.push(dot);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_finds_the_item_being_installed() {
        assert!(mentions("[3/8] Upgrading firefox-0:150.0-1.fc44.x86_64 100% |", "firefox"));
        assert!(!mentions("[3/8] Upgrading firefox-langpacks-0:150.0-1.fc44.x86_64", "firefox"));
        assert!(!mentions("[1/3] firefox-0:150.0-1.fc44.x86_64 100% | 1 MiB/s", "firefox")); // download, not install
        assert!(mentions("Setting up curl (8.9.1-2) ...", "curl"));
        assert!(!mentions("Setting up libcurl4 (8.9.1-2) ...", "curl"));
        assert!(mentions("(2/5) upgrading linux...", "linux"));
        assert!(mentions("Updating app/org.videolan.vlc/x86_64/stable", "org.videolan.vlc"));
        assert!(mentions("(1/2) Installing: zypper-1.14.2-1.x86_64", "zypper"));
        assert!(mentions("firefox 150.0 from Mozilla refreshed", "firefox"));
    }

    #[test]
    fn reads_the_plan_of_flatpak_update() {
        let out = "Looking for updates\u{2026}\n\n\n 1.\t   \torg.dustpan.TestApp\tstable\tu\tdptest\t< 196 bytes\n 2.\t   \torg.freedesktop.Platform.GL.default\t26.08\ti\tflathub\t< 90 MB\n 3.\t   \torg.old.App\tstable\tr\tflathub\t\n\nProceed with these changes to the user installation? [Y/n]: n\n";
        let plan = parse_flatpak_plan(out);
        assert_eq!(
            plan,
            vec![
                ("org.dustpan.TestApp".into(), "stable".into(), "dptest".into()),
                ("org.freedesktop.Platform.GL.default".into(), "26.08".into(), "flathub".into()),
            ]
        );
        assert!(parse_flatpak_plan("Looking for updates\u{2026}\n\nNothing to update.\n").is_empty());
        let installed = HashMap::from([
            ("org.freedesktop.Platform.GL.default/26.08".to_string(), vec!["Mesa".to_string(), "26.2.8".to_string()]),
            ("com.github.marhkb.Pods/stable".to_string(), vec!["Pods".to_string(), "3.3.0".to_string()]),
        ]);
        let mut plan = plan;
        plan.push(("com.github.marhkb.Pods.Locale".into(), "stable".into(), "flathub".into()));
        let u = plan_updates(plan, &installed, &HashMap::new());
        assert_eq!(u[2].title, "Pods (translations)");
        assert_eq!((u[0].title.as_str(), u[0].current.as_str()), ("org.dustpan.TestApp", ""));
        assert_eq!((u[1].title.as_str(), u[1].current.as_str(), u[1].source.as_str()), ("Mesa (26.08)", "26.2.8", "flathub"));
    }

    #[test]
    fn parses_flatpak_sizes() {
        assert_eq!(parse_flatpak_size("21.0 MB"), 21_000_000);
        assert_eq!(parse_flatpak_size("715.3 kB"), 715_300);
        assert_eq!(parse_flatpak_size("1.2\u{a0}GB"), 1_200_000_000);
    }

    #[test]
    fn remove_cmd_ends_options_before_names() {
        let (p, a) = Pm::Dnf.remove_cmd(&["foo".into()]);
        assert_eq!(p, "dnf");
        assert_eq!(a, vec!["-y", "remove", "--", "foo"]);
    }

    #[test]
    fn finds_packages_a_removal_would_take_along() {
        let rpm = "rpm failed (exit status: 1): error: Failed dependencies:\n\tnano = 9.2-1.fc45 is needed by (installed) nano-default-editor-9.2-1.fc45.noarch\n\tlibnano.so.1()(64bit) is needed by (installed) nano-default-editor-9.2-1.fc45.noarch\n";
        assert_eq!(needed_by(rpm), ["nano-default-editor-9.2-1.fc45.noarch"]);
        let apt = "NOTE: This is only a simulation!\nRemv ubuntu-desktop [1.481]\nRemv nautilus:amd64 [1:46.2-0ubuntu1]\n";
        assert_eq!(apt_removals(apt, &["nautilus".into()]), ["ubuntu-desktop"]);
        assert!(apt_removals("Remv foo [1.0]\n", &["foo".into()]).is_empty());
    }

    #[test]
    fn reads_desktop_main_group_only() {
        let dir = crate::core::fsutil::testdir::new("desk");
        let f = dir.join("x.desktop");
        std::fs::write(&f, "[Desktop Entry]\nName=Foo\nExec=foo %U\n[Desktop Action new]\nName=New window\n").unwrap();
        let d = read_desktop(&f);
        assert_eq!(d.get("Name").unwrap(), "Foo");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
