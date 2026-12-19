//! Command launching (#311): the command line xdg-terminal-exec builds, and the one
//! `session.create` a launch sends for it.
use super::*;

fn parse(args: &[&str]) -> std::result::Result<Options, clap::Error> {
    Options::try_from_arguments(args, false)
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn everything_after_exec_is_the_command_word_for_word() {
    let htop = parse(&["rex-rune", "-e", "htop"]).unwrap();
    assert_eq!(htop.exec, ["htop"]);
    assert!(htop.creates_session());

    let nano = parse(&[
        "rex-rune", "--exec", "nano", "a b", "-x", "--", "--y", "--help",
    ])
    .unwrap();
    assert_eq!(
        nano.exec,
        strings(&["nano", "a b", "-x", "--", "--y", "--help"])
    );
    assert!(
        nano.rune.is_empty(),
        "a `--` after the command is the command's"
    );

    let equals = parse(&["rex-rune", "--exec=vim", "-e", "x"]).unwrap();
    assert_eq!(equals.exec, strings(&["vim", "-e", "x"]));

    let hyphen = parse(&["rex-rune", "-e", "-weird", "--session", "x"]).unwrap();
    assert_eq!(hyphen.exec, strings(&["-weird", "--session", "x"]));
    assert_eq!(
        hyphen.session, None,
        "the command's own words are never Rex Rune's"
    );
}

#[test]
fn the_xdg_terminal_exec_shape_parses_into_one_new_session() {
    let options = parse(&[
        "rex-rune",
        "--app-id=org.example.Htop",
        "--title=Htop",
        "--dir=/srv/app",
        "--hold",
        "-e",
        "htop",
        "-d",
        "5",
    ])
    .unwrap();
    assert_eq!(options.app_id.as_deref(), Some("org.example.Htop"));
    assert_eq!(
        options.new_session(Some("zsh".into())),
        Some(NewSession {
            label: Some("Htop".into()),
            tab_label: Some("Htop".into()),
            shell: Some("zsh".into()),
            command: strings(&["htop", "-d", "5"]),
            cwd: Some("/srv/app".into()),
            hold: true,
            disposable: false,
        })
    );
}

#[test]
fn title_dir_and_hold_shape_the_session_without_a_command() {
    let title = parse(&["rex-rune", "--title", "Notes"]).unwrap();
    assert_eq!(
        title.new_session(None),
        Some(NewSession {
            label: Some("Notes".into()),
            tab_label: Some("Notes".into()),
            ..Default::default()
        })
    );
    let untitled = parse(&["rex-rune", "-e", "htop"])
        .unwrap()
        .new_session(None)
        .unwrap();
    assert_eq!(
        (untitled.label, untitled.tab_label.as_deref()),
        (None, Some(DEFAULT_TAB_LABEL)),
        "the server names the session; the tab shows its program's title"
    );
    assert!(
        untitled.disposable,
        "an --exec launch without --hold closes its empty session"
    );
    let titled_exec = parse(&["rex-rune", "--title", "Htop", "-e", "htop"])
        .unwrap()
        .new_session(None)
        .unwrap();
    assert_eq!(
        (
            titled_exec.label.as_deref(),
            titled_exec.tab_label.as_deref()
        ),
        (Some("Htop"), Some("Htop"))
    );
    assert!(
        titled_exec.disposable,
        "--title names a disposable --exec session without --new"
    );
    assert!(
        !parse(&["rex-rune", "--title", "Htop"])
            .unwrap()
            .new_session(None)
            .unwrap()
            .disposable,
        "--title alone creates a shell session that stays open"
    );
    assert!(
        !parse(&["rex-rune", "--hold", "-e", "htop"])
            .unwrap()
            .new_session(None)
            .unwrap()
            .disposable,
        "--hold keeps the terminal and session open"
    );
    assert!(
        !parse(&["rex-rune", "--keep-session", "-e", "htop"])
            .unwrap()
            .new_session(None)
            .unwrap()
            .disposable,
        "--keep-session opts out of auto-close"
    );
    assert!(
        !parse(&["rex-rune", "--new", "work", "-e", "htop"])
            .unwrap()
            .new_session(None)
            .unwrap()
            .disposable,
        "--new explicitly creates a persistent session"
    );
    let parse_new = parse(&["rex-rune", "--new", "work"]).unwrap();
    assert_eq!(
        parse_new.new_session(None).unwrap().tab_label.as_deref(),
        Some(DEFAULT_TAB_LABEL)
    );
    assert!(
        !parse_new.creates_launch_session(),
        "--new sessions are remembered"
    );
    let dir = parse(&["rex-rune", "--dir", "/d"]).unwrap();
    assert!(dir.creates_launch_session());
    assert!(!dir.new_session(None).unwrap().disposable);
    let titled = parse(&["rex-rune", "--title", "Notes"]).unwrap();
    assert!(!titled.new_session(None).unwrap().disposable);
    let named = parse(&["rex-rune", "--new", "work", "--title", "Logs"]).unwrap();
    let named = named.new_session(None).unwrap();
    assert_eq!(
        (named.label.as_deref(), named.tab_label.as_deref()),
        (Some("work"), Some("Logs")),
        "--new names the session and --title its tab"
    );
    let long = "é".repeat(MAX_LABEL_CHARS + 5);
    let cut = parse(&["rex-rune", "--title", &long])
        .unwrap()
        .title
        .unwrap();
    assert_eq!(
        cut,
        "é".repeat(MAX_LABEL_CHARS),
        "cut on a character boundary"
    );
    let controls = parse(&["rex-rune", "--title", "\ta\nb\u{1b}[1m\r"]).unwrap();
    assert_eq!(
        controls.title.as_deref(),
        Some("a b [1m"),
        "Rex refuses control characters in a label"
    );
    let blank = parse(&["rex-rune", "--title", "\n\t"]).unwrap();
    assert_eq!(
        blank.new_session(None).unwrap().label,
        None,
        "a blank title names nothing"
    );

    let relative = parse(&["rex-rune", "--dir", "src/app"]).unwrap();
    let expected = std::env::current_dir().unwrap().join("src/app");
    assert_eq!(relative.dir.as_deref(), expected.to_str());
    assert!(std::path::Path::new(relative.dir.as_deref().unwrap()).is_absolute());
    for unix in ["/srv/app", "/"] {
        assert_eq!(
            parse(&["rex-rune", "--dir", unix]).unwrap().dir.as_deref(),
            Some(unix),
            "a server path is sent as given, even from a client whose paths have drives"
        );
    }

    for args in [
        &["rex-rune", "--hold"][..],
        &["rex-rune", "--keep-session"],
        &["rex-rune", "--app-id", "x"],
    ] {
        let options = parse(args).unwrap();
        assert!(!options.creates_session(), "{args:?}");
        assert_eq!(options.new_session(None), None, "{args:?}");
    }
}

#[test]
fn a_plain_launch_and_runes_own_flags_are_unchanged() {
    let plain = parse(&["rex-rune"]).unwrap();
    assert!(plain.exec.is_empty() && plain.dir.is_none() && plain.title.is_none());
    assert!(!plain.hold && plain.app_id.is_none() && !plain.creates_session());

    let snap = parse(&[
        "rex-rune",
        "--session",
        "work",
        "--",
        "--snap",
        "out.png",
        "-e",
    ])
    .unwrap();
    assert_eq!(snap.rune, ["--snap", "out.png", "-e"]);
    assert!(snap.exec.is_empty(), "an -e after `--` is Rune's");
    assert_eq!(snap.session.as_deref(), Some("work"));
}

#[test]
fn a_missing_command_and_conflicting_flags_are_usage_errors() {
    use clap::error::ErrorKind;
    for args in [
        &["rex-rune", "-e"][..],
        &["rex-rune", "--title", "T", "--exec"],
        &["rex-rune", "-e", ""],
        &["rex-rune", "--exec="],
    ] {
        let error = parse(args)
            .err()
            .unwrap_or_else(|| panic!("{args:?} parsed"));
        assert_eq!(error.exit_code(), 2, "{args:?}");
        assert!(error.to_string().contains("--exec"), "{args:?}: {error}");
    }
    for flag in [
        &["-e", "htop"][..],
        &["--dir", "/d"],
        &["--title", "T"],
        &["--hold"],
        &["--keep-session"],
    ] {
        for other in ["--session", "--block"] {
            let mut args = vec!["rex-rune", other, "x"];
            args.extend(flag);
            let error = parse(&args)
                .err()
                .unwrap_or_else(|| panic!("{args:?} parsed"));
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{args:?}");
            assert_eq!(error.exit_code(), 2);
        }
    }
    assert_eq!(
        parse(&["rex-rune", "--dir", ""]).err().map(|e| e.kind()),
        Some(ErrorKind::ValueValidation)
    );
}

#[test]
fn a_command_that_is_not_unicode_is_refused_by_name() {
    let bad = crate::platform::not_unicode("a");
    for args in [
        vec!["rex-rune".into(), "-e".into(), "cat".into(), bad.clone()],
        vec!["rex-rune".into(), "-e".into(), bad],
        vec!["rex-rune".into(), crate::platform::not_unicode("-e")],
    ] {
        let error = Options::try_from_arguments(args, false).err().unwrap();
        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidUtf8);
        assert_eq!(error.exit_code(), 2);
    }
}

#[test]
fn every_spelling_of_exec_starts_the_command() {
    for flag in [
        &["-e", "htop"][..],
        &["-ehtop"],
        &["-e=htop"],
        &["--exec", "htop"],
        &["--exec=htop"],
    ] {
        let mut args = vec!["rex-rune", "--title", "T"];
        args.extend(flag);
        args.extend(["-d", "5", "--", "--snap"]);
        let options = parse(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(
            options.exec,
            strings(&["htop", "-d", "5", "--", "--snap"]),
            "{args:?}"
        );
        assert!(options.rune.is_empty(), "{args:?}");
        for word in flag.iter().take(1) {
            assert!(is_exec_flag(std::ffi::OsStr::new(word)), "{word}");
        }
    }
    for word in ["--exe", "--execute", "-x", "e", "--", "--title=-e"] {
        assert!(!is_exec_flag(std::ffi::OsStr::new(word)), "{word}");
    }
    for args in [
        &["rex-rune", "-e="][..],
        &["rex-rune", "--session", "s", "-etrue"],
    ] {
        assert_eq!(
            parse(args).err().map(|e| e.exit_code()),
            Some(2),
            "{args:?}"
        );
    }
}

#[test]
fn help_lists_the_launch_flags() {
    use clap::CommandFactory as _;
    let help = Options::command().render_long_help().to_string();
    for flag in [
        "-e, --exec <COMMAND>",
        "--dir <DIR>",
        "--title <TITLE>",
        "--hold",
        "--keep-session",
        "--app-id <APP>",
    ] {
        assert!(help.contains(flag), "{flag} in\n{help}");
    }
}

#[test]
fn session_create_params_carry_only_what_was_given() {
    assert_eq!(
        NewSession::default().params(None),
        json!({"initial_windows":[{"layout":{"block":{"flavor":"com.superlogical.terminal.shell"}}}]}),
        "the server names the session and its tab"
    );
    let theme = SetTheme::new().background("#001528");
    let full = NewSession {
        label: Some("work".into()),
        tab_label: Some("Logs".into()),
        shell: Some("zsh".into()),
        command: strings(&["tail", "-f", "a b"]),
        cwd: Some("/srv/app".into()),
        hold: true,
        disposable: false,
    };
    assert_eq!(
        full.params(Some(&theme)),
        json!({"label":"work","initial_windows":[{"window_label":"Logs","layout":{"block":{
            "flavor":"com.superlogical.terminal.shell","options":{
                "shell":"zsh","theme":{"background":"#001528"},
                "command":["tail","-f","a b"],"exit":{"on_completion":false},"cwd":"/srv/app"}}}}]})
    );
}

/// The methods the client sends, in order, up to and including the next `method`.
async fn methods_until(server: &mut ThemeServer, method: &str) -> Vec<(String, Value)> {
    let mut seen = Vec::new();
    loop {
        let (name, payload) = tokio::time::timeout(Duration::from_secs(8), server.requests.recv())
            .await
            .unwrap_or_else(|_| panic!("no {method} after {seen:?}"))
            .unwrap();
        let done = name == method;
        seen.push((name, payload));
        if done {
            return seen;
        }
    }
}

#[tokio::test]
async fn a_launch_creates_its_session_once_and_selects_it() {
    let mut server = ThemeServer::start(&[("block:a", None)], None).await;
    let theme = SetTheme::new().background("#111111");
    let new = NewSession {
        label: Some("Htop".into()),
        tab_label: Some("Htop".into()),
        shell: None,
        command: strings(&["htop", "-d", "5"]),
        cwd: Some("/srv/app".into()),
        hold: true,
        disposable: false,
    };
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(new.clone()),
        None,
        true,
        Some(theme.clone()),
    );
    let sent = methods_until(&mut server, "session.create").await;
    assert_eq!(sent[0].0, "session.bootstrap");
    assert_eq!(sent.last().unwrap().1, new.params(Some(&theme)));
    until(&host, |m| m.selected.as_deref() == Some(OTHER)).await;

    // A reconnect attaches again but never creates a second session.
    host.commands.send(HostCommand::Reconnect).unwrap();
    methods_until(&mut server, "session.bootstrap").await;
    until(&host, |m| m.connected).await;
    host.commands
        .send(HostCommand::Request {
            method: "test.sentinel".into(),
            payload: json!({}),
        })
        .unwrap();
    let after = methods_until(&mut server, "test.sentinel").await;
    assert!(
        after.iter().all(|(name, _)| name != "session.create"),
        "{after:?}"
    );
    drop(host);
}

#[test]
fn a_session_link_is_read_on_the_command_line() {
    use crate::session_link::{LinkHost, SessionLink};
    let link = "rex://session?host=ssh://box&session=s&tab=w";
    for args in [
        &["rex-rune", link][..],
        &["rex-rune", "--config", "/private/workspace.json", link],
        &[
            "rex-rune",
            link,
            "--font-size=18",
            "--",
            "--snap",
            "out.png",
        ],
    ] {
        let options = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(
            options.session_link,
            Some(SessionLink {
                host: LinkHost::Endpoint("ssh://box".into()),
                session: "s".into(),
                window: Some("w".into()),
            }),
            "{args:?}"
        );
        assert!(!options.creates_session());
    }
    assert_eq!(parse(&["rex-rune"]).unwrap().session_link, None);
    let snapped = parse(&["rex-rune", "--", "rex://session?host=local&session=s"]).unwrap();
    assert_eq!(snapped.session_link, None, "after `--` it is Rune's");
}

#[test]
fn a_link_does_not_mix_with_flags_that_choose_or_create_a_session() {
    use clap::error::ErrorKind;
    let link = "rex://session?host=local&session=s";
    for flag in [
        &["--endpoint", "ssh://box"][..],
        &["--session", "s"],
        &["--block", "b"],
        &["--new", "n"],
        &["--dir", "/d"],
        &["--title", "T"],
        &["--hold"],
        &["--keep-session"],
        &["--check-update"],
        &["-e", "htop"],
    ] {
        let mut args = vec!["rex-rune", link];
        args.extend(flag);
        let error = parse(&args)
            .err()
            .unwrap_or_else(|| panic!("{args:?} parsed"));
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{args:?}");
        assert_eq!(error.exit_code(), 2);
    }
}

#[test]
fn a_refused_link_is_a_usage_error_that_never_repeats_it() {
    for (link, words) in [
        (
            "rex://pair?code=123456&token=s3cr3t",
            "does not support pairing links",
        ),
        (
            "rex://session?host=local&session=s&token=s3cr3t",
            "does not know",
        ),
        ("https://s3cr3t.example", "not a Rex link"),
    ] {
        let error = parse(&["rex-rune", link]).err().unwrap();
        assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        assert_eq!(error.exit_code(), 2);
        let said = error.to_string();
        assert!(said.contains(words), "{said}");
        assert!(!said.contains("s3cr3t"), "{said}");
    }
}

const LAUNCHED_SESSION: &str = "session:00000000-0000-0000-0000-000000000004";
const LAUNCHED_BLOCK: &str = "block:launched";
const LAUNCHED_WINDOW: &str = "window:launched";

#[derive(Default)]
struct ExecState {
    sessions: Vec<Value>,
    views: std::collections::HashMap<String, Value>,
    blocks: std::collections::HashMap<String, Vec<Value>>,
    list_blocks_fail: bool,
}

/// A mock Rex server for one `-e`/`--exec` launch: it creates a session with one launched
/// block, serves its view and full block inventory, and lets the test push block events.
struct ExecServer {
    endpoint: String,
    state: std::sync::Arc<std::sync::Mutex<ExecState>>,
    events: tokio::sync::mpsc::UnboundedSender<(String, Value)>,
    requests: tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
}

fn launched_view() -> Value {
    json!({"session_id":LAUNCHED_SESSION,"label":"disposable","revision":1,
        "windows":[{"window_id":LAUNCHED_WINDOW,"focused_block_id":LAUNCHED_BLOCK,
            "layers":[{"kind":"tiled","layout":{"block_id":LAUNCHED_BLOCK},
                "blocks":[{"block_id":LAUNCHED_BLOCK,"creator_name":"com.superlogical.terminal",
                    "placement":"placed"}]}]}]})
}

impl ExecServer {
    #[allow(clippy::result_large_err)] // tungstenite's callback fixes the error type.
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let state = std::sync::Arc::new(std::sync::Mutex::new(ExecState::default()));
        let server_state = state.clone();
        let (events, mut pushed) = tokio::sync::mpsc::unbounded_channel::<(String, Value)>();
        let (record, requests) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut seq = 1u64;
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut path = String::new();
                let mut ws = tokio_tungstenite::accept_hdr_async(
                    tcp,
                    |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                     mut response: tokio_tungstenite::tungstenite::handshake::server::Response| {
                        path = request.uri().path().to_owned();
                        if let Some(protocol) = request.headers().get("Sec-WebSocket-Protocol") {
                            response
                                .headers_mut()
                                .insert("Sec-WebSocket-Protocol", protocol.clone());
                        }
                        Ok(response)
                    },
                )
                .await
                .unwrap();
                if path != "/api/control" {
                    continue;
                }
                welcome(&mut ws, 24).await;
                loop {
                    let request: Value = tokio::select! {
                        message = ws.next() => match message {
                            Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
                            Some(Ok(_)) => continue,
                            _ => break,
                        },
                        Some((session_id, event)) = pushed.recv() => {
                            seq += 1;
                            send(
                                &mut ws,
                                json!({"type":"event","seq":seq,"payload":{
                                    "type":"session_event","payload":{
                                        "session_id":session_id,"event":event}}}),
                            )
                            .await;
                            continue;
                        }
                    };
                    seq += 1;
                    let method = request["method"].as_str().unwrap_or_default().to_owned();
                    let _ = record.send((method.clone(), request["payload"].clone()));
                    let session = request["payload"]["session_id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let payload = match method.as_str() {
                        "session.bootstrap" => {
                            let sessions = server_state.lock().unwrap().sessions.clone();
                            let mut boot = serde_json::to_value(boot()).unwrap();
                            boot["attach_all"]["sessions"] = json!(sessions);
                            boot["selected_session"] = Value::Null;
                            boot
                        }
                        "session.create" => {
                            let mut state = server_state.lock().unwrap();
                            state.sessions = vec![json!({
                                "session_id":LAUNCHED_SESSION, "label":"disposable"})];
                            state.views.insert(LAUNCHED_SESSION.into(), launched_view());
                            state.blocks.insert(
                                LAUNCHED_SESSION.into(),
                                vec![json!({"block_id":LAUNCHED_BLOCK,
                                    "placement":"placed","label":"shell",
                                    "window_id":LAUNCHED_WINDOW,
                                    "creator_name":"com.superlogical.terminal"})],
                            );
                            json!({"session_id":LAUNCHED_SESSION,"initial_windows":[{
                                "window_id":LAUNCHED_WINDOW,"block_ids":[LAUNCHED_BLOCK],
                                "revision":1}]})
                        }
                        "session.attach_all" => {
                            json!({"sessions": server_state.lock().unwrap().sessions.clone()})
                        }
                        "session.attach" | "session.view" => {
                            let view = {
                                let state = server_state.lock().unwrap();
                                state
                                    .views
                                    .get(&session)
                                    .filter(|_| {
                                        state.sessions.iter().any(|s| s["session_id"] == session)
                                    })
                                    .cloned()
                            };
                            match view {
                                Some(view) if method == "session.attach" => {
                                    json!({"client_id":"client:test","view":view})
                                }
                                Some(view) => view,
                                None => {
                                    send(
                                        &mut ws,
                                        json!({"type":"response","id":request["id"],
                                        "error":{"code":"session_not_found","message":"closed",
                                            "status":404}}),
                                    )
                                    .await;
                                    continue;
                                }
                            }
                        }
                        "session.list_blocks" => {
                            let listed = {
                                let state = server_state.lock().unwrap();
                                if state.list_blocks_fail {
                                    None
                                } else {
                                    Some(state.blocks.get(&session).cloned().unwrap_or_default())
                                }
                            };
                            match listed {
                                Some(blocks) => json!({"blocks": blocks}),
                                None => {
                                    send(
                                        &mut ws,
                                        json!({"type":"response","id":request["id"],
                                        "error":{"code":"internal","message":"cannot list blocks",
                                            "status":500}}),
                                    )
                                    .await;
                                    continue;
                                }
                            }
                        }
                        "session.destroy" => {
                            let mut state = server_state.lock().unwrap();
                            state.sessions.retain(|s| s["session_id"] != session);
                            state.views.remove(&session);
                            state.blocks.remove(&session);
                            json!({})
                        }
                        _ => json!({}),
                    };
                    reply(&mut ws, &request, seq, payload).await;
                }
            }
        });
        Self {
            endpoint,
            state,
            events,
            requests,
        }
    }

    fn set_empty(&self) {
        let mut state = self.state.lock().unwrap();
        state.views.insert(
            LAUNCHED_SESSION.into(),
            json!({"session_id":LAUNCHED_SESSION,"label":"disposable","revision":2,
                "windows":[]}),
        );
        state.blocks.insert(LAUNCHED_SESSION.into(), Vec::new());
    }

    fn set_view(&self, view: Value, blocks: Vec<Value>) {
        let mut state = self.state.lock().unwrap();
        state.views.insert(LAUNCHED_SESSION.into(), view);
        state.blocks.insert(LAUNCHED_SESSION.into(), blocks);
    }

    fn fail_list_blocks(&self, fail: bool) {
        self.state.lock().unwrap().list_blocks_fail = fail;
    }

    fn push(&self, session: &str, event: Value) {
        self.events.send((session.into(), event)).unwrap();
    }

    fn block_closed(&self, block: &str) {
        self.push(
            LAUNCHED_SESSION,
            json!({"type":"block_closed","payload":{"block_id":block,"reason":"exit"}}),
        );
    }

    fn drain_requests(&mut self) -> Vec<(String, Value)> {
        std::iter::from_fn(|| self.requests.try_recv().ok()).collect()
    }
}

async fn wait_created(host: &HostConnection) {
    until(host, |m| {
        m.selected.as_deref() == Some(LAUNCHED_SESSION)
            && m.views
                .get(LAUNCHED_SESSION)
                .is_some_and(|v| v.windows.len() == 1)
    })
    .await;
}

async fn wait_empty_view(host: &HostConnection, revision: u64) {
    until(host, |m| {
        m.views
            .get(LAUNCHED_SESSION)
            .is_some_and(|v| v.revision == revision && v.windows.is_empty())
    })
    .await;
}

async fn wait_auto_close(host: &HostConnection) -> auto_close::CloseRequest {
    until(host, |m| m.auto_close.is_some()).await;
    host.model.lock().unwrap().auto_close.clone().unwrap()
}

async fn requests_until_sentinel(
    server: &mut ExecServer,
    host: &HostConnection,
) -> Vec<(String, Value)> {
    host.commands
        .send(HostCommand::Request {
            method: "test.sentinel".into(),
            payload: json!({}),
        })
        .unwrap();
    let mut seen = Vec::new();
    loop {
        let (method, payload) =
            tokio::time::timeout(Duration::from_secs(8), server.requests.recv())
                .await
                .expect("the sentinel")
                .unwrap();
        if method == "test.sentinel" {
            return seen;
        }
        if method == "session.list_blocks" || method == "session.destroy" {
            seen.push((method, payload));
        }
    }
}

fn disposable() -> NewSession {
    parse(&["rex-rune", "-e", "sleep", "1"])
        .unwrap()
        .new_session(None)
        .unwrap()
}

#[tokio::test]
async fn a_disposable_exec_session_closes_once_after_its_command_exits() {
    let mut server = ExecServer::start().await;
    let new = disposable();
    assert!(new.disposable);
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(new.clone()),
        None,
        false,
        None,
    );
    wait_created(&host).await;
    let sent = server.drain_requests();
    let create = sent
        .iter()
        .find(|(method, _)| method == "session.create")
        .expect("session.create");
    assert_eq!(
        create.1["initial_windows"][0]["layout"]["block"]["options"]["command"],
        json!(["sleep", "1"])
    );
    assert!(
        create.1["initial_windows"][0]["layout"]["block"]["options"]
            .get("exit")
            .is_none(),
        "a disposable launch uses Rex's own command exit"
    );
    let waiting = requests_until_sentinel(&mut server, &host).await;
    assert!(
        waiting.is_empty(),
        "no inventory while the launched block is still in the view: {waiting:?}"
    );

    server.set_empty();
    server.block_closed(LAUNCHED_BLOCK);
    wait_empty_view(&host, 2).await;
    let request = wait_auto_close(&host).await;
    assert_eq!(request.session, LAUNCHED_SESSION);
    assert_eq!(request.epoch, host.model.lock().unwrap().connection_epoch);
    assert_eq!(request.view_revision, 2);
    let sent = server.drain_requests();
    let inventories: Vec<_> = sent
        .iter()
        .filter(|(method, _)| method == "session.list_blocks")
        .collect();
    assert_eq!(inventories.len(), 1);
    assert_eq!(inventories[0].1, json!({"session_id": LAUNCHED_SESSION}));

    // The UI sends the one close through Workspace::send_close's HostCommand::Close,
    // asking for no undo hold: Rex holds undo only for a session with a window.
    host.commands
        .send(HostCommand::Close {
            kind: HumanClose::Session,
            payload: json!({"session_id": request.session}),
            epoch: Some(request.epoch),
            undo_for_secs: Some(0),
        })
        .unwrap();
    until(&host, |m| m.sessions.is_empty()).await;
    let sent = server.drain_requests();
    let destroys: Vec<_> = sent
        .iter()
        .filter(|(method, _)| method == "session.destroy")
        .collect();
    assert_eq!(destroys.len(), 1);
    assert_eq!(destroys[0].1, json!({"session_id": LAUNCHED_SESSION}));
    assert!(
        sent.iter()
            .all(|(method, _)| method != "session.list_blocks"),
        "no second inventory read"
    );
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);
}

#[tokio::test]
async fn hold_keep_session_new_and_plain_launches_do_not_auto_close() {
    for args in [
        &["rex-rune", "--hold", "-e", "sleep", "1"][..],
        &["rex-rune", "--keep-session", "-e", "sleep", "1"],
        &["rex-rune", "--new", "work", "-e", "sleep", "1"],
    ] {
        let mut server = ExecServer::start().await;
        let new = parse(args).unwrap().new_session(None).unwrap();
        assert!(!new.disposable, "{args:?}");
        let host =
            HostConnection::spawn(server.endpoint.clone(), None, Some(new), None, false, None);
        wait_created(&host).await;
        server.set_empty();
        server.block_closed(LAUNCHED_BLOCK);
        wait_empty_view(&host, 2).await;
        let extra = requests_until_sentinel(&mut server, &host).await;
        assert!(extra.is_empty(), "{args:?}: {extra:?}");
        assert!(host.model.lock().unwrap().auto_close.is_none(), "{args:?}");
        drop(host);
    }

    let mut server = ExecServer::start().await;
    let host = HostConnection::spawn(server.endpoint.clone(), None, None, None, false, None);
    connected(&host).await;
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(
        server
            .drain_requests()
            .iter()
            .all(|(method, _)| method != "session.create"),
        "a plain launch creates nothing"
    );
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);
}

#[tokio::test]
async fn a_disposable_session_with_remaining_tabs_or_blocks_is_never_closed() {
    // Another tab remains when the launched block exits.
    let mut server = ExecServer::start().await;
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(disposable()),
        None,
        false,
        None,
    );
    wait_created(&host).await;
    server.set_view(
        json!({"session_id":LAUNCHED_SESSION,"label":"disposable","revision":2,
            "windows":[{"window_id":"window:other","focused_block_id":"block:other",
                "layers":[{"kind":"tiled","layout":{"block_id":"block:other"},
                    "blocks":[{"block_id":"block:other",
                        "creator_name":"com.superlogical.terminal"}]}]}]}),
        vec![
            json!({"block_id":"block:other","placement":"placed","label":"shell",
            "window_id":"window:other","creator_name":"com.superlogical.terminal"}),
        ],
    );
    server.block_closed(LAUNCHED_BLOCK);
    until(&host, |m| {
        m.views
            .get(LAUNCHED_SESSION)
            .is_some_and(|v| v.revision == 2 && v.windows.len() == 1)
    })
    .await;
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    // Closing the remaining tab later does not revive the auto-close.
    server.set_empty();
    server.block_closed("block:other");
    wait_empty_view(&host, 2).await;
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);

    // The view is empty but a detached block remains: the inventory refuses the close
    // once and is never read again.
    let mut server = ExecServer::start().await;
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(disposable()),
        None,
        false,
        None,
    );
    wait_created(&host).await;
    server.set_view(
        json!({"session_id":LAUNCHED_SESSION,"label":"disposable","revision":2,
            "windows":[]}),
        vec![json!({"block_id":"block:detached","placement":"detached",
            "label":"shell"})],
    );
    server.block_closed(LAUNCHED_BLOCK);
    wait_empty_view(&host, 2).await;
    let sent = requests_until_sentinel(&mut server, &host).await;
    assert_eq!(
        sent,
        [(
            "session.list_blocks".to_owned(),
            json!({"session_id": LAUNCHED_SESSION})
        )]
    );
    assert!(host.model.lock().unwrap().auto_close.is_none());
    server.block_closed("block:detached");
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);

    // A refused or failed inventory is unknown and is never retried.
    let mut server = ExecServer::start().await;
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(disposable()),
        None,
        false,
        None,
    );
    wait_created(&host).await;
    server.set_empty();
    server.fail_list_blocks(true);
    server.block_closed(LAUNCHED_BLOCK);
    wait_empty_view(&host, 2).await;
    let sent = requests_until_sentinel(&mut server, &host).await;
    assert_eq!(
        sent,
        [(
            "session.list_blocks".to_owned(),
            json!({"session_id": LAUNCHED_SESSION})
        )]
    );
    assert!(host.model.lock().unwrap().auto_close.is_none());
    server.fail_list_blocks(false);
    server.block_closed(LAUNCHED_BLOCK);
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);
}

#[tokio::test]
async fn a_reconnect_forgets_the_disposable_session_and_never_closes_it() {
    let mut server = ExecServer::start().await;
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        Some(disposable()),
        None,
        false,
        None,
    );
    wait_created(&host).await;
    let old_epoch = host.model.lock().unwrap().connection_epoch;
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| m.connected && m.connection_epoch != old_epoch).await;
    wait_created(&host).await;
    server.set_empty();
    server.block_closed(LAUNCHED_BLOCK);
    wait_empty_view(&host, 2).await;
    let extra = requests_until_sentinel(&mut server, &host).await;
    assert!(extra.is_empty(), "{extra:?}");
    assert!(host.model.lock().unwrap().auto_close.is_none());
    drop(host);
}
