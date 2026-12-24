//! Disk analyzer: space per file type, the largest files and the largest folders.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::Reporter;
use super::fsutil::{disk_bytes, is_excluded};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Pictures,
    Music,
    Videos,
    Documents,
    Archives,
    DiskImages,
    Code,
    Email,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Pictures => tr!("Pictures"),
            Category::Music => tr!("Music"),
            Category::Videos => tr!("Videos"),
            Category::Documents => tr!("Documents"),
            Category::Archives => tr!("Archives"),
            Category::DiskImages => tr!("Disk images"),
            Category::Code => tr!("Code"),
            Category::Email => tr!("Email"),
            Category::Other => tr!("Other"),
        }
    }

    pub fn of(path: &Path) -> Category {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff" | "svg" | "raw" | "cr2" | "nef"
            | "arw" | "dng" | "xcf" | "psd" => Category::Pictures,
            "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wav" | "wma" | "aiff" | "alac" => Category::Music,
            "mp4" | "mkv" | "webm" | "avi" | "mov" | "wmv" | "m4v" | "mpg" | "mpeg" | "flv" | "ts" | "3gp" => Category::Videos,
            "pdf" | "doc" | "docx" | "odt" | "ods" | "odp" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "epub" | "csv"
            | "tex" => Category::Documents,
            "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "rpm" | "deb" | "apk" | "jar" | "whl" | "crate" => {
                Category::Archives
            }
            "iso" | "img" | "qcow2" | "vmdk" | "vdi" | "vhd" | "vhdx" | "raw.xz" | "appimage" | "ova" => Category::DiskImages,
            "rs" | "py" | "js" | "ts2" | "java" | "kt" | "c" | "h" | "cpp" | "hpp" | "go" | "dart" | "swift" | "rb" | "php" | "sh"
            | "json" | "yaml" | "yml" | "toml" | "html" | "css" => Category::Code,
            "eml" | "mbox" | "msg" | "pst" => Category::Email,
            _ => Category::Other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileItem {
    pub path: PathBuf,
    pub bytes: u64,
    pub category: Category,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub root: PathBuf,
    pub total: u64,
    pub files: u64,
    pub by_category: Vec<(Category, u64, u64)>,
    /// Largest files, biggest first.
    pub largest: Vec<FileItem>,
    /// Direct children of the root with their total size, biggest first.
    pub folders: Vec<(PathBuf, u64)>,
}

/// Walks `root` (one filesystem, no symlinks) and summarises it.
pub fn analyze(root: &Path, keep_largest: usize, include_hidden: bool, exclusions: &[PathBuf], reporter: &dyn Reporter) -> Analysis {
    let mut cats: HashMap<Category, (u64, u64)> = HashMap::new();
    let mut folders: HashMap<PathBuf, u64> = HashMap::new();
    let mut largest: Vec<FileItem> = Vec::new();
    let mut min_kept = 0u64;
    let mut total = 0u64;
    let mut files = 0u64;
    let walker = WalkDir::new(root).follow_links(false).same_file_system(true).into_iter();
    let walker = walker.filter_entry(|e| {
        if is_excluded(e.path(), exclusions) {
            return false;
        }
        include_hidden || e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')
    });
    for entry in walker.flatten() {
        if reporter.cancelled() {
            break;
        }
        let Ok(m) = entry.metadata() else { continue };
        if m.is_dir() {
            continue;
        }
        let bytes = disk_bytes(&m);
        total += bytes;
        files += 1;
        if files.is_multiple_of(5000) {
            reporter.report(&tr!("{0} files, {1}", files, super::fsutil::human(total)), None);
        }
        let category = Category::of(entry.path());
        let c = cats.entry(category).or_default();
        c.0 += bytes;
        c.1 += 1;
        if let Ok(rel) = entry.path().strip_prefix(root)
            && let Some(first) = rel.components().next()
        {
            *folders.entry(root.join(first)).or_default() += bytes;
        }
        if largest.len() < keep_largest || bytes > min_kept {
            largest.push(FileItem { path: entry.path().to_path_buf(), bytes, category, modified: m.modified().ok() });
            if largest.len() > keep_largest * 2 {
                largest.sort_by_key(|a| std::cmp::Reverse(a.bytes));
                largest.truncate(keep_largest);
                min_kept = largest.last().map(|f| f.bytes).unwrap_or(0);
            }
        }
    }
    largest.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    largest.truncate(keep_largest);
    let mut by_category: Vec<(Category, u64, u64)> = cats.into_iter().map(|(c, (b, n))| (c, b, n)).collect();
    by_category.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut folders: Vec<(PathBuf, u64)> = folders.into_iter().collect();
    folders.sort_by_key(|a| std::cmp::Reverse(a.1));
    Analysis { root: root.to_path_buf(), total, files, by_category, largest, folders }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_follow_extensions() {
        assert_eq!(Category::of(Path::new("a/B.JPG")), Category::Pictures);
        assert_eq!(Category::of(Path::new("film.mkv")), Category::Videos);
        assert_eq!(Category::of(Path::new("noext")), Category::Other);
    }

    #[test]
    fn keeps_the_largest_files() {
        let dir = crate::core::fsutil::testdir::new("disk");
        for i in 1..=5u64 {
            std::fs::write(dir.join(format!("f{i}.txt")), vec![0u8; (i * 8192) as usize]).unwrap();
        }
        let a = analyze(&dir, 2, false, &[], &crate::core::Silent);
        assert_eq!(a.files, 5);
        assert_eq!(a.largest.len(), 2);
        assert!(a.largest[0].path.ends_with("f5.txt"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Timing for bench/bench.py, which sets DUSTPAN_BENCH_DIR; not run by `cargo test`.
    #[test]
    #[ignore]
    fn bench_analyze() {
        let dir = std::env::var_os("DUSTPAN_BENCH_DIR").expect("DUSTPAN_BENCH_DIR");
        let t = std::time::Instant::now();
        let a = analyze(std::path::Path::new(&dir), 100, true, &[], &crate::core::Silent);
        println!("BENCH {:.4} files={} bytes={}", t.elapsed().as_secs_f64(), a.files, a.total);
    }
}
