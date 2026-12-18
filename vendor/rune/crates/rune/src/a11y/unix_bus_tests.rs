//! The screen reader watcher (`a11y::unix::status::watch_bus`) against a private `dbus-daemon`
//! and a stand-in `org.a11y.Bus` (#439): a bus without `ScreenReaderEnabled` keeps its one
//! connection, and every connection the watcher gives up is released, its socket closed.
//!
//! Each test starts its own daemon on a socket in a folder of its own and removes both when it
//! ends. Nothing here reaches the desktop's session bus. A test is skipped, saying so, where
//! `dbus-daemon` is not installed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use futures_lite::StreamExt;
use zbus::connection::Builder;
use zbus::zvariant::Value;

use super::super::unix::status::{Watched, watch_bus};

const WAIT: Duration = Duration::from_secs(20);
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";
const FAILED: &str = "org.freedesktop.DBus.Error.Failed";
/// Set in the process `watcher_connections_leave_no_socket_open` starts.
const FD_CHILD: &str = "RUNE_A11Y_BUS_FD_CHILD";

const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=SOCKET</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// A folder this test made, removed when it drops. Under the temp folder, or under `/tmp`
/// when the temp folder's path leaves no room for a socket's 108-byte path.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir();
        let root = if temp.as_os_str().len() < 60 { temp } else { PathBuf::from("/tmp") };
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("rune-a11y-bus-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Folder(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("could not make {}: {e}", path.display()),
            }
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A private `dbus-daemon`, stopped when it drops.
struct Bus {
    child: Child,
    address: String,
    _folder: Folder,
}

impl Bus {
    fn start() -> Option<Bus> {
        let folder = Folder::new();
        let config = folder.0.join("bus.conf");
        let socket = folder.0.join("bus");
        std::fs::write(&config, CONFIG.replace("SOCKET", &socket.display().to_string())).unwrap();
        let mut child = match Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                eprintln!("skipped: dbus-daemon did not start: {e}");
                return None;
            }
        };
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
        assert!(address.starts_with("unix:"), "dbus-daemon printed no address: {address:?}");
        Some(Bus { child, address: address.trim().to_owned(), _folder: folder })
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Value(bool),
    Error(&'static str),
}

/// A stand-in `org.a11y.Bus` answering `Get` with `answer` and noting who asked.
struct Service {
    conn: zbus::Connection,
    answer: Arc<Mutex<Answer>>,
    callers: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Service {
    fn start(bus: &Bus, answer: Answer) -> Service {
        let conn = async_io::block_on(async {
            let conn = Builder::address(bus.address.as_str()).unwrap().build().await.unwrap();
            conn.request_name("org.a11y.Bus").await.unwrap();
            conn
        });
        let answer = Arc::new(Mutex::new(answer));
        let callers = Arc::new(Mutex::new(Vec::new()));
        let thread = {
            let (conn, answer, callers) = (conn.clone(), answer.clone(), callers.clone());
            std::thread::spawn(move || {
                async_io::block_on(async {
                    let mut calls = zbus::MessageStream::from(&conn);
                    while let Some(Ok(msg)) = calls.next().await {
                        let header = msg.header();
                        if header.message_type() != zbus::message::Type::MethodCall
                            || header.member().map(|m| m.as_str()) != Some("Get")
                        {
                            continue;
                        }
                        let caller = header.sender().map(ToString::to_string).unwrap_or_default();
                        callers.lock().unwrap().push(caller);
                        let answer = *answer.lock().unwrap();
                        let _ = match answer {
                            Answer::Value(enabled) => conn.reply(&header, &Value::from(enabled)).await,
                            Answer::Error(name) => {
                                conn.reply_error(&header, name, &("No such property \u{201c}ScreenReaderEnabled\u{201d}",)).await
                            }
                        };
                    }
                })
            })
        };
        Service { conn, answer, callers, thread: Some(thread) }
    }

    fn answer(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }

    fn callers(&self) -> Vec<String> {
        self.callers.lock().unwrap().clone()
    }

    fn properties_changed(&self, changed: HashMap<&str, Value<'_>>, invalidated: Vec<&str>) {
        async_io::block_on(self.conn.emit_signal(
            None::<&str>,
            "/org/a11y/bus",
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &("org.a11y.Status", changed, invalidated),
        ))
        .unwrap();
    }

    fn changed(&self, enabled: bool) {
        self.properties_changed(HashMap::from([("ScreenReaderEnabled", Value::from(enabled))]), vec![]);
    }

    fn invalidated(&self) {
        self.properties_changed(HashMap::new(), vec!["ScreenReaderEnabled"]);
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = async_io::block_on(self.conn.clone().close());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Runs the watcher on its own thread: what it stores, and how its connection ended.
fn watch(bus: &Bus) -> (Receiver<bool>, JoinHandle<Watched>) {
    let address = bus.address.clone();
    let (values, received) = mpsc::channel();
    let watcher = std::thread::spawn(move || {
        let builder = Builder::address(address.as_str()).unwrap();
        async_io::block_on(watch_bus(builder, &move |enabled| {
            let _ = values.send(enabled);
        }))
    });
    (received, watcher)
}

fn next(values: &Receiver<bool>) -> bool {
    values.recv_timeout(WAIT).expect("the watcher stored a value")
}

fn ended(watcher: JoinHandle<Watched>) -> Watched {
    let deadline = std::time::Instant::now() + WAIT;
    while !watcher.is_finished() {
        assert!(std::time::Instant::now() < deadline, "the watch did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    watcher.join().unwrap()
}

#[test]
fn a_bus_without_the_screen_reader_property_keeps_its_one_connection_and_its_signals() {
    let Some(bus) = Bus::start() else { return };
    let service = Service::start(&bus, Answer::Error(INVALID_ARGS));
    let (values, watcher) = watch(&bus);

    // KDE Plasma's answer is no screen reader, and the watch goes on.
    assert!(!next(&values));
    service.changed(true);
    assert!(next(&values), "PropertiesChanged still reaches the watcher");
    service.changed(false);
    assert!(!next(&values));

    // An invalidation whose refresh finds no property is no screen reader on the same connection.
    service.answer(Answer::Error(UNKNOWN_PROPERTY));
    service.invalidated();
    assert!(!next(&values));
    service.answer(Answer::Value(true));
    service.invalidated();
    assert!(next(&values));
    assert!(!watcher.is_finished(), "a missing property never gives the connection up");

    // A real failure on a refresh does, and releases it.
    service.answer(Answer::Error(FAILED));
    service.invalidated();
    assert!(!next(&values));
    assert_eq!(ended(watcher), Watched { attached: true, released: true });

    let callers = service.callers();
    assert_eq!(callers.len(), 4, "{callers:?}");
    assert!(callers.iter().all(|c| *c == callers[0]), "every read came over one connection: {callers:?}");
}

#[test]
fn a_failed_first_read_gives_the_connection_up_and_releases_it() {
    let Some(bus) = Bus::start() else { return };

    // Nobody owns `org.a11y.Bus`: `ServiceUnknown`.
    let (values, watcher) = watch(&bus);
    assert_eq!(ended(watcher), Watched { attached: false, released: true });
    assert!(values.try_recv().is_err(), "a failed setup stores nothing itself");

    // The service answers with an error that is not a missing property.
    let service = Service::start(&bus, Answer::Error(FAILED));
    let (values, watcher) = watch(&bus);
    assert_eq!(ended(watcher), Watched { attached: false, released: true });
    assert!(values.try_recv().is_err());
    assert_eq!(service.callers().len(), 1);
}

#[test]
fn a_lost_bus_ends_the_watch_and_releases_the_connection() {
    let Some(mut bus) = Bus::start() else { return };
    let service = Service::start(&bus, Answer::Value(true));
    let (values, watcher) = watch(&bus);
    assert!(next(&values));

    // The signal stream ends once the bus is gone: its socket reader has already stopped when
    // the stream and proxy drop and queue their match removals.
    bus.stop();
    assert_eq!(ended(watcher), Watched { attached: true, released: true });
    drop(service);
}

/// The socket descriptors this process has open.
fn open_sockets() -> Vec<String> {
    let mut sockets = Vec::new();
    for entry in std::fs::read_dir(Path::new("/proc/self/fd")).unwrap().flatten() {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            let target = target.to_string_lossy().into_owned();
            if target.starts_with("socket:") {
                sockets.push(target);
            }
        }
    }
    sockets.sort();
    sockets
}

/// Every way the watcher gives a connection up, many times over, in a process of its own so
/// that no other test's sockets count: none of its sockets stays open (#439 lost one per
/// reconnect).
#[test]
fn watcher_connections_leave_no_socket_open() {
    let name = "watcher_connections_leave_no_socket_open_in_this_process";
    let path = module_path!().split_once("::").map_or(module_path!(), |(_, rest)| rest);
    let output = Command::new(std::env::current_exe().unwrap())
        .args([format!("{path}::{name}").as_str(), "--exact", "--ignored", "--test-threads=1", "--nocapture"])
        .env(FD_CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "the check did not run: {stdout}\n{stderr}");
}

#[test]
#[ignore = "run in its own process by watcher_connections_leave_no_socket_open"]
fn watcher_connections_leave_no_socket_open_in_this_process() {
    if std::env::var_os(FD_CHILD).is_none() {
        return;
    }
    let Some(mut bus) = Bus::start() else { return };
    let mut service = Some(Service::start(&bus, Answer::Error(FAILED)));
    // One watch first, so whatever zbus sets up once per process is there before counting.
    assert_eq!(ended(watch(&bus).1), Watched { attached: false, released: true });
    let before = open_sockets();

    for round in 0..12 {
        // A failed first read.
        assert_eq!(ended(watch(&bus).1), Watched { attached: false, released: true }, "round {round}");
        // A missing property kept, then a failed refresh.
        let s = service.as_ref().unwrap();
        s.answer(Answer::Error(INVALID_ARGS));
        let (values, watcher) = watch(&bus);
        assert!(!next(&values));
        s.answer(Answer::Error(FAILED));
        s.invalidated();
        assert!(!next(&values));
        assert_eq!(ended(watcher), Watched { attached: true, released: true }, "round {round}");
    }
    assert_eq!(open_sockets(), before, "a watcher connection's socket stayed open");

    // A lost bus, on a fresh daemon each time.
    for round in 0..4 {
        service.as_ref().unwrap().answer(Answer::Value(true));
        let (values, watcher) = watch(&bus);
        assert!(next(&values));
        bus.stop();
        assert_eq!(ended(watcher), Watched { attached: true, released: true }, "round {round}");
        drop(service.take());
        bus = Bus::start().unwrap();
        service = Some(Service::start(&bus, Answer::Value(true)));
    }
    drop(service);
    drop(bus);
    let after = open_sockets();
    let left: Vec<&String> = after.iter().filter(|s| !before.contains(s)).collect();
    assert!(left.is_empty(), "sockets left open: {left:?}");
}
