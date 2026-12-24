//! Duplicate finder: same size, then same first 64 KB, then same BLAKE3 of the whole file.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use rayon::prelude::*;
use walkdir::WalkDir;

use super::Reporter;
use super::fsutil::is_excluded;

#[derive(Debug, Clone)]
pub struct DupFile {
    pub path: PathBuf,
    pub modified: SystemTime,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub bytes: u64,
    pub files: Vec<DupFile>,
}

impl Group {
    /// Space freed by keeping one copy.
    pub fn wasted(&self) -> u64 {
        self.bytes * (self.files.len() as u64).saturating_sub(1)
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub roots: Vec<PathBuf>,
    pub min_size: u64,
    pub include_hidden: bool,
    pub match_names_only: bool,
}

fn hash_prefix(path: &Path) -> Option<[u8; 32]> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut filled = 0;
    while filled < buf.len() {
        let n = f.read(&mut buf[filled..]).ok()?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Some(*blake3::hash(&buf[..filled]).as_bytes())
}

fn hash_full(path: &Path) -> Option<[u8; 32]> {
    let mut f = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(*hasher.finalize().as_bytes())
}

/// Finds byte-identical files (or same name and size with `match_names_only`).
pub fn find(opts: &Options, exclusions: &[PathBuf], reporter: &dyn Reporter) -> Vec<Group> {
    let mut by_size: HashMap<u64, Vec<DupFile>> = HashMap::new();
    let mut seen_inodes = std::collections::HashSet::new();
    let mut scanned = 0u64;
    for root in &opts.roots {
        let walker = WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
            !is_excluded(e.path(), exclusions)
                && (opts.include_hidden || e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'))
        });
        for e in walker.flatten() {
            if reporter.cancelled() {
                return Vec::new();
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.file_type().is_file() || m.len() < opts.min_size.max(1) {
                continue;
            }
            // Hard links are the same file, not a copy.
            if !seen_inodes.insert((m.dev(), m.ino())) {
                continue;
            }
            scanned += 1;
            if scanned.is_multiple_of(2000) {
                reporter.report(&tr!("Listed {0} files", scanned), None);
            }
            by_size
                .entry(m.len())
                .or_default()
                .push(DupFile { path: e.path().to_path_buf(), modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH) });
        }
    }
    let candidates: Vec<(u64, Vec<DupFile>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    if opts.match_names_only {
        let mut out = Vec::new();
        for (size, files) in candidates {
            let mut by_name: HashMap<String, Vec<DupFile>> = HashMap::new();
            for f in files {
                by_name.entry(f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).or_default().push(f);
            }
            out.extend(by_name.into_values().filter(|v| v.len() > 1).map(|files| Group { bytes: size, files }));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.wasted()));
        return out;
    }
    let total = candidates.len().max(1);
    let done = AtomicUsize::new(0);
    let mut groups: Vec<Group> = candidates
        .into_par_iter()
        .flat_map_iter(|(size, files)| {
            let n = done.fetch_add(1, Ordering::Relaxed);
            if n.is_multiple_of(50) {
                reporter.report(tr!("Comparing contents"), Some(n as f32 / total as f32));
            }
            if reporter.cancelled() {
                return Vec::new().into_iter();
            }
            let mut by_prefix: HashMap<[u8; 32], Vec<DupFile>> = HashMap::new();
            for f in files {
                if let Some(h) = hash_prefix(&f.path) {
                    by_prefix.entry(h).or_default().push(f);
                }
            }
            let mut out = Vec::new();
            for (_, same_prefix) in by_prefix.into_iter().filter(|(_, v)| v.len() > 1) {
                let same: Vec<Vec<DupFile>> = if size <= 64 * 1024 {
                    vec![same_prefix]
                } else {
                    let mut by_full: HashMap<[u8; 32], Vec<DupFile>> = HashMap::new();
                    for f in same_prefix {
                        if let Some(h) = hash_full(&f.path) {
                            by_full.entry(h).or_default().push(f);
                        }
                    }
                    by_full.into_values().collect()
                };
                out.extend(same.into_iter().filter(|v| v.len() > 1).map(|files| Group { bytes: size, files }));
            }
            out.into_iter()
        })
        .collect();
    groups.sort_by_key(|a| std::cmp::Reverse(a.wasted()));
    groups
}

/// Which copy to keep when selecting automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Newest,
    Oldest,
    ShortestPath,
}

/// Index of the file to keep in a group.
pub fn keeper(group: &Group, rule: Keep) -> usize {
    let it = group.files.iter().enumerate();
    match rule {
        Keep::Newest => it.max_by_key(|(_, f)| f.modified).map(|(i, _)| i).unwrap_or(0),
        Keep::Oldest => it.min_by_key(|(_, f)| f.modified).map(|(i, _)| i).unwrap_or(0),
        Keep::ShortestPath => it.min_by_key(|(_, f)| f.path.as_os_str().len()).map(|(i, _)| i).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_identical_files_and_ignores_different_ones() {
        let dir = crate::core::fsutil::testdir::new("dupes");
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(dir.join("a.bin"), &big).unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/b.bin"), &big).unwrap();
        let mut other = big.clone();
        *other.last_mut().unwrap() ^= 1;
        std::fs::write(dir.join("c.bin"), &other).unwrap();
        std::fs::hard_link(dir.join("a.bin"), dir.join("hard.bin")).unwrap();
        let opts = Options { roots: vec![dir.clone()], min_size: 1, include_hidden: false, match_names_only: false };
        let groups = find(&opts, &[], &crate::core::Silent);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
        assert_eq!(groups[0].wasted(), 200_000);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeper_picks_by_rule() {
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + std::time::Duration::from_secs(10);
        let g = Group {
            bytes: 1,
            files: vec![DupFile { path: "/a/long/path".into(), modified: t1 }, DupFile { path: "/b".into(), modified: t0 }],
        };
        assert_eq!(keeper(&g, Keep::Newest), 0);
        assert_eq!(keeper(&g, Keep::Oldest), 1);
        assert_eq!(keeper(&g, Keep::ShortestPath), 1);
    }

    /// Timing for bench/bench.py, which sets DUSTPAN_BENCH_DIR; not run by `cargo test`.
    #[test]
    #[ignore]
    fn bench_find() {
        let dir = std::env::var_os("DUSTPAN_BENCH_DIR").expect("DUSTPAN_BENCH_DIR");
        let opts = Options { roots: vec![dir.into()], min_size: 1, include_hidden: true, match_names_only: false };
        let t = std::time::Instant::now();
        let groups = find(&opts, &[], &crate::core::Silent);
        let files: usize = groups.iter().map(|g| g.files.len()).sum();
        println!("BENCH {:.4} groups={} files={}", t.elapsed().as_secs_f64(), groups.len(), files);
    }
}
