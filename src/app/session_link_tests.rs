//! `rex://session` links (#420): Copy session link and Copy tab link in their menus, opening a
//! link from a later launch, and a launch that opens one. No Rex server.
use super::*;
use crate::app::{session_link::WAIT, tabs::TabAction};
use rex_rune::session_link::{LinkHost, SessionLink, parse};
use std::time::Instant;

const HOST1: &str = "unix:///nonexistent/rex-test-1.sock";

fn clipboard(rt: &mut Runtime<Workspace>) -> rune::clipboard::MemoryClipboard {
    let clipboard = rune::clipboard::memory();
    clipboard.set_text("untouched");
    rt.use_clipboard(&clipboard);
    clipboard
}

fn text(clipboard: &rune::clipboard::MemoryClipboard) -> String {
    clipboard.text().as_deref().cloned().unwrap_or_default()
}

fn noticed(ws: &Workspace, words: &str) -> bool {
    ws.notices.iter().any(|n| n.text.contains(words))
}

/// What a host was asked to show: (session, tab) for each navigation or selection.
fn visits(rx: &flume::Receiver<HostCommand>) -> Vec<(String, Option<String>)> {
    rx.try_iter()
        .filter_map(|c| match c {
            HostCommand::Navigate {
                session, window, ..
            } => Some((session, window)),
            HostCommand::Select(session) => Some((session, None)),
            _ => None,
        })
        .collect()
}

fn link(session: &str, window: Option<&str>) -> SessionLink {
    SessionLink {
        host: LinkHost::Endpoint(HOST1.into()),
        session: session.into(),
        window: window.map(Into::into),
    }
}

/// Host 0 connected on session "cur"; host 1 with sessions "a" and "b", "b" with tabs
/// "w1" and "w2", connected as `online` says.
fn two_hosts(
    online: bool,
) -> (
    Workspace,
    flume::Receiver<HostCommand>,
    flume::Receiver<HostCommand>,
) {
    let mut ws = workspace_hosts(2);
    ws.sidebar.toggle();
    let zero = capture_host(&mut ws, 0);
    let one = capture_host(&mut ws, 1);
    ws.hosts[0].model.connected = true;
    ws.hosts[0].model.sessions = vec![session("cur")];
    ws.hosts[0].model.selected = Some("cur".into());
    let model = &mut ws.hosts[1].model;
    model.connected = online;
    model.sessions = vec![session("a"), session("b")];
    model.views.insert(
        "b".into(),
        serde_json::from_value(serde_json::json!({
            "revision": 1, "session_id": "b", "active_window_id": "w1",
            "windows": [
                {"window_id": "w1", "label": "one", "layers": []},
                {"window_id": "w2", "label": "two", "layers": []}
            ]
        }))
        .unwrap(),
    );
    (ws, zero, one)
}

#[test]
fn copy_session_link_names_the_rows_session_offline_too_and_asks_the_server_nothing() {
    for online in [true, false] {
        let (ws, zero, one) = two_hosts(online);
        let mut rt = runtime(ws);
        let clipboard = clipboard(&mut rt);
        secondary_click(&mut rt, "session:1:b");
        let target = rt.state.panel.as_ref().unwrap().session.clone().unwrap();
        rt.update(|s, tx| s.perform(Intent::Session(target, SessionAction::CopyLink), tx));
        let copied = text(&clipboard);
        assert_eq!(
            copied,
            format!("rex://session?host={HOST1}&session=b"),
            "online {online}"
        );
        assert_eq!(parse(&copied), Ok(link("b", None)));
        assert!(noticed(&rt.state, "Copied session link to clipboard."));
        assert!(rt.state.panel.is_none(), "the menu closed");
        assert_eq!(rt.state.active, 0, "nothing was selected");
        assert!(
            zero.is_empty() && one.is_empty(),
            "the servers hear nothing"
        );
    }
}

#[test]
fn copy_tab_link_names_the_menus_tab_and_a_gone_session_copies_nothing() {
    for online in [true, false] {
        let (mut ws, zero, one) = two_hosts(online);
        ws.tab_menu(1, "b", "w2", (100., 100.));
        let target = ws.panel.as_ref().unwrap().tab.clone().unwrap();
        let copy = ws
            .entries()
            .into_iter()
            .find(|e| e.label == "Copy tab link")
            .unwrap();
        assert!(copy.enabled, "online {online}");
        let mut rt = runtime(ws);
        let clipboard = clipboard(&mut rt);
        let intent = copy.action;
        rt.update(move |s, tx| s.perform(intent, tx));
        let copied = text(&clipboard);
        assert_eq!(
            copied,
            format!("rex://session?host={HOST1}&session=b&tab=w2")
        );
        assert_eq!(parse(&copied), Ok(link("b", Some("w2"))));
        assert!(noticed(&rt.state, "Copied tab link to clipboard."));
        assert!(zero.is_empty() && one.is_empty());

        // The tab closed since the menu opened: nothing is copied.
        clipboard.set_text("untouched");
        rt.state.hosts[1].model.views.clear();
        rt.update(move |s, tx| s.perform(Intent::Window(target, TabAction::CopyLink), tx));
        assert_eq!(text(&clipboard), "untouched");
        assert!(noticed(&rt.state, "That tab is no longer available."));
    }
}

#[test]
fn copied_links_leave_out_what_a_saved_endpoint_keeps_secret() {
    let (mut ws, _zero, _one) = two_hosts(false);
    ws.settings.hosts[1].endpoint = "https://kim:hunter2@rex.example.com/?token=abc".into();
    let mut rt = runtime(ws);
    let clipboard = clipboard(&mut rt);
    let target = crate::app::panel::SessionTarget {
        host: 1,
        session: "a".into(),
        label: "a-label".into(),
    };
    rt.update(|s, tx| s.perform(Intent::Session(target, SessionAction::CopyLink), tx));
    assert_eq!(
        text(&clipboard),
        "rex://session?host=https://rex.example.com&session=a"
    );
}

#[test]
fn a_link_from_another_launch_selects_its_session_or_tab_on_its_host() {
    let (ws, zero, one) = two_hosts(true);
    let mut rt = runtime(ws);
    rt.update(|s, tx| s.open_session_link(link("a", None), tx));
    assert_eq!(rt.state.active, 1);
    assert_eq!(visits(&one), [("a".into(), None)]);
    rt.update(|s, tx| s.open_session_link(link("b", Some("w2")), tx));
    assert_eq!(visits(&one), [("b".into(), Some("w2".into()))]);
    assert!(visits(&zero).is_empty());

    // The host refuses the tab (it closed, or is another session's): the selection is
    // left as it was and the link says so.
    let id = rt.state.navigation.pending.as_ref().unwrap().id;
    rt.state.hosts[1].model.navigation_result = Some((id, false));
    rt.update(|s, _| s.observe_navigation());
    assert!(noticed(&rt.state, "That tab is no longer open"));
}

#[test]
fn a_closed_tab_link_waits_for_refusal_and_restores_the_previous_host() {
    for session_vanished in [false, true] {
        let (ws, _zero, one) = two_hosts(true);
        let mut rt = runtime(ws);
        rt.update(|s, tx| s.open_session_link(link("b", Some("missing")), tx));
        assert_eq!(visits(&one), [("b".into(), Some("missing".into()))]);
        rt.update(|s, _| s.observe_navigation());
        let id = rt.state.navigation.pending.as_ref().unwrap().id;
        assert!(!noticed(&rt.state, "That tab is no longer open"));

        rt.update(move |s, _| {
            if session_vanished {
                s.hosts[1]
                    .model
                    .sessions
                    .retain(|item| item.session_id != "b");
            } else {
                s.hosts[1].model.navigation_result = Some((id, false));
            }
            s.observe_navigation();
        });
        assert_eq!(rt.state.active, 0);
        assert!(rt.state.navigation.pending.is_none());
        assert!(noticed(&rt.state, "That tab is no longer open"));
    }
}

#[test]
fn a_link_that_cannot_be_opened_changes_nothing_and_says_why() {
    let (ws, zero, one) = two_hosts(true);
    let mut rt = runtime(ws);
    let cases: [(SessionLink, &str); 3] = [
        (link("gone", None), "That session is not open on test-1."),
        (
            SessionLink {
                host: LinkHost::Endpoint("ssh://nowhere.example".into()),
                session: "a".into(),
                window: None,
            },
            "No saved host matches this link.",
        ),
        (
            SessionLink {
                host: LinkHost::Local,
                session: "a".into(),
                window: None,
            },
            "No saved host matches this link.",
        ),
    ];
    for (link, words) in cases {
        rt.update(move |s, tx| s.open_session_link(link, tx));
        assert!(noticed(&rt.state, words), "{words}");
        assert_eq!(rt.state.active, 0);
        assert_eq!(rt.state.hosts[0].model.selected.as_deref(), Some("cur"));
    }
    assert!(zero.is_empty() && one.is_empty());

    // Two saved hosts with one endpoint: neither is guessed.
    rt.state.settings.hosts[0].endpoint = format!("{HOST1}/");
    rt.update(|s, tx| s.open_session_link(link("a", None), tx));
    assert!(noticed(
        &rt.state,
        "More than one saved host matches this link"
    ));
    assert!(zero.is_empty() && one.is_empty());
}

#[test]
fn a_link_never_dismisses_a_question_or_a_form() {
    let (mut ws, zero, one) = two_hosts(true);
    ws.open_panel(
        PanelKind::Form(Form::RenameSession(None)),
        "Rename session",
        &[("Session name", "", "half typed")],
    );
    let mut rt = runtime(ws);
    rt.update(|s, tx| s.open_session_link(link("a", None), tx));
    assert!(noticed(&rt.state, "Finish or cancel the open dialog"));
    let panel = rt.state.panel.as_ref().expect("the form stays");
    assert_eq!(panel.inputs[0].text, "half typed");
    assert_eq!(rt.state.active, 0);
    assert!(zero.is_empty() && one.is_empty());

    // A menu is not a question: it closes and the link opens.
    rt.update(|s, tx| {
        s.close_panel(tx);
        s.session_menu(0, "cur".into(), (10., 10.));
    });
    assert!(rt.state.panel.as_ref().is_some_and(|p| p.is_context_menu()));
    rt.update(|s, tx| s.open_session_link(link("a", None), tx));
    assert!(rt.state.panel.is_none());
    assert_eq!(visits(&one), [("a".into(), None)]);
}

#[test]
fn an_offline_link_is_refused_if_a_form_is_open_on_receipt_or_connection() {
    for form_already_open in [true, false] {
        let (ws, zero, one) = two_hosts(false);
        let mut rt = runtime(ws);
        rt.update(move |s, tx| {
            if !form_already_open {
                s.open_session_link(link("a", None), tx);
                assert!(s.links.pending.is_some());
            }
            s.open_panel(
                PanelKind::Form(Form::RenameSession(None)),
                "Rename session",
                &[("Session name", "", "half typed")],
            );
            if form_already_open {
                s.open_session_link(link("a", None), tx);
            } else {
                s.hosts[1].model.connected = true;
                s.settle_session_link(tx);
            }
        });
        assert!(noticed(&rt.state, "Finish or cancel the open dialog"));
        assert!(rt.state.links.pending.is_none());
        assert_eq!(
            rt.state.panel.as_ref().unwrap().inputs[0].text,
            "half typed"
        );
        assert_eq!(rt.state.active, 0);
        assert!(zero.is_empty() && one.is_empty());
    }
}

#[test]
fn a_link_waits_for_its_host_to_connect_and_gives_up_after_a_while() {
    let (ws, _zero, one) = two_hosts(false);
    let mut rt = runtime(ws);
    rt.update(|s, tx| s.open_session_link(link("b", Some("w1")), tx));
    assert!(noticed(
        &rt.state,
        "Opening the link once test-1 is connected."
    ));
    assert!(
        visits(&one).is_empty(),
        "nothing is sent to an offline host"
    );
    rt.state.hosts[1].model.connected = true;
    rt.update(|s, tx| {
        s.settle_session_link(tx);
    });
    assert_eq!(visits(&one), [("b".into(), Some("w1".into()))]);

    rt.state.hosts[1].model.connected = false;
    rt.update(|s, tx| s.open_session_link(link("a", None), tx));
    let late = Instant::now() + WAIT + std::time::Duration::from_secs(1);
    rt.update(move |s, tx| {
        s.poll_session_link(late, tx);
    });
    assert!(noticed(
        &rt.state,
        "Could not reach test-1 in time to open the link."
    ));
    rt.state.hosts[1].model.connected = true;
    rt.update(|s, tx| {
        s.settle_session_link(tx);
    });
    assert!(
        visits(&one).is_empty(),
        "a link that gave up stays given up"
    );
}

#[test]
fn a_launch_with_a_link_opens_its_saved_host_and_nothing_else() {
    let scratch = crate::app::scratch::Folder::new("launch-link");
    let path = scratch.join("workspace.json");
    let mut settings = Settings::default();
    settings.hosts[0].endpoint = "ssh://first.example".into();
    settings.hosts.push(Host {
        label: "Second".into(),
        endpoint: "ssh://second.example".into(),
        ..settings.hosts[0].clone()
    });
    settings.last_host = Some("ssh://first.example".into());
    settings
        .sessions
        .insert("ssh://first.example".into(), "remembered".into());
    let launch = |args: &[&str]| {
        offline_launch(
            args,
            settings.clone(),
            path.clone(),
            Some("ssh://from-env.example"),
        )
    };

    let (mut ws, startup) = launch(&[
        "rex-rune",
        "rex://session?host=ssh://second.example&session=s2&tab=w",
    ]);
    assert_eq!(ws.settings.hosts.len(), 2, "REX_SERVER adds no host");
    assert_eq!(ws.active, 1, "the link's host is on screen");
    assert_eq!(startup, [selecting("remembered"), selecting("s2")]);
    let rx = capture_host(&mut ws, 1);
    ws.hosts[1].model.connected = true;
    ws.hosts[1].model.sessions = vec![session("s2")];
    ws.hosts[1].model.selected = Some("s2".into());
    ws.settle_session_link(&mut rune::Tx::default());
    assert_eq!(visits(&rx), [("s2".into(), Some("w".into()))]);

    // A host that is not saved: no host is added, the saved ones open as usual.
    let (ws, startup) = launch(&[
        "rex-rune",
        "rex://session?host=ssh://third.example&session=s",
    ]);
    assert_eq!(ws.settings.hosts.len(), 2);
    assert_eq!(ws.settings.hosts[ws.active].endpoint, "ssh://first.example");
    assert_eq!(
        startup,
        [selecting("remembered"), StartupSession::default()]
    );
    assert!(noticed(&ws, "No saved host matches this link."));
    assert!(ws.links.pending.is_none());
}
