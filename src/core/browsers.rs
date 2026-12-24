//! Browser profiles (Firefox family and Chromium family, native and Flatpak) and
//! the SQLite edits that remove history, cookies and form data without touching bookmarks.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::fsutil::{cache_dir, config_dir, home};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Gecko,
    Chromium,
}

/// One installed browser with its profiles.
#[derive(Debug, Clone)]
pub struct Browser {
    /// Stable id used in target ids, e.g. "firefox" or "chrome-flatpak".
    pub key: String,
    pub name: String,
    pub engine: Engine,
    /// Process names that mean the browser is open.
    pub processes: Vec<String>,
    pub profiles: Vec<Profile>,
    /// Shared cache folders (shader caches and the like).
    pub shared_cache: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    /// Folder with the profile's databases.
    pub data: PathBuf,
    /// Folder with the profile's disk cache (may equal `data`).
    pub cache: PathBuf,
}

struct Spec {
    key: &'static str,
    name: &'static str,
    engine: Engine,
    processes: &'static [&'static str],
    /// (profile root under $HOME, cache root under $HOME) pairs; first existing wins per pair.
    roots: &'static [(&'static str, &'static str)],
}

const SPECS: &[Spec] = &[
    Spec {
        key: "firefox",
        name: "Firefox",
        engine: Engine::Gecko,
        processes: &["firefox", "firefox-bin", "firefox-esr"],
        roots: &[(".mozilla/firefox", ".cache/mozilla/firefox"), (".config/mozilla/firefox", ".cache/mozilla/firefox")],
    },
    Spec {
        key: "firefox-flatpak",
        name: "Firefox (Flatpak)",
        engine: Engine::Gecko,
        processes: &["firefox", "firefox-bin"],
        roots: &[
            (".var/app/org.mozilla.firefox/.mozilla/firefox", ".var/app/org.mozilla.firefox/cache/mozilla/firefox"),
            (".var/app/org.mozilla.firefox/config/mozilla/firefox", ".var/app/org.mozilla.firefox/cache/mozilla/firefox"),
        ],
    },
    Spec {
        key: "librewolf",
        name: "LibreWolf",
        engine: Engine::Gecko,
        processes: &["librewolf"],
        roots: &[
            (".librewolf", ".cache/librewolf"),
            (".var/app/io.gitlab.librewolf-community/.librewolf", ".var/app/io.gitlab.librewolf-community/cache/librewolf"),
        ],
    },
    Spec { key: "floorp", name: "Floorp", engine: Engine::Gecko, processes: &["floorp"], roots: &[(".floorp", ".cache/floorp")] },
    Spec {
        key: "zen",
        name: "Zen",
        engine: Engine::Gecko,
        processes: &["zen", "zen-bin"],
        roots: &[(".zen", ".cache/zen"), (".var/app/app.zen_browser.zen/.zen", ".var/app/app.zen_browser.zen/cache/zen")],
    },
    Spec { key: "waterfox", name: "Waterfox", engine: Engine::Gecko, processes: &["waterfox"], roots: &[(".waterfox", ".cache/waterfox")] },
    Spec {
        key: "chrome",
        name: "Google Chrome",
        engine: Engine::Chromium,
        processes: &["chrome", "google-chrome"],
        roots: &[(".config/google-chrome", ".cache/google-chrome")],
    },
    Spec {
        key: "chrome-flatpak",
        name: "Google Chrome (Flatpak)",
        engine: Engine::Chromium,
        processes: &["chrome"],
        roots: &[(".var/app/com.google.Chrome/config/google-chrome", ".var/app/com.google.Chrome/cache/google-chrome")],
    },
    Spec {
        key: "chromium",
        name: "Chromium",
        engine: Engine::Chromium,
        processes: &["chromium", "chromium-browser"],
        roots: &[
            (".config/chromium", ".cache/chromium"),
            (".var/app/org.chromium.Chromium/config/chromium", ".var/app/org.chromium.Chromium/cache/chromium"),
        ],
    },
    Spec {
        key: "brave",
        name: "Brave",
        engine: Engine::Chromium,
        processes: &["brave", "brave-browser"],
        roots: &[
            (".config/BraveSoftware/Brave-Browser", ".cache/BraveSoftware/Brave-Browser"),
            (
                ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
                ".var/app/com.brave.Browser/cache/BraveSoftware/Brave-Browser",
            ),
        ],
    },
    Spec {
        key: "edge",
        name: "Microsoft Edge",
        engine: Engine::Chromium,
        processes: &["msedge", "microsoft-edge"],
        roots: &[
            (".config/microsoft-edge", ".cache/microsoft-edge"),
            (".var/app/com.microsoft.Edge/config/microsoft-edge", ".var/app/com.microsoft.Edge/cache/microsoft-edge"),
        ],
    },
    Spec {
        key: "vivaldi",
        name: "Vivaldi",
        engine: Engine::Chromium,
        processes: &["vivaldi-bin", "vivaldi"],
        roots: &[
            (".config/vivaldi", ".cache/vivaldi"),
            (".var/app/com.vivaldi.Vivaldi/config/vivaldi", ".var/app/com.vivaldi.Vivaldi/cache/vivaldi"),
        ],
    },
    Spec {
        key: "opera",
        name: "Opera",
        engine: Engine::Chromium,
        processes: &["opera"],
        roots: &[(".config/opera", ".cache/opera"), (".var/app/com.opera.Opera/config/opera", ".var/app/com.opera.Opera/cache/opera")],
    },
];

/// Every browser that has at least one profile on this machine.
pub fn detect() -> Vec<Browser> {
    let home = home();
    let mut out = Vec::new();
    for spec in SPECS {
        let mut profiles = Vec::new();
        let mut shared_cache = Vec::new();
        for (data_root, cache_root) in spec.roots {
            let data_root = home.join(data_root);
            let cache_root = home.join(cache_root);
            if !data_root.is_dir() {
                continue;
            }
            match spec.engine {
                Engine::Gecko => profiles.extend(gecko_profiles(&data_root, &cache_root)),
                Engine::Chromium => {
                    profiles.extend(chromium_profiles(&data_root, &cache_root));
                    for d in ["ShaderCache", "GrShaderCache", "GraphiteDawnCache", "component_crx_cache", "Crash Reports"] {
                        let p = data_root.join(d);
                        if p.exists() {
                            shared_cache.push(p);
                        }
                    }
                }
            }
        }
        if !profiles.is_empty() {
            out.push(Browser {
                key: spec.key.into(),
                name: spec.name.into(),
                engine: spec.engine,
                processes: spec.processes.iter().map(|s| s.to_string()).collect(),
                profiles,
                shared_cache,
            });
        }
    }
    out
}

fn gecko_profiles(root: &Path, cache_root: &Path) -> Vec<Profile> {
    let mut out = Vec::new();
    let ini = std::fs::read_to_string(root.join("profiles.ini")).unwrap_or_default();
    let mut path: Option<String> = None;
    let mut relative = true;
    let push = |path: &Option<String>, relative: bool, out: &mut Vec<Profile>| {
        if let Some(p) = path {
            let data = if relative { root.join(p) } else { PathBuf::from(p) };
            let leaf = data.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if data.is_dir() && !out.iter().any(|o: &Profile| o.data == data) {
                out.push(Profile { name: leaf.clone(), cache: cache_root.join(&leaf), data });
            }
        }
    };
    for line in ini.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            push(&path, relative, &mut out);
            path = None;
            relative = true;
        } else if let Some(v) = line.strip_prefix("Path=") {
            path = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("IsRelative=") {
            relative = v != "0";
        }
    }
    push(&path, relative, &mut out);
    out
}

fn chromium_profiles(root: &Path, cache_root: &Path) -> Vec<Profile> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if (name == "Default" || name.starts_with("Profile ") || name == "Guest Profile") && p.join("Preferences").exists() {
            out.push(Profile { cache: cache_root.join(&name), data: p, name });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// What a SQLite edit removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlKind {
    /// Firefox: visits and pages that are not bookmarked. Bookmarks stay.
    GeckoHistory,
    /// Firefox: cookies except kept domains.
    GeckoCookies,
    /// Chromium: cookies except kept domains.
    ChromiumCookies,
    /// Chromium: autocomplete form entries ("Web Data" autofill table).
    ChromiumAutofill,
}

impl SqlKind {
    fn count_sql(self) -> &'static str {
        match self {
            SqlKind::GeckoHistory => "SELECT count(*) FROM moz_historyvisits",
            SqlKind::GeckoCookies => "SELECT count(*) FROM moz_cookies",
            SqlKind::ChromiumCookies => "SELECT count(*) FROM cookies",
            SqlKind::ChromiumAutofill => "SELECT count(*) FROM autofill",
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            SqlKind::GeckoHistory => "visits",
            SqlKind::GeckoCookies | SqlKind::ChromiumCookies => "cookies",
            SqlKind::ChromiumAutofill => "form entries",
        }
    }
}

/// Builds `host NOT LIKE '%example.com' AND ...` for kept cookie domains.
fn keep_clause(column: &str, keep: &[String]) -> String {
    let parts: Vec<String> = keep
        .iter()
        .map(|d| d.trim().trim_start_matches('.').to_lowercase())
        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .map(|d| format!("{column} NOT LIKE '%{d}'"))
        .collect();
    if parts.is_empty() { "1".into() } else { parts.join(" AND ") }
}

/// Counts rows without taking the browser's locks or writing any file. `immutable=1` skips the
/// write-ahead log, so the count is exact once the browser has closed.
// shortcut: while the browser is open (or after it crashed) rows still in the -wal file are not
// counted; cleaning is blocked while it runs and delete_rows reads the log, so only the shown number is low.
pub fn count_rows(db: &Path, kind: SqlKind) -> Option<u64> {
    if !db.exists() {
        return None;
    }
    let path = db.to_str()?.replace('%', "%25").replace('?', "%3f").replace('#', "%23");
    Connection::open_with_flags(format!("file:{path}?mode=ro&immutable=1"), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)
        .ok()
        .and_then(|c| c.query_row(kind.count_sql(), [], |r| r.get::<_, i64>(0)).ok())
        .map(|n| n.max(0) as u64)
}

/// Deletes rows in place. The browser must be closed. Returns rows removed.
pub fn delete_rows(db: &Path, kind: SqlKind, keep_cookies: &[String]) -> anyhow::Result<u64> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    let removed = match kind {
        SqlKind::GeckoHistory => {
            let n = conn.execute("DELETE FROM moz_historyvisits", [])?;
            let _ = conn.execute("DELETE FROM moz_inputhistory", []);
            let keep_bookmarks = "DELETE FROM moz_places WHERE id NOT IN (SELECT fk FROM moz_bookmarks WHERE fk IS NOT NULL)";
            if conn.execute(&format!("{keep_bookmarks} AND id NOT IN (SELECT place_id FROM moz_annos)"), []).is_err() {
                conn.execute(keep_bookmarks, [])?;
            }
            let _ = conn.execute("UPDATE moz_places SET visit_count = 0, last_visit_date = NULL, frecency = 0", []);
            n
        }
        SqlKind::GeckoCookies => conn.execute(&format!("DELETE FROM moz_cookies WHERE {}", keep_clause("host", keep_cookies)), [])?,
        SqlKind::ChromiumCookies => conn.execute(&format!("DELETE FROM cookies WHERE {}", keep_clause("host_key", keep_cookies)), [])?,
        SqlKind::ChromiumAutofill => conn.execute("DELETE FROM autofill", [])?,
    };
    let _ = conn.execute_batch("VACUUM");
    Ok(removed as u64)
}

/// Where a browser keeps history, cookies and the rest, per profile.
pub fn gecko_files(p: &Profile) -> GeckoFiles {
    GeckoFiles {
        cache: vec![
            p.cache.join("cache2"),
            p.cache.join("startupCache"),
            p.cache.join("thumbnails"),
            p.data.join("startupCache"),
            p.data.join("shader-cache"),
        ],
        places: p.data.join("places.sqlite"),
        cookies: p.data.join("cookies.sqlite"),
        forms: vec![p.data.join("formhistory.sqlite")],
        session: vec![p.data.join("sessionstore.jsonlz4"), p.data.join("sessionstore-backups")],
        passwords: vec![p.data.join("logins.json"), p.data.join("logins-backup.json")],
        site_data: vec![p.data.join("storage/default"), p.data.join("webappsstore.sqlite")],
        crashes: vec![p.data.join("crashes"), p.data.join("minidumps"), p.data.join("datareporting/archived")],
    }
}

pub struct GeckoFiles {
    pub cache: Vec<PathBuf>,
    pub places: PathBuf,
    pub cookies: PathBuf,
    pub forms: Vec<PathBuf>,
    pub session: Vec<PathBuf>,
    pub passwords: Vec<PathBuf>,
    pub site_data: Vec<PathBuf>,
    pub crashes: Vec<PathBuf>,
}

pub struct ChromiumFiles {
    pub cache: Vec<PathBuf>,
    pub history: Vec<PathBuf>,
    pub cookies: Vec<PathBuf>,
    pub web_data: PathBuf,
    pub session: Vec<PathBuf>,
    pub passwords: Vec<PathBuf>,
    pub site_data: Vec<PathBuf>,
}

pub fn chromium_files(p: &Profile) -> ChromiumFiles {
    let d = &p.data;
    ChromiumFiles {
        cache: vec![
            p.cache.join("Cache"),
            p.cache.join("Code Cache"),
            p.cache.join("GPUCache"),
            d.join("GPUCache"),
            d.join("Code Cache"),
            d.join("DawnGraphiteCache"),
            d.join("DawnWebGPUCache"),
            d.join("Service Worker/CacheStorage"),
            d.join("Service Worker/ScriptCache"),
        ],
        history: [
            "History",
            "History-journal",
            "Visited Links",
            "Top Sites",
            "Top Sites-journal",
            "Shortcuts",
            "Shortcuts-journal",
            "Network Action Predictor",
            "Network Action Predictor-journal",
        ]
        .iter()
        .map(|f| d.join(f))
        .collect(),
        cookies: vec![d.join("Network/Cookies"), d.join("Cookies")],
        web_data: d.join("Web Data"),
        session: vec![d.join("Sessions"), d.join("Current Session"), d.join("Last Session"), d.join("Current Tabs"), d.join("Last Tabs")],
        passwords: vec![
            d.join("Login Data"),
            d.join("Login Data-journal"),
            d.join("Login Data For Account"),
            d.join("Login Data For Account-journal"),
        ],
        site_data: vec![d.join("Local Storage"), d.join("IndexedDB"), d.join("Session Storage"), d.join("WebStorage")],
    }
}

/// `~/.cache` and `~/.config` subfolders a browser owns, so the generic
/// cache scan does not count them twice.
pub fn claimed_roots() -> Vec<PathBuf> {
    let home = home();
    let mut out = Vec::new();
    for spec in SPECS {
        for (_, cache) in spec.roots {
            if let Ok(rest) = home.join(cache).strip_prefix(cache_dir())
                && let Some(first) = rest.components().next()
            {
                out.push(cache_dir().join(first));
            }
        }
    }
    let _ = config_dir();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_clause_ignores_injection() {
        assert_eq!(keep_clause("host", &[]), "1");
        assert_eq!(keep_clause("host", &[".GitHub.com".into()]), "host NOT LIKE '%github.com'");
        assert_eq!(keep_clause("host", &["x' OR 1=1 --".into()]), "1");
    }

    #[test]
    fn history_delete_keeps_bookmarks() {
        let dir = crate::core::fsutil::testdir::new("places");
        let db = dir.join("places.sqlite");
        let c = Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, visit_count INTEGER, last_visit_date INTEGER, frecency INTEGER);
             CREATE TABLE moz_historyvisits (id INTEGER PRIMARY KEY, place_id INTEGER);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, fk INTEGER);
             CREATE TABLE moz_annos (id INTEGER PRIMARY KEY, place_id INTEGER);
             CREATE TABLE moz_inputhistory (place_id INTEGER);
             INSERT INTO moz_places VALUES (1,'https://kept',3,1,1),(2,'https://gone',5,1,1);
             INSERT INTO moz_historyvisits VALUES (1,1),(2,2),(3,2);
             INSERT INTO moz_bookmarks VALUES (1,1);",
        )
        .unwrap();
        drop(c);
        assert_eq!(count_rows(&db, SqlKind::GeckoHistory), Some(3));
        assert_eq!(delete_rows(&db, SqlKind::GeckoHistory, &[]).unwrap(), 3);
        let c = Connection::open(&db).unwrap();
        let urls: Vec<String> = c.prepare("SELECT url FROM moz_places").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
        assert_eq!(urls, vec!["https://kept".to_string()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cookie_delete_respects_keep_list() {
        let dir = crate::core::fsutil::testdir::new("cookies");
        let db = dir.join("Cookies");
        let c = Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE cookies (host_key TEXT); INSERT INTO cookies VALUES ('.github.com'),('.tracker.net'),('ads.tracker.net');",
        )
        .unwrap();
        drop(c);
        assert_eq!(delete_rows(&db, SqlKind::ChromiumCookies, &["github.com".into()]).unwrap(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_relative_and_absolute_gecko_profiles() {
        let dir = crate::core::fsutil::testdir::new("gecko");
        std::fs::create_dir_all(dir.join("abc.default")).unwrap();
        let abs = dir.join("elsewhere/xyz.work");
        std::fs::create_dir_all(&abs).unwrap();
        std::fs::write(
            dir.join("profiles.ini"),
            format!("[Profile0]\nName=default\nIsRelative=1\nPath=abc.default\n\n[Profile1]\nIsRelative=0\nPath={}\n", abs.display()),
        )
        .unwrap();
        let p = gecko_profiles(&dir, Path::new("/tmp/cache"));
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].cache, Path::new("/tmp/cache/abc.default"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
