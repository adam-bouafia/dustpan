//! Hardware and system information, read from /proc, /sys and standard tools.

use std::path::Path;

use super::fsutil::{self, run};

#[derive(Debug, Clone, Default)]
pub struct Section {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

impl Section {
    fn new(title: &str) -> Self {
        Self { title: title.into(), rows: Vec::new() }
    }
    fn row(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if !v.trim().is_empty() {
            self.rows.push((k.into(), v.trim().to_string()));
        }
    }
}

/// "80% (Discharging)", or the kernel's level word when there is no percentage; None when the
/// battery reports neither, so no broken "% (Discharging)" row is shown.
fn charge(capacity: &str, level: &str, status: &str) -> Option<String> {
    let amount = if !capacity.is_empty() {
        format!("{capacity}%")
    } else if !level.is_empty() && level != "Unknown" {
        level.to_string()
    } else {
        return None;
    };
    Some(if status.is_empty() || status == "Unknown" { amount } else { format!("{amount} ({status})") })
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn os_release(key: &str) -> String {
    read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")).map(|v| v.trim_matches('"').to_string()))
        .unwrap_or_default()
}

fn uptime() -> String {
    let secs = read("/proc/uptime").split_whitespace().next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as u64;
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    if d > 0 { tr!("{0} d {1} h {2} min", d, h, m) } else { tr!("{0} h {1} min", h, m) }
}

/// A temperature sensor reading.
#[derive(Debug, Clone)]
pub struct Temp {
    pub chip: String,
    pub label: String,
    pub celsius: f32,
}

pub fn temperatures() -> Vec<Temp> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/hwmon") else { return out };
    for e in entries.flatten() {
        let dir = e.path();
        let chip = read(dir.join("name"));
        let Ok(files) = std::fs::read_dir(&dir) else { continue };
        let mut inputs: Vec<_> = files
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("temp") && n.ends_with("_input"))
            .collect();
        inputs.sort();
        for input in inputs {
            let prefix = input.trim_end_matches("_input");
            let Ok(milli) = read(dir.join(&input)).parse::<f32>() else { continue };
            let label = read(dir.join(format!("{prefix}_label")));
            out.push(Temp {
                chip: chip.clone(),
                label: if label.is_empty() { prefix.to_string() } else { label },
                celsius: milli / 1000.0,
            });
        }
    }
    out
}

/// Everything for the System Info page.
pub fn collect() -> Vec<Section> {
    let mut sections = Vec::new();

    let mut s = Section::new(tr!("Operating system"));
    s.row(tr!("System"), os_release("PRETTY_NAME"));
    s.row(tr!("Kernel"), run("uname", &["-r"]).unwrap_or_default());
    s.row(tr!("Desktop"), std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
    s.row(tr!("Session"), std::env::var("XDG_SESSION_TYPE").unwrap_or_default());
    s.row(tr!("Host name"), read("/proc/sys/kernel/hostname"));
    s.row(tr!("Uptime"), uptime());
    s.row(tr!("Package manager"), super::pkgmgr::detect().map(|p| p.name().to_string()).unwrap_or_default());
    sections.push(s);

    let mut s = Section::new(tr!("Computer"));
    s.row(tr!("Maker"), read("/sys/class/dmi/id/sys_vendor"));
    s.row(tr!("Model"), format!("{} {}", read("/sys/class/dmi/id/product_name"), read("/sys/class/dmi/id/product_version")));
    s.row(tr!("Motherboard"), format!("{} {}", read("/sys/class/dmi/id/board_vendor"), read("/sys/class/dmi/id/board_name")));
    s.row(tr!("Firmware"), format!("{} ({})", read("/sys/class/dmi/id/bios_version"), read("/sys/class/dmi/id/bios_date")));
    s.row(tr!("Boot mode"), if Path::new("/sys/firmware/efi").exists() { tr!("UEFI") } else { tr!("Legacy BIOS") });
    let sb = std::fs::read_dir("/sys/firmware/efi/efivars")
        .ok()
        .and_then(|d| d.flatten().find(|e| e.file_name().to_string_lossy().starts_with("SecureBoot-")))
        .and_then(|e| std::fs::read(e.path()).ok())
        .map(|b| if b.last() == Some(&1) { tr!("On") } else { tr!("Off") });
    if let Some(sb) = sb {
        s.row(tr!("Secure Boot"), sb);
    }
    sections.push(s);

    let mut s = Section::new(tr!("Processor"));
    let cpuinfo = read("/proc/cpuinfo");
    let model = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name").map(|v| v.trim_start_matches([' ', '\t', ':']).to_string()))
        .unwrap_or_default();
    let threads = cpuinfo.lines().filter(|l| l.starts_with("processor")).count();
    let cores: std::collections::HashSet<String> = cpuinfo
        .split("\n\n")
        .filter_map(|b| {
            let phys = b.lines().find(|l| l.starts_with("physical id"))?.to_string();
            let core = b.lines().find(|l| l.starts_with("core id"))?.to_string();
            Some(phys + &core)
        })
        .collect();
    s.row(tr!("Model"), model);
    s.row(tr!("Cores / threads"), format!("{} / {threads}", if cores.is_empty() { threads } else { cores.len() }));
    let max = read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq").parse::<u64>().unwrap_or(0);
    if max > 0 {
        s.row(tr!("Max frequency"), tr!("{0} GHz", format!("{:.2}", max as f64 / 1e6)));
    }
    s.row(tr!("Governor"), read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"));
    let (a, b, c) = super::optimizer::load_average();
    s.row(tr!("Load (1, 5, 15 min)"), format!("{a:.2}, {b:.2}, {c:.2}"));
    sections.push(s);

    let mut s = Section::new(tr!("Memory"));
    let m = super::optimizer::memory();
    s.row(tr!("Installed"), fsutil::human(m.total));
    s.row(tr!("Available"), fsutil::human(m.available));
    s.row(
        tr!("Swap"),
        if m.swap_total == 0 {
            tr!("None").to_string()
        } else {
            tr!("{0} of {1} free", fsutil::human(m.swap_free), fsutil::human(m.swap_total))
        },
    );
    sections.push(s);

    let mut s = Section::new(tr!("Graphics"));
    if fsutil::which("lspci").is_some() {
        for l in run("lspci", &["-mm"]).unwrap_or_default().lines() {
            if l.contains("VGA") || l.contains("3D controller") || l.contains("Display controller") {
                let parts: Vec<&str> = l.split('"').filter(|p| !p.trim().is_empty()).collect();
                s.row(tr!("Adapter"), format!("{} {}", parts.get(2).unwrap_or(&""), parts.get(3).unwrap_or(&"")));
            }
        }
    }
    if let Ok(cards) = std::fs::read_dir("/sys/class/drm") {
        let mut drivers: Vec<String> = cards
            .flatten()
            .filter(|c| c.file_name().to_string_lossy().starts_with("card") && !c.file_name().to_string_lossy().contains('-'))
            .filter_map(|c| std::fs::read_link(c.path().join("device/driver")).ok())
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        drivers.sort();
        drivers.dedup();
        s.row(tr!("Driver"), drivers.join(", "));
    }
    sections.push(s);

    let mut s = Section::new(tr!("Storage"));
    for d in super::wiper::drives() {
        let kind = if d.transport == "nvme" {
            tr!("NVMe SSD")
        } else if d.rotational {
            tr!("Hard disk")
        } else {
            tr!("SSD / flash")
        };
        s.row(&d.path, format!("{} {}, {}{}", d.model, fsutil::human(d.size), kind, if d.removable { tr!(", removable") } else { "" }));
    }
    for mount in ["/", "/home"] {
        if let Some((free, total)) = fsutil::fs_space(Path::new(mount)) {
            s.row(
                &tr!("Free on {0}", mount),
                tr!("{0} of {1} ({2})", fsutil::human(free), fsutil::human(total), fsutil::fs_type(Path::new(mount)).unwrap_or_default()),
            );
        }
    }
    sections.push(s);

    let mut s = Section::new(tr!("Battery"));
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let d = e.path();
            if read(d.join("type")) != "Battery" {
                continue;
            }
            // Keyboards and mice report "Device" scope and often only a level, not a percentage.
            let model = read(d.join("model_name"));
            let name =
                if read(d.join("scope")) == "Device" && !model.is_empty() { model } else { e.file_name().to_string_lossy().into_owned() };
            if let Some(charge) = charge(&read(d.join("capacity")), &read(d.join("capacity_level")), &read(d.join("status"))) {
                s.row(&tr!("{0} charge", name), charge);
            }
            let full = read(d.join("energy_full")).parse::<f64>().or_else(|_| read(d.join("charge_full")).parse::<f64>()).unwrap_or(0.0);
            let design = read(d.join("energy_full_design"))
                .parse::<f64>()
                .or_else(|_| read(d.join("charge_full_design")).parse::<f64>())
                .unwrap_or(0.0);
            if design > 0.0 {
                s.row(&tr!("{0} health", name), tr!("{0}% of design capacity", format!("{:.0}", full / design * 100.0)));
            }
            // Many laptops report 0 cycles because the firmware does not count them.
            s.row(&tr!("{0} cycles", name), Some(read(d.join("cycle_count"))).filter(|c| c.trim() != "0").unwrap_or_default());
        }
    }
    if !s.rows.is_empty() {
        sections.push(s);
    }

    let mut s = Section::new(tr!("Network"));
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        let mut names: Vec<_> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "lo").collect();
        // Real adapters first; containers and VPNs add many virtual ones.
        names.sort_by_key(|n| (!Path::new("/sys/class/net").join(n).join("device").exists(), n.clone()));
        for n in names {
            let d = Path::new("/sys/class/net").join(&n);
            let kind = if d.join("wireless").exists() {
                "Wi-Fi"
            } else if d.join("device").exists() {
                tr!("Wired")
            } else {
                tr!("Virtual")
            };
            s.row(&n, format!("{kind}, {}, {}", read(d.join("operstate")), read(d.join("address"))));
        }
    }
    sections.push(s);
    sections
}

#[cfg(test)]
mod tests {
    #[test]
    fn charge_hides_batteries_without_a_reading() {
        assert_eq!(super::charge("80", "", "Discharging").as_deref(), Some("80% (Discharging)"));
        assert_eq!(super::charge("", "Normal", "Discharging").as_deref(), Some("Normal (Discharging)"));
        assert_eq!(super::charge("", "", "Discharging"), None);
        assert_eq!(super::charge("100", "Full", "Unknown").as_deref(), Some("100%"));
    }

    #[test]
    fn collect_has_core_sections() {
        let s = super::collect();
        assert!(s.iter().any(|x| x.title == "Operating system" && !x.rows.is_empty()));
        assert!(s.iter().any(|x| x.title == "Memory"));
    }
}
