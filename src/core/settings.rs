//! User settings in ~/.config/dustpan/settings.toml.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Checkbox state per clean target id. Missing ids use the target's default.
    pub selected: BTreeMap<String, bool>,
    /// Paths that are never scanned or deleted.
    pub exclusions: Vec<PathBuf>,
    /// Cookie domains kept when cookies are cleaned (e.g. "github.com").
    pub keep_cookies: Vec<String>,
    /// Journal size kept by "Vacuum system journal", in MB.
    pub journal_keep_mb: u64,
    /// Files older than this many days in /tmp-like places are removed.
    pub temp_age_days: u64,
    /// Smart cleaning: clean automatically when junk passes this many MB (0 = off).
    pub smart_threshold_mb: u64,
    /// Browsers (by name) whose selected items are cleaned when they close.
    pub clean_on_browser_close: Vec<String>,
    /// Scheduled cleaning: "off", "daily", "weekly" or "monthly".
    pub schedule: String,
    /// Send a desktop notification after background cleaning.
    pub notify: bool,
    /// Ask before every clean.
    pub confirm_clean: bool,
    /// Let the Health Check ask the distribution and Flathub for updates (the only network use).
    pub health_updates: bool,
    /// Interface language code (see `i18n::LANGUAGES`), or "" for the system language.
    pub language: String,
    /// Set when settings.toml exists but could not be read. The defaults have no exclusions, so
    /// cleaning and saving stay off until the user fixes the file or resets the settings.
    #[serde(skip)]
    pub problem: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            selected: BTreeMap::new(),
            exclusions: Vec::new(),
            keep_cookies: Vec::new(),
            journal_keep_mb: 256,
            temp_age_days: 7,
            smart_threshold_mb: 0,
            clean_on_browser_close: Vec::new(),
            schedule: "off".into(),
            notify: true,
            confirm_clean: true,
            health_updates: true,
            language: String::new(),
            problem: None,
        }
    }
}

/// The app was called Scourly before 2026-12-23: move its settings and backups over once.
fn migrate_old_name() {
    use super::fsutil::{config_dir, data_dir};
    for base in [config_dir(), data_dir()] {
        let (old, new) = (base.join("scourly"), base.join("dustpan"));
        if old.is_dir() && !new.exists() {
            let _ = std::fs::rename(old, new);
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        super::fsutil::config_dir().join("dustpan/settings.toml")
    }

    pub fn load() -> Self {
        migrate_old_name();
        let path = Self::path();
        let s = match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text, &path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => Self::broken(path.display().to_string(), e.to_string()),
        };
        // The app and the CLI both start by loading settings, so the language is set here once.
        crate::i18n::set(&s.language);
        s
    }

    fn parse(text: &str, path: &Path) -> Self {
        toml::from_str(text).unwrap_or_else(|e: toml::de::Error| {
            let line = e.span().and_then(|s| text.get(..s.start)).map_or(1, |t| t.matches('\n').count() + 1);
            Self::broken(format!("{}:{line}", path.display()), e.message().lines().next().unwrap_or_default().into())
        })
    }

    fn broken(place: String, why: String) -> Self {
        let problem = tr!(
            "Could not read {0}: {1}. Fix the file and restart DustPan, or reset the settings. Until then nothing is cleaned and no setting is saved.",
            place,
            why
        );
        Self { problem: Some(problem), ..Self::default() }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(p) = &self.problem {
            anyhow::bail!("{p}");
        }
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Whether a clean target is ticked.
    pub fn is_selected(&self, id: &str, default_on: bool) -> bool {
        self.selected.get(id).copied().unwrap_or(default_on)
    }

    /// Exclusions with `~` expanded.
    pub fn exclusion_paths(&self) -> Vec<PathBuf> {
        let home = super::fsutil::home();
        self.exclusions
            .iter()
            .map(|p| match p.strip_prefix("~") {
                Ok(rest) => home.join(rest),
                Err(_) => p.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings::default();
        s.selected.insert("system.trash".into(), false);
        s.exclusions.push(PathBuf::from("~/keep"));
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert!(!back.is_selected("system.trash", true));
        assert!(back.is_selected("unknown", true));
        assert_eq!(back.exclusion_paths()[0], crate::core::fsutil::home().join("keep"));
    }

    #[test]
    fn a_broken_file_pauses_cleaning() {
        let s = Settings::parse("exclusions = [\"~/keep\"]\ntheme = blue\n", Path::new("/x/settings.toml"));
        let p = s.problem.clone().unwrap();
        assert!(p.contains("/x/settings.toml:2"), "{p}");
        assert_eq!(crate::core::cleaner::clean(&[], &s, &crate::core::Silent).errors, [p]);
        assert!(Settings::parse("theme = \"dark\"", Path::new("/x")).problem.is_none());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: Settings = toml::from_str("theme = \"dark\"").unwrap();
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.journal_keep_mb, 256);
    }
}
