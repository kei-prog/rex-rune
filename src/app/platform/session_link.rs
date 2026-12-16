//! Handing a `rex://session` link to a Rex Rune window that is already open (#420).
//!
//! Linux only. Every native window listens on a Unix socket of its own (mode 0600) in a
//! private folder under this user's runtime folder (`dirs::runtime`), one folder for each
//! settings file and display, so a link reaches a window that reads the same saved hosts on
//! the same desktop. Beside its socket a window keeps when it last had the keyboard. A launch
//! with a link offers it to those windows, the most recently focused first, and ends once one
//! answers that it took the link; with none it opens a window of its own.
//!
//! This is not Rune's `single_instance`: every launch without a link, `-e` included, still
//! opens its own window. Elsewhere [`listen`] registers nothing and [`forward`] reaches no
//! window, so a link always opens a new one.
use rex_rune::session_link::SessionLink;
use std::path::{Path, PathBuf};

/// The first line of what a launch sends, so a later format is never misread.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const VERSION: &str = "rex-rune-link 1";
/// The most a launch sends, link and activation token included.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MAX_FRAME: usize = 4096;
/// The longest activation token passed on.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MAX_TOKEN: usize = 512;
/// How many windows a launch offers its link to before it opens its own.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MAX_TRIES: usize = 8;

/// The folder the windows for `settings` on this display listen in, by a hash of both, so
/// neither path nor display name is written into it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn folder(runtime: &Path, settings: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let settings = std::path::absolute(settings).unwrap_or_else(|_| settings.to_owned());
    let mut hash = Sha256::new();
    for part in [
        settings.as_os_str().as_encoded_bytes(),
        std::env::var_os("WAYLAND_DISPLAY")
            .unwrap_or_default()
            .as_encoded_bytes(),
        std::env::var_os("DISPLAY")
            .unwrap_or_default()
            .as_encoded_bytes(),
    ] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    let hash = format!("{:x}", hash.finalize());
    // Short, so a socket path stays inside the 108 bytes Unix allows.
    runtime.join("links-v1").join(&hash[..16])
}

/// What a window does with a link it was handed, and the activation token that came with it.
/// True once the window has taken it.
pub type Deliver = Box<dyn Fn(SessionLink, String) -> bool + Send + Sync>;

/// One window's socket, while it listens. Clones are the same window's; the default listens
/// nowhere.
#[derive(Clone, Default)]
pub struct Registration(#[allow(dead_code)] Option<std::sync::Arc<imp::Listening>>);

impl Registration {
    /// Records that this window has the keyboard, so the next link comes here first.
    pub fn focused(&self) {
        if let Some(listening) = &self.0 {
            listening.focused();
        }
    }

    /// Stops taking links: the socket and its focus record are removed.
    pub fn unregister(&self) {
        if let Some(listening) = &self.0 {
            listening.unregister();
        }
    }

    /// Whether this window takes links.
    #[cfg(all(test, target_os = "linux"))]
    pub fn is_listening(&self) -> bool {
        self.0.is_some()
    }
}

/// Starts this window listening in `folder`. Inert where links cannot be handed over or the
/// folder or socket cannot be made private.
pub fn listen(folder: &Path, deliver: Deliver) -> Registration {
    Registration(imp::listen(folder, deliver).map(std::sync::Arc::new))
}

/// Offers `link` to the windows listening in `folder`, most recently focused first. True once
/// one took it.
pub fn forward(folder: &Path, link: &SessionLink, token: Option<&str>) -> bool {
    imp::forward(folder, link, token)
}

/// The activation token this launch was given (`XDG_ACTIVATION_TOKEN` on Wayland,
/// `DESKTOP_STARTUP_ID` on X11), to pass on to the window that takes its link.
pub fn activation_token() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|token| valid_token(token))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn valid_token(token: &str) -> bool {
    !token.trim().is_empty()
        && token.len() <= MAX_TOKEN
        && token.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
}

/// What a launch sends.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn frame(link: &SessionLink, token: Option<&str>) -> Vec<u8> {
    let token = token.filter(|t| valid_token(t)).unwrap_or("");
    format!("{VERSION}\n{}\n{token}\n", link.to_url()).into_bytes()
}

/// What a window reads: the link, read again here, and the token. None for anything else.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_frame(bytes: &[u8]) -> Option<(SessionLink, String)> {
    if bytes.len() > MAX_FRAME {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.split('\n');
    let (version, url, token, end) = (lines.next()?, lines.next()?, lines.next()?, lines.next()?);
    if version != VERSION || !end.is_empty() || lines.next().is_some() {
        return None;
    }
    if !token.is_empty() && !valid_token(token) {
        return None;
    }
    let link = rex_rune::session_link::parse(url).ok()?;
    Some((link, token.to_owned()))
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use rex_rune::platform::dirs;
    use std::{
        io::{Read, Write},
        os::{
            fd::AsRawFd,
            unix::{
                fs::{FileTypeExt, MetadataExt, PermissionsExt},
                net::{UnixListener, UnixStream},
            },
        },
        sync::atomic::{AtomicBool, AtomicU32, Ordering},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    pub struct Listening {
        socket: PathBuf,
        focus: PathBuf,
        closed: AtomicBool,
    }

    impl Listening {
        pub fn focused(&self) {
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            write_private(&self.focus, &now.to_string());
        }

        pub fn unregister(&self) {
            if !self.closed.swap(true, Ordering::AcqRel) {
                let _ = std::fs::remove_file(&self.socket);
                let _ = std::fs::remove_file(&self.focus);
            }
        }
    }

    pub fn listen(folder: &Path, deliver: Deliver) -> Option<Listening> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let parent = folder.parent()?;
        for directory in [parent.parent()?, parent, folder] {
            dirs::private(directory).ok()?;
        }
        // A socket left by an earlier process with this pid is stale: it is replaced.
        let name = format!(
            "w{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let socket = folder.join(format!("{name}.sock"));
        let focus = folder.join(format!("{name}.focus"));
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).ok()?;
        if std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).is_err() {
            let _ = std::fs::remove_file(&socket);
            return None;
        }
        let listening = Listening {
            socket,
            focus,
            closed: AtomicBool::new(false),
        };
        // Known before the window is focused: a window that never had the keyboard still
        // takes a link rather than none.
        write_private(&listening.focus, "0");
        std::thread::Builder::new()
            .name("rex-links".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    serve(stream, &deliver);
                }
            })
            .ok()?;
        Some(listening)
    }

    fn write_private(path: &Path, text: &str) {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
        {
            let _ = file.write_all(text.as_bytes());
        }
    }

    fn serve(mut stream: UnixStream, deliver: &Deliver) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut bytes = Vec::new();
        if (&mut stream)
            .take(MAX_FRAME as u64 + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            return;
        }
        let taken = read_frame(&bytes).is_some_and(|(link, token)| deliver(link, token));
        let _ = stream.write_all(if taken { b"ok\n" } else { b"no\n" });
    }

    fn is_private_dir(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|meta| {
            meta.is_dir() && meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0
        })
    }

    fn is_user_socket(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|meta| {
            meta.file_type().is_socket() && meta.uid() == unsafe { libc::getuid() }
        })
    }

    pub fn forward(folder: &Path, link: &SessionLink, token: Option<&str>) -> bool {
        if !folder.parent().is_some_and(|parent| {
            parent.parent().is_some_and(is_private_dir)
                && is_private_dir(parent)
                && is_private_dir(folder)
        }) {
            return false;
        }
        let Ok(entries) = std::fs::read_dir(folder) else {
            return false;
        };
        let mut windows: Vec<(u128, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "sock"))
            .filter(|path| is_user_socket(path))
            .map(|socket| {
                let focused = std::fs::read_to_string(socket.with_extension("focus"))
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                    .unwrap_or(0);
                (focused, socket)
            })
            .collect();
        windows.sort_by(|a, b| b.cmp(a));
        let frame = frame(link, token);
        for (_, socket) in windows.into_iter().take(MAX_TRIES) {
            match offer(&socket, &frame) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) && is_user_socket(&socket) =>
                {
                    // A window that ended without removing its socket.
                    let _ = std::fs::remove_file(&socket);
                    let _ = std::fs::remove_file(socket.with_extension("focus"));
                }
                Err(_) => {}
            }
        }
        false
    }

    fn offer(socket: &Path, frame: &[u8]) -> std::io::Result<bool> {
        if !is_user_socket(socket) {
            return Ok(false);
        }
        let mut stream = UnixStream::connect(socket)?;
        if !peer_has_uid(&stream, unsafe { libc::getuid() }) {
            return Ok(false);
        }
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        // The window answers once its own thread has taken the link.
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(frame)?;
        stream.shutdown(std::net::Shutdown::Write)?;
        let mut answer = Vec::new();
        (&mut stream).take(8).read_to_end(&mut answer)?;
        Ok(answer == b"ok\n")
    }

    fn peer_has_uid(stream: &UnixStream, uid: libc::uid_t) -> bool {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let size = std::mem::size_of_val(&cred) as libc::socklen_t;
        let mut len = size;
        // SAFETY: The stream owns the descriptor and both output buffers have the specified size.
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        result == 0 && len == size && cred.uid == uid
    }

    #[cfg(test)]
    #[test]
    fn peer_credentials_must_match_the_users_uid() {
        let (stream, _peer) = UnixStream::pair().unwrap();
        let uid = unsafe { libc::getuid() };
        assert!(peer_has_uid(&stream, uid));
        assert!(!peer_has_uid(&stream, uid ^ 1));
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    pub struct Listening;

    impl Listening {
        pub fn focused(&self) {}
        pub fn unregister(&self) {}
    }

    pub fn listen(_: &Path, _: Deliver) -> Option<Listening> {
        None
    }

    pub fn forward(_: &Path, _: &SessionLink, _: Option<&str>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rex_rune::session_link::{LinkHost, parse};

    fn link() -> SessionLink {
        SessionLink {
            host: LinkHost::Endpoint("ssh://box".into()),
            session: "s".into(),
            window: Some("w".into()),
        }
    }

    #[test]
    fn a_frame_carries_the_link_and_token_and_nothing_else() {
        for token in ["token-1", "launcher/Rex Rune/123-0-host_TIME42"] {
            let sent = frame(&link(), Some(token));
            assert_eq!(read_frame(&sent), Some((link(), token.into())));
        }
        for token in ["   ", "bad\ttoken", "bad\ntoken", "bad\u{7}token"] {
            assert_eq!(
                read_frame(&frame(&link(), Some(token))),
                Some((link(), String::new()))
            );
        }
        let url = link().to_url();
        for bad in [
            format!("rex-rune-link 2\n{url}\n\n"),
            format!("{VERSION}\n{url}\n"),
            format!("{VERSION}\n{url}\n\nmore\n"),
            format!("{VERSION}\nrex://pair?token=x\n\n"),
            format!("{VERSION}\n{url}\nt\u{7}\n"),
            format!("{VERSION}\n{url}\n{}\n", "t".repeat(MAX_FRAME)),
        ] {
            assert_eq!(read_frame(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(parse(&url), Ok(link()));
    }

    #[test]
    fn each_settings_file_and_display_has_its_own_folder() {
        let runtime = Path::new("/run/user/1000/rex-rune");
        let a = folder(
            runtime,
            Path::new("/home/a/.config/rex-rune/workspace.json"),
        );
        let b = folder(runtime, Path::new("/home/a/other.json"));
        assert_ne!(a, b);
        assert!(a.starts_with(runtime.join("links-v1")));
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.len() == 16 && !name.contains("home"), "{name}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn forwarding_leaves_untrusted_directories_and_socket_entries_alone() {
        use std::{
            fs,
            os::unix::{fs::PermissionsExt, net::UnixListener},
        };

        let scratch = crate::app::scratch::Folder::new("link-trust");
        let runtime = scratch.join("r");
        let parent = runtime.join("l");
        let folder = parent.join("s");
        let window = listen(&folder, Box::new(|_, _| true));
        assert!(window.is_listening());
        assert!(forward(&folder, &link(), None));
        let stale = folder.join("stale.sock");
        drop(UnixListener::bind(&stale).unwrap());

        for directory in [&runtime, &parent, &folder] {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!forward(&folder, &link(), None), "{directory:?}");
            assert!(stale.exists(), "no cleanup in an untrusted directory");
            assert_eq!(
                fs::metadata(directory).unwrap().permissions().mode() & 0o777,
                0o755
            );
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
        }

        window.unregister();
        let not_socket = folder.join("file.sock");
        fs::write(&not_socket, "").unwrap();
        let symlink = folder.join("link.sock");
        std::os::unix::fs::symlink(&stale, &symlink).unwrap();
        assert!(!forward(&folder, &link(), None));
        assert!(!stale.exists());
        assert!(not_socket.exists() && symlink.is_symlink());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_link_goes_to_the_most_recently_focused_window_and_stale_sockets_are_cleared() {
        use std::{
            os::unix::fs::PermissionsExt,
            sync::{Arc, Mutex},
        };
        let scratch = super::super::super::scratch::Folder::new("links");
        let folder = scratch.join("l").join("s");
        type Got = Arc<Mutex<Vec<(&'static str, SessionLink, String)>>>;
        let got: Got = Default::default();
        let window = |name: &'static str, takes: bool| {
            let got = got.clone();
            listen(
                &folder,
                Box::new(move |link, token| {
                    got.lock().unwrap().push((name, link, token));
                    takes
                }),
            )
        };
        assert!(!forward(&folder, &link(), None), "nothing listens yet");
        let first = window("first", true);
        let second = window("second", true);
        assert!(first.is_listening() && second.is_listening());
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let mode = path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{}", path.display());
        }
        let mode = folder.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        first.focused();
        std::thread::sleep(std::time::Duration::from_millis(2));
        second.focused();
        assert!(forward(&folder, &link(), Some("tok")));
        first.focused();
        assert!(forward(&folder, &link(), None));
        let names: Vec<_> = got
            .lock()
            .unwrap()
            .iter()
            .map(|g| (g.0, g.2.clone()))
            .collect();
        assert_eq!(names, [("second", "tok".into()), ("first", String::new())]);

        // A window that refuses passes the link on; one that ended is cleared away.
        let refusing = window("refusing", false);
        refusing.focused();
        let stale = folder.join("w1-1.sock");
        drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
        std::fs::write(stale.with_extension("focus"), u128::MAX.to_string()).unwrap();
        got.lock().unwrap().clear();
        assert!(forward(&folder, &link(), None));
        let names: Vec<_> = got.lock().unwrap().iter().map(|g| g.0).collect();
        assert_eq!(names, ["refusing", "first"]);
        assert!(!stale.exists() && !stale.with_extension("focus").exists());

        for window in [&first, &second, &refusing] {
            window.unregister();
        }
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "all gone");
        assert!(!forward(&folder, &link(), None));
    }
}
