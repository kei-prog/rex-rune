//! #276: the inventory reads what is known, never asking for or acknowledging it.
use super::activity_list_tests::fixture;
use super::pane_verb_tests::{Camera, framed_terminal, rect, studio};
use super::*;
use crate::app::panel::SettingsSection;
use crate::app::terminals::Section;
use rex_rune::connection::activity::{ProgramState, StatusRecord, TerminalProgress, time::Age};
use rex_rune::settings::{ChromeTheme, HostFilter, TabPosition};
use std::time::{Duration, Instant};

fn record(ws: &mut Workspace, host: usize, id: &str, state: ProgramState, age: Option<Age>) {
    let record = StatusRecord {
        state,
        msg: Some("Run the migration?\nHidden line".into()),
        age,
        ..Default::default()
    };
    ws.hosts[host]
        .model
        .activity
        .insert(id.into(), [(String::new(), record)].into());
}

fn section(ws: &Workspace, now: Instant) -> Section {
    ws.terminals_by_state(now)
        .iter()
        .find(|t| t.tab.host == 0 && t.tab.id == "build")
        .unwrap()
        .section
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
}

fn key(ws: &Workspace, host: usize, id: &str) -> String {
    ws.terminals_by_state(Instant::now())
        .into_iter()
        .find(|t| t.tab.host == host && t.tab.id == id)
        .unwrap()
        .key()
}

#[test]
fn the_rail_folds_runs_counts_all_and_never_prefetches_or_acknowledges() {
    let (mut ws, rx) = fixture();
    ws.settings.hosts[1].collapsed = true;
    ws.hosts[1].model.activity_reading = false;
    ws.hosts[1].model.background_views.insert("other".into());
    ws.unseen_bells.clear();
    ws.hosts[0]
        .model
        .progress
        .insert("idle".into(), TerminalProgress::Paused(Some(41)));
    ws.set_tab_position(TabPosition::ByState);
    let folded = key(&ws, 1, "build");
    let done = ws.unseen_done.clone();
    let mut rt = runtime_at(ws, (1024., 1300.));
    settle(&mut rt);
    let tops = ["Needs you", "Idle", "Running", "Paused", "Done"]
        .map(|label| rect(&rt, &format!("terminal-section:{label}"))[1]);
    assert!(tops.is_sorted() && tops[4] < rect(&rt, "machines")[1]);
    assert!(!has(&rt, &folded));
    assert!(!has(&rt, "tab-track"));
    assert!(shown(&rt, "41%"));
    assert_eq!(element_text(&rt, "machine-count:1"), ["6"]);
    assert_eq!(element_text(&rt, "sidebar-session-count"), ["12 terminals"]);
    click(&mut rt, "terminals-show-all");
    settle(&mut rt);
    assert!(has(&rt, &folded));
    assert_eq!(element_text(&rt, "terminals-show-all"), ["Show less"]);
    click(&mut rt, "terminals-show-all");
    settle(&mut rt);
    assert!(!has(&rt, &folded));
    click(&mut rt, "session-search");
    settle(&mut rt);
    assert_eq!(rt.state.entries().len(), 12, "finder includes folded runs");
    assert_eq!(rt.state.unseen_done, done);
    press(&mut rt, Key::Escape);
    for r in &rx {
        assert!(
            r.is_empty(),
            "local listing must not ask the worker for anything"
        );
    }
    settle(&mut rt);
    click(&mut rt, "host-new-session:1");
    assert_eq!(creates(&rx[1]).len(), 1);
    assert!(creates(&rx[0]).is_empty());
}

#[test]
fn the_filter_keeps_the_active_machine_but_the_finder_includes_hidden_hosts() {
    let (mut ws, rx) = fixture();
    ws.set_tab_position(TabPosition::ByState);
    ws.settings.interface.hide_toolbar_buttons = true;
    ws.settings.sidebar_host_filter =
        HostFilter::Selected([ws.settings.hosts[0].endpoint.clone()].into());
    record(&mut ws, 1, "build", ProgramState::Blocked, None);
    let hidden = key(&ws, 1, "build");
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    assert!(has(&rt, "sidebar-host-filter") && has(&rt, "sidebar-hidden-hosts"));
    assert!(!has(&rt, &hidden) && !has(&rt, "host:1"));
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    assert!(matches!(
        rt.state.panel.as_ref().unwrap().kind,
        PanelKind::Terminals
    ));
    assert_eq!(rt.state.entries().len(), 12);
    assert_eq!(rt.state.terminal_entries("test-1").len(), 6);
    assert!(rt.state.terminal_entries("Hidden line").is_empty());
    assert!(rt.state.terminal_entries("no such terminal").is_empty());
    rt.ime(rune::Ime::Commit("build migration".into()));
    settle(&mut rt);
    let entries = rt.state.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id.as_deref(), Some(hidden.as_str()));
    click(&mut rt, &format!("entry:{hidden}"));
    settle(&mut rt);
    assert_eq!(rt.state.active, 1);
    assert!(has(&rt, &hidden) && has(&rt, "host:1") && has(&rt, "host:0"));
    assert!(rx[1].try_iter().any(
        |cmd| matches!(cmd, HostCommand::Navigate { session, window, .. }
        if session == "other" && window.as_deref() == Some("build"))
    ));
    assert!(
        !rx[0]
            .try_iter()
            .any(|cmd| matches!(cmd, HostCommand::Navigate { .. }))
    );
}

#[test]
fn the_finder_searches_the_rails_exact_session_machine_and_first_report_line() {
    let (mut ws, rx) = fixture();
    ws.hosts[0].model.sessions[1].label = "Orchard".into();
    ws.hosts[1].model.sessions[1].label = "build".into();
    record(&mut ws, 0, "build", ProgramState::Blocked, None);
    record(&mut ws, 1, "build", ProgramState::Blocked, None);
    ws.set_tab_position(TabPosition::ByState);
    let done = ws.unseen_done.clone();
    let bells = ws.unseen_bells.clone();
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    let line = "Orchard · test-0 · Run the migration?";
    for (host, expected) in [(0, line), (1, "test-1 · Run the migration?")] {
        let id = key(&rt.state, host, "build");
        assert!(element_text(&rt, &id).iter().any(|text| text == expected));
        let entries = rt.state.terminal_entries(expected);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id.as_deref(), Some(id.as_str()));
        assert_eq!(entries[0].activity.as_ref().unwrap().place, expected);
    }
    assert_eq!(rt.state.terminal_entries("Orchard").len(), 1);
    assert!(rt.state.terminal_entries("Hidden line").is_empty());
    assert_eq!(rt.state.unseen_done, done);
    assert_eq!(rt.state.unseen_bells, bells);
    assert!(rx.iter().all(flume::Receiver::is_empty));
}

#[test]
fn offline_machines_retry_without_listing_stale_tabs() {
    let (mut ws, rx) = fixture();
    ws.hosts[1].model.connected = false;
    ws.set_tab_position(TabPosition::ByState);
    let mut rt = runtime_at(ws, (1024., 1200.));
    settle(&mut rt);
    assert!(has(&rt, "host:1"));
    assert_eq!(element_text(&rt, "host-offline:1"), ["Offline"]);
    assert_eq!(element_text(&rt, "sidebar-session-count"), ["6 terminals"]);
    assert!(!has(&rt, "host-new-session:1") && !has(&rt, "machine-count:1"));
    assert!(rt.state.terminal_entries("test-1").is_empty());
    click(&mut rt, "retry-host:1");
    assert!(matches!(rx[1].try_recv(), Ok(HostCommand::Reconnect)));
}

#[test]
fn incomplete_inventory_explains_empty_results_and_withholds_machine_counts() {
    let (mut ws, _rx) = fixture();
    ws.hosts[0].model.views.clear();
    ws.hosts[1].model.connected = false;
    ws.set_tab_position(TabPosition::ByState);
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    let line = "1 host is not connected. Reading activity…";
    assert_eq!(element_text(&rt, "terminal-coverage"), [line]);
    assert!(!has(&rt, "machine-count:0"));
    click(&mut rt, "session-search");
    settle(&mut rt);
    assert!(element_text(&rt, "menu-surface").iter().any(|t| t == line));
    assert!(!shown(&rt, "No terminals on connected machines."));
    rt.update(|s, _| s.hosts[0].model.activity_reading = false);
    settle(&mut rt);
    assert_eq!(element_text(&rt, "machine-count:0"), ["0"]);
    assert_eq!(
        element_text(&rt, "terminal-coverage"),
        ["1 host is not connected."]
    );
}

/// Both machines have a tab named build. Machine 1's view arrives first;
/// machine 0's will take its place at the top of Running.
fn finder_during_sweep() -> (Runtime<Workspace>, Vec<flume::Receiver<HostCommand>>) {
    let (mut ws, rx) = fixture();
    for host in &mut ws.hosts {
        let mut next = host.model.clone();
        next.views.remove("s");
        *host.connection.model.lock().unwrap() = next;
        host.model.views.clear();
    }
    ws.set_tab_position(TabPosition::ByState);
    ws.switch_or_find();
    let mut rt = runtime(ws);
    settle(&mut rt);
    assert!(rt.state.entries().is_empty());
    rt.update(|s, tx| s.sync(1, tx));
    settle(&mut rt);
    assert_eq!(rt.state.entries().len(), 1);
    (rt, rx)
}

#[test]
fn enter_keeps_the_first_result_that_arrived_after_opening_an_empty_finder() {
    let (mut rt, rx) = finder_during_sweep();
    rt.update(|s, tx| s.sync(0, tx));
    settle(&mut rt);
    assert_eq!(
        rt.state.entries()[0].id.as_deref(),
        Some(key(&rt.state, 0, "build").as_str())
    );
    press(&mut rt, Key::Enter);
    assert!(rx[1].try_iter().any(
        |c| matches!(c, HostCommand::Navigate { session, window, .. }
        if session == "other" && window.as_deref() == Some("build"))
    ));
}

#[test]
fn a_finder_press_never_opens_the_terminal_that_moved_under_it() {
    let (mut rt, rx) = finder_during_sweep();
    let first = format!("entry:{}", key(&rt.state, 1, "build"));
    let [x, y, w, h] = rect(&rt, &first);
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_down(x, y);
    settle(&mut rt);
    rt.update(|s, tx| s.sync(0, tx));
    settle(&mut rt);
    let replacement = format!("entry:{}", key(&rt.state, 0, "build"));
    let [left, top, w, h] = rect(&rt, &replacement);
    assert!((left..left + w).contains(&x) && (top..top + h).contains(&y));
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(
        !rx[0]
            .try_iter()
            .any(|c| matches!(c, HostCommand::Navigate { .. }))
    );
    assert!(rt.state.panel.is_some() || rt.state.active == 1);
}

#[test]
fn finder_follows_a_host_wake_and_refuses_the_vanished_row_and_stale_click() {
    let (mut ws, rx) = fixture();
    ws.set_tab_position(TabPosition::ByState);
    ws.switch_or_find();
    let target = key(&ws, 1, "build");
    let rows = ws.entries();
    let index = rows
        .iter()
        .position(|e| e.id.as_deref() == Some(&target))
        .unwrap();
    let stale = rows[index].action.clone();
    ws.select_row(index);
    let mut model = ws.hosts[1].model.clone();
    model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    let mut tx = rune::Tx::default();
    *ws.hosts[1].connection.model.lock().unwrap() = model.clone();
    ws.sync(1, &mut tx);
    let new = ws.panel.as_ref().unwrap().selected;
    assert_ne!(new, index);
    assert_eq!(ws.entries()[new].id, rows[index].id);
    model.views.get_mut("other").unwrap().windows.clear();
    *ws.hosts[1].connection.model.lock().unwrap() = model;
    ws.sync(1, &mut tx);
    assert!(new < ws.entries().len(), "another tab took its place");
    ws.submit(&mut tx);
    assert!(ws.panel.is_some());
    ws.perform(stale, &mut tx);
    assert_eq!(ws.active, 0);
    for r in rx {
        assert!(
            !r.try_iter()
                .any(|c| matches!(c, HostCommand::Navigate { .. }))
        );
    }
}

#[test]
fn one_visible_deadline_follows_selection_across_the_end_of_a_hold() {
    let (mut ws, _rx) = fixture();
    ws.set_tab_position(TabPosition::ByState);
    ws.hosts[1]
        .model
        .progress
        .insert("idle".into(), TerminalProgress::Paused(None));
    let stop = Instant::now() - Duration::from_secs(2);
    ws.track_activity_times_at(0, stop);
    ws.switch_or_find();
    let rows = ws.entries();
    let index = rows.iter().position(|e| e.group == "Paused").unwrap();
    ws.select_row(index);
    record(&mut ws, 0, "build", ProgramState::Done, None);
    ws.track_activity_times_at(0, stop);
    assert_eq!(
        ws.poll_terminal_list(stop),
        (false, Some(Duration::from_secs(2)))
    );
    assert_ne!(ws.entries()[index].id, rows[index].id);
    assert_eq!(
        ws.poll_terminal_list(Instant::now()),
        (true, Some(Duration::from_secs(60)))
    );
    assert_eq!(
        ws.entries()[ws.panel.as_ref().unwrap().selected].id,
        rows[index].id
    );
    ws.close_panel(&mut rune::Tx::default());
    ws.toggle_sidebar();
    assert_eq!(ws.poll_terminal_list(Instant::now()), (false, None));
}

#[test]
fn a_sorted_row_opens_its_own_menu_and_closes_only_its_captured_tab() {
    let (mut ws, rx) = fixture();
    ws.set_tab_position(TabPosition::ByState);
    let target = key(&ws, 1, "blocked");
    let mut rt = runtime_at(ws, (1024., 1000.));
    settle(&mut rt);
    secondary_click(&mut rt, &target);
    let tab = rt.state.panel.as_ref().unwrap().tab.as_ref().unwrap();
    assert_eq!(
        (tab.host, tab.session.as_str(), tab.window.as_str()),
        (1, "s", "blocked")
    );
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    let [x, y, ..] = rect(&rt, &target);
    rt.button_down(x + 10., y + 10., rune::PointerButton::Middle);
    rt.button_up(x + 10., y + 10., rune::PointerButton::Middle);
    settle(&mut rt);
    assert!(matches!(&rt.state.panel.as_ref().unwrap().kind,
        PanelKind::Confirm { method, payload, .. } if method == "session.close_window" && payload["window_id"] == "blocked"));
    assert_eq!(rt.state.active, 0);
    for r in rx {
        assert!(
            !r.try_iter()
                .any(|c| matches!(c, HostCommand::Close { .. } | HostCommand::Navigate { .. }))
        );
    }
}

/// REX_276 selects one scene, for example `rail-dark`, `finder-light-min`,
/// `reading-dark`, `filtered-dark-min`, `settings-light` or `machines-light-min`.
#[test]
#[ignore = "run individually with REX_TEST_SNAP_DIR"]
fn by_state_draw() {
    let scene = std::env::var("REX_276").unwrap_or_else(|_| "rail-dark".into());
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let minimum = scene.ends_with("-min");
    let light = scene.contains("-light");
    let size = if minimum { (640., 480.) } else { (1024., 700.) };
    let mut ws = workspace_hosts(8);
    ws.viewport = [size.0, size.1];
    ws.settings.interface.hide_toolbar_buttons = minimum;
    ws.settings.notifications.system_notifications = false;
    ws.window_focused = true;
    let _rx: Vec<_> = (0..8).map(|h| capture_host(&mut ws, h)).collect();
    for (i, label) in [
        "laptop", "build", "staging", "studio", "archive", "runner", "office", "lab",
    ]
    .iter()
    .enumerate()
    {
        ws.settings.hosts[i].label = (*label).into();
        ws.hosts[i].model.connected = !matches!(i, 4 | 6);
        ws.hosts[i].model.activity_reading = i == 7 || scene.starts_with("reading");
    }
    let now = Instant::now();
    use ProgramState::*;
    for (host, id, name, program, state, message, minutes) in [
        (0, "shell", "Notes", "zsh", Idle, "", 0),
        (
            0,
            "review",
            "Review schema",
            "claude",
            Blocked,
            "Run the migration?",
            4,
        ),
        (
            1,
            "tests",
            "Test suite",
            "cargo",
            Error,
            "Check the build log",
            12,
        ),
        (
            2,
            "publish",
            "Publish site",
            "node",
            Working,
            "Bundling assets",
            3,
        ),
        (
            3,
            "backup",
            "Upload archive",
            "rsync",
            Working,
            "Waiting for network",
            6,
        ),
        (
            5,
            "index",
            "Search index",
            "python",
            Done,
            "Indexed 8,120 files",
            145,
        ),
    ] {
        // Fit a representative of every section above the fold at 1024 pt.
        if scene.starts_with("reading") || (scene.starts_with("rail") && id == "tests") {
            continue;
        }
        let m = &mut ws.hosts[host].model;
        if m.sessions.is_empty() {
            m.sessions = vec![session("s")];
            m.sessions[0].label = "Orchard".into();
            m.selected = Some("s".into());
            m.views.insert(
                "s".into(),
                serde_json::from_value(serde_json::json!({
                    "session_id":"s", "label":"Orchard", "revision":1, "active_window_id":id, "windows":[]
                }))
                .unwrap(),
            );
        }
        m.views.get_mut("s").unwrap().windows.push(
            serde_json::from_value(serde_json::json!({
                "window_id":id, "label":name, "focused_block_id":id,
                "layers":[{"kind":"tiled","layout":{"block_id":id},"blocks":[{"block_id":id}]}]
            }))
            .unwrap(),
        );
        let unopened = scene.contains("unopened") && host != 0;
        if unopened {
            m.selected = None;
            m.background_views.insert("s".into());
            let window = &mut m.views.get_mut("s").unwrap().windows[0];
            window.label = Some("Shell".into());
            if id == "tests" {
                window.layers[0].blocks[0].label = Some("DB checks".into());
            }
        } else {
            m.programs.insert(id.into(), program.into());
        }
        if state != Idle {
            let record = StatusRecord {
                state,
                app: (unopened && id != "backup").then(|| program.into()),
                msg: Some(message.into()),
                age: Some(Age {
                    observed: now,
                    initial: Duration::from_secs(minutes * 60),
                    reported: false,
                }),
                kind: (state == Blocked)
                    .then_some(rex_rune::connection::activity::BlockedKind::Question),
                ..Default::default()
            };
            m.activity
                .insert(id.into(), [(String::new(), record)].into());
        }
    }
    ws.hosts[3]
        .model
        .progress
        .insert("backup".into(), TerminalProgress::Paused(Some(62)));
    ws.unseen_done.insert((ws.hosts[5].id, "index".into()));
    let sender = ws.hosts[0].connection.commands.clone();
    let _terminal = framed_terminal(
        &mut ws,
        "shell",
        &sender,
        b"$ git status --short\r\n M docs/schema.md\r\n M src/index.rs\r\n$ ",
    );
    ws.set_tab_position(TabPosition::ByState);
    let mut tx = rune::Tx::default();
    if light {
        ws.set_chrome(ChromeTheme::from_id("catppuccin_latte"), &mut tx);
    }
    if scene.starts_with("settings") {
        ws.perform(Intent::Settings, &mut tx);
        ws.open_section(SettingsSection::Interface);
    }
    let mut rt = studio(ws, size, Env::new(!light, 1.), true);
    settle(&mut rt);
    if scene.starts_with("settings") {
        rt.update(|_, tx| tx.scroll_center("tab-position"));
    } else if scene.starts_with("machines") {
        rt.update(|_, tx| tx.scroll_center("machines"));
    } else if scene.starts_with("finder") || scene.starts_with("filtered") {
        click(&mut rt, "session-search");
        settle(&mut rt);
        if scene.starts_with("filtered") {
            rt.ime(rune::Ime::Commit("migration".into()));
            settle(&mut rt);
            assert_eq!(rt.state.entries().len(), 1);
        }
    }
    settle(&mut rt);
    camera.snap(&mut rt, &scene);
}

#[test]
fn reports_progress_bells_and_completions_have_one_priority_order() {
    use ProgramState::*;
    use TerminalProgress::{Indeterminate, Paused, Set};
    let (mut ws, rx) = fixture();
    let now = Instant::now();
    let key = (ws.hosts[0].id, "build".to_owned());
    for (state, progress, bell, unseen, expected) in [
        (Blocked, Some(Paused(None)), false, false, Section::NeedsYou),
        (Error, Some(Set(Some(15))), false, true, Section::NeedsYou),
        (
            Working,
            Some(TerminalProgress::Error(None)),
            false,
            false,
            Section::NeedsYou,
        ),
        (Working, Some(Paused(None)), true, false, Section::NeedsYou),
        (
            Working,
            Some(Paused(Some(20))),
            false,
            false,
            Section::Paused,
        ),
        (Working, None, false, true, Section::Running),
        (Done, Some(Set(None)), false, true, Section::Running),
        (Idle, Some(Indeterminate), false, false, Section::Running),
        (Done, None, false, false, Section::Done),
        (Idle, None, false, true, Section::Done),
        (Idle, None, false, false, Section::Idle),
    ] {
        record(&mut ws, 0, "build", state, Some(Age::live(now)));
        let model = &mut ws.hosts[0].model;
        model.progress.clear();
        if let Some(p) = progress {
            model.progress.insert("build".into(), p);
        }
        ws.unseen_bells = bell.then(|| key.clone()).into_iter().collect();
        ws.unseen_done = unseen.then(|| key.clone()).into_iter().collect();
        assert_eq!(section(&ws, now), expected, "{state:?} {progress:?}");
        assert_eq!(ws.unseen_bells.contains(&key), bell);
        assert_eq!(ws.unseen_done.contains(&key), unseen);
        ws.settings.notifications.show_in_tabs = false;
        for t in ws.terminals_by_state(now) {
            assert_eq!(t.section, Section::Idle);
            assert!(t.age.is_none() && t.word.is_none() && t.message.is_none());
        }
        ws.settings.notifications.show_in_tabs = true;
    }
    assert!(rx.iter().all(|r| r.is_empty()));
}

#[test]
fn muted_is_silent_only_on_its_own_machine_and_offline_rows_leave() {
    let (mut ws, _rx) = fixture();
    let now = Instant::now();
    record(
        &mut ws,
        0,
        "build",
        ProgramState::Blocked,
        Some(Age::live(now)),
    );
    let tab = ws.tab_target(0, "other", "build").unwrap();
    ws.set_tab_muted(&tab, true);
    let rows = ws.terminals_by_state(now);
    let t = rows
        .iter()
        .find(|t| t.tab.host == 0 && t.tab.id == "build")
        .unwrap();
    assert!(t.muted && t.age.is_none() && t.word.is_none() && t.message.is_none());
    assert_eq!(t.section, Section::Idle);
    let other = rows
        .iter()
        .find(|t| t.tab.host == 1 && t.tab.id == "build")
        .unwrap();
    assert_ne!(other.key(), t.key());
    assert_ne!(other.target(), t.target());
    assert_eq!(other.section, Section::Running);
    ws.hosts[1].model.connected = false;
    assert_eq!(ws.terminals_by_state(now).len(), 6);
}

fn build_name(ws: &Workspace) -> String {
    ws.terminals_by_state(Instant::now())
        .into_iter()
        .find(|t| t.tab.host == 0 && t.tab.id == "build")
        .unwrap()
        .name
}

#[test]
fn cached_names_keep_the_location_until_a_title_or_tab_label_wins() {
    let (mut ws, rx) = fixture();
    let model = &mut ws.hosts[0].model;
    model.background_views.insert("other".into());
    let window = &mut model.views.get_mut("other").unwrap().windows[0];
    window.label = Some("Shell".into());
    let pane = &mut window.layers[0].blocks[0];
    pane.creator_name = Some(rex_rune::connection::activity::TERMINAL.into());
    pane.flavor = Some("com.superlogical.terminal.shell".into());
    pane.label = Some("shell".into());
    assert_eq!(build_name(&ws), "cargo · other-label tab 1");
    assert_eq!(ws.terminal_entries("cargo")[0].label, build_name(&ws));
    assert_eq!(
        ws.terminal_entries("other-label tab 1")[0].label,
        build_name(&ws)
    );
    ws.settings.notifications.show_in_tabs = false;
    assert_eq!(build_name(&ws), "other-label tab 1");
    assert!(ws.terminal_entries("cargo").is_empty());
    ws.settings.notifications.show_in_tabs = true;
    ws.hosts[0].model.views.get_mut("other").unwrap().windows[0].layers[0].blocks[0].label =
        Some("DB checks".into());
    assert_eq!(build_name(&ws), "DB checks · other-label tab 1");
    ws.hosts[0]
        .model
        .titles
        .insert("build".into(), ("Compiler".into(), None));
    assert_eq!(build_name(&ws), "Compiler");
    ws.hosts[0].model.views.get_mut("other").unwrap().windows[0].label = Some("Release".into());
    assert_eq!(build_name(&ws), "Release");
    assert!(rx.iter().all(|r| r.is_empty()));
}

#[test]
fn pane_hints_share_focus_fallback_and_skip_empty_sanitized_names() {
    let (mut ws, _rx) = fixture();
    for label in ["", " \t ", "\u{202e}\u{7}"] {
        let w = &mut ws.hosts[0].model.views.get_mut("other").unwrap().windows[0];
        w.label = None;
        w.layers[0].blocks[0].label = Some(label.into());
        assert_eq!(build_name(&ws), "cargo · other-label tab 1");
    }
    for focus in [None, Some("vanished".into())] {
        let w = &mut ws.hosts[0].model.views.get_mut("other").unwrap().windows[0];
        w.focused_block_id = focus;
        w.layers[0].blocks[0].label = Some(format!(" \u{202e}{}\u{7} ", "界".repeat(49)));
        assert_eq!(
            build_name(&ws),
            format!("{} · other-label tab 1", "界".repeat(48))
        );
    }
}

#[test]
fn a_split_does_not_credit_a_working_app_for_another_panes_progress_or_bell() {
    let (mut ws, rx) = fixture();
    let w = &mut ws.hosts[0].model.views.get_mut("other").unwrap().windows[0];
    w.label = None;
    w.layers[0].blocks.push(
        serde_json::from_value(serde_json::json!({
            "block_id":"review"
        }))
        .unwrap(),
    );
    assert_eq!(build_name(&ws), "cargo · other-label tab 1");
    for (progress, expected) in [
        (TerminalProgress::Error(None), Section::NeedsYou),
        (TerminalProgress::Paused(Some(32)), Section::Paused),
    ] {
        ws.hosts[0].model.progress.insert("review".into(), progress);
        assert_eq!(section(&ws, Instant::now()), expected);
        assert_eq!(build_name(&ws), "other-label tab 1");
    }
    ws.hosts[0].model.progress.clear();
    ws.unseen_bells.insert((ws.hosts[0].id, "build".into()));
    assert_eq!(section(&ws, Instant::now()), Section::NeedsYou);
    assert_eq!(build_name(&ws), "other-label tab 1");
    // A blocked report takes priority even over the bell.
    ws.hosts[0]
        .model
        .activity
        .get_mut("build")
        .unwrap()
        .get_mut("")
        .unwrap()
        .state = ProgramState::Blocked;
    assert_eq!(build_name(&ws), "cargo · other-label tab 1");
    assert!(rx.iter().all(|r| r.is_empty()));
}

#[test]
fn a_split_names_the_reporter_without_promoting_messages_or_muted_activity() {
    let (mut ws, rx) = fixture();
    let m = &mut ws.hosts[0].model;
    let w = &mut m.views.get_mut("other").unwrap().windows[0];
    w.label = None;
    w.layers[0].blocks.push(
        serde_json::from_value(serde_json::json!({
            "block_id":"review", "label":"Unfocused"
        }))
        .unwrap(),
    );
    let done = ws.unseen_done.clone();
    for (app, expected) in [
        (None, "other-label tab 1"),
        (Some("/private/path"), "other-label tab 1"),
        (Some("private\\path"), "other-label tab 1"),
        (Some("Shell"), "other-label tab 1"),
        (Some("  sH\u{202e}eLl\t"), "other-label tab 1"),
        (Some("\u{7}\u{202e}"), "other-label tab 1"),
        (Some("  co\u{202e}de\u{7}x "), "codex · other-label tab 1"),
        (Some("codex"), "codex · other-label tab 1"),
    ] {
        let status = StatusRecord {
            state: ProgramState::Blocked,
            app: app.map(str::to_owned),
            msg: Some("Private details".into()),
            ..Default::default()
        };
        ws.hosts[0]
            .model
            .activity
            .insert("review".into(), [(String::new(), status)].into());
        assert_eq!(build_name(&ws), expected);
    }
    assert_eq!(ws.unseen_done, done);
    let target = ws.tab_target(0, "other", "build").unwrap();
    ws.set_tab_muted(&target, true);
    assert_eq!(build_name(&ws), "other-label tab 1");
    assert!(ws.terminal_entries("codex").is_empty());
    assert!(rx.iter().all(|r| r.is_empty()));
}

#[test]
fn epoch_free_ages_then_server_order_survive_percentage_changes_and_folding() {
    let (mut ws, _rx) = fixture();
    let now = Instant::now();
    for (host, id, days) in [
        (0, "build", 360),
        (1, "build", 300),
        (1, "front", 300),
        (0, "error", 300),
    ] {
        record(
            &mut ws,
            host,
            id,
            ProgramState::Working,
            Some(Age {
                observed: now,
                initial: Duration::from_secs(days * 86400),
                reported: true,
            }),
        );
    }
    for percent in [1, 80] {
        ws.hosts[0]
            .model
            .progress
            .insert("build".into(), TerminalProgress::Set(Some(percent)));
        ws.track_activity_times_at(0, now);
        let rows = ws.terminals_by_state(now);
        let running: Vec<_> = rows
            .iter()
            .filter(|t| t.section == Section::Running)
            .collect();
        assert_eq!(
            running
                .iter()
                .map(|t| (t.tab.host, t.tab.id))
                .collect::<Vec<_>>(),
            [
                (0, "error"),
                (1, "front"),
                (1, "build"),
                (0, "build"),
                (0, "front")
            ]
        );
        assert!(running[3].folded(3));
        assert!(!running[4].folded(4), "the focused terminal stays visible");
    }
}

#[test]
fn acknowledging_a_bell_does_not_restore_the_running_hold() {
    let (mut ws, _rx) = fixture();
    let now = Instant::now();
    ws.track_activity_times_at(0, now);
    record(&mut ws, 0, "build", ProgramState::Idle, None);
    ws.track_activity_times_at(0, now);
    assert_eq!(section(&ws, now), Section::Running);
    ws.ring_bells(0, vec![("other".into(), "build".into())]);
    ws.track_activity(0);
    assert_eq!(section(&ws, now), Section::NeedsYou);
    ws.hosts[0].model.selected = Some("other".into());
    ws.track_activity(0);
    assert!(!ws.bell_on(0, "build"));
    assert_eq!(section(&ws, now + Duration::from_secs(1)), Section::Idle);
}

#[test]
fn a_gap_between_jobs_is_held_once_but_never_across_trouble_pause_or_reconnect() {
    let stop = Instant::now();
    let later = stop + Duration::from_millis(1999);
    for interruption in [
        None,
        Some(TerminalProgress::Paused(None)),
        Some(TerminalProgress::Error(None)),
    ] {
        let (mut ws, _rx) = fixture();
        ws.track_activity_times_at(0, stop);
        record(&mut ws, 0, "build", ProgramState::Done, None);
        ws.track_activity_times_at(0, stop);
        ws.track_activity_times_at(0, later);
        assert_eq!(section(&ws, later), Section::Running);
        assert_eq!(section(&ws, stop + Duration::from_secs(2)), Section::Done);
        if let Some(bar) = interruption {
            ws.hosts[0].model.progress.insert("build".into(), bar);
        } else {
            record(&mut ws, 0, "build", ProgramState::Blocked, None);
        }
        ws.track_activity_times_at(0, later);
        assert_ne!(section(&ws, later), Section::Running);
        ws.hosts[0].model.progress.clear();
        record(&mut ws, 0, "build", ProgramState::Idle, None);
        ws.track_activity_times_at(0, later);
        assert_eq!(section(&ws, later), Section::Idle);
        record(&mut ws, 0, "build", ProgramState::Working, None);
        ws.track_activity_times_at(0, later);
        record(&mut ws, 0, "build", ProgramState::Idle, None);
        ws.hosts[0].model.activity_epoch += 1;
        ws.track_activity_times_at(0, later);
        assert_eq!(section(&ws, later), Section::Idle);
    }
}
