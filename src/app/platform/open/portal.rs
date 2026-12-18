//! Desktop portal for terminal links. Files go by descriptor only.
use anyhow::{Context, Result, ensure};
use rex_rune::links::{AppUri, Target};
use std::{
    fs::File,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::Path,
    time::{Duration, Instant},
};

fn check_deadline(deadline: Instant) -> Result<()> {
    ensure!(Instant::now() < deadline, "The link request expired.");
    Ok(())
}

#[cfg(test)]
pub fn prepare(path: &Path, reveal: bool) -> Result<(File, bool)> {
    prepare_until(path, reveal, Instant::now() + PREPARE_LIMIT)
}

/// Run off the UI thread after confirmation. Inspect a path descriptor first:
/// even opening a device for reading can have side effects. No component may
/// be a symlink, including a procfs magic link.
fn prepare_until(path: &Path, reveal: bool, deadline: Instant) -> Result<(File, bool)> {
    check_deadline(deadline)?;
    ensure!(path.is_absolute(), "Expected an absolute local path.");
    let file = open_beneath_no_symlinks(path).map_err(|e| match e.raw_os_error() {
        Some(libc::ELOOP) => anyhow::anyhow!("Symbolic links are blocked."),
        Some(libc::ENOSYS) => anyhow::anyhow!("This system does not support secure file links."),
        _ => e.into(),
    })?;
    check_deadline(deadline)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() || meta.is_dir(),
        "Only regular files and folders are supported."
    );
    ensure!(!system_interface(&file)?, "System interfaces are blocked.");
    // Reopen the pinned inode for the portal, never the untrusted name.
    check_deadline(deadline)?;
    let pinned = format!("/proc/self/fd/{}", file.as_raw_fd());
    let reader = File::open(&pinned)?;
    Ok((reader, reveal || reveal_only(path, &meta)))
}

/// `openat2(O_PATH, RESOLVE_NO_SYMLINKS)`: a descriptor that names the inode without
/// opening it, refused when any component is a symlink or a procfs magic link.
fn open_beneath_no_symlinks(path: &Path) -> std::io::Result<File> {
    use std::os::{
        fd::{FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    };
    // `struct open_how` from linux/openat2.h. libc's is non-exhaustive.
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let how = OpenHow {
        flags: (libc::O_PATH | libc::O_CLOEXEC) as u64,
        mode: 0,
        resolve: libc::RESOLVE_NO_SYMLINKS,
    };
    // SAFETY: `name` is NUL-terminated and `how` is a live `open_how` of the size passed.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            name.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the kernel returned a new descriptor that nothing else owns.
    Ok(File::from(unsafe {
        OwnedFd::from_raw_fd(fd as libc::c_int)
    }))
}

/// Whether the descriptor is on procfs, sysfs or another kernel interface.
#[allow(clippy::unnecessary_cast)]
fn system_interface(file: &File) -> std::io::Result<bool> {
    // SAFETY: `statfs` is plain data, and the kernel fills it for a live descriptor.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatfs(file.as_raw_fd(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // The constants' and the field's types differ between targets.
    let kind = stat.f_type as i64;
    Ok([
        libc::PROC_SUPER_MAGIC as i64,
        libc::SYSFS_MAGIC as i64,
        libc::DEBUGFS_MAGIC as i64,
        libc::TRACEFS_MAGIC as i64,
        libc::CGROUP_SUPER_MAGIC as i64,
        libc::CGROUP2_SUPER_MAGIC as i64,
        libc::SECURITYFS_MAGIC as i64,
        libc::BPF_FS_MAGIC as i64,
    ]
    .contains(&kind))
}

/// Suffixes the desktop may run or install rather than show, whatever the execute bits.
const LAUNCHERS: [&str; 26] = [
    ".desktop",
    ".kdelnk",
    ".directory",
    ".appimage",
    ".flatpakref",
    ".flatpakrepo",
    ".deb",
    ".rpm",
    ".snap",
    ".run",
    ".bin",
    ".jar",
    ".sh",
    ".bash",
    ".zsh",
    ".fish",
    ".csh",
    ".ksh",
    ".py",
    ".pl",
    ".rb",
    ".exe",
    ".msi",
    ".bat",
    ".cmd",
    ".ps1",
];

fn reveal_only(path: &Path, meta: &std::fs::Metadata) -> bool {
    let launcher = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|name| LAUNCHERS.iter().any(|suffix| name.ends_with(suffix)));
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0 || launcher)
}

fn validate_handoff(path: &Path, file: &File, reveal: bool) -> Result<bool> {
    let meta = file.metadata()?;
    ensure!(
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))? == path,
        "The file moved. Click the link again."
    );
    Ok(reveal || reveal_only(path, &meta))
}

// Allow mounted paths after the explicit warning. A filesystem can stall in
// the kernel, so only the waiting task may dispatch to the desktop. Keep the
// worker counted until it really exits, even when its result is abandoned.
const PREPARE_LIMIT: Duration = Duration::from_secs(10);
const CHOOSER_LIMIT: Duration = Duration::from_secs(120);

async fn before_dispatch<T>(deadline: Instant, work: impl Future<Output = Result<T>>) -> Result<T> {
    let prepared = tokio::time::timeout_at(deadline.into(), work)
        .await
        .context("The link request expired.")??;
    // A ready future can win even when the timer has elapsed.
    check_deadline(deadline)?;
    Ok(prepared)
}

#[cfg_attr(test, allow(dead_code))]
pub fn request(target: Target, reveal: bool, confirmed: Instant) -> Result<()> {
    static SLOTS: super::UrlOpenerSlots = super::UrlOpenerSlots::new();
    let slot = SLOTS.reserve().context("Too many pending link requests.")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(portal(target, reveal, confirmed, slot));
    // Dropping a runtime normally waits for blocking filesystem work.
    runtime.shutdown_background();
    result
}

enum Prepared {
    File(File, bool),
    App(AppUri),
}

async fn portal(
    target: Target,
    reveal: bool,
    confirmed: Instant,
    slot: super::UrlOpenerSlot<'static>,
) -> Result<()> {
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use tokio::time::timeout;
    use zbus::{Connection, Fd, OwnedObjectPath, OwnedVariant, Proxy, Variant};
    const SERVICE: &str = "org.freedesktop.portal.Desktop";
    const DESKTOP: &str = "/org/freedesktop/portal/desktop";
    const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";
    let deadline = confirmed + PREPARE_LIMIT;
    let token = rex_rune::connection::relay::token().replace('-', "_");
    let setup = async {
        let conn = Connection::session()
            .await
            .context("Cannot reach the desktop session.")?;
        // Pin both proxies to the service that answered the version check.
        let version = conn
            .call_method(
                Some(SERVICE),
                DESKTOP,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(OPEN_URI, "version"),
            )
            .await
            .context("Cannot reach the desktop portal.")?;
        let value: OwnedVariant = version.body().deserialize()?;
        ensure!(u32::try_from(value)? >= 3, "The desktop portal is too old.");
        let owner = version
            .header()
            .sender()
            .context("Missing portal owner.")?
            .to_owned();
        let desktop = Proxy::new(&conn, owner.clone(), DESKTOP, OPEN_URI).await?;
        // Subscribe before the call: the portal can respond before it returns the handle.
        let sender = conn
            .unique_name()
            .context("Missing bus name.")?
            .trim_start_matches(':')
            .replace('.', "_");
        let expected = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        let request = Proxy::new(&conn, owner, expected, "org.freedesktop.portal.Request").await?;
        let replies = request.receive_signal("Response").await?;
        let (prepared, slot) = match target {
            Target::App(uri) => (Prepared::App(uri), slot),
            Target::LocalPath(path) => {
                tokio::task::spawn_blocking(move || {
                    let path = Path::new(&path);
                    let (file, reveal) = prepare_until(path, reveal, deadline)?;
                    check_deadline(deadline)?;
                    let reveal = validate_handoff(path, &file, reveal)?;
                    Ok::<_, anyhow::Error>((Prepared::File(file, reveal), slot))
                })
                .await??
            }
            Target::Url(_) => anyhow::bail!("Unexpected direct URL."),
        };
        Ok::<_, anyhow::Error>((desktop, request, replies, prepared, slot))
    };
    let (desktop, request, mut replies, prepared, _slot) = before_dispatch(deadline, setup).await?;
    let mut options = HashMap::from([("handle_token", Variant::from(token.as_str()))]);
    let interaction = async {
        check_deadline(deadline)?;
        let handle: OwnedObjectPath = match prepared {
            Prepared::App(uri) => {
                desktop
                    .call("OpenURI", &("", uri.as_str(), options))
                    .await?
            }
            Prepared::File(file, reveal) => {
                let method = if reveal {
                    "OpenDirectory"
                } else {
                    options.insert("ask", Variant::from(true));
                    "OpenFile"
                };
                desktop
                    .call(method, &("", Fd::from(&file), options))
                    .await?
            }
        };
        ensure!(
            handle.as_str() == request.path().as_str(),
            "Unexpected desktop request."
        );
        replies.next().await.context("The desktop portal closed.")
    };
    let reply = match timeout(CHOOSER_LIMIT, interaction).await {
        Ok(reply) => reply?,
        Err(_) => {
            // Explicitly dismiss a still-pending chooser. Never wait indefinitely
            // for a stalled desktop to acknowledge cancellation.
            let _ = timeout(Duration::from_secs(1), request.call_noreply("Close", &())).await;
            anyhow::bail!("The desktop portal timed out.");
        }
    };
    let (status, _): (u32, HashMap<String, OwnedVariant>) = reply.body().deserialize()?;
    // 0 is success, 1 is the user cancelling the application chooser.
    ensure!(
        status <= 1,
        "The desktop portal could not complete the request."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::scratch::Folder;
    use std::{fs, os::unix::fs::symlink};

    #[tokio::test(start_paused = true)]
    async fn local_file_expired_consent_discards_even_a_late_success() {
        let slots = super::super::UrlOpenerSlots::new();
        let slot = slots.reserve().unwrap();
        let (send, receive) = tokio::sync::oneshot::channel();
        let pending = async { Ok(receive.await?) };
        assert!(
            before_dispatch(Instant::now() + PREPARE_LIMIT, pending)
                .await
                .is_err()
        );
        // A worker finishing after the timeout cannot reach dispatch. Its
        // return value and the reservation travel together and are dropped.
        assert_eq!(*slots.0.lock().unwrap(), 1);
        assert!(send.send(slot).is_err());
        assert_eq!(*slots.0.lock().unwrap(), 0);
        assert!(prepare_until(Path::new("/"), false, Instant::now()).is_err());
        assert!(
            before_dispatch(Instant::now(), async { Ok(()) })
                .await
                .is_err()
        );
    }

    #[test]
    fn local_file_open_refuses_aliases_devices_and_system_interfaces() {
        let dir = Folder::new("links");
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("file");
        fs::write(&file, "document").unwrap();
        let link = root.join("link");
        symlink(&root, &link).unwrap();
        let fifo = root.join("pipe");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a NUL-terminated path in the test's own folder.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o400) }, 0);
        for path in [
            link.clone(),
            link.join("file"),
            fifo,
            root.join("missing"),
            "/dev/null".into(),
            "/proc/version".into(),
            "/proc/self/fd/0".into(),
            "relative".into(),
        ] {
            for reveal in [true, false] {
                assert!(prepare(&path, reveal).is_err(), "{path:?}");
            }
        }
        assert!(!prepare(&root, false).unwrap().1);
        assert!(prepare(&file, true).unwrap().1);
        let launcher = root.join("launch.Desktop");
        fs::write(&launcher, "launcher").unwrap();
        assert!(prepare(&launcher, false).unwrap().1);
        // Scripts and installers the desktop could run, without any execute bit.
        for name in ["install.sh", "Tool.AppImage", "app.flatpakref", "setup.PY"] {
            let path = root.join(name);
            fs::write(&path, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(prepare(&path, false).unwrap().1, "{name}");
        }
        let document = root.join("notes.shtml");
        fs::write(&document, "text").unwrap();
        assert!(!prepare(&document, false).unwrap().1);
    }

    #[test]
    fn local_file_rechecks_execute_bits_and_refuses_a_replaced_path() {
        use std::io::Read;
        let dir = Folder::new("links");
        let path = dir.path().canonicalize().unwrap().join("report.html");
        fs::write(&path, "original").unwrap();
        let (mut file, reveal) = prepare(&path, false).unwrap();
        assert!(!reveal);
        assert!(!validate_handoff(&path, &file, false).unwrap());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_handoff(&path, &file, false).unwrap());
        assert!(prepare(&path, false).unwrap().1);
        fs::rename(&path, dir.join("old")).unwrap();
        fs::write(&path, "replacement").unwrap();
        assert!(validate_handoff(&path, &file, false).is_err());
        let mut contents = String::new();
        file.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "original");
    }
}
