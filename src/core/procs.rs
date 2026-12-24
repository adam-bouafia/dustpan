//! Process table reads from /proc.

use std::fs;

/// One process of the current user.
#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: i32,
    pub name: String,
    pub exe: String,
    pub rss: u64,
}

/// All processes owned by the current user.
pub fn list_own() -> Vec<Proc> {
    let me = super::fsutil::uid();
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else { return out };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let dir = entry.path();
        let Ok(status) = fs::read_to_string(dir.join("status")) else { continue };
        let uid =
            status.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse::<u32>().ok());
        if uid != Some(me) {
            continue;
        }
        let name = fs::read_to_string(dir.join("comm")).unwrap_or_default().trim().to_string();
        let exe = fs::read_link(dir.join("exe")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let rss = fs::read_to_string(dir.join("statm"))
            .ok()
            .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()))
            .unwrap_or(0)
            * page;
        out.push(Proc { pid, name, exe, rss });
    }
    out
}

/// True when any process of the user matches one of the names (comm or exe file name).
pub fn any_running(names: &[String]) -> bool {
    !names.is_empty() && running_in(&list_own(), names)
}

/// `any_running` against a list taken earlier.
pub fn running_in(list: &[Proc], names: &[String]) -> bool {
    list.iter().any(|p| matches(p, names))
}

fn matches(p: &Proc, names: &[String]) -> bool {
    let exe_name = p.exe.rsplit('/').next().unwrap_or("");
    names.iter().any(|n| p.name == *n || exe_name == n)
}

/// Asks matching processes to quit (SIGTERM). Returns how many were signalled.
pub fn terminate(names: &[String]) -> usize {
    let mut n = 0;
    for p in list_own().iter().filter(|p| matches(p, names)) {
        if unsafe { libc::kill(p.pid, libc::SIGTERM) } == 0 {
            n += 1;
        }
    }
    n
}

/// Sends SIGTERM to one process of the user.
pub fn terminate_pid(pid: i32) -> bool {
    pid > 1 && pid != std::process::id() as i32 && unsafe { libc::kill(pid, libc::SIGTERM) } == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_own_process() {
        let me = std::process::id() as i32;
        assert!(list_own().iter().any(|p| p.pid == me));
    }
}
