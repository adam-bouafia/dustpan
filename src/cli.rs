//! Command line: scan, clean, health, schedule and the background watcher.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::core::cleaner;
use crate::core::fsutil::{self, human};
use crate::core::settings::Settings;
use crate::core::targets::{self, Target};
use crate::core::{Reporter, browsers, health, procs, schedule};

const HELP: &str = "DustPan - sweep your Linux system clean

Usage:
  dustpan                      open the app
  dustpan scan [--all]         measure the selected items (or every item)
  dustpan clean [options]      clean the selected items
      --dry-run                only show what would be cleaned
      --system                 include items that need your password
      --only ID[,ID...]        clean only these items (see `dustpan targets`)
      --if-over SIZE           clean only if there is more than SIZE (e.g. 500M)
      --scheduled              used by the timer: user items only, notify when done
  dustpan health               run the Health Check and print the score
  dustpan targets              list every item with its id
  dustpan schedule WHEN        off, daily, weekly or monthly
  dustpan watch                background watcher for smart cleaning
  dustpan --version
";

struct Stderr {
    quiet: bool,
}

impl Reporter for Stderr {
    fn report(&self, message: &str, fraction: Option<f32>) {
        if !self.quiet {
            match fraction {
                Some(f) => eprint!("\r\x1b[2K[{:>3.0}%] {message}", f * 100.0),
                None => eprint!("\r\x1b[2K{message}"),
            }
        }
    }
}

fn finish_line(quiet: bool) {
    if !quiet {
        eprintln!();
    }
}

fn selected<'a>(all: &'a [Target], settings: &Settings, include_root: bool, only: &Option<Vec<String>>) -> Vec<&'a Target> {
    all.iter()
        .filter(|t| match only {
            Some(ids) => ids.iter().any(|i| i == &t.id),
            None => settings.is_selected(&t.id, t.default_on),
        })
        .filter(|t| include_root || !t.needs_root())
        .collect()
}

pub fn main(args: &[String]) -> i32 {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let settings = Settings::load();
    if let Some(p) = &settings.problem {
        eprintln!("{p}");
    }
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            0
        }
        "--version" | "-V" | "version" => {
            println!("dustpan {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "targets" => {
            for t in targets::build(&settings) {
                let mark = if settings.is_selected(&t.id, t.default_on) { "[x]" } else { "[ ]" };
                println!("{mark} {:<40} {} / {}{}", t.id, t.app, t.label, if t.needs_root() { "  (password)" } else { "" });
            }
            0
        }
        "scan" => {
            let all = targets::build(&settings);
            let chosen: Vec<Target> =
                if has("--all") { all } else { selected(&all, &settings, true, &None).into_iter().cloned().collect() };
            let findings = cleaner::scan(&chosen, &settings, &Stderr { quiet: false });
            finish_line(false);
            let mut total = 0;
            for (t, f) in chosen.iter().zip(&findings) {
                total += f.bytes;
                let extra = f.note.clone().unwrap_or_default();
                let blocked = f.blocked.clone().map(|b| format!("  ({b})")).unwrap_or_default();
                println!("{:>10}  {:<28} {}  {extra}{blocked}", human(f.bytes), t.app, t.label);
            }
            println!("{:>10}  total", human(total));
            0
        }
        "clean" => {
            let scheduled = has("--scheduled");
            let quiet = scheduled;
            let only = value("--only").map(|s| s.split(',').map(String::from).collect());
            let all = targets::build(&settings);
            let chosen: Vec<&Target> = selected(&all, &settings, has("--system") && !scheduled, &only);
            if let Some(limit) = value("--if-over").and_then(|s| fsutil::parse_size(&s)) {
                let owned: Vec<Target> = chosen.iter().map(|t| (*t).clone()).collect();
                let total: u64 = cleaner::scan(&owned, &settings, &crate::core::Silent).iter().map(|f| f.bytes).sum();
                if total < limit {
                    if !quiet {
                        println!("{} of junk, under the {} limit: nothing to do", human(total), human(limit));
                    }
                    return 0;
                }
            }
            if has("--dry-run") {
                let owned: Vec<Target> = chosen.iter().map(|t| (*t).clone()).collect();
                let findings = cleaner::scan(&owned, &settings, &crate::core::Silent);
                let total: u64 = findings.iter().filter(|f| f.blocked.is_none()).map(|f| f.bytes).sum();
                for (t, f) in owned.iter().zip(&findings) {
                    match &f.blocked {
                        Some(why) => println!("{:>10}  {} / {}  (skipped: {why})", human(f.bytes), t.app, t.label),
                        None => println!("{:>10}  {} / {}", human(f.bytes), t.app, t.label),
                    }
                }
                println!("Would free about {}", human(total));
                return 0;
            }
            let report = cleaner::clean(&chosen, &settings, &Stderr { quiet });
            finish_line(quiet);
            for s in &report.skipped {
                eprintln!("skipped: {s}");
            }
            for e in report.errors.iter().take(20) {
                eprintln!("error: {}", fsutil::friendly(e));
            }
            let msg = format!("Freed {} ({} items)", human(report.freed), report.files);
            if scheduled {
                if settings.notify && report.freed > 0 {
                    schedule::notify("Scheduled clean finished", &msg);
                }
            } else {
                println!("{msg}");
            }
            0
        }
        "health" => {
            let r = health::check(&settings, settings.health_updates && !has("--offline"), &Stderr { quiet: false });
            finish_line(false);
            println!("Health score: {}/100", r.score);
            for p in &r.points {
                println!("  - {}: {}", p.title, p.detail);
            }
            if r.points.is_empty() {
                println!("  Nothing to fix.");
            }
            0
        }
        "schedule" => {
            let when = args.get(1).map(String::as_str).unwrap_or("");
            match schedule::set_schedule(when) {
                Ok(()) => {
                    let mut s = settings.clone();
                    s.schedule = when.into();
                    if let Err(e) = s.save() {
                        eprintln!("{e}");
                    }
                    println!("Schedule set to {when}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "watch" => watch(),
        other => {
            eprintln!("unknown command {other:?}\n\n{HELP}");
            2
        }
    }
}

/// Background loop: cleans a browser when it closes, and cleans junk past the threshold.
fn watch() -> i32 {
    let mut was_running: HashMap<String, bool> = HashMap::new();
    let mut last_smart = Instant::now() - Duration::from_secs(3600);
    loop {
        let settings = Settings::load();
        if !settings.clean_on_browser_close.is_empty() {
            for b in browsers::detect() {
                if !settings.clean_on_browser_close.contains(&b.key) {
                    continue;
                }
                let running = procs::any_running(&b.processes);
                let before = was_running.insert(b.key.clone(), running).unwrap_or(false);
                if before && !running {
                    // Give the browser a moment to write its files and exit.
                    std::thread::sleep(Duration::from_secs(3));
                    let all = targets::build(&settings);
                    let prefix = format!("{}.", b.key);
                    let chosen: Vec<&Target> =
                        all.iter().filter(|t| t.id.starts_with(&prefix) && settings.is_selected(&t.id, t.default_on)).collect();
                    let report = cleaner::clean(&chosen, &settings, &crate::core::Silent);
                    if settings.notify {
                        schedule::notify(&format!("{} cleaned", b.name), &format!("Freed {}", human(report.freed)));
                    }
                }
            }
        }
        if settings.smart_threshold_mb > 0 && last_smart.elapsed() > Duration::from_secs(30 * 60) {
            last_smart = Instant::now();
            let all = targets::build(&settings);
            let chosen: Vec<Target> = selected(&all, &settings, false, &None).into_iter().cloned().collect();
            let findings = cleaner::scan(&chosen, &settings, &crate::core::Silent);
            let total: u64 = findings.iter().filter(|f| f.blocked.is_none()).map(|f| f.bytes).sum();
            if total > settings.smart_threshold_mb << 20 {
                let refs: Vec<&Target> = chosen.iter().collect();
                let report = cleaner::clean(&refs, &settings, &crate::core::Silent);
                if settings.notify {
                    schedule::notify(
                        "Smart clean",
                        &format!("Junk passed {} MB. Freed {}", settings.smart_threshold_mb, human(report.freed)),
                    );
                }
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}
