//! Filesystem access.
//!
//! All reading of directories goes through this module so that later steps
//! (archives, SSH/FTP) can plug in other sources behind the same functions.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One line in a panel: a file or a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Lists a directory: directories first, then files, each sorted by name
/// (case-insensitive). The ".." entry is not included; the panel adds it.
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let path = item.path();
        // `metadata` follows symlinks, so a link to a directory acts like one.
        let meta = std::fs::metadata(&path).or_else(|_| item.metadata());
        let (is_dir, size, modified) = match meta {
            Ok(m) => (m.is_dir(), m.len(), m.modified().ok()),
            Err(_) => (false, 0, None),
        };
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
            size,
            modified,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Formats a byte count the way Norton Commander did: plain numbers up to
/// a point, then K/M/G.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["K", "M", "G", "T"];
    if bytes < 1_000_000 {
        return bytes.to_string();
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 10_000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{:.0}{}", value, UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_come_first_then_sorted_by_name() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("b.txt"), "x").unwrap();
        std::fs::write(tmp.path().join("A.txt"), "x").unwrap();
        std::fs::create_dir(tmp.path().join("zdir")).unwrap();
        std::fs::create_dir(tmp.path().join("Adir")).unwrap();

        let names: Vec<_> = read_dir(tmp.path())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Adir", "zdir", "A.txt", "b.txt"]);
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(512), "512");
        assert_eq!(human_size(999_999), "999999");
        assert_eq!(human_size(5 * 1024 * 1024), "5120K");
        assert_eq!(human_size(50 * 1024 * 1024), "50M");
    }
}
