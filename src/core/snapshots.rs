//! System snapshots (Snapper and Timeshift): the Linux counterpart of restore points.
//! Listing and deleting both run as root through the helper.

use serde::{Deserialize, Serialize};

use super::fsutil::{run, which};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub tool: String,
    pub config: String,
    pub id: String,
    pub date: String,
    pub description: String,
}

/// True when a snapshot tool is installed.
pub fn available() -> bool {
    which("snapper").is_some() || which("timeshift").is_some()
}

fn safe(s: &str) -> bool {
    !s.is_empty() && s.len() < 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Every snapshot, oldest first per config. Runs as root.
pub fn list_as_root() -> Vec<Snapshot> {
    let mut out = Vec::new();
    if which("snapper").is_some() {
        let configs: Vec<String> = run("snapper", &["--jsonout", "list-configs"])
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.get("configs").and_then(|c| c.as_array()).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|c| c.get("config").and_then(|x| x.as_str()).map(String::from))
            .collect();
        for config in configs.into_iter().filter(|c| safe(c)) {
            let Ok(text) = run("snapper", &["--jsonout", "-c", &config, "list"]) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            for s in v.get(&config).and_then(|x| x.as_array()).into_iter().flatten() {
                let number = s.get("number").and_then(|n| n.as_u64()).unwrap_or(0);
                if number == 0 {
                    continue;
                }
                out.push(Snapshot {
                    tool: "snapper".into(),
                    config: config.clone(),
                    id: number.to_string(),
                    date: s.get("date").and_then(|d| d.as_str()).unwrap_or("").into(),
                    description: s.get("description").and_then(|d| d.as_str()).unwrap_or("").into(),
                });
            }
        }
    }
    if which("timeshift").is_some() {
        for line in run("timeshift", &["--list", "--scripted"]).unwrap_or_default().lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if let Some(pos) = f.iter().position(|x| *x == ">")
                && let Some(name) = f.get(pos + 1)
                && safe(name)
            {
                out.push(Snapshot {
                    tool: "timeshift".into(),
                    config: "timeshift".into(),
                    id: name.to_string(),
                    date: name.replacen('_', " ", 1),
                    description: f.get(pos + 3..).map(|x| x.join(" ")).unwrap_or_default(),
                });
            }
        }
    }
    out
}

/// Deletes one snapshot. Runs as root.
pub fn delete_as_root(tool: &str, config: &str, id: &str) -> anyhow::Result<String> {
    if !safe(config) || !safe(id) {
        anyhow::bail!("bad snapshot id");
    }
    match tool {
        "snapper" if id.chars().all(|c| c.is_ascii_digit()) => run("snapper", &["-c", config, "delete", id]),
        "timeshift" => run("timeshift", &["--delete", "--snapshot", id, "--scripted"]),
        _ => anyhow::bail!("unknown snapshot tool"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_validated() {
        assert!(super::safe("2024-01-01_10-00-01"));
        assert!(!super::safe("1; rm -rf /"));
        assert!(super::delete_as_root("snapper", "root", "abc").is_err());
    }
}
