//! Activity is an index, not a read receipt or a subscription.
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::{
    actions,
    activity_list::{self, ACTION, COVERAGE},
    notify::NoteTarget,
};
use rex_rune::connection::activity::{BlockedKind, ProgramState, StatusRecord};
use rex_rune::settings::{ActivityView, TabPosition};
use serde_json::{Value, json};

pub(super) fn fixture() -> (Workspace, Vec<flume::Receiver<HostCommand>>) {
    let mut ws = workspace_hosts(2);
    ws.window_focused = true;
    ws.settings.notifications.system_notifications = false;
    let receivers = (0..2).map(|h| capture_host(&mut ws, h)).collect();
    for h in 0..2 {
        let m = &mut ws.hosts[h].model;
        m.connected = true;
        m.activity_reading = true;
        m.sessions = vec![session("s"), session("other"), session("unknown")];
        m.selected = Some("s".into());
        for (sid, ids) in [
            ("s", vec!["front", "blocked", "error", "done", "idle"]),
            ("other", vec!["build"]),
        ] {
            m.views.insert(
                sid.into(),
                serde_json::from_value(json!({
                    "session_id":sid, "revision":1, "active_window_id":ids[0],
                    "windows":ids.iter().map(|id| json!({"window_id":id, "label":id,
                        "focused_block_id":id, "layers":[{"kind":"tiled", "layout":{"block_id":id},
                        "blocks":[{"block_id":id}]}]})).collect::<Vec<_>>()
                }))
                .unwrap(),
            );
        }
        for (id, state) in [
            ("front", ProgramState::Working),
            ("blocked", ProgramState::Blocked),
            ("error", ProgramState::Error),
            ("done", ProgramState::Done),
            ("idle", ProgramState::Idle),
            ("build", ProgramState::Working),
        ] {
            m.activity.insert(
                id.into(),
                [(
                    String::new(),
                    StatusRecord {
                        state,
                        kind: (state == ProgramState::Blocked).then_some(BlockedKind::Permission),
                        app: Some("cargo".into()),
                        live: true,
                        ..Default::default()
                    },
                )]
                .into(),
            );
        }
        ws.unseen_done.insert((ws.hosts[h].id, "done".into()));
        ws.unseen_bells.insert((ws.hosts[h].id, "done".into()));
    }
    (ws, receivers)
}
#[test]
fn polled_activity_and_finder_reveal_the_whole_row_above_the_fade() {
    for size in [(640., 480.), (1280., 800.)] {
        for view in [
            Some(ActivityView::Priority),
            Some(ActivityView::Session),
            None,
        ] {
            let (mut ws, _rx) = fixture();
            ws.chrome.palette = crate::app::theme::palette_of(
                &rex_rune::settings::ChromeTheme::from_id("catppuccin_latte"),
            );
            let model = &mut ws.hosts[0].model;
            let windows = &mut model.views.get_mut("other").unwrap().windows;
            let build = windows[0].clone();
            for i in 0..24 {
                let mut extra = build.clone();
                extra.window_id = Some(format!("build-{i}"));
                windows.push(extra);
            }
            if let Some(view) = view {
                ws.settings.activity_view = view;
                ws.show_activity();
            } else {
                ws.set_tab_position(TabPosition::ByState);
                ws.switch_or_find();
            }
            let mut rt = polled_runtime_at(ws, size);
            settle(&mut rt);
            // The finder initially follows the focused terminal.
            rt.update(|s, _| s.select_row(0));
            settle(&mut rt);
            let entries = rt.state.entries();
            assert!(entries.len() > 24);
            let panel = rt.state.panel.as_ref().unwrap();
            let key = |i: usize| panel.entry_key(i, entries[i].id.as_deref());
            let single = view == Some(ActivityView::Session);
            assert_eq!(entries[0].group_icon.is_some(), single);
            let first = super::tab_icon_tests::element(&rt, &key(0));
            assert_eq!(first.rect[3], if single { 36. } else { 44. });
            let prefix = format!("{}/", first.path);
            let word = |text: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| {
                        !e.exiting && e.path.starts_with(&prefix) && e.text.as_deref() == Some(text)
                    })
                    .unwrap_or_else(|| panic!("missing {text} on {view:?}"))
            };
            let state = word("Needs approval");
            assert!(
                (first.rect[0] + first.rect[2] - state.rect[0] - state.rect[2] - 9.).abs() < 1.,
                "a chevron column displaced the word in {view:?}"
            );
            let p = &rt.state.chrome.palette;
            assert_eq!(
                state.text_color,
                Some(crate::app::theme::rgb(p.warning_on_chip))
            );
            let place = &entries[0].activity.as_ref().unwrap().place;
            if !place.is_empty() {
                assert_eq!(
                    word(place).text_color,
                    Some(crate::app::theme::rgb(p.muted_on_selected))
                );
            }
            let list = rect(&rt, "results-scroll");
            let bottom = list[1] + list[3];
            let last = entries.len() - 1;
            let targets = [(last - 3, key(last - 3)), (last, key(last))];
            assert!(rect(&rt, &targets[0].1)[1] > bottom);
            for (i, key) in targets {
                rt.update(|s, _| s.select_row(i));
                settle(&mut rt);
                let row = rect(&rt, &key);
                assert!(
                    row[1] >= list[1] && row[1] + row[3] <= bottom - 11.9,
                    "{size:?} {view:?} {i}: {row:?} on {list:?}"
                );
            }
        }
    }
}

fn last_blocked_tab() -> (Runtime<Workspace>, Vec<flume::Receiver<HostCommand>>) {
    let (mut ws, rx) = fixture();
    ws.hosts[1].model.connected = false;
    ws.unseen_done.clear();
    ws.unseen_bells.clear();
    let model = &mut ws.hosts[0].model;
    model.activity.retain(|id, _| id == "blocked");
    let windows = &mut model.views.get_mut("s").unwrap().windows;
    let blocked = windows[1].clone();
    for i in 1..12 {
        let mut extra = blocked.clone();
        extra.window_id = Some(format!("blocked-{i}"));
        windows.push(extra);
    }
    ws.settings.activity_view = ActivityView::Session;
    ws.show_activity();
    let mut rt = polled_runtime_at(ws, (640., 480.));
    settle(&mut rt);
    assert_eq!(rt.state.entries().len(), 12);
    for _ in 1..12 {
        press(&mut rt, Key::Down);
    }
    settle(&mut rt);
    (rt, rx)
}

#[test]
fn polled_activity_reveals_the_same_last_tab_after_regrouping() {
    let (mut rt, _rx) = last_blocked_tab();
    let last = target(&rt.state, 0, "s", "blocked-11");
    let check = |rt: &Runtime<Workspace>, height| {
        assert_eq!(rt.state.activity_selection().as_ref(), Some(&last));
        let [_, top, _, h] = rect(rt, "results-scroll");
        let [_, y, _, row] = rect(rt, "entry:11");
        assert_eq!(row, height);
        assert!(
            y >= top && y + row <= top + h - 11.9,
            "{y} + {row} on {top} + {h}"
        );
    };
    check(&rt, 36.);
    press(&mut rt, Key::Tab);
    settle(&mut rt);
    check(&rt, 44.);
    std::fs::remove_file(&rt.state.settings_path).unwrap();
}

#[test]
fn regrouping_under_a_parked_pointer_keeps_the_keyboard_target_until_motion() {
    for click_after_move in [false, true] {
        let (mut rt, rx) = last_blocked_tab();
        let [left, top, w, h] = rect(&rt, "results-scroll");
        let (x, y) = (left + w / 2., top + h - 94.);
        rt.pointer_move(x, y);
        settle(&mut rt);
        let hovered = rt.state.panel.as_ref().unwrap().selected;
        assert!(hovered < 11);
        for _ in hovered..11 {
            press(&mut rt, Key::Down);
        }
        settle(&mut rt);
        let last = target(&rt.state, 0, "s", "blocked-11");
        assert_eq!(rt.state.activity_selection().as_ref(), Some(&last));
        press(&mut rt, Key::Tab);
        settle(&mut rt);
        assert_eq!(rt.state.activity_selection(), Some(last));
        let row = super::tab_icon_tests::element(&rt, "entry:11");
        let [_, top, _, h] = rect(&rt, "results-scroll");
        assert_eq!(row.rect[3], 44.);
        assert!(row.rect[1] >= top && row.rect[1] + 44. <= top + h - 11.9);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.rect == row.rect && e.border_color.is_some())
        );
        let [left, top, w, h] = rect(&rt, "entry:10");
        assert!(x >= left && x + 1. < left + w && y >= top && y < top + h);
        let expected = if click_after_move {
            rt.pointer_move(x + 1., y);
            settle(&mut rt);
            assert_eq!(
                rt.state.activity_selection(),
                Some(target(&rt.state, 0, "s", "blocked-10"))
            );
            rt.pointer_down(x + 1., y);
            rt.pointer_up(x + 1., y);
            "blocked-10"
        } else {
            press(&mut rt, Key::Enter);
            "blocked-11"
        };
        settle(&mut rt);
        let navigated: Vec<_> = rx[0]
            .try_iter()
            .filter_map(|cmd| match cmd {
                HostCommand::Navigate {
                    session, window, ..
                } => Some((session, window)),
                _ => None,
            })
            .collect();
        assert_eq!(navigated, [("s".into(), Some(expected.into()))]);
        assert!(
            !rx[1]
                .try_iter()
                .any(|c| matches!(c, HostCommand::Navigate { .. }))
        );
        std::fs::remove_file(&rt.state.settings_path).unwrap();
    }
}

#[test]
fn activity_ignores_held_motion_and_touch_panning_without_activating_rows() {
    use rune::TouchPhase::*;
    let (mut rt, rx) = last_blocked_tab();
    let [left, top, w, h] = rect(&rt, "results-scroll");
    let (x, y) = (left + w / 2., top + h - 30.);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y - 100.);
    settle(&mut rt);
    assert_eq!(
        rt.state.activity_selection(),
        Some(target(&rt.state, 0, "s", "blocked-11"))
    );
    // Rune sends a free move on mouse release. It must not trigger a press.
    rt.pointer_up(x, y - 100.);
    settle(&mut rt);
    let selected = rt.state.activity_selection().unwrap();
    let before = rect(&rt, "results")[1];
    rt.touch(1, Started, x, y - 150., 0.);
    for i in 1..=6 {
        rt.touch(1, Moved, x, y - 150. + i as f32 * 20., f64::from(i) * 0.02);
        rt.frame(1. / 60.);
    }
    rt.touch(1, Ended, x, y - 30., 0.15);
    settle(&mut rt);
    assert!(rect(&rt, "results")[1] > before);
    assert_eq!(rt.state.activity_selection(), Some(selected));
    assert!(
        !rx.iter()
            .flat_map(|r| r.try_iter())
            .any(|c| matches!(c, HostCommand::Navigate { .. }))
    );
}

#[test]
fn swept_status_is_visible_but_is_not_news_or_a_done_latch() {
    for (state, word, chip) in [
        (
            ProgramState::Blocked,
            Some("Needs input"),
            Some("1 needs you"),
        ),
        (ProgramState::Error, Some("Error"), Some("1 error")),
        (ProgramState::Done, None, None),
    ] {
        let (mut ws, rx) = fixture();
        ws.hosts[1].model.connected = false;
        ws.settings.notifications.system_notifications = true;
        ws.unseen_done.clear();
        ws.unseen_bells.clear();
        ws.hosts[0].model.activity.clear();
        ws.track_activity(0);
        let records = rex_rune::connection::activity::parse_status(&json!({"records":[{
            "id":"", "state":match state {
                ProgramState::Blocked => "blocked", ProgramState::Error => "error", _ => "done"
            }
        }]}));
        assert!(records.iter().all(|(_, r)| !r.live));
        ws.hosts[0]
            .model
            .activity
            .insert("build".into(), records.into_iter().collect());
        ws.track_activity(0);
        assert_eq!(
            ws.session_word(0, "other")
                .map(|(w, _, _)| w.into_owned())
                .as_deref(),
            word
        );
        assert_eq!(ws.activity_chip().map(|c| c.label()).as_deref(), chip);
        ws.show_activity();
        assert_eq!(ws.entries().len(), usize::from(word.is_some()));
        if let Some(word) = word {
            assert_eq!(ws.entries()[0].label, "build");
            assert!(ws.entries()[0].detail.contains(word));
        }
        assert!(ws.outbox.is_empty(), "queried state never notifies");
        assert!(ws.unseen_done.is_empty(), "queried Done is not unseen Done");
        assert_eq!(ws.hosts[0].model.selected.as_deref(), Some("s"));
        assert!(rx.iter().all(|r| r.is_empty()));
    }
}

#[test]
fn coverage_only_names_current_gaps_and_disconnected_hosts() {
    let (mut ws, _) = fixture();
    assert_eq!(ws.activity_coverage(), COVERAGE);
    for host in &mut ws.hosts {
        host.model.activity_reading = false;
    }
    assert_eq!(ws.activity_coverage(), "");
    ws.hosts[0].model.activity_incomplete = true;
    assert_eq!(
        ws.activity_coverage(),
        crate::app::activity_list::INCOMPLETE
    );
    ws.hosts[1].model.connected = false;
    assert_eq!(
        ws.activity_coverage(),
        "1 host is not connected. Some activity could not be read."
    );
    ws.hosts[0].model.activity_reading = true;
    assert_eq!(
        ws.activity_coverage(),
        "1 host is not connected. Reading activity…"
    );
    ws.hosts[0].model.connected = false;
    assert_eq!(ws.activity_coverage(), "2 hosts are not connected.");
}

#[test]
fn inspecting_empty_activity_only_reports_the_cached_coverage() {
    let (mut ws, rx) = fixture();
    for host in &mut ws.hosts {
        host.model.activity.clear();
    }
    ws.unseen_done.clear();
    let bells = ws.unseen_bells.clone();
    ws.show_activity();
    let mut rt = runtime_at(ws, (640., 480.));
    for (online, reading, incomplete) in [
        (true, true, false),
        (true, false, true),
        (false, false, false),
        (true, false, false),
    ] {
        rt.update(|s, _| {
            s.hosts[1].model.connected = online;
            for host in &mut s.hosts {
                host.model.activity_reading = reading;
                host.model.activity_incomplete = incomplete;
            }
        });
        settle(&mut rt);
        let clean = online && !reading && !incomplete;
        assert_eq!(shown(&rt, "Nothing needs you."), clean);
        assert_eq!(shown(&rt, "No activity reported yet."), !clean);
        assert_eq!(rt.state.unseen_bells, bells);
        assert!(rt.state.unseen_done.is_empty());
        assert!(rx.iter().all(flume::Receiver::is_empty));
    }
}

#[test]
fn rendered_coverage_has_no_empty_row_after_a_clean_pass() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _) = fixture();
    ws.show_activity();
    let mut rt = runtime(ws);
    for (reading, incomplete, expected) in [
        (true, false, Some(COVERAGE)),
        (false, true, Some(crate::app::activity_list::INCOMPLETE)),
        (false, false, None),
    ] {
        rt.update(|s, _| {
            for host in &mut s.hosts {
                host.model.activity_reading = reading;
                host.model.activity_incomplete = incomplete;
            }
        });
        settle(&mut rt);
        let lines: Vec<_> = rt
            .elements()
            .iter()
            .filter_map(|e| e.text.as_deref())
            .filter(|t| *t == COVERAGE || *t == crate::app::activity_list::INCOMPLETE)
            .map(str::to_owned)
            .collect();
        assert_eq!(
            lines,
            expected.into_iter().map(str::to_owned).collect::<Vec<_>>()
        );
        assert!(
            !rt.state.entries().is_empty(),
            "the caveat does not replace activity"
        );
    }
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
}
fn edit(ws: &mut Workspace, query: &str) {
    ws.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new(query);
    ws.panel.as_mut().unwrap().inputs[0].focused = true;
    ws.query_changed();
}
fn target(ws: &Workspace, host: usize, sid: &str, tab: &str) -> NoteTarget {
    NoteTarget {
        host: ws.hosts[host].id,
        session: sid.into(),
        window: Some(tab.into()),
    }
}

fn row_targets(ws: &Workspace) -> Vec<NoteTarget> {
    ws.entries()
        .into_iter()
        .map(|e| match e.action {
            Intent::ActivityTab(t) => t,
            _ => panic!("activity row"),
        })
        .collect()
}

#[test]
fn session_groups_sort_by_urgency_then_host_session_and_tab_order() {
    let (mut ws, _rx) = fixture();
    // The last session on the second host is most pressing; the first sessions
    // tie at Error, and the other session on the first host is only Working.
    for host in &mut ws.hosts {
        host.model
            .activity
            .get_mut("blocked")
            .unwrap()
            .get_mut("")
            .unwrap()
            .state = ProgramState::Error;
    }
    ws.hosts[1]
        .model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    ws.settings.activity_view = ActivityView::Session;
    ws.show_activity();
    let expected = [
        (1, "other", "build"),
        (0, "s", "blocked"),
        (0, "s", "error"),
        (0, "s", "done"),
        (0, "s", "front"),
        (1, "s", "blocked"),
        (1, "s", "error"),
        (1, "s", "done"),
        (1, "s", "front"),
        (0, "other", "build"),
    ];
    assert_eq!(
        row_targets(&ws),
        expected.map(|(h, s, t)| target(&ws, h, s, t))
    );
    let entries = ws.entries();
    assert_eq!(entries[0].group, "other-label · test-1");
    assert_eq!(entries[1].group, "s-label · test-0");
    assert_eq!(entries[5].group, "s-label · test-1");
    assert_eq!(entries[9].group, "other-label · test-0");
    assert!(
        entries
            .iter()
            .all(|e| e.activity.as_ref().unwrap().place.is_empty())
    );
    assert_eq!(entries[0].detail, "Needs input");
    assert_eq!(entries[1].detail, "Error");
    // Tied sessions on the same host retain server session order, not name order.
    ws.hosts[0]
        .model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Error;
    assert_eq!(row_targets(&ws)[5], target(&ws, 0, "other", "build"));
}

#[test]
fn both_views_filter_the_same_inventory_and_keep_priority_presentation() {
    let (mut ws, _rx) = fixture();
    ws.show_activity();
    for query in [
        "",
        "needs you",
        "needs approval",
        "error",
        "done",
        "working",
        "s-label",
        "other",
        "test-1",
        "build",
        "absent",
    ] {
        edit(&mut ws, query);
        ws.settings.activity_view = ActivityView::Priority;
        let priority = ws.entries();
        ws.settings.activity_view = ActivityView::Session;
        let session = ws.entries();
        assert_eq!(priority.len(), session.len(), "{query}");
        for p in &priority {
            let e = session
                .iter()
                .find(|e| format!("{:?}", e.action) == format!("{:?}", p.action))
                .unwrap();
            assert_eq!(e.label, p.label);
            assert_eq!(e.detail, p.detail);
            assert_eq!(
                e.activity.as_ref().unwrap().tone,
                p.activity.as_ref().unwrap().tone
            );
            assert!(std::ptr::eq(
                e.activity.as_ref().unwrap().icon,
                p.activity.as_ref().unwrap().icon
            ));
            assert_eq!(e.group, p.activity.as_ref().unwrap().place);
        }
    }
    // Pin all original fixture row presentation, not only the set of targets.
    edit(&mut ws, "");
    ws.settings.activity_view = ActivityView::Priority;
    let rows = ws.entries();
    let expected = [
        ("Needs you", "blocked", "Needs approval", 0, "s"),
        ("Needs you", "blocked", "Needs approval", 1, "s"),
        ("Error", "error", "Error", 0, "s"),
        ("Error", "error", "Error", 1, "s"),
        ("Done", "done", "Done", 0, "s"),
        ("Done", "done", "Done", 1, "s"),
        ("Working", "front", "Working", 0, "s"),
        ("Working", "build", "Working", 0, "other"),
        ("Working", "front", "Working", 1, "s"),
        ("Working", "build", "Working", 1, "other"),
    ];
    for (e, (group, label, detail, host, session)) in rows.iter().zip(expected) {
        assert_eq!((&*e.group, &*e.label, &*e.detail), (group, label, detail));
        assert!(
            matches!(&e.action, Intent::ActivityTab(t) if *t == target(&ws, host, session, label))
        );
        assert_eq!(
            e.activity.as_ref().unwrap().place,
            format!("{session}-label · test-{host}")
        );
        assert!(e.activity.as_ref().unwrap().elapsed.is_none());
        assert!(e.group_name.is_none() && e.group_key.is_none());
    }
}

#[test]
fn session_headings_keep_case_identity_and_leave_when_filtered_out() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _rx) = fixture();
    ws.settings.hosts[1].label = "test-0".into();
    ws.settings.activity_view = ActivityView::Session;
    ws.show_activity();
    let mut rt = runtime(ws);
    settle(&mut rt);
    let headings = |rt: &Runtime<Workspace>| {
        rt.elements()
            .into_iter()
            .filter(|e| e.role == "heading" && e.path.contains("group-heading:"))
            .filter_map(|e| e.label)
            .collect::<Vec<_>>()
    };
    let labels = headings(&rt);
    assert_eq!(
        labels.iter().filter(|s| *s == "s-label · test-0").count(),
        2
    );
    rt.update(|s, _| edit(s, "build"));
    settle(&mut rt);
    let labels = headings(&rt);
    assert_eq!(labels, ["other-label · test-0", "other-label · test-0"]);
    rt.update(|s, _| edit(s, "absent"));
    settle(&mut rt);
    assert!(headings(&rt).is_empty());
}

#[test]
fn session_selection_survives_a_production_host_wake() {
    let (mut ws, _rx) = fixture();
    ws.settings.activity_view = ActivityView::Session;
    ws.show_activity();
    let chosen = target(&ws, 1, "other", "build");
    ws.restore_activity_selection(Some(chosen.clone()));
    ws.track_activity(1);
    let mut model = ws.hosts[1].model.clone();
    model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    *ws.hosts[1].connection.model.lock().unwrap() = model;
    ws.sync(1, &mut rune::Tx::default());
    assert_eq!(ws.activity_selection(), Some(chosen));
    assert_eq!(ws.panel.as_ref().unwrap().selected, 8);
}

#[test]
fn tab_switch_keeps_filter_selection_focus_elapsed_and_receipts_without_commands() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, rx) = fixture();
    let (sender, terminal) = flume::unbounded();
    framed_terminal(&mut ws, "front", &sender, b"$ ");
    let chosen = target(&ws, 1, "s", "error");
    ws.notified_tabs.insert(target(&ws, 1, "s", "done"));
    ws.show_activity();
    edit(&mut ws, "test");
    ws.restore_activity_selection(Some(chosen.clone()));
    let mut rt = runtime(ws);
    settle(&mut rt);
    for r in &rx {
        r.drain();
    }
    terminal.drain();
    let done = rt.state.unseen_done.clone();
    let bells = rt.state.unseen_bells.clone();
    let notes = rt.state.notified_tabs.clone();
    let focus = focused(&rt);
    press(&mut rt, Key::Tab);
    assert_eq!(rt.state.settings.activity_view, ActivityView::Session);
    assert_eq!(rt.state.activity_selection(), Some(chosen.clone()));
    assert_eq!(rt.state.query(), "test");
    assert_eq!(focused(&rt), focus);
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    });
    settle(&mut rt);
    assert_eq!(rt.state.settings.activity_view, ActivityView::Priority);
    assert_eq!(rt.state.activity_selection(), Some(chosen));
    assert_eq!(rt.state.query(), "test");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Text("x".into()));
    assert_eq!(rt.state.query(), "testx");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.unseen_done, done);
    assert_eq!(rt.state.unseen_bells, bells);
    assert_eq!(rt.state.notified_tabs, notes);
    assert!(rx.iter().all(|r| r.is_empty()));
    assert!(terminal.is_empty());
    std::fs::remove_file(&rt.state.settings_path).unwrap();
}

#[test]
fn the_switch_in_the_list_shows_the_view_and_a_press_changes_it_without_leaving_the_filter() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, rx) = fixture();
    let chosen = target(&ws, 1, "s", "error");
    ws.show_activity();
    edit(&mut ws, "test");
    ws.restore_activity_selection(Some(chosen.clone()));
    let mut rt = runtime(ws);
    settle(&mut rt);
    for r in &rx {
        r.drain();
    }
    let focus = focused(&rt);
    let lit = |rt: &Runtime<Workspace>, key: &str| {
        let cell = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .expect("the choice");
        assert_eq!(cell.role, "radio");
        cell.fill != rune::Color::TRANSPARENT
    };
    // Both choices are always there, with the current one marked.
    assert!(lit(&rt, "activity-view-priority") && !lit(&rt, "activity-view-session"));
    click(&mut rt, "activity-view-session");
    settle(&mut rt);
    assert_eq!(rt.state.settings.activity_view, ActivityView::Session);
    assert!(!lit(&rt, "activity-view-priority") && lit(&rt, "activity-view-session"));
    assert_eq!(
        Settings::load(&rt.state.settings_path)
            .unwrap()
            .activity_view,
        ActivityView::Session,
        "remembered"
    );
    // The same tab is still selected, the filter and its focus are untouched, and typing
    // goes on into the filter.
    assert_eq!(rt.state.activity_selection(), Some(chosen.clone()));
    assert_eq!(rt.state.query(), "test");
    assert_eq!(focused(&rt), focus);
    press(&mut rt, Key::Text("x".into()));
    assert_eq!(rt.state.query(), "testx");
    // Pressing the current choice changes nothing; the other one goes back.
    click(&mut rt, "activity-view-session");
    assert_eq!(rt.state.settings.activity_view, ActivityView::Session);
    click(&mut rt, "activity-view-priority");
    settle(&mut rt);
    assert_eq!(rt.state.settings.activity_view, ActivityView::Priority);
    assert!(
        rx.iter().all(|r| r.is_empty()),
        "a local choice sends nothing"
    );
    // The choices are beside the filter, so the coverage line under it keeps its width.
    let field = super::pane_verb_tests::rect(&rt, "popup-search");
    let choices = super::pane_verb_tests::rect(&rt, "activity-view");
    assert!(
        choices[0] >= field[0] + field[2] - 0.5 && (choices[1] - field[1]).abs() < 12.,
        "field {field:?}, choices {choices:?}"
    );
    std::fs::remove_file(&rt.state.settings_path).unwrap();
}

#[test]
fn ctrl_tab_falls_through_the_list_without_changing_the_grouping() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _rx) = fixture();
    ws.show_activity();
    let mut rt = runtime(ws);
    settle(&mut rt);
    for shift in [false, true] {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift,
                ..Default::default()
            },
        });
        settle(&mut rt);
        assert_eq!(rt.state.settings.activity_view, ActivityView::Priority);
    }
    assert!(!rt.state.settings_path.exists(), "and nothing was saved");
}

#[test]
fn a_session_is_placed_by_the_most_pressing_row_the_filter_leaves_it() {
    let (mut ws, _rx) = fixture();
    ws.settings.activity_view = ActivityView::Session;
    let groups = |ws: &Workspace, query: &str| {
        let mut seen: Vec<String> = Vec::new();
        for entry in ws.activity_entries_at(query, std::time::Instant::now()) {
            let key = entry.group_key.clone().expect("a session heading");
            if seen.last() != Some(&key) {
                seen.push(key);
            }
        }
        seen
    };
    // Unfiltered, a session with a tab that needs you comes before one that is only working.
    let all = groups(&ws, "");
    let needs = all
        .iter()
        .position(|k| k == "activity:0:s")
        .expect("host 0's session s");
    let working = all
        .iter()
        .position(|k| k == "activity:0:other")
        .expect("host 0's session other");
    assert!(needs < working, "{all:?}");
    // Filtered to working tabs, session s has only its working row left and ranks with it:
    // it no longer goes first because of rows the filter took away.
    let filtered = groups(&ws, "working");
    assert_eq!(
        filtered,
        [
            "activity:0:s",
            "activity:0:other",
            "activity:1:s",
            "activity:1:other"
        ],
        "host and session order among equals"
    );
    let rows = ws.activity_entries_at("working", std::time::Instant::now());
    assert!(
        rows.iter().all(|e| e.detail == "Working"),
        "only working rows remain"
    );
}

#[test]
fn activity_view_is_optional_local_and_remembered_across_opens_and_restarts() {
    let old: Settings = serde_json::from_value(json!({"font_size":16})).unwrap();
    assert_eq!(old.activity_view, ActivityView::Priority);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("activity_view")
            .is_none()
    );
    assert_eq!(Settings::default().activity_view, ActivityView::Priority);
    let (mut ws, rx) = fixture();
    ws.show_activity();
    edit(&mut ws, "test-1");
    let chosen = target(&ws, 1, "other", "build");
    ws.restore_activity_selection(Some(chosen.clone()));
    ws.set_activity_view(ActivityView::Session);
    assert_eq!(ws.activity_selection(), Some(chosen));
    assert_eq!(ws.query(), "test-1");
    let saved = Settings::load(&ws.settings_path).unwrap();
    assert_eq!(saved.activity_view, ActivityView::Session);
    assert_eq!(
        serde_json::to_value(saved).unwrap()["activity_view"],
        "session"
    );
    ws.panel = None;
    ws.show_activity();
    assert_eq!(ws.entries()[0].group, "s-label · test-0");
    let mut restarted = relaunch(&ws);
    restarted.show_activity();
    assert_eq!(restarted.settings.activity_view, ActivityView::Session);
    ws.set_activity_view(ActivityView::Priority);
    let saved: Value = serde_json::from_slice(&std::fs::read(&ws.settings_path).unwrap()).unwrap();
    assert!(saved.get("activity_view").is_none());
    assert!(rx.iter().all(|r| r.is_empty()));
    std::fs::remove_file(&ws.settings_path).unwrap();
}

#[test]
fn activity_commands_and_chip_use_explicit_or_remembered_view() {
    let (mut ws, rx) = fixture();
    let mut tx = rune::Tx::default();
    for (label, expected) in [
        ("Show activity by session…", ActivityView::Session),
        ("Show activity…", ActivityView::Session),
        ("Show activity by priority…", ActivityView::Priority),
        ("Show activity…", ActivityView::Priority),
    ] {
        ws.picker(false);
        let row = ws.entries().into_iter().find(|e| e.label == label).unwrap();
        ws.perform(row.action, &mut tx);
        assert!(matches!(
            ws.panel.as_ref().unwrap().kind,
            PanelKind::Activity
        ));
        assert_eq!(ws.settings.activity_view, expected);
    }
    ws.set_activity_view(ActivityView::Session);
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    ws.show_activity_elsewhere();
    assert_eq!(ws.settings.activity_view, ActivityView::Session);
    assert_eq!(
        ws.activity_selection(),
        Some(target(&ws, 0, "s", "blocked"))
    );
    let spec = actions::find(ACTION).unwrap();
    for bad in [
        json!({"view":"other"}),
        json!({"view":null}),
        json!({"view":"session", "extra":true}),
    ] {
        assert!(!spec.accepts(&bad));
        assert!(!actions::run(&mut ws, ACTION, &bad, &mut tx));
    }
    assert!(rx.iter().all(|r| r.is_empty()));
    std::fs::remove_file(&ws.settings_path).unwrap();
}

#[test]
fn states_order_mute_hosts_sessions_and_filter() {
    let (mut ws, _rx) = fixture();
    ws.show_activity();
    let rows = ws.entries();
    assert_eq!(
        rows.iter()
            .map(|e| (e.group.as_str(), e.label.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Needs you", "blocked"),
            ("Needs you", "blocked"),
            ("Error", "error"),
            ("Error", "error"),
            ("Done", "done"),
            ("Done", "done"),
            ("Working", "front"),
            ("Working", "build"),
            ("Working", "front"),
            ("Working", "build")
        ]
    );
    assert_eq!(rows[0].detail, "Needs approval");
    assert_eq!(rows[0].activity.as_ref().unwrap().place, "s-label · test-0");
    assert_eq!(rows[1].activity.as_ref().unwrap().place, "s-label · test-1");
    assert_ne!(
        format!("{:?}", rows[0].action),
        format!("{:?}", rows[1].action)
    );
    for (kind, word) in [
        (None, "Needs input"),
        (Some(BlockedKind::Question), "Question"),
        (Some(BlockedKind::Auth), "Needs sign-in"),
    ] {
        ws.hosts[0]
            .model
            .activity
            .get_mut("blocked")
            .unwrap()
            .get_mut("")
            .unwrap()
            .kind = kind;
        assert_eq!(ws.entries()[0].detail, word);
    }
    ws.settings.muted_tabs.push(rex_rune::settings::MutedTab {
        endpoint: ws.settings.hosts[0].endpoint.clone(),
        session: "s".into(),
        window: "blocked".into(),
    });
    assert_eq!(ws.entries().len(), 9);
    for (query, count) in [("TEST-1", 5), ("other", 2), ("build", 2), ("absent", 0)] {
        edit(&mut ws, query);
        assert_eq!(ws.entries().len(), count, "{query}");
    }
    edit(&mut ws, "");
    ws.unseen_done.clear();
    assert!(!ws.entries().iter().any(|e| e.group == "Done"));
    ws.hosts[1].model.connected = false;
    assert_eq!(ws.entries().len(), 3);
}

#[test]
fn the_filter_matches_the_state_and_the_coverage_line_names_unconnected_hosts() {
    let (mut ws, _rx) = fixture();
    ws.show_activity();
    // No tab, session or host is called any of these: only the state can match.
    for (query, group, count) in [
        ("needs approval", "Needs you", 2),
        ("needs you", "Needs you", 2),
        ("working", "Working", 4),
    ] {
        edit(&mut ws, query);
        let rows = ws.entries();
        assert_eq!(rows.len(), count, "{query}");
        assert!(rows.iter().all(|e| e.group == group), "{query}");
    }
    edit(&mut ws, "");
    assert_eq!(ws.activity_coverage(), COVERAGE);
    ws.hosts[1].model.connected = false;
    assert_eq!(
        ws.activity_coverage(),
        "1 host is not connected. Reading activity…"
    );
    ws.hosts[0].model.connected = false;
    assert_eq!(ws.activity_coverage(), "2 hosts are not connected.");
    // With every host down nothing is listed, and the line says why.
    assert!(ws.entries().is_empty());
}

#[test]
fn opening_from_the_chip_starts_on_a_tab_that_is_not_the_one_in_front() {
    let (mut ws, _rx) = fixture();
    // The tab on screen blocks too, so it heads the Needs you group.
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    let front = target(&ws, 0, "s", "front");
    ws.show_activity();
    assert_eq!(ws.panel.as_ref().unwrap().selected, 0);
    assert_eq!(ws.activity_selection(), Some(front.clone()));
    ws.panel = None;
    // The chip counted the others: its list opens on the first of them.
    ws.show_activity_elsewhere();
    assert_eq!(ws.panel.as_ref().unwrap().selected, 1);
    assert_eq!(
        ws.activity_selection(),
        Some(target(&ws, 0, "s", "blocked"))
    );
    ws.panel = None;
    // The same session and tab id on the other host is not the tab in front: with it
    // the only other tab that needs you, it is the row the list opens on.
    for id in ["blocked", "error", "done", "build"] {
        ws.hosts[0].model.activity.remove(id);
    }
    ws.hosts[1].model.activity.remove("blocked");
    ws.hosts[1]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    ws.unseen_done.clear();
    ws.show_activity_elsewhere();
    assert_eq!(ws.panel.as_ref().unwrap().selected, 1);
    assert_eq!(ws.activity_selection(), Some(target(&ws, 1, "s", "front")));
    ws.panel = None;
    // Only the tab in front qualifies: the list still opens, on it.
    ws.hosts[1].model.connected = false;
    ws.show_activity_elsewhere();
    assert_eq!(ws.activity_selection(), Some(front));
}

#[test]
fn browsing_is_local_and_is_not_seeing_a_tab() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, rx) = fixture();
    let (sender, terminal) = flume::unbounded();
    framed_terminal(&mut ws, "front", &sender, b"$ ");
    let note = target(&ws, 1, "s", "done");
    ws.notified_tabs.insert(note.clone());
    let mut rt = runtime(ws);
    settle(&mut rt);
    for r in &rx {
        r.drain();
    }
    terminal.drain();
    let done = rt.state.unseen_done.clone();
    let bells = rt.state.unseen_bells.clone();
    rt.update(|s, tx| {
        assert!(actions::run(s, ACTION, &Value::Null, tx));
    });
    settle(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(COVERAGE))
    );
    rt.update(|s, _| edit(s, "build"));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.panel.is_none());
    assert!(focused(&rt).is_none());
    assert_eq!(rt.state.unseen_done, done);
    assert_eq!(rt.state.unseen_bells, bells);
    assert!(rt.state.notified_tabs.contains(&note));
    for r in &rx {
        assert!(r.is_empty(), "no host command");
    }
    assert!(terminal.is_empty(), "no PTY, resize or claim");
}

#[test]
fn live_model_updates_keep_the_same_selected_tab() {
    let (mut ws, _rx) = fixture();
    ws.show_activity();
    ws.panel.as_mut().unwrap().selected = 9;
    let chosen = ws.activity_selection().unwrap();
    assert_eq!(chosen, target(&ws, 1, "other", "build"));
    // Drive the production host wake path rather than a popup-specific refresh.
    ws.track_activity(1);
    let mut model = ws.hosts[1].model.clone();
    model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    *ws.hosts[1].connection.model.lock().unwrap() = model.clone();
    ws.sync(1, &mut rune::Tx::default());
    assert_eq!(ws.activity_selection(), Some(chosen.clone()));
    assert_eq!(ws.panel.as_ref().unwrap().selected, 2);
    model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Done;
    *ws.hosts[1].connection.model.lock().unwrap() = model.clone();
    ws.sync(1, &mut rune::Tx::default());
    assert_eq!(ws.activity_selection(), Some(chosen));
    assert_eq!(
        ws.entries()[ws.panel.as_ref().unwrap().selected].group,
        "Done"
    );
    model.views.get_mut("other").unwrap().windows.clear();
    *ws.hosts[1].connection.model.lock().unwrap() = model.clone();
    ws.sync(1, &mut rune::Tx::default());
    assert!(!ws.entries().iter().any(|e| matches!(&e.action, Intent::ActivityTab(t) if t.host == ws.hosts[1].id && t.session == "other")));
    assert!(ws.panel.as_ref().unwrap().selected < ws.entries().len());
    let selected = ws.activity_selection();
    let count = ws.entries().len();
    model
        .activity
        .get_mut("idle")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Working;
    *ws.hosts[1].connection.model.lock().unwrap() = model;
    ws.sync(1, &mut rune::Tx::default());
    assert_eq!(
        ws.entries().len(),
        count + 1,
        "new activity appears while open"
    );
    assert_eq!(ws.activity_selection(), selected);
}

#[test]
fn regaining_window_focus_keeps_the_same_selected_tab() {
    let (mut ws, _rx) = fixture();
    // The tab on screen finished while the window was away, so it is latched Done and
    // listed above the rows that follow it.
    ws.window_focused = false;
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Idle;
    let front = (ws.hosts[0].id, "front".to_owned());
    ws.unseen_done.insert(front.clone());
    ws.show_activity();
    let chosen = target(&ws, 1, "other", "build");
    let before = ws
        .entries()
        .iter()
        .position(|e| matches!(&e.action, Intent::ActivityTab(t) if *t == chosen))
        .unwrap();
    ws.panel.as_mut().unwrap().selected = before;
    // Coming back sees that tab: its row leaves, and the rows below move up.
    ws.window_focus(true);
    assert!(!ws.unseen_done.contains(&front));
    assert_eq!(ws.activity_selection(), Some(chosen));
    assert_eq!(ws.panel.as_ref().unwrap().selected, before - 1);
}

#[test]
fn choosing_uses_notification_navigation_and_only_acknowledged_view_clears_latches() {
    let (mut ws, rx) = fixture();
    let chosen = target(&ws, 1, "s", "done");
    ws.show_activity();
    ws.panel.as_mut().unwrap().selected = 5;
    ws.submit(&mut rune::Tx::default());
    assert!(ws.panel.is_none());
    assert_eq!(ws.active, 1);
    assert!(rx[1].try_iter().any(|c| matches!(c, HostCommand::Navigate { session, window, .. } if session == "s" && window.as_deref() == Some("done"))));
    assert!(ws.unseen_on(1, "done") && ws.bell_on(1, "done"));
    ws.hosts[1]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .active_window_id = chosen.window;
    ws.track_activity(1);
    assert!(!ws.unseen_on(1, "done") && !ws.bell_on(1, "done"));
    ws.show_activity();
    let other = target(&ws, 0, "other", "build");
    ws.perform(Intent::ActivityTab(other), &mut rune::Tx::default());
    assert_eq!(ws.active, 0);
    assert!(rx[0].try_iter().any(|c| matches!(c, HostCommand::Navigate { session, window, .. } if session == "other" && window.as_deref() == Some("build"))));
}

#[test]
fn stale_click_reports_gone_instead_of_navigating() {
    let (mut ws, rx) = fixture();
    ws.show_activity();
    let row = ws.entries().remove(0).action;
    ws.hosts[0]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .windows
        .retain(|w| w.window_id.as_deref() != Some("blocked"));
    ws.perform(row, &mut rune::Tx::default());
    assert!(ws.panel.is_none());
    assert!(
        ws.notices
            .iter()
            .any(|n| n.text.contains("That tab is no longer available"))
    );
    for r in rx {
        assert!(r.is_empty());
    }
}

#[test]
fn activity_wiring_is_unbound_local_and_rebindable() {
    let (mut ws, _rx) = fixture();
    let spec = actions::find(ACTION).unwrap();
    assert!(matches!(spec.remote(), actions::Remote::Never(_)));
    assert!(ws.shortcut_chords(ACTION, &Value::Null).is_empty());
    assert!(ws.shortcut_rows().iter().any(|r| r.action == ACTION));
    ws.picker(false);
    let row = ws
        .entries()
        .into_iter()
        .find(|e| e.label == "Show activity…")
        .unwrap();
    ws.perform(row.action, &mut rune::Tx::default());
    assert!(matches!(
        ws.panel.as_ref().unwrap().kind,
        PanelKind::Activity
    ));
}

#[test]
fn empty_filter_and_pointer_selection_use_the_shared_popup() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, rx) = fixture();
    ws.show_activity();
    let mut rt = runtime(ws);
    settle(&mut rt);
    rt.update(|s, _| edit(s, "missing"));
    settle(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("No matching activity."))
    );
    rt.update(|s, _| edit(s, ""));
    settle(&mut rt);
    click(&mut rt, "entry:1");
    settle(&mut rt);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.active, 1);
    assert!(rx[1].try_iter().any(|c| matches!(c, HostCommand::Navigate { session, window, .. } if session == "s" && window.as_deref() == Some("blocked"))));
    rt.update(|s, _| {
        for h in &mut s.hosts {
            h.model.activity.clear();
        }
        s.unseen_done.clear();
        s.show_activity();
    });
    settle(&mut rt);
    assert!(shown(&rt, "No activity reported yet."));
    assert!(rt.state.entries().is_empty());
}

fn draw(case: &str) {
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _rx) = fixture();
    // Four groups fit together in the minimum viewport with one representative each.
    ws.hosts[1].model.connected = false;
    ws.hosts[0].model.activity.remove("build");
    if case == "elapsed" {
        let now = std::time::Instant::now();
        for (id, seconds, reported) in [
            ("front", 7200, false),
            ("blocked", 240, false),
            ("error", 3 * 86400, true),
            ("done", 10, false),
        ] {
            ws.hosts[0]
                .model
                .activity
                .get_mut(id)
                .unwrap()
                .get_mut("")
                .unwrap()
                .age = Some(rex_rune::connection::activity::time::Age {
                observed: now,
                initial: std::time::Duration::from_secs(seconds),
                reported,
            });
        }
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[1].label =
            Some("An agent waiting for approval on a very long implementation title".into());
    }
    if case == "session" || case == "priority" {
        // Three sessions on two hosts; equal session names remain separate, and a
        // long name must give way without displacing the row's trailing words/time.
        ws.hosts[1].model.connected = true;
        for (h, host) in ws.hosts.iter_mut().enumerate() {
            host.model.activity_reading = false;
            host.model.sessions[0].label = "Orchard".into();
            host.model.activity.retain(|id, _| {
                if h == 0 {
                    matches!(id.as_str(), "front" | "blocked")
                } else {
                    id == "done"
                }
            });
        }
        ws.unseen_done.retain(|(host, _)| *host == ws.hosts[1].id);
        ws.hosts[0].model.sessions[1].label =
            "Infrastructure migration and integration verification for the next release".into();
        ws.hosts[0].model.activity.insert(
            "build".into(),
            [(
                String::new(),
                StatusRecord {
                    state: ProgramState::Error,
                    app: Some("cargo".into()),
                    ..Default::default()
                },
            )]
            .into(),
        );
        for host in &mut ws.hosts {
            for records in host.model.activity.values_mut() {
                records.get_mut("").unwrap().age =
                    Some(rex_rune::connection::activity::time::Age {
                        observed: std::time::Instant::now(),
                        initial: std::time::Duration::from_secs(240),
                        reported: false,
                    });
            }
        }
        ws.settings.activity_view = if case == "session" {
            ActivityView::Session
        } else {
            ActivityView::Priority
        };
    }
    ws.show_activity();
    if case == "filtered" {
        edit(&mut ws, "blocked");
    }
    if case == "empty" {
        ws.hosts[0].model.activity.clear();
        ws.unseen_done.clear();
    }
    let size = if std::env::var_os("REX_M32_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    ws.viewport = [size.0, size.1];
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    settle(&mut rt);
    camera.snap(&mut rt, &format!("activity-{case}"));
}
#[test]
fn activity_populated_draw() {
    draw("populated");
}
#[test]
fn activity_filtered_draw() {
    draw("filtered");
}
#[test]
fn activity_empty_draw() {
    draw("empty");
}

#[test]
fn activity_session_draw() {
    draw("session");
}

#[test]
fn activity_priority_draw() {
    draw("priority");
}

#[test]
fn activity_elapsed_draw() {
    draw("elapsed");
}

#[test]
fn elapsed_boundaries_and_accessible_words_use_injected_now() {
    use rex_rune::connection::activity::time::Age;
    use std::time::{Duration, Instant};
    let start = Instant::now();
    for (seconds, text, words) in [
        (59, "now", "less than a minute"),
        (60, "1m", "1 minute"),
        (59 * 60, "59m", "59 minutes"),
        (60 * 60, "1h", "1 hour"),
        (23 * 3600, "23h", "23 hours"),
        (24 * 3600, "1d", "1 day"),
        (1234 * 86400, "1234d", "1234 days"),
    ] {
        let now = start + Duration::from_secs(seconds);
        let elapsed = activity_list::elapsed(Age::live(start), ProgramState::Blocked, now);
        assert_eq!(elapsed.text, text);
        assert_eq!(elapsed.label, format!("Observed waiting for {words}"));
        let reported = activity_list::elapsed(
            Age {
                reported: true,
                ..Age::live(start)
            },
            ProgramState::Working,
            now,
        );
        assert_eq!(reported.text, format!("reported {text}"));
        assert!(reported.label.contains("state may have begun earlier"));
    }
}

#[test]
fn folded_state_clock_survives_progress_and_restarts_after_a_higher_state() {
    use rex_rune::connection::activity::time::Age;
    use std::time::{Duration, Instant};
    let (mut ws, _rx) = fixture();
    let start = Instant::now();
    let later = start + Duration::from_secs(7200);
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .age = Some(Age::live(start));
    ws.track_activity_times_at(0, start);
    let time = |ws: &Workspace, now| {
        ws.activity_entries_at("front", now)
            .remove(0)
            .activity
            .unwrap()
            .elapsed
            .unwrap()
            .text
    };
    assert_eq!(time(&ws, later), "2h");
    let blocked = StatusRecord {
        state: ProgramState::Blocked,
        live: true,
        age: Some(Age::live(later)),
        ..Default::default()
    };
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .insert("other".into(), blocked);
    ws.track_activity_times_at(0, later);
    assert_eq!(time(&ws, later), "now");
    let end = later + Duration::from_secs(240);
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .remove("other");
    ws.track_activity_times_at(0, end);
    assert_eq!(
        time(&ws, end),
        "now",
        "returning to Working is not two hours of Working group"
    );
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .progress = Some(99);
    ws.track_activity_times_at(0, end + Duration::from_secs(240));
    assert_eq!(time(&ws, end + Duration::from_secs(240)), "4m");
    ws.hosts[0].model.activity_epoch += 1;
    ws.hosts[0]
        .model
        .activity
        .get_mut("front")
        .unwrap()
        .get_mut("")
        .unwrap()
        .age = None;
    ws.track_activity_times_at(0, end);
    assert!(
        ws.activity_entries_at("front", end)[0]
            .activity
            .as_ref()
            .unwrap()
            .elapsed
            .is_none()
    );
}

#[test]
fn minute_refresh_is_popup_local_and_preserves_scroll_selection_and_receipts() {
    use std::time::{Duration, Instant};
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, rx) = fixture();
    let (sender, terminal) = flume::unbounded();
    framed_terminal(&mut ws, "front", &sender, b"$ ");
    let note = target(&ws, 1, "s", "done");
    ws.notified_tabs.insert(note);
    let start = Instant::now();
    assert_eq!(ws.refresh_activity_at(start), (false, None));
    ws.show_activity();
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    rt.update(|s, _| {
        s.panel.as_mut().unwrap().activity_refresh = None;
        assert_eq!(
            s.refresh_activity_at(start),
            (false, Some(Duration::from_secs(60)))
        );
        assert_eq!(
            s.refresh_activity_at(start + Duration::from_secs(59)),
            (false, Some(Duration::from_secs(1)))
        );
    });
    // A genuine nonzero scroll, not just an assertion that zero stayed zero.
    let scroll = super::pane_verb_tests::rect(&rt, "results-scroll");
    rt.wheel(scroll[0] + 20., scroll[1] + 20., -180.);
    settle(&mut rt);
    let before = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("entry:0"))
        .unwrap()
        .scrolled;
    assert_ne!(before[1], 0.);
    let selected = rt.state.activity_selection();
    let done = rt.state.unseen_done.clone();
    let bells = rt.state.unseen_bells.clone();
    let notes = rt.state.notified_tabs.clone();
    for r in &rx {
        r.drain();
    }
    terminal.drain();
    rt.update(|s, _| {
        assert_eq!(
            s.refresh_activity_at(start + Duration::from_secs(60)),
            (true, Some(Duration::from_secs(60)))
        );
        assert!(!s.panel.as_ref().unwrap().reveal);
    });
    settle(&mut rt);
    assert_eq!(
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("entry:0"))
            .unwrap()
            .scrolled,
        before
    );
    assert_eq!(rt.state.activity_selection(), selected);
    assert_eq!(rt.state.unseen_done, done);
    assert_eq!(rt.state.unseen_bells, bells);
    assert_eq!(rt.state.notified_tabs, notes);
    assert!(rx.iter().all(|r| r.is_empty()) && terminal.is_empty());
    rt.state.panel = None;
    assert_eq!(
        rt.state
            .refresh_activity_at(start + Duration::from_secs(120)),
        (false, None)
    );
    rt.state
        .open_panel(PanelKind::Picker(false), "Commands", &[("", "Filter", "")]);
    assert_eq!(
        rt.state
            .refresh_activity_at(start + Duration::from_secs(180)),
        (false, None)
    );
}

#[test]
fn unknown_time_and_latch_without_done_record_have_no_time_element() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _rx) = fixture();
    ws.hosts[0].model.activity.remove("done");
    ws.show_activity();
    assert!(
        ws.activity_entries_at("", std::time::Instant::now())
            .iter()
            .all(|e| e.activity.as_ref().unwrap().elapsed.is_none())
    );
    let mut rt = runtime(ws);
    settle(&mut rt);
    assert!(!rt.elements().iter().any(|e| {
        e.text
            .as_ref()
            .is_some_and(|t| t == "now" || t.starts_with("reported "))
    }));
}

#[test]
fn a_tab_that_left_a_state_and_returned_between_wakes_shows_the_records_younger_time() {
    use rex_rune::connection::activity::time::Age;
    use std::time::{Duration, Instant};
    let (mut ws, _rx) = fixture();
    let start = Instant::now();
    let record = |ws: &mut Workspace, age| {
        ws.hosts[0]
            .model
            .activity
            .get_mut("blocked")
            .unwrap()
            .get_mut("")
            .unwrap()
            .age = age;
    };
    let time = |ws: &Workspace, now| {
        ws.activity_entries_at("blocked", now)
            .remove(0)
            .activity
            .unwrap()
            .elapsed
            .map(|e| e.text)
    };
    record(&mut ws, Some(Age::live(start)));
    ws.track_activity_times_at(0, start);
    let later = start + Duration::from_secs(40 * 60);
    ws.track_activity_times_at(0, later);
    assert_eq!(time(&ws, later).as_deref(), Some("40m"));
    // Model wakes coalesce: the agent was answered, worked, and asked again before the
    // app looked. The tab's state is unchanged, but the record's clock restarted.
    record(&mut ws, Some(Age::live(later)));
    ws.track_activity_times_at(0, later);
    assert_eq!(
        time(&ws, later).as_deref(),
        Some("now"),
        "a question asked seconds ago is not forty minutes old"
    );
    // And a record whose age is unknown leaves nothing to show, however old the tab's
    // own clock is.
    record(&mut ws, None);
    ws.track_activity_times_at(0, later);
    assert_eq!(time(&ws, later), None);
}

#[test]
fn one_pane_with_an_unknown_age_keeps_its_tab_from_showing_a_siblings_time() {
    use rex_rune::connection::activity::time::Age;
    use std::time::{Duration, Instant};
    let (mut ws, _rx) = fixture();
    let start = Instant::now();
    let now = start + Duration::from_secs(600);
    let records = ws.hosts[0].model.activity.get_mut("front").unwrap();
    records.get_mut("").unwrap().age = Some(Age::live(start));
    ws.track_activity_times_at(0, now);
    let time = |ws: &Workspace| {
        ws.activity_entries_at("front", now)
            .remove(0)
            .activity
            .unwrap()
            .elapsed
            .map(|e| e.text)
    };
    assert_eq!(time(&ws).as_deref(), Some("10m"));
    // A second Working report in the same tab, with no usable time: it may be older.
    ws.hosts[0].model.activity.get_mut("front").unwrap().insert(
        "other".into(),
        StatusRecord {
            state: ProgramState::Working,
            live: true,
            age: None,
            ..Default::default()
        },
    );
    ws.track_activity_times_at(0, now);
    assert_eq!(time(&ws), None);
}

#[test]
fn the_app_poll_drives_the_refresh_only_while_the_list_is_open() {
    use std::time::{Duration, Instant};
    let (mut ws, rx) = fixture();
    let mut tx = rune::Tx::default();
    // The poll's own result folds in other timers, so the deadline is what is checked.
    // Closed: nothing is armed, and another panel is not this one.
    crate::app::poll(&mut ws, 0., &mut tx);
    assert!(ws.panel.is_none());
    ws.picker(false);
    crate::app::poll(&mut ws, 0., &mut tx);
    assert_eq!(ws.panel.as_ref().unwrap().activity_refresh, None);
    // Open: the poll arms the deadline about a minute out.
    ws.show_activity();
    crate::app::poll(&mut ws, 0., &mut tx);
    let armed = ws.panel.as_ref().unwrap().activity_refresh.expect("armed");
    assert!(armed > Instant::now() + Duration::from_secs(50));
    // Not due: the deadline stays where it is.
    crate::app::poll(&mut ws, 0., &mut tx);
    assert_eq!(ws.panel.as_ref().unwrap().activity_refresh, Some(armed));
    // Due: the poll takes it and arms the next one.
    let due = Instant::now() - Duration::from_secs(1);
    ws.panel.as_mut().unwrap().activity_refresh = Some(due);
    assert!(
        crate::app::poll(&mut ws, 0., &mut tx),
        "a redraw is asked for"
    );
    assert!(ws.panel.as_ref().unwrap().activity_refresh.unwrap() > Instant::now());
    assert!(rx.iter().all(|rx| rx.is_empty()), "a redraw sends nothing");
}

#[test]
fn same_id_replacement_must_not_inherit_held_keys() {
    use rune::{PhysicalInput, PhysicalKeyCode};
    let (mut ws, _rx) = fixture();
    let (old_tx, old_rx) = flume::unbounded();
    let (new_tx, new_rx) = flume::unbounded();
    let _old = framed_terminal(&mut ws, "front", &old_tx, b"original");
    let mut rt = runtime_at(ws, (900., 650.));
    settle(&mut rt);
    let send = |rt: &mut Runtime<Workspace>, pressed, repeat| {
        rt.physical_key_input(
            PhysicalInput::Key {
                key: PhysicalKeyCode::KeyX,
                mods: Mods::default(),
                pressed,
                repeat,
                text: None,
                consumed_mods: Mods::default(),
            },
            KeyEvent {
                key: Key::Text("x".into()),
                mods: Mods::default(),
            },
            None,
        );
        rt.frame(1. / 60.);
    };
    send(&mut rt, true, false);
    assert_eq!(sent_keys(&old_rx).len(), 1);
    let (mut replacement, _other_rx) = fixture();
    let _new = framed_terminal(&mut replacement, "front", &new_tx, b"replacement");
    rt.update(|ws, tx| {
        let mut updated = ws.hosts[0].model.clone();
        updated.terminals.insert(
            "front".into(),
            replacement.active_terminal().unwrap().connection.clone(),
        );
        *ws.hosts[0].connection.model.lock().unwrap() = updated;
        ws.sync(0, tx);
        ws.active_terminal_mut().unwrap().refresh();
        assert!(ws.active_terminal().unwrap().status().live);
    });
    send(&mut rt, true, true);
    send(&mut rt, false, false);
    let actions = sent_keys(&new_rx)
        .into_iter()
        .map(|k| k["action"].clone())
        .collect::<Vec<_>>();
    assert!(
        actions.is_empty(),
        "replacement terminal received {actions:?}"
    );
}
