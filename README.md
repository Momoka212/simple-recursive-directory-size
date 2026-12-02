# simple-recursive-directory-size

Walk a directory tree and report the total byte count and file count of its
regular files, without following symbolic links.

```rust
use simple_recursive_directory_size::{dir_size, total_bytes, file_count};

fn main() -> std::io::Result<()> {
    let report = dir_size("./some/dir")?;
    println!(
        "{} files, {} bytes, {} dirs, {} symlinks",
        report.file_count, report.total_bytes, report.dir_count, report.symlink_count
    );

    let bytes = total_bytes("./some/dir")?;
    let files = file_count("./some/dir")?;
    println!("{files} files totalling {bytes} bytes");
    Ok(())
}
```

The crate exports one struct and three functions:

- `DirSize { total_bytes: u64, file_count: u64, dir_count: u64, symlink_count: u64 }`
- `dir_size(path) -> io::Result<DirSize>`
- `total_bytes(path) -> io::Result<u64>`
- `file_count(path) -> io::Result<u64>`

## Why

The problem this solves is narrow: given a directory, how big is it? The
usual answer is `du -sh`, but that shells out, parses human-readable output,
and follows whatever link policy the platform's `du` happens to use. This
crate gives a plain `u64` and a plain count, with a link policy you can reason
about.

The trade-off is that **symbolic links are never followed during the walk**.
A symlink to a directory is counted in `symlink_count` and not descended into;
a symlink to a file is counted as a symlink and its target's bytes are not
added (the target will be counted separately if it lives inside the tree).
This makes cycle handling trivial — since no link is ever traversed, a cycle
cannot be entered — at the cost of not reporting the size of an external tree
reachable only through a link. If you need that, call `dir_size` on the link
target directly.

## The awkward edge

The root argument is resolved with `fs::metadata`, which *does* follow a
symlink at the top level. So `dir_size("link-to-dir")` walks the target. Every
link encountered *inside* the walk is not followed. This asymmetry is
deliberate: the root is a caller-supplied starting point, and refusing to
resolve it would make the common `dir_size(some_symlinked_path)` case
surprising. Errors reading individual entries (permissions, races) are
skipped so a partial answer is still returned; only an unreadable root is an
error, and a non-directory root yields `InvalidInput`.

## Testing

```
cargo test --verbose
```

Tests cover empty directories, nesting, zero-length files, non-directory
roots, missing roots, symlinks to files and directories, and a
self-referential symlink cycle.
