//! Real Rune pointer dispatch with captured host commands, never a real Rex server.
use super::{pane_verb_tests::framed_terminal, *};
use crate::app::{
    drag::{Cue, Item, Rail, insertion},
    scratch::Folder,
};
use rex_rune::{
    connection::Command,
    download::{Failure, State, Transfer},
};
use rune::{ElementInfo, PointerButton};
use serde_json::{Value, json};

const EPOCH: u64 = 7;

fn workspace_for_drag(sidebar: bool, vertical: bool) -> (Workspace, flume::Receiver<HostCommand>) {
    let (mut tabbed, _) = tabbed_workspace("split");
    let mut s = workspace_hosts(2);
    let rx = capture_host(&mut s, 0);
    s.hosts[0].model = std::mem::take(&mut tabbed.hosts[0].model);
    let model = &mut s.hosts[0].model;
    model.connection_epoch = EPOCH;
    model.protocol.api_revision = Some(22);
    model.sessions.extend([session("second"), session("third")]);
    // These hosts intentionally have a session ID in common.
    s.hosts[1].model.sessions = vec![session("second")];
    s.hosts[1].model.connected = true;
    s.sidebar.set_open(sidebar);
    s.settings.vertical_tabs = vertical;
    (s, rx)
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
}

fn element(rt: &Runtime<Workspace>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn at(rt: &Runtime<Workspace>, key: &str, x: f32, y: f32) -> (f32, f32) {
    let [left, top, w, h] = element(rt, key).rect;
    (left + w * x, top + h * y)
}

fn visible_center(rt: &Runtime<Workspace>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = element(rt, key).visible;
    assert!(w > 0. && h > 0., "{key} is clipped");
    (x + w / 2., y + h / 2.)
}

fn frame(rt: &mut Runtime<Workspace>) {
    rt.frame(1. / 60.);
}

fn down(rt: &mut Runtime<Workspace>, p: (f32, f32)) {
    rt.pointer_move(p.0, p.1);
    rt.pointer_down(p.0, p.1);
    frame(rt);
}

fn motion(rt: &mut Runtime<Workspace>, p: (f32, f32)) {
    rt.pointer_move(p.0, p.1);
    frame(rt);
}

fn up(rt: &mut Runtime<Workspace>, p: (f32, f32)) {
    rt.pointer_up(p.0, p.1);
    frame(rt);
}

fn commands(rx: &flume::Receiver<HostCommand>) -> Vec<(u64, &'static str, Value)> {
    rx.try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::LayoutDrop { epoch, operation } => {
                let (method, payload) = operation.wire();
                Some((epoch, method, payload))
            }
            HostCommand::Navigate { .. } => panic!("drag also navigated"),
            HostCommand::Request { method, .. }
                if matches!(
                    method.as_str(),
                    "session.move"
                        | "session.move_window"
                        | "session.swap_blocks"
                        | "session.transfer_window"
                ) =>
            {
                panic!("drag sent an unscoped {method}")
            }
            _ => None,
        })
        .collect()
}

#[test]
fn slots_follow_midpoints_and_never_ask_for_either_side_of_the_source() {
    let rows = [
        ("a", [10., 20., 30., 28.]),
        ("b", [42., 20., 30., 28.]),
        ("c", [74., 20., 30., 28.]),
        ("d", [106., 20., 30., 28.]),
    ];
    let clip = [8., 10., 130., 48.];
    let slot = |x, y| insertion(&rows, "c", Rail::Toolbar, clip, [x, y], 1., None);
    assert_eq!(
        slot(12., 32.),
        Some(Cue::Insert {
            before: Some("a".into()),
            bar: [9., 22., 2., 24.]
        }),
    );
    assert!(matches!(slot(40., 32.), Some(Cue::Insert { before: Some(b), .. }) if b == "b"));
    assert_eq!(slot(69., 32.), None, "before itself");
    assert_eq!(slot(113., 32.), None, "immediately after itself");
    assert!(matches!(
        slot(132., 32.),
        Some(Cue::Insert { before: None, .. })
    ));
    assert_eq!(slot(18., 49.), None, "off-axis");
    assert_eq!(slot(140., 32.), None, "outside the tab rail");
    assert_eq!(
        insertion(
            &rows,
            "c",
            Rail::Toolbar,
            [15., 20., 80., 28.],
            [10., 30.],
            1.,
            None
        ),
        None,
        "clipped rows do not catch drops",
    );
}

#[test]
fn keep_tabs_in_toolbar_keeps_menus_and_drag_on_their_own_axis() {
    let (mut s, rx) = workspace_for_drag(true, true);
    s.settings.interface.keep_tabs_in_toolbar = true;
    let mut rt = runtime(s);
    settle(&mut rt);
    for (key, label) in [
        ("tab:split", "Move left"),
        ("sidebar-tab:0:s:split", "Move up"),
    ] {
        secondary_click(&mut rt, key);
        assert!(
            rt.state
                .entries()
                .iter()
                .any(|e| e.label == label && e.enabled)
        );
        press(&mut rt, Key::Escape);
        settle(&mut rt);
    }
    let from = visible_center(&rt, "tab:split");
    let to = at(&rt, "tab:single", 0.25, 0.5);
    down(&mut rt, from);
    motion(&mut rt, to);
    assert_eq!(element(&rt, "drag-insertion").rect[2], 2.);
    up(&mut rt, to);
    assert_eq!(
        commands(&rx),
        [(
            EPOCH,
            "session.move_window",
            json!({"session_id": "s", "window_id": "split", "before_window_id": "single"})
        )]
    );
}

#[test]
fn toolbar_reorders_at_minimum_size_without_selecting_or_moving_pills_locally() {
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime_at(s, (640., 480.));
    settle(&mut rt);
    let from = visible_center(&rt, "tab:split");
    let to = at(&rt, "tab:single", 0.25, 0.5);
    let before = element(&rt, "tab:split").rect;
    down(&mut rt, from);
    motion(&mut rt, to);
    assert!(
        has(&rt, "drag-insertion"),
        "from={from:?} to={to:?}; tab rail={:?}; source visible={:?}; target visible={:?}; gesture={}, cue={:?}",
        element(&rt, "tabs").rect,
        element(&rt, "tab:split").visible,
        element(&rt, "tab:single").visible,
        rt.state.rearrange.gesture.is_some(),
        rt.state.rearrange.cue
    );
    let bar = element(&rt, "drag-insertion");
    assert_eq!(bar.rect[2], 2.);
    assert!(bar.inert);
    assert_eq!(element(&rt, "tab:split").opacity, 0.55);
    assert_eq!(element(&rt, "tab:split").rect, before);
    assert!(commands(&rx).is_empty(), "no request before release");
    up(&mut rt, to);
    assert_eq!(
        commands(&rx),
        [(
            EPOCH,
            "session.move_window",
            json!({"session_id":"s", "window_id":"split", "before_window_id":"single"})
        )]
    );
    assert_eq!(
        rt.state.model().view().unwrap().windows[0]
            .window_id
            .as_deref(),
        Some("single")
    );
    assert!(!has(&rt, "drag-insertion"));
    assert_eq!(element(&rt, "tab:split").opacity, 1.);
}

#[test]
fn short_tab_clicks_keep_select_rename_middle_close_and_right_menu() {
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    settle(&mut rt);
    let p = at(&rt, "tab:single", 0.5, 0.5);
    down(&mut rt, p);
    let short = (p.0 + 4., p.1 + 4.);
    motion(&mut rt, short);
    assert!(!rt.state.rearrange.dimmed(&Item::Tab(
        Rail::Toolbar,
        rt.state.hosts[0].id,
        "s".into(),
        "single".into(),
    )));
    assert!(rt.state.rearrange.cue.is_none());
    assert!(!has(&rt, "drag-insertion"));
    up(&mut rt, short);
    let sent = rx.try_iter().collect::<Vec<_>>();
    assert!(
        sent.iter()
            .any(|c| matches!(c, HostCommand::Navigate { window: Some(id), .. } if id == "single"))
    );
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, HostCommand::LayoutDrop { .. }))
    );

    let p = at(&rt, "tab:split", 0.5, 0.5);
    down(&mut rt, p);
    up(&mut rt, p);
    down(&mut rt, p);
    up(&mut rt, p);
    assert!(matches!(rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::Form(Form::RenameWindow(id))) if id == "split"));
    press(&mut rt, Key::Escape);
    rt.button_down(p.0, p.1, PointerButton::Middle);
    frame(&mut rt);
    assert!(rt.state.rearrange.gesture.is_none());
    rt.button_up(p.0, p.1, PointerButton::Middle);
    frame(&mut rt);
    assert!(matches!(rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::Confirm { method, .. }) if method == "session.close_window"));
    press(&mut rt, Key::Escape);
    rt.button_down(p.0, p.1, PointerButton::Secondary);
    rt.button_up(p.0, p.1, PointerButton::Secondary);
    frame(&mut rt);
    assert!(matches!(
        rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::Window)
    ));
}

#[test]
fn sidebar_tabs_reorder_and_transfer_but_never_to_another_hosts_matching_id() {
    for vertical in [false, true] {
        let (s, rx) = workspace_for_drag(true, vertical);
        let mut rt = runtime(s);
        settle(&mut rt);
        let key = if vertical {
            "sidebar-tab:0:s:single"
        } else {
            "tab:single"
        };
        let from = at(&rt, key, 0.4, 0.5);
        if vertical {
            let end = at(&rt, "sidebar-tab:0:s:split", 0.4, 0.85);
            down(&mut rt, from);
            motion(&mut rt, end);
            assert_eq!(element(&rt, "drag-insertion").rect[3], 2.);
            up(&mut rt, end);
            assert_eq!(
                commands(&rx),
                [(
                    EPOCH,
                    "session.move_window",
                    json!({"session_id":"s", "window_id":"single"})
                )]
            );
        }
        let to = at(&rt, "session:0:second", 0.5, 0.5);
        let other = at(&rt, "session:1:second", 0.5, 0.5);
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(has(&rt, "session-target:0:second"));
        assert_eq!(element_text(&rt, "session-move:0:second"), ["Move"]);
        assert_eq!(element(&rt, "session:0:second").fill.a, 0.10);
        motion(&mut rt, other);
        assert!(!has(&rt, "session-move:0:second"));
        assert!(!has(&rt, "session-target:0:second"));
        assert!(!has(&rt, "session-target:1:second"));
        up(&mut rt, other);
        assert!(commands(&rx).is_empty());

        down(&mut rt, from);
        motion(&mut rt, to);
        up(&mut rt, to);
        assert_eq!(
            commands(&rx),
            [(
                EPOCH,
                "session.transfer_window",
                json!({"session_id":"s", "window_id":"single", "to_session_id":"second"})
            )]
        );
        assert_eq!(
            rt.state.model().view().unwrap().windows.len(),
            2,
            "wait for Rex"
        );

        rt.update(|s, _| s.hosts[0].model.protocol.api_revision = Some(21));
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(!has(&rt, "session-target:0:second"));
        up(&mut rt, to);
        assert!(commands(&rx).is_empty(), "transfer needs API 22");
    }
}

#[test]
fn session_drag_reorders_only_its_host_under_zoom_and_no_ops_at_origin() {
    let (mut s, rx) = workspace_for_drag(true, false);
    s.settings.ui_scale = 1.3;
    let mut rt = runtime_at(s, (1200., 800.));
    settle(&mut rt);
    let from = at(&rt, "session:0:second", 0.5, 0.5);
    let first = at(&rt, "session:0:s", 0.5, 0.22);
    let third_top = at(&rt, "session:0:third", 0.5, 0.25);
    let last = at(&rt, "session:0:third", 0.5, 0.8);
    let foreign = at(&rt, "session:1:second", 0.5, 0.8);
    for p in [third_top, from, foreign] {
        down(&mut rt, from);
        motion(&mut rt, first);
        assert!(has(&rt, "drag-insertion"));
        assert_eq!(element(&rt, "session:0:second").opacity, 0.55);
        motion(&mut rt, p);
        assert!(!has(&rt, "drag-insertion"));
        up(&mut rt, p);
        assert!(commands(&rx).is_empty());
    }
    for (p, payload) in [
        (
            first,
            json!({"session_id":"second", "before_session_id":"s"}),
        ),
        (last, json!({"session_id":"second"})),
    ] {
        down(&mut rt, from);
        motion(&mut rt, p);
        up(&mut rt, p);
        assert_eq!(commands(&rx), [(EPOCH, "session.move", payload)]);
    }
    assert_eq!(rt.state.model().sessions[1].session_id, "second");
}

/// The switcher's row for `session` on host `host`, by what it selects.
fn switcher_row(rt: &Runtime<Workspace>, host: usize, session: &str) -> String {
    let row = rt
        .state
        .entries()
        .iter()
        .position(|e| matches!(&e.action, Intent::Select(h, id) if *h == host && id == session))
        .unwrap_or_else(|| panic!("no switcher row for {session} on host {host}"));
    format!("entry:{row}")
}

/// The switcher's highlighted row.
fn lit(rt: &Runtime<Workspace>) -> String {
    format!("entry:{}", rt.state.panel.as_ref().unwrap().selected)
}

fn switcher_open(rt: &Runtime<Workspace>) -> bool {
    matches!(
        rt.state.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::Picker(true))
    )
}

fn open_switcher(rt: &mut Runtime<Workspace>) {
    rt.update(|s, _| s.picker(true));
    settle(rt);
}

#[test]
fn switcher_rows_reorder_their_hosts_sessions_with_the_sidebars_request_and_stay_open() {
    for (scale, size) in [(1., (640., 480.)), (1.3, (1200., 800.))] {
        // The sidebar is closed: the switcher is the only place these sessions are listed.
        let (mut s, rx) = workspace_for_drag(false, false);
        s.settings.ui_scale = scale;
        let mut rt = runtime_at(s, size);
        open_switcher(&mut rt);
        let source = switcher_row(&rt, 0, "second");
        let from = at(&rt, &source, 0.5, 0.5);
        let first = at(&rt, &switcher_row(&rt, 0, "s"), 0.5, 0.22);
        let third_top = at(&rt, &switcher_row(&rt, 0, "third"), 0.5, 0.25);
        let last = at(&rt, &switcher_row(&rt, 0, "third"), 0.5, 0.8);
        let foreign = at(&rt, &switcher_row(&rt, 1, "second"), 0.5, 0.8);
        let rows = [element(&rt, &source).rect, element(&rt, "results").rect];
        for (p, under) in [
            (third_top, (0, "third")),
            (from, (0, "second")),
            (foreign, (1, "second")),
        ] {
            down(&mut rt, from);
            motion(&mut rt, first);
            let bar = element(&rt, "drag-insertion");
            for button in ["rename", "close"] {
                assert!(!has(
                    &rt,
                    &format!("{button}:{}", source.trim_start_matches("entry:"))
                ));
            }
            let list = element(&rt, "results-scroll").rect;
            assert!((bar.rect[3] - 2. * scale).abs() < 0.01, "{:?}", bar.rect);
            assert!(bar.inert);
            assert!(
                bar.rect[0] >= list[0] && bar.rect[0] + bar.rect[2] <= list[0] + list[2],
                "the bar stays inside the list: {:?} in {list:?}",
                bar.rect
            );
            // Over the popup it belongs to, where the pointer is.
            let drawn = rt.elements();
            let at = |key: &str| drawn.iter().position(|e| e.key.as_deref() == Some(key));
            assert!(at("drag-insertion") > at("menu-surface"));
            assert!((element(&rt, &source).opacity - 0.55).abs() < 0.001);
            let button = |e: &ElementInfo| {
                e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("rename:") || key.starts_with("close:"))
            };
            assert!(!drawn.iter().any(|e| !e.exiting && button(e)));
            // The previous highlight may still be exiting on the first frame.
            settle(&mut rt);
            assert!(!rt.elements().iter().any(button));
            // Cues only: no row moved, and the highlight stays on the row being held, so
            // no row under the pointer lights up like a drop target.
            assert_eq!(
                [element(&rt, &source).rect, element(&rt, "results").rect],
                rows
            );
            assert_eq!(lit(&rt), source);
            motion(&mut rt, p);
            assert!(!has(&rt, "drag-insertion"), "{p:?}");
            up(&mut rt, p);
            assert!(commands(&rx).is_empty(), "{p:?}");
            assert!(
                switcher_open(&rt),
                "a drop that changes nothing closes nothing"
            );
            // Let go, the highlight is the pointer's again: the row it is over.
            assert_eq!(lit(&rt), switcher_row(&rt, under.0, under.1));
            assert!((element(&rt, &source).opacity - 1.).abs() < 0.001);
        }
        for (p, payload) in [
            (
                first,
                json!({"session_id":"second", "before_session_id":"s"}),
            ),
            (last, json!({"session_id":"second"})),
        ] {
            down(&mut rt, from);
            motion(&mut rt, p);
            assert!(commands(&rx).is_empty(), "no request before release");
            up(&mut rt, p);
            assert_eq!(commands(&rx), [(EPOCH, "session.move", payload)]);
            assert!(switcher_open(&rt), "the list stays to show Rex's new order");
            assert!(!has(&rt, "drag-insertion"));
        }
        // The order is Rex's: nothing moved here, and the session on screen did not change.
        assert_eq!(rt.state.model().sessions[1].session_id, "second");
        assert_eq!(rt.state.model().selected.as_deref(), Some("s"));

        // When Rex answers the last drop, the switcher lists its order, and the row that
        // was let go is the one under the pointer.
        rt.update(|s, tx| {
            let mut model = s.hosts[0].model.clone();
            let moved = model.sessions.remove(1);
            model.sessions.push(moved);
            *s.hosts[0].connection.model.lock().unwrap() = model;
            s.sync(0, tx);
        });
        settle(&mut rt);
        assert!(switcher_open(&rt));
        let top = |rt: &Runtime<Workspace>, id: &str| element(rt, &switcher_row(rt, 0, id)).rect[1];
        assert!(top(&rt, "s") < top(&rt, "third") && top(&rt, "third") < top(&rt, "second"));
        assert_eq!(lit(&rt), switcher_row(&rt, 0, "second"));
    }
}

#[test]
fn a_short_press_in_the_switcher_still_switches_and_its_buttons_never_arm_a_drag() {
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    open_switcher(&mut rt);
    let row = switcher_row(&rt, 0, "second");
    let p = at(&rt, &row, 0.4, 0.5);
    down(&mut rt, p);
    let short = (p.0 + 4., p.1 + 4.);
    motion(&mut rt, short);
    assert!(rt.state.rearrange.cue.is_none());
    assert!(!has(&rt, "drag-insertion"));
    assert!((element(&rt, &row).opacity - 1.).abs() < 0.001);
    up(&mut rt, short);
    let sent = rx.try_iter().collect::<Vec<_>>();
    assert!(
        sent.iter()
            .any(|c| matches!(c, HostCommand::Navigate { session, .. } if session == "second")),
        "the press switched to its session"
    );
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, HostCommand::LayoutDrop { .. }))
    );
    assert!(rt.state.panel.is_none(), "a click closes the switcher");

    // The highlighted row's pencil and close buttons are buttons, not handles.
    open_switcher(&mut rt);
    let row = switcher_row(&rt, 0, "third");
    let over = at(&rt, &row, 0.4, 0.5);
    motion(&mut rt, over);
    let index = row.trim_start_matches("entry:");
    for button in ["rename", "close"] {
        assert_eq!(
            &element(&rt, &format!("{button}:{index}")).rect[2..],
            &[26., 26.]
        );
    }
    let pencil = at(&rt, &format!("rename:{index}"), 0.5, 0.5);
    let above = at(&rt, &switcher_row(&rt, 0, "s"), 0.5, 0.22);
    down(&mut rt, pencil);
    assert!(rt.state.rearrange.gesture.is_none());
    motion(&mut rt, above);
    assert!(!has(&rt, "drag-insertion"));
    up(&mut rt, above);
    assert!(commands(&rx).is_empty());
}

#[test]
fn the_switcher_refuses_a_drag_while_filtered_renaming_offline_or_in_commands() {
    for reason in ["filtered", "renaming", "offline", "commands"] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        if reason == "commands" {
            // Commands lists sessions for a search; that list is matches, not an order.
            rt.update(|s, _| {
                s.picker(false);
                s.panel.as_mut().unwrap().inputs[0].text = "label".into();
                s.query_changed();
            });
            settle(&mut rt);
        } else {
            open_switcher(&mut rt);
        }
        rt.update(|s, _| match reason {
            "filtered" => {
                // Both rows still match and are still drawn, but the list is no longer
                // the whole order.
                s.panel.as_mut().unwrap().inputs[0].text = "d".into();
                s.query_changed();
            }
            "renaming" => s.start_rename(0, "s".into()),
            "offline" => s.hosts[0].model.connected = false,
            _ => {}
        });
        settle(&mut rt);
        let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
        let to = at(&rt, &switcher_row(&rt, 0, "second"), 0.4, 0.22);
        down(&mut rt, from);
        assert!(rt.state.rearrange.gesture.is_none(), "{reason}");
        motion(&mut rt, to);
        assert!(!has(&rt, "drag-insertion"), "{reason}");
        up(&mut rt, to);
        assert!(
            !rx.try_iter()
                .any(|c| matches!(c, HostCommand::LayoutDrop { .. })),
            "{reason}"
        );
    }
}

#[test]
fn escape_and_changes_under_a_switcher_drag_cancel_it_before_release() {
    for reason in [
        "escape",
        "epoch",
        "offline",
        "source gone",
        "session switch",
        "filter",
        "rename",
        "closed",
        "commands",
        "focus",
        "pointer",
    ] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        open_switcher(&mut rt);
        let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
        let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(has(&rt, "drag-insertion"), "{reason}");
        match reason {
            "escape" => press(&mut rt, Key::Escape),
            "focus" => rt.window_focus(false),
            "pointer" => rt.cancel_pointer(),
            "closed" => rt.update(|s, tx| s.close_panel(tx)),
            "commands" => rt.update(|s, _| s.picker(false)),
            // Typing and renaming change the list without a host wake; the app's poll
            // sees them before the next frame is drawn.
            "filter" | "rename" => rt.update(|s, tx| {
                if reason == "filter" {
                    s.panel.as_mut().unwrap().inputs[0].text = "d".into();
                    s.query_changed();
                } else {
                    s.start_rename(0, "second".into());
                }
                crate::app::poll(s, 0., tx);
            }),
            _ => rt.update(|s, tx| {
                let mut model = s.hosts[0].model.clone();
                match reason {
                    "epoch" => model.connection_epoch += 1,
                    "offline" => model.connected = false,
                    "source gone" => {
                        model.sessions.pop();
                    }
                    "session switch" => model.selected = Some("second".into()),
                    _ => unreachable!(),
                }
                *s.hosts[0].connection.model.lock().unwrap() = model;
                s.sync(0, tx);
            }),
        }
        frame(&mut rt);
        assert!(rt.state.rearrange.gesture.is_none(), "{reason}");
        assert!(!has(&rt, "drag-insertion"), "{reason}");
        if reason == "escape" {
            assert!(switcher_open(&rt), "Escape ends the drag, not the switcher");
        }
        motion(&mut rt, (to.0 + 1., to.1));
        up(&mut rt, to);
        assert!(commands(&rx).is_empty(), "{reason}");
        if reason == "escape" {
            assert!(switcher_open(&rt), "and the release is not a click");
            press(&mut rt, Key::Escape);
            assert!(
                rt.state.panel.is_none(),
                "the next Escape closes it as before"
            );
        }
    }
}

#[test]
fn a_switcher_list_that_reorders_under_a_held_row_drops_nothing() {
    // The pointer either moves again before it is released, or is released where it is.
    for moves in [true, false] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        open_switcher(&mut rt);
        let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
        let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(has(&rt, "drag-insertion"));
        // Another client moves a session: the switcher's rows are keyed by position, so the
        // pressed element now draws a different session.
        rt.update(|s, tx| {
            let mut model = s.hosts[0].model.clone();
            model.sessions.swap(1, 2);
            *s.hosts[0].connection.model.lock().unwrap() = model;
            s.sync(0, tx);
        });
        settle(&mut rt);
        // The carried session is still listed and the point is still a gap for it.
        assert!(rt.state.rearrange.gesture.is_some());
        if moves {
            // The next motion ends the drag at once; the cue does not stand until release.
            motion(&mut rt, (to.0 + 1., to.1));
            assert!(rt.state.rearrange.gesture.is_none());
            assert!(!has(&rt, "drag-insertion"));
        }
        up(&mut rt, to);
        assert!(commands(&rx).is_empty(), "moves={moves}");
        assert!(rt.state.rearrange.gesture.is_none(), "moves={moves}");
        assert!(!has(&rt, "drag-insertion"), "moves={moves}");
        assert!(switcher_open(&rt), "moves={moves}");
        // The list is usable again at once: the highlight follows the pointer.
        let over = at(&rt, &switcher_row(&rt, 0, "second"), 0.4, 0.5);
        motion(&mut rt, over);
        assert_eq!(lit(&rt), switcher_row(&rt, 0, "second"), "moves={moves}");
    }
}

#[test]
fn sidebar_switcher_drag_can_leave_the_popup_but_not_the_window() {
    for leave_window in [false, true] {
        let (s, rx) = workspace_for_drag(true, false);
        let mut rt = polled_runtime_at(s, (640., 480.));
        settle(&mut rt);
        click(&mut rt, "session-search");
        settle(&mut rt);
        assert!(switcher_open(&rt));
        let from = at(&rt, &switcher_row(&rt, 0, "second"), 0.4, 0.5);
        let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
        let menu = element(&rt, "menu-surface").rect;
        let outside = (menu[0] + menu[2] + 40., from.1);
        assert!(outside.0 < 640.);
        down(&mut rt, from);
        motion(&mut rt, outside);
        settle(&mut rt);
        assert!(rt.state.rearrange.holding());
        assert!(!has(&rt, "drag-insertion"));
        motion(&mut rt, to);
        settle(&mut rt);
        assert!(has(&rt, "drag-insertion"));
        assert!(commands(&rx).is_empty());
        if leave_window {
            rt.pointer_leave();
            settle(&mut rt);
            assert!(!rt.state.rearrange.holding());
            assert!(!has(&rt, "drag-insertion"));
        }
        up(&mut rt, to);
        if leave_window {
            assert!(commands(&rx).is_empty());
        } else {
            assert_eq!(
                commands(&rx),
                [(
                    EPOCH,
                    "session.move",
                    json!({"session_id":"second", "before_session_id":"s"})
                )]
            );
        }
        assert!(switcher_open(&rt));
        assert_eq!(rt.state.model().sessions[1].session_id, "second");
    }
}

#[test]
fn leaving_the_window_ends_a_switcher_drag_and_a_release_out_there_drops_nothing() {
    // The platform may report nothing after the leave: the release then arrives at the
    // last point seen inside, here a valid gap.
    for polled in [false, true] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        open_switcher(&mut rt);
        let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
        let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(has(&rt, "drag-insertion"));
        // Inside the window the app's poll leaves the drag alone.
        rt.update(|s, tx| {
            crate::app::poll(s, 0., tx);
        });
        frame(&mut rt);
        assert!(has(&rt, "drag-insertion"), "polled={polled}");
        rt.pointer_leave();
        if polled {
            rt.update(|s, tx| {
                crate::app::poll(s, 0., tx);
            });
            frame(&mut rt);
            assert!(rt.state.rearrange.gesture.is_none());
            assert!(!has(&rt, "drag-insertion"), "the cue goes with the pointer");
        }
        up(&mut rt, to);
        assert!(commands(&rx).is_empty(), "polled={polled}");
        assert!(rt.state.rearrange.gesture.is_none(), "polled={polled}");
        assert!(!has(&rt, "drag-insertion"), "polled={polled}");
        assert!(switcher_open(&rt), "polled={polled}");
        // Back inside, the next drag works as before.
        down(&mut rt, from);
        motion(&mut rt, to);
        up(&mut rt, to);
        assert_eq!(
            commands(&rx),
            [(
                EPOCH,
                "session.move",
                json!({"session_id":"third", "before_session_id":"s"})
            )]
        );
    }
}

fn navigated(rx: &flume::Receiver<HostCommand>) -> Vec<String> {
    rx.try_iter()
        .filter_map(|c| match c {
            HostCommand::Navigate { session, .. } => Some(session),
            _ => None,
        })
        .collect()
}

/// Rex's answer to a drop: `session` now sits before `before`, or last.
fn rex_moves(rt: &mut Runtime<Workspace>, session: &str, before: Option<&str>) {
    rt.update(|s, tx| {
        let mut model = s.hosts[0].model.clone();
        let from = model
            .sessions
            .iter()
            .position(|x| x.session_id == session)
            .unwrap();
        let moved = model.sessions.remove(from);
        let to = before.map_or(model.sessions.len(), |b| {
            model
                .sessions
                .iter()
                .position(|x| x.session_id == b)
                .unwrap()
        });
        model.sessions.insert(to, moved);
        *s.hosts[0].connection.model.lock().unwrap() = model;
        s.sync(0, tx);
    });
    settle(rt);
}

#[test]
fn a_session_chosen_by_keyboard_after_a_drop_is_the_one_enter_opens_when_rex_reorders() {
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    open_switcher(&mut rt);
    let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
    let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
    down(&mut rt, from);
    motion(&mut rt, to);
    up(&mut rt, to);
    assert_eq!(commands(&rx).len(), 1, "the drop was asked for");
    // Before Rex answers, the keyboard picks the row under the first: "second".
    press(&mut rt, Key::Down);
    assert_eq!(lit(&rt), switcher_row(&rt, 0, "second"));
    // Rex's order puts "third" first, so every row below it moves down one.
    rex_moves(&mut rt, "third", Some("s"));
    assert_eq!(
        lit(&rt),
        switcher_row(&rt, 0, "second"),
        "the highlight follows the session, not its old position"
    );
    press(&mut rt, Key::Enter);
    assert_eq!(navigated(&rx), ["second"]);

    // The same for the row the switcher opens on, before any key is pressed.
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    open_switcher(&mut rt);
    assert_eq!(lit(&rt), switcher_row(&rt, 0, "s"));
    rex_moves(&mut rt, "s", None);
    assert_eq!(lit(&rt), switcher_row(&rt, 0, "s"));
    press(&mut rt, Key::Up);
    assert_eq!(lit(&rt), switcher_row(&rt, 0, "third"));
    press(&mut rt, Key::Enter);
    assert_eq!(navigated(&rx), ["third"]);

    // A session that is gone runs nothing, and never the row that took its place.
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    open_switcher(&mut rt);
    press(&mut rt, Key::Down);
    assert_eq!(lit(&rt), switcher_row(&rt, 0, "second"));
    rt.update(|s, tx| {
        let mut model = s.hosts[0].model.clone();
        model.sessions.remove(1);
        *s.hosts[0].connection.model.lock().unwrap() = model;
        s.sync(0, tx);
    });
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(navigated(&rx).is_empty());
}

#[test]
fn a_release_over_a_footer_row_leaves_the_highlight_there_and_enter_runs_it() {
    let (s, rx) = workspace_for_drag(false, false);
    let mut rt = runtime(s);
    open_switcher(&mut rt);
    let footer = rt
        .state
        .entries()
        .iter()
        .position(|e| e.footer && matches!(e.action, Intent::CreateOn(0, None)))
        .expect("New session on this host");
    let footer = format!("entry:{footer}");
    let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
    let gap = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
    let over = at(&rt, &footer, 0.4, 0.5);
    down(&mut rt, from);
    motion(&mut rt, gap);
    assert!(has(&rt, "drag-insertion"));
    motion(&mut rt, over);
    assert!(!has(&rt, "drag-insertion"), "the footer is no gap");
    up(&mut rt, over);
    assert!(commands(&rx).is_empty());
    assert!(switcher_open(&rt));
    assert_eq!(
        lit(&rt),
        footer,
        "the highlight is where the pointer let go"
    );
    press(&mut rt, Key::Enter);
    let sent = rx.try_iter().collect::<Vec<_>>();
    assert!(
        sent.iter()
            .any(|c| matches!(c, HostCommand::CreateSession { label: None, .. })),
        "Enter ran New session"
    );
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, HostCommand::Navigate { .. })),
        "and never the session that was carried"
    );
}

/// One finger down at `from`, dragged to `to` in steps, and lifted.
fn swipe(rt: &mut Runtime<Workspace>, from: (f32, f32), to: (f32, f32)) {
    use rune::TouchPhase::*;
    rt.touch(1, Started, from.0, from.1, 0.);
    frame(rt);
    for step in 1..=8 {
        let t = step as f32 / 8.;
        rt.touch(
            1,
            Moved,
            from.0 + (to.0 - from.0) * t,
            from.1 + (to.1 - from.1) * t,
            f64::from(step) * 0.016,
        );
        frame(rt);
    }
    rt.touch(1, Ended, to.0, to.1, 0.2);
    settle(rt);
}

#[test]
fn a_finger_pans_a_filtered_switcher_and_carries_a_row_only_where_rows_drag() {
    // Rune gives a finger's drag to any element with a drag handler, so only the rows that
    // are handles stop the list panning under it. Every other row has no handler.
    for filtered in [true, false] {
        let (mut s, rx) = workspace_for_drag(false, false);
        s.hosts[0]
            .model
            .sessions
            .extend((0..30).map(|i| session(&format!("more-{i}"))));
        let mut rt = runtime_at(s, (640., 480.));
        open_switcher(&mut rt);
        if filtered {
            // Every row still matches, but a filtered list is not an order to drag in.
            rt.update(|s, _| {
                s.panel.as_mut().unwrap().inputs[0].text = "label".into();
                s.query_changed();
            });
            settle(&mut rt);
        }
        let list = element(&rt, "results-scroll").rect;
        let before = element(&rt, "results").rect;
        assert!(before[3] > list[3] + 100., "the list overflows: {before:?}");
        if filtered {
            let from = visible_center(&rt, &switcher_row(&rt, 0, "more-1"));
            swipe(&mut rt, from, (from.0, from.1 - 90.));
            let after = element(&rt, "results").rect;
            assert!(
                after[1] < before[1] - 40.,
                "the list followed the finger: {before:?} -> {after:?}"
            );
            assert!(
                rx.try_iter().all(|c| !matches!(
                    c,
                    HostCommand::LayoutDrop { .. } | HostCommand::Navigate { .. }
                )),
                "a pan asks Rex for nothing"
            );
        } else {
            // A handle: the finger carries the row, the list stays where it was, and the
            // drop is the mouse's request. (A finger hovers nothing; that is not a window
            // leave.)
            let from = visible_center(&rt, &switcher_row(&rt, 0, "third"));
            let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
            swipe(&mut rt, from, to);
            assert_eq!(element(&rt, "results").rect, before);
            assert_eq!(
                commands(&rx),
                [(
                    EPOCH,
                    "session.move",
                    json!({"session_id":"third", "before_session_id":"s"})
                )]
            );
        }
        assert!(rt.state.rearrange.gesture.is_none(), "filtered={filtered}");
        assert!(!has(&rt, "drag-insertion"), "filtered={filtered}");
        assert!(switcher_open(&rt), "neither a pan nor a drop is a tap");

        // Aim at the second row wholly in view.
        use rune::TouchPhase::*;
        let drawn = rt.elements();
        let (tapped, tap) = rt
            .state
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match &e.action {
                Intent::Select(0, id) => {
                    let row = drawn
                        .iter()
                        .find(|d| !d.exiting && d.key.as_deref() == Some(&format!("entry:{i}")))?;
                    let [x, y, w, h] = row.visible;
                    (h > 0. && (h - row.rect[3]).abs() < 0.5)
                        .then(|| (id.clone(), (x + w / 2., y + h / 2.)))
                }
                _ => None,
            })
            .nth(1)
            .expect("a session row in view");
        if filtered {
            // The pan is still coasting. Rune catches it on the first tap without
            // activating the row moving under the finger.
            rt.touch(2, Started, tap.0, tap.1, 1.);
            frame(&mut rt);
            rt.touch(2, Ended, tap.0, tap.1, 1.05);
            settle(&mut rt);
            assert!(navigated(&rx).is_empty());
            assert!(switcher_open(&rt));
        }
        // A tap on a stationary row selects it, handle or not.
        rt.touch(3, Started, tap.0, tap.1, 1.2);
        frame(&mut rt);
        rt.touch(3, Ended, tap.0, tap.1, 1.25);
        settle(&mut rt);
        assert_eq!(navigated(&rx), [tapped], "filtered={filtered}");
    }
}

#[test]
fn a_switcher_row_that_cannot_drag_has_no_handler_and_presses_as_it_always_did() {
    // A press that travels inside its row is still that row's press where the row is not a
    // handle; on a handle, the same travel is the start of a drag and switches nothing.
    for filtered in [true, false] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        open_switcher(&mut rt);
        if filtered {
            rt.update(|s, _| {
                s.panel.as_mut().unwrap().inputs[0].text = "label".into();
                s.query_changed();
            });
            settle(&mut rt);
        }
        let p = at(&rt, &switcher_row(&rt, 0, "third"), 0.3, 0.5);
        let q = (p.0 + 40., p.1 + 2.);
        down(&mut rt, p);
        assert_eq!(rt.state.rearrange.gesture.is_some(), !filtered);
        motion(&mut rt, q);
        up(&mut rt, q);
        assert_eq!(
            navigated(&rx),
            if filtered { vec!["third"] } else { vec![] },
            "filtered={filtered}"
        );
        assert_eq!(switcher_open(&rt), !filtered);
    }
}

#[test]
fn pane_header_swaps_tiled_panes_but_buttons_and_floating_headers_do_not_arm_it() {
    let (mut s, rx) = workspace_for_drag(false, false);
    let window = &mut s.hosts[0].model.views.get_mut("s").unwrap().windows[1];
    window.layers.push(
        serde_json::from_value(json!({
            "kind":"floating", "layer_id":"float", "bounds":[0.2, 0.45, 0.4, 0.4],
            "layout":{"block_id":"block:f"}, "blocks":[{"block_id":"block:f"}]
        }))
        .unwrap(),
    );
    let mut rt = runtime(s);
    settle(&mut rt);
    let from = at(&rt, "pane-header:block:b", 0.1, 0.5);
    let origin = at(&rt, "pane:block:b", 0.1, 0.7);
    let to = at(&rt, "pane:block:c", 0.8, 0.7);
    let floating = at(&rt, "pane-header:block:f", 0.25, 0.5);
    let zoom = at(&rt, "pane-zoom:block:b", 0.5, 0.5);
    down(&mut rt, zoom);
    motion(&mut rt, to);
    assert!(rt.state.rearrange.gesture.is_none());
    up(&mut rt, to);
    assert!(commands(&rx).is_empty());
    down(&mut rt, zoom);
    assert!(rt.state.rearrange.gesture.is_none());
    up(&mut rt, zoom);
    assert!(
        rx.try_iter()
            .any(|c| matches!(c, HostCommand::Request { method, payload }
        if method == "session.zoom_block" && payload["block_id"] == "block:b"))
    );

    down(&mut rt, floating);
    assert!(rt.state.layer_drag.is_some());
    assert!(rt.state.rearrange.gesture.is_none());
    rt.cancel_pointer();
    frame(&mut rt);

    down(&mut rt, from);
    motion(&mut rt, origin);
    assert!(!has(&rt, "pane-drop-target:block:b"));
    motion(&mut rt, floating);
    assert!(!has(&rt, "pane-drop-target:block:f"));
    assert!(!has(&rt, "pane-drop-target:block:b"));
    motion(&mut rt, to);
    let ring = element(&rt, "pane-drop-target:block:c");
    assert!(ring.inert);
    assert_eq!(ring.fill.a, 0.10);
    assert_eq!(element(&rt, "pane-header:block:b").opacity, 0.55);
    let layout = rt.state.model().window().unwrap().clone();
    up(&mut rt, to);
    assert_eq!(
        commands(&rx),
        [(
            EPOCH,
            "session.swap_blocks",
            json!({"session_id":"s", "block_id":"block:b", "other_block_id":"block:c"})
        )]
    );
    assert_eq!(rt.state.model().window(), Some(&layout));
}

#[test]
fn escape_cancels_and_never_reaches_the_pty_or_rearms_the_drag() {
    let (mut s, rx) = workspace_for_drag(false, false);
    let (send, keys) = flume::unbounded();
    let _terminal = framed_terminal(&mut s, "block:b", &send, b"live terminal");
    let mut rt = runtime(s);
    settle(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(
        keys.try_iter().any(|c| matches!(
            c,
            HostCommand::Terminal {
                command: Command::Key(_),
                ..
            }
        )),
        "the test has PTY input routing"
    );
    let from = at(&rt, "pane-header:block:b", 0.1, 0.5);
    let to = at(&rt, "pane:block:c", 0.7, 0.5);
    down(&mut rt, from);
    motion(&mut rt, to);
    assert!(has(&rt, "pane-drop-target:block:c"));
    press(&mut rt, Key::Escape);
    assert!(rt.state.rearrange.gesture.is_none());
    assert!(!has(&rt, "pane-drop-target:block:c"));
    assert!(!keys.try_iter().any(|c| matches!(
        c,
        HostCommand::Terminal {
            command: Command::Key(_),
            ..
        }
    )));
    motion(&mut rt, (to.0 + 20., to.1));
    up(&mut rt, to);
    assert!(commands(&rx).is_empty());
}

#[test]
fn model_and_ui_changes_cancel_an_armed_drag_before_release() {
    for reason in [
        "epoch",
        "offline",
        "source gone",
        "tab switch",
        "session switch",
        "host switch",
        "modal",
        "focus",
        "copy",
        "pointer",
    ] {
        let (mut s, rx) = workspace_for_drag(false, false);
        let sender = s.hosts[0].connection.commands.clone();
        let _terminal = framed_terminal(&mut s, "block:b", &sender, b"content");
        let mut rt = runtime(s);
        settle(&mut rt);
        let from = at(&rt, "tab:split", 0.5, 0.5);
        let to = at(&rt, "tab:single", 0.25, 0.5);
        down(&mut rt, from);
        motion(&mut rt, to);
        assert!(has(&rt, "drag-insertion"), "{reason}");
        match reason {
            "modal" => rt.update(|s, _| s.picker(false)),
            "host switch" => rt.update(|s, tx| s.activate_host(1, tx)),
            "focus" => rt.window_focus(false),
            "copy" => rt.update(|s, tx| s.enter_copy_mode(tx)),
            "pointer" => rt.cancel_pointer(),
            _ => rt.update(|s, tx| {
                let mut model = s.hosts[0].model.clone();
                match reason {
                    "epoch" => model.connection_epoch += 1,
                    "offline" => model.connected = false,
                    "source gone" => {
                        model.views.get_mut("s").unwrap().windows.pop();
                    }
                    "tab switch" => {
                        model.views.get_mut("s").unwrap().active_window_id = Some("single".into())
                    }
                    "session switch" => model.selected = Some("second".into()),
                    _ => unreachable!(),
                }
                *s.hosts[0].connection.model.lock().unwrap() = model;
                s.sync(0, tx);
            }),
        }
        frame(&mut rt);
        assert!(rt.state.rearrange.gesture.is_none(), "{reason}");
        assert!(!has(&rt, "drag-insertion"), "{reason}");
        motion(&mut rt, (to.0 + 1., to.1));
        up(&mut rt, to);
        assert!(commands(&rx).is_empty(), "{reason}");
    }
}

fn pane_resizes(rx: &flume::Receiver<HostCommand>) -> Vec<Value> {
    rx.try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::Request { method, payload } if method == "session.resize_pane" => {
                Some(payload)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_double_click_requests_one_equal_server_split_and_waits_for_the_reply() {
    for compact in [false, true] {
        let (mut ws, rx) = workspace_for_drag(false, false);
        if compact {
            ws.settings.pane_density = rex_rune::settings::PaneDensity::Compact;
        }
        let split = &mut ws.hosts[0].model.views.get_mut("s").unwrap().windows[1].layers[0];
        split.layout.as_mut().unwrap().split.as_mut().unwrap().ratio = 0.63;
        let mut rt = runtime(ws);
        settle(&mut rt);
        let key = "divider:block:b:block:c";
        let divider = element(&rt, key);
        assert_eq!(
            divider.help.as_deref(),
            Some("Drag to resize · Double-click to equalize")
        );
        assert_eq!(divider.rect[2], 10.);
        let (x, y) = at(&rt, key, 0.5, 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        assert!(pane_resizes(&rx).is_empty());
        rt.pointer_down(x, y);
        rt.pointer_move(x + 1., y);
        rt.pointer_up(x + 1., y);
        settle(&mut rt);
        assert_eq!(
            pane_resizes(&rx),
            [serde_json::json!({
                "session_id":"s", "direction":"horizontal",
                "before_block_id":"block:b", "after_block_id":"block:c", "ratio":0.5
            })]
        );
        assert!(rt.state.drag.is_none());
        assert_eq!(element(&rt, key).rect, divider.rect);
    }
}

#[test]
fn split_divider_bands_keep_capture_when_the_hover_line_unmounts() {
    for band in ["trailing", "leading", "controls"] {
        let (mut ws, rx) = workspace_for_drag(false, false);
        ws.settings.pane_density = rex_rune::settings::PaneDensity::Compact;
        ws.settings.pane_header = rex_rune::settings::PaneHeader::Always;
        let window = &mut ws.hosts[0].model.views.get_mut("s").unwrap().windows[1];
        window.focused_block_id = Some("block:c".into());
        let split = window.layers[0]
            .layout
            .as_mut()
            .unwrap()
            .split
            .as_mut()
            .unwrap();
        split.direction = rexrs::api::Direction::Vertical;
        split.ratio = 0.4;
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        let [left, top, width, height] = element(&rt, "divider:block:b:block:c").rect;
        let seam = top + height / 2.;
        let (x, y) = match band {
            // Just inside the trailing pad, clear of the 6 pt window resize edge.
            "trailing" => (left + width - 7., seam),
            "leading" => (left + 20., seam),
            _ => (visible_center(&rt, "pane-close:block:c").0, seam - 7.),
        };
        let resize = |ratio: f64| {
            json!({
                "session_id":"s", "direction":"vertical",
                "before_block_id":"block:b", "after_block_id":"block:c", "ratio":ratio
            })
        };
        motion(&mut rt, (x, y));
        down(&mut rt, (x, y));
        let mut ratio = 0.4;
        for dy in [12., 24., 48.] {
            motion(&mut rt, (x, y + dy));
            let drag = rt
                .state
                .drag
                .as_ref()
                .unwrap_or_else(|| panic!("{band} lost capture"));
            assert!(drag.ratio > ratio, "{band} stalled at {ratio}");
            ratio = drag.ratio;
            assert!(pane_resizes(&rx).is_empty());
        }
        up(&mut rt, (x, y + 48.));
        assert!(rt.state.drag.is_none());
        assert_eq!(pane_resizes(&rx), [resize(ratio)], "{band}");

        settle(&mut rt);
        down(&mut rt, (x, y));
        motion(&mut rt, (x, y + 4.));
        up(&mut rt, (x, y + 4.));
        assert!(pane_resizes(&rx).is_empty(), "{band} resized inside slop");
        settle(&mut rt);
        for _ in 0..2 {
            down(&mut rt, (x, y));
            up(&mut rt, (x, y));
        }
        assert_eq!(pane_resizes(&rx), [resize(0.5)], "{band}");
        assert!(rt.state.drag.is_none());
    }
}

#[test]
fn a_cancelled_divider_drag_never_rearms_on_later_motion_or_release() {
    for reason in [
        None,
        Some("cleared"),
        Some("pointer"),
        Some("session switch"),
    ] {
        let (s, rx) = workspace_for_drag(false, false);
        let mut rt = runtime(s);
        settle(&mut rt);
        let divider = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("divider:")))
            .expect("the split tab has a divider")
            .rect;
        let from = (divider[0] + divider[2] / 2., divider[1] + divider[3] / 2.);
        down(&mut rt, from);
        motion(&mut rt, (from.0 + 40., from.1 + 40.));
        assert!(rt.state.drag.is_some(), "{reason:?}");
        rx.try_iter().for_each(drop);
        match reason {
            None => {}
            Some("cleared") => rt.update(|s, _| s.drag = None),
            Some("pointer") => rt.cancel_pointer(),
            Some("session switch") => rt.update(|s, tx| {
                let mut model = s.hosts[0].model.clone();
                model.selected = Some("second".into());
                *s.hosts[0].connection.model.lock().unwrap() = model;
                s.sync(0, tx);
            }),
            Some(_) => unreachable!(),
        }
        frame(&mut rt);
        let to = (from.0 + 80., from.1 + 80.);
        motion(&mut rt, to);
        if reason.is_some() {
            assert!(rt.state.drag.is_none(), "{reason:?} re-armed on motion");
        }
        up(&mut rt, to);
        assert!(rt.state.drag.is_none(), "{reason:?}");
        let sent = pane_resizes(&rx);
        if reason.is_some() {
            assert!(sent.is_empty(), "{reason:?} committed {sent:?}");
        } else {
            assert_eq!(sent.len(), 1, "an uncancelled drag resizes once");
            let ratio = sent[0]["ratio"].as_f64().unwrap();
            assert!(ratio.is_finite() && (0.1..=0.9).contains(&ratio), "{ratio}");
        }
    }
}

#[test]
fn saved_downloads_offer_drag_out_at_gesture_start_without_capturing_the_folder_button() {
    let folder = Folder::new("download-drag");
    let path = folder.join("saved.txt");
    let (mut s, _rx) = workspace_for_drag(false, false);
    let host = s.hosts[0].id;
    for (id, state) in [
        (
            1,
            State::Saved {
                path: path.clone(),
                bytes: 5,
                short_of: None,
            },
        ),
        (
            2,
            State::Receiving {
                received: 2,
                hint: 5,
            },
        ),
        (3, State::Failed(Failure::NoAnswer)),
        (4, State::Cancelled),
    ] {
        let mut transfer = Transfer::new(
            id,
            "s".into(),
            "block:b".into(),
            format!("test-{id}.txt"),
            folder.path().to_owned(),
            EPOCH,
        );
        transfer.state = state;
        s.hosts[0].model.downloads.push(transfer);
    }
    s.open_panel(PanelKind::Downloads, "Downloads", &[]);
    let mut rt = runtime(s);
    settle(&mut rt);
    assert!(element(&rt, "download:1").drag_out);
    for id in [2, 3, 4] {
        assert!(!element(&rt, &format!("download:{id}")).drag_out);
    }
    let p = at(&rt, "download-name:1", 0.2, 0.5);
    let to = (p.0 + 30., p.1);
    let starts = |rt: &Runtime<Workspace>| {
        rt.events
            .iter()
            .filter(|e| e.starts_with("drag-out "))
            .count()
    };
    down(&mut rt, p);
    motion(&mut rt, to);
    up(&mut rt, to);
    assert_eq!(
        starts(&rt),
        0,
        "a missing path is checked only when pressed and dragged"
    );
    std::fs::write(&path, "saved").unwrap();
    down(&mut rt, p);
    motion(&mut rt, to);
    assert_eq!(starts(&rt), 1, "the same mounted row now offers the file");
    assert_eq!(rt.state.downloads.drag_starts, [(host, 1)]);
    assert!(
        rt.state.downloads.dragging.is_none(),
        "headless Rune ends the OS drag as cancelled"
    );
    up(&mut rt, to);
    rt.update(|s, _| s.downloads.dragging = Some((host, 1)));
    settle(&mut rt);
    assert!((element(&rt, "download:1").opacity - 0.55).abs() < 0.001);
    rt.update(|s, _| s.downloads.dragging = None);
    settle(&mut rt);
    click(&mut rt, "download-show:1");
    assert_eq!(rt.state.downloads.shown, [path]);
    assert_eq!(starts(&rt), 1);
}

#[test]
fn leaving_downloads_mid_drag_clears_the_source_before_reopening() {
    let dir = Folder::new("download-drag-close");
    let (mut s, _rx) = workspace_for_drag(false, false);
    let host = s.hosts[0].id;
    let mut transfer = Transfer::new(
        1,
        "s".into(),
        "block:b".into(),
        "saved.txt".into(),
        dir.path().to_owned(),
        EPOCH,
    );
    transfer.state = State::Saved {
        path: dir.join("saved.txt"),
        bytes: 5,
        short_of: None,
    };
    s.hosts[0].model.downloads.push(transfer);
    s.open_panel(PanelKind::Downloads, "Downloads", &[]);
    let mut rt = runtime(s);
    let leave: [fn(&mut Workspace, &mut rune::Tx); 4] = [
        Workspace::close_panel,
        Workspace::cancel_panel,
        |s, _| s.cancel_panel_quiet(),
        |s, _| s.picker(false),
    ];
    for leave in leave {
        // Stand in for an OS drag whose end callback won't reach the unmounted row.
        rt.update(|s, _| s.downloads.dragging = Some((host, 1)));
        settle(&mut rt);
        assert!((element(&rt, "download:1").opacity - 0.55).abs() < 0.001);
        rt.update(leave);
        assert!(rt.state.downloads.dragging.is_none());
        rt.update(|s, _| s.open_panel(PanelKind::Downloads, "Downloads", &[]));
        settle(&mut rt);
        assert!((element(&rt, "download:1").opacity - 1.).abs() < 0.001);
    }
}

/// Run by itself with REX_TEST_SNAP_DIR to check the cues in the rendered app at 640 pt.
#[test]
fn drag_cues_draw() {
    let Some(mut camera) = super::pane_verb_tests::Camera::new() else {
        return;
    };
    let (mut s, _rx) = workspace_for_drag(false, false);
    let (sender, _keys) = flume::unbounded();
    let _left = framed_terminal(&mut s, "block:b", &sender, b"$ cargo test\r\nrunning tests");
    let _right = framed_terminal(&mut s, "block:c", &sender, b"$ tail -f server.log");
    let mut rt = crate::app::fonts::test_runtime(s, view, (640., 480.), Env::new(true, 2.));
    settle(&mut rt);
    let from = visible_center(&rt, "tab:split");
    let to = at(&rt, "tab:single", 0.25, 0.5);
    down(&mut rt, from);
    motion(&mut rt, to);
    settle(&mut rt);
    assert!(has(&rt, "drag-insertion"));
    camera.snap(&mut rt, "drag-toolbar-640");
    rt.cancel_pointer();
    frame(&mut rt);

    let from = at(&rt, "pane-header:block:b", 0.14, 0.5);
    let to = at(&rt, "pane:block:c", 0.5, 0.5);
    down(&mut rt, from);
    motion(&mut rt, to);
    settle(&mut rt);
    assert!(has(&rt, "pane-drop-target:block:c"));
    camera.snap(&mut rt, "drag-pane-640");
    rt.cancel_pointer();
    rt.update(|s, _| s.sidebar.set_open(true));
    settle(&mut rt);

    let from = at(&rt, "tab:single", 0.25, 0.5);
    let to = at(&rt, "session:0:second", 0.5, 0.5);
    down(&mut rt, from);
    motion(&mut rt, to);
    settle(&mut rt);
    assert!(has(&rt, "session-target:0:second"));
    camera.snap(&mut rt, "drag-transfer-640");
    rt.cancel_pointer();
    rt.update(|s, _| s.sidebar.set_open(false));
    open_switcher(&mut rt);
    let from = at(&rt, &switcher_row(&rt, 0, "third"), 0.4, 0.5);
    let to = at(&rt, &switcher_row(&rt, 0, "s"), 0.4, 0.22);
    down(&mut rt, from);
    motion(&mut rt, to);
    settle(&mut rt);
    assert!(has(&rt, "drag-insertion"));
    camera.snap(&mut rt, "drag-switcher-640");
    let between = at(&rt, &switcher_row(&rt, 0, "second"), 0.4, 0.22);
    motion(&mut rt, between);
    settle(&mut rt);
    assert!(has(&rt, "drag-insertion"));
    camera.snap(&mut rt, "drag-switcher-between-640");
}

mod canvas {
    //! Sessions and tabs carried onto the canvas into a named workspace, with real Rune
    //! pointer motion over the pane area and its slots.
    use super::{down, element, motion, settle, up, visible_center};
    use crate::app::{
        drag::{Cue, DropTarget},
        tests::{
            Workspace, has, press, runtime_at,
            workspaces_tests::{add_session, two_hosts},
        },
    };
    use rex_rune::{
        connection::HostCommand,
        slots::{Direction, SlotId},
    };
    use rune::{Key, Runtime, Tx};

    const SIZE: (f32, f32) = (1024., 700.);

    fn target(rt: &Runtime<Workspace>) -> Option<DropTarget> {
        match &rt.state.rearrange.cue {
            Some(Cue::Canvas { target, .. }) => Some(*target),
            _ => None,
        }
    }

    fn label(rt: &Runtime<Workspace>) -> Option<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.path.contains("workspace-drop-label"))
            .find_map(|e| e.text)
    }

    /// A point in `key`'s drawn rect, as fractions of it.
    fn inside(rt: &Runtime<Workspace>, key: &str, x: f32, y: f32) -> (f32, f32) {
        let [left, top, w, h] = element(rt, key).rect;
        (left + w * x, top + h * y)
    }

    /// Pressed on `key`'s row and carried past the slop, still over it.
    fn lift(rt: &mut Runtime<Workspace>, key: &str) {
        let from = visible_center(rt, key);
        down(rt, from);
        motion(rt, (from.0 + 6., from.1));
    }

    /// Nothing that changes a server: no layout drop, focus move or close.
    fn quiet(rx: &[flume::Receiver<HostCommand>; 2]) -> bool {
        rx.iter().flat_map(|rx| rx.try_iter()).all(|cmd| {
            !matches!(
                cmd,
                HostCommand::LayoutDrop { .. }
                    | HostCommand::Navigate { .. }
                    | HostCommand::Close { .. }
            )
        })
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

    #[test]
    fn a_sidebar_session_on_a_canvas_edge_opens_a_new_workspace_at_any_zoom() {
        for (zoom, size) in [(1., SIZE), (0.7, SIZE), (1.5, (1440., 900.))] {
            let (mut ws, rx) = two_hosts(size);
            ws.settings.ui_scale = zoom;
            let mut rt = runtime_at(ws, size);
            settle(&mut rt);
            let scale = rt.state.ui_scale();
            assert!((scale - zoom).abs() < 1e-3, "zoom {zoom}");
            let canvas = element(&rt, "panes").rect;
            let right = (
                canvas[0] + canvas[2] - 20. * scale,
                canvas[1] + canvas[3] / 2.,
            );
            let middle = (canvas[0] + canvas[2] / 2., canvas[1] + canvas[3] / 2.);
            lift(&mut rt, "session:1:s1");
            assert_eq!(target(&rt), None, "over its own list");
            motion(&mut rt, right);
            assert_eq!(
                target(&rt),
                Some(DropTarget::NewWorkspace(Direction::Right)),
                "zoom {zoom}"
            );
            assert!(has(&rt, "workspace-drop-zone"));
            assert_eq!(label(&rt).as_deref(), Some("New workspace, split right"));
            let zone = element(&rt, "workspace-drop-zone").rect;
            assert!(
                (zone[0] - (canvas[0] + canvas[2] / 2.)).abs() < 1.5
                    && (zone[2] - canvas[2] / 2.).abs() < 1.5,
                "zoom {zoom}: {zone:?} in {canvas:?}"
            );
            // The middle of one server's view is not a drop.
            motion(&mut rt, middle);
            assert_eq!(target(&rt), None);
            assert!(!has(&rt, "workspace-drop-zone"));
            motion(&mut rt, right);
            up(&mut rt, right);
            assert!(rt.state.slots.in_workspace(), "zoom {zoom}");
            assert_eq!(
                slot_sessions(&rt.state),
                [(0, Some("s0".into())), (1, Some("s1".into()))]
            );
            assert_eq!(rt.state.active, 1);
            assert!(rt.state.rearrange.gesture.is_none());
            assert!(quiet(&rx), "zoom {zoom}");
        }
    }

    #[test]
    fn the_session_on_screen_and_the_dead_strips_drop_nothing() {
        let (ws, rx) = two_hosts(SIZE);
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        let canvas = element(&rt, "panes").rect;
        let edge = (canvas[0] + canvas[2] - 20., canvas[1] + canvas[3] / 2.);
        lift(&mut rt, "session:0:s0");
        motion(&mut rt, edge);
        assert_eq!(target(&rt), None, "it is already on screen");
        up(&mut rt, edge);
        assert!(!rt.state.slots.in_workspace());

        lift(&mut rt, "session:1:s1");
        for p in [
            (canvas[0] + 10., canvas[1] + canvas[3] / 2.),
            (canvas[0] + canvas[2] / 2., canvas[1] + 10.),
        ] {
            motion(&mut rt, p);
            assert_eq!(target(&rt), None, "{p:?} is in a dead strip");
        }
        up(&mut rt, (canvas[0] + 10., canvas[1] + canvas[3] / 2.));
        assert!(!rt.state.slots.in_workspace());
        assert!(quiet(&rx));
    }

    #[test]
    fn sidebar_reordering_still_wins_over_the_canvas() {
        let (mut ws, rx) = two_hosts(SIZE);
        add_session(&mut ws, 0, "s0b");
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        let from = visible_center(&rt, "session:0:s0b");
        let above = inside(&rt, "session:0:s0", 0.5, 0.2);
        down(&mut rt, from);
        motion(&mut rt, above);
        assert!(has(&rt, "drag-insertion"));
        assert_eq!(target(&rt), None);
        up(&mut rt, above);
        let moved: Vec<_> = rx[0]
            .try_iter()
            .filter(|cmd| matches!(cmd, HostCommand::LayoutDrop { .. }))
            .collect();
        assert_eq!(moved.len(), 1, "the reorder went to Rex");
        assert!(!rt.state.slots.in_workspace());
    }

    #[test]
    fn drops_in_a_workspace_fill_split_replace_or_focus() {
        let (mut ws, rx) = two_hosts(SIZE);
        add_session(&mut ws, 0, "s0b");
        ws.new_workspace(&mut Tx::default());
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        assert!(has(&rt, "workspace-empty"));

        // Anywhere on the empty canvas fills it.
        lift(&mut rt, "session:1:s1");
        let canvas = element(&rt, "panes").rect;
        let middle = (canvas[0] + canvas[2] / 2., canvas[1] + canvas[3] / 2.);
        motion(&mut rt, middle);
        assert_eq!(target(&rt), Some(DropTarget::Fill(SlotId(0))));
        assert_eq!(label(&rt).as_deref(), Some("Add to workspace"));
        up(&mut rt, middle);
        settle(&mut rt);
        assert_eq!(slot_sessions(&rt.state), [(1, Some("s1".into()))]);
        assert_eq!(rt.state.settings.workspaces[0].slot_count(), 1, "stored");

        // The one it shows: that slot.
        lift(&mut rt, "session:1:s1");
        let p = inside(&rt, "slot:0", 0.5, 0.5);
        motion(&mut rt, p);
        assert_eq!(target(&rt), Some(DropTarget::Focus(SlotId(0))));
        assert_eq!(label(&rt).as_deref(), Some("Already in this workspace"));
        press(&mut rt, Key::Escape);
        assert!(rt.state.rearrange.gesture.is_none() && !has(&rt, "workspace-drop-zone"));
        let p = inside(&rt, "slot:0", 0.5, 0.5);
        up(&mut rt, p);

        // Another: its left edge splits, its middle replaces.
        lift(&mut rt, "session:0:s0");
        let left = inside(&rt, "slot:0", 0.08, 0.5);
        motion(&mut rt, left);
        assert_eq!(
            target(&rt),
            Some(DropTarget::Split(SlotId(0), Direction::Left))
        );
        assert_eq!(label(&rt).as_deref(), Some("Split left"));
        let p = inside(&rt, "slot:0", 0.5, 0.5);
        motion(&mut rt, p);
        assert_eq!(target(&rt), Some(DropTarget::Replace(SlotId(0))));
        motion(&mut rt, left);
        up(&mut rt, left);
        settle(&mut rt);
        assert_eq!(
            slot_sessions(&rt.state),
            [(0, Some("s0".into())), (1, Some("s1".into()))]
        );
        assert_eq!(rt.state.settings.workspaces[0].slot_count(), 2);

        // A gap between slots drops nothing; a middle replaces.
        let a = element(&rt, "slot:1").rect;
        let b = element(&rt, "slot:0").rect;
        let gap = ((a[0] + a[2] + b[0]) / 2., a[1] + a[3] / 2.);
        lift(&mut rt, "session:0:s0b");
        motion(&mut rt, gap);
        assert_eq!(target(&rt), None);
        let middle = inside(&rt, "slot:0", 0.5, 0.5);
        motion(&mut rt, middle);
        assert_eq!(label(&rt).as_deref(), Some("Replace"));
        up(&mut rt, middle);
        assert_eq!(
            slot_sessions(&rt.state),
            [(0, Some("s0".into())), (0, Some("s0b".into()))]
        );
        assert!(quiet(&rx));
    }

    #[test]
    fn a_gap_between_slots_drops_nothing_even_for_a_tab_another_slot_shows() {
        let (mut ws, rx) = two_hosts(SIZE);
        ws.open_in_split(
            crate::app::navigation::Visit {
                host: ws.hosts[1].id,
                session: "s1".into(),
                window: None,
            },
            rex_rune::slots::SplitAxis::Horizontal,
            &mut Tx::default(),
        );
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        assert_eq!(rt.state.slots.focused, SlotId(1));
        let a = element(&rt, "slot:0").rect;
        let b = element(&rt, "slot:1").rect;
        let gap = ((a[0] + a[2] + b[0]) / 2., a[1] + a[3] / 2.);
        // Host 0's session is in the unfocused slot 0.
        lift(&mut rt, "session:0:s0");
        motion(&mut rt, gap);
        assert_eq!(target(&rt), None);
        assert!(!has(&rt, "workspace-drop-zone"));
        up(&mut rt, gap);
        assert_eq!(rt.state.slots.focused, SlotId(1));
        assert_eq!(rt.state.active, 1);
        assert!(quiet(&rx));
    }

    #[test]
    fn a_toolbar_floating_over_the_canvas_is_no_drop_zone() {
        use rex_rune::settings::interface::ToolbarBehavior;
        let (mut ws, rx) = two_hosts(SIZE);
        ws.settings.interface.toolbar = ToolbarBehavior::OnHover;
        ws.toolbar_reveal.pinned = true;
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        assert!(has(&rt, "toolbar"), "the toolbar floats");
        let canvas = element(&rt, "panes").rect;
        let bar = crate::app::toolbar_reveal::shown_height(&rt.state);
        assert!(
            canvas[1] < bar,
            "the canvas starts under the toolbar: {canvas:?}"
        );
        let x = canvas[0] + canvas[2] - 20.;
        lift(&mut rt, "session:1:s1");
        for y in [bar / 2., bar + 4., bar + 20.] {
            motion(&mut rt, (x, y));
            assert_eq!(target(&rt), None, "y {y}");
        }
        let below = (x, canvas[1] + canvas[3] / 2.);
        motion(&mut rt, below);
        assert_eq!(
            target(&rt),
            Some(DropTarget::NewWorkspace(Direction::Right))
        );
        press(&mut rt, Key::Escape);
        up(&mut rt, below);
        assert!(!rt.state.slots.in_workspace());
        assert!(quiet(&rx));
    }

    #[test]
    fn a_host_wake_cancels_a_carried_session() {
        let (ws, rx) = two_hosts(SIZE);
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        let canvas = element(&rt, "panes").rect;
        let edge = (canvas[0] + canvas[2] - 20., canvas[1] + canvas[3] / 2.);
        lift(&mut rt, "session:1:s1");
        motion(&mut rt, edge);
        assert!(target(&rt).is_some());
        rt.update(|s, tx| {
            let mut model = s.hosts[1].model.clone();
            model.connected = false;
            *s.hosts[1].connection.model.lock().unwrap() = model;
            s.sync(1, tx);
        });
        settle(&mut rt);
        assert!(rt.state.rearrange.gesture.is_none());
        assert!(!has(&rt, "workspace-drop-zone"));
        up(&mut rt, edge);
        assert!(!rt.state.slots.in_workspace());
        assert!(quiet(&rx));
    }

    #[test]
    fn an_overflowing_slot_without_paging_buttons_pans_under_a_finger() {
        use crate::app::tests::workspaces_tests::view_of;
        let (mut ws, rx) = two_hosts((640., 480.));
        ws.hosts[0]
            .model
            .views
            .insert("s0".into(), view_of(&["w", "second", "third"], 0));
        let mut rt = runtime_at(ws, (640., 480.));
        rt.update(|s, tx| {
            s.split_workspace(rex_rune::slots::SplitAxis::Horizontal, tx);
            s.slots.tree.set_ratio(1, 0.15);
            s.place_slots();
        });
        settle(&mut rt);
        let rail = element(&rt, "slot-tabs:0").rect;
        assert!(rail[2] < 72. && !has(&rt, "slot-next-tabs:0"), "{rail:?}");
        let from = visible_center(&rt, "slot-tab:0:w");
        super::swipe(&mut rt, from, (from.0 - 78., from.1));
        let start = element(&rt, "slot-names:0").rect[0];
        assert!(start < rail[0] - 30., "content at {start}, rail {rail:?}");
        assert!(quiet(&rx));
        assert_eq!(rt.state.slots.focused, SlotId(1));
    }

    #[test]
    fn the_top_of_a_minimum_height_slot_body_splits_upward() {
        use rex_rune::slots::SplitAxis;
        let (mut ws, rx) = two_hosts((640., 480.));
        let mut tx = Tx::default();
        ws.split_workspace(SplitAxis::Vertical, &mut tx);
        ws.slots.tree.set_ratio(1, 0.85);
        add_session(&mut ws, 0, "third");
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        let [x, y, w, h] = element(&rt, "slot:1").rect;
        assert!((96.0..=100.).contains(&h), "height {h}");
        let header = element(&rt, "slot-header:1").rect;
        let dest = (x + w * 0.5, header[1] + header[3] + 3.);
        lift(&mut rt, "session:0:third");
        motion(&mut rt, dest);
        assert_eq!(
            target(&rt),
            Some(DropTarget::Split(SlotId(1), Direction::Up))
        );
        assert_eq!(element(&rt, "workspace-drop-zone").rect, [x, y, w, h / 2.]);
        up(&mut rt, dest);
        assert!(element(&rt, "slot:2").rect[1] < element(&rt, "slot:1").rect[1]);
        assert!(quiet(&rx));
    }

    #[test]
    fn pinned_toolbar_leaves_split_and_replace_in_the_short_top_slot() {
        use rex_rune::settings::{PaneDensity, interface::ToolbarBehavior};
        for density in [PaneDensity::Comfortable, PaneDensity::Compact] {
            let (mut ws, rx) = two_hosts((640., 480.));
            ws.settings.pane_density = density;
            ws.settings.interface.toolbar = ToolbarBehavior::OnHover;
            ws.toolbar_reveal.pinned = true;
            ws.split_workspace(rex_rune::slots::SplitAxis::Vertical, &mut Tx::default());
            ws.slots.tree.set_ratio(1, 0.15);
            add_session(&mut ws, 0, "third");
            let mut rt = runtime_at(ws, (640., 480.));
            settle(&mut rt);
            let [x, y, w, h] = element(&rt, "slot:0").rect;
            assert_eq!(h, 96.);
            let centre = x + w / 2.;
            let start = element(&rt, "toolbar").rect[3] + 24.;
            lift(&mut rt, "session:0:third");
            motion(&mut rt, (centre, start - 1.));
            assert_eq!(target(&rt), None);
            motion(&mut rt, (centre, (start + y + h) / 2.));
            assert_eq!(target(&rt), Some(DropTarget::Replace(SlotId(0))));
            let dest = (centre, start + 2.);
            motion(&mut rt, dest);
            assert_eq!(
                target(&rt),
                Some(DropTarget::Split(SlotId(0), Direction::Up))
            );
            up(&mut rt, dest);
            assert!(element(&rt, "slot:2").rect[1] < element(&rt, "slot:0").rect[1]);
            assert!(quiet(&rx));
        }
    }

    #[test]
    fn a_switcher_drop_above_a_slot_header_reorders_the_switcher() {
        use super::{open_switcher, switcher_row};
        let (mut ws, rx) = two_hosts(SIZE);
        ws.sidebar.set_open(false);
        // Put the target far enough down for the top slot's minimum height.
        for id in ["second", "third", "fourth", "fifth"] {
            add_session(&mut ws, 0, id);
        }
        ws.split_workspace(rex_rune::slots::SplitAxis::Vertical, &mut Tx::default());
        let mut rt = runtime_at(ws, SIZE);
        open_switcher(&mut rt);
        let third = switcher_row(&rt, 0, "third");
        let fifth = switcher_row(&rt, 0, "fifth");
        let dest = inside(&rt, &third, 0.5, 0.22);
        let top = element(&rt, "slot:0").rect;
        let bottom = element(&rt, "slot:1").rect;
        let ratio = (dest.1 - top[1] - 14.) / (bottom[1] + bottom[3] - top[1]);
        rt.update(|s, _| {
            s.slots.tree.set_ratio(1, ratio);
            s.place_slots();
        });
        settle(&mut rt);
        let [x, y, w, h] = element(&rt, "slot-header:1").rect;
        assert!(
            (x..x + w).contains(&dest.0) && (y..y + h).contains(&dest.1),
            "{dest:?} vs {y}"
        );
        lift(&mut rt, &fifth);
        motion(&mut rt, dest);
        assert!(has(&rt, "drag-insertion"));
        up(&mut rt, dest);
        assert!(
            rx[0]
                .try_iter()
                .any(|c| matches!(c, HostCommand::LayoutDrop { .. }))
        );
    }

    #[test]
    fn floating_status_consumes_presses_over_a_tab() {
        use crate::app::tests::key_mode_tests::{ctrl, with_modes};
        use rex_rune::settings::interface::ToolbarBehavior;
        use rune::{PhysicalKeyCode as Code, PointerButton};
        for mode in [false, true] {
            let (mut ws, rx) = two_hosts((640., 480.));
            ws.settings.interface.toolbar = ToolbarBehavior::Hidden;
            ws.sidebar.set_open(false);
            ws.split_workspace(rex_rune::slots::SplitAxis::Horizontal, &mut Tx::default());
            ws.slots.tree.set_ratio(1, 0.1);
            with_modes(&mut ws, false);
            // The new slot has the keyboard, but the chip covers the first.
            ws.hosts[1].model.keymap = ws.hosts[0].model.keymap.clone();
            let mut rt = runtime_at(ws, (640., 480.));
            if mode {
                ctrl(&mut rt, Code::KeyL, 'l');
            } else {
                ctrl(&mut rt, Code::KeyB, 'b');
            }
            settle(&mut rt);
            let chip = if mode {
                "mode-chip"
            } else {
                "pending-sequence"
            };
            let [x, y, w, h] = element(&rt, chip).rect;
            let (a, b) = visible_center(&rt, "slot-tab:0:w");
            assert!((x..x + w).contains(&a) && (y..y + h).contains(&b));
            for button in [
                PointerButton::Middle,
                PointerButton::Secondary,
                PointerButton::Primary,
            ] {
                rt.button_down(a, b, button);
                rt.button_up(a, b, button);
                settle(&mut rt);
                assert!(rt.state.panel.is_none(), "{chip} {button:?}");
                assert_eq!(rt.state.slots.focused, SlotId(1));
                assert!(quiet(&rx));
            }
        }
    }

    #[test]
    fn a_floating_download_chip_blocks_reorder_only_inside_its_measured_bounds() {
        use crate::app::tests::{key_mode_tests::with_download, workspaces_tests::view_of};
        use rex_rune::settings::interface::ToolbarBehavior;
        let (mut ws, rx) = two_hosts((1440., 800.));
        ws.settings.interface.toolbar = ToolbarBehavior::Hidden;
        ws.sidebar.set_open(false);
        ws.settings.hosts[0].label = "h".into();
        ws.hosts[0].model.sessions[0].label = "s".into();
        ws.hosts[0]
            .model
            .views
            .insert("s0".into(), view_of(&["w", "second", "last"], 0));
        ws.new_workspace_from_view(&mut Tx::default());
        with_download(&mut ws);
        ws.hosts[0].model.downloads[0].name = Some("a-long-downloading-file-name.iso".into());
        let mut rt = runtime_at(ws, (1440., 800.));
        settle(&mut rt);
        let [x, y, w, h] = element(&rt, "download-chip").rect;
        let dest = inside(&rt, "slot-tab:0:w", 0.1, 0.5);
        assert!(
            dest.0 >= x && dest.0 < x + w && dest.1 >= y && dest.1 < y + h,
            "{dest:?} under chip {:?}",
            [x, y, w, h]
        );
        lift(&mut rt, "slot-tab:0:last");
        motion(&mut rt, dest);
        assert!(rt.state.rearrange.cue.is_none());
        up(&mut rt, dest);
        assert!(quiet(&rx));
        rt.update(|s, _| s.hosts[0].model.downloads.clear());
        settle(&mut rt);
        lift(&mut rt, "slot-tab:0:last");
        motion(&mut rt, dest);
        assert!(matches!(rt.state.rearrange.cue, Some(Cue::Insert { .. })));
        press(&mut rt, Key::Escape);
        up(&mut rt, dest);
        assert!(quiet(&rx));
    }

    #[test]
    fn floating_toolbar_covers_the_underlying_slot_insertion_target() {
        use crate::app::tests::workspaces_tests::view_of;
        use rex_rune::settings::interface::ToolbarBehavior;
        let (mut ws, rx) = two_hosts((1440., 800.));
        ws.settings.interface.toolbar = ToolbarBehavior::OnHover;
        ws.hosts[0]
            .model
            .views
            .insert("s0".into(), view_of(&["w", "second"], 0));
        let mut rt = runtime_at(ws, (1440., 800.));
        rt.update(|s, tx| s.split_workspace(rex_rune::slots::SplitAxis::Horizontal, tx));
        settle(&mut rt);
        let dest = inside(&rt, "slot-tab:0:second", 0.85, 0.5);
        lift(&mut rt, "slot-tab:0:w");
        motion(&mut rt, dest);
        assert!(matches!(rt.state.rearrange.cue, Some(Cue::Insert { .. })));
        rt.update(|s, _| s.toolbar_reveal.pinned = true);
        settle(&mut rt);
        assert!(dest.1 < element(&rt, "toolbar").rect[3]);
        motion(&mut rt, (dest.0 + 1., dest.1));
        assert!(rt.state.rearrange.cue.is_none());
        up(&mut rt, dest);
        assert!(quiet(&rx));
    }

    #[test]
    fn slot_tabs_distinguish_reorder_transfer_headers_and_canvas() {
        use super::commands;
        use crate::app::tests::workspaces_tests::view_of;
        use rex_rune::slots::SplitAxis;
        use serde_json::json;

        let (mut ws, rx) = two_hosts((1440., 800.));
        ws.hosts[0]
            .model
            .views
            .insert("s0".into(), view_of(&["w", "second"], 0));
        for host in 0..2 {
            add_session(&mut ws, host, "other");
        }
        let mut rt = runtime_at(ws, (1440., 800.));
        rt.update(|s, tx| s.split_workspace(SplitAxis::Horizontal, tx));
        settle(&mut rt);
        for r in &rx {
            r.try_iter().count();
        }
        // Both hosts have a "w". A release over either header is never a canvas drop.
        for key in ["slot-tab:0:w", "slot-tab:1:w", "session:1:other"] {
            let dest = visible_center(&rt, key);
            lift(&mut rt, "slot-tab:0:w");
            motion(&mut rt, dest);
            assert!(rt.state.rearrange.cue.is_none(), "{key}");
            up(&mut rt, dest);
            assert!(quiet(&rx));
            assert_eq!(rt.state.slots.focused, SlotId(1));
        }
        let dest = inside(&rt, "slot-tab:0:second", 0.85, 0.5);
        lift(&mut rt, "slot-tab:0:w");
        motion(&mut rt, dest);
        assert!(matches!(rt.state.rearrange.cue, Some(Cue::Insert { .. })));
        assert_eq!(element(&rt, "drag-insertion").rect[2], 2.);
        up(&mut rt, dest);
        assert_eq!(
            commands(&rx[0]),
            [(
                7,
                "session.move_window",
                json!({"session_id":"s0","window_id":"w"})
            )]
        );

        let dest = visible_center(&rt, "session:0:other");
        lift(&mut rt, "slot-tab:0:w");
        motion(&mut rt, dest);
        assert!(has(&rt, "session-target:0:other"));
        up(&mut rt, dest);
        assert_eq!(
            commands(&rx[0]),
            [(
                7,
                "session.transfer_window",
                json!({"session_id":"s0","window_id":"w","to_session_id":"other"})
            )]
        );
        assert_eq!(rt.state.slots.focused, SlotId(1));

        let dest = inside(&rt, "slot:1", 0.5, 0.5);
        lift(&mut rt, "slot-tab:0:second");
        motion(&mut rt, dest);
        assert!(target(&rt).is_some());
        press(&mut rt, Key::Escape);
        up(&mut rt, dest);
        assert_eq!(rt.state.active, 1);
        assert!(quiet(&rx));
        lift(&mut rt, "slot-tab:0:second");
        motion(&mut rt, dest);
        up(&mut rt, dest);
        assert_eq!(rt.state.active, 0);
        assert_eq!(
            rt.state.slots.get(SlotId(1)).unwrap().window.as_deref(),
            Some("second")
        );
        for slot in 0..2 {
            for window in ["w", "second"] {
                assert!(has(&rt, &format!("slot-tab:{slot}:{window}")));
            }
        }
        assert!(quiet(&rx));
        std::fs::remove_file(&rt.state.settings_path).ok();
    }

    #[test]
    fn toolbar_and_sidebar_tabs_carry_onto_the_canvas_too() {
        let (mut ws, rx) = two_hosts(SIZE);
        ws.hosts[0].model.views.insert(
            "s0".into(),
            crate::app::tests::workspaces_tests::view_of(&["w", "second"], 0),
        );
        let mut rt = runtime_at(ws, SIZE);
        settle(&mut rt);
        let canvas = element(&rt, "panes").rect;
        let below = (canvas[0] + canvas[2] / 2., canvas[1] + canvas[3] - 20.);
        lift(&mut rt, "tab:second");
        motion(&mut rt, below);
        assert_eq!(target(&rt), Some(DropTarget::NewWorkspace(Direction::Down)));
        up(&mut rt, below);
        assert!(rt.state.slots.in_workspace());
        let windows: Vec<_> = rt
            .state
            .slots
            .tree
            .leaves()
            .into_iter()
            .map(|id| rt.state.slots.get(id).unwrap().window.clone())
            .collect();
        assert_eq!(windows, [Some("w".into()), Some("second".into())]);

        // Sidebar tabs, with vertical tabs on.
        rt.update(|s, tx| {
            s.leave_workspace(tx);
            s.set_vertical_tabs(true);
        });
        settle(&mut rt);
        lift(&mut rt, "sidebar-tab:1:s1:w");
        motion(&mut rt, below);
        assert_eq!(target(&rt), Some(DropTarget::NewWorkspace(Direction::Down)));
        press(&mut rt, Key::Escape);
        assert!(rt.state.rearrange.gesture.is_none());
        assert!(quiet(&rx));
    }
}
