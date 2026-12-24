//! Drive wiper: shred files, wipe free space, erase whole drives.
//!
//! On SSDs, NVMe drives and copy-on-write filesystems (Btrfs, the Fedora default)
//! overwriting in place does not reach every old copy of the data. The UI says so and
//! offers TRIM instead. Full-disk encryption is the real protection there.

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Reporter;
use super::fsutil;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WipeMethod {
    /// 1 pass of zeros.
    Simple,
    /// 1 pass of random data.
    Random,
    /// DoD 5220.22-M: zeros, ones, random.
    Dod3,
    /// 7 passes (random and fixed patterns).
    Seven,
    /// Gutmann: 35 passes.
    Gutmann,
}

#[derive(Debug, Clone, Copy)]
enum Pattern {
    Random,
    Byte(u8),
    Triple([u8; 3]),
}

impl WipeMethod {
    pub const ALL: [WipeMethod; 5] = [WipeMethod::Simple, WipeMethod::Random, WipeMethod::Dod3, WipeMethod::Seven, WipeMethod::Gutmann];

    pub fn label(self) -> &'static str {
        match self {
            WipeMethod::Simple => tr!("Simple overwrite (1 pass)"),
            WipeMethod::Random => tr!("Random data (1 pass)"),
            WipeMethod::Dod3 => tr!("DoD 5220.22-M (3 passes)"),
            WipeMethod::Seven => tr!("Seven passes"),
            WipeMethod::Gutmann => tr!("Gutmann (35 passes)"),
        }
    }

    fn patterns(self) -> Vec<Pattern> {
        use Pattern::*;
        match self {
            WipeMethod::Simple => vec![Byte(0)],
            WipeMethod::Random => vec![Random],
            WipeMethod::Dod3 => vec![Byte(0x00), Byte(0xFF), Random],
            WipeMethod::Seven => vec![Byte(0xF6), Byte(0x00), Byte(0xFF), Random, Byte(0x00), Byte(0xFF), Random],
            WipeMethod::Gutmann => {
                let mut v = vec![Random, Random, Random, Random];
                v.extend([Byte(0x55), Byte(0xAA), Triple([0x92, 0x49, 0x24]), Triple([0x49, 0x24, 0x92]), Triple([0x24, 0x92, 0x49])]);
                for b in [0x00u8, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF] {
                    v.push(Byte(b));
                }
                v.extend([
                    Triple([0x92, 0x49, 0x24]),
                    Triple([0x49, 0x24, 0x92]),
                    Triple([0x24, 0x92, 0x49]),
                    Triple([0x6D, 0xB6, 0xDB]),
                    Triple([0xB6, 0xDB, 0x6D]),
                    Triple([0xDB, 0x6D, 0xB6]),
                ]);
                v.extend([Random, Random, Random, Random]);
                v
            }
        }
    }
}

/// xoshiro256** seeded from the kernel: fast enough to keep up with a disk.
struct Rng([u64; 4]);

impl Rng {
    fn new() -> Self {
        let mut seed = [0u8; 32];
        if let Ok(mut f) = File::open("/dev/urandom") {
            use std::io::Read;
            let _ = f.read_exact(&mut seed);
        }
        let mut s = [0u64; 4];
        for (i, chunk) in seed.chunks(8).enumerate() {
            s[i] = u64::from_le_bytes(chunk.try_into().unwrap_or([1; 8])) | 1;
        }
        Rng(s)
    }

    fn next(&mut self) -> u64 {
        let s = &mut self.0;
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    fn fill(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let v = self.next().to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
    }
}

const CHUNK: usize = 4 << 20;

fn fill_pattern(buf: &mut [u8], p: Pattern, rng: &mut Rng) {
    match p {
        Pattern::Random => rng.fill(buf),
        Pattern::Byte(b) => buf.fill(b),
        Pattern::Triple(t) => {
            for (i, x) in buf.iter_mut().enumerate() {
                *x = t[i % 3];
            }
        }
    }
}

/// Overwrites `len` bytes of `f` from the start with every pattern of `method`.
fn overwrite(f: &mut File, len: u64, method: WipeMethod, what: &str, reporter: &dyn Reporter) -> anyhow::Result<()> {
    let patterns = method.patterns();
    let mut rng = Rng::new();
    let mut buf = vec![0u8; CHUNK];
    for (i, p) in patterns.iter().enumerate() {
        f.seek(SeekFrom::Start(0))?;
        fill_pattern(&mut buf, *p, &mut rng);
        let mut written = 0u64;
        while written < len {
            if reporter.cancelled() {
                anyhow::bail!("cancelled");
            }
            if matches!(p, Pattern::Random) {
                rng.fill(&mut buf);
            }
            let n = ((len - written) as usize).min(CHUNK);
            f.write_all(&buf[..n])?;
            written += n as u64;
            let overall = (i as f32 + written as f32 / len.max(1) as f32) / patterns.len() as f32;
            reporter.report(&tr!("{0}: pass {1} of {2}", what, i + 1, patterns.len()), Some(overall));
        }
        f.sync_all()?;
    }
    Ok(())
}

/// Overwrites a file, renames it to a random name, truncates and deletes it.
pub fn shred_file(path: &Path, method: WipeMethod, reporter: &dyn Reporter) -> anyhow::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        anyhow::bail!("{} is not a regular file", path.display());
    }
    let mut f = OpenOptions::new().write(true).open(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    overwrite(&mut f, meta.len(), method, &name, reporter)?;
    f.set_len(0)?;
    f.sync_all()?;
    drop(f);
    let hidden = path.with_file_name(format!(".{:016x}", Rng::new().next()));
    std::fs::rename(path, &hidden)?;
    std::fs::remove_file(hidden)?;
    Ok(())
}

/// Shreds every file under a folder, then removes the folder.
pub fn shred_tree(path: &Path, method: WipeMethod, reporter: &dyn Reporter) -> anyhow::Result<u64> {
    if fsutil::is_protected(path) {
        anyhow::bail!("refused: {} is a protected folder", path.display());
    }
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_file() {
        shred_file(path, method, reporter)?;
        return Ok(1);
    }
    let mut n = 0;
    for e in walkdir::WalkDir::new(path).follow_links(false).contents_first(true).into_iter().flatten() {
        if reporter.cancelled() {
            anyhow::bail!("cancelled");
        }
        let ft = e.file_type();
        if ft.is_file() {
            shred_file(e.path(), method, reporter)?;
            n += 1;
        } else if ft.is_dir() {
            std::fs::remove_dir(e.path())?;
        } else {
            std::fs::remove_file(e.path())?;
        }
    }
    Ok(n)
}

/// True for folders kept in RAM (tmpfs, ramfs): nothing there survives a restart.
fn in_memory(dir: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else { return false };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    const TMPFS: u32 = 0x0102_1994;
    const RAMFS: u32 = 0x8584_58f6;
    let ok = unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0;
    ok && matches!(st.f_type as u32, TMPFS | RAMFS)
}

/// Fills the free space of the filesystem holding `dir` with each pattern, then deletes the fill file.
pub fn wipe_free_space(dir: &Path, method: WipeMethod, reporter: &dyn Reporter) -> anyhow::Result<u64> {
    if in_memory(dir) {
        anyhow::bail!(
            "refused: {} is kept in memory (tmpfs); it is empty after a restart, and filling it would use up the RAM",
            dir.display()
        );
    }
    let fill = dir.join(format!(".dustpan-wipe-{}", std::process::id()));
    let patterns = method.patterns();
    let mut rng = Rng::new();
    let mut buf = vec![0u8; CHUNK];
    let mut last_total = 0;
    let result = (|| -> anyhow::Result<u64> {
        for (i, p) in patterns.iter().enumerate() {
            let free_at_start = fsutil::fs_space(dir).map(|(f, _)| f).unwrap_or(0).max(1);
            let mut f = OpenOptions::new().create(true).write(true).truncate(true).open(&fill)?;
            fill_pattern(&mut buf, *p, &mut rng);
            let mut written = 0u64;
            loop {
                if reporter.cancelled() {
                    anyhow::bail!("cancelled");
                }
                if matches!(p, Pattern::Random) {
                    rng.fill(&mut buf);
                }
                match f.write(&buf) {
                    Ok(0) => break,
                    Ok(n) => written += n as u64,
                    Err(e) if e.raw_os_error() == Some(libc::ENOSPC) || e.raw_os_error() == Some(libc::EDQUOT) => break,
                    Err(e) => return Err(e.into()),
                }
                let frac = (i as f32 + (written as f32 / free_at_start as f32).min(1.0)) / patterns.len() as f32;
                reporter
                    .report(&tr!("Free space: pass {0} of {1}, {2} written", i + 1, patterns.len(), fsutil::human(written)), Some(frac));
            }
            let _ = f.sync_all();
            drop(f);
            last_total = written;
            std::fs::remove_file(&fill)?;
        }
        Ok(last_total)
    })();
    let _ = std::fs::remove_file(&fill);
    result
}

/// A block device as shown by lsblk.
#[derive(Debug, Clone)]
pub struct Drive {
    pub path: String,
    pub model: String,
    pub size: u64,
    pub transport: String,
    pub removable: bool,
    pub rotational: bool,
    /// Mounted, swap, or held by an unlocked LUKS volume, LVM or RAID: never offered for erasing.
    pub in_use: bool,
    pub mounts: Vec<String>,
}

/// Whole disks on this machine.
pub fn drives() -> Vec<Drive> {
    fsutil::run("lsblk", &["-J", "-b", "-o", "NAME,PATH,SIZE,TYPE,MOUNTPOINTS,MODEL,TRAN,RM,ROTA,FSTYPE"])
        .map(|out| parse_drives(&out))
        .unwrap_or_default()
}

fn parse_drives(out: &str) -> Vec<Drive> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(out) else { return Vec::new() };
    let mut list = Vec::new();
    // `busy` is set by swap and by a device stacked on a partition (an open LUKS volume, LVM, RAID).
    fn mounts_of(v: &serde_json::Value, acc: &mut Vec<String>, busy: &mut bool) {
        if let Some(m) = v.get("mountpoints").and_then(|m| m.as_array()) {
            acc.extend(m.iter().filter_map(|x| x.as_str()).map(String::from));
        }
        if v.get("fstype").and_then(|f| f.as_str()) == Some("swap") {
            *busy = true;
        }
        for c in v.get("children").and_then(|c| c.as_array()).into_iter().flatten() {
            if !matches!(c.get("type").and_then(|t| t.as_str()), Some("part" | "disk") | None) {
                *busy = true;
            }
            mounts_of(c, acc, busy);
        }
    }
    let as_bool = |v: Option<&serde_json::Value>| v.map(|x| x.as_bool().unwrap_or_else(|| x.as_str() == Some("1"))).unwrap_or(false);
    for dev in json.get("blockdevices").and_then(|b| b.as_array()).into_iter().flatten() {
        if dev.get("type").and_then(|t| t.as_str()) != Some("disk") {
            continue;
        }
        let mut mounts = Vec::new();
        let mut busy = false;
        mounts_of(dev, &mut mounts, &mut busy);
        let path = dev.get("path").and_then(|p| p.as_str()).unwrap_or("").to_string();
        if path.starts_with("/dev/zram") || path.starts_with("/dev/loop") {
            continue;
        }
        list.push(Drive {
            model: dev.get("model").and_then(|m| m.as_str()).unwrap_or("").trim().to_string(),
            size: dev.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
            transport: dev.get("tran").and_then(|t| t.as_str()).unwrap_or("").to_string(),
            removable: as_bool(dev.get("rm")),
            rotational: as_bool(dev.get("rota")),
            in_use: !mounts.is_empty() || busy,
            mounts,
            path,
        });
    }
    list
}

/// Erases a whole unmounted drive (runs as root inside the helper).
pub fn wipe_device(device: &str, method: WipeMethod, size: u64, model: &str, reporter: &dyn Reporter) -> anyhow::Result<String> {
    let drive = drives().into_iter().find(|d| d.path == device).ok_or_else(|| anyhow::anyhow!("{device} is not a whole disk"))?;
    check_identity(&drive, size, model)?;
    // Check the kernel's own tables too, not only lsblk.
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let swaps = std::fs::read_to_string("/proc/swaps").unwrap_or_default();
    if drive.in_use || mounts.lines().chain(swaps.lines()).any(|l| l.split_whitespace().next().is_some_and(|d| d.starts_with(device))) {
        anyhow::bail!("{device} is in use (mounted, swap or system disk); unmount it first");
    }
    // O_EXCL on a block device: the kernel refuses (EBUSY) while anything holds the disk or one of its
    // partitions (a mount, swap, LUKS, LVM, RAID, a ZFS pool), which lsblk does not always show. It also keeps
    // the disk from being mounted while it is erased.
    let mut f = OpenOptions::new().write(true).custom_flags(libc::O_EXCL).open(device).map_err(|e| {
        if e.raw_os_error() == Some(libc::EBUSY) {
            anyhow::anyhow!("{device} is in use by the system (a mount, swap, encryption, LVM, RAID or ZFS); stop using it first")
        } else {
            anyhow::anyhow!("{device}: {e}")
        }
    })?;
    let len = f.seek(SeekFrom::End(0))?;
    overwrite(&mut f, len, method, device, reporter)?;
    Ok(tr!("{0}: {1} overwritten with {2}", device, fsutil::human(len), method.label()))
}

/// The drive at the path must still be the one the user confirmed: same size and model.
fn check_identity(drive: &Drive, size: u64, model: &str) -> anyhow::Result<()> {
    if size == 0 {
        anyhow::bail!("refused: the drive to erase was not identified (size missing)");
    }
    if drive.size != size || drive.model.trim() != model.trim() {
        anyhow::bail!(
            "refused: {} is now {} {}, not the {} {} you confirmed; check the drive list again",
            drive.path,
            drive.model,
            fsutil::human(drive.size),
            model,
            fsutil::human(size)
        );
    }
    Ok(())
}

/// Folder the user picked for free-space wiping, falling back to home.
pub fn default_wipe_dir() -> PathBuf {
    fsutil::home()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_fill_folders_kept_in_memory() {
        if Path::new("/dev/shm").is_dir() {
            assert!(in_memory(Path::new("/dev/shm")));
        }
        assert!(!in_memory(Path::new("/proc")));
    }

    fn drive(size: u64, model: &str) -> Drive {
        Drive {
            path: "/dev/sdx".into(),
            model: model.into(),
            size,
            transport: String::new(),
            removable: true,
            rotational: false,
            in_use: false,
            mounts: Vec::new(),
        }
    }

    #[test]
    fn erase_refuses_a_different_drive() {
        let d = drive(64_000_000_000, "SanDisk Ultra");
        assert!(check_identity(&d, 64_000_000_000, "SanDisk Ultra").is_ok());
        assert!(check_identity(&d, 32_000_000_000, "SanDisk Ultra").is_err());
        assert!(check_identity(&d, 64_000_000_000, "Samsung T7").is_err());
        assert!(check_identity(&d, 0, "SanDisk Ultra").is_err());
    }

    #[test]
    fn disks_holding_an_open_volume_are_in_use() {
        let json = r#"{"blockdevices":[
          {"name":"sda","path":"/dev/sda","size":100,"type":"disk","mountpoints":[null],"model":"Free","tran":"usb","rm":true,"rota":false,"fstype":null,
           "children":[{"name":"sda1","path":"/dev/sda1","size":99,"type":"part","mountpoints":[null],"fstype":"ext4"}]},
          {"name":"sdb","path":"/dev/sdb","size":100,"type":"disk","mountpoints":[null],"model":"Luks","tran":"usb","rm":"1","rota":"0","fstype":null,
           "children":[{"name":"sdb1","path":"/dev/sdb1","size":99,"type":"part","mountpoints":[null],"fstype":"crypto_LUKS",
             "children":[{"name":"luks-1","path":"/dev/mapper/luks-1","size":98,"type":"crypt","mountpoints":[null],"fstype":"ext4"}]}]},
          {"name":"sdc","path":"/dev/sdc","size":100,"type":"disk","mountpoints":[null],"model":"Mounted","tran":"sata","rm":false,"rota":true,"fstype":null,
           "children":[{"name":"sdc1","path":"/dev/sdc1","size":99,"type":"part","mountpoints":["/data"],"fstype":"xfs"}]},
          {"name":"zram0","path":"/dev/zram0","size":8,"type":"disk","mountpoints":["[SWAP]"],"fstype":"swap"}
        ]}"#;
        let d = parse_drives(json);
        let busy: Vec<(&str, bool)> = d.iter().map(|d| (d.model.as_str(), d.in_use)).collect();
        assert_eq!(busy, [("Free", false), ("Luks", true), ("Mounted", true)]);
        assert!(d[1].removable && !d[1].rotational);
    }

    #[test]
    fn gutmann_has_35_passes() {
        assert_eq!(WipeMethod::Gutmann.patterns().len(), 35);
        assert_eq!(WipeMethod::Dod3.patterns().len(), 3);
    }

    #[test]
    fn shred_removes_the_file() {
        let dir = fsutil::testdir::new("shred");
        let f = dir.join("secret.txt");
        std::fs::write(&f, b"top secret").unwrap();
        shred_file(&f, WipeMethod::Dod3, &crate::core::Silent).unwrap();
        assert!(!f.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn triple_pattern_repeats() {
        let mut buf = [0u8; 6];
        fill_pattern(&mut buf, Pattern::Triple([1, 2, 3]), &mut Rng::new());
        assert_eq!(buf, [1, 2, 3, 1, 2, 3]);
    }
}
