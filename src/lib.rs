//! Recursive directory size calculator.
//!
//! Walks a directory tree and reports the total number of bytes and the
//! number of regular files found. Symlink cycles are detected and skipped.
//!
//! The walker is deliberately single-threaded and uses only the standard
//! library. It does not follow symbolic links to directories, because doing
//! so makes cycle detection dependent on device/inode bookkeeping that is
//! awkward to get right portably. Instead, a symlink is counted as a file
//! (its own metadata length is *not* added) and never recursed into. This is
//! a documented, tested choice: `total_bytes` reflects the byte length of
//! regular files only.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Result of walking a directory tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirSize {
    /// Sum of `metadata.len()` over every regular file encountered.
    pub total_bytes: u64,
    /// Number of regular files encountered.
    pub file_count: u64,
    /// Number of directories visited (including the root).
    pub dir_count: u64,
    /// Number of symlinks encountered and not followed.
    pub symlink_count: u64,
}

/// Walk `root` and return aggregate counts.
///
/// Errors reading individual entries are skipped rather than aborting the
/// whole walk: a permission error deep in a tree should not prevent the
/// caller from getting a partial answer. Only an error reading `root` itself
/// is returned.
///
/// Symlinks are never followed. A symlink to a directory is counted as a
/// symlink but not descended into, which is what makes cycle handling
/// trivial: we never traverse a link, so we can never loop.
///
pub fn dir_size<P: AsRef<Path>>(root: P) -> io::Result<DirSize> {
    let root = root.as_ref();

    // Confirm the root is reachable. `metadata` follows symlinks, so a
    // symlink root resolves to its target; if the target is a directory we
    // walk it. This is the one place we do follow a link, and it is safe
    // because we only do it once at the top.
    let root_meta = fs::metadata(root)?;
    if !root_meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "dir_size expects a directory",
        ));
    }

    let mut acc = DirSize::default();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        // Canonicalize so that two spellings of the same directory do not
        // both get walked. This is the second guard against cycles; the
        // first is that we never follow symlinks during the walk.
        let canonical = match fs::canonicalize(&dir) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if !visited.insert(canonical) {
            continue;
        }

        acc.dir_count += 1;

        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            let path = entry.path();

            // `symlink_metadata` does not follow the link, which is exactly
            // what we need to distinguish a link from its target.
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };

            let ft = meta.file_type();
            if ft.is_symlink() {
                acc.symlink_count += 1;
            } else if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                acc.total_bytes += meta.len();
                acc.file_count += 1;
            }
            // Other file types (fifo, socket, device) are ignored.
        }
    }

    Ok(acc)
}

/// Convenience wrapper returning only the byte total.
pub fn total_bytes<P: AsRef<Path>>(root: P) -> io::Result<u64> {
    Ok(dir_size(root)?.total_bytes)
}

/// Convenience wrapper returning only the file count.
pub fn file_count<P: AsRef<Path>>(root: P) -> io::Result<u64> {
    Ok(dir_size(root)?.file_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::PathBuf;

    /// A unique scratch directory under the system temp dir. We avoid
    /// external crates, so we roll a small counter-based name.
    fn scratch(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        let pid = std::process::id();
        p.push(format!("srd_size_test_{}_{}", pid, name));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn write_file(path: &Path, bytes: usize) {
        let mut f = File::create(path).unwrap();
        f.write_all(&vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn empty_directory_has_zero_counts() {
        let root = scratch("empty");
        let got = dir_size(&root).unwrap();
        assert_eq!(got.total_bytes, 0);
        assert_eq!(got.file_count, 0);
        assert_eq!(got.dir_count, 1);
        assert_eq!(got.symlink_count, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn counts_files_and_bytes_in_one_directory() {
        let root = scratch("flat");
        write_file(&root.join("a.txt"), 10);
        write_file(&root.join("b.txt"), 25);
        let got = dir_size(&root).unwrap();
        assert_eq!(got.total_bytes, 35);
        assert_eq!(got.file_count, 2);
        assert_eq!(got.dir_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recurses_into_nested_directories() {
        let root = scratch("nested");
        let sub = root.join("sub");
        let subsub = sub.join("deeper");
        fs::create_dir_all(&subsub).unwrap();
        write_file(&root.join("top"), 1);
        write_file(&sub.join("mid"), 2);
        write_file(&subsub.join("leaf"), 3);
        let got = dir_size(&root).unwrap();
        assert_eq!(got.total_bytes, 6);
        assert_eq!(got.file_count, 3);
        assert_eq!(got.dir_count, 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn convenience_wrappers_agree_with_full_walk() {
        let root = scratch("wrap");
        write_file(&root.join("a"), 7);
        write_file(&root.join("b"), 8);
        assert_eq!(total_bytes(&root).unwrap(), 15);
        assert_eq!(file_count(&root).unwrap(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn non_directory_root_is_an_error() {
        let root = scratch("notdir");
        let file = root.join("plain");
        write_file(&file, 4);
        let err = dir_size(&file).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_root_is_an_error() {
        let mut p = std::env::temp_dir();
        p.push("srd_size_test_definitely_missing_path");
        let _ = fs::remove_dir_all(&p);
        assert!(dir_size(&p).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_directory_is_counted_but_not_followed() {
        use std::os::unix::fs::symlink;
        let root = scratch("symdir");
        let real = root.join("real");
        fs::create_dir_all(&real).unwrap();
        write_file(&real.join("inside"), 5);
        // Link name points at the real subdirectory.
        symlink(&real, root.join("link")).unwrap();

        let got = dir_size(&root).unwrap();
        // The file inside `real` is counted once; the link is counted as a
        // link and never descended into, so it does not double-count.
        assert_eq!(got.total_bytes, 5);
        assert_eq!(got.file_count, 1);
        assert_eq!(got.symlink_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn self_referential_symlink_cycle_terminates() {
        use std::os::unix::fs::symlink;
        let root = scratch("cycle");
        let a = root.join("a");
        fs::create_dir_all(&a).unwrap();
        write_file(&a.join("f"), 3);
        // `a/loop -> a` is a classic cycle. Because we never follow
        // symlinks during the walk, this terminates immediately.
        symlink(&a, a.join("loop")).unwrap();

        let got = dir_size(&root).unwrap();
        assert_eq!(got.total_bytes, 3);
        assert_eq!(got.file_count, 1);
        assert_eq!(got.symlink_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_file_is_not_counted_as_file() {
        use std::os::unix::fs::symlink;
        let root = scratch("symfile");
        let target = root.join("target");
        write_file(&target, 11);
        symlink(&target, root.join("alias")).unwrap();

        let got = dir_size(&root).unwrap();
        // Only the real file contributes bytes; the alias is a symlink.
        assert_eq!(got.total_bytes, 11);
        assert_eq!(got.file_count, 1);
        assert_eq!(got.symlink_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zero_length_files_are_counted() {
        let root = scratch("zero");
        write_file(&root.join("empty1"), 0);
        write_file(&root.join("empty2"), 0);
        let got = dir_size(&root).unwrap();
        assert_eq!(got.total_bytes, 0);
        assert_eq!(got.file_count, 2);
        let _ = fs::remove_dir_all(&root);
    }
}
