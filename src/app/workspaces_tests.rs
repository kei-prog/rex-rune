//! Named workspaces: the view mode's transitions, what they keep on disk, and the sidebar,
//! empty canvas, menus and Settings that start them. Captured host commands, no Rex server.
use super::*;
use crate::app::{actions, navigation::Visit, slots, slots::workspaces as ws};
use rex_rune::connection::Visible;
use rex_rune::settings::workspaces::{SavedLayout, SavedSlot, SavedWorkspace};
use rex_rune::slots::{SlotId, SplitAxis};
use rune::{TextEdit, Tx};
use serde_json::{Value, json};

/// Two connected hosts, each showing its session `s{i}` with one tab `w`, multi-server
/// workspaces on and the sidebar open.
pub(super) fn two_hosts(size: (f32, f32)) -> (Workspace, [flume::Receiver<HostCommand>; 2]) {
    let mut ws = workspace_hosts(2);
    ws.settings.experimental.multi_server_workspaces = true;
    ws.sidebar.set_open(true);
    let receivers = [capture_host(&mut ws, 0), capture_host(&mut ws, 1)];
    for index in 0..2 {
        let session_id = format!("s{index}");
        let model = &mut ws.hosts[index].model;
        model.connected = true;
        model.connection_epoch = 7;
        model.protocol.api_revision = Some(22);
        model.sessions = vec![session(&session_id)];
        model.selected = Some(session_id.clone());
        model.views.insert(session_id, view_of(&["w"], index));
        ws.hosts[index].worker_selected = ws.hosts[index].model.selected.clone();
        ws.active = index;
        let sender = ws.hosts[index].connection.commands.clone();
        live_terminal(&mut ws, "block:shared", &sender);
    }
    ws.active = 0;
    ws.viewport = [size.0, size.1];
    (ws, receivers)
}

/// A session view whose tabs are `windows`, the first one active.
pub(super) fn view_of(windows: &[&str], host: usize) -> rexrs::api::session::ViewResponse {
    serde_json::from_value(json!({
        "revision": 1, "active_window_id": windows[0],
        "windows": windows.iter().map(|w| json!({
            "window_id": w, "label": format!("Tab {host} {w}"), "focused_block_id": "block:shared",
            "layers": [{"kind":"tiled", "layout":{"block_id":"block:shared"},
                "blocks":[{"block_id":"block:shared","creator_name":"com.superlogical.terminal"}]}]
        })).collect::<Vec<_>>()
    }))
    .unwrap()
}

/// Another session `id` on host `index`, with one tab `w`.
pub(super) fn add_session(ws: &mut Workspace, index: usize, id: &str) {
    let model = &mut ws.hosts[index].model;
    model.sessions.push(session(id));
    model.views.insert(id.into(), view_of(&["w"], index));
}

pub(super) fn frames(rt: &mut Runtime<Workspace>) {
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
}

fn help(rt: &Runtime<Workspace>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .help
}

fn text_of(rt: &Runtime<Workspace>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
}

fn menu(rt: &Runtime<Workspace>) -> Vec<(String, String, bool)> {
    rt.state
        .entries()
        .into_iter()
        .map(|e| (e.label, e.detail, e.enabled))
        .collect()
}

fn choose(rt: &mut Runtime<Workspace>, label: &str) {
    let entry = rt
        .state
        .entries()
        .into_iter()
        .find(|e| e.label == label)
        .unwrap_or_else(|| panic!("no {label}"));
    assert!(entry.enabled, "{label} is disabled");
    rt.update(|s, tx| s.perform(entry.action, tx));
    frames(rt);
}

/// What the hosts were told that changes a server: closes and focus moves.
fn server_changes(rx: &[flume::Receiver<HostCommand>; 2]) -> Vec<String> {
    rx.iter()
        .flat_map(|rx| rx.try_iter())
        .filter_map(|cmd| match cmd {
            HostCommand::Close { .. } => Some("close".to_owned()),
            HostCommand::Navigate { .. } => Some("navigate".to_owned()),
            HostCommand::LayoutDrop { .. } => Some("layout drop".to_owned()),
            HostCommand::Request { method, .. }
                if method.starts_with("session.focus") || method.contains("close") =>
            {
                Some(method)
            }
            _ => None,
        })
        .collect()
}

fn slot_sessions(s: &Workspace) -> Vec<(usize, Option<String>)> {
    s.slots
        .tree
        .leaves()
        .into_iter()
        .map(|id| {
            let slot = s.slots.get(id).unwrap();
            (s.host_index(slot.host).unwrap(), slot.session.clone())
        })
        .collect()
}

fn saved(endpoint: &str, session: &str) -> SavedLayout {
    SavedLayout::Slot(SavedSlot {
        endpoint: endpoint.into(),
        session: session.into(),
        window: Some("w".into()),
        label: format!("{session}-label"),
    })
}

#[test]
fn view_mode_predicates_name_each_state() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    assert!(!ws.slots.in_workspace() && !ws.slots.has_siblings());
    assert!(!ws.slots.is_empty_canvas());
    ws.new_workspace(&mut Tx::default());
    assert!(ws.slots.in_workspace() && ws.slots.is_empty_canvas());
    assert!(!ws.slots.has_siblings());
    let id = ws.slots.workspace_id().unwrap().to_owned();
    assert_eq!(ws.settings.last_workspace.as_deref(), Some(id.as_str()));
    ws.split_workspace(SplitAxis::Horizontal, &mut Tx::default());
    assert!(ws.slots.has_siblings() && !ws.slots.is_empty_canvas());
    ws.leave_workspace(&mut Tx::default());
    assert!(!ws.slots.in_workspace());
    assert_eq!(ws.settings.last_workspace, None);
    assert_eq!(ws.settings.workspaces.len(), 1, "leaving keeps it");
}

#[test]
fn the_sidebar_makes_opens_and_leaves_a_workspace() {
    let (ws, rx) = two_hosts((1024., 700.));
    let mut rt = runtime_at(ws, (1024., 700.));
    assert!(has(&rt, "workspaces-header") && has(&rt, "workspace-new-row"));
    assert!(!has(&rt, "workspace-new"));
    click(&mut rt, "workspace-new-row");
    frames(&mut rt);
    let id = rt.state.slots.workspace_id().unwrap().to_owned();
    assert_eq!(rt.state.settings.workspaces[0].name, "Workspace 1");
    assert!(has(&rt, &format!("workspace-row:{id}")));
    assert!(!has(&rt, "workspace-new-row") && has(&rt, "workspace-new"));
    assert!(has(&rt, "workspace-empty"));
    assert_eq!(
        text_of(&rt, "workspace-empty-title").as_deref(),
        Some("Workspace 1 is empty")
    );
    assert_eq!(
        text_of(&rt, "workspace-empty-hint").as_deref(),
        Some("Drag a session or tab here from the sidebar, or choose one.")
    );
    assert!(has(&rt, "workspace-empty-choose") && has(&rt, "workspace-empty-rename"));
    assert!(!has(&rt, "workspace-empty-sidebar"));
    assert!(has(&rt, "workspace-empty-tip"));
    assert!(!has(&rt, "grid:block:shared"), "no server view behind it");
    // The identity chip and the title name the workspace.
    assert!(rt.state.title.starts_with("Workspace 1 · "));
    assert_eq!(rt.state.title, "Workspace 1 · Rex");

    // A sidebar session goes back to one server's view and shows it there.
    click(&mut rt, "session:1:s1");
    frames(&mut rt);
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.active, 1);
    assert_eq!(rt.state.settings.last_workspace, None);
    assert_eq!(rt.state.settings.workspaces.len(), 1);
    assert!(!has(&rt, "workspace-empty") && has(&rt, "grid:block:shared"));

    click(&mut rt, &format!("workspace-row:{id}"));
    frames(&mut rt);
    assert_eq!(rt.state.slots.workspace_id(), Some(id.as_str()));
    assert!(has(&rt, "workspace-empty"));
    // A host header goes back too.
    click(&mut rt, "host-label:0");
    frames(&mut rt);
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.active, 0);
    let changes = server_changes(&rx);
    assert!(
        !changes.iter().any(|c| c == "close"),
        "nothing closes: {changes:?}"
    );
}

#[test]
fn the_empty_canvas_follows_the_sidebar_and_its_size() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.new_workspace(&mut Tx::default());
    ws.sidebar.set_open(false);
    let mut rt = runtime_at(ws, (1024., 700.));
    assert_eq!(
        text_of(&rt, "workspace-empty-hint").as_deref(),
        Some("Open the sidebar and drag a session here, or choose one.")
    );
    assert!(has(&rt, "workspace-empty-sidebar") && !has(&rt, "workspace-empty-rename"));
    click(&mut rt, "workspace-empty-sidebar");
    frames(&mut rt);
    assert!(rt.state.sidebar.is_open());
    click(&mut rt, "workspace-empty-choose");
    assert!(matches!(
        rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::SlotTarget(SlotId(0)))
    ));
    let row = rt
        .state
        .entries()
        .into_iter()
        .find(|e| matches!(&e.action, Intent::SlotTarget(_, v) if v.session == "s1"))
        .unwrap();
    rt.update(|s, tx| s.perform(row.action, tx));
    frames(&mut rt);
    assert!(!has(&rt, "workspace-empty"));
    assert!(has(&rt, "slot-header:0") && !has(&rt, "slot-swap:0"));
    assert_eq!(slot_sessions(&rt.state), [(1, Some("s1".into()))]);
    assert_eq!(rt.state.settings.workspaces[0].slot_count(), 1, "stored");

    let (mut ws, _rx) = two_hosts((640., 480.));
    ws.new_workspace(&mut Tx::default());
    ws.settings.sidebar_width = 360.;
    let rt = runtime_at(ws, (640., 200.));
    assert!(!has(&rt, "workspace-empty-tip"), "no room for the tip");
}

#[test]
fn nine_workspaces_at_most_and_names_fill_gaps() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    let tx = &mut Tx::default();
    for _ in 0..9 {
        ws.new_workspace(tx);
    }
    assert_eq!(ws.settings.workspaces.len(), 9);
    ws.new_workspace(tx);
    ws.open_in_split(
        Visit {
            host: ws.hosts[0].id,
            session: "s0".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    assert_eq!(ws.settings.workspaces.len(), 9);
    assert_eq!(
        ws.notices.last().map(|n| n.text.as_str()),
        Some(ws::LIMIT_NOTICE)
    );
    let second = ws.settings.workspaces[1].id.clone();
    ws.remove_workspace(&second, tx);
    ws.new_workspace(tx);
    assert_eq!(ws.settings.workspaces[8].name, "Workspace 2");
}

#[test]
fn rename_selects_the_name_and_refuses_a_blank_one() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.new_workspace(&mut Tx::default());
    let mut rt = runtime_at(ws, (1024., 700.));
    let id = rt.state.slots.workspace_id().unwrap().to_owned();
    rt.update(|s, tx| s.perform(Intent::ClientAction(ws::RENAME, Value::Null), tx));
    frames(&mut rt);
    let panel = rt.state.panel.as_ref().unwrap();
    assert!(matches!(&panel.kind, PanelKind::Form(Form::RenameWorkspace(f)) if *f == id));
    assert_eq!(panel.inputs[0].text, "Workspace 1");
    assert_eq!(
        (panel.inputs[0].anchor, panel.inputs[0].focus),
        (0, "Workspace 1".len())
    );
    assert!(has(&rt, &format!("workspace-target:{id}")));
    rt.update(|s, tx| {
        s.panel.as_mut().unwrap().inputs[0] = TextEdit::new("   ");
        s.submit(tx);
    });
    assert_eq!(
        rt.state.panel.as_ref().unwrap().error.as_deref(),
        Some(ws::BLANK_NAME)
    );
    rt.update(|s, tx| {
        s.panel.as_mut().unwrap().inputs[0] = TextEdit::new("  Build\tfarm  ");
        s.submit(tx);
    });
    frames(&mut rt);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.settings.workspaces[0].name, "Build farm");
    assert_eq!(rt.state.title, "Build farm · Rex");
    // A double-click on its row opens the same form.
    rt.update(|s, tx| s.leave_workspace(tx));
    frames(&mut rt);
    let key = format!("workspace-row:{id}");
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key.as_str()))
        .unwrap()
        .rect;
    for _ in 0..2 {
        rt.pointer_down(r[0] + 20., r[1] + r[3] / 2.);
        rt.pointer_up(r[0] + 20., r[1] + r[3] / 2.);
    }
    frames(&mut rt);
    assert!(matches!(
        rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::Form(Form::RenameWorkspace(_)))
    ));
}

#[test]
fn delete_asks_only_for_a_workspace_with_slots_and_closes_nothing() {
    let (ws, rx) = two_hosts((1024., 700.));
    let mut rt = runtime_at(ws, (1024., 700.));
    let tx = &mut Tx::default();
    rt.update(|s, tx| s.new_workspace(tx));
    let empty = rt.state.slots.workspace_id().unwrap().to_owned();
    rt.update(|s, tx| s.delete_workspace(&empty, tx));
    assert!(rt.state.panel.is_none(), "an empty one goes at once");
    assert!(rt.state.settings.workspaces.is_empty());
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.active, 0);

    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    let full = rt.state.slots.workspace_id().unwrap().to_owned();
    frames(&mut rt);
    secondary_click(&mut rt, &format!("workspace-row:{full}"));
    assert_eq!(
        menu(&rt)
            .into_iter()
            .map(|(l, _, e)| (l, e))
            .collect::<Vec<_>>(),
        [
            ("Rename workspace…", true),
            ("Move up", false),
            ("Move down", false),
            ("Leave workspace", true),
            ("Delete workspace…", true),
        ]
        .map(|(l, e)| (l.to_owned(), e))
    );
    choose(&mut rt, "Delete workspace…");
    let panel = rt.state.panel.as_ref().unwrap();
    assert!(matches!(&panel.kind, PanelKind::DeleteWorkspace(d) if *d == full));
    assert_eq!(panel.title, "Delete \"Workspace 1\"?");
    assert!(has(&rt, "cancel-close") && has(&rt, "confirm-close"));
    click(&mut rt, "cancel-close");
    assert_eq!(rt.state.settings.workspaces.len(), 1);
    rt.update(|s, tx| s.perform(Intent::ClientAction(ws::DELETE, Value::Null), tx));
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    click(&mut rt, "confirm-close");
    assert!(rt.state.settings.workspaces.is_empty());
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(
        rt.state.active, 1,
        "the focused slot's host stays on screen"
    );
    let _ = tx;
    assert!(server_changes(&rx).is_empty());
}

#[test]
fn switching_stores_each_layout_and_restores_it() {
    let (mut ws, rx) = two_hosts((1024., 700.));
    let tx = &mut Tx::default();
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Vertical,
        tx,
    );
    let first = ws.slots.workspace_id().unwrap().to_owned();
    assert_eq!(
        slot_sessions(&ws),
        [(0, Some("s0".into())), (1, Some("s1".into()))]
    );
    assert_eq!(ws.slots.focused, SlotId(1));
    assert_eq!(
        serde_json::to_value(&ws.settings.workspaces[0].layout).unwrap(),
        json!({"split":"down","ratio":0.5,
            "first":{"endpoint":ws.settings.hosts[0].endpoint,"session":"s0","window":"w","label":"s0-label"},
            "second":{"endpoint":ws.settings.hosts[1].endpoint,"session":"s1","window":"w","label":"s1-label"}})
    );
    ws.slots.tree.set_ratio(1, 0.3);
    ws.place_slots();
    ws.new_workspace(tx);
    assert_ne!(ws.slots.workspace_id(), Some(first.as_str()));
    assert!(ws.slots.is_empty_canvas());
    assert!(
        matches!(ws.settings.workspaces[0].layout, Some(SavedLayout::Split { ratio, .. }) if ratio == 0.3),
        "the first was stored on the way out"
    );
    ws.goto_workspace_index(1, tx);
    assert_eq!(ws.slots.workspace_id(), Some(first.as_str()));
    assert_eq!(
        slot_sessions(&ws),
        [(0, Some("s0".into())), (1, Some("s1".into()))]
    );
    assert_eq!(ws.slot_dividers()[0].ratio, 0.3);
    ws.goto_workspace_index(5, tx);
    assert_eq!(
        ws.notices.last().map(|n| n.text.as_str()),
        Some("There is no workspace 5.")
    );
    // Each host is shown only through its slots.
    let visible: Vec<_> = rx[1]
        .try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::VisibleWindows(v) => Some(v),
            _ => None,
        })
        .collect();
    assert!(matches!(visible.last(), Some(Visible::Windows(w)) if w[0].session == "s1"));
    assert!(server_changes(&rx).is_empty());
}

#[test]
fn closing_the_last_slot_keeps_an_empty_workspace() {
    let (mut ws, rx) = two_hosts((1024., 700.));
    let tx = &mut Tx::default();
    ws.new_workspace_from_view(tx);
    assert_eq!(slot_sessions(&ws), [(0, Some("s0".into()))]);
    assert!(!ws.slots.is_empty_canvas());
    ws.close_workspace_split(ws.slots.focused, tx);
    assert!(ws.slots.in_workspace() && ws.slots.is_empty_canvas());
    assert_eq!(ws.settings.workspaces.len(), 1);
    assert_eq!(ws.settings.workspaces[0].layout, None);
    assert!(server_changes(&rx).is_empty());
}

#[test]
fn navigation_in_a_workspace_stays_in_a_slot_or_goes_back_to_one_server() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    add_session(&mut ws, 0, "other");
    ws.hosts[1]
        .model
        .views
        .insert("s1".into(), view_of(&["w", "second"], 1));
    let tx = &mut Tx::default();
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    // A tab a slot shows: that slot.
    ws.select_window(0, "s0".into(), "w".into(), tx);
    assert!(ws.slots.in_workspace());
    assert_eq!(ws.slots.focused, SlotId(0));
    ws.focus_slot(SlotId(1), tx);
    // Another tab of the focused slot's session: the slot shows it, and keeps it.
    ws.select_window(1, "s1".into(), "second".into(), tx);
    assert!(ws.slots.in_workspace());
    assert_eq!(
        ws.slots.get(SlotId(1)).unwrap().window.as_deref(),
        Some("second")
    );
    assert!(ws.settings.workspaces[0].layout.as_ref().unwrap().contains(
        &ws.settings.hosts[1].endpoint,
        "s1",
        Some("second")
    ));
    // Anything else: one server's view, with the workspace kept.
    ws.select(0, "other".into(), tx);
    assert!(!ws.slots.in_workspace());
    assert_eq!(ws.active, 0);
    assert_eq!(ws.settings.workspaces[0].slot_count(), 2);
}

#[test]
fn a_launch_reopens_the_last_workspace_and_slots_settle_as_hosts_connect() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    let (e0, e1) = (
        ws.settings.hosts[0].endpoint.clone(),
        ws.settings.hosts[1].endpoint.clone(),
    );
    ws.settings.workspaces = vec![SavedWorkspace {
        id: "saved".into(),
        name: "Saved".into(),
        layout: Some(SavedLayout::Split {
            split: rex_rune::settings::workspaces::SavedSide::Right,
            ratio: 0.5,
            first: Box::new(saved(&e0, "s0")),
            second: Box::new(saved(&e1, "gone")),
        }),
    }];
    ws.settings.last_workspace = Some("saved".into());
    for host in &mut ws.hosts {
        host.model.connected = false;
    }
    ws.restore_last_workspace();
    assert_eq!(ws.slots.workspace_id(), Some("saved"));
    assert_eq!(ws.slot_state(SlotId(0)), Some(slots::SlotState::Offline));
    assert_eq!(ws.slot_state(SlotId(1)), Some(slots::SlotState::Offline));
    let mut rt = runtime_at(ws, (1024., 700.));
    // Host 0 connects with its session; host 1 without the saved one.
    rt.update(|s, tx| {
        for index in 0..2 {
            let mut model = s.hosts[index].model.clone();
            model.connected = true;
            *s.hosts[index].connection.model.lock().unwrap() = model;
            s.sync(index, tx);
        }
    });
    frames(&mut rt);
    assert_eq!(
        rt.state.slot_state(SlotId(0)),
        Some(slots::SlotState::Bound)
    );
    assert_eq!(
        rt.state.slot_state(SlotId(1)),
        Some(slots::SlotState::Missing)
    );
    assert!(has(&rt, "slot-empty:1") && has(&rt, "slot-empty-close"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("\"gone-label\" is no longer on test-1."))
    );
    // A host wake never stores the workspace: the missing slot is still saved.
    assert!(
        rt.state.settings.workspaces[0]
            .layout
            .as_ref()
            .unwrap()
            .contains(&e1, "gone", None)
    );
    // The session comes back: the slot shows it again.
    rt.update(|s, tx| {
        let mut model = s.hosts[1].model.clone();
        model.sessions.push(session("gone"));
        model.views.insert("gone".into(), view_of(&["w"], 1));
        *s.hosts[1].connection.model.lock().unwrap() = model;
        s.sync(1, tx);
    });
    assert_eq!(
        rt.state.slot_state(SlotId(1)),
        Some(slots::SlotState::Bound)
    );
}

#[test]
fn turning_the_preview_off_and_on_keeps_workspaces_on_disk() {
    let (ws, rx) = two_hosts((1024., 700.));
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    let id = rt.state.slots.workspace_id().unwrap().to_owned();
    let before = rt.state.settings.workspaces.clone();
    let _ = server_changes(&rx);
    rt.update(|s, tx| s.set_multi_server_workspaces(false, tx));
    frames(&mut rt);
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.settings.workspaces, before);
    assert_eq!(
        rt.state.settings.last_workspace.as_deref(),
        Some(id.as_str())
    );
    assert!(!has(&rt, "workspaces-header"));
    assert!(server_changes(&rx).is_empty(), "no focus or close requests");
    let saved = Settings::load(&rt.state.settings_path).unwrap();
    assert_eq!(saved.workspaces, before);
    assert_eq!(saved.last_workspace.as_deref(), Some(id.as_str()));
    // Every workspace intent is refused while it is off, before anything moves.
    rt.update(|s, tx| {
        s.perform(Intent::GotoWorkspace(1, id.clone()), tx);
        s.perform(Intent::ClientAction(ws::NEW, Value::Null), tx);
        s.perform(Intent::NewWorkspaceFromView, tx);
    });
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.settings.workspaces.len(), 1);
    rt.update(|s, tx| s.set_multi_server_workspaces(true, tx));
    frames(&mut rt);
    assert!(!rt.state.slots.in_workspace(), "on again, still one server");
    assert!(has(&rt, &format!("workspace-row:{id}")));
}

#[test]
fn removing_or_moving_a_host_updates_saved_workspaces() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    let tx = &mut Tx::default();
    ws.split_workspace(SplitAxis::Horizontal, tx);
    ws.leave_workspace(tx);
    ws.new_workspace(tx);
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    assert_eq!(slot_sessions(&ws), [(1, Some("s1".into()))]);
    ws.edit_host(
        1,
        "moved".into(),
        "unix:///nonexistent/moved.sock".into(),
        None,
    );
    assert!(
        ws.settings
            .workspaces
            .iter()
            .all(|w| w.layout.as_ref().unwrap().contains(
                "unix:///nonexistent/moved.sock",
                "s1",
                None
            ))
    );
    ws.remove_host(1, tx);
    assert_eq!(ws.settings.workspaces.len(), 2, "workspaces stay");
    assert_eq!(ws.settings.workspaces[0].slot_count(), 1);
    assert_eq!(ws.settings.workspaces[1].layout, None);
    assert!(ws.slots.is_empty_canvas(), "the open one is empty now");
}

#[test]
fn session_and_tab_menus_open_in_splits_and_add_to_workspaces() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    let tx = &mut Tx::default();
    ws.new_workspace(tx);
    let target = ws.settings.workspaces[0].id.clone();
    ws.leave_workspace(tx);
    let mut rt = runtime_at(ws, (1024., 700.));
    secondary_click(&mut rt, "session:1:s1");
    let rows = menu(&rt);
    assert_eq!(
        rows[..4]
            .iter()
            .map(|(l, d, e)| (l.as_str(), d.as_str(), *e))
            .collect::<Vec<_>>(),
        [
            ("Switch to session", "", true),
            ("Open in split right", "", true),
            ("Open in split down", "", true),
            ("Add to workspace…", "", true),
        ]
    );
    choose(&mut rt, "Add to workspace…");
    assert!(matches!(
        rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::AddToWorkspace(_))
    ));
    let width = super::pane_verb_tests::rect(&rt, "menu-surface")[2];
    assert!((200. ..=260.).contains(&width));
    assert!(rt.elements().iter().any(|e| !e.exiting
        && !e.text_cut
        && e.text.as_deref() == Some("New workspace with this session")));
    assert_eq!(
        menu(&rt),
        [
            (
                "New workspace with this session".to_owned(),
                String::new(),
                true
            ),
            ("Workspace 1".to_owned(), "Empty".to_owned(), true),
        ]
    );
    choose(&mut rt, "Workspace 1");
    assert!(!rt.state.slots.in_workspace(), "adding does not switch");
    assert_eq!(
        rt.state.notices.last().map(|n| n.text.as_str()),
        Some("Added to \"Workspace 1\".")
    );
    assert_eq!(rt.state.settings.workspaces[0].id, target);
    assert_eq!(rt.state.settings.workspaces[0].slot_count(), 1);
    rt.update(|s, _| {
        s.open_add_to_workspace(Visit {
            host: s.hosts[1].id,
            session: "s1".into(),
            window: None,
        })
    });
    assert_eq!(menu(&rt)[1].1, "Already there");
    assert!(!menu(&rt)[1].2);

    // Offline, a session's split rows say so.
    rt.update(|s, tx| {
        s.close_panel(tx);
        s.hosts[1].model.connected = false;
    });
    frames(&mut rt);
    secondary_click(&mut rt, "session:1:s1");
    let rows = menu(&rt);
    assert!(rows[1..4].iter().all(|(_, d, e)| d == "Offline" && !e));

    // A tab menu offers it beside its split rows.
    rt.update(|s, _| s.tab_menu(0, "s0", "w", (10., 10.)));
    let labels: Vec<_> = menu(&rt).into_iter().map(|(l, ..)| l).collect();
    let at = labels
        .iter()
        .position(|l| l == "Open in split down")
        .unwrap();
    assert_eq!(labels[at + 1], "Add to workspace…");
}

#[test]
fn settings_quick_start_makes_a_workspace_and_gets_out_of_the_way() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.sidebar.set_open(false);
    ws.settings.experimental.multi_server_workspaces = false;
    ws.perform(Intent::Settings, &mut Tx::default());
    ws.open_section(crate::app::panel::SettingsSection::Experimental);
    let mut rt = runtime_at(ws, (1024., 700.));
    for _ in 0..20 {
        rt.frame(1. / 60.);
    }
    for key in [
        "experimental-howto-create",
        "experimental-howto-add",
        "experimental-howto-back",
        "experimental-new-workspace",
    ] {
        assert!(has(&rt, key), "{key}");
    }
    assert_eq!(
        help(&rt, "experimental-new-workspace").as_deref(),
        Some("Turn on Multi-server workspaces first.")
    );
    click(&mut rt, "experimental-new-workspace");
    assert!(rt.state.settings.workspaces.is_empty());
    click(&mut rt, "experimental-multi-server-workspaces");
    assert!(rt.state.multi_server_enabled());
    assert!(rt.state.panel.is_some(), "Settings stays open");
    click(&mut rt, "experimental-new-workspace");
    frames(&mut rt);
    assert!(rt.state.panel.is_none());
    assert!(rt.state.sidebar.is_open());
    assert!(rt.state.slots.is_empty_canvas());
    assert!(has(&rt, "workspace-empty"));
}

#[test]
fn workspace_actions_are_local_and_listed_in_commands() {
    for name in [ws::NEW, ws::RENAME, ws::DELETE, ws::LEAVE, ws::GOTO] {
        let spec = actions::find(name).unwrap();
        assert!(matches!(spec.remote(), actions::Remote::Never(_)), "{name}");
        assert!(spec.requires_person() && spec.is_experimental(), "{name}");
    }
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.new_workspace(&mut Tx::default());
    ws.picker(false);
    let labels: Vec<_> = ws
        .entries()
        .into_iter()
        .map(|e| (e.label, e.enabled))
        .collect();
    for row in [
        "New workspace",
        "Rename workspace…",
        "Leave workspace",
        "Delete workspace…",
        "Choose session for this slot…",
        "Go to workspace 1: Workspace 1",
    ] {
        assert!(labels.contains(&(row.to_owned(), true)), "{row}");
    }
    let goto = ws
        .entries()
        .into_iter()
        .find(|e| e.label == "Go to workspace 1: Workspace 1")
        .unwrap();
    assert_eq!(
        goto.action.shortcut(),
        Some((ws::GOTO, json!({"index": 1})))
    );
    assert_eq!(goto.detail, "Open");
}

fn slot_at(endpoint: &str, session: &str, window: &str) -> SavedLayout {
    SavedLayout::Slot(SavedSlot {
        endpoint: endpoint.into(),
        session: session.into(),
        window: Some(window.into()),
        label: format!("{session}-label"),
    })
}

fn beside(first: SavedLayout, second: SavedLayout) -> SavedLayout {
    SavedLayout::Split {
        split: rex_rune::settings::workspaces::SavedSide::Right,
        ratio: 0.5,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// Host `index`'s worker reports `change` on its next wake.
fn wake(
    ws: &mut Workspace,
    index: usize,
    change: impl FnOnce(&mut rex_rune::connection::HostModel),
) {
    let mut model = ws.hosts[index].model.clone();
    change(&mut model);
    *ws.hosts[index].connection.model.lock().unwrap() = model;
    ws.sync(index, &mut Tx::default());
}

fn returned_select(ws: &mut Workspace, index: usize, session: &str) {
    let generation = ws.keymap_generation;
    let selected = ws.model().selected.clone();
    wake(ws, index, |model| {
        model
            .client_actions
            .push(rex_rune::connection::actions::Queued {
                generation,
                session: selected,
                block: None,
                action: rexrs::api::client::ClientAction {
                    action: actions::SELECT_SESSION.into(),
                    args: Some(json!({ "session_id": session })),
                },
            })
    });
}

#[test]
fn a_returned_session_select_stays_in_the_focused_slot() {
    let (mut ws, rx) = two_hosts((1024., 700.));
    add_session(&mut ws, 0, "other");
    add_session(&mut ws, 0, "third");
    let tx = &mut Tx::default();
    ws.open_in_split(
        Visit {
            host: ws.hosts[0].id,
            session: "other".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    let id = ws.slots.workspace_id().unwrap().to_owned();
    assert_eq!(ws.slots.focused, SlotId(1));
    let _ = server_changes(&rx);

    // Another slot's tab: skipped, nothing moves.
    returned_select(&mut ws, 0, "s0");
    assert_eq!(ws.slots.workspace_id(), Some(id.as_str()));
    assert_eq!(ws.settings.last_workspace.as_deref(), Some(id.as_str()));
    assert_eq!(ws.slots.focused, SlotId(1));
    assert_eq!(
        ws.notices.last().map(|n| n.text.as_str()),
        Some("Returned client action skipped: that tab is shown in another slot.")
    );
    assert!(server_changes(&rx).is_empty());

    // A session no slot shows: asked of its host for the focused slot, as a remote action
    // would be; the workspace stays open.
    returned_select(&mut ws, 0, "third");
    assert_eq!(ws.slots.workspace_id(), Some(id.as_str()));
    assert_eq!(ws.settings.last_workspace.as_deref(), Some(id.as_str()));
    assert_eq!(ws.slots.focused, SlotId(1));
    assert_eq!(ws.slots.leaves.len(), 2);
    assert_eq!(server_changes(&rx), ["navigate"]);
}

#[test]
fn adding_a_host_in_a_workspace_keeps_keys_and_screen_on_one_host() {
    let (mut ws, rx) = two_hosts((1024., 700.));
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        &mut Tx::default(),
    );
    assert_eq!(ws.active, 1);
    let existing = ws.settings.hosts[0].clone();

    // Finishing in the background keeps the focused slot's host in front.
    ws.add_host_as(existing.clone(), false, &mut Tx::default());
    assert!(ws.slots.in_workspace());
    assert_eq!(ws.active, 1);

    // A person adding it sees it in one server's view, and types to it.
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.update(|s, tx| s.add_host(existing, tx));
    frames(&mut rt);
    assert!(!rt.state.slots.in_workspace());
    assert_eq!(rt.state.active, 0);
    assert!(!has(&rt, "slot-header:0"));
    let _ = sent_keys(&rx[0]);
    let _ = sent_keys(&rx[1]);
    press(&mut rt, Key::Text("x".into()));
    assert_eq!(sent_keys(&rx[0]).len(), 1);
    assert!(sent_keys(&rx[1]).is_empty());
}

#[test]
fn an_experimental_action_with_bad_arguments_is_refused_before_anything_moves() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.settings.experimental.multi_server_workspaces = false;
    ws.picker(false);
    let walk = crate::app::focus_history::Walk {
        host: ws.hosts[0].id,
        epoch: 7,
        scope: Default::default(),
        cursor: None,
        pending_id: None,
        pending_deadline: None,
    };
    ws.focus_history.walk = Some(walk);
    for args in [Value::Null, json!({"index": 0}), json!({"index": "x"})] {
        ws.notices.clear();
        ws.perform(Intent::ClientAction(ws::GOTO, args), &mut Tx::default());
        assert!(matches!(
            ws.panel.as_ref().map(|p| &p.kind),
            Some(PanelKind::Picker(false))
        ));
        assert!(ws.focus_history.walk.is_some());
        assert_eq!(
            ws.notices.last().map(|n| n.text.as_str()),
            Some(slots::DISABLED_NOTICE)
        );
    }
}

#[test]
fn saved_tabs_survive_a_cold_launch_and_a_session_that_comes_back() {
    for missing in [false, true] {
        let (mut ws, _rx) = two_hosts((1024., 700.));
        let e1 = ws.settings.hosts[1].endpoint.clone();
        ws.settings.workspaces = vec![SavedWorkspace {
            id: "saved".into(),
            name: "Saved".into(),
            layout: Some(slot_at(&e1, "s1", "w2")),
        }];
        ws.settings.last_workspace = Some("saved".into());
        let model = &mut ws.hosts[1].model;
        model.views.clear();
        if missing {
            // Connected, and the session is not listed yet.
            model.sessions.clear();
        } else {
            model.connected = false;
        }
        ws.restore_last_workspace();
        let state = ws.slot_state(SlotId(0));
        assert_eq!(
            state,
            Some(if missing {
                slots::SlotState::Missing
            } else {
                slots::SlotState::Offline
            })
        );
        // The session list, then its view, in separate wakes.
        wake(&mut ws, 1, |m| {
            m.connected = true;
            m.sessions = vec![session("s1")];
        });
        let slot = ws.slots.get(SlotId(0)).unwrap();
        assert_eq!(
            (slot.session.as_deref(), slot.window.as_deref()),
            (Some("s1"), Some("w2")),
            "missing {missing}: kept until the tabs are known"
        );
        wake(&mut ws, 1, |m| {
            m.views.insert("s1".into(), view_of(&["w1", "w2"], 1));
        });
        let slot = ws.slots.get(SlotId(0)).unwrap();
        assert_eq!(
            slot.window.as_deref(),
            Some("w2"),
            "missing {missing}: the server-active w1 is not a change"
        );
        assert_eq!(ws.slot_state(SlotId(0)), Some(slots::SlotState::Bound));
        // Another client switching the server's active tab does not move the focused slot,
        // while an explicit tab choice by this client does (#237).
        wake(&mut ws, 1, |m| {
            m.views.get_mut("s1").unwrap().active_window_id = Some("w1".into());
        });
        assert_eq!(
            ws.slots.get(SlotId(0)).unwrap().window.as_deref(),
            Some("w2")
        );
        wake(&mut ws, 1, |m| {
            m.local_tabs.insert(
                "s1".into(),
                rex_rune::connection::LocalTab {
                    window_id: "w1".into(),
                    index: 0,
                    choice_seq: 1,
                },
            );
        });
        assert_eq!(
            ws.slots.get(SlotId(0)).unwrap().window.as_deref(),
            Some("w1")
        );
    }
}

#[test]
fn two_closed_tabs_of_one_session_land_on_different_tabs() {
    for missing in [false, true] {
        let (mut ws, _rx) = two_hosts((1024., 700.));
        let e1 = ws.settings.hosts[1].endpoint.clone();
        ws.hosts[1]
            .model
            .views
            .insert("s1".into(), view_of(&["w1", "w2"], 1));
        ws.settings.workspaces = vec![SavedWorkspace {
            id: "saved".into(),
            name: "Saved".into(),
            layout: Some(beside(
                slot_at(&e1, "s1", "gone1"),
                slot_at(&e1, "s1", "gone2"),
            )),
        }];
        if missing {
            ws.hosts[1].model.sessions.clear();
        }
        ws.enter_workspace("saved", &mut Tx::default());
        if missing {
            wake(&mut ws, 1, |m| m.sessions = vec![session("s1")]);
        }
        let windows: Vec<_> = [SlotId(0), SlotId(1)]
            .map(|id| ws.slots.get(id).unwrap().window.clone())
            .into();
        assert_eq!(
            windows,
            [Some("w1".to_owned()), Some("w2".to_owned())],
            "missing {missing}"
        );
    }
}

#[test]
fn a_slot_tab_pill_is_kept_with_the_workspace() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    ws.hosts[1]
        .model
        .views
        .insert("s1".into(), view_of(&["w", "second"], 1));
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        &mut Tx::default(),
    );
    let mut rt = runtime_at(ws, (1024., 700.));
    frames(&mut rt);
    click(&mut rt, "slot-tab:1:second");
    frames(&mut rt);
    let e1 = rt.state.settings.hosts[1].endpoint.clone();
    assert!(
        rt.state.settings.workspaces[0]
            .layout
            .as_ref()
            .unwrap()
            .contains(&e1, "s1", Some("second"))
    );
    let saved = Settings::load(&rt.state.settings_path).unwrap();
    assert!(
        saved.workspaces[0]
            .layout
            .as_ref()
            .unwrap()
            .contains(&e1, "s1", Some("second"))
    );
}

#[test]
fn removing_a_host_never_snapshots_the_live_canvas() {
    let (mut ws, _rx) = two_hosts((1024., 700.));
    add_session(&mut ws, 0, "other");
    let tx = &mut Tx::default();
    ws.open_in_split(
        Visit {
            host: ws.hosts[1].id,
            session: "s1".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    ws.split_workspace(SplitAxis::Vertical, tx);
    let id = ws.slots.workspace_id().unwrap().to_owned();
    let saved_before = ws.settings.workspaces[0].layout.clone().unwrap();
    assert_eq!(saved_before.slots().len(), 3);
    // A live change no gesture stored: a divider moved by a wake, say.
    ws.slots.tree.set_ratio(1, 0.3);
    let e1 = ws.settings.hosts[1].endpoint.clone();
    let removed = ws.hosts[1].id;
    ws.host_removed(&e1, removed, tx);
    assert_eq!(ws.slots.workspace_id(), Some(id.as_str()));
    let layout = ws.settings.workspaces[0].layout.clone().unwrap();
    assert_eq!(
        layout,
        saved_before.without(&|s| s.endpoint == e1).unwrap(),
        "the saved copy is transformed, not replaced by the live tree"
    );
    assert!(ws.slots.leaves.iter().all(|s| s.host != removed));
}

#[test]
fn returned_select_completion_and_cross_host_next_keep_slot_isolation() {
    let (mut ws, rx) = two_hosts((1024., 700.));
    add_session(&mut ws, 0, "other");
    let tx = &mut Tx::default();
    ws.open_in_split(
        Visit {
            host: ws.hosts[0].id,
            session: "other".into(),
            window: None,
        },
        SplitAxis::Horizontal,
        tx,
    );
    let id = ws.slots.workspace_id().unwrap().to_owned();
    assert_eq!(ws.slots.focused, SlotId(1));

    // Drop the cached view for s0 so the upfront check sees window=None, while slot 0 holds
    // s0's tab "w". A returned session.select starts Navigate; when the worker refreshes s0
    // and finds slot 0's tab "w" active, sync must not focus slot 0.
    let saved_view = ws.hosts[0].model.views.remove("s0").unwrap();
    ws.hosts[0].model.visible_windows = vec![rex_rune::connection::VisibleWindow {
        session: "other".into(),
        window: Some("w".into()),
    }];
    let _ = server_changes(&rx);
    returned_select(&mut ws, 0, "s0");
    assert_eq!(server_changes(&rx), ["navigate"]);
    let nav_id = ws.navigation.pending.as_ref().expect("pending").id;
    assert!(ws.navigation.pending.as_ref().unwrap().remote);

    let mut refreshed = ws.hosts[0].model.clone();
    refreshed.views.insert("s0".into(), saved_view);
    refreshed.selected = Some("s0".into());
    refreshed.navigation_result = Some((nav_id, true));
    *ws.hosts[0].connection.model.lock().unwrap() = refreshed;
    ws.sync(0, tx);
    assert_eq!(ws.slots.focused, SlotId(1), "sibling slot is never focused");
    assert_eq!(ws.slots.workspace_id(), Some(id.as_str()));

    // A returned session.next whose next stop is on another host must not send a cross-host
    // Navigate while keeping the current slot focused.
    let _ = server_changes(&rx);
    let generation = ws.keymap_generation;
    wake(&mut ws, 0, |model| {
        model
            .client_actions
            .push(rex_rune::connection::actions::Queued {
                generation,
                session: Some("other".into()),
                block: None,
                action: rexrs::api::client::ClientAction {
                    action: "client.session.next".into(),
                    args: None,
                },
            });
    });
    assert_eq!(ws.slots.focused, SlotId(1));
    assert_eq!(ws.slots.workspace_id(), Some(id.as_str()));
    assert!(
        rx[1]
            .try_iter()
            .all(|cmd| !matches!(cmd, HostCommand::Navigate { .. }))
    );
}

#[test]
fn recovering_missing_slots_reserves_valid_saved_tabs_before_fallbacks() {
    use rex_rune::settings::workspaces::{SavedLayout, SavedSide, SavedSlot, SavedWorkspace};

    let (mut ws, _rx) = two_hosts((1024., 700.));
    let e0 = ws.settings.hosts[0].endpoint.clone();
    // Host 0 temporarily has no s0 while the workspace opens.
    let original_session = ws.hosts[0].model.sessions.remove(0);
    let mut view = ws.hosts[0].model.views.remove("s0").unwrap();
    view.windows[0].window_id = Some("b".into());
    view.active_window_id = Some("b".into());
    let mut second = view.windows[0].clone();
    second.window_id = Some("c".into());
    view.windows.push(second);

    ws.settings.workspaces.push(SavedWorkspace {
        id: "ws-reserve".into(),
        name: "Reserve".into(),
        layout: Some(SavedLayout::Split {
            split: SavedSide::Right,
            ratio: 0.5,
            first: Box::new(SavedLayout::Slot(SavedSlot {
                endpoint: e0.clone(),
                session: "s0".into(),
                window: Some("closed".into()),
                label: "s0 · closed".into(),
            })),
            second: Box::new(SavedLayout::Slot(SavedSlot {
                endpoint: e0,
                session: "s0".into(),
                window: Some("b".into()),
                label: "s0 · b".into(),
            })),
        }),
    });
    let tx = &mut Tx::default();
    ws.enter_workspace("ws-reserve", tx);
    assert!(ws.slots.leaves.iter().all(|s| s.session.is_none()));

    let mut returned = ws.hosts[0].model.clone();
    returned.sessions.push(original_session);
    returned.views.insert("s0".into(), view);
    *ws.hosts[0].connection.model.lock().unwrap() = returned;
    ws.sync(0, tx);

    assert_eq!(
        ws.slots.get(SlotId(1)).unwrap().window.as_deref(),
        Some("b")
    );
    assert_eq!(
        ws.slots.get(SlotId(0)).unwrap().window.as_deref(),
        Some("c")
    );
}

#[test]
fn opening_and_recovering_a_tabless_session_shows_no_tabs_not_missing() {
    use rex_rune::settings::workspaces::{SavedLayout, SavedSlot, SavedWorkspace};

    let (mut ws, _rx) = two_hosts((1024., 700.));
    let e0 = ws.settings.hosts[0].endpoint.clone();
    let empty_view = {
        let v = ws.hosts[0].model.views.get_mut("s0").unwrap();
        v.windows.clear();
        v.active_window_id = None;
        v.clone()
    };
    ws.settings.workspaces.push(SavedWorkspace {
        id: "ws-notabs".into(),
        name: "Empty session".into(),
        layout: Some(SavedLayout::Slot(SavedSlot {
            endpoint: e0,
            session: "s0".into(),
            window: Some("gone".into()),
            label: "s0".into(),
        })),
    });
    let tx = &mut Tx::default();
    ws.enter_workspace("ws-notabs", tx);
    assert_eq!(
        ws.slots.get(SlotId(0)).unwrap().session.as_deref(),
        Some("s0")
    );
    assert_eq!(ws.slot_state(SlotId(0)), Some(slots::SlotState::NoTabs));

    // Also when the session disappears and comes back still tabless.
    let saved_session = ws.hosts[0].model.sessions[0].clone();
    let mut gone = ws.hosts[0].model.clone();
    gone.sessions.clear();
    gone.views.clear();
    *ws.hosts[0].connection.model.lock().unwrap() = gone;
    ws.sync(0, tx);
    assert_eq!(ws.slot_state(SlotId(0)), Some(slots::SlotState::Missing));

    let mut back = ws.hosts[0].model.clone();
    back.sessions.push(saved_session);
    back.views.insert("s0".into(), empty_view);
    *ws.hosts[0].connection.model.lock().unwrap() = back;
    ws.sync(0, tx);
    assert_eq!(
        ws.slots.get(SlotId(0)).unwrap().session.as_deref(),
        Some("s0")
    );
    assert_eq!(ws.slot_state(SlotId(0)), Some(slots::SlotState::NoTabs));
}
