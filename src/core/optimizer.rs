//! Performance: put running apps to sleep (freeze their cgroup) and wake them up again,
//! and list the processes using the most memory.
//!
//! Desktop apps run in their own systemd scope under app.slice (GNOME, KDE and most
//! launchers do this). Freezing a scope stops all of its processes without closing them:
//! they use no CPU until woken, and the kernel can swap their memory out.

use std::collections::HashMap;
use std::path::PathBuf;

use super::fsutil::{self, run};
use super::procs;

#[derive(Debug, Clone)]
pub struct AppUnit {
    pub unit: String,
    pub name: String,
    pub memory: u64,
    pub cpu_usec: u64,
    /// CPU use since the previous sample, in percent of one core.
    pub cpu_percent: f32,
    pub frozen: bool,
    pub processes: usize,
}

fn app_slice() -> PathBuf {
    let uid = fsutil::uid();
    PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/app.slice"))
}

fn read_u64(p: PathBuf) -> u64 {
    std::fs::read_to_string(p).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// Turns a unit name into a readable app name:
/// app-gnome-org.mozilla.firefox-12345.scope becomes "firefox".
pub fn pretty_unit(unit: &str) -> String {
    let base = unit.trim_end_matches(".scope").trim_end_matches(".service");
    let base = base.split('@').next().unwrap_or(base);
    let base = base.strip_prefix("app-").unwrap_or(base);
    let base = ["gnome-", "flatpak-", "kde-", "org.gnome.Terminal-", "dbus-:"]
        .iter()
        .fold(base.to_string(), |b, p| b.strip_prefix(p).map(String::from).unwrap_or(b));
    let base = match base.rsplit_once('-') {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head.to_string(),
        _ => base,
    };
    let base = base.replace("\\x2d", "-");
    base.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or(&base).to_string()
}

fn own_unit() -> Option<String> {
    let cg = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    cg.lines().next()?.rsplit('/').next().map(String::from)
}

/// Apps running in their own scope, biggest memory first.
pub fn app_units(previous: &HashMap<String, (u64, std::time::Instant)>) -> Vec<AppUnit> {
    let mut out = Vec::new();
    let me = own_unit();
    let Ok(entries) = std::fs::read_dir(app_slice()) else { return out };
    for e in entries.flatten() {
        let unit = e.file_name().to_string_lossy().into_owned();
        if !(unit.ends_with(".scope") || unit.ends_with(".service")) || Some(&unit) == me.as_ref() {
            continue;
        }
        let dir = e.path();
        let procs = std::fs::read_to_string(dir.join("cgroup.procs")).map(|s| s.lines().count()).unwrap_or(0);
        if procs == 0 {
            continue;
        }
        let memory = read_u64(dir.join("memory.current"));
        let cpu_usec: u64 = std::fs::read_to_string(dir.join("cpu.stat"))
            .ok()
            .and_then(|s| s.lines().find_map(|l| l.strip_prefix("usage_usec ").and_then(|v| v.trim().parse().ok())))
            .unwrap_or(0);
        let frozen = std::fs::read_to_string(dir.join("cgroup.events")).map(|s| s.lines().any(|l| l == "frozen 1")).unwrap_or(false);
        let cpu_percent = previous
            .get(&unit)
            .map(|(prev, at)| {
                let secs = at.elapsed().as_secs_f32().max(0.1);
                (cpu_usec.saturating_sub(*prev) as f32 / 1e6 / secs * 100.0).min(800.0)
            })
            .unwrap_or(0.0);
        out.push(AppUnit { name: pretty_unit(&unit), unit, memory, cpu_usec, cpu_percent, frozen, processes: procs });
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.memory));
    out
}

/// Freezes (sleep) or thaws (wake) an app's scope.
pub fn set_frozen(unit: &str, frozen: bool) -> anyhow::Result<()> {
    if !super::privilege::valid_name(unit) {
        anyhow::bail!("bad unit name");
    }
    let verb = if frozen { "freeze" } else { "thaw" };
    if run("systemctl", &["--user", verb, unit]).is_ok() {
        return Ok(());
    }
    // Older systemd: write the cgroup's freeze file directly (delegated to the user).
    std::fs::write(app_slice().join(unit).join("cgroup.freeze"), if frozen { "1" } else { "0" })?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

pub fn memory() -> Memory {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| {
        text.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)
            * 1024
    };
    Memory { total: get("MemTotal:"), available: get("MemAvailable:"), swap_total: get("SwapTotal:"), swap_free: get("SwapFree:") }
}

/// The user's processes using the most memory.
pub fn top_processes(n: usize) -> Vec<procs::Proc> {
    let mut v = procs::list_own();
    v.sort_by_key(|a| std::cmp::Reverse(a.rss));
    v.truncate(n);
    v
}

/// The 1, 5 and 15 minute load averages.
pub fn load_average() -> (f32, f32, f32) {
    let s = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let f: Vec<f32> = s.split_whitespace().take(3).filter_map(|v| v.parse().ok()).collect();
    (f.first().copied().unwrap_or(0.0), f.get(1).copied().unwrap_or(0.0), f.get(2).copied().unwrap_or(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_names_become_app_names() {
        assert_eq!(pretty_unit("app-gnome-org.mozilla.firefox-12345.scope"), "firefox");
        assert_eq!(pretty_unit("app-flatpak-com.spotify.Client-2201.scope"), "Client");
        assert_eq!(pretty_unit("app-gnome-code-4444.scope"), "code");
        assert_eq!(pretty_unit("app-org.kde.konsole@a1b2.service"), "konsole");
    }
}
