//! The catalog of things DustPan can clean. Built fresh at each scan from what is
//! really on this machine, so every row the user sees exists.

use std::path::PathBuf;

use super::browsers::{self, Engine, SqlKind};
use super::fsutil::{cache_dir, config_dir, data_dir, home, uid};
use super::pkgmgr;
use super::privilege::RootOp;
use super::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    System,
    Browsers,
    Apps,
    Developer,
    Privacy,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::System, Group::Browsers, Group::Apps, Group::Developer, Group::Privacy];

    pub fn label(self) -> &'static str {
        match self {
            Group::System => tr!("System"),
            Group::Browsers => tr!("Browsers"),
            Group::Apps => tr!("Applications"),
            Group::Developer => tr!("Developer tools"),
            Group::Privacy => tr!("Privacy"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    /// Only space is lost; programs rebuild it.
    Safe,
    /// Removes something the user may want (history, logins, downloads to redo).
    Caution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    /// Everything inside the folder; the folder stays.
    Contents,
    /// The file or folder itself.
    Itself,
    /// Regular files of the current user older than N days (temp folders).
    OldUserFiles(u64),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub path: PathBuf,
    pub kind: RuleKind,
    /// Paths inside `path` this rule must not touch (claimed by other targets).
    pub skip: Vec<PathBuf>,
}

impl Rule {
    pub fn contents(path: PathBuf) -> Self {
        Self { path, kind: RuleKind::Contents, skip: Vec::new() }
    }
    pub fn itself(path: PathBuf) -> Self {
        Self { path, kind: RuleKind::Itself, skip: Vec::new() }
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Delete(Vec<Rule>),
    Sql(Vec<(PathBuf, SqlKind)>),
    /// A user-level command such as `flatpak uninstall --unused`.
    Command {
        program: String,
        args: Vec<String>,
    },
    /// Needs root. `size_paths` are measured for the estimate.
    Root {
        op: RootOp,
        size_paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone)]
pub struct Target {
    pub id: String,
    pub group: Group,
    /// Section inside the group, e.g. "Firefox" or "System".
    pub app: String,
    pub label: String,
    pub detail: String,
    pub risk: Risk,
    pub default_on: bool,
    /// Process names that must not be running while this is cleaned.
    pub processes: Vec<String>,
    pub action: Action,
}

impl Target {
    pub fn needs_root(&self) -> bool {
        matches!(self.action, Action::Root { .. })
    }
}

struct B {
    t: Target,
}

fn target(id: impl Into<String>, group: Group, app: &str, label: &str, detail: &str) -> B {
    B {
        t: Target {
            id: id.into(),
            group,
            app: app.into(),
            label: label.into(),
            detail: detail.into(),
            risk: Risk::Safe,
            default_on: true,
            processes: Vec::new(),
            action: Action::Delete(Vec::new()),
        },
    }
}

impl B {
    fn off(mut self) -> Self {
        self.t.default_on = false;
        self
    }
    fn caution(mut self) -> Self {
        self.t.risk = Risk::Caution;
        self.t.default_on = false;
        self
    }
    fn procs(mut self, p: &[String]) -> Self {
        self.t.processes = p.to_vec();
        self
    }
    fn rules(mut self, rules: Vec<Rule>) -> Target {
        self.t.action = Action::Delete(rules);
        self.t
    }
    fn action(mut self, a: Action) -> Target {
        self.t.action = a;
        self.t
    }
}

/// Keeps only rules whose path exists.
fn existing(rules: Vec<Rule>) -> Vec<Rule> {
    rules.into_iter().filter(|r| r.path.exists()).collect()
}

fn contents_all(paths: &[PathBuf]) -> Vec<Rule> {
    existing(paths.iter().cloned().map(Rule::contents).collect())
}

fn itself_all(paths: &[PathBuf]) -> Vec<Rule> {
    existing(paths.iter().cloned().map(Rule::itself).collect())
}

/// Known `~/.cache` folders: (folder, label, safe to clean by default).
const KNOWN_CACHES: &[(&str, &str, bool)] = &[
    ("fontconfig", n!("Font cache"), true),
    ("libdnf5", n!("DNF user cache"), true),
    ("mesa_shader_cache", n!("Mesa shader cache"), true),
    ("mesa_shader_cache_db", n!("Mesa shader cache"), true),
    ("radv_builtin_shaders", n!("AMD shader cache"), true),
    ("nvidia", n!("NVIDIA shader cache"), true),
    ("gstreamer-1.0", n!("GStreamer registry"), true),
    ("babl", n!("babl cache"), true),
    ("gegl-0.4", n!("GEGL cache"), true),
    ("gimp", n!("GIMP cache"), true),
    ("gnome-software", n!("GNOME Software cache"), true),
    ("gnome-desktop-thumbnailer", n!("Thumbnailer cache"), true),
    ("totem", n!("Videos cache"), true),
    ("spotify", n!("Spotify cache"), true),
    ("vlc", n!("VLC cache"), true),
    ("ibus", n!("IBus cache"), true),
    ("electron", n!("Electron downloads"), true),
    ("wine", n!("Wine downloads"), true),
    ("winetricks", n!("Winetricks downloads"), true),
    ("libvirt", n!("libvirt cache"), false),
    ("tracker3", n!("File search index"), false),
    ("evolution", n!("Evolution mail cache"), false),
    ("JetBrains", n!("JetBrains IDE caches"), false),
    ("huggingface", n!("Hugging Face models"), false),
    ("torch", n!("PyTorch models"), false),
    ("ms-playwright", n!("Playwright browsers"), false),
    ("puppeteer", n!("Puppeteer browsers"), false),
    ("fastembed", n!("FastEmbed models"), false),
    ("whisper", n!("Whisper models"), false),
    ("keyring", n!("Keyring cache"), false),
    ("flatpak", n!("Flatpak cache"), true),
];

/// Developer caches: (id, label, path under $HOME, extra detail).
fn developer_caches() -> Vec<(&'static str, &'static str, Vec<PathBuf>)> {
    let h = home();
    let c = cache_dir();
    vec![
        ("npm", tr!("npm cache"), vec![h.join(".npm/_cacache"), h.join(".npm/_logs")]),
        ("yarn", tr!("Yarn cache"), vec![c.join("yarn"), h.join(".yarn/berry/cache")]),
        ("pnpm", tr!("pnpm store"), vec![data_dir().join("pnpm/store")]),
        ("pip", tr!("pip cache"), vec![c.join("pip")]),
        ("uv", tr!("uv cache"), vec![c.join("uv")]),
        (
            "cargo",
            tr!("Cargo downloads"),
            vec![h.join(".cargo/registry/cache"), h.join(".cargo/registry/src"), h.join(".cargo/git/checkouts")],
        ),
        ("go", tr!("Go build cache"), vec![c.join("go-build")]),
        ("gradle", tr!("Gradle caches"), vec![h.join(".gradle/caches"), h.join(".gradle/daemon")]),
        ("maven", tr!("Maven repository"), vec![h.join(".m2/repository")]),
        ("pub", tr!("Dart / Flutter pub cache"), vec![h.join(".pub-cache/hosted")]),
        ("composer", tr!("Composer cache"), vec![c.join("composer")]),
        ("ccache", "ccache", vec![c.join("ccache"), h.join(".ccache")]),
        ("deno", tr!("Deno cache"), vec![c.join("deno")]),
        ("bun", tr!("Bun cache"), vec![h.join(".bun/install/cache")]),
        ("node-gyp", tr!("node-gyp headers"), vec![c.join("node-gyp")]),
        ("pre-commit", tr!("pre-commit environments"), vec![c.join("pre-commit")]),
        ("swift", tr!("SwiftPM cache"), vec![c.join("org.swift.swiftpm")]),
        ("nuget", tr!("NuGet packages"), vec![h.join(".nuget/packages")]),
    ]
}

/// Mount points with a per-user trash folder (.Trash-UID), e.g. USB sticks.
fn mount_trashes() -> Vec<PathBuf> {
    let me = uid();
    std::fs::read_to_string("/proc/mounts")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|m| PathBuf::from(m.replace("\\040", " ")))
        .filter(|m| m.starts_with("/run/media") || m.starts_with("/media") || m.starts_with("/mnt"))
        .map(|m| m.join(format!(".Trash-{me}")))
        .filter(|p| p.is_dir())
        .collect()
}

/// Electron/Chromium-based apps in ~/.config that keep a disk cache.
fn electron_apps(claimed: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(config_dir()) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        if claimed.iter().any(|c| p.starts_with(c)) {
            continue;
        }
        if ["Cache", "GPUCache", "Code Cache"].iter().any(|d| p.join(d).is_dir()) {
            out.push((e.file_name().to_string_lossy().into_owned(), p));
        }
    }
    out.sort();
    out
}

fn pretty(name: &str) -> String {
    match name {
        "Code" => "Visual Studio Code".into(),
        "VSCodium" => "VSCodium".into(),
        "discord" => "Discord".into(),
        "Slack" => "Slack".into(),
        "Signal" => "Signal".into(),
        "obsidian" => "Obsidian".into(),
        "teams-for-linux" => "Teams for Linux".into(),
        other => {
            let mut c = other.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn electron_process(name: &str) -> Vec<String> {
    match name {
        "Code" => vec!["code".into()],
        "VSCodium" => vec!["codium".into()],
        "discord" => vec!["Discord".into(), "discord".into()],
        "Slack" => vec!["slack".into()],
        "Signal" => vec!["signal-desktop".into()],
        other => vec![other.to_lowercase()],
    }
}

/// Builds every target that exists on this machine.
pub fn build(settings: &Settings) -> Vec<Target> {
    let h = home();
    let c = cache_dir();
    let mut t = Vec::new();

    // System (user level)
    let trash = data_dir().join("Trash");
    let mut trash_rules = contents_all(&[trash.join("files"), trash.join("info"), trash.join("expunged")]);
    for m in mount_trashes() {
        trash_rules.extend(contents_all(&[m.join("files"), m.join("info")]));
    }
    t.push(
        target("system.trash", Group::System, tr!("System"), tr!("Trash"), tr!("Files you deleted, on every mounted drive"))
            .rules(trash_rules),
    );
    t.push(
        target("system.thumbnails", Group::System, tr!("System"), tr!("Thumbnail cache"), tr!("Preview images the file manager rebuilds"))
            .rules(contents_all(&[c.join("thumbnails"), h.join(".thumbnails")])),
    );
    let days = settings.temp_age_days.max(1);
    t.push(
        target("system.temp", Group::System, tr!("System"), tr!("Temporary files"), &tr!("Your files in /tmp older than {0} days", days))
            .rules(vec![Rule { path: PathBuf::from("/tmp"), kind: RuleKind::OldUserFiles(days), skip: Vec::new() }]),
    );
    t.push(
        target("system.session-errors", Group::System, tr!("System"), tr!("Session error logs"), "~/.xsession-errors")
            .rules(itself_all(&[h.join(".xsession-errors"), h.join(".xsession-errors.old")])),
    );
    let flatpak_skip: Vec<PathBuf> = browsers::detect().iter().flat_map(|b| b.profiles.iter().map(|p| p.cache.clone())).collect();
    let mut flatpak_rules = Vec::new();
    if let Ok(entries) = std::fs::read_dir(h.join(".var/app")) {
        for e in entries.flatten() {
            let cache = e.path().join("cache");
            if cache.is_dir() {
                flatpak_rules.push(Rule { path: cache, kind: RuleKind::Contents, skip: flatpak_skip.clone() });
            }
        }
    }
    if !flatpak_rules.is_empty() {
        t.push(
            target(
                "system.flatpak-cache",
                Group::System,
                tr!("System"),
                tr!("Flatpak app caches"),
                tr!("Cache folders of sandboxed apps (~/.var/app/*/cache)"),
            )
            .rules(flatpak_rules),
        );
    }
    if super::fsutil::which("flatpak").is_some() {
        t.push(
            target(
                "system.flatpak-unused",
                Group::System,
                tr!("System"),
                tr!("Unused Flatpak runtimes"),
                tr!("Runtimes no installed app needs"),
            )
            .off()
            .action(Action::Command { program: "flatpak".into(), args: vec![] }),
        );
    }

    // System (root)
    if let Some(pm) = pkgmgr::detect() {
        t.push(
            target(
                "root.pkg-cache",
                Group::System,
                tr!("System (needs password)"),
                &tr!("{0} package cache", pm.name()),
                tr!("Downloaded packages and metadata"),
            )
            .action(Action::Root { op: RootOp::PkgCache, size_paths: pm.cache_dirs() }),
        );
        t.push(
            target(
                "root.autoremove",
                Group::System,
                tr!("System (needs password)"),
                tr!("Unneeded packages"),
                tr!("Dependencies nothing uses any more"),
            )
            .off()
            .action(Action::Root { op: RootOp::Autoremove, size_paths: vec![] }),
        );
        if pm == pkgmgr::Pm::Dnf {
            t.push(
                target(
                    "root.old-kernels",
                    Group::System,
                    tr!("System (needs password)"),
                    tr!("Old kernels"),
                    tr!("Keeps the running and the newest kernel"),
                )
                .off()
                .action(Action::Root { op: RootOp::OldKernels { packages: vec![] }, size_paths: vec![] }),
            );
        }
    }
    if super::fsutil::which("journalctl").is_some() {
        t.push(
            target(
                "root.journal",
                Group::System,
                tr!("System (needs password)"),
                tr!("System journal"),
                &tr!("Shrinks the system log to {0} MB", settings.journal_keep_mb),
            )
            .action(Action::Root { op: RootOp::Journal { keep_mb: settings.journal_keep_mb }, size_paths: vec![] }),
        );
    }
    t.push(
        target(
            "root.coredumps",
            Group::System,
            tr!("System (needs password)"),
            tr!("Crash dumps"),
            tr!("Memory dumps of programs that crashed"),
        )
        .action(Action::Root { op: RootOp::Coredumps, size_paths: vec![PathBuf::from("/var/lib/systemd/coredump")] }),
    );
    let crash_dirs: Vec<PathBuf> = ["/var/spool/abrt", "/var/crash"].iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    if !crash_dirs.is_empty() {
        t.push(
            target("root.crash-reports", Group::System, tr!("System (needs password)"), tr!("Crash reports"), tr!("ABRT / apport reports"))
                .action(Action::Root { op: RootOp::CrashReports, size_paths: crash_dirs }),
        );
    }
    t.push(
        target(
            "root.var-tmp",
            Group::System,
            tr!("System (needs password)"),
            tr!("Old files in /var/tmp"),
            &tr!("Older than {0} days", days.max(30)),
        )
        .off()
        .action(Action::Root { op: RootOp::TempFiles { days: days.max(30) }, size_paths: vec![] }),
    );

    // Browsers
    let found = browsers::detect();
    for b in &found {
        let app = b.name.as_str();
        let k = &b.key;
        let p = &b.processes;
        match b.engine {
            Engine::Gecko => {
                let files: Vec<_> = b.profiles.iter().map(browsers::gecko_files).collect();
                let cache: Vec<PathBuf> = files.iter().flat_map(|f| f.cache.clone()).collect();
                t.push(
                    target(format!("{k}.cache"), Group::Browsers, app, tr!("Cache"), tr!("Saved copies of pages and images"))
                        .procs(p)
                        .rules(contents_all(&cache)),
                );
                t.push(
                    target(
                        format!("{k}.history"),
                        Group::Browsers,
                        app,
                        tr!("History"),
                        tr!("Visited pages and downloads list; bookmarks stay"),
                    )
                    .off()
                    .procs(p)
                    .action(Action::Sql(
                        files.iter().filter(|f| f.places.exists()).map(|f| (f.places.clone(), SqlKind::GeckoHistory)).collect(),
                    )),
                );
                t.push(
                    target(format!("{k}.cookies"), Group::Browsers, app, tr!("Cookies"), tr!("Logs you out of sites, except kept domains"))
                        .off()
                        .procs(p)
                        .action(Action::Sql(
                            files.iter().filter(|f| f.cookies.exists()).map(|f| (f.cookies.clone(), SqlKind::GeckoCookies)).collect(),
                        )),
                );
                t.push(
                    target(format!("{k}.forms"), Group::Browsers, app, tr!("Form history"), tr!("Text you typed into forms"))
                        .off()
                        .procs(p)
                        .rules(itself_all(&files.iter().flat_map(|f| f.forms.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(format!("{k}.session"), Group::Browsers, app, tr!("Session"), tr!("Open tabs to restore"))
                        .off()
                        .procs(p)
                        .rules(itself_all(&files.iter().flat_map(|f| f.session.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(
                        format!("{k}.site-data"),
                        Group::Browsers,
                        app,
                        tr!("Site data"),
                        tr!("Offline data and local storage of websites"),
                    )
                    .caution()
                    .procs(p)
                    .rules(itself_all(&files.iter().flat_map(|f| f.site_data.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(format!("{k}.passwords"), Group::Browsers, app, tr!("Saved passwords"), tr!("Removes every saved login"))
                        .caution()
                        .procs(p)
                        .rules(itself_all(&files.iter().flat_map(|f| f.passwords.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(format!("{k}.crashes"), Group::Browsers, app, tr!("Crash reports"), tr!("Reports and telemetry archives"))
                        .procs(p)
                        .rules(contents_all(&files.iter().flat_map(|f| f.crashes.clone()).collect::<Vec<_>>())),
                );
            }
            Engine::Chromium => {
                let files: Vec<_> = b.profiles.iter().map(browsers::chromium_files).collect();
                let mut cache = contents_all(&files.iter().flat_map(|f| f.cache.clone()).collect::<Vec<_>>());
                cache.extend(contents_all(&b.shared_cache));
                t.push(
                    target(format!("{k}.cache"), Group::Browsers, app, tr!("Cache"), tr!("Saved copies of pages, code and shaders"))
                        .procs(p)
                        .rules(cache),
                );
                t.push(
                    target(
                        format!("{k}.history"),
                        Group::Browsers,
                        app,
                        tr!("History"),
                        tr!("Visited pages, downloads list and top sites"),
                    )
                    .off()
                    .procs(p)
                    .rules(itself_all(&files.iter().flat_map(|f| f.history.clone()).collect::<Vec<_>>())),
                );
                let cookie_dbs: Vec<(PathBuf, SqlKind)> =
                    files.iter().flat_map(|f| f.cookies.clone()).filter(|c| c.exists()).map(|c| (c, SqlKind::ChromiumCookies)).collect();
                t.push(
                    target(format!("{k}.cookies"), Group::Browsers, app, tr!("Cookies"), tr!("Logs you out of sites, except kept domains"))
                        .off()
                        .procs(p)
                        .action(Action::Sql(cookie_dbs)),
                );
                t.push(
                    target(
                        format!("{k}.forms"),
                        Group::Browsers,
                        app,
                        tr!("Autofill entries"),
                        tr!("Text you typed into forms; addresses and cards stay"),
                    )
                    .off()
                    .procs(p)
                    .action(Action::Sql(
                        files.iter().filter(|f| f.web_data.exists()).map(|f| (f.web_data.clone(), SqlKind::ChromiumAutofill)).collect(),
                    )),
                );
                t.push(
                    target(format!("{k}.session"), Group::Browsers, app, tr!("Session"), tr!("Open tabs to restore"))
                        .off()
                        .procs(p)
                        .rules(itself_all(&files.iter().flat_map(|f| f.session.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(
                        format!("{k}.site-data"),
                        Group::Browsers,
                        app,
                        tr!("Site data"),
                        tr!("Local storage and IndexedDB of websites"),
                    )
                    .caution()
                    .procs(p)
                    .rules(contents_all(&files.iter().flat_map(|f| f.site_data.clone()).collect::<Vec<_>>())),
                );
                t.push(
                    target(format!("{k}.passwords"), Group::Browsers, app, tr!("Saved passwords"), tr!("Removes every saved login"))
                        .caution()
                        .procs(p)
                        .rules(itself_all(&files.iter().flat_map(|f| f.passwords.clone()).collect::<Vec<_>>())),
                );
            }
        }
    }

    // Developer tools
    let mut claimed_cache: Vec<PathBuf> = vec![c.join("thumbnails")];
    for (id, label, paths) in developer_caches() {
        for p in &paths {
            if p.starts_with(&c) {
                claimed_cache.push(p.clone());
            }
        }
        let rules = contents_all(&paths);
        if !rules.is_empty() {
            t.push(
                target(
                    format!("dev.{id}"),
                    Group::Developer,
                    tr!("Developer tools"),
                    label,
                    tr!("Downloads that are fetched again when needed"),
                )
                .off()
                .rules(rules),
            );
        }
    }
    for engine in ["podman", "docker"] {
        if super::fsutil::which(engine).is_some() {
            t.push(
                target(
                    format!("dev.{engine}-images"),
                    Group::Developer,
                    tr!("Developer tools"),
                    &tr!("Dangling {0} images", engine),
                    tr!("Image layers no tag points to"),
                )
                .off()
                .action(Action::Command { program: engine.into(), args: vec!["image".into(), "prune".into(), "-f".into()] }),
            );
        }
    }

    // Applications: Electron apps in ~/.config
    let browser_cfg: Vec<PathBuf> =
        found.iter().flat_map(|b| b.profiles.iter().filter_map(|p| p.data.parent().map(PathBuf::from))).collect();
    for (name, dir) in electron_apps(&browser_cfg) {
        let mut paths: Vec<PathBuf> = [
            "Cache",
            "Code Cache",
            "GPUCache",
            "DawnGraphiteCache",
            "DawnWebGPUCache",
            "Service Worker/CacheStorage",
            "Crashpad/completed",
        ]
        .iter()
        .map(|d| dir.join(d))
        .collect();
        if name == "Code" || name == "VSCodium" {
            paths.extend([dir.join("CachedData"), dir.join("CachedExtensionVSIXs"), dir.join("logs"), dir.join("CachedProfilesData")]);
        }
        let rules = contents_all(&paths);
        if !rules.is_empty() {
            t.push(
                target(format!("apps.electron.{name}"), Group::Apps, &pretty(&name), tr!("Cache"), tr!("Disk cache of the app"))
                    .procs(&electron_process(&name))
                    .rules(rules),
            );
        }
    }
    // Applications with fixed locations
    // (id, app, label, folders, processes, ticked by default)
    type Fixed = (&'static str, &'static str, &'static str, Vec<PathBuf>, Vec<String>, bool);
    let fixed: Vec<Fixed> = vec![
        (
            "steam",
            "Steam",
            tr!("Web cache and logs"),
            vec![data_dir().join("Steam/appcache/httpcache"), data_dir().join("Steam/logs")],
            vec!["steam".into()],
            true,
        ),
        ("steam-shaders", "Steam", tr!("Shader cache"), vec![data_dir().join("Steam/steamapps/shadercache")], vec!["steam".into()], false),
        ("libreoffice", "LibreOffice", tr!("Cache"), vec![config_dir().join("libreoffice/4/cache")], vec!["soffice.bin".into()], true),
        ("zoom", "Zoom", tr!("Logs"), vec![h.join(".zoom/logs")], vec!["zoom".into()], true),
        ("gnome-logs", "GNOME Shell", tr!("Crash logs"), vec![data_dir().join("gnome-shell/crash")], vec![], true),
    ];
    for (id, app, label, paths, procs, on) in fixed {
        let rules = contents_all(&paths);
        if !rules.is_empty() {
            let b = target(format!("apps.{id}"), Group::Apps, app, label, "").procs(&procs);
            t.push(if on { b.rules(rules) } else { b.off().rules(rules) });
        }
    }
    // Every other ~/.cache folder
    claimed_cache.extend(browsers::claimed_roots());
    if let Ok(entries) = std::fs::read_dir(&c) {
        let mut names: Vec<_> = entries.flatten().filter(|e| e.path().is_dir()).collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let path = e.path();
            // A folder that holds a claimed one (e.g. ~/.cache/mozilla) is skipped whole:
            // its browser target cleans it.
            if claimed_cache.iter().any(|cl| cl.starts_with(&path)) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name == "dustpan" {
                continue;
            }
            let (label, on) = KNOWN_CACHES
                .iter()
                .find(|(n, _, _)| *n == name)
                .map(|(_, l, on)| (tr!(*l).to_string(), *on))
                .unwrap_or((name.clone(), false));
            let b = target(format!("apps.cache.{name}"), Group::Apps, tr!("Other caches (~/.cache)"), &label, &format!("~/.cache/{name}"));
            let rule = Rule::contents(path);
            t.push(if on { b.rules(vec![rule]) } else { b.off().rules(vec![rule]) });
        }
    }

    // Privacy
    t.push(
        target("privacy.recent", Group::Privacy, tr!("Privacy"), tr!("Recent files list"), tr!("The \"Recent\" list in file pickers"))
            .off()
            .rules(itself_all(&[data_dir().join("recently-used.xbel")])),
    );
    let hist: Vec<PathBuf> = [
        ".bash_history",
        ".zsh_history",
        ".python_history",
        ".node_repl_history",
        ".lesshst",
        ".wget-hsts",
        ".sqlite_history",
        ".psql_history",
        ".mysql_history",
        ".local/share/fish/fish_history",
    ]
    .iter()
    .map(|f| h.join(f))
    .collect();
    t.push(
        target(
            "privacy.shell-history",
            Group::Privacy,
            tr!("Privacy"),
            tr!("Terminal and REPL history"),
            tr!("Commands you typed in shells and interpreters"),
        )
        .caution()
        .rules(itself_all(&hist)),
    );
    t.push(
        target(
            "privacy.gnome-recent-apps",
            Group::Privacy,
            tr!("Privacy"),
            tr!("Application usage history"),
            tr!("Which apps you opened and when (GNOME)"),
        )
        .off()
        .rules(itself_all(&[data_dir().join("gnome-shell/application_state")])),
    );

    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let targets = build(&Settings::default());
        let mut ids: Vec<&str> = targets.iter().map(|t| t.id.as_str()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn data_losing_targets_are_off_by_default() {
        for t in build(&Settings::default()) {
            if t.risk == Risk::Caution {
                assert!(!t.default_on, "{} is risky but on by default", t.id);
            }
            if t.id.ends_with(".passwords") || t.id.ends_with(".cookies") || t.id.ends_with(".history") {
                assert!(!t.default_on, "{} must be opt-in", t.id);
            }
        }
    }

    #[test]
    fn no_delete_rule_targets_a_protected_path() {
        for t in build(&Settings::default()) {
            if let Action::Delete(rules) = &t.action {
                for r in rules {
                    if r.kind == RuleKind::Itself {
                        assert!(!crate::core::fsutil::is_protected(&r.path), "{}: {}", t.id, r.path.display());
                    }
                }
            }
        }
    }
}
