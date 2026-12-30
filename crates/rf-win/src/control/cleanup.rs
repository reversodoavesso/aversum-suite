//! Disk cleanup helpers (`cleanmgr.exe` parity): temp files, Recycle Bin, and thumbnail cache size.

use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::{
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO,
    SHQueryRecycleBinW,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanupScan {
    pub temp_bytes: u64,
    pub temp_files: u64,
    pub recycle_bytes: u64,
    pub recycle_items: u64,
    pub thumb_bytes: u64,
}

/// Sums regular file sizes and counts inside `dir` without following symlinks.
pub fn scan_dir(dir: &Path) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    bytes = bytes.saturating_add(meta.len());
                    files = files.saturating_add(1);
                }
            }
        }
    }
    (bytes, files)
}

/// Removes files and empty subdirectories inside `dir`, keeping `dir` itself and skipping locked items.
/// Returns `(freed_bytes, removed_files)`.
pub fn clean_dir(dir: &Path) -> (u64, u64) {
    let mut freed = 0u64;
    let mut removed = 0u64;
    let mut dirs_to_remove: Vec<PathBuf> = Vec::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                dirs_to_remove.push(path.clone());
                stack.push(path);
            } else if ft.is_file() {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&path).is_ok() {
                    freed = freed.saturating_add(len);
                    removed = removed.saturating_add(1);
                }
            }
        }
    }

    // Remove subdirectories deepest-first; non-empty (locked) ones simply stay.
    for sub in dirs_to_remove.into_iter().rev() {
        let _ = fs::remove_dir(sub);
    }
    (freed, removed)
}

fn thumbcache_bytes() -> u64 {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return 0 };
    let explorer = PathBuf::from(local).join("Microsoft").join("Windows").join("Explorer");
    let Ok(entries) = fs::read_dir(explorer) else { return 0 };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if lower.starts_with("thumbcache_") && lower.ends_with(".db") {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn recycle_bin_stats() -> (u64, u64) {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // SAFETY: `info.cbSize` is initialized and points to a valid SHQUERYRBINFO struct.
    let hr = unsafe { SHQueryRecycleBinW(None, &mut info) };
    if hr.is_ok() {
        (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64)
    } else {
        (0, 0)
    }
}

pub fn scan() -> CleanupScan {
    let (temp_bytes, temp_files) = scan_dir(&std::env::temp_dir());
    let (recycle_bytes, recycle_items) = recycle_bin_stats();
    let thumb_bytes = thumbcache_bytes();
    CleanupScan { temp_bytes, temp_files, recycle_bytes, recycle_items, thumb_bytes }
}

pub fn clean_temp() -> (u64, u64) {
    clean_dir(&std::env::temp_dir())
}

pub fn empty_recycle_bin() -> Result<(), String> {
    let (_, items) = recycle_bin_stats();
    if items == 0 {
        return Ok(());
    }
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    // SAFETY: empties the user's Recycle Bin across all drives with no confirmation/UI/sound.
    let hr = unsafe { SHEmptyRecycleBinW(None, None, flags) };
    if hr.is_ok() {
        Ok(())
    } else {
        Err(format!("SHEmptyRecycleBinW failed ({hr:?})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_clean_temp_scratch_dir() {
        let root = std::env::temp_dir().join(format!("aversum-cleanup-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("a.bin"), vec![1u8; 128]).unwrap();
        fs::write(nested.join("b.bin"), vec![2u8; 256]).unwrap();

        assert_eq!(scan_dir(&root), (384, 2));
        assert_eq!(clean_dir(&root), (384, 2));
        assert!(root.exists(), "root directory must be preserved");
        assert_eq!(scan_dir(&root), (0, 0));
        assert!(!nested.exists(), "empty subdirectory should be removed");

        let _ = fs::remove_dir_all(&root);
    }
}
