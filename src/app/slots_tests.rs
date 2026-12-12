use super::*;
use crate::app::navigation::Visit;
use crate::app::{actions, panel::SettingsSection, pinned_tabs, slots};
use rex_rune::connection::{Visible, VisibleWindow};
use rex_rune::slots::{SlotId, SplitAxis};
use serde_json::{Value, json};

fn fixture() -> (Runtime<Workspace>, [flume::Receiver<HostCommand>; 2]) {
    fixture_with(true)
}

fn fixture_with(multi: bool) -> (Runtime<Workspace>, [flume::Receiver<HostCommand>; 2]) {
    fixture_at(multi, (640., 480.))
}

/// Two connected hosts, each showing its one session's one tab, with Settings →
/// Experimental's multi-server workspaces on or off.
fn fixture_at(
    multi: bool,
    size: (f32, f32),
) -> (Runtime<Workspace>, [flume::Receiver<HostCommand>; 2]) {
    let (ws, receivers) = two_hosts(multi, size);
    (runtime_at(ws, size), receivers)
}

fn two_hosts(multi: bool, size: (f32, f32)) -> (Workspace, [flume::Receiver<HostCommand>; 2]) {
    let mut ws = workspace_hosts(2);
    ws.settings.experimental.multi_server_workspaces = multi;
    let receivers = [capture_host(&mut ws, 0), capture_host(&mut ws, 1)];
    for index in 0..2 {
        let session_id = format!("s{index}");
        let model = &mut ws.hosts[index].model;
        model.connected = true;
        model.sessions = vec![session(&session_id)];
        model.selected = Some(session_id.clone());
        model.views.insert(session_id, serde_json::from_value(json!({
            "revision": 1, "active_window_id": "w",
            "windows": [{
                "window_id": "w", "label": format!("Tab {index}"), "focused_block_id": "block:shared",
                "layers": [{"kind":"tiled", "layout":{"block_id":"block:shared"},
                    "blocks":[{"block_id":"block:shared","creator_name":"com.superlogical.terminal"}]}]
            }]
        })).unwrap());
        ws.hosts[index].worker_selected = ws.hosts[index].model.selected.clone();
        ws.active = index;
        let sender = ws.hosts[index].connection.commands.clone();
        live_terminal(&mut ws, "block:shared", &sender);
    }
    ws.active = 0;
    ws.viewport = [size.0, size.1];
    (ws, receivers)
}

fn rect(rt: &Runtime<Workspace>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn frames(rt: &mut Runtime<Workspace>) {
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
}

#[test]
fn stock_shape_then_right_and_down_workspace_splits() {
    for axis in [SplitAxis::Horizontal, SplitAxis::Vertical] {
        let (mut rt, rx) = fixture();
        assert!(has(&rt, "panes") && has(&rt, "grid:block:shared"));
        assert!(!has(&rt, "slot-header:0"));
        rt.update(|s, tx| s.split_workspace(axis, tx));
        assert_eq!(
            rt.state.notices.last().map(|n| n.text.as_str()),
            Some("Created \"Workspace 1\".")
        );
        frames(&mut rt);
        // The notice stays up, below the slot headers: Close slot is still under the pointer.
        let toast = rect(&rt, &format!("toast-{}", rt.state.notices[0].id));
        let apart = |a: [f32; 4], b: [f32; 4]| {
            a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1]
        };
        for key in ["slot-close:0", "slot-close:1", "slot-swap:0", "slot-swap:1"] {
            assert!(apart(toast, rect(&rt, key)), "{toast:?} covers {key}");
        }
        assert_eq!(rt.state.active, 1);
        assert!(has(&rt, "slot-header:0") && has(&rt, "slot-header:1"));
        let a = rect(&rt, "slot:0");
        let b = rect(&rt, "slot:1");
        let i = axis.dimension();
        assert!((b[i] - (a[i] + a[i + 2]) - crate::app::slots::GAP).abs() < 1.);
        assert!(rt.state.tab_in_front(0, "s0", "w"));
        assert!(rt.state.tab_in_front(1, "s1", "w"));
        click(&mut rt, "slot-close:1");
        // The workspace stays open with its one slot, chrome and all.
        assert!(!rt.state.slots.has_siblings());
        assert!(rt.state.slots.in_workspace());
        assert_eq!(rt.state.active, 0);
        assert!(has(&rt, "grid:block:shared"));
        assert!(has(&rt, "slot-header:0") && !has(&rt, "slot-swap:0"));
        rt.update(|s, tx| s.leave_workspace(tx));
        frames(&mut rt);
        assert!(!rt.state.slots.in_workspace());
        assert!(!has(&rt, "slot-header:0"));
        assert!(has(&rt, "grid:block:shared"));
        for commands in rx {
            assert!(
                !commands
                    .try_iter()
                    .any(|cmd| matches!(cmd, HostCommand::Close { .. }))
            );
        }
    }
}

#[test]
fn cycling_to_an_attached_tab_in_another_slot_focuses_it_immediately() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        s.hosts[0].model.attached.insert("s0".into());
        s.set_tab_position(rex_rune::settings::TabPosition::ByState);
    });
    assert_eq!(rt.state.active, 1);
    rt.update(|s, tx| s.cycle_tab(1, tx));
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.slots.focused, SlotId(0));
    assert!(rt.state.slots.has_siblings());
    assert!(rt.state.navigation.pending.is_none());
    for commands in rx {
        assert!(
            !commands
                .try_iter()
                .any(|c| matches!(c, HostCommand::Navigate { .. }))
        );
    }
}

#[test]
fn by_state_focuses_an_existing_split_and_marks_only_the_keyboard_slot() {
    let (mut rt, rx) = fixture_at(true, (1024., 900.));
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        s.set_tab_position(rex_rune::settings::TabPosition::ByState);
    });
    frames(&mut rt);
    assert!(has(&rt, "workspaces-header"));
    let rows = rt.state.terminals_by_state(std::time::Instant::now());
    assert_eq!(rows.iter().filter(|t| t.focused).count(), 1);
    let other = rows.iter().find(|t| !t.focused).unwrap();
    let host = other.tab.host;
    let key = other.key();
    for r in &rx {
        r.try_iter().count();
    }
    click(&mut rt, &key);
    assert!(rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, host);
    let rows = rt.state.terminals_by_state(std::time::Instant::now());
    assert_eq!(
        rows.iter()
            .filter(|t| t.focused)
            .map(|t| t.key())
            .collect::<Vec<_>>(),
        [key]
    );
    for r in &rx {
        assert!(
            !r.try_iter()
                .any(|c| matches!(c, HostCommand::Navigate { .. }))
        );
    }
}

#[test]
fn collision_and_edge_focus_only_move_the_local_slot() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    frames(&mut rt);
    click(&mut rt, "slot-picker:1");
    let row = rt
        .state
        .entries()
        .into_iter()
        .find(|e| e.label == "Tab 0")
        .unwrap();
    assert_eq!(row.detail, "Shown in split");
    rt.update(|s, tx| s.perform(row.action, tx));
    assert_eq!(rt.state.slots.focused, SlotId(0));
    assert_eq!(rt.state.active, 0);
    rt.update(|s, tx| {
        s.remote_dispatch = Some(s.hosts[0].id);
        s.focus_direction(&json!({"direction":"right"}), tx);
        s.remote_dispatch = None;
    });
    assert_eq!(rt.state.active, 0);
    assert!(rx[0].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Request { method, .. } if method == "session.focus_direction")));
    rt.update(|s, tx| s.focus_direction(&json!({"direction":"right"}), tx));
    assert_eq!(rt.state.active, 1);
    assert!(rx[1].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Request { method, payload } if method == "session.focus_block"
            && payload["session_id"] == "s1")));
}

#[test]
fn click_routes_to_its_host_and_offline_slot_leaves_the_other_grid() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    frames(&mut rt);
    let [x, y, w, h] = rect(&rt, "slot-body:0:0");
    rt.wheel_event(rune::WheelEvent::new(0., -80.).at(x + w / 2., y + h / 2.));
    frames(&mut rt);
    assert_eq!(rt.state.active, 1, "wheel does not focus a slot");
    assert!(rx[0].try_iter().any(|cmd| matches!(
        cmd,
        HostCommand::Terminal {
            command: rex_rune::connection::Command::Scroll(_),
            ..
        }
    )));
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_up(x + w / 2., y + h / 2.);
    frames(&mut rt);
    assert_eq!(rt.state.active, 0);
    rt.key(KeyEvent {
        key: Key::Text("x".into()),
        mods: Mods::default(),
    });
    frames(&mut rt);
    assert_eq!(sent_keys(&rx[0]).len(), 1);
    assert!(sent_keys(&rx[1]).is_empty());
    rt.update(|s, tx| s.focus_slot(SlotId(1), tx));
    rt.key_up(KeyEvent {
        key: Key::Text("x".into()),
        mods: Mods::default(),
    });
    frames(&mut rt);
    assert!(
        sent_keys(&rx[1]).is_empty(),
        "old key release must not reach host B"
    );
    rt.update(|s, _| s.hosts[1].model.connected = false);
    frames(&mut rt);
    assert!(has(&rt, "slot-empty:1"));
    assert!(has(&rt, "grid:block:shared"));
    assert!(rt.state.tab_in_front(0, "s0", "w"));
    assert!(!rt.state.tab_in_front(1, "s1", "w"));
}

#[test]
fn direction_focuses_an_offline_slot_without_sending_a_server_request() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        s.notices.clear();
        s.focus_slot(SlotId(0), tx);
        s.hosts[1].model.connected = false;
        assert!(
            s.hosts[1].model.window().is_some(),
            "offline layout stays cached"
        );
        s.focus_direction(&json!({"direction":"right"}), tx);
    });
    assert_eq!(rt.state.active, 1);
    assert_eq!(rt.state.slots.focused, SlotId(1));
    assert!(!rx[1].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Request { method, .. } if method == "session.focus_block")));
    assert!(rt.state.notices.is_empty());
}

#[test]
fn remote_select_from_another_visible_host_cannot_take_over_the_focused_slot() {
    use super::remote_tests::{code, pending};

    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        s.focus_slot(SlotId(0), tx);
        s.settings.hosts[1].remote_control = true;
        s.remote_perform(
            1,
            pending("session.select", json!({"session_id":"s1","window_id":"w"})),
            tx,
        );
    });
    let responses: Vec<_> = rx[1].try_iter().collect();
    let response = responses
        .iter()
        .find_map(|cmd| match cmd {
            HostCommand::PerformReply { outcome, .. } => Some(outcome.clone()),
            _ => None,
        })
        .unwrap();
    code(response, "refused");
    assert!(rt.state.remote_navigation.is_none());
    assert!(
        !responses
            .iter()
            .any(|cmd| matches!(cmd, HostCommand::Navigate { .. }))
    );
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.slots.focused, SlotId(0));
    assert_eq!(
        rt.state.slots.get(SlotId(0)).unwrap().host,
        rt.state.hosts[0].id
    );
    press(&mut rt, Key::Text("x".into()));
    assert_eq!(sent_keys(&rx[0]).len(), 1);
    assert!(sent_keys(&rx[1]).is_empty());
}

#[test]
fn closing_the_other_split_restores_its_host_to_server_active_tab() {
    let (mut rt, _) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        let host = s.hosts[1].id;
        let view = s.hosts[1].model.views.get_mut("s1").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("local-tab".into());
        view.windows.push(other);
        s.visit_slot(
            SlotId(1),
            Visit {
                host,
                session: "s1".into(),
                window: Some("local-tab".into()),
            },
            tx,
        );
        s.focus_slot(SlotId(0), tx);
        assert_eq!(
            s.hosts[1].model.foreground_window.as_deref(),
            Some("local-tab")
        );
        let mut stale = s.hosts[1].model.clone();
        stale.selected = s.hosts[1].worker_selected.clone();
        *s.hosts[1].connection.model.lock().unwrap() = stale;
        s.close_workspace_split(SlotId(1), tx);
        assert!(s.slots.in_workspace(), "closing a slot keeps the workspace");
        s.leave_workspace(tx);
        assert!(
            s.hosts
                .iter()
                .all(|h| h.model.foreground_window.is_none()
                    && h.model.selected == h.worker_selected)
        );
        s.sync(1, tx);
        s.activate_host(1, tx);
    });
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, 1);
    assert_eq!(
        rt.state.model().window().unwrap().window_id.as_deref(),
        Some("w")
    );
}

#[test]
fn remote_select_cannot_focus_a_sibling_tab_on_the_same_host() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        let host = s.hosts[0].id;
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("sibling".into());
        view.windows.push(other);
        s.visit_slot(
            SlotId(1),
            Visit {
                host,
                session: "s0".into(),
                window: Some("sibling".into()),
            },
            tx,
        );
        s.focus_slot(SlotId(0), tx);
        s.settings.hosts[0].remote_control = true;
        s.remote_perform(
            0,
            super::remote_tests::pending(
                "session.select",
                json!({"session_id":"s0","window_id":"sibling"}),
            ),
            tx,
        );
    });
    super::remote_tests::code(super::remote_tests::reply(&rx[0]), "refused");
    assert_eq!(rt.state.slots.focused, SlotId(0));
    assert!(rt.state.remote_navigation.is_none());
}

#[test]
fn server_session_change_focuses_the_sibling_resolved_from_the_incoming_view() {
    let (mut rt, _) = fixture();
    rt.update(|s, tx| {
        s.split_workspace(SplitAxis::Horizontal, tx);
        let host = s.hosts[0].id;
        s.hosts[0].model.sessions.push(session("next"));
        s.visit_slot(
            SlotId(1),
            Visit {
                host,
                session: "next".into(),
                window: None,
            },
            tx,
        );
        s.focus_slot(SlotId(0), tx);
        assert!(s.slots.get(SlotId(1)).unwrap().window.is_none());
        assert!(!s.model().views.contains_key("next"));

        let mut incoming = s.hosts[0].model.clone();
        let mut next = incoming.views["s0"].clone();
        next.active_window_id = Some("another-window".into());
        next.windows[0].window_id = next.active_window_id.clone();
        incoming.views.insert("next".into(), next);
        incoming.visible_windows = vec![
            VisibleWindow {
                session: "s0".into(),
                window: Some("w".into()),
            },
            VisibleWindow {
                session: "next".into(),
                window: None,
            },
        ];
        incoming.selected = Some("next".into());
        *s.hosts[0].connection.model.lock().unwrap() = incoming;
        s.sync(0, tx);
    });
    assert_eq!(rt.state.slots.focused, SlotId(1));
    let original = rt.state.slots.get(SlotId(0)).unwrap();
    assert_eq!(original.session.as_deref(), Some("s0"));
    assert_eq!(original.window.as_deref(), Some("w"));
    assert_eq!(rt.state.model().selected.as_deref(), Some("next"));
    assert_eq!(
        rt.state.model().foreground_window.as_deref(),
        Some("another-window")
    );
}

#[test]
fn dragging_regular_toolbar_tabs_keeps_the_trailing_pin_in_server_order() {
    let (mut ws, rx) = tabbed_workspace("single");
    ws.settings.experimental.multi_server_workspaces = true;
    let mut pin = ws.model().view().unwrap().windows[0].clone();
    pin.window_id = Some("saved".into());
    ws.hosts[0]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .windows
        .push(pin);
    let target = ws.current_tab("saved").unwrap();
    ws.toggle_pin(&target);
    let mut rt = runtime(ws);
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    let a = rect(&rt, "tab:single");
    let b = rect(&rt, "tab:split");
    let from = (a[0] + a[2] * 0.5, a[1] + a[3] * 0.5);
    let to = (b[0] + b[2] * 0.8, b[1] + b[3] * 0.5);
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    frames(&mut rt);
    rt.pointer_move(to.0, to.1);
    frames(&mut rt);
    assert!(has(&rt, "drag-insertion"));
    rt.pointer_up(to.0, to.1);
    frames(&mut rt);
    let moves: Vec<_> = rx
        .try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::LayoutDrop { operation, .. } => Some(operation.wire()),
            _ => None,
        })
        .collect();
    assert_eq!(
        moves,
        [(
            "session.move_window",
            json!({
                "session_id": "s", "window_id": "single", "before_window_id": "saved",
            })
        )]
    );
}

#[test]
fn picker_targets_the_chosen_slot_and_worker_active_changes_stay_in_the_focused_slot() {
    let (mut rt, _) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, _| {
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("w2".into());
        other.label = Some("Another tab".into());
        other.focused_block_id = None;
        other.layers.clear();
        view.windows.push(other);
    });
    frames(&mut rt);
    click(&mut rt, "slot-picker:1");
    let row = rt
        .state
        .entries()
        .into_iter()
        .find(|row| row.label == "Another tab")
        .unwrap();
    rt.update(|s, tx| s.perform(row.action, tx));
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.slots.focused, SlotId(1));
    assert_eq!(rt.state.model().foreground_window.as_deref(), Some("w2"));
    let before = rt.state.slots.get(SlotId(0)).unwrap().window.clone();
    rt.update(|s, tx| {
        let mut updated = s.hosts[0].model.clone();
        let view = updated.views.get_mut("s0").unwrap();
        let mut new = view.windows[1].clone();
        new.window_id = Some("w3".into());
        view.windows.push(new);
        view.active_window_id = Some("w3".into());
        updated.local_tabs.insert(
            "s0".into(),
            rex_rune::connection::LocalTab {
                window_id: "w3".into(),
                index: 2,
                choice_seq: 1,
            },
        );
        *s.hosts[0].connection.model.lock().unwrap() = updated;
        s.sync(0, tx);
    });
    assert_eq!(rt.state.model().foreground_window.as_deref(), Some("w3"));
    assert_eq!(rt.state.slots.get(SlotId(0)).unwrap().window, before);
}

/// Another client switching the server's tab never moves a slot (#237); this client's own
/// tab change moves the focused one.
#[test]
fn only_this_clients_tab_changes_move_the_focused_slot() {
    let (mut rt, _rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, tx| {
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("w2".into());
        other.focused_block_id = None;
        other.layers.clear();
        view.windows.push(other);
        s.focus_slot(SlotId(0), tx);
    });
    frames(&mut rt);
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.slots.focused, SlotId(0));
    let tab = |window: &str, index, choice_seq| rex_rune::connection::LocalTab {
        window_id: window.into(),
        index,
        choice_seq,
    };
    let publish =
        |rt: &mut Runtime<Workspace>, server: &str, local: rex_rune::connection::LocalTab| {
            rt.update(|s, tx| {
                let mut updated = s.hosts[0].model.clone();
                updated.views.get_mut("s0").unwrap().active_window_id = Some(server.into());
                updated.local_tabs.insert("s0".into(), local);
                *s.hosts[0].connection.model.lock().unwrap() = updated;
                s.sync(0, tx);
            });
        };
    publish(&mut rt, "w", tab("w", 0, 0));
    publish(&mut rt, "w2", tab("w", 0, 0));
    assert_eq!(
        rt.state.slots.get(SlotId(0)).unwrap().window.as_deref(),
        Some("w")
    );
    assert!(rt.state.tab_in_front(0, "s0", "w"));
    publish(&mut rt, "w2", tab("w2", 1, 1));
    assert_eq!(
        rt.state.slots.get(SlotId(0)).unwrap().window.as_deref(),
        Some("w2")
    );
    assert_eq!(rt.state.model().foreground_window.as_deref(), Some("w2"));
}

#[test]
fn closing_an_unrelated_tab_keeps_a_valid_focused_slot() {
    let (mut rt, _rx) = fixture();
    rt.update(|s, tx| {
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let base = view.windows[0].clone();
        for id in ["w2", "w3"] {
            let mut extra = base.clone();
            extra.window_id = Some(id.into());
            extra.focused_block_id = None;
            extra.layers.clear();
            view.windows.push(extra);
        }
        s.hosts[0].model.local_tabs.insert(
            "s0".into(),
            rex_rune::connection::LocalTab {
                window_id: "w".into(),
                index: 0,
                choice_seq: 0,
            },
        );
        s.split_workspace(SplitAxis::Horizontal, tx);
        let to = visit(s, 0, "s0", Some("w3"));
        s.visit_slot(SlotId(0), to, tx);
    });
    frames(&mut rt);
    assert_eq!(
        rt.state.slots.get(SlotId(0)).unwrap().window.as_deref(),
        Some("w3")
    );
    // Another client closes tab `w` (the local session choice). `settle_tabs` falls back to
    // `w2` without bumping `choice_seq`; the valid focused slot on `w3` must stay on `w3`.
    rt.update(|s, tx| {
        let mut updated = s.hosts[0].model.clone();
        let view = updated.views.get_mut("s0").unwrap();
        view.windows.retain(|w| w.window_id.as_deref() != Some("w"));
        view.active_window_id = Some("w2".into());
        updated.settle_tabs();
        assert_eq!(updated.active_window_id("s0"), Some("w2"));
        assert_eq!(updated.active_tab_choice_seq("s0"), Some(0));
        *s.hosts[0].connection.model.lock().unwrap() = updated;
        s.sync(0, tx);
    });
    assert_eq!(
        rt.state.slots.get(SlotId(0)).unwrap().window.as_deref(),
        Some("w3")
    );
}

#[test]
fn lock_keys_do_not_reach_pty_during_workspace_divider_drag() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    frames(&mut rt);
    let [x, y, w, h] = rect(&rt, "slot-divider:1");
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40., y);
    rt.frame(1. / 60.);
    assert!(rt.state.slot_drag.is_some());
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    for key in [Key::CapsLock, Key::NumLock] {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
    }
    for commands in rx {
        assert!(
            !commands
                .try_iter()
                .any(|cmd| matches!(cmd, HostCommand::Terminal { .. })),
            "lock keys must not reach PTY during workspace divider drag"
        );
    }
}

#[test]
fn endpoint_edit_migrates_pinned_tabs_while_removal_prunes_them() {
    let (mut rt, _rx) = fixture();
    let old_ep = rt.state.settings.hosts[1].endpoint.clone();
    let new_ep = "ssh://moved-beta.example".to_owned();
    rt.update(|s, _| {
        s.settings.pinned_tabs.push(rex_rune::settings::PinnedTab {
            endpoint: old_ep.clone(),
            session: "s1".into(),
            window: "w".into(),
            label: "Beta tab".into(),
        });
        s.edit_host(1, "Beta".into(), new_ep.clone(), None);
    });
    assert_eq!(rt.state.settings.pinned_tabs.len(), 1);
    assert_eq!(rt.state.settings.pinned_tabs[0].endpoint, new_ep);
    rt.update(|s, tx| s.remove_host(1, tx));
    assert!(rt.state.settings.pinned_tabs.is_empty());
}

#[test]
fn server_action_in_workspace_captures_focused_slot_window() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut second = view.windows[0].clone();
        second.window_id = Some("w2".into());
        view.windows.push(second);
        s.hosts[0].model.local_tabs.insert(
            "s0".into(),
            rex_rune::connection::LocalTab {
                window_id: "w".into(),
                index: 0,
                choice_seq: 0,
            },
        );
        s.split_workspace(SplitAxis::Horizontal, tx);
        let to = visit(s, 0, "s0", Some("w2"));
        s.visit_slot(SlotId(0), to, tx);
    });
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    rt.update(|s, tx| {
        crate::app::commands::Run::ServerAction("dev_layout".into()).run(s, tx);
    });
    let sent: Vec<HostCommand> = rx[0].try_iter().collect();
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        HostCommand::Action {
            request,
            window: rex_rune::connection::ActionWindow::Tab(w),
            ..
        } if request.action == "dev_layout" && w == "w2"
    )));

    // An opening workspace slot with a selected session but no cached view/window yet must
    // mark its target as Unresolved rather than falling back to Server mode.
    rt.update(|s, tx| {
        s.hosts[0].model.views.clear();
        s.hosts[0].model.foreground_window = None;
        if let Some(slot) = s.slots.leaves.iter_mut().find(|slot| slot.id == SlotId(0)) {
            slot.window = None;
        }
        crate::app::commands::Run::ServerAction("dev_layout".into()).run(s, tx);
    });
    let sent: Vec<HostCommand> = rx[0].try_iter().collect();
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        HostCommand::Action {
            request,
            window: rex_rune::connection::ActionWindow::Unresolved,
            ..
        } if request.action == "dev_layout"
    )));
}

#[test]
fn workspace_divider_escape_restores_the_ratio_without_terminal_input() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, _| s.open_search());
    frames(&mut rt);
    assert!(has(&rt, "search-field:block:shared"));
    let [x, y, w, h] = rect(&rt, "slot-divider:1");
    let (x, y) = (x + w / 2., y + h / 2.);
    let before = rect(&rt, "slot:0")[2];
    rt.pointer_down(x, y);
    rt.pointer_move(x + 70., y);
    rt.frame(1. / 60.);
    assert!(rect(&rt, "slot:0")[2] > before + 50.);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.pointer_move(x + 100., y);
    rt.pointer_up(x + 100., y);
    frames(&mut rt);
    assert!((rect(&rt, "slot:0")[2] - before).abs() < 1.);
    assert!(rt.state.slot_drag.is_none());
    assert!(
        has(&rt, "search-field:block:shared"),
        "Escape only cancels the drag"
    );
    for commands in rx {
        assert!(
            !commands
                .try_iter()
                .any(|cmd| matches!(cmd, HostCommand::Terminal { .. }))
        );
    }
}

#[test]
fn multi_host_pins_fit_switch_slots_and_unpin_while_offline() {
    let (mut rt, _) = fixture();
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
    });
    frames(&mut rt);
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
    });
    frames(&mut rt);
    assert!(has(&rt, "pinned-tab:0") && has(&rt, "pinned-tab:1"));
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    let labels: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("pinned-label:"))
        })
        .filter_map(|e| e.text)
        .collect();
    assert_eq!(labels, ["test-0 · Tab 0", "test-1 · Tab 1"]);
    let [x, _, w, _] = rect(&rt, "settings");
    assert!(
        x + w <= 641.,
        "Settings ({x}, {w}); toolbar {:?}; tab track {:?}",
        rect(&rt, "toolbar"),
        rect(&rt, "tab-track")
    );
    click(&mut rt, "pinned-tab:0");
    assert_eq!(rt.state.slots.focused, SlotId(0));
    rt.update(|s, _| s.hosts[1].model.connected = false);
    rt.update(|s, tx| s.goto_pin_index(2, tx));
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.active, 1);
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text.contains("host is offline"))
    );
    // At 640 pt the second pin runs under the strip's edge; press the part that shows.
    let pin = rect(&rt, "pinned-tab:1");
    let strip = rect(&rt, "tabs");
    let x = (pin[0].max(strip[0]) + (strip[0] + strip[2]).min(pin[0] + pin[2])) / 2.;
    rt.secondary_down(x, pin[1] + pin[3] / 2.);
    rt.secondary_up(x, pin[1] + pin[3] / 2.);
    frames(&mut rt);
    let action = rt
        .state
        .entries()
        .into_iter()
        .find(|e| e.label == "Unpin tab")
        .unwrap()
        .action;
    rt.update(|s, tx| s.perform(action, tx));
    assert_eq!(
        Settings::load(&rt.state.settings_path)
            .unwrap()
            .pinned_tabs
            .len(),
        1
    );
}

#[test]
fn pin_resolves_a_transferred_window_and_falls_back_after_close() {
    let (mut rt, rx) = fixture();
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
        let model = &mut s.hosts[0].model;
        model.sessions.push(session("transferred"));
        let mut transferred = model.views["s0"].clone();
        transferred.session_id = Some("transferred".into());
        model.views.get_mut("s0").unwrap().windows.clear();
        model.views.insert("transferred".into(), transferred);
    });
    rt.update(|s, tx| s.goto_pin_index(1, tx));
    assert!(rx[0].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Navigate { session, window: Some(window), .. } if session == "transferred" && window == "w")));
    rt.update(|s, _| {
        s.hosts[0]
            .model
            .views
            .get_mut("transferred")
            .unwrap()
            .windows
            .clear()
    });
    rt.update(|s, tx| s.goto_pin_index(1, tx));
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That pinned tab closed; showing its session.")
    );
    assert!(rx[0].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Navigate { session, window: None, .. } if session == "s0")));
}

#[test]
fn cold_pin_can_show_its_session_after_learning_the_tab_closed() {
    let (mut rt, rx) = fixture();
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
        s.hosts[0].model.views.clear();
        s.hosts[0].model.selected = None;
    });
    rt.update(|s, tx| s.goto_pin_index(1, tx));
    let id = rx[0]
        .try_iter()
        .find_map(|cmd| match cmd {
            HostCommand::Navigate {
                id,
                session,
                window: None,
                ..
            } if session == "s0" => Some(id),
            _ => None,
        })
        .unwrap();
    rt.update(|s, tx| {
        let mut model = s.hosts[0].model.clone();
        model.selected = Some("s0".into());
        model.views.insert(
            "s0".into(),
            serde_json::from_value(json!({
                "revision": 2, "windows": []
            }))
            .unwrap(),
        );
        model.navigation_result = Some((id, true));
        *s.hosts[0].connection.model.lock().unwrap() = model;
        s.sync(0, tx);
    });
    assert_eq!(rt.state.model().selected.as_deref(), Some("s0"));
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That pinned tab closed; showing its session.")
    );
}

#[test]
fn sync_never_writes_a_focused_slots_session_into_another_hosts_model() {
    let (mut rt, _) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, tx| s.focus_slot(SlotId(0), tx));
    assert_eq!(rt.state.slots.focused, SlotId(0));
    assert_eq!(rt.state.active, 0);
    let host1_endpoint = rt.state.settings.hosts[1].endpoint.clone();
    rt.update(|s, tx| {
        // Simulate paths like add_host or shared-host adoption that set `active`
        // while the focused slot still points at host 0.
        s.active = 1;
        let mut updated = s.hosts[1].model.clone();
        updated.selected = Some("s1".into());
        updated.foreground_window = None;
        *s.hosts[1].connection.model.lock().unwrap() = updated;
        s.sync(1, tx);
    });
    assert_eq!(rt.state.hosts[1].model.selected.as_deref(), Some("s1"));
    assert_eq!(rt.state.hosts[1].model.foreground_window, None);
    assert_ne!(
        rt.state
            .settings
            .sessions
            .get(&host1_endpoint)
            .map(String::as_str),
        Some("s0")
    );
}

fn keys(rt: &Runtime<Workspace>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .collect()
}

fn help(rt: &Runtime<Workspace>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .help
}

fn menu(rt: &Runtime<Workspace>) -> Vec<(String, bool)> {
    rt.state
        .entries()
        .into_iter()
        .map(|e| (e.label, e.enabled))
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

fn ratio(rt: &Runtime<Workspace>) -> f32 {
    rt.state.slot_dividers()[0].ratio
}

/// The switcher, with the keyboard walked down to host 1's session.
fn switcher_on_the_other_host(rt: &mut Runtime<Workspace>) -> usize {
    rt.update(|s, _| s.picker(true));
    frames(rt);
    let target = rt
        .state
        .entries()
        .iter()
        .position(|e| matches!(&e.action, Intent::Select(1, session) if session == "s1"))
        .expect("host 1's session is listed");
    for _ in 0..8 {
        if rt.state.panel.as_ref().unwrap().selected == target {
            break;
        }
        press(rt, Key::Down);
    }
    assert_eq!(rt.state.panel.as_ref().unwrap().selected, target);
    assert!(
        focused(rt).is_some_and(|path| path.contains("popup-search")),
        "the filter keeps the keyboard: {:?}",
        focused(rt)
    );
    target
}

#[test]
fn with_the_preview_off_nothing_multi_server_shows_or_runs() {
    let (mut rt, rx) = fixture_with(false);
    let pin = rex_rune::settings::PinnedTab {
        endpoint: rt.state.settings.hosts[0].endpoint.clone(),
        session: "s0".into(),
        window: "w".into(),
        label: "Tab 0".into(),
    };
    rt.update(|s, _| {
        s.settings.pinned_tabs.push(pin.clone());
        s.sidebar.set_open(true);
    });
    frames(&mut rt);
    for key in [
        "workspace-split",
        "pinned-tab:0",
        "pinned-dot:0",
        "slot-header:0",
        "workspaces-header",
        "workspace-new-row",
        "workspace-new",
    ] {
        assert!(!has(&rt, key), "{key} is drawn while the preview is off");
    }
    assert!(has(&rt, "tab:w"), "a saved pin's tab is an ordinary tab");

    let target = switcher_on_the_other_host(&mut rt);
    let shown = keys(&rt);
    assert!(has(&rt, &format!("rename:{target}")), "{shown:?}");
    assert!(
        !shown.iter().any(|k| k.starts_with("switcher-dot:")
            || k.starts_with("split-right:")
            || k.starts_with("split-down:")),
        "{shown:?}"
    );
    press(&mut rt, Key::Escape);

    for row in ["tab:w", "session:1:s1"] {
        secondary_click(&mut rt, row);
        let rows = menu(&rt);
        assert!(!rows.is_empty(), "{row}");
        assert!(
            !rows.iter().any(|(label, _)| label.contains("Pin")
                || label.contains("split")
                || label.to_lowercase().contains("workspace")),
            "{row}: {rows:?}"
        );
        press(&mut rt, Key::Escape);
    }

    let ids: Vec<String> = rt
        .state
        .commands()
        .iter()
        .map(|c| c.id.to_string())
        .collect();
    assert!(
        !ids.iter().any(|id| id.starts_with("view.workspace.")
            || id == "tab.pin"
            || id.starts_with("pinned.goto.")),
        "{ids:?}"
    );
    assert!(
        !rt.state
            .shortcut_rows()
            .iter()
            .any(|row| actions::find(&row.action).is_some_and(|spec| spec.is_experimental())),
        "Settings → Shortcuts lists no unbound multi-server action"
    );

    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    for name in [
        slots::SPLIT_RIGHT,
        slots::SPLIT_DOWN,
        slots::CLOSE_SPLIT,
        slots::SWAP_SLOTS,
        slots::EQUALIZE_SPLITS,
        pinned_tabs::PIN,
        pinned_tabs::GOTO,
        slots::workspaces::NEW,
        slots::workspaces::RENAME,
        slots::workspaces::DELETE,
        slots::workspaces::LEAVE,
        slots::workspaces::GOTO,
    ] {
        let args = if name == pinned_tabs::GOTO || name == slots::workspaces::GOTO {
            json!({"index": 1})
        } else {
            Value::Null
        };
        rt.update(|s, tx| {
            s.notices.clear();
            assert!(actions::run(s, name, &args, tx), "{name}");
        });
        let notices: Vec<_> = rt.state.notices.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(notices, [slots::DISABLED_NOTICE], "{name}");
    }
    rt.update(|s, tx| {
        let visit = Visit {
            host: s.hosts[1].id,
            session: "s1".into(),
            window: None,
        };
        s.perform(Intent::OpenInSplit(visit, SplitAxis::Horizontal), tx);
    });
    // A slot target or an unpin left over in a list is refused too: no host or view
    // changes, no pin goes, and nothing is saved.
    let saved = std::fs::read(&rt.state.settings_path).ok();
    for intent in [
        Intent::SlotTarget(
            SlotId(0),
            Visit {
                host: rt.state.hosts[1].id,
                session: "s1".into(),
                window: Some("w".into()),
            },
        ),
        Intent::Unpin(pin.clone()),
    ] {
        rt.update(|s, tx| {
            s.notices.clear();
            s.perform(intent, tx);
        });
        let notices: Vec<_> = rt.state.notices.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(notices, [slots::DISABLED_NOTICE]);
        assert_eq!(rt.state.active, 0);
        assert_eq!(rt.state.model().selected.as_deref(), Some("s0"));
        assert_eq!(rt.state.slots.leaves.len(), 1);
    }
    assert_eq!(std::fs::read(&rt.state.settings_path).ok(), saved);
    assert!(!rt.state.slots.has_siblings());
    assert!(!rt.state.slots.in_workspace());
    assert!(rt.state.settings.workspaces.is_empty());
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.settings.pinned_tabs, [pin]);
    for commands in &rx {
        assert!(!commands.try_iter().any(|cmd| matches!(
            cmd,
            HostCommand::Close { .. }
                | HostCommand::Navigate { .. }
                | HostCommand::Request { .. }
                | HostCommand::VisibleWindows(_)
        )));
    }
}

#[test]
fn turning_the_preview_off_while_split_keeps_the_focused_slot_and_every_pin() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
    });
    frames(&mut rt);
    assert_eq!(rt.state.active, 1);
    assert!(has(&rt, "pinned-tab:0") && has(&rt, "slot-header:1"));
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.navigate(SettingsSection::Experimental);
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    click(&mut rt, "experimental-multi-server-workspaces");
    assert!(!rt.state.multi_server_enabled());
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(
        rt.state.active, 1,
        "the focused slot's host stays on screen"
    );
    assert_eq!(rt.state.model().selected.as_deref(), Some("s1"));
    assert!(rt.state.tab_in_front(1, "s1", "w"));
    assert!(
        rt.state
            .panel
            .as_ref()
            .is_some_and(|p| matches!(p.kind, PanelKind::Settings)),
        "Settings stays open"
    );
    for key in [
        "slot-header:0",
        "slot-header:1",
        "pinned-tab:0",
        "workspace-split",
    ] {
        assert!(!has(&rt, key), "{key}");
    }
    assert_eq!(rt.state.settings.pinned_tabs.len(), 1);
    let saved = Settings::load(&rt.state.settings_path).unwrap();
    assert_eq!(saved.pinned_tabs.len(), 1, "the pin waits on disk");
    assert!(!saved.experimental.multi_server_workspaces);
    for commands in &rx {
        assert!(
            !commands
                .try_iter()
                .any(|cmd| matches!(cmd, HostCommand::Close { .. }))
        );
    }

    click(&mut rt, "experimental-multi-server-workspaces");
    assert!(rt.state.multi_server_enabled());
    assert!(
        Settings::load(&rt.state.settings_path)
            .unwrap()
            .experimental
            .multi_server_workspaces
    );
    rt.update(|s, tx| s.close_panel(tx));
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert!(has(&rt, "pinned-tab:0") && has(&rt, "workspace-split"));
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn split_workspace_splits_then_opens_the_layout_menu() {
    let (mut rt, _rx) = fixture();
    frames(&mut rt);
    assert_eq!(help(&rt, "workspace-split").as_deref(), Some("Workspaces"));
    // In one server's view a press and a right-click both open the Workspaces menu.
    for open in [secondary_click, click] {
        open(&mut rt, "workspace-split");
        assert!(rt.state.panel.as_ref().is_some_and(|p| matches!(
            p.kind,
            PanelKind::WorkspaceSplitMenu
        ) && p.anchor_to.as_deref()
            == Some("workspace-split")));
        assert_eq!(
            menu(&rt),
            [
                ("New workspace from this view", true),
                ("New empty workspace", true),
            ]
            .map(|(l, e)| (l.to_owned(), e))
        );
        press(&mut rt, Key::Escape);
        assert!(rt.state.panel.is_none());
        assert!(!rt.state.slots.in_workspace());
    }

    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.state.notices.clear();
    frames(&mut rt);
    assert!(rt.state.slots.has_siblings());
    assert!(rt.state.panel.is_none());
    secondary_click(&mut rt, "workspace-split");
    assert_eq!(
        menu(&rt),
        [
            ("Split right", true),
            ("Split down", true),
            ("Swap slots", true),
            ("Equalize 50/50", true),
            ("Rename workspace…", true),
            ("Leave workspace", true),
            ("Close active slot", true),
            ("Delete workspace…", true),
        ]
        .map(|(l, e)| (l.to_owned(), e))
    );
    let entries = rt.state.entries();
    assert_eq!(
        entries.iter().map(|e| e.section).collect::<Vec<_>>(),
        [0, 0, 1, 1, 2, 2, 3, 3]
    );
    assert!(entries.last().unwrap().danger);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.slot_dividers()[0].axis, SplitAxis::Horizontal);
    assert_eq!(
        help(&rt, "workspace-split").as_deref(),
        Some("Workspace layout")
    );

    click(&mut rt, "workspace-split");
    assert!(menu(&rt).iter().all(|(_, enabled)| *enabled));
    rt.update(|s, _| {
        s.slots.tree.set_ratio(1, 0.3);
        s.place_slots();
    });
    choose(&mut rt, "Equalize 50/50");
    assert_eq!(ratio(&rt), 0.5);

    let (left, right) = (rect(&rt, "slot:0")[0], rect(&rt, "slot:1")[0]);
    click(&mut rt, "workspace-split");
    choose(&mut rt, "Swap slots");
    assert_eq!(rect(&rt, "slot:1")[0], left);
    assert_eq!(rect(&rt, "slot:0")[0], right);
    assert_eq!(
        rt.state.slots.focused,
        SlotId(1),
        "focus stays with its slot"
    );

    click(&mut rt, "workspace-split");
    choose(&mut rt, "Close active slot");
    assert!(!rt.state.slots.has_siblings());
    assert!(rt.state.slots.in_workspace());
    assert_eq!(rt.state.active, 0);
}

#[test]
fn the_switcher_opens_a_session_in_a_new_slot_and_keeps_its_keys() {
    let (mut rt, _rx) = fixture();
    let target = switcher_on_the_other_host(&mut rt);
    for key in [
        "switcher-dot",
        "split-right",
        "split-down",
        "rename",
        "close",
    ] {
        assert!(has(&rt, &format!("{key}:{target}")), "{key}:{target}");
    }
    assert!(
        help(&rt, &format!("split-down:{target}"))
            .is_some_and(|h| h.starts_with("Open in split down"))
    );
    click(&mut rt, &format!("split-down:{target}"));
    assert!(rt.state.slots.has_siblings());
    assert_eq!(rt.state.slot_dividers()[0].axis, SplitAxis::Vertical);
    assert_eq!(rt.state.active, 1);
    let slot = rt.state.slots.get(rt.state.slots.focused).unwrap();
    assert_eq!(slot.session.as_deref(), Some("s1"));
    assert!(rt.state.panel.is_none());

    for (shift, axis) in [(false, SplitAxis::Horizontal), (true, SplitAxis::Vertical)] {
        let (mut rt, _rx) = fixture();
        switcher_on_the_other_host(&mut rt);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                ctrl: true,
                shift,
                ..Mods::default()
            },
        });
        frames(&mut rt);
        assert!(rt.state.slots.has_siblings(), "shift {shift}");
        assert_eq!(rt.state.slot_dividers()[0].axis, axis);
        assert_eq!(rt.state.active, 1);
    }

    // Enter alone still switches the window to the session.
    let (mut rt, rx) = fixture();
    switcher_on_the_other_host(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, 1);
    assert!(rx[1].try_iter().any(|cmd| matches!(cmd,
        HostCommand::Navigate { session, .. } if session == "s1")));
}

#[test]
fn a_tab_menu_opens_its_tab_in_a_new_slot() {
    let (mut rt, _rx) = fixture_at(true, (1024., 700.));
    rt.update(|s, _| {
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("w2".into());
        other.label = Some("Second".into());
        view.windows.push(other);
    });
    frames(&mut rt);
    secondary_click(&mut rt, "tab:w");
    let rows = menu(&rt);
    for label in ["Pin tab", "Open in split right", "Open in split down"] {
        assert!(rows.contains(&(label.to_owned(), true)), "{rows:?}");
    }
    choose(&mut rt, "Open in split right");
    assert!(
        !rt.state.slots.has_siblings(),
        "the tab on screen is already here"
    );
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That session or tab is already open in this slot.")
    );

    secondary_click(&mut rt, "tab:w2");
    choose(&mut rt, "Open in split down");
    assert!(rt.state.slots.has_siblings());
    assert_eq!(rt.state.slot_dividers()[0].axis, SplitAxis::Vertical);
    let focused = rt.state.slots.get(rt.state.slots.focused).unwrap();
    assert_eq!(
        (focused.session.as_deref(), focused.window.as_deref()),
        (Some("s0"), Some("w2"))
    );
    let first = rt.state.slots.get(SlotId(0)).unwrap();
    assert_eq!(first.window.as_deref(), Some("w"));
}

#[test]
fn slot_cards_swap_close_and_equalize_on_a_divider_double_click() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    frames(&mut rt);
    for key in [
        "slot-outline:0",
        "slot-outline:1",
        "slot-dot:0",
        "slot-dot:1",
        "slot-swap:0",
        "slot-swap:1",
    ] {
        assert!(has(&rt, key), "{key}");
    }
    assert_eq!(
        help(&rt, "slot-close:1").as_deref(),
        Some("Close slot (server panes stay running)")
    );
    assert_eq!(
        help(&rt, "slot-swap:1").as_deref(),
        Some("Swap workspace slots")
    );
    assert_eq!(
        help(&rt, "slot-picker:1").as_deref(),
        Some("Switch host or session")
    );
    assert_eq!(
        help(&rt, "slot-divider:1").as_deref(),
        Some("Drag to resize · Double-click to equalize")
    );
    // The outline is the slot's last child, over its terminal, and takes no input.
    let elements = rt.elements();
    let at = |key: &str| {
        elements
            .iter()
            .position(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap()
    };
    let outline = at("slot-outline:1");
    assert!(elements[outline].inert);
    assert!(outline > at("slot-header:1") && outline > at("grid:block:shared"));
    assert_eq!(rect(&rt, "slot-outline:1"), rect(&rt, "slot:1"));

    let (a, b) = (rect(&rt, "slot:0"), rect(&rt, "slot:1"));
    click(&mut rt, "slot-swap:0");
    assert_eq!(rect(&rt, "slot:0"), b);
    assert_eq!(rect(&rt, "slot:1"), a);
    assert_eq!(rt.state.slots.focused, SlotId(1));

    let [x, y, w, h] = rect(&rt, "slot-divider:1");
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 60., y);
    rt.frame(1. / 60.);
    rt.pointer_up(x + 60., y);
    frames(&mut rt);
    assert!(ratio(&rt) > 0.55, "{}", ratio(&rt));

    let [x, y, w, h] = rect(&rt, "slot-divider:1");
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert!(ratio(&rt) > 0.55, "one click leaves the ratio");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert_eq!(ratio(&rt), 0.5);
    assert!(rt.state.slot_drag.is_none());
    for commands in &rx {
        assert!(sent_keys(commands).is_empty());
    }
}

/// Run by itself with REX_TEST_SNAP_DIR to see a split across two hosts, its layout menu,
/// the switcher's split buttons and Settings → Experimental; REX_MULTI_MINIMUM=1 selects
/// 640×480 instead of 1024×700.
#[test]
fn multi_server_workspaces_draw() {
    let Some(mut camera) = super::pane_verb_tests::Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let size = if std::env::var_os("REX_MULTI_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let (ws, _rx) = two_hosts(true, size);
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    rt.on_key = Some(crate::app::input::on_key);
    let settle = |rt: &mut Runtime<Workspace>| {
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
    };
    rt.update(|s, _| {
        let target = s.active_tab().unwrap();
        s.toggle_pin(&target);
    });
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-unsplit");
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-split");
    rt.update(|s, _| s.open_workspace_split_menu());
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-layout-menu");
    rt.update(|s, tx| s.close_panel(tx));
    rt.update(|s, tx| s.split_workspace(SplitAxis::Vertical, tx));
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-three-slots");
    rt.update(|s, tx| s.close_workspace_split(s.slots.focused, tx));
    rt.update(|s, tx| s.close_workspace_split(s.slots.focused, tx));
    settle(&mut rt);
    switcher_on_the_other_host(&mut rt);
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-switcher");
    rt.update(|s, tx| {
        s.close_panel(tx);
        s.perform(Intent::Settings, tx);
        s.navigate(SettingsSection::Experimental);
    });
    settle(&mut rt);
    camera.snap(&mut rt, "multi-server-settings");
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// Host 0 gains a second session `s0b` and host 1 a second tab `w2` behind the server's
/// active `w`.
fn second_session_and_tab(s: &mut Workspace) {
    let model = &mut s.hosts[0].model;
    model.sessions.push(session("s0b"));
    let view = model.views["s0"].clone();
    model.views.insert("s0b".into(), view);
    let view = s.hosts[1].model.views.get_mut("s1").unwrap();
    let mut other = view.windows[0].clone();
    other.window_id = Some("w2".into());
    other.label = Some("Second".into());
    view.windows.push(other);
}

fn visit(s: &Workspace, host: usize, session: &str, window: Option<&str>) -> Visit {
    Visit {
        host: s.hosts[host].id,
        session: session.into(),
        window: window.map(str::to_owned),
    }
}

/// What a worker publishes while it mirrors a slot: the slot's session selected, its own
/// record of the pre-split selection beside it.
fn mirrored_worker(s: &Workspace, host: usize, slot: &str, before: &str) {
    let mut stale = s.hosts[host].model.clone();
    stale.selected = Some(slot.into());
    stale.visible_windows = vec![VisibleWindow {
        session: slot.into(),
        window: None,
    }];
    stale.pre_split_selected = Some(Some(before.into()));
    *s.hosts[host].connection.model.lock().unwrap() = stale;
}

#[test]
fn turning_the_preview_off_changes_no_servers_focus_and_restores_pre_split_selections() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        second_session_and_tab(s);
        s.split_workspace(SplitAxis::Horizontal, tx);
        // Host 0's slot moves to its other session; host 1's slot shows a tab its server
        // does not have in front.
        let to = visit(s, 0, "s0b", None);
        s.visit_slot(SlotId(0), to, tx);
        let to = visit(s, 1, "s1", Some("w2"));
        s.visit_slot(SlotId(1), to, tx);
    });
    assert_eq!(rt.state.active, 1);
    assert_eq!(rt.state.hosts[0].model.selected.as_deref(), Some("s0b"));
    rt.update(|s, tx| {
        mirrored_worker(s, 0, "s0b", "s0");
        s.sync(0, tx);
    });
    assert_eq!(rt.state.hosts[0].worker_selected.as_deref(), Some("s0b"));
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }

    rt.update(|s, tx| s.set_multi_server_workspaces(false, tx));
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(
        rt.state.active, 1,
        "the focused slot's host stays on screen"
    );
    assert_eq!(rt.state.model().selected.as_deref(), Some("s1"));
    assert!(
        rt.state.tab_in_front(1, "s1", "w"),
        "this client's tab for that session"
    );
    assert_eq!(rt.state.hosts[0].model.selected.as_deref(), Some("s0"));
    let sent: Vec<Vec<HostCommand>> = rx.iter().map(|r| r.try_iter().collect()).collect();
    for (index, commands) in sent.iter().enumerate() {
        assert!(
            !commands.iter().any(|cmd| matches!(
                cmd,
                HostCommand::Navigate { .. }
                    | HostCommand::Close { .. }
                    | HostCommand::Select(_)
                    | HostCommand::Request { .. }
            )),
            "host {index}"
        );
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd, HostCommand::Visibility(v) if *v == (index == 1))),
            "host {index}"
        );
    }

    // A wake from before the worker took Visibility still carries the mirrored session.
    rt.update(|s, tx| {
        mirrored_worker(s, 0, "s0b", "s0");
        s.sync(0, tx);
    });
    assert_eq!(rt.state.hosts[0].model.selected.as_deref(), Some("s0"));
    assert_eq!(rt.state.hosts[0].worker_selected.as_deref(), Some("s0"));
    // Then the worker's own restore lands.
    rt.update(|s, tx| {
        let mut settled = s.hosts[0].model.clone();
        settled.selected = Some("s0".into());
        settled.visible_windows.clear();
        settled.pre_split_selected = None;
        *s.hosts[0].connection.model.lock().unwrap() = settled;
        s.sync(0, tx);
    });
    assert_eq!(rt.state.hosts[0].model.selected.as_deref(), Some("s0"));
    assert_eq!(rt.state.active, 1);
    for commands in &rx {
        assert!(!commands.try_iter().any(|cmd| matches!(
            cmd,
            HostCommand::Navigate { .. } | HostCommand::Close { .. }
        )));
    }
}

#[test]
fn turning_the_preview_off_selects_the_focused_slots_session_on_this_client_only() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| {
        second_session_and_tab(s);
        s.split_workspace(SplitAxis::Horizontal, tx);
        let to = visit(s, 0, "s0b", None);
        s.visit_slot(SlotId(0), to, tx);
    });
    assert_eq!(rt.state.active, 0);
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    rt.update(|s, tx| s.set_multi_server_workspaces(false, tx));
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.model().selected.as_deref(), Some("s0b"));
    let sent: Vec<HostCommand> = rx[0].try_iter().collect();
    assert!(
        sent.iter()
            .any(|cmd| matches!(cmd, HostCommand::RestoreSelected(id) if id == "s0b"))
    );
    assert!(!sent.iter().any(|cmd| matches!(
        cmd,
        HostCommand::Select(_)
            | HostCommand::Navigate { .. }
            | HostCommand::Close { .. }
            | HostCommand::Request { .. }
    )),);
    assert!(!rx[1].try_iter().any(|cmd| matches!(
        cmd,
        HostCommand::Navigate { .. }
            | HostCommand::Close { .. }
            | HostCommand::Select(_)
            | HostCommand::RestoreSelected(_)
    )));
}

#[test]
fn switcher_split_keys_refuse_a_highlighted_session_that_went_away() {
    let (mut rt, rx) = fixture();
    let target = switcher_on_the_other_host(&mut rt);
    assert!(
        rt.state
            .panel
            .as_ref()
            .is_some_and(|p| p.row.as_ref().is_some_and(|(i, _)| *i == target)),
        "the keyboard's row is remembered"
    );
    // A host wake replaces the session under the highlight with another.
    rt.update(|s, _| {
        let model = &mut s.hosts[1].model;
        model.sessions = vec![session("s9")];
        let view = model.views.remove("s1").unwrap();
        model.views.insert("s9".into(), view);
        s.restore_row_selection();
    });
    assert!(
        matches!(
            rt.state.entries().get(target).map(|e| &e.action),
            Some(Intent::Select(1, id)) if id == "s9"
        ),
        "another session took the highlighted row's place"
    );
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    frames(&mut rt);
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, 0);
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That row is no longer in the list. Nothing was changed.")
    );
    for commands in &rx {
        assert!(!commands.try_iter().any(|cmd| matches!(
            cmd,
            HostCommand::Navigate { .. } | HostCommand::Select(_) | HostCommand::VisibleWindows(_)
        )));
    }
}

#[test]
fn open_in_split_refuses_an_offline_host() {
    let (mut rt, rx) = fixture();
    rt.update(|s, _| s.hosts[1].model.connected = false);
    rt.update(|s, tx| {
        let to = visit(s, 1, "s1", None);
        s.open_in_split(to, SplitAxis::Horizontal, tx);
    });
    assert!(!rt.state.slots.has_siblings());
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That host is offline.")
    );

    // The switcher lists the offline host's cached session; its split keys refuse it too.
    rt.update(|s, _| s.notices.clear());
    switcher_on_the_other_host(&mut rt);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    frames(&mut rt);
    assert!(!rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, 0);
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That host is offline.")
    );
    assert!(!rx[1].try_iter().any(|cmd| matches!(
        cmd,
        HostCommand::Request { .. }
            | HostCommand::Navigate { .. }
            | HostCommand::Select(_)
            | HostCommand::VisibleWindows(_)
    )));
}

#[test]
fn a_full_workspace_still_finds_a_tab_already_in_a_slot() {
    let (mut rt, _rx) = fixture_at(true, (1024., 700.));
    rt.update(|s, tx| {
        second_session_and_tab(s);
        let view = s.hosts[0].model.views.get_mut("s0").unwrap();
        let mut other = view.windows[0].clone();
        other.window_id = Some("w2".into());
        view.windows.push(other);
        for (host, window) in [(1, "w"), (0, "w2"), (1, "w2")] {
            let session = if host == 0 { "s0" } else { "s1" };
            let to = visit(s, host, session, Some(window));
            s.open_in_split(to, SplitAxis::Horizontal, tx);
        }
    });
    assert_eq!(rt.state.slots.leaves.len(), rex_rune::slots::MAX_SLOTS);
    assert!(!rt.state.slots.can_split());
    let last = rt.state.slots.focused;

    rt.update(|s, tx| {
        s.notices.clear();
        let to = visit(s, 1, "s1", Some("w2"));
        s.open_in_split(to, SplitAxis::Vertical, tx);
    });
    let notices: Vec<_> = rt.state.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        notices,
        ["That session or tab is already open in this slot."]
    );
    assert_eq!(rt.state.slots.focused, last);

    rt.update(|s, tx| {
        s.notices.clear();
        let to = visit(s, 0, "s0", Some("w"));
        s.open_in_split(to, SplitAxis::Vertical, tx);
    });
    assert!(rt.state.notices.is_empty());
    assert_eq!(rt.state.slots.focused, SlotId(0), "the sibling showing it");
    assert_eq!(rt.state.active, 0);
    assert_eq!(rt.state.slots.leaves.len(), rex_rune::slots::MAX_SLOTS);
}

#[test]
fn a_pinned_pill_menu_opens_its_tab_in_a_new_slot() {
    let (mut rt, _rx) = fixture_at(true, (1024., 700.));
    let pin = rex_rune::settings::PinnedTab {
        endpoint: rt.state.settings.hosts[1].endpoint.clone(),
        session: "s1".into(),
        window: "w".into(),
        label: "Tab 1".into(),
    };
    rt.update(|s, _| s.settings.pinned_tabs.push(pin.clone()));
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    secondary_click(&mut rt, "pinned-tab:0");
    assert!(
        rt.state
            .panel
            .as_ref()
            .is_some_and(|p| matches!(p.kind, PanelKind::Pinned(_)))
    );
    assert_eq!(
        menu(&rt),
        [
            ("Unpin tab", true),
            ("Open in split right", true),
            ("Open in split down", true),
            ("Add to workspace…", true),
        ]
        .map(|(l, e)| (l.to_owned(), e))
    );
    choose(&mut rt, "Open in split right");
    assert!(rt.state.slots.has_siblings());
    assert_eq!(rt.state.active, 1);
    let slot = rt.state.slots.get(rt.state.slots.focused).unwrap();
    assert_eq!(
        (slot.session.as_deref(), slot.window.as_deref()),
        (Some("s1"), Some("w"))
    );

    // Offline, only Unpin tab is offered.
    rt.update(|s, _| s.hosts[1].model.connected = false);
    frames(&mut rt);
    rt.update(|s, _| s.pin_menu(pin.clone(), (0., 0.)));
    assert_eq!(menu(&rt), [("Unpin tab".to_owned(), true)]);
}

#[test]
fn dragging_ordinary_tabs_with_saved_pins_and_the_preview_off() {
    let (mut ws, rx) = tabbed_workspace("single");
    let mut saved = ws.model().view().unwrap().windows[0].clone();
    saved.window_id = Some("saved".into());
    ws.hosts[0]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .windows
        .push(saved);
    ws.settings.pinned_tabs.push(rex_rune::settings::PinnedTab {
        endpoint: ws.settings.hosts[0].endpoint.clone(),
        session: "s".into(),
        window: "saved".into(),
        label: "Saved".into(),
    });
    let mut rt = runtime(ws);
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert!(has(&rt, "tab:saved") && !has(&rt, "pinned-tab:0"));
    let a = rect(&rt, "tab:single");
    let b = rect(&rt, "tab:split");
    let from = (a[0] + a[2] * 0.5, a[1] + a[3] * 0.5);
    let to = (b[0] + b[2] * 0.8, b[1] + b[3] * 0.5);
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    frames(&mut rt);
    rt.pointer_move(to.0, to.1);
    frames(&mut rt);
    assert!(has(&rt, "drag-insertion"));
    rt.pointer_up(to.0, to.1);
    frames(&mut rt);
    let moves: Vec<_> = rx
        .try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::LayoutDrop { operation, .. } => Some(operation.wire()),
            _ => None,
        })
        .collect();
    assert_eq!(
        moves,
        [(
            "session.move_window",
            json!({
                "session_id": "s", "window_id": "single", "before_window_id": "saved",
            })
        )]
    );
    assert_eq!(rt.state.settings.pinned_tabs.len(), 1);
    assert!(rt.state.notices.is_empty());
}

#[test]
fn a_divider_dragged_away_and_back_returns_to_its_starting_ratio() {
    let (mut rt, _rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    rt.update(|s, _| {
        s.slots.tree.set_ratio(1, 0.4);
        s.place_slots();
    });
    frames(&mut rt);
    let [x, y, w, h] = rect(&rt, "slot-divider:1");
    let (x, y) = (x + w / 2., y + h / 2.);
    // A click that does not move leaves the ratio alone.
    rt.pointer_down(x, y);
    rt.frame(1. / 60.);
    assert!(rt.state.slot_drag.is_some_and(|drag| !drag.moved));
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert_eq!(ratio(&rt), 0.4);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 60., y);
    rt.frame(1. / 60.);
    assert!(rt.state.slot_drag.is_some_and(|drag| drag.moved));
    assert!(ratio(&rt) > 0.45);
    rt.pointer_move(x, y);
    rt.frame(1. / 60.);
    assert!((ratio(&rt) - 0.4).abs() < 1e-6, "{}", ratio(&rt));
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert!((ratio(&rt) - 0.4).abs() < 1e-6);
    assert!(rt.state.slot_drag.is_none());
}

#[test]
fn turning_the_preview_off_keeps_the_focused_hosts_slot_session_on_and_offline() {
    for online in [true, false] {
        let (mut rt, rx) = fixture();
        rt.update(|s, tx| {
            second_session_and_tab(s);
            s.split_workspace(SplitAxis::Horizontal, tx);
            let to = visit(s, 0, "s0b", None);
            s.visit_slot(SlotId(0), to, tx);
        });
        assert_eq!(rt.state.active, 0);
        // The worker mirrors the focused slot's session, its record of `s0` beside it.
        rt.update(|s, tx| {
            mirrored_worker(s, 0, "s0b", "s0");
            if !online {
                s.hosts[0].connection.model.lock().unwrap().connected = false;
            }
            s.sync(0, tx);
        });
        assert_eq!(rt.state.hosts[0].worker_selected.as_deref(), Some("s0b"));
        for commands in &rx {
            commands.try_iter().for_each(drop);
        }

        rt.update(|s, tx| s.set_multi_server_workspaces(false, tx));
        assert_eq!(rt.state.active, 0, "online: {online}");
        assert_eq!(rt.state.model().selected.as_deref(), Some("s0b"));
        let sent: Vec<HostCommand> = rx[0].try_iter().collect();
        assert!(
            sent.iter()
                .any(|cmd| matches!(cmd, HostCommand::Visibility(true))),
            "online: {online}"
        );
        assert!(
            !sent.iter().any(|cmd| matches!(
                cmd,
                HostCommand::Navigate { .. } | HostCommand::Close { .. } | HostCommand::Select(_)
            )),
            "online: {online}: the worker already shows the slot's session"
        );

        // A wake from before the worker took Visibility still carries the split; then the
        // worker's own Visibility(true) lands. Neither brings back `s0`.
        rt.update(|s, tx| {
            mirrored_worker(s, 0, "s0b", "s0");
            if !online {
                s.hosts[0].connection.model.lock().unwrap().connected = false;
            }
            s.sync(0, tx);
        });
        assert_eq!(rt.state.model().selected.as_deref(), Some("s0b"));
        rt.update(|s, tx| {
            s.hosts[0]
                .connection
                .model
                .lock()
                .unwrap()
                .store_visibility(Visible::Selected);
            s.sync(0, tx);
        });
        let worker = rt.state.hosts[0].connection.model.lock().unwrap().clone();
        assert_eq!(worker.selected.as_deref(), Some("s0b"), "online: {online}");
        assert!(worker.pre_split_selected.is_none() && worker.visible_windows.is_empty());
        assert_eq!(rt.state.model().selected.as_deref(), Some("s0b"));
        assert_eq!(rt.state.hosts[0].worker_selected.as_deref(), Some("s0b"));
        frames(&mut rt);
        assert_eq!(rt.state.model().selected.as_deref(), Some("s0b"));
        assert_eq!(rt.state.active, 0);
        for commands in &rx {
            assert!(!commands.try_iter().any(|cmd| matches!(
                cmd,
                HostCommand::Navigate { .. } | HostCommand::Close { .. }
            )));
        }
    }
}

#[test]
fn turning_the_preview_off_restores_a_background_hosts_empty_pre_split_selection() {
    let (mut rt, _rx) = fixture();
    rt.update(|s, tx| {
        s.hosts[1].model.selected = None;
        s.hosts[1].worker_selected = None;
        s.split_workspace(SplitAxis::Horizontal, tx);
        let to = visit(s, 1, "s1", None);
        s.visit_slot(SlotId(1), to, tx);
        let to = visit(s, 0, "s0", None);
        s.visit_slot(SlotId(0), to, tx);
    });
    assert_eq!(rt.state.active, 0);
    // Host 1's worker mirrors its slot's session over the empty selection it had before.
    rt.update(|s, tx| {
        let mut stale = s.hosts[1].model.clone();
        stale.selected = Some("s1".into());
        stale.visible_windows = vec![VisibleWindow {
            session: "s1".into(),
            window: None,
        }];
        stale.pre_split_selected = Some(None);
        *s.hosts[1].connection.model.lock().unwrap() = stale;
        s.sync(1, tx);
    });
    assert_eq!(rt.state.hosts[1].worker_selected.as_deref(), Some("s1"));
    rt.update(|s, tx| s.set_multi_server_workspaces(false, tx));
    assert_eq!(rt.state.active, 0);
    assert!(
        rt.state.hosts[1].model.selected.is_none(),
        "no selection before the split, none after"
    );
    assert!(rt.state.hosts[1].worker_selected.is_none());
}

#[test]
fn experimental_off_refuses_slot_and_pin_intents_before_any_side_effect() {
    let (mut rt, rx) = fixture();
    let cold = rex_rune::settings::PinnedTab {
        endpoint: rt.state.settings.hosts[1].endpoint.clone(),
        session: "s1c".into(),
        window: "w2".into(),
        label: "Cold".into(),
    };
    // A pin to a session whose layout is not here yet waits for it.
    rt.update(|s, tx| {
        s.hosts[1].model.sessions.push(session("s1c"));
        s.settings.pinned_tabs.push(cold.clone());
        s.perform(Intent::GoPinned(1, cold.clone()), tx);
    });
    assert!(rt.state.pending_pin.is_some(), "a cold pin waits");
    rt.update(|s, _| s.settings.experimental.multi_server_workspaces = false);
    rt.update(|s, _| s.picker(true));
    frames(&mut rt);
    let walk = crate::app::focus_history::Walk {
        host: rt.state.hosts[0].id,
        epoch: rt.state.hosts[0].model.connection_epoch,
        scope: Default::default(),
        cursor: Some(7),
        pending_id: None,
        pending_deadline: None,
    };
    let saved = std::fs::read(&rt.state.settings_path).ok();
    let (active, selected) = (rt.state.active, rt.state.model().selected.clone());
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    let to = Visit {
        host: rt.state.hosts[0].id,
        session: "s0".into(),
        window: Some("w".into()),
    };
    let tab = rt.state.active_tab().expect("active tab");
    let intents = [
        Intent::SlotTarget(SlotId(0), to.clone()),
        Intent::Unpin(cold.clone()),
        Intent::GoPinned(1, cold.clone()),
        Intent::OpenInSplit(to, SplitAxis::Horizontal),
        Intent::SlotPicker(SlotId(0)),
        Intent::CloseSlot(SlotId(0)),
        Intent::Window(tab.clone(), crate::app::tabs::TabAction::Pin),
        Intent::Window(tab.clone(), crate::app::tabs::TabAction::OpenInSplitRight),
        Intent::Window(tab, crate::app::tabs::TabAction::OpenInSplitDown),
        Intent::ClientAction(slots::SPLIT_RIGHT, Value::Null),
        Intent::ClientAction(pinned_tabs::GOTO, json!({"index": 1})),
    ];
    for intent in intents {
        rt.update(|s, tx| {
            s.notices.clear();
            s.focus_history.walk = Some(walk.clone());
            s.perform(intent, tx);
        });
        let notices: Vec<_> = rt.state.notices.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(notices, [slots::DISABLED_NOTICE]);
        assert!(
            rt.state
                .panel
                .as_ref()
                .is_some_and(|p| matches!(p.kind, PanelKind::Picker(true))),
            "the switcher stays open"
        );
        assert_eq!(rt.state.focus_history.walk.as_ref(), Some(&walk));
        assert!(rt.state.pending_pin.is_some(), "the pending pin stays");
        assert_eq!(rt.state.active, active);
        assert_eq!(rt.state.model().selected, selected);
        assert!(!rt.state.slots.has_siblings());
    }
    assert_eq!(rt.state.settings.pinned_tabs, [cold]);
    assert_eq!(std::fs::read(&rt.state.settings_path).ok(), saved);
    for commands in &rx {
        assert!(commands.try_iter().next().is_none(), "no host hears of it");
    }
}

#[test]
fn open_in_split_does_not_focus_an_offline_hosts_sibling_slot() {
    let (mut rt, rx) = fixture();
    rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
    let focused = rt.state.slots.focused;
    let sibling = rt
        .state
        .slots
        .leaves
        .iter()
        .find(|slot| slot.id != focused)
        .cloned()
        .unwrap();
    let host = rt.state.host_index(sibling.host).unwrap();
    assert_ne!(host, rt.state.active, "the sibling shows the other host");
    let session = sibling
        .session
        .clone()
        .expect("the sibling shows a session");
    rt.update(|s, _| s.hosts[host].model.connected = false);
    for commands in &rx {
        commands.try_iter().for_each(drop);
    }
    let active = rt.state.active;
    rt.update(|s, tx| {
        let to = visit(s, host, &session, None);
        s.open_in_split(to, SplitAxis::Horizontal, tx);
    });
    assert_eq!(rt.state.slots.focused, focused, "focus stays put");
    assert_eq!(rt.state.active, active);
    assert_eq!(rt.state.slots.leaves.len(), 2);
    assert!(
        rt.state
            .notices
            .iter()
            .any(|n| n.text == "That host is offline.")
    );
    for commands in &rx {
        assert!(!commands.try_iter().any(|cmd| matches!(
            cmd,
            HostCommand::Visibility(_)
                | HostCommand::VisibleWindows(_)
                | HostCommand::ClipboardFocus(_)
        )));
    }
}
