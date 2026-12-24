//! Scheduled and smart cleaning through systemd user units, plus desktop notifications.

use std::path::PathBuf;

use super::fsutil::{self, config_dir, run};

fn unit_dir() -> PathBuf {
    config_dir().join("systemd/user")
}

/// This program, quoted for ExecStart=.
fn exe() -> String {
    quote_exec(&fsutil::self_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "dustpan".into()))
}

/// systemd expands `%` specifiers and `$` variables even inside quotes, so they are doubled.
fn quote_exec(path: &str) -> String {
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('%', "%%").replace('$', "$$");
    format!("\"{escaped}\"")
}

/// Writes and starts `dustpan-clean.timer` (daily, weekly or monthly), or removes it for "off".
pub fn set_schedule(when: &str) -> anyhow::Result<()> {
    let dir = unit_dir();
    let timer = dir.join("dustpan-clean.timer");
    let service = dir.join("dustpan-clean.service");
    if when == "off" {
        let _ = run("systemctl", &["--user", "disable", "--now", "dustpan-clean.timer"]);
        let _ = std::fs::remove_file(&timer);
        let _ = std::fs::remove_file(&service);
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        return Ok(());
    }
    if !matches!(when, "daily" | "weekly" | "monthly") {
        anyhow::bail!("schedule must be off, daily, weekly or monthly");
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        &service,
        format!(
            "[Unit]\nDescription=DustPan scheduled clean\n\n[Service]\nType=oneshot\nNice=10\nIOSchedulingClass=idle\nExecStart={} clean --scheduled\n",
            exe()
        ),
    )?;
    std::fs::write(
        &timer,
        format!(
            "[Unit]\nDescription=Run DustPan {when}\n\n[Timer]\nOnCalendar={when}\nPersistent=true\nRandomizedDelaySec=15min\n\n[Install]\nWantedBy=timers.target\n"
        ),
    )?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", "dustpan-clean.timer"])?;
    Ok(())
}

/// Starts or stops the background watcher used by smart cleaning and browser-close cleaning.
pub fn set_watcher(enabled: bool) -> anyhow::Result<()> {
    let path = unit_dir().join("dustpan-watch.service");
    if !enabled {
        let _ = run("systemctl", &["--user", "disable", "--now", "dustpan-watch.service"]);
        let _ = std::fs::remove_file(&path);
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        return Ok(());
    }
    std::fs::create_dir_all(unit_dir())?;
    std::fs::write(
        &path,
        format!(
            "[Unit]\nDescription=DustPan smart cleaning\n\n[Service]\nExecStart={} watch\nNice=15\nIOSchedulingClass=idle\nRestart=on-failure\nRestartSec=60\n\n[Install]\nWantedBy=default.target\n",
            exe()
        ),
    )?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", "dustpan-watch.service"])?;
    // Pick up new settings if it was already running.
    let _ = run("systemctl", &["--user", "restart", "dustpan-watch.service"]);
    Ok(())
}

pub fn watcher_installed() -> bool {
    unit_dir().join("dustpan-watch.service").exists()
}

/// Shows a desktop notification (no-op without notify-send).
pub fn notify(title: &str, body: &str) {
    if fsutil::which("notify-send").is_some() {
        let _ = run("notify-send", &["--app-name=DustPan", "--icon=io.github.adam_bouafia.DustPan", title, body]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_path_is_escaped_for_systemd() {
        assert_eq!(quote_exec("/opt/My $App/100%/a\"b\\c"), r#""/opt/My $$App/100%%/a\"b\\c""#);
    }
}
