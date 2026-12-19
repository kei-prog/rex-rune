//! Command launching (#311): a launch with `--exec`, `--dir` or `--title` creates exactly one
//! session and opens it instead of the saved workspace, and `--app-id` falls back to Rex
//! Rune's own id when a desktop could not use it. No Rex server.
use super::*;
use rex_rune::connection::DEFAULT_TAB_LABEL;
use rex_rune::settings::workspaces::{SavedLayout, SavedSlot, SavedWorkspace};

/// One saved host with a saved session and a saved multi-server workspace that shows it.
fn saved(scratch: &crate::app::scratch::Folder) -> (Settings, std::path::PathBuf) {
    let mut settings = Settings::default();
    let endpoint = "ssh://user@example.invalid".to_owned();
    settings.hosts[0].endpoint = endpoint.clone();
    settings.hosts[0].shell = Some("fish".into());
    settings.last_host = Some(endpoint.clone());
    settings
        .sessions
        .insert(endpoint.clone(), "previous".into());
    settings.experimental.multi_server_workspaces = true;
    settings.workspaces = vec![SavedWorkspace {
        id: "saved".into(),
        name: "Saved".into(),
        layout: Some(SavedLayout::Slot(SavedSlot {
            endpoint,
            session: "previous".into(),
            window: Some("w".into()),
            label: "previous".into(),
        })),
    }];
    settings.last_workspace = Some("saved".into());
    (settings, scratch.join("workspace.json"))
}

#[test]
fn a_command_launch_creates_one_session_instead_of_restoring_the_workspace() {
    let scratch = crate::app::scratch::Folder::new("launch-command");
    let (settings, path) = saved(&scratch);
    let launch = |args: &[&str]| offline_launch(args, settings.clone(), path.clone(), None);

    for args in [
        &["rex-rune"][..],
        &["rex-rune", "--app-id=org.example.App"],
        &["rex-rune", "--hold"],
    ] {
        let (ws, startup) = launch(args);
        assert_eq!(startup, [selecting("previous")], "{args:?}");
        assert_eq!(
            ws.slots.workspace_id(),
            Some("saved"),
            "{args:?} restores the workspace"
        );
    }

    let here = std::env::current_dir().unwrap();
    let cases = [
        (
            &[
                "rex-rune",
                "--app-id=org.example.Htop",
                "--title=Htop",
                "--dir=/srv/app",
                "--hold",
                "-e",
                "htop",
                "-d",
                "5",
            ][..],
            NewSession {
                label: Some("Htop".into()),
                tab_label: Some("Htop".into()),
                shell: Some("fish".into()),
                command: ["htop", "-d", "5"].map(String::from).into(),
                cwd: Some("/srv/app".into()),
                hold: true,
                disposable: false,
            },
        ),
        (
            &["rex-rune", "-e", "htop"],
            NewSession {
                tab_label: Some(DEFAULT_TAB_LABEL.into()),
                shell: Some("fish".into()),
                command: ["htop"].map(String::from).into(),
                disposable: true,
                ..Default::default()
            },
        ),
        (
            &[
                "rex-rune", "--new", "work", "--title", "Logs", "-e", "tail", "-f", "log",
            ],
            NewSession {
                label: Some("work".into()),
                tab_label: Some("Logs".into()),
                shell: Some("fish".into()),
                command: ["tail", "-f", "log"].map(String::from).into(),
                ..Default::default()
            },
        ),
        (
            &["rex-rune", "--dir", "src"],
            NewSession {
                tab_label: Some(DEFAULT_TAB_LABEL.into()),
                shell: Some("fish".into()),
                cwd: Some(here.join("src").into_os_string().into_string().unwrap()),
                ..Default::default()
            },
        ),
        (
            &["rex-rune", "--title", "Notes"],
            NewSession {
                label: Some("Notes".into()),
                tab_label: Some("Notes".into()),
                shell: Some("fish".into()),
                ..Default::default()
            },
        ),
    ];
    for (args, created) in cases {
        let (ws, startup) = launch(args);
        assert_eq!(
            startup,
            [StartupSession {
                preferred: None,
                create: Some(created),
            }],
            "{args:?}"
        );
        assert_eq!(
            ws.slots.workspace_id(),
            None,
            "{args:?} opens only its new session"
        );
    }
}

#[test]
fn a_command_launch_leaves_the_hosts_remembered_session_alone() {
    let scratch = crate::app::scratch::Folder::new("launch-remembered");
    let (settings, path) = saved(&scratch);
    let endpoint = settings.hosts[0].endpoint.clone();
    let mut disk = settings.clone();
    disk.save_merged(&path).unwrap();
    let selects = |args: &[&str]| {
        let (mut ws, _) = offline_launch(args, Settings::load(&path).unwrap(), path.clone(), None);
        let mut model = ws.hosts[0].model.clone();
        model.connected = true;
        model.sessions = vec![rexrs::api::session::Session {
            session_id: "created".into(),
            label: "created".into(),
        }];
        model.selected = Some("created".into());
        *ws.hosts[0].connection.model.lock().unwrap() = model;
        ws.sync(0, &mut rune::Tx::default());
        ws.save();
        (
            ws.settings.sessions.get(&endpoint).cloned(),
            Settings::load(&path)
                .unwrap()
                .sessions
                .get(&endpoint)
                .cloned(),
        )
    };
    for args in [
        &["rex-rune", "-e", "htop"][..],
        &["rex-rune", "--dir", "/d"],
        &["rex-rune", "--title", "T"],
    ] {
        assert_eq!(
            selects(args),
            (Some("previous".into()), Some("previous".into())),
            "{args:?}: the next plain launch reopens the session it would have"
        );
    }
    assert_eq!(
        selects(&["rex-rune", "--new", "work", "-e", "htop"]),
        (Some("created".into()), Some("created".into())),
        "a session made with --new is remembered as before"
    );
}

#[test]
fn a_disposable_exec_session_auto_closes_once_through_send_close() {
    use rex_rune::connection::auto_close::CloseRequest;
    use rex_rune::settings::interface::UndoClose;
    use rexrs::api::session::ViewResponse;

    const EPOCH: u64 = 7;
    const REVISION: u64 = 4;
    let created = "session:00000000-0000-0000-0000-000000000004";

    let fixture = |view: Option<ViewResponse>, request: CloseRequest, undo_close: UndoClose| {
        let mut ws = workspace();
        ws.settings.interface.undo_close = undo_close;
        let commands = capture_host(&mut ws, 0);
        let model = &mut ws.hosts[0].model;
        model.connected = true;
        model.connection_epoch = EPOCH;
        model.protocol.api_revision = Some(24);
        model.sessions = vec![session(created)];
        model.selected = Some(created.into());
        model.views.extend(view.map(|view| (created.into(), view)));
        *ws.hosts[0].connection.model.lock().unwrap() = ws.hosts[0].model.clone();
        ws.hosts[0].connection.model.lock().unwrap().auto_close = Some(request);
        (ws, commands)
    };
    let empty_view = || ViewResponse {
        revision: REVISION,
        ..Default::default()
    };

    let request = CloseRequest {
        epoch: EPOCH,
        session: created.into(),
        view_revision: REVISION,
    };
    let (mut ws, commands) = fixture(Some(empty_view()), request.clone(), UndoClose::Off);
    ws.sync(0, &mut rune::Tx::default());
    assert!(matches!(
        commands.try_recv(),
        Ok(HostCommand::Close {
            kind: rex_rune::connection::HumanClose::Session,
            payload,
            epoch: Some(epoch),
            undo_for_secs: Some(0),
        }) if payload == serde_json::json!({"session_id": created}) && epoch == EPOCH
    ));
    assert!(commands.is_empty(), "one close only");
    assert!(
        !ws.undo_until.contains_key(&ws.hosts[0].id),
        "an empty, windowless session cannot be held for Undo close"
    );
    assert!(
        ws.undo_close_blocked().is_some(),
        "the auto-close never offers Undo close when the limit is Off"
    );
    ws.sync(0, &mut rune::Tx::default());
    assert!(commands.is_empty(), "the request is taken once");

    for (view, request) in [
        (
            Some(empty_view()),
            CloseRequest {
                epoch: EPOCH - 1,
                ..request.clone()
            },
        ),
        (
            Some(
                serde_json::from_value(
                    serde_json::json!({"windows":[{"window_id":"w"}], "revision":REVISION}),
                )
                .unwrap(),
            ),
            request.clone(),
        ),
        (
            Some(ViewResponse {
                revision: REVISION + 1,
                ..Default::default()
            }),
            request.clone(),
        ),
        (
            None,
            CloseRequest {
                epoch: EPOCH,
                session: "session:missing".into(),
                view_revision: REVISION,
            },
        ),
    ] {
        let (mut ws, commands) = fixture(view, request, UndoClose::Off);
        ws.sync(0, &mut rune::Tx::default());
        assert!(
            commands.is_empty(),
            "stale, advanced or changed state sends nothing"
        );
    }
}

#[test]
fn an_unusable_app_id_falls_back_to_rex_runes_own() {
    let id = |requested: Option<&str>| {
        let mut log = Vec::new();
        let id = super::super::app_id(requested, &mut log);
        (id, String::from_utf8(log).unwrap())
    };
    assert_eq!(id(None), (super::super::APP_ID.into(), String::new()));
    assert_eq!(
        id(Some("org.example.Htop")),
        ("org.example.Htop".into(), String::new())
    );
    let longest = "a".repeat(255);
    assert_eq!(id(Some(&longest)), (longest.clone(), String::new()));
    for bad in [
        "",
        "tab\there",
        "line\nbreak",
        "\u{1b}[31m",
        &format!("{longest}a"),
    ] {
        let (chosen, log) = id(Some(bad));
        assert_eq!(chosen, super::super::APP_ID, "{bad:?}");
        assert_eq!(log.lines().count(), 1, "one warning for {bad:?}");
        assert!(log.contains("--app-id") && !log.contains('\u{1b}'), "{log}");
    }
}
