//! File operations with no portable form.
use std::io;
#[cfg(unix)]
use std::{ffi::CStr, os::fd::RawFd};

/// Append one known_hosts record, without rewriting or following a symlink.
pub fn append_ssh_key(path: &std::path::Path, record: &str, make_parent: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::{Read, Seek, SeekFrom, Write};
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        if make_parent && let Some(parent) = path.parent() {
            match std::fs::DirBuilder::new().mode(0o700).create(parent) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let mut tail = *b"\n";
        if meta.len() != 0 {
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut tail)?;
        }
        let newline = if tail == *b"\n" { "" } else { "\n" };
        file.write_all(format!("{newline}{record}\n").as_bytes())
    }
    #[cfg(not(unix))]
    {
        let _ = (path, record, make_parent);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "SSH is unavailable",
        ))
    }
}

/// Rename `from` to `to`, both names in the open directory `dir`, in one step and only if
/// `to` does not exist. `EEXIST` when it does.
///
/// Linux has `renameat2(RENAME_NOREPLACE)` and macOS `renameatx_np(RENAME_EXCL)`. Where
/// neither exists, or the filesystem does not support the flag, the error satisfies
/// [`no_replace_unsupported`] and the caller links and unlinks instead.
#[cfg(unix)]
pub fn rename_no_replace(dir: RawFd, from: &CStr, to: &CStr) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let result = {
        const RENAME_NOREPLACE: libc::c_uint = 1;
        unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                dir,
                from.as_ptr(),
                dir,
                to.as_ptr(),
                RENAME_NOREPLACE,
            )
        }
    };
    #[cfg(target_os = "macos")]
    let result = libc::c_long::from(unsafe {
        libc::renameatx_np(dir, from.as_ptr(), dir, to.as_ptr(), libc::RENAME_EXCL)
    });
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let result = {
        let _ = (dir, from, to);
        return Err(io::Error::from_raw_os_error(libc::ENOSYS));
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether an error from [`rename_no_replace`] means the system, an old kernel or the
/// filesystem does not know the operation, as opposed to the rename having failed.
#[cfg(unix)]
pub fn no_replace_unsupported(error: &io::Error) -> bool {
    // ENOTSUP and EOPNOTSUPP are one number on Linux and two on macOS.
    error.raw_os_error().is_some_and(|code| {
        [libc::EINVAL, libc::ENOSYS, libc::EOPNOTSUPP, libc::ENOTSUP].contains(&code)
    })
}

/// Verify the download probe's Unix file mode. The Windows probe refuses before this call.
pub fn verify_download_mode(path: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        anyhow::ensure!(mode & 0o111 == 0, "saved with an executable bit: {mode:o}");
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = path;
        super::downloads::available()
    }
}

/// Make the probe's symlink fixture only where the POSIX download store is supported.
pub fn download_probe_symlink(
    original: &std::path::Path,
    link: &std::path::Path,
) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(original, link)
    }
    #[cfg(windows)]
    {
        let _ = (original, link);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Downloads are not available on Windows yet",
        ))
    }
}

/// Creates an exclusively owned, owner-only (`0700`) temporary staging directory for remote
/// quick-preview downloads.
///
/// When `parent_override` is `None`, prefers `$XDG_RUNTIME_DIR` only if it is a real, non-symlink
/// directory owned by the current user with no group/other permissions, otherwise creates a
/// random exclusive directory directly inside the canonical system temp directory (never adopting
/// a shared predictable subdirectory).
pub fn create_private_staging_dir(
    parent_override: Option<&std::path::Path>,
) -> io::Result<tempfile::TempDir> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let euid = unsafe { libc::geteuid() };
        let parent = match parent_override {
            Some(dir) => {
                let canonical = std::fs::canonicalize(dir)?;
                let meta = std::fs::symlink_metadata(&canonical)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "staging parent is not a real directory",
                    ));
                }
                canonical
            }
            None => {
                let xdg = std::env::var_os("XDG_RUNTIME_DIR")
                    .map(std::path::PathBuf::from)
                    .filter(|p| {
                        p.is_absolute()
                            && std::fs::symlink_metadata(p).is_ok_and(|meta| {
                                !meta.file_type().is_symlink()
                                    && meta.is_dir()
                                    && meta.uid() == euid
                                    && (meta.permissions().mode() & 0o077) == 0
                            })
                    });
                match xdg {
                    Some(dir) => dir,
                    None => std::fs::canonicalize(std::env::temp_dir())?,
                }
            }
        };
        let dir = tempfile::Builder::new()
            .prefix("rex-rune-qp-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(&parent)?;
        let meta = std::fs::symlink_metadata(dir.path())?;
        if meta.file_type().is_symlink()
            || !meta.is_dir()
            || meta.uid() != euid
            || (meta.permissions().mode() & 0o077) != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "staging directory failed ownership or permission verification",
            ));
        }
        Ok(dir)
    }
    #[cfg(not(unix))]
    {
        let _ = parent_override;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Private quick-preview staging directories are not available on this platform yet",
        ))
    }
}

// These tests use Unix directory descriptors.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{ffi::CString, os::fd::AsRawFd};

    #[test]
    fn a_rename_never_replaces_and_says_when_it_cannot_be_done() {
        let temp = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(temp.path()).unwrap();
        let name = |name: &str| CString::new(name).unwrap();
        std::fs::write(temp.path().join("a"), b"a").unwrap();
        std::fs::write(temp.path().join("b"), b"b").unwrap();
        match rename_no_replace(dir.as_raw_fd(), &name("a"), &name("b")) {
            Err(error) if no_replace_unsupported(&error) => {
                // Linux and macOS have the call, on every filesystem tests run on.
                if cfg!(any(target_os = "linux", target_os = "macos")) {
                    panic!("{error}");
                }
                return;
            }
            Err(error) => assert_eq!(error.raw_os_error(), Some(libc::EEXIST)),
            Ok(()) => panic!("replaced an existing file"),
        }
        assert_eq!(std::fs::read(temp.path().join("b")).unwrap(), b"b");
        rename_no_replace(dir.as_raw_fd(), &name("a"), &name("c")).unwrap();
        assert!(!temp.path().join("a").exists());
        assert_eq!(std::fs::read(temp.path().join("c")).unwrap(), b"a");
    }

    #[test]
    fn private_staging_dir_is_exclusive_owner_only_and_removed_on_drop() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let parent = tempfile::tempdir().unwrap();
        let staged = create_private_staging_dir(Some(parent.path())).unwrap();
        let path = staged.path().to_path_buf();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_dir() && !meta.file_type().is_symlink());
        assert_eq!(meta.uid(), unsafe { libc::geteuid() });
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        drop(staged);
        assert!(!path.exists());
    }
}
