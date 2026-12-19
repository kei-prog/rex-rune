//! M2.8 first slice: local, default-off toolbar sizing, not tab icon policy.
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::panel::SettingsSection;
use rex_rune::{
    connection::activity::TerminalProgress,
    download::{State, Transfer},
    settings::interface::ToolbarBehavior,
};

fn settle(rt: &mut Runtime<Workspace>) {
    // Layout feedback, then selected-tab reveal on the next layout (as the app polls).
    for _ in 0..3 {
        rt.update(|s, tx| {
            crate::app::poll(s, 0., tx);
        });
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
    }
}

fn element(rt: &Runtime<Workspace>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn extra_tabs(ws: &mut Workspace) {
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    let template = view.windows[0].clone();
    for i in 0..8 {
        let mut tab = template.clone();
        tab.window_id = Some(format!("extra-{i}"));
        tab.label = Some(format!("a-very-long-project-name-and-terminal-{i}"));
        view.windows.push(tab);
    }
}

fn download(ws: &mut Workspace) {
    let mut transfer = Transfer::new(
        1,
        "s".into(),
        "block:b".into(),
        "~/archive.tar.gz".into(),
        std::env::temp_dir(),
        1,
    );
    transfer.name = Some("archive.tar.gz".into());
    transfer.state = State::Receiving {
        received: 42,
        hint: 100,
    };
    ws.hosts[0].model.downloads.push(transfer);
}

fn fill(rt: &mut Runtime<Workspace>, on: bool) {
    rt.update(|s, _| {
        s.settings.interface.tabs_fill_available_space = on;
        s.reveal_tab_again = true;
    });
    settle(rt);
}

fn chrome(rt: &Runtime<Workspace>) -> Vec<[f32; 4]> {
    ["identity", "commands", "new-tab", "settings", "close-app"]
        .map(|key| rect(rt, key))
        .to_vec()
}

#[test]
fn tab_fill_uses_only_spare_width_and_off_restores_baseline() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        for downloading in [false, true] {
            let (mut ws, host) = tabbed_workspace("split");
            let (sender, sent) = flume::unbounded();
            framed_terminal(&mut ws, "block:b", &sender, b"unchanged");
            framed_terminal(&mut ws, "block:c", &sender, b"unchanged");
            // Both an owned pane and a peer-owned pane keep exactly the same grid.
            ws.terminals[&ws.term_key("block:b")]
                .connection
                .model
                .lock()
                .unwrap()
                .owner = true;
            if downloading {
                download(&mut ws);
            }
            let mut rt = runtime_at(ws, size);
            settle(&mut rt);
            assert_eq!(rect(&rt, "tab:single")[2], 96.);
            assert_eq!(rect(&rt, "tab:split")[2], 96.);
            let baseline = [
                rect(&rt, "tab:single"),
                rect(&rt, "tab:split"),
                rect(&rt, "tab-track"),
                rect(&rt, "title-drag"),
            ];
            let controls = chrome(&rt);
            let panes = [
                rect(&rt, "pane:block:b"),
                rect(&rt, "pane:block:c"),
                rect(&rt, "grid:block:b"),
            ];
            let area = rt.state.area;
            let chip = downloading.then(|| rect(&rt, "download-chip"));
            host.try_iter().for_each(drop);
            sent.try_iter().for_each(drop);
            fill(&mut rt, true);
            assert_eq!(chrome(&rt), controls);
            assert_eq!(rect(&rt, "title-drag")[2], 48.);
            assert_eq!(rt.state.area, area);
            assert_eq!(
                [
                    rect(&rt, "pane:block:b"),
                    rect(&rt, "pane:block:c"),
                    rect(&rt, "grid:block:b")
                ],
                panes
            );
            if let Some(before) = chip {
                let after = rect(&rt, "download-chip");
                assert_eq!(&after[1..], &before[1..]);
                assert_eq!(after[0] + after[2] + 6., rect(&rt, "title-drag")[0]);
                assert_eq!(
                    element(&rt, "download-chip").rect,
                    element(&rt, "download-chip").visible
                );
            }
            let strip = rect(&rt, "tabs")[2];
            let expected = ((strip - 2.) / 2.).max(96.);
            for key in ["tab:single", "tab:split"] {
                // Layout rounds edges to device pixels, not the floating-point share.
                assert!(
                    (rect(&rt, key)[2] - expected).abs() <= 1.,
                    "{size:?} {key}: {:?}, expected {expected}",
                    rect(&rt, key)
                );
            }
            assert_eq!(
                rect(&rt, "close-app")[0] + rect(&rt, "close-app")[2],
                size.0
            );
            assert!(host.is_empty() && sent.is_empty() && rt.state.claimed.is_empty());
            fill(&mut rt, false);
            assert_eq!(
                [
                    rect(&rt, "tab:single"),
                    rect(&rt, "tab:split"),
                    rect(&rt, "tab-track"),
                    rect(&rt, "title-drag")
                ],
                baseline
            );
            std::fs::remove_file(&rt.state.settings_path).ok();
        }
    }
}

#[test]
fn tab_fill_handles_one_tab_and_no_session_without_moving_window_controls() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("single");
        ws.hosts[0]
            .model
            .views
            .get_mut("s")
            .unwrap()
            .windows
            .truncate(1);
        let mut rt = runtime_at(ws, size);
        settle(&mut rt);
        let controls = chrome(&rt);
        fill(&mut rt, true);
        assert_eq!(rect(&rt, "tab:single")[2], rect(&rt, "tabs")[2]);
        assert_eq!(rect(&rt, "title-drag")[2], 48.);
        assert_eq!(chrome(&rt), controls);
        assert!(!has(&rt, "next-tabs") && !has(&rt, "previous-tabs"));
        rt.update(|s, _| s.hosts[0].model.selected = None);
        settle(&mut rt);
        assert!(!has(&rt, "tab-track"));
        assert_eq!(chrome(&rt), controls);
        let empty_drag = rect(&rt, "title-drag");
        fill(&mut rt, false);
        assert_eq!(rect(&rt, "title-drag"), empty_drag);
        assert!(host.is_empty());
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn keep_tabs_in_toolbar_reveals_the_selection_even_if_activity_omits_it() {
    use rex_rune::settings::TabPosition;
    for mode in [TabPosition::Sidebar, TabPosition::ByState] {
        let (mut ws, _host) = tabbed_workspace("single");
        extra_tabs(&mut ws);
        ws.set_tab_position(mode);
        ws.settings.interface.sidebar_activity = mode == TabPosition::ByState;
        ws.settings.interface.keep_tabs_in_toolbar = true;
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        assert!(in_view(&rt, "tab:single"));
        rt.update(|s, _| {
            s.hosts[0]
                .model
                .views
                .get_mut("s")
                .unwrap()
                .active_window_id = Some("extra-7".into());
        });
        settle(&mut rt);
        assert!(in_view(&rt, "tab:extra-7"));
        if mode == TabPosition::Sidebar {
            let row = element(&rt, "sidebar-tab:0:s:extra-7");
            assert_eq!(row.visible[3], row.rect[3]);
        } else {
            assert!(rt.state.active_tab_place().is_none());
        }
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn tab_fill_overflow_scroll_reveal_click_and_context_menu() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("single");
        extra_tabs(&mut ws);
        download(&mut ws);
        ws.settings.interface.tabs_fill_available_space = true;
        let (sender, sent) = flume::unbounded();
        framed_terminal(&mut ws, "block:a", &sender, b"no keys");
        let mut rt = runtime_at(ws, size);
        settle(&mut rt);
        assert!(has(&rt, "previous-tabs") && has(&rt, "next-tabs"));
        assert_eq!(rect(&rt, "title-drag")[2], 48.);
        assert_eq!(rect(&rt, "tab:extra-7")[2], 96.);
        let start = rt.state.tab_strip.pos.get()[0];
        click(&mut rt, "next-tabs");
        settle(&mut rt);
        assert!(rt.state.tab_strip.pos.get()[0] > start);
        click(&mut rt, "previous-tabs");
        settle(&mut rt);
        assert_eq!(rt.state.tab_strip.pos.get()[0], start);
        rt.update(|s, _| {
            s.hosts[0]
                .model
                .views
                .get_mut("s")
                .unwrap()
                .active_window_id = Some("extra-7".into())
        });
        settle(&mut rt);
        assert!(rt.state.tab_strip.pos.get()[0] > start);
        let last = element(&rt, "tab:extra-7");
        let strip = rect(&rt, "tabs");
        // At 640 pt with Downloads and a long identity, a whole 96 pt pill cannot
        // fit. Reveal its trailing edge and all the viewport, keeping both arrows.
        assert!((last.visible[2] - strip[2].min(last.rect[2])).abs() <= 0.5);
        assert!((last.rect[0] + last.rect[2] - strip[0] - strip[2]).abs() <= 0.5);
        host.try_iter().for_each(drop);
        sent.try_iter().for_each(drop);
        click(&mut rt, "tab:extra-7");
        secondary_click(&mut rt, "tab:extra-7");
        assert!(matches!(
            rt.state.panel.as_ref().unwrap().kind,
            PanelKind::Window
        ));
        assert_eq!(
            rt.state.panel.as_ref().unwrap().title,
            "a-very-long-project-name-and-terminal-7"
        );
        assert!(
            rt.state
                .entries()
                .iter()
                .any(|e| e.label == "Move left" && e.enabled)
        );
        assert!(
            rt.state
                .entries()
                .iter()
                .any(|e| e.label == "Mute tab" && e.enabled)
        );
        let mute = rt
            .state
            .entries()
            .iter()
            .position(|e| e.label == "Mute tab")
            .unwrap();
        click(&mut rt, &format!("entry:{mute}"));
        assert!(rt.state.tab_muted(0, "extra-7"));
        assert!(rt.state.panel.is_none());
        assert!(sent.is_empty() && rt.state.claimed.is_empty());
        let commands: Vec<_> = host.try_iter().collect();
        assert!(
            matches!(&commands[..], [HostCommand::Visibility(true), HostCommand::Navigate { window: Some(window), .. }] if window == "extra-7"),
            "only visibility and the explicit navigation request"
        );
        settle(&mut rt);
        let [x, y, w, h] = element(&rt, "tab:extra-7").visible;
        rt.secondary_down(x + w / 2., y + h / 2.);
        rt.secondary_up(x + w / 2., y + h / 2.);
        rt.frame(1. / 60.);
        let left = rt
            .state
            .entries()
            .iter()
            .position(|e| e.label == "Move left")
            .unwrap();
        click(&mut rt, &format!("entry:{left}"));
        let commands: Vec<_> = host.try_iter().collect();
        assert!(
            matches!(&commands[..], [HostCommand::Request { method, payload }]
            if method == "session.move_window" && payload["window_id"] == "extra-7"
                && payload["before_window_id"] == "extra-6")
        );
        assert!(sent.is_empty() && rt.state.claimed.is_empty());
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn tab_fill_keeps_labels_status_progress_and_muted_marks() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, _host) = tabbed_workspace("single");
        ws.settings.interface.tabs_fill_available_space = true;
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[0].label = None;
        ws.hosts[0].model.titles.insert(
            "block:a".into(),
            (
                "generated terminal title longer than the available tab width".into(),
                None,
            ),
        );
        ws.hosts[0]
            .model
            .progress
            .insert("block:c".into(), TerminalProgress::Paused(Some(42)));
        let mut rt = runtime_at(ws, size);
        settle(&mut rt);
        assert_eq!(
            element(&rt, "tab:single").label.as_deref(),
            Some("generated terminal title longer than the available tab width")
        );
        assert_eq!(
            element(&rt, "tab-word:split").text.as_deref(),
            Some("Paused 42%")
        );
        assert!(has(&rt, "tab-progress:split"));
        let word = rect(&rt, "tab-word:split");
        let pill = rect(&rt, "tab:split");
        assert!(word[0] >= pill[0] && word[0] + word[2] <= pill[0] + pill[2]);
        rt.update(|s, _| {
            s.settings.generated_titles = true;
            let model = &mut s.hosts[0].model;
            model.titles.remove("block:a");
            model.programs.insert("block:a".into(), "vim".into());
            model.places.insert(
                "block:a".into(),
                rex_rune::connection::titles::Place {
                    cwd: Some("/home/u/rex".into()),
                    home: Some("/home/u".into()),
                    shell: Some(1),
                },
            );
        });
        settle(&mut rt);
        assert_eq!(
            element(&rt, "tab:single").label.as_deref(),
            Some("vim - ~/rex")
        );
        rt.update(|s, _| {
            let target = s.tab_target(0, "s", "single").unwrap();
            s.set_tab_muted(&target, true);
        });
        settle(&mut rt);
        assert!(has(&rt, "tab-muted:single"));
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn tab_fill_respects_toolbar_modes_and_sidebar_placement() {
    let _families = rune::text::with_families("Inter", "Inter");
    for mode in [
        ToolbarBehavior::Always,
        ToolbarBehavior::OnHover,
        ToolbarBehavior::Hidden,
    ] {
        for size in [(1024., 700.), (640., 480.)] {
            for sidebar in [false, true] {
                let (mut ws, host) = tabbed_workspace("single");
                ws.settings.interface.toolbar = mode;
                ws.settings.vertical_tabs = sidebar;
                if sidebar {
                    ws.sidebar.toggle();
                }
                let mut rt = runtime_at(ws, size);
                settle(&mut rt);
                let pane = rect(&rt, "pane:block:a");
                let sidebar_tab = sidebar.then(|| rect(&rt, "sidebar-tab:0:s:single"));
                fill(&mut rt, true);
                assert_eq!(has(&rt, "toolbar"), mode == ToolbarBehavior::Always);
                assert_eq!(rect(&rt, "pane:block:a"), pane);
                assert_eq!(
                    sidebar.then(|| rect(&rt, "sidebar-tab:0:s:single")),
                    sidebar_tab
                );
                if mode != ToolbarBehavior::Always {
                    rt.update(|s, _| s.toggle_toolbar());
                    settle(&mut rt);
                }
                assert!(has(&rt, "toolbar"));
                assert_eq!(has(&rt, "tab-track"), !sidebar);
                assert_eq!(rect(&rt, "pane:block:a"), pane);
                // Nothing the toolbar or tab fill did reaches the host. The fixture's host
                // worker is a real thread that fails to connect at its own pace; when its
                // update lands mid-test with the sidebar listing tabs, the sidebar asks for
                // the sessions' layouts, which is not this test's subject.
                assert!(
                    host.try_iter()
                        .all(|c| matches!(c, HostCommand::PrefetchViews(_)))
                        && rt.state.claimed.is_empty()
                );
                if sidebar {
                    rt.update(|s, tx| s.perform(Intent::Sidebar, tx));
                    settle(&mut rt);
                    assert!(has(&rt, "tab-track"));
                    assert_eq!(rect(&rt, "title-drag")[2], 48.);
                    assert!(rt.state.settings.interface.tabs_fill_available_space);
                }
                std::fs::remove_file(&rt.state.settings_path).ok();
            }
        }
    }
}

#[test]
fn tab_fill_switch_is_searchable_saved_and_local_at_both_sizes() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("split");
        ws.perform(Intent::Settings, &mut rune::Tx::default());
        let mut rt = runtime_at(ws, size);
        rt.update(|s, _| {
            s.settings_nav.search.text = "Tabs fill available space".into();
            s.settings_search_changed();
        });
        let hit = &rt.state.settings_nav.hits()[0];
        assert_eq!(hit.label, "Tabs fill available space");
        assert_eq!(hit.page, SettingsSection::Interface);
        rt.update(|s, tx| {
            s.settings_nav.search.text.clear();
            s.settings_search_changed();
            tx.scroll_center("tabs-fill");
        });
        settle(&mut rt);
        assert_eq!(
            element(&rt, "tabs-fill").rect,
            element(&rt, "tabs-fill").visible
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Horizontal tabs share the available width."))
        );
        for on in [true, false, true] {
            click(&mut rt, "tabs-fill");
            settle(&mut rt);
            assert_eq!(
                Settings::load(&rt.state.settings_path)
                    .unwrap()
                    .interface
                    .tabs_fill_available_space,
                on
            );
        }
        assert!(
            relaunch(&rt.state)
                .settings
                .interface
                .tabs_fill_available_space
        );
        assert!(host.is_empty() && rt.state.claimed.is_empty());
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

/// Run individually with REX_TEST_SNAP_DIR; real fonts must not leak into parallel tests.
#[test]
fn tab_fill_draw() {
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _host) = tabbed_workspace("split");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:b",
        &sender,
        b"$ cargo test\r\nAll tests passed.",
    );
    framed_terminal(
        &mut ws,
        "block:c",
        &sender,
        b"$ tail -f server.log\r\nListening on private socket",
    );
    let size = if std::env::var_os("REX_M28_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    rt.on_key = Some(crate::app::input::on_key);
    settle(&mut rt);
    camera.snap(&mut rt, "tabs-off");
    fill(&mut rt, true);
    camera.snap(&mut rt, "tabs-on");
    rt.update(|s, _| {
        extra_tabs(s);
        download(s);
        s.hosts[0]
            .model
            .progress
            .insert("block:c".into(), TerminalProgress::Paused(Some(42)));
    });
    settle(&mut rt);
    camera.snap(&mut rt, "tabs-overflow-downloads");
    fill(&mut rt, false);
    camera.snap(&mut rt, "tabs-overflow-downloads-off");
    fill(&mut rt, true);
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        tx.scroll_center("tabs-fill");
    });
    settle(&mut rt);
    camera.snap(&mut rt, "tabs-settings");
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// Where the system frames the window (macOS), Rex draws no close button and no resize
/// bands of its own, and the toolbar keeps its other controls inside the window.
#[test]
fn a_window_with_the_systems_frame_has_no_close_button_or_resize_bands_of_rexs() {
    let _families = rune::text::with_families("Inter", "Inter");
    let keys = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .collect()
    };
    let (ws, _host) = tabbed_workspace("split");
    let mut rt = runtime_at(ws, (1024., 700.));
    settle(&mut rt);
    let own = keys(&rt);
    assert!(own.iter().any(|k| k == "close-app"));
    assert_eq!(own.iter().filter(|k| k.starts_with("resize:")).count(), 7);

    rt.update(|s, _| s.own_frame = false);
    settle(&mut rt);
    let system = keys(&rt);
    assert!(
        !system
            .iter()
            .any(|k| k == "close-app" || k == "toolbar-divider")
    );
    assert!(!system.iter().any(|k| k.starts_with("resize:")));
    let settings = rect(&rt, "settings");
    assert!(
        settings[0] + settings[2] <= 1024. - 8.,
        "the last control keeps a margin from the window's edge: {settings:?}"
    );
    // The toolbar still moves the window.
    assert!(system.iter().any(|k| k == "title-drag"));
}

#[test]
fn tab_numbers_show_only_when_enabled_and_precede_the_name() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _host) = tabbed_workspace("single");
    extra_tabs(&mut ws);
    let mut rt = runtime_at(ws, (1024., 700.));
    settle(&mut rt);
    assert!(!has(&rt, "tab-number:extra-0"));
    rt.update(|s, _| {
        s.settings.interface.tab_numbers = true;
        s.reveal_tab_again = true;
    });
    settle(&mut rt);
    assert!(has(&rt, "tab-number:extra-0"));
    assert!(element(&rt, "tab-number:extra-0").rect[0] < element(&rt, "tab-name:extra-0").rect[0]);
}

#[test]
fn selected_tab_follows_title_changes_until_scrolled_away() {
    for (width, pinned) in [(1024., false), (640., false), (1024., true)] {
        let (mut ws, _host) = tabbed_workspace("single");
        extra_tabs(&mut ws);
        let view = ws.hosts[0].model.views.get_mut("s").unwrap();
        for (i, tab) in view.windows.iter_mut().enumerate() {
            tab.label = Some(format!("T{i}"));
        }
        view.active_window_id = Some("extra-7".into());
        let key = if pinned {
            ws.settings.experimental.multi_server_workspaces = true;
            for id in [
                "single", "split", "extra-0", "extra-1", "extra-2", "extra-3", "extra-7",
            ] {
                ws.toggle_pin(&ws.tab_target(0, "s", id).unwrap());
            }
            "pinned-tab:6"
        } else {
            "tab:extra-7"
        };
        if width == 640. {
            download(&mut ws);
        }
        let (sender, _sent) = flume::unbounded();
        framed_terminal(&mut ws, "block:a", &sender, b"example");
        let mut rt = polled_runtime_at(ws, (width, 480.));
        let settle = |rt: &mut Runtime<Workspace>| {
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
        };
        let in_view = |rt: &Runtime<Workspace>| {
            let tab = element(rt, key);
            let room = rect(rt, "tabs")[2];
            assert!(
                (tab.visible[2] - tab.rect[2].min(room)).abs() < 1.,
                "{key} at {width}: {:?}, visible {:?}, room {room}",
                tab.rect,
                tab.visible
            );
        };
        settle(&mut rt);
        in_view(&rt);
        ctrl_shift(&mut rt, 'f');
        let focus = focused(&rt).unwrap();
        assert!(focus.contains("search-field:block:a"));
        let rename = |rt: &mut Runtime<Workspace>, index: usize, title: &str| {
            rt.update(|s, _| {
                let view = s.hosts[0].model.views.get_mut("s").unwrap();
                view.windows[index].label = Some(title.into());
            });
            settle(rt);
        };
        rename(&mut rt, 0, "Building example project 0");
        in_view(&rt);
        rename(&mut rt, 9, "Running integration tests");
        in_view(&rt);
        assert_eq!(focused(&rt).as_ref(), Some(&focus));

        click(&mut rt, "previous-tabs");
        settle(&mut rt);
        let offset = rt.state.tab_strip.pos.get()[0];
        assert!(element(&rt, key).visible[2] < rect(&rt, key)[2]);
        rename(&mut rt, 1, "Another long project title");
        assert_eq!(rt.state.tab_strip.pos.get()[0], offset);
    }
}

fn numbered(ws: &mut Workspace, active: &str) {
    extra_tabs(ws);
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    for (i, tab) in view.windows.iter_mut().enumerate() {
        tab.label = Some(format!("T{i}"));
    }
    view.active_window_id = Some(active.into());
}

fn frames(rt: &mut Runtime<Workspace>, count: usize) {
    for _ in 0..count {
        rt.frame(1. / 60.);
    }
}

fn rename(rt: &mut Runtime<Workspace>, index: usize, title: &str) {
    rt.update(|s, _| {
        let view = s.hosts[0].model.views.get_mut("s").unwrap();
        view.windows[index].label = Some(title.into());
    });
    frames(rt, 60);
}

fn in_view(rt: &Runtime<Workspace>, key: &str) -> bool {
    let tab = element(rt, key);
    (tab.visible[2] - tab.rect[2].min(rect(rt, "tabs")[2])).abs() < 1.
}

/// A pin whose saved session still lists its tab in a stale cached view reads as selected
/// beside the tab itself. The two cannot both fit, and neither may chase the other.
#[test]
fn a_pin_and_its_tab_both_selected_leave_the_strip_at_rest() {
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    ws.settings.experimental.multi_server_workspaces = true;
    let model = &mut ws.hosts[0].model;
    model.sessions.push(session("old"));
    let mut stale = model.views["s"].clone();
    stale
        .windows
        .retain(|w| w.window_id.as_deref() == Some("extra-7"));
    model.views.insert("old".into(), stale);
    ws.settings.pinned_tabs.push(rex_rune::settings::PinnedTab {
        endpoint: ws.settings.hosts[0].endpoint.clone(),
        session: "old".into(),
        window: "extra-7".into(),
        label: "T9".into(),
    });
    let mut rt = polled_runtime_at(ws, (640., 480.));
    rt.check_live_only(false);
    frames(&mut rt, 60);
    let pin = rt.state.settings.pinned_tabs[0].clone();
    assert!(
        rt.state.pin_presentation(&pin).2,
        "the pin reads as selected"
    );
    assert!(has(&rt, "pinned-tab:0") && has(&rt, "tab:extra-7"));
    // Two selected handles must never compete for the same moving highlight.
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| e.key.as_deref() == Some("tab-pill"))
            .count(),
        1
    );
    assert!(rect(&rt, "tabs")[2] < rect(&rt, "tab-names")[2] / 2.);
    rename(&mut rt, 0, "Building example project 0");
    let (offset, commits) = (rt.state.tab_strip.pos.get(), rt.stats.commits);
    for frame in 0..120 {
        rt.frame(1. / 60.);
        assert_eq!(rt.state.tab_strip.pos.get(), offset, "frame {frame}");
    }
    assert_eq!(rt.stats.commits, commits, "a strip at rest draws nothing");
}

#[test]
fn a_hand_scroll_outlasts_title_and_mute_changes_and_paging_back_follows_again() {
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    let mut rt = polled_runtime_at(ws, (1024., 480.));
    rt.check_live_only(false);
    frames(&mut rt, 60);
    let key = "tab:extra-7";
    assert!(in_view(&rt, key));

    // Scrolling by hand redraws nothing: the selected tab only notes where it is.
    click(&mut rt, "previous-tabs");
    rt.frame(1. / 60.);
    let commits = rt.stats.commits;
    frames(&mut rt, 60);
    assert_eq!(rt.stats.commits, commits, "a scroll runs no view");
    let away = rt.state.tab_strip.pos.get()[0];
    assert!(!in_view(&rt, key));
    rename(&mut rt, 1, "Another long project title");
    rt.update(|s, _| {
        let target = s.tab_target(0, "s", "single").expect("a tab");
        s.set_tab_muted(&target, true);
    });
    frames(&mut rt, 60);
    assert!(has(&rt, "tab-muted:single"));
    assert_eq!(
        rt.state.tab_strip.pos.get()[0],
        away,
        "the hand's scroll stays"
    );

    // Back in sight by hand, it follows again: a title before it, its own, a closed tab
    // before it and a move to the front.
    for _ in 0..3 {
        click(&mut rt, "next-tabs");
        frames(&mut rt, 60);
    }
    assert!(in_view(&rt, key));
    rename(&mut rt, 2, "Yet another quite long project title");
    assert!(in_view(&rt, key), "a longer title before it");
    rename(
        &mut rt,
        9,
        "The selected tab's own title, far longer than a tab is wide",
    );
    assert!(in_view(&rt, key), "its own longer title");
    rt.update(|s, _| {
        let view = s.hosts[0].model.views.get_mut("s").unwrap();
        view.windows.remove(0);
    });
    frames(&mut rt, 60);
    assert!(in_view(&rt, key), "a tab before it closed");
    rt.update(|s, _| {
        let tabs = &mut s.hosts[0].model.views.get_mut("s").unwrap().windows;
        tabs.rotate_right(1);
    });
    frames(&mut rt, 60);
    assert_eq!(
        rect(&rt, key)[0],
        rect(&rt, "tabs")[0],
        "moved to the front"
    );
    assert!(in_view(&rt, key));
}

/// The first title that makes the strip overflow brings the paging arrows, which narrow it.
#[test]
fn the_selected_tab_stays_in_view_when_titles_first_overflow_the_strip() {
    for (width, fill, numbers) in [
        (1000., false, false),
        (1000., false, true),
        (1000., true, false),
        (900., false, false),
        (1000., true, true),
        (640., true, true),
    ] {
        let (mut ws, _host) = tabbed_workspace("single");
        let view = ws.hosts[0].model.views.get_mut("s").unwrap();
        let template = view.windows[0].clone();
        for i in 0..3 {
            let mut tab = template.clone();
            tab.window_id = Some(format!("extra-{i}"));
            view.windows.push(tab);
        }
        for (i, tab) in view.windows.iter_mut().enumerate() {
            tab.label = Some(format!("T{i}"));
        }
        view.active_window_id = Some("extra-2".into());
        ws.settings.interface.tabs_fill_available_space = fill;
        ws.settings.interface.tab_numbers = numbers;
        let mut rt = polled_runtime_at(ws, (width, 480.));
        rt.check_live_only(false);
        frames(&mut rt, 60);
        let note = format!("{width} fill {fill} numbers {numbers}");
        assert!(in_view(&rt, "tab:extra-2"), "{note}");
        // At 900 pt the arrows come and go until Rune stops answering (#374): it must stop.
        let commits = rt.stats.commits;
        frames(&mut rt, 60);
        assert_eq!(rt.stats.commits, commits, "{note}: the strip comes to rest");
        let arrows = has(&rt, "previous-tabs");
        for index in 0..3 {
            rename(&mut rt, index, &format!("Building example project {index}"));
            assert!(in_view(&rt, "tab:extra-2"), "{note} after title {index}");
        }
        // Filling tabs share the width instead, until their floors no longer fit.
        if !fill {
            assert!(has(&rt, "previous-tabs"), "{note}");
            assert!(!arrows, "{note}: the strip overflows only now");
        }
    }
}

#[test]
fn a_selected_tab_wider_than_a_narrow_strip_comes_to_rest() {
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    download(&mut ws);
    let mut rt = polled_runtime_at(ws, (640., 480.));
    rt.check_live_only(false);
    frames(&mut rt, 60);
    rename(
        &mut rt,
        9,
        "The selected tab's own title, far longer than a tab is wide",
    );
    assert!(rect(&rt, "tab:extra-7")[2] > rect(&rt, "tabs")[2]);
    assert!(in_view(&rt, "tab:extra-7"));
    let (offset, commits) = (rt.state.tab_strip.pos.get(), rt.stats.commits);
    frames(&mut rt, 120);
    assert_eq!(rt.state.tab_strip.pos.get(), offset);
    assert_eq!(rt.stats.commits, commits, "a strip at rest draws nothing");
}

fn status(
    rt: &mut Runtime<Workspace>,
    block: &str,
    state: rex_rune::connection::activity::ProgramState,
    kind: Option<rex_rune::connection::activity::BlockedKind>,
) {
    use rex_rune::connection::activity::StatusRecord;
    let record = StatusRecord {
        state,
        kind,
        live: true,
        ..Default::default()
    };
    rt.update(|s, _| {
        s.hosts[0]
            .model
            .activity
            .insert(block.into(), [(String::new(), record)].into());
    });
    frames(rt, 60);
}

/// A title that shrinks lets the strip's scroll end move in under the selected tab, which
/// stays where it is on screen. Where it now is in the strip must still be known when the
/// title grows again.
#[test]
fn the_selected_tab_follows_a_title_that_grows_shrinks_and_grows_again() {
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    let mut rt = polled_runtime_at(ws, (1024., 480.));
    frames(&mut rt, 60);
    let key = "tab:extra-7";
    assert!(in_view(&rt, key));
    for (step, title) in [
        "Building example project 0",
        "T1",
        "Building example project 0",
        "T1",
        "A far longer title than the one before it",
    ]
    .into_iter()
    .enumerate()
    {
        rename(&mut rt, 1, title);
        assert!(in_view(&rt, key), "step {step}, after {title:?}");
    }
}

/// A program's status is one change that both widens its tab (a longer word) and narrows
/// the strip (the Activity chip's label grows): the selected tab was in view in the strip
/// as it was, and is brought back into the strip as it now is.
#[test]
fn the_selected_tab_follows_a_status_that_widens_a_tab_and_narrows_the_strip() {
    use rex_rune::connection::activity::{BlockedKind, ProgramState};
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    let mut rt = polled_runtime_at(ws, (1024., 480.));
    frames(&mut rt, 60);
    let key = "tab:extra-7";
    status(&mut rt, "block:b", ProgramState::Error, None);
    assert_eq!(
        rt.state.activity_chip().map(|s| s.label()).as_deref(),
        Some("1 error")
    );
    assert!(in_view(&rt, key));
    let (word, strip) = (rect(&rt, "tab-word:split")[2], rect(&rt, "tabs")[2]);
    status(
        &mut rt,
        "block:b",
        ProgramState::Blocked,
        Some(BlockedKind::Permission),
    );
    assert_eq!(
        rt.state.activity_chip().map(|s| s.label()).as_deref(),
        Some("1 needs you")
    );
    assert!(rect(&rt, "tab-word:split")[2] > word, "the word grew");
    assert!(rect(&rt, "tabs")[2] < strip, "the strip narrowed");
    assert!(in_view(&rt, key));
}

/// Tab `index` with a pane of its own, so its program's status is its alone.
fn own_block(ws: &mut Workspace, index: usize, block: &str) {
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    let tab = serde_json::to_string(&view.windows[index]).unwrap();
    view.windows[index] = serde_json::from_str(&tab.replace("block:a", block)).unwrap();
}

/// A hand scroll left the selected tab cut off at the strip's edge. A status that then moves
/// it and widens the strip a little must not read the old place as in view in the new strip.
#[test]
fn a_status_moves_nothing_when_a_hand_scroll_left_the_selected_tab_clipped() {
    use rex_rune::connection::activity::{BlockedKind::Permission, ProgramState::Blocked};
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-7");
    own_block(&mut ws, 2, "block:x");
    let mut rt = polled_runtime_at(ws, (1035., 480.));
    frames(&mut rt, 60);
    status(&mut rt, "block:b", Blocked, Some(Permission));
    rt.update(|s, _| {
        let view = s.hosts[0].model.views.get_mut("s").unwrap();
        view.active_window_id = Some("extra-4".into());
    });
    frames(&mut rt, 60);
    click(&mut rt, "previous-tabs");
    frames(&mut rt, 60);
    let chip = |rt: &Runtime<Workspace>| rt.state.activity_chip().map(|s| s.label());
    let (tab, strip) = (element(&rt, "tab:extra-4"), rect(&rt, "tabs")[2]);
    assert_eq!(chip(&rt).as_deref(), Some("1 needs you"));
    assert!(
        tab.visible[2] > 0. && tab.visible[2] < tab.rect[2] - 1.,
        "cut off before"
    );
    let offset = rt.state.tab_strip.pos.get()[0];
    status(&mut rt, "block:x", Blocked, Some(Permission));
    assert_eq!(chip(&rt).as_deref(), Some("2 need you"));
    assert!(rect(&rt, "tabs")[2] > strip + 1., "the strip widened");
    assert!(
        rect(&rt, "tab:extra-4")[0] > tab.rect[0] + 1.,
        "the tab moved"
    );
    assert_eq!(rt.state.tab_strip.pos.get()[0], offset);
}

/// The other way round from Error to Blocked: a shorter word moves the selected tab left
/// while a shorter chip widens the strip, from too narrow for the tab to wide enough.
#[test]
fn the_selected_tab_follows_a_status_that_narrows_a_tab_and_widens_the_strip() {
    use rex_rune::connection::activity::{BlockedKind::Permission, ProgramState};
    let (mut ws, _host) = tabbed_workspace("single");
    numbered(&mut ws, "extra-4");
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    view.windows[6].label = Some("The selected tab has a long title of its own here".into());
    let mut rt = polled_runtime_at(ws, (740., 480.));
    frames(&mut rt, 60);
    let key = "tab:extra-4";
    status(&mut rt, "block:b", ProgramState::Blocked, Some(Permission));
    let (tab, strip) = (element(&rt, key), rect(&rt, "tabs")[2]);
    assert!(tab.rect[2] > strip, "wider than the strip");
    assert!(in_view(&rt, key), "as much of it as fits");
    status(&mut rt, "block:b", ProgramState::Error, None);
    assert!(rect(&rt, "tabs")[2] >= tab.rect[2], "it fits now");
    assert!(in_view(&rt, key));
}
