//! Cross-platform private file and directory primitives.
//!
//! - On Unix: enforces `O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK` on parent directories,
//!   owner matching (`uid == geteuid()`), at most one hard link (`nlink <= 1`; `0` is tolerated
//!   on post-open `fstat` snapshots during concurrent atomic `rename`), `0o700` directory
//!   mode, and `0o600` open-handle file mode before atomic `rename`.
//! - On Windows: applies bounded retry policy on transient atomic-replace sharing errors
//!   (`ERROR_ACCESS_DENIED = 5`, `ERROR_SHARING_VIOLATION = 32`, `ERROR_LOCK_VIOLATION = 33`)
//!   and checks file type / size bounds fail-closed. (Windows DACL ACL hardening is tracked
//!   in `docs/architecture/multi-platform-roadmap.md` for native Windows builds.)

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_NONCE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default retry ceiling for transient atomic-replace failures on Windows.
pub const MAX_REPLACE_RETRIES: u32 = 4;

/// Pure cross-platform ownership & hard-link validator (testable on every OS).
pub fn validate_private_owner(file_uid: u32, current_uid: u32, nlink: u64) -> Result<(), String> {
    if file_uid != current_uid {
        return Err("private path is not owned by the current user".to_string());
    }
    if nlink > 1 {
        return Err("private file must not have multiple hard links".to_string());
    }
    Ok(())
}

/// Pure cross-platform retry predicate for atomic file replacement.
/// On Windows, antivirus/indexer handles can transiently cause `PermissionDenied` or
/// raw OS errors `5` (`ERROR_ACCESS_DENIED`), `32` (`ERROR_SHARING_VIOLATION`),
/// or `33` (`ERROR_LOCK_VIOLATION`) during rename.
pub fn should_retry_atomic_replace(
    kind: ErrorKind,
    raw_os_error: Option<i32>,
    attempt: u32,
    max_attempts: u32,
    is_windows: bool,
) -> bool {
    is_windows
        && attempt < max_attempts
        && (matches!(kind, ErrorKind::PermissionDenied)
            || matches!(raw_os_error, Some(5 | 32 | 33)))
}

/// Generates an unpredictable temporary filename in the same directory as `leaf`.
pub fn temporary_file_name(leaf: &OsStr) -> OsString {
    let nonce = RandomState::new().hash_one((
        std::process::id(),
        TEMP_NONCE_COUNTER.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now(),
    ));
    let mut name = OsString::from(".");
    name.push(leaf);
    name.push(format!(".{nonce:016x}.tmp"));
    name
}

/// Creates `dir` if missing (with `0o700` on Unix) and ensures it is a real, non-symlink
/// private directory (`0o700` on Unix), refusing symlink leaves and symlink deepest ancestors.
pub fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err("private directory path must not be empty".to_string());
    }
    match std::fs::symlink_metadata(dir) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(
                    "private directory must be a real directory (not a symlink)".to_string()
                );
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Check the deepest existing ancestor so missing leaves under a symlink dir fail closed
            // without rejecting OS root symlinks like macOS `/var -> /private/var`.
            for ancestor in dir.ancestors().skip(1) {
                if ancestor.as_os_str().is_empty() {
                    break;
                }
                match std::fs::symlink_metadata(ancestor) {
                    Ok(ameta) => {
                        if ameta.file_type().is_symlink() || !ameta.file_type().is_dir() {
                            return Err(
                                "private directory ancestor must be a real directory (not a symlink)"
                                    .to_string(),
                            );
                        }
                        break;
                    }
                    Err(ae) if ae.kind() == ErrorKind::NotFound => continue,
                    Err(ae) => return Err(format!("private dir ancestor stat failed: {ae}")),
                }
            }
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir).map_err(|e| format!("private dir create failed: {e}"))?;
        }
        Err(e) => return Err(format!("private dir stat failed: {e}")),
    }
    let sym =
        std::fs::symlink_metadata(dir).map_err(|e| format!("private dir stat failed: {e}"))?;
    if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
        return Err("private directory must be a real directory (not a symlink)".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let mut opts = OpenOptions::new();
        opts.read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let dir_f = opts.open(dir).map_err(|e| format!("private dir open failed: {e}"))?;
        let meta = dir_f.metadata().map_err(|e| format!("private dir metadata failed: {e}"))?;
        if !meta.file_type().is_dir() {
            return Err("private directory must be a real directory".to_string());
        }
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid {
            return Err("private directory is not owned by the current user".to_string());
        }
        dir_f
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("private dir chmod failed: {e}"))?;
    }
    Ok(())
}

/// Reads a private regular file bounded to `max_bytes`.
/// Returns `Ok(None)` if the file does not exist.
/// Refuses symlinks, FIFOs/devices, oversized files, hard-linked files, and foreign-owned files.
pub fn read_bounded_private(path: &Path, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    if path.as_os_str().is_empty() {
        return Err("private file path must not be empty".to_string());
    }
    match std::fs::symlink_metadata(path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_file() {
                return Err("refusing to read symlink or non-regular private file".to_string());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("private file stat failed: {e}")),
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("private file open failed: {e}")),
    };
    let meta = f.metadata().map_err(|e| format!("private file metadata failed: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("refusing to read non-regular private file".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        validate_private_owner(meta.uid(), euid, meta.nlink())?;
    }
    let max_u64 = max_bytes as u64;
    if meta.len() > max_u64 {
        return Err("private file exceeds maximum allowed size".to_string());
    }
    let mut bytes = Vec::with_capacity(meta.len().min(max_u64) as usize);
    f.take(max_u64.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("private file read failed: {e}"))?;
    if bytes.len() as u64 > max_u64 {
        return Err("private file grew beyond maximum allowed size".to_string());
    }
    Ok(Some(bytes))
}

/// Atomically writes `bytes` to `path` with private permissions (`0o700` dir, `0o600` file).
/// Enforces `max_bytes`, refuses symlinks/non-regular targets, `sync_all()`s before rename,
/// and applies fd-based `fchmod(0o600)` before replacing the destination.
pub fn write_atomic_private(path: &Path, bytes: &[u8], max_bytes: usize) -> Result<(), String> {
    if bytes.len() > max_bytes {
        return Err("private payload exceeds maximum allowed size".to_string());
    }
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Err("private path has no parent directory".to_string());
    };
    let Some(leaf) = path.file_name() else {
        return Err("private path has no file name".to_string());
    };
    ensure_private_dir(parent)?;
    reject_non_regular_target(path)?;

    let (tmp_path, mut f) = create_unique_temp(parent, leaf)?;
    let write_res = (|| -> Result<(), String> {
        f.write_all(bytes).map_err(|e| format!("private temp write failed: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("private temp chmod failed: {e}"))?;
        }
        f.sync_all().map_err(|e| format!("private temp sync failed: {e}"))?;
        drop(f);
        reject_non_regular_target(path)?;
        rename_with_retry(&tmp_path, path)?;
        sync_parent_dir_best_effort(parent);
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res
}

fn reject_non_regular_target(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            Err("refusing to overwrite symlink or non-regular private file".to_string())
        }
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let euid = unsafe { libc::geteuid() };
                validate_private_owner(meta.uid(), euid, meta.nlink())?;
            }
            #[cfg(not(unix))]
            let _ = meta;
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("private target stat failed: {e}")),
    }
}

fn create_unique_temp(parent: &Path, leaf: &OsStr) -> Result<(std::path::PathBuf, File), String> {
    for _ in 0..8 {
        let candidate = parent.join(temporary_file_name(leaf));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
            opts.custom_flags(libc::O_NOFOLLOW);
        }
        match opts.open(&candidate) {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("private temp open failed: {e}")),
        }
    }
    Err("unable to allocate unique temporary private file".to_string())
}

fn rename_with_retry(src: &Path, dst: &Path) -> Result<(), String> {
    let mut attempt = 0u32;
    loop {
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(e)
                if should_retry_atomic_replace(
                    e.kind(),
                    e.raw_os_error(),
                    attempt,
                    MAX_REPLACE_RETRIES,
                    cfg!(windows),
                ) =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10 * u64::from(attempt)));
            }
            Err(e) => return Err(format!("private rename failed: {e}")),
        }
    }
}

fn sync_parent_dir_best_effort(parent: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(dir_f) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(parent)
        {
            let _ = dir_f.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = parent;
}

/// Removes a regular non-symlink private file, ignoring `NotFound`.
pub fn remove_private_file_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            Err("refusing to remove symlink or non-regular private file".to_string())
        }
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let euid = unsafe { libc::geteuid() };
                validate_private_owner(meta.uid(), euid, meta.nlink())?;
            }
            #[cfg(not(unix))]
            let _ = meta;
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("private file remove failed: {e}")),
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("private file stat failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn pure_owner_and_retry_policies_work() {
        assert!(validate_private_owner(501, 501, 1).is_ok());
        assert!(validate_private_owner(501, 501, 0).is_ok());
        assert!(validate_private_owner(502, 501, 1).is_err());
        assert!(validate_private_owner(501, 501, 2).is_err());

        assert!(should_retry_atomic_replace(ErrorKind::PermissionDenied, None, 0, 4, true));
        assert!(should_retry_atomic_replace(ErrorKind::Other, Some(32), 0, 4, true));
        assert!(should_retry_atomic_replace(ErrorKind::Other, Some(33), 1, 4, true));
        assert!(!should_retry_atomic_replace(ErrorKind::Other, Some(32), 4, 4, true));
        assert!(!should_retry_atomic_replace(ErrorKind::PermissionDenied, Some(5), 0, 4, false));
        assert!(!should_retry_atomic_replace(ErrorKind::NotFound, None, 0, 4, true));

        let a = temporary_file_name(OsStr::new("notes.json"));
        let b = temporary_file_name(OsStr::new("notes.json"));
        assert_ne!(a, b);
    }

    #[cfg(unix)]
    #[test]
    fn private_fs_enforces_modes_size_symlink_hardlink_and_atomicity() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let base = std::env::temp_dir().join(format!(
            "matedive-private-fs-{}-{}",
            std::process::id(),
            TEMP_NONCE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let dir = base.join("sub");
        let file = dir.join("secret.json");

        assert_eq!(read_bounded_private(&file, 1024).unwrap(), None);
        write_atomic_private(&file, br#"{"ok":true}"#, 1024).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            read_bounded_private(&file, 1024).unwrap().as_deref(),
            Some(&br#"{"ok":true}"#[..])
        );

        // Oversized write & read fail closed.
        assert!(write_atomic_private(&file, &[b'x'; 20], 10).is_err());
        assert!(read_bounded_private(&file, 4).is_err());

        // Symlink file refused on read, write, and remove.
        let sym = dir.join("sym.json");
        symlink(&file, &sym).unwrap();
        assert!(read_bounded_private(&sym, 1024).is_err());
        assert!(write_atomic_private(&sym, b"bad", 1024).is_err());
        assert!(remove_private_file_if_exists(&sym).is_err());

        // Symlink parent directory & missing leaf under symlink ancestor refused.
        let sym_dir = base.join("symdir");
        symlink(&dir, &sym_dir).unwrap();
        assert!(ensure_private_dir(&sym_dir).is_err());
        assert!(write_atomic_private(&sym_dir.join("x.json"), b"bad", 1024).is_err());
        assert!(ensure_private_dir(&sym_dir.join("new_sub")).is_err());
        assert!(write_atomic_private(&sym_dir.join("new_sub/x.json"), b"bad", 1024).is_err());

        // Dangling symlink directory refused explicitly.
        let dangling = base.join("dangling");
        symlink(base.join("nonexistent"), &dangling).unwrap();
        assert!(ensure_private_dir(&dangling).is_err());

        // Hardlink (nlink == 2) refused on read, overwrite, and remove.
        let hard = dir.join("hard.json");
        std::fs::hard_link(&file, &hard).unwrap();
        assert!(read_bounded_private(&file, 1024).is_err());
        assert!(write_atomic_private(&file, b"bad", 1024).is_err());
        assert!(remove_private_file_if_exists(&file).is_err());
        std::fs::remove_file(&hard).unwrap();

        // max_bytes == 0 accepts empty file and rejects non-empty.
        let empty = dir.join("empty.bin");
        write_atomic_private(&empty, b"", 0).unwrap();
        assert_eq!(read_bounded_private(&empty, 0).unwrap().as_deref(), Some(&[][..]));
        assert!(read_bounded_private(&file, 0).is_err());

        // Concurrent writers leave valid complete payloads.
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let p = dir.join("concurrent.json");
                std::thread::spawn(move || {
                    for j in 0..8 {
                        let body = format!("{{\"w\":{i},\"j\":{j}}}");
                        write_atomic_private(&p, body.as_bytes(), 1024).unwrap();
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().unwrap();
        }
        let final_bytes =
            read_bounded_private(&dir.join("concurrent.json"), 1024).unwrap().unwrap();
        let final_str = String::from_utf8(final_bytes).unwrap();
        assert!(final_str.starts_with("{\"w\":") && final_str.ends_with('}'));

        remove_private_file_if_exists(&file).unwrap();
        assert_eq!(read_bounded_private(&file, 1024).unwrap(), None);

        let _ = std::fs::remove_dir_all(&base);
    }
}
