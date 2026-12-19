//! How the process ends once the app has quit, and how Restart to finish starts the new client.
//!
//! Rune ends a quitting app at once (`rune::fast_exit`): every window hides and, on Wayland,
//! releases its surface and syncs with the compositor, then Rune runs the app's last step and
//! ends the process. Nothing after `App::run` runs, and the workspace, its windows and its GPU
//! and Wayland objects are never dropped. So the last step here ends what the app left running
//! (the sound worker and every host, whose transfers delete their partial files) and then, for
//! Restart to finish, replaces the process with the installed client. An orderly teardown for
//! the restart instead crashed in `libwayland-client` on GNOME Wayland before the new client
//! could start (#256).

use std::{
    ffi::OsString,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::sounds;

/// Starts the client a restart names, once everything else has ended. The app's own
/// (`restart_with`) replaces the process and returns only by ending it: when this returns,
/// Rune ends the process with status 0.
pub type Restart = Box<dyn FnOnce(PathBuf) + Send>;

/// The binary Restart to finish asked for, set by the workspace (`Workspace::restart`).
pub(super) type Target = Arc<Mutex<Option<PathBuf>>>;

/// The longest the app waits for its host threads once it has quit.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// What the process still owes at its end.
struct Pending {
    sounds: sounds::Shutdown,
    coord: rex_rune::notify_coord::Coordinator,
    /// Where later launches hand this window their links.
    links: super::platform::session_link::Registration,
    target: Target,
    restart: Restart,
}

/// Rune's last step is a plain `fn()`, so what it needs waits here.
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn take() -> Option<Pending> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Sets up the end of the process, before the app runs.
pub(super) fn arm(
    sounds: sounds::Shutdown,
    coord: rex_rune::notify_coord::Coordinator,
    links: super::platform::session_link::Registration,
    target: Target,
    restart: Restart,
) {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pending {
        sounds,
        coord,
        links,
        target,
        restart,
    });
    rune::fast_exit(at_fast_exit);
}

/// Rune's last step of a quit: the windows are gone and every quit hook ran.
fn at_fast_exit() {
    if let Some(pending) = take() {
        pending.finish(true, end_hosts);
    }
}

/// After `App::run` returned instead of ending the process: a headless tooling run, or an
/// event loop that ended without a quit and without an error. Ends what is left, but never
/// restarts: no quit finished. A startup or display error never gets here: `App::run`
/// prints it and exits 1 itself, so neither this nor the fast exit's last step runs, and
/// nothing restarts.
pub(super) fn after_run() {
    if let Some(pending) = take() {
        pending.finish(false, end_hosts);
    }
}

/// Ends every host thread: a host that ends drops its transfers, deleting their partial files.
/// One stuck connecting is left after `EXIT_WAIT`; the next launch sweeps what it leaves.
fn end_hosts() {
    rex_rune::connection::shut_down_hosts();
    rex_rune::connection::wait_for_hosts(EXIT_WAIT);
}

impl Pending {
    /// Ends the sound worker and the hosts (`hosts`), then hands a requested restart over
    /// when `restart` allows one.
    fn finish(self, restart: bool, hosts: impl FnOnce()) {
        // Stopped first, so a player ends while the hosts do.
        self.sounds.stop();
        self.coord.unregister();
        // Before the hosts: a link handed over now would find this window gone.
        self.links.unregister();
        hosts();
        self.sounds.finish();
        let binary = self.target.lock().unwrap_or_else(|e| e.into_inner()).take();
        if restart && let Some(binary) = binary {
            (self.restart)(binary);
        }
    }
}

/// The app's restart: replaces this process with the binary, given this launch's arguments
/// (`restart_args`). If that fails it says so in a desktop notification and on stderr and
/// ends the process with status 1, never 0.
pub fn restart_with(args: Vec<OsString>) -> Restart {
    let args = restart_args(args);
    Box::new(move |binary| {
        let error = start(binary, &args);
        report(
            &error,
            super::notify_restart_failure,
            &mut std::io::stderr(),
        );
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        super::platform::end_now(1)
    })
}

/// Replaces this process with `binary`; returns only why it could not.
fn start(binary: PathBuf, args: &[OsString]) -> anyhow::Error {
    let shown = binary.display().to_string();
    super::platform::restart(binary, args).context(format!("could not start {shown}"))
}

/// Says that the restart failed: a notification (the window and the notification worker are
/// gone), and stderr, which also gets why a notification could not be shown.
fn report(
    error: &anyhow::Error,
    notify: impl FnOnce(&str) -> anyhow::Result<()>,
    log: &mut impl Write,
) {
    let message = format!(
        "Rex could not restart: {error:#}. Open Rex again; if it still fails, repair the installation (run install.sh again, or reinstall the package). Server sessions are still running."
    );
    let _ = writeln!(log, "Error: {error:#}");
    if let Err(error) = notify(&message) {
        let _ = writeln!(
            log,
            "Could not show restart notification ({error:#}): {message}"
        );
    }
}

/// This launch's arguments for the restarted client: every override (font, window size,
/// config, endpoint, app id, Rune's own after `--`) except those that create a session
/// (`--new`, `--dir`, `--title`, `--hold`, `--keep-session`, and `--exec` with its command),
/// which this launch already did, and a `rex://session` link, which this launch already
/// opened.
pub fn restart_args(args: Vec<OsString>) -> Vec<OsString> {
    // Each was already fulfilled on this launch; never create a second session.
    const CREATING: [&str; 3] = ["--new", "--dir", "--title"];
    // Their next argument is their value, never a link.
    const VALUED: [&str; 10] = [
        "--endpoint",
        "--session",
        "--block",
        "--app-id",
        "--font",
        "--font-fallback",
        "--font-size",
        "--background-opacity",
        "--config",
        "--window-size",
    ];
    let mut result = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        if rex_rune::connection::is_exec_flag(&arg) {
            // Everything after it is the command, Rune's `--` included; the parser decides
            // where the command starts with the same test.
            break;
        } else if CREATING.contains(&&*text) {
            args.next();
        } else if VALUED.contains(&&*text) {
            result.push(arg);
            result.extend(args.next());
        } else if rex_rune::session_link::looks_like_link(&text) {
            // Opened once; a restart after an update must not switch there again.
        } else if arg == "--" {
            result.push(arg);
            result.extend(args);
            break;
        } else if arg != "--hold"
            && arg != "--keep-session"
            && !CREATING
                .iter()
                .any(|flag| text.strip_prefix(flag).is_some_and(|v| v.starts_with('=')))
        {
            result.push(arg);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_keeps_launch_overrides_without_repeating_session_creation() {
        let args = [
            "--font",
            "Mono",
            "--font-size=18",
            "--window-size",
            "900x600",
            "--new",
            "Shell",
            "--config",
            "/private/workspace.json",
            "--",
            "--snap",
            "out.png",
        ];
        let expected = [
            "--font",
            "Mono",
            "--font-size=18",
            "--window-size",
            "900x600",
            "--config",
            "/private/workspace.json",
            "--",
            "--snap",
            "out.png",
        ];
        assert_eq!(
            restart_args(args.map(Into::into).into()),
            expected.map(OsString::from)
        );
        assert!(restart_args(vec!["--new=Shell".into()]).is_empty());
    }

    #[test]
    fn restart_never_runs_a_launched_command_again_or_creates_its_session() {
        let restart = |args: &[&str]| -> Vec<String> {
            restart_args(args.iter().map(Into::into).collect())
                .into_iter()
                .map(|a| a.into_string().unwrap())
                .collect()
        };
        // The shape xdg-terminal-exec passes.
        assert_eq!(
            restart(&[
                "--app-id=org.example.Htop",
                "--title=Htop",
                "--dir=/srv/app",
                "--hold",
                "--keep-session",
                "-e",
                "htop",
                "-d",
                "5"
            ]),
            ["--app-id=org.example.Htop"]
        );
        assert_eq!(
            restart(&[
                "--app-id",
                "org.example.App",
                "--title",
                "T",
                "--dir",
                "/d",
                "--font-size=18",
                "--exec",
                "nano",
                "--",
                "--snap",
                "out.png"
            ]),
            ["--app-id", "org.example.App", "--font-size=18"],
            "a `--` after the command is the command's"
        );
        for flag in [
            &["-e", "true"][..],
            &["-etrue"],
            &["-e=true"],
            &["--exec", "true"],
            &["--exec=true"],
        ] {
            let mut args = vec!["--app-id=a", "--title=T"];
            args.extend(flag);
            args.extend(["--", "--snap", "x"]);
            assert_eq!(
                restart(&args),
                ["--app-id=a"],
                "{args:?}: the command and everything after it"
            );
        }
        assert_eq!(
            restart(&["--title-bar", "--hold-x", "--", "-e", "--title", "x"]),
            ["--title-bar", "--hold-x", "--", "-e", "--title", "x"],
            "only the flags themselves; Rune's arguments are left alone"
        );
    }

    #[test]
    fn restart_never_opens_a_link_again() {
        let restart = |args: &[&str]| -> Vec<String> {
            restart_args(args.iter().map(Into::into).collect())
                .into_iter()
                .map(|a| a.into_string().unwrap())
                .collect()
        };
        assert_eq!(
            restart(&[
                "--config",
                "/private/workspace.json",
                "rex://session?host=local&session=s",
                "--font-size=18",
            ]),
            ["--config", "/private/workspace.json", "--font-size=18"]
        );
        assert_eq!(
            restart(&["REX://session?host=local&session=s&tab=w"]),
            Vec::<String>::new()
        );
        assert_eq!(
            restart(&["--font", "rex:odd", "--", "rex://x"]),
            ["--font", "rex:odd", "--", "rex://x"],
            "a flag's value and Rune's arguments are left alone"
        );
    }

    #[test]
    fn nothing_asks_rune_for_an_orderly_exit() {
        // Its teardown crashed in libwayland-client on GNOME Wayland (#256); every quit,
        // Restart to finish included, ends through the fast exit's last step here.
        let needle = ["rune::", "orderly_exit"].concat();
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        folders.push(folders[0].with_file_name("examples"));
        let mut callers = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && std::fs::read_to_string(&path).unwrap().contains(&needle)
                {
                    callers.push(path);
                }
            }
        }
        assert!(callers.is_empty(), "{callers:?}");
    }

    type Log = Arc<Mutex<Vec<String>>>;

    fn pending(target: Option<&str>, log: &Log) -> Pending {
        let restarted = log.clone();
        Pending {
            sounds: sounds::Shutdown::default(),
            coord: Default::default(),
            links: Default::default(),
            target: Arc::new(Mutex::new(target.map(PathBuf::from))),
            restart: Box::new(move |binary| {
                restarted
                    .lock()
                    .unwrap()
                    .push(format!("restart {}", binary.display()))
            }),
        }
    }

    fn finish(pending: Pending, restart: bool, log: &Log) -> Vec<String> {
        let hosts = log.clone();
        pending.finish(restart, move || hosts.lock().unwrap().push("hosts".into()));
        log.lock().unwrap().clone()
    }

    #[test]
    fn the_last_step_ends_the_hosts_before_it_restarts() {
        let log = Log::default();
        let pending = pending(Some("/usr/bin/rex-rune"), &log);
        let target = pending.target.clone();
        assert_eq!(
            finish(pending, true, &log),
            ["hosts", "restart /usr/bin/rex-rune"]
        );
        assert!(target.lock().unwrap().is_none(), "taken, so it runs once");
    }

    #[test]
    fn an_ordinary_quit_ends_the_hosts_and_restarts_nothing() {
        let log = Log::default();
        assert_eq!(finish(pending(None, &log), true, &log), ["hosts"]);
    }

    #[test]
    fn a_run_that_returned_never_restarts() {
        // A run that returned (headless): the restart asked for is dropped, the hosts still end.
        let log = Log::default();
        assert_eq!(
            finish(pending(Some("/usr/bin/rex-rune"), &log), false, &log),
            ["hosts"]
        );
    }

    #[test]
    fn the_sound_worker_is_stopped_before_the_hosts_are_waited_for() {
        let shutdown = sounds::Shutdown::default();
        let target = Target::default();
        let stopped = shutdown.clone();
        let seen = Arc::new(Mutex::new(None));
        let saw = seen.clone();
        Pending {
            sounds: shutdown,
            coord: Default::default(),
            links: Default::default(),
            target,
            restart: Box::new(|_| panic!("nothing to restart")),
        }
        .finish(true, move || *saw.lock().unwrap() = Some(stopped.stopped()));
        assert_eq!(*seen.lock().unwrap(), Some(true));
    }

    #[test]
    fn a_restart_that_cannot_start_says_why_and_where() {
        let folder = super::super::scratch::Folder::new("restart");
        let missing = folder.join("rex-rune");
        let error = start(missing.clone(), &["--font".into(), "Mono".into()]);
        let mut notified = None;
        let mut log = Vec::new();
        report(
            &error,
            |message| {
                notified = Some(message.to_owned());
                Ok(())
            },
            &mut log,
        );
        let notified = notified.expect("a notification");
        assert!(notified.starts_with("Rex could not restart: could not start "));
        assert!(
            notified.contains(&missing.display().to_string()),
            "{notified}"
        );
        assert!(notified.contains("Server sessions are still running."));
        let log = String::from_utf8(log).unwrap();
        assert!(log.starts_with("Error: could not start "), "{log}");
        assert!(!log.contains("Could not show"), "{log}");
    }

    #[test]
    fn a_notification_that_cannot_be_shown_leaves_the_message_on_stderr() {
        let error = anyhow::anyhow!("exec failed");
        let mut log = Vec::new();
        report(&error, |_| anyhow::bail!("no session bus"), &mut log);
        let log = String::from_utf8(log).unwrap();
        assert!(log.contains("Error: exec failed"), "{log}");
        assert!(
            log.contains(
                "Could not show restart notification (no session bus): Rex could not restart: exec failed."
            ),
            "{log}"
        );
    }
}
