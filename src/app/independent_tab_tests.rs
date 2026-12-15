//! Every surface shows this client's own tab, not the one another client made active on the
//! server (#237), and Next tab and Previous tab step from it.
use super::*;
use rex_rune::connection::LocalTab;

/// Two tabs, `single` then `split`; the server says `server` is active, this client shows
/// `local`.
fn drifted(server: &str, local: &str) -> (Workspace, flume::Receiver<HostCommand>) {
    let (mut ws, rx) = tabbed_workspace(server);
    let index = usize::from(local == "split");
    ws.hosts[0].model.local_tabs.insert(
        "s".into(),
        LocalTab {
            window_id: local.into(),
            index,
            choice_seq: 0,
        },
    );
    (ws, rx)
}

fn selected(rt: &Runtime<Workspace>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .item_selected
}

fn navigations(rx: &flume::Receiver<HostCommand>) -> Vec<String> {
    rx.try_iter()
        .filter_map(|command| match command {
            HostCommand::Navigate { window, .. } => window,
            HostCommand::Request { method, .. } => {
                assert!(
                    !method.starts_with("session.focus_next_window")
                        && !method.starts_with("session.focus_previous_window"),
                    "the server's tab is never stepped: {method}"
                );
                None
            }
            _ => None,
        })
        .collect()
}

#[test]
fn every_surface_shows_this_clients_tab_not_the_servers() {
    let (mut ws, _rx) = drifted("split", "single");
    let model = &mut ws.hosts[0].model;
    model.programs.insert("block:a".into(), "nvim".into());
    assert_eq!(model.window().unwrap().window_id.as_deref(), Some("single"));
    assert_eq!(model.focused(), Some("block:a"));
    assert!(ws.tab_in_front(0, "s", "single"));
    assert!(!ws.tab_in_front(0, "s", "split"));
    ws.window_focused = true;
    assert!(ws.tab_seen(0, "s", "single"));
    assert!(!ws.tab_seen(0, "s", "split"));
    assert_eq!(ws.active_tab_place(), Some(("tab:single".into(), 0)));
    assert_eq!(ws.active_tab().map(|t| t.window), Some("single".to_owned()));
    // The session's icon is its shown tab's program, not the server's tab's (none: Shell).
    let ours = ws.session_icon(0, "s");
    let mut server = drifted("split", "single").0;
    server.hosts[0].model.local_tabs.clear();
    server.hosts[0]
        .model
        .programs
        .insert("block:a".into(), "nvim".into());
    assert!(!std::ptr::eq(ours, server.session_icon(0, "s")));

    // Commands lists both tabs; the current one is this client's.
    ws.picker(false);
    ws.panel.as_mut().unwrap().inputs[0].text = "tab".into();
    let current: Vec<_> = ws
        .entries()
        .into_iter()
        .filter_map(|e| match e.action {
            Intent::Tab(id) => Some((id, e.current)),
            _ => None,
        })
        .collect();
    assert!(
        current.contains(&("single".into(), true)) && current.contains(&("split".into(), false)),
        "{current:?}"
    );
    ws.panel = None;

    // The toolbar's pills, then the sidebar's rows.
    let mut rt = runtime(ws);
    rt.frame(1. / 60.);
    assert!(selected(&rt, "tab:single"));
    assert!(!selected(&rt, "tab:split"));
    assert!(has(&rt, "pane:block:a"), "the shown tab's pane is drawn");
    assert!(!has(&rt, "pane:block:b"), "the server's tab's pane is not");
    rt.update(|s, _| {
        s.settings.vertical_tabs = true;
        s.sidebar.set_open(true);
    });
    rt.frame(1. / 60.);
    assert!(selected(&rt, "sidebar-tab:0:s:single"));
    assert!(!selected(&rt, "sidebar-tab:0:s:split"));
    rt.update(|s, _| s.set_tab_position(rex_rune::settings::TabPosition::ByState));
    rt.frame(1. / 60.);
    for row in rt.state.terminals_by_state(std::time::Instant::now()) {
        assert_eq!(selected(&rt, &row.key()), row.tab.id == "single");
        if row.focused {
            assert_eq!(rt.state.active_tab_place().unwrap().0, row.key());
        }
    }
    rt.update(|s, _| s.switch_or_find());
    let index = rt.state.panel.as_ref().unwrap().selected;
    assert!(
        matches!(&rt.state.entries()[index].action, Intent::ActivityTab(t) if t.window.as_deref() == Some("single"))
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn another_clients_tab_switch_adds_no_history_and_still_notifies() {
    use rex_rune::connection::activity::ProgramState::*;
    let (mut ws, rx) = drifted("single", "single");
    ws.window_focused = true;
    ws.observe_navigation();
    ws.track_activity(0);
    // Another client switches the server's tab: this client's model keeps its own.
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    view.active_window_id = Some("split".into());
    view.revision += 1;
    ws.observe_navigation();
    // Back has nowhere to go: the other client's tab was never a visit of this window.
    ws.navigate_history(-1, &mut rune::Tx::default());
    assert!(navigations(&rx).is_empty());
    // A program needing input in the other client's tab is out of sight here, so it is news.
    let sent = ws.notification_outbox.sent.len();
    set_activity(&mut ws, "block:b", &[("", record(Blocked, true))]);
    assert_eq!(ws.notification_outbox.sent.len(), sent + 1);
    // One in this client's tab, while the window has focus, is not.
    set_activity(&mut ws, "block:a", &[("", record(Blocked, true))]);
    assert_eq!(ws.notification_outbox.sent.len(), sent + 1);
}

#[test]
fn next_and_previous_tab_step_from_this_clients_tab_and_stop_at_the_ends() {
    let mut tx = rune::Tx::default();
    for (server, local, name, expected) in [
        // The server's `split` would have no next tab; this client's `single` has one.
        ("split", "single", "client.tab.next", Some("split")),
        ("split", "single", "client.tab.previous", None),
        // The server's `single` would have no previous tab.
        ("single", "split", "client.tab.previous", Some("single")),
        ("single", "split", "client.tab.next", None),
    ] {
        let (mut ws, rx) = drifted(server, local);
        assert!(crate::app::actions::run(
            &mut ws,
            name,
            &serde_json::Value::Null,
            &mut tx
        ));
        assert_eq!(
            navigations(&rx),
            expected.map(str::to_owned).into_iter().collect::<Vec<_>>(),
            "{name} from {local} (server on {server})"
        );
    }
    // A second step before the first is answered starts from the tab it is going to.
    let (mut ws, rx) = drifted("split", "single");
    ws.hosts[0].model.views.get_mut("s").unwrap().windows.push(
        serde_json::from_value(serde_json::json!({"window_id": "third", "layers": []})).unwrap(),
    );
    for _ in 0..3 {
        crate::app::actions::run(
            &mut ws,
            "client.tab.next",
            &serde_json::Value::Null,
            &mut tx,
        );
    }
    assert_eq!(navigations(&rx), ["split", "third"]);
}

#[test]
fn next_tab_during_a_navigation_to_another_session_steps_that_session_or_nothing() {
    let mut tx = rune::Tx::default();
    let (mut ws, rx) = drifted("single", "single");
    ws.hosts[0].model.sessions.push(session("o"));
    // On its way to a session whose tabs are not known yet: nothing to step, and above all
    // not the session it is leaving.
    ws.select_visit(0, "o".into(), &mut tx);
    assert!(navigations(&rx).is_empty(), "the visit itself names no tab");
    crate::app::actions::run(
        &mut ws,
        "client.tab.next",
        &serde_json::Value::Null,
        &mut tx,
    );
    assert!(navigations(&rx).is_empty());
    // Once its tabs are known, Next tab steps there.
    ws.hosts[0].model.views.insert(
        "o".into(),
        serde_json::from_value(serde_json::json!({"revision": 1, "session_id": "o",
            "active_window_id": "o1", "windows": [
                {"window_id": "o1", "layers": []}, {"window_id": "o2", "layers": []}]}))
        .unwrap(),
    );
    crate::app::actions::run(
        &mut ws,
        "client.tab.next",
        &serde_json::Value::Null,
        &mut tx,
    );
    let sent: Vec<_> = rx
        .try_iter()
        .filter_map(|c| match c {
            HostCommand::Navigate {
                session,
                window: Some(window),
                ..
            } => Some((session, window)),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [("o".to_owned(), "o2".to_owned())]);
}

#[test]
fn next_tab_during_a_navigation_to_another_host_sends_nothing_to_the_old_one() {
    let mut tx = rune::Tx::default();
    let mut ws = workspace_hosts(2);
    for host in &mut ws.hosts[..2] {
        host.model = drifted("single", "single").0.hosts[0].model.clone();
    }
    let old = capture_host(&mut ws, 0);
    let new = capture_host(&mut ws, 1);
    // From host 0's first tab, Previous across sessions wraps to host 1's last tab and
    // settles before going there. Next tab on host 0 alone would go to its `split`.
    ws.cycle_tab(-1, &mut tx);
    assert!(
        ws.navigation
            .pending
            .as_ref()
            .is_some_and(|p| p.dispatch_at.is_some())
    );
    assert_eq!(ws.active, 0, "still on the old host until it settles");
    crate::app::actions::run(
        &mut ws,
        "client.tab.next",
        &serde_json::Value::Null,
        &mut tx,
    );
    assert!(
        navigations(&old).is_empty(),
        "nothing stepped on the host being left"
    );
    assert!(navigations(&new).is_empty());
}

/// The server's `active_window_id` is read in `connection/active_tab.rs` alone. Anywhere else
/// it would show another client's tab, which is what #237 fixed.
#[test]
fn only_active_tab_reads_the_servers_active_tab() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![root.join("connection.rs")];
    for dir in [root.join("app"), root.join("connection")] {
        let mut stack = vec![dir];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
    }
    let mut found = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        let in_tests = path
            .parent()
            .into_iter()
            .flat_map(|p| p.components())
            .any(|c| c.as_os_str().to_string_lossy().ends_with("_tests"));
        if in_tests || name.ends_with("tests.rs") || name == "active_tab.rs" {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        // Line by line, so a CRLF checkout reads the same: production code ends where an
        // inline `#[cfg(test)] mod tests {` begins.
        let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
        let end = lines
            .windows(2)
            .position(|pair| pair[0].trim() == "#[cfg(test)]" && pair[1].trim() == "mod tests {")
            .unwrap_or(lines.len());
        for (number, line) in lines[..end].iter().enumerate() {
            let mut rest: &str = line;
            while let Some(at) = rest.find(".active_window_id") {
                rest = &rest[at + ".active_window_id".len()..];
                // A call is the accessor; a field is the server's value.
                if !rest.starts_with('(') {
                    found.push(format!(
                        "{}:{}: {}",
                        path.display(),
                        number + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        files.len() > 100,
        "the source tree was read: {}",
        files.len()
    );
    assert!(
        found.is_empty(),
        "read the tab through HostModel::active_window_id:\n{}",
        found.join("\n")
    );
}
