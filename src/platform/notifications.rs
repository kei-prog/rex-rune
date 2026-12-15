//! Process identity, a clock shared between clients, and a doorbell for the sender.
use std::{io, path::Path};

#[cfg(unix)]
pub fn prepare_runtime_dir(path: &Path) -> io::Result<()> {
    super::dirs::private(path)
}

#[cfg(windows)]
pub fn prepare_runtime_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(unix)]
pub fn process_start_time() -> u64 {
    super::process::start_time(std::process::id()).unwrap_or(0)
}

#[cfg(windows)]
pub fn process_start_time() -> u64 {
    0
}

#[cfg(unix)]
pub fn process_alive(pid: u32, started: u64) -> Option<bool> {
    Some(
        super::process::exists(pid)
            && (started == 0 || super::process::start_time(pid) == Some(started)),
    )
}

#[cfg(windows)]
pub fn process_alive(_: u32, _: u64) -> Option<bool> {
    None
}

#[cfg(unix)]
pub fn monotonic_ms() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000
}

#[cfg(windows)]
pub fn monotonic_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub struct Socket {
    #[cfg(unix)]
    socket: tokio::net::UnixDatagram,
}

impl Socket {
    #[cfg(unix)]
    pub fn bind(path: &Path) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let socket = tokio::net::UnixDatagram::bind(path)?;
        if let Err(error) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(Self { socket })
    }

    #[cfg(windows)]
    pub fn bind(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub async fn recv(&self) {
        #[cfg(unix)]
        let _ = self.socket.recv(&mut [0]).await;
    }
}

#[cfg(unix)]
pub fn wake_peer(path: &Path) -> io::Result<()> {
    let socket = std::os::unix::net::UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to(&[1], path)?;
    Ok(())
}

#[cfg(windows)]
pub fn wake_peer(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use crate::connection::activity::ProgramState;
    use crate::notify_coord::{Coordinator, SeenSnapshot, Server};
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn read_only_directory_and_symlinks_fall_back_to_local_delivery() {
        let root = tempfile::tempdir().unwrap();
        let coord = Coordinator::in_dir(root.path());
        let dir = root.path().join("notifications-v1");
        let claim = || {
            coord.claim_activity(
                Server::new(&Default::default(), "host").activity("s", "w", ProgramState::Done),
                true,
                true,
            )
        };
        if unsafe { libc::getuid() } != 0 {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
            let local = claim();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert!(local.desktop && local.sound && local.note_gen.is_none());
        }
        let path = dir.join("state.json");
        std::fs::rename(&path, dir.join("saved")).unwrap();
        symlink("saved", &path).unwrap();
        let local = claim();
        assert!(local.desktop && local.sound && local.note_gen.is_none());
    }

    #[tokio::test]
    async fn reset_restores_the_senders_socket_focus_and_generation_floor() {
        let dir = tempfile::tempdir().unwrap();
        let a = Coordinator::in_dir(dir.path());
        let b = Coordinator::in_dir(dir.path());
        let server = Server::new(&Default::default(), "host");
        let old = a
            .claim_activity(server.activity("s", "w", ProgramState::Done), true, false)
            .note_gen
            .unwrap();
        let bell = a.listen().unwrap();
        let mut front = SeenSnapshot::default();
        front.add(&server, "s", "visible", std::iter::empty());
        assert!(a.publish(&front));
        let runtime = dir.path().join("notifications-v1");
        std::fs::write(runtime.join("state.json"), "bad record").unwrap();
        let generation = a
            .claim_activity(server.activity("s", "w", ProgramState::Error), true, false)
            .note_gen
            .unwrap();
        assert!(generation > old);
        assert!(
            !b.claim_activity(
                server.activity("s", "visible", ProgramState::Done),
                true,
                false
            )
            .desktop
        );
        let mut seen = SeenSnapshot::default();
        seen.add(&server, "s", "w", std::iter::empty());
        b.publish(&seen);
        tokio::time::timeout(std::time::Duration::from_secs(1), bell.recv())
            .await
            .unwrap();
        assert_eq!(a.reconcile(&[old, generation], &[]).unwrap(), [generation]);
        std::fs::remove_file(runtime.join("state.json")).unwrap();
        a.unregister();
        assert!(!std::fs::read_dir(runtime).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|e| e == "sock")
        }));
    }
}
