//! Health Check: one pass over junk, privacy traces, updates, startup, issues and free space.

use std::path::Path;

use super::cleaner::{self, Finding};
use super::settings::Settings;
use super::targets::{self, Action, Target};
use super::{Reporter, fsutil, hygiene, pkgmgr, startup};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Junk,
    Privacy,
    Updates,
    Startup,
    Issues,
    Space,
}

#[derive(Debug, Clone)]
pub struct Point {
    pub area: Area,
    pub title: String,
    pub detail: String,
    pub penalty: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub score: u8,
    pub targets: Vec<Target>,
    pub findings: Vec<Finding>,
    /// Ids of selected targets that hold junk.
    pub junk_ids: Vec<String>,
    pub junk_bytes: u64,
    pub privacy_ids: Vec<String>,
    pub privacy_items: u64,
    pub updates: usize,
    pub startup_apps: usize,
    pub issues: Vec<hygiene::Issue>,
    pub free_percent: f32,
    pub points: Vec<Point>,
}

fn score(points: &[Point]) -> u8 {
    (100.0 - points.iter().map(|p| p.penalty).sum::<f32>()).clamp(0.0, 100.0).round() as u8
}

/// Runs the whole check. Updates are skipped when `check_updates` is false (offline).
pub fn check(settings: &Settings, check_updates: bool, reporter: &dyn Reporter) -> Report {
    let mut r = Report::default();
    reporter.report(tr!("Looking for junk"), Some(0.05));
    let (targets_and_findings, updates, issues, startup_apps) = std::thread::scope(|s| {
        let updates = s.spawn(|| {
            if !check_updates {
                return 0;
            }
            let system = pkgmgr::detect().and_then(|p| p.updates().ok()).map(|u| u.len()).unwrap_or(0);
            system + pkgmgr::flatpak_updates().len()
        });
        let issues = s.spawn(hygiene::scan);
        let startup = s.spawn(|| {
            startup::autostart_entries().iter().filter(|e| e.enabled).count() + startup::user_units().iter().filter(|e| e.enabled).count()
        });
        let all = targets::build(settings);
        let wanted: Vec<Target> = all
            .into_iter()
            .filter(|t| settings.is_selected(&t.id, t.default_on) || t.id.ends_with(".cookies") || t.id.ends_with(".history"))
            .collect();
        let findings = cleaner::scan(&wanted, settings, reporter);
        ((wanted, findings), updates.join().unwrap_or(0), issues.join().unwrap_or_default(), startup.join().unwrap_or(0))
    });
    let (targets, findings) = targets_and_findings;
    for (t, f) in targets.iter().zip(&findings) {
        let selected = settings.is_selected(&t.id, t.default_on);
        if selected && f.bytes > 0 && f.blocked.is_none() {
            r.junk_bytes += f.bytes;
            r.junk_ids.push(t.id.clone());
        }
        if matches!(t.action, Action::Sql(_)) && (t.id.ends_with(".cookies") || t.id.ends_with(".history")) && f.items > 0 {
            r.privacy_items += f.items;
            r.privacy_ids.push(t.id.clone());
        }
    }
    r.targets = targets;
    r.findings = findings;
    r.updates = updates;
    r.issues = issues;
    r.startup_apps = startup_apps;
    let (free, total) = fsutil::fs_space(&fsutil::home()).or_else(|| fsutil::fs_space(Path::new("/"))).unwrap_or((1, 1));
    r.free_percent = free as f32 / total.max(1) as f32 * 100.0;

    let gb = r.junk_bytes as f32 / (1u64 << 30) as f32;
    if r.junk_bytes > 50 << 20 {
        r.points.push(Point {
            area: Area::Junk,
            title: tr!("{0} of junk", fsutil::human(r.junk_bytes)),
            detail: tr!("Caches, temporary files and logs you can remove safely").into(),
            penalty: (gb * 10.0).clamp(3.0, 30.0),
        });
    }
    if r.privacy_items > 0 {
        r.points.push(Point {
            area: Area::Privacy,
            title: count(r.privacy_items, tr!("browsing trace"), tr!("browsing traces")),
            detail: tr!("Cookies and history in your browsers").into(),
            penalty: (r.privacy_items as f32 / 500.0).clamp(2.0, 15.0),
        });
    }
    if r.updates > 0 {
        r.points.push(Point {
            area: Area::Updates,
            title: tr!("{0} waiting", count(r.updates as u64, "update", "updates")),
            detail: tr!("Security fixes and new versions").into(),
            penalty: (5.0 + r.updates as f32).min(25.0),
        });
    }
    if !r.issues.is_empty() {
        r.points.push(Point {
            area: Area::Issues,
            title: count(r.issues.len() as u64, "issue", "issues"),
            detail: tr!("Broken launchers, dead links, stale associations").into(),
            penalty: (r.issues.len() as f32 * 2.0).min(15.0),
        });
    }
    if r.startup_apps > 10 {
        r.points.push(Point {
            area: Area::Startup,
            title: tr!("{0} with you", count(r.startup_apps as u64, "program starts", "programs start")),
            detail: tr!("Each one adds to login time").into(),
            penalty: 5.0,
        });
    }
    if r.free_percent < 20.0 {
        r.points.push(Point {
            area: Area::Space,
            title: format!("{:.0}% free space", r.free_percent),
            detail: tr!("Low free space slows the system down").into(),
            penalty: if r.free_percent < 10.0 { 15.0 } else { 7.0 },
        });
    }
    r.score = score(&r.points);
    reporter.report(tr!("Done"), Some(1.0));
    r
}

/// "1 issue", "2 issues".
fn count(n: u64, one: &str, many: &str) -> String {
    // shortcut: English one/many forms only; languages with more plural forms (Polish, Russian ...)
    // use the "many" word for 2 and up. Upgrade to CLDR plural rules if translators ask.
    format!("{n} {}", tr!(if n == 1 { one } else { many }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_subtracts_penalties_and_clamps() {
        let p = |penalty| Point { area: Area::Junk, title: String::new(), detail: String::new(), penalty };
        assert_eq!(score(&[]), 100);
        assert_eq!(score(&[p(10.0), p(5.4)]), 85);
        assert_eq!(score(&[p(80.0), p(80.0)]), 0);
    }
}
