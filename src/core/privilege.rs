//! Root operations. The app runs as the user; anything that needs root goes through
//! `pkexec dustpan --helper '<json>'`, which runs a fixed list of checked operations.
//! One password prompt covers a whole batch.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::Reporter;
use super::fsutil;
use super::pkgmgr;
use super::safe_rm;
use super::wiper::WipeMethod;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum RootOp {
    PkgCache,
    Journal {
        keep_mb: u64,
    },
    Coredumps,
    CrashReports,
    TempFiles {
        days: u64,
    },
    Autoremove,
    RemovePackages {
        names: Vec<String>,
    },
    OldKernels {
        packages: Vec<String>,
    },
    Upgrade {
        names: Vec<String>,
    },
    Service {
        unit: String,
        enable: bool,
    },
    Smart {
        device: String,
    },
    /// `size` and `model` are what the user saw and confirmed; the helper refuses the erase
    /// if the device at that path is now a different drive (re-plugged, renumbered).
    WipeDevice {
        device: String,
        method: WipeMethod,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        model: String,
    },
    Fstrim {
        mount: String,
    },
    ListSnapshots,
    DeleteSnapshot {
        tool: String,
        config: String,
        id: String,
    },
}

impl RootOp {
    pub fn describe(&self) -> String {
        match self {
            RootOp::PkgCache => "Clear the package manager cache".into(),
            RootOp::Journal { keep_mb } => format!("Shrink the system journal to {keep_mb} MB"),
            RootOp::Coredumps => "Delete stored crash dumps".into(),
            RootOp::CrashReports => "Delete crash reports".into(),
            RootOp::TempFiles { days } => format!("Delete files in /var/tmp older than {days} days"),
            RootOp::Autoremove => "Remove packages nothing needs any more".into(),
            RootOp::RemovePackages { names } => format!("Uninstall {}", names.join(", ")),
            RootOp::OldKernels { packages } => format!("Remove {} old kernel packages", packages.len()),
            RootOp::Upgrade { names } if names.is_empty() => "Install all system updates".into(),
            RootOp::Upgrade { names } => format!("Update {}", names.join(", ")),
            RootOp::Service { unit, enable } => format!("{} {unit} at boot", if *enable { "Start" } else { "Stop starting" }),
            RootOp::Smart { device } => format!("Read the health of {device}"),
            RootOp::WipeDevice { device, method, .. } => format!("Erase all of {device} ({})", method.label()),
            RootOp::Fstrim { mount } => format!("Trim free space on {mount}"),
            RootOp::ListSnapshots => "List system snapshots".into(),
            RootOp::DeleteSnapshot { tool, id, .. } => format!("Delete {tool} snapshot {id}"),
        }
    }
}

/// What one operation returned.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpResult {
    pub ok: bool,
    pub output: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Line {
    Log { text: String },
    Progress { fraction: f32, text: String },
    Done { index: usize, ok: bool, output: String },
}

/// Runs a batch as root (one prompt) and returns one result per operation.
pub fn run_as_root(ops: &[RootOp], reporter: &dyn Reporter) -> anyhow::Result<Vec<OpResult>> {
    if ops.is_empty() {
        return Ok(Vec::new());
    }
    let json = serde_json::to_string(ops)?;
    let exe = fsutil::self_exe()?;
    let mut cmd = if fsutil::uid() == 0 {
        let mut c = Command::new(&exe);
        c.arg("--helper").arg(&json);
        c
    } else {
        if fsutil::which("pkexec").is_none() {
            anyhow::bail!("pkexec is not installed, so system-wide cleaning is not possible");
        }
        let mut c = Command::new("pkexec");
        c.arg(&exe).arg("--helper").arg(&json);
        c
    };
    reporter.report("Waiting for your password...", None);
    // The helper's stdin stays open while we want it to go on; closing it asks it to stop after
    // the operation it is running (never inside a package transaction).
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped");
    let mut results: Vec<Option<OpResult>> = vec![None; ops.len()];
    let reading = AtomicBool::new(true);
    std::thread::scope(|s| {
        // On its own thread, so Cancel also reaches the helper while an operation prints nothing.
        s.spawn(|| close_on_cancel(stdin, reporter, &reading));
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            match serde_json::from_str::<Line>(&line) {
                Ok(Line::Log { text }) => reporter.report(&text, None),
                Ok(Line::Progress { fraction, text }) => reporter.report(&text, Some(fraction)),
                Ok(Line::Done { index, ok, output }) => {
                    if let Some(slot) = results.get_mut(index) {
                        *slot = Some(OpResult { ok, output });
                    }
                }
                Err(_) => {}
            }
        }
        reading.store(false, Ordering::Relaxed);
    });
    let mut stderr = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut stderr);
    }
    let status = child.wait()?;
    if results.iter().all(Option::is_none) {
        match status.code() {
            Some(126) | Some(127) => anyhow::bail!("{}", tr!("The password prompt was cancelled or refused, so nothing was changed.")),
            _ => anyhow::bail!("The system helper failed: {}", stderr.trim()),
        }
    }
    Ok(results.into_iter().map(|r| r.unwrap_or(OpResult { ok: false, output: "not run".into() })).collect())
}

/// Holds `pipe` open until Cancel is pressed or `reading` turns false.
fn close_on_cancel<T>(pipe: T, reporter: &dyn Reporter, reading: &AtomicBool) {
    while reading.load(Ordering::Relaxed) && !reporter.cancelled() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(pipe);
}

fn emit(line: &Line) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::to_string(line).unwrap_or_default());
    let _ = out.flush();
}

/// Reporter used inside the helper: prints protocol lines.
struct HelperReporter;

impl Reporter for HelperReporter {
    fn report(&self, message: &str, fraction: Option<f32>) {
        match fraction {
            Some(f) => emit(&Line::Progress { fraction: f, text: message.into() }),
            None => emit(&Line::Log { text: message.into() }),
        }
    }
}

/// Entry point of `dustpan --helper '<json>'` (runs as root).
pub fn helper_main(json: &str) -> i32 {
    if fsutil::uid() != 0 {
        eprintln!("the helper must run as root (through pkexec)");
        return 1;
    }
    let ops: Vec<RootOp> = match serde_json::from_str(json) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("bad request: {e}");
            return 2;
        }
    };
    for (index, op) in ops.iter().enumerate() {
        if hung_up(0) {
            emit(&Line::Done { index, ok: false, output: "cancelled".into() });
            continue;
        }
        emit(&Line::Log { text: op.describe() });
        let (ok, output) = match execute(op) {
            Ok(o) => (true, o),
            Err(e) => (false, e.to_string()),
        };
        emit(&Line::Done { index, ok, output });
    }
    0
}

/// True once the other end of the pipe `fd` closed: on stdin, the app pressed Cancel or quit.
/// Only a hang-up counts, so a helper started by hand with stdin from /dev/null runs every operation.
fn hung_up(fd: i32) -> bool {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let ready = unsafe { libc::poll(&mut p, 1, 0) };
    ready > 0 && p.revents & libc::POLLHUP != 0
}

/// Package and unit names may only use these characters.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 256
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._+:@~-".contains(c))
}

/// Services that must stay enabled.
pub fn is_protected_unit(unit: &str) -> bool {
    const KEEP: [&str; 12] = [
        "dbus",
        "dbus-broker",
        "polkit",
        "gdm",
        "sddm",
        "lightdm",
        "display-manager",
        "getty@",
        "user@",
        "systemd-",
        "udisks2",
        "accounts-daemon",
    ];
    KEEP.iter().any(|k| unit.starts_with(k))
}

/// Block device names we accept, e.g. sdb, nvme1n1, mmcblk0, vdb.
pub fn valid_device(dev: &str) -> bool {
    let Some(name) = dev.strip_prefix("/dev/") else { return false };
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric()) && Path::new(dev).exists()
}

fn stream(program: &str, args: &[&str]) -> anyhow::Result<String> {
    fsutil::run_lines(program, args, |line| emit(&Line::Log { text: line.to_string() }))
}

fn execute(op: &RootOp) -> anyhow::Result<String> {
    let pm = pkgmgr::detect();
    match op {
        RootOp::PkgCache => {
            let pm = pm.ok_or_else(|| anyhow::anyhow!("no supported package manager"))?;
            let (p, a) = pm.clean_cache_cmd();
            stream(p, &a)
        }
        RootOp::Journal { keep_mb } => stream("journalctl", &[&format!("--vacuum-size={}M", (*keep_mb).max(16))]),
        // Root deletes go through file descriptors: /var/crash and /var/tmp can be written by
        // other users, who could otherwise redirect a path-based delete with a symlink.
        RootOp::Coredumps => Ok(summary(safe_rm::remove_contents(Path::new("/var/lib/systemd/coredump"), &safe_rm::Opts::default()))),
        RootOp::CrashReports => {
            let mut r = safe_rm::remove_contents(Path::new("/var/spool/abrt"), &safe_rm::Opts::default());
            r.add(safe_rm::remove_contents(Path::new("/var/crash"), &safe_rm::Opts::default()));
            Ok(summary(r))
        }
        RootOp::TempFiles { days } => {
            let keep: Vec<_> = std::fs::read_dir("/var/tmp")
                .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("systemd-private-")).collect())
                .unwrap_or_default();
            let opts = safe_rm::Opts {
                exclusions: &keep,
                older_than: Some(safe_rm::days_ago((*days).max(1))),
                remove_top_dirs: false,
                ..safe_rm::Opts::default()
            };
            Ok(summary(safe_rm::remove_contents(Path::new("/var/tmp"), &opts)))
        }
        RootOp::Autoremove => {
            let pm = pm.ok_or_else(|| anyhow::anyhow!("no supported package manager"))?;
            match pm.autoremove_cmd() {
                Some((p, a)) => stream(p, &a),
                None => {
                    let names = pm.unneeded();
                    if names.is_empty() {
                        return Ok("nothing to remove".into());
                    }
                    let (p, a) = pm.remove_cmd(&names);
                    stream(p, &a.iter().map(String::as_str).collect::<Vec<_>>())
                }
            }
        }
        RootOp::RemovePackages { names } => {
            let pm = pm.ok_or_else(|| anyhow::anyhow!("no supported package manager"))?;
            check_names(names)?;
            let others = pm.dependents(names)?;
            if !others.is_empty() {
                anyhow::bail!("refused: other packages need {}: {}. Nothing was removed.", names.join(", "), others.join(", "));
            }
            let (p, a) = pm.remove_cmd(names);
            stream(p, &a.iter().map(String::as_str).collect::<Vec<_>>())
        }
        RootOp::OldKernels { packages } => {
            let pm = pm.ok_or_else(|| anyhow::anyhow!("no supported package manager"))?;
            check_names(packages)?;
            let running = fsutil::run("uname", &["-r"])?.trim().to_string();
            if running.is_empty() || packages.iter().any(|p| p.contains(&running) || !p.starts_with("kernel")) {
                anyhow::bail!("refused: the list contains the running kernel or a non-kernel package");
            }
            let (p, a) = pm.remove_cmd(packages);
            stream(p, &a.iter().map(String::as_str).collect::<Vec<_>>())
        }
        RootOp::Upgrade { names } => {
            let pm = pm.ok_or_else(|| anyhow::anyhow!("no supported package manager"))?;
            check_names(names)?;
            let mut out = String::new();
            for (p, a) in pm.upgrade_cmds(names) {
                out = stream(p, &a.iter().map(String::as_str).collect::<Vec<_>>())?;
            }
            Ok(out)
        }
        RootOp::Service { unit, enable } => {
            if !valid_name(unit) {
                anyhow::bail!("bad unit name");
            }
            if !*enable && is_protected_unit(unit) {
                anyhow::bail!("{unit} is needed by the system and stays enabled");
            }
            fsutil::run("systemctl", &[if *enable { "enable" } else { "disable" }, unit])
        }
        RootOp::Smart { device } => {
            if !valid_device(device) {
                anyhow::bail!("bad device");
            }
            // smartctl uses non-zero exit bits for warnings, so take stdout either way.
            Ok(fsutil::run_any("smartctl", &["-a", "-j", device])?.0)
        }
        RootOp::WipeDevice { device, method, size, model } => {
            if !valid_device(device) {
                anyhow::bail!("bad device");
            }
            super::wiper::wipe_device(device, *method, *size, model, &HelperReporter)
        }
        RootOp::Fstrim { mount } => {
            let mounts = std::fs::read_to_string("/proc/mounts")?;
            if !mounts.lines().any(|l| l.split_whitespace().nth(1) == Some(mount.as_str())) {
                anyhow::bail!("{mount} is not a mount point");
            }
            fsutil::run("fstrim", &["-v", mount])
        }
        RootOp::ListSnapshots => Ok(serde_json::to_string(&super::snapshots::list_as_root())?),
        RootOp::DeleteSnapshot { tool, config, id } => super::snapshots::delete_as_root(tool, config, id),
    }
}

fn check_names(names: &[String]) -> anyhow::Result<()> {
    match names.iter().find(|n| !valid_name(n)) {
        Some(bad) => anyhow::bail!("refused package name {bad:?}"),
        None => Ok(()),
    }
}

fn summary(r: fsutil::Removed) -> String {
    format!(
        "removed {} files, {}{}",
        r.files,
        fsutil::human(r.bytes),
        if r.errors.is_empty() { String::new() } else { format!(", {} errors", r.errors.len()) }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_option_injection_in_names() {
        assert!(valid_name("kernel-core-6.1.0-1.fc44.x86_64"));
        assert!(valid_name("libstdc++"));
        assert!(!valid_name("--setopt=x"));
        assert!(!valid_name("a b"));
        assert!(!valid_name("a;rm"));
    }

    #[test]
    fn ops_round_trip_as_json() {
        let ops = vec![RootOp::Journal { keep_mb: 200 }, RootOp::RemovePackages { names: vec!["x".into()] }];
        let json = serde_json::to_string(&ops).unwrap();
        let back: Vec<RootOp> = serde_json::from_str(&json).unwrap();
        assert_eq!(ops, back);
    }

    #[test]
    fn a_closed_pipe_means_stop() {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        assert!(!hung_up(fds[0]));
        unsafe { libc::close(fds[1]) };
        assert!(hung_up(fds[0]));
        unsafe { libc::close(fds[0]) };
        let null = std::fs::File::open("/dev/null").unwrap();
        assert!(!hung_up(std::os::fd::AsRawFd::as_raw_fd(&null)));
    }

    #[test]
    fn cancel_closes_the_helpers_stdin_without_waiting_for_output() {
        struct Cancelled;
        impl Reporter for Cancelled {
            fn report(&self, _: &str, _: Option<f32>) {}
            fn cancelled(&self) -> bool {
                true
            }
        }
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let write_end = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fds[1]) };
        close_on_cancel(write_end, &Cancelled, &AtomicBool::new(true));
        assert!(hung_up(fds[0]));
        unsafe { libc::close(fds[0]) };
    }

    #[test]
    fn system_units_are_protected() {
        assert!(is_protected_unit("systemd-journald.service"));
        assert!(is_protected_unit("dbus-broker.service"));
        assert!(!is_protected_unit("cups.service"));
    }

    #[test]
    fn device_paths_are_checked() {
        assert!(!valid_device("/dev/../etc/passwd"));
        assert!(!valid_device("sda"));
    }
}
