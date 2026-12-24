//! Scan (measure) and clean the catalog's targets.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

use super::Reporter;
use super::browsers;
use super::fsutil::{self, Removed};
use super::pkgmgr;
use super::privilege::{self, RootOp};
use super::procs;
use super::safe_rm;
use super::settings::Settings;
use super::targets::{Action, Rule, RuleKind, Target};

/// What a scan found for one target.
#[derive(Debug, Clone, Default)]
pub struct Finding {
    pub id: String,
    pub bytes: u64,
    pub items: u64,
    /// Extra text such as "1,204 cookies" when bytes do not tell the story.
    pub note: Option<String>,
    /// Why it cannot be cleaned right now, e.g. the app is open.
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CleanReport {
    pub freed: u64,
    pub files: u64,
    pub errors: Vec<String>,
    pub skipped: Vec<String>,
    pub per_target: Vec<(String, u64)>,
}

pub fn with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn skip_list(rule: &Rule, settings: &Settings) -> Vec<PathBuf> {
    let mut v = settings.exclusion_paths();
    v.extend(rule.skip.iter().cloned());
    v
}

/// Files of this user in a shared folder such as `/tmp`, older than `days`. Goes through
/// file descriptors because other users can write there and could swap a folder for a symlink.
fn old_user_files(dir: &Path, days: u64, exclusions: &[PathBuf], delete: bool) -> Removed {
    let opts = safe_rm::Opts {
        exclusions,
        older_than: Some(safe_rm::days_ago(days)),
        owner: Some(fsutil::uid()),
        max_depth: 6,
        // Only plain files: sockets and pipes belong to running programs.
        regular_only: true,
        remove_top_dirs: true,
        dir_rule: safe_rm::DirRule::WhenEmptyAndOld,
        dry_run: !delete,
    };
    safe_rm::remove_contents(dir, &opts)
}

/// Everything inside `dir`, through file descriptors: never follows a symlink, stays on one drive.
fn contents(dir: &Path, exclusions: &[PathBuf], delete: bool) -> Removed {
    safe_rm::remove_contents(dir, &safe_rm::Opts { exclusions, dry_run: !delete, ..Default::default() })
}

fn rule_size(rule: &Rule, settings: &Settings) -> (u64, u64) {
    let ex = skip_list(rule, settings);
    match rule.kind {
        RuleKind::Contents => {
            let r = contents(&rule.path, &ex, false);
            (r.bytes, r.files)
        }
        RuleKind::Itself => fsutil::tree_size(&rule.path, &ex),
        RuleKind::OldUserFiles(days) => {
            let r = old_user_files(&rule.path, days, &ex, false);
            (r.bytes, r.files)
        }
    }
}

fn rule_clean(rule: &Rule, settings: &Settings) -> Removed {
    let ex = skip_list(rule, settings);
    match rule.kind {
        RuleKind::Contents => contents(&rule.path, &ex, true),
        RuleKind::Itself => fsutil::remove_tree(&rule.path, &ex),
        RuleKind::OldUserFiles(days) => old_user_files(&rule.path, days, &ex, true),
    }
}

/// Bytes the journal takes, from `journalctl --disk-usage`.
pub fn journal_bytes() -> u64 {
    let out = fsutil::run("journalctl", &["--disk-usage"]).unwrap_or_default();
    out.split_whitespace()
        .find_map(|w| {
            let w = w.trim_end_matches(',');
            if w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.chars().last().is_some_and(|c| c.is_ascii_alphabetic()) {
                fsutil::parse_size(w)
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn kernel_bytes(pkgs: &[String]) -> u64 {
    if pkgs.is_empty() {
        return 0;
    }
    let mut args = vec!["-q", "--qf", "%{SIZE}\n"];
    args.extend(pkgs.iter().map(String::as_str));
    fsutil::run_any("rpm", &args).map(|(o, _)| o.lines().filter_map(|l| l.trim().parse::<u64>().ok()).sum()).unwrap_or(0)
}

/// Measures one target.
pub fn measure(t: &Target, settings: &Settings) -> Finding {
    let mut f = Finding { id: t.id.clone(), ..Default::default() };
    match &t.action {
        Action::Delete(rules) => {
            for r in rules {
                let (b, n) = rule_size(r, settings);
                f.bytes += b;
                f.items += n;
            }
        }
        Action::Sql(dbs) => {
            let mut rows = 0;
            let mut noun = "entries";
            for (db, kind) in dbs {
                rows += browsers::count_rows(db, *kind).unwrap_or(0);
                noun = kind.noun();
            }
            f.items = rows;
            f.note = Some(format!("{} {noun}", with_commas(rows)));
        }
        Action::Command { program, .. } => {
            f.note = Some(if program == "flatpak" { tr!("Checked when cleaned").into() } else { tr!("Unused layers").into() });
        }
        Action::Root { op, size_paths } => match op {
            RootOp::Journal { keep_mb } => f.bytes = journal_bytes().saturating_sub(keep_mb << 20),
            RootOp::Autoremove => {
                let n = pkgmgr::detect().map(|p| p.unneeded().len()).unwrap_or(0) as u64;
                f.items = n;
                f.note = Some(tr!("{0} packages", n));
            }
            RootOp::OldKernels { .. } => {
                let pkgs = pkgmgr::detect().map(|p| p.old_kernels()).unwrap_or_default();
                f.items = pkgs.len() as u64;
                f.bytes = kernel_bytes(&pkgs);
                f.note = Some(tr!("{0} packages", pkgs.len()));
            }
            _ => {
                for p in size_paths {
                    let (b, n) = fsutil::tree_size(p, &[]);
                    f.bytes += b;
                    f.items += n;
                }
            }
        },
    }
    f
}

/// Measures every target in parallel.
pub fn scan(targets: &[Target], settings: &Settings, reporter: &dyn Reporter) -> Vec<Finding> {
    let done = AtomicUsize::new(0);
    let total = targets.len().max(1);
    // One look at the running programs for the whole scan, not one per target.
    let running = procs::list_own();
    targets
        .par_iter()
        .map(|t| {
            let mut f = measure(t, settings);
            if procs::running_in(&running, &t.processes) {
                f.blocked = Some(tr!("Close {0} first", t.app));
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            reporter.report(&tr!("Scanned {0}: {1}", t.app, t.label), Some(n as f32 / total as f32));
            f
        })
        .collect()
}

/// Cleans the given targets. Root targets are batched into one password prompt.
pub fn clean(targets: &[&Target], settings: &Settings, reporter: &dyn Reporter) -> CleanReport {
    let mut report = CleanReport::default();
    if let Some(p) = &settings.problem {
        report.errors.push(p.clone());
        return report;
    }
    let total = targets.len().max(1);
    let mut root_ops: Vec<(String, RootOp, Vec<PathBuf>, u64)> = Vec::new();
    for (i, t) in targets.iter().enumerate() {
        if reporter.cancelled() {
            report.skipped.push(tr!("{0}: {1} (cancelled)", t.app, t.label));
            continue;
        }
        if procs::any_running(&t.processes) {
            report.skipped.push(tr!("{0}: {1} ({2} is open)", t.app, t.label, t.app));
            continue;
        }
        reporter.report(&tr!("Cleaning {0}: {1}", t.app, t.label), Some(i as f32 / total as f32));
        match &t.action {
            Action::Delete(rules) => {
                let mut r = Removed::default();
                for rule in rules {
                    r.add(rule_clean(rule, settings));
                }
                report.per_target.push((t.id.clone(), r.bytes));
                report.freed += r.bytes;
                report.files += r.files;
                report.errors.extend(r.errors.into_iter().take(20));
            }
            Action::Sql(dbs) => {
                let mut before = 0;
                let mut after = 0;
                for (db, kind) in dbs {
                    before += std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
                    match browsers::delete_rows(db, *kind, &settings.keep_cookies) {
                        Ok(n) => report.files += n,
                        Err(e) => report.errors.push(format!("{}: {e}", db.display())),
                    }
                    after += std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
                }
                let freed = before.saturating_sub(after);
                report.freed += freed;
                report.per_target.push((t.id.clone(), freed));
            }
            Action::Command { program, args } => {
                let result = if program == "flatpak" {
                    pkgmgr::flatpak_remove_unused()
                } else {
                    let a: Vec<&str> = args.iter().map(String::as_str).collect();
                    fsutil::run(program, &a)
                };
                if let Err(e) = result {
                    report.errors.push(format!("{}: {e}", t.label));
                }
                report.per_target.push((t.id.clone(), 0));
            }
            Action::Root { op, size_paths } => {
                let op = match op {
                    RootOp::OldKernels { .. } => {
                        let pkgs = pkgmgr::detect().map(|p| p.old_kernels()).unwrap_or_default();
                        if pkgs.is_empty() {
                            continue;
                        }
                        RootOp::OldKernels { packages: pkgs }
                    }
                    other => other.clone(),
                };
                let before = match &op {
                    RootOp::Journal { .. } => journal_bytes(),
                    _ => size_paths.iter().map(|p| fsutil::tree_size(p, &[]).0).sum(),
                };
                root_ops.push((t.id.clone(), op, size_paths.clone(), before));
            }
        }
    }
    if !root_ops.is_empty() && !reporter.cancelled() {
        let ops: Vec<RootOp> = root_ops.iter().map(|(_, op, _, _)| op.clone()).collect();
        match privilege::run_as_root(&ops, reporter) {
            Ok(results) => {
                for ((id, op, paths, before), res) in root_ops.iter().zip(results) {
                    if !res.ok {
                        report.errors.push(format!("{}: {}", op.describe(), res.output));
                    }
                    let after = match op {
                        RootOp::Journal { .. } => journal_bytes(),
                        _ => paths.iter().map(|p| fsutil::tree_size(p, &[]).0).sum(),
                    };
                    let freed = before.saturating_sub(after);
                    report.freed += freed;
                    report.per_target.push((id.clone(), freed));
                }
            }
            Err(e) => report.errors.push(e.to_string()),
        }
    }
    reporter.report(tr!("Done"), Some(1.0));
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::targets::{Group, Risk};

    fn delete_target(rules: Vec<Rule>) -> Target {
        Target {
            id: "test".into(),
            group: Group::System,
            app: "Test".into(),
            label: "Test".into(),
            detail: String::new(),
            risk: Risk::Safe,
            default_on: true,
            processes: vec![],
            action: Action::Delete(rules),
        }
    }

    #[test]
    fn measure_then_clean_frees_what_was_measured() {
        let dir = fsutil::testdir::new("clean");
        std::fs::create_dir_all(dir.join("cache/sub")).unwrap();
        std::fs::write(dir.join("cache/sub/a.bin"), vec![1u8; 10_000]).unwrap();
        std::fs::write(dir.join("cache/b.bin"), vec![2u8; 5_000]).unwrap();
        let t = delete_target(vec![Rule::contents(dir.join("cache"))]);
        let s = Settings::default();
        let f = measure(&t, &s);
        assert_eq!(f.items, 2);
        let r = clean(&[&t], &s, &crate::core::Silent);
        assert_eq!(r.files, 2);
        assert_eq!(r.freed, f.bytes);
        assert!(dir.join("cache").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exclusions_survive_a_clean() {
        let dir = fsutil::testdir::new("excl");
        std::fs::create_dir_all(dir.join("cache/keep")).unwrap();
        std::fs::write(dir.join("cache/keep/x"), b"1").unwrap();
        std::fs::write(dir.join("cache/y"), b"2").unwrap();
        let t = delete_target(vec![Rule::contents(dir.join("cache"))]);
        let s = Settings { exclusions: vec![dir.join("cache/keep")], ..Settings::default() };
        clean(&[&t], &s, &crate::core::Silent);
        assert!(dir.join("cache/keep/x").exists());
        assert!(!dir.join("cache/y").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_user_files_keeps_new_files() {
        let dir = fsutil::testdir::new("tmp");
        std::fs::write(dir.join("fresh"), b"new").unwrap();
        let r = old_user_files(&dir, 1, &[], true);
        assert_eq!(r.files, 0);
        assert!(dir.join("fresh").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commas_group_thousands() {
        assert_eq!(with_commas(1234567), "1,234,567");
        assert_eq!(with_commas(12), "12");
    }
}
