//! M2.7 first piece: independent padding and chrome-only active-pane outlines.
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::{find, panel::SettingsSection, panes};
use rex_rune::{
    connection::Command,
    links::Target,
    settings::{PaneDensity, PaneHeader, typography::SpacingUnit},
};

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
}

fn tap(rt: &mut Runtime<Workspace>, key: &str) {
    rt.update(|_, tx| tx.scroll_center(key));
    settle(rt);
    click(rt, key);
    settle(rt);
}

#[test]
fn independent_padding_controls_save_and_search_uses_the_actual_labels() {
    let mut ws = workspace();
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Terminal);
    let mut rt = runtime(ws);
    tap(&mut rt, "pane-padding-larger");
    assert_eq!(rt.state.settings.padding(), (9., 8.));
    tap(&mut rt, "pane-padding-y-smaller");
    assert_eq!(
        Settings::load(&rt.state.settings_path).unwrap().padding(),
        (9., 7.)
    );
    for (label, section) in [
        ("Horizontal padding", SettingsSection::Terminal),
        ("Vertical padding", SettingsSection::Terminal),
        ("Active pane outline", SettingsSection::Interface),
    ] {
        rt.update(|s, _| {
            s.settings_nav.search.text = label.into();
            s.settings_search_changed();
        });
        let hits = rt.state.settings_nav.hits();
        assert_eq!(hits[0].label, label);
        assert_eq!(hits[0].page, section);
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn outline_control_saves_on_off_and_returns_to_auto_at_both_sizes() {
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("split");
        ws.perform(Intent::Settings, &mut rune::Tx::default());
        let mut rt = runtime_at(ws, size);
        for (label, value) in [("Off", Some(false)), ("On", Some(true)), ("Auto", None)] {
            tap(&mut rt, "active-pane-outline");
            let row = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.role == "menuitem" && e.label.as_deref() == Some(label))
                .unwrap();
            let [x, y, w, h] = row.rect;
            assert!(x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1);
            rt.pointer_down(x + w / 2., y + h / 2.);
            rt.pointer_up(x + w / 2., y + h / 2.);
            settle(&mut rt);
            assert_eq!(
                Settings::load(&rt.state.settings_path)
                    .unwrap()
                    .interface
                    .highlight_active_pane,
                value
            );
            assert!(matches!(
                rt.state.panel.as_ref().map(|p| &p.kind),
                Some(PanelKind::Settings)
            ));
            assert!(host.is_empty() && rt.state.claimed.is_empty());
        }
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn asymmetric_padding_keeps_layout_and_sizes_only_owned_panes() {
    let _families = rune::text::with_families("Inter", "Inter");
    for density in [PaneDensity::Comfortable, PaneDensity::Compact] {
        for foreign_background in [false, true] {
            let (mut ws, host) = tabbed_workspace("split");
            ws.settings.pane_density = density;
            ws.settings.pane_header = PaneHeader::Always;
            if foreign_background {
                ws.term_theme = Some(rex_rune::terminal_theme::TerminalTheme {
                    background: Some(0x331122),
                    ..Default::default()
                });
            }
            ws.settings.terminal.font.line_height = 20;
            ws.settings.terminal.font.spacing = 20;
            ws.settings.terminal.font.spacing_unit = SpacingUnit::Percent;
            let (sender, sent) = flume::unbounded();
            for block in ["block:b", "block:c"] {
                framed_terminal(
                    &mut ws,
                    block,
                    &sender,
                    if foreign_background {
                        b"\x1b]11;#331122\x07$ hello"
                    } else {
                        b"$ hello"
                    },
                );
                ws.terminals[&ws.term_key(block)]
                    .connection
                    .model
                    .lock()
                    .unwrap()
                    .owner = block == "block:b";
            }
            if foreign_background {
                assert_eq!(
                    ws.terminals[&ws.term_key("block:b")].body(&ws.term_colors()),
                    0x331122
                );
            }
            let mut rt = runtime(ws);
            settle(&mut rt);
            let panes_before = [rect(&rt, "pane:block:b"), rect(&rt, "pane:block:c")];
            let grids_before = [rect(&rt, "grid:block:b"), rect(&rt, "grid:block:c")];
            sent.drain();
            host.drain();
            rt.update(|s, _| {
                s.settings.pane_padding = 24.;
                s.settings.interface.pane_padding_vertical = Some(2.);
            });
            settle(&mut rt);
            let cell = rt.state.metrics().cell;
            for (i, block) in ["block:b", "block:c"].iter().enumerate() {
                let grid = rect(&rt, &format!("grid:{block}"));
                let old = grids_before[i];
                assert_eq!(rect(&rt, &format!("pane:{block}")), panes_before[i]);
                assert_eq!(
                    grid,
                    [old[0] + 16., old[1] - 6., old[2] - 32., old[3] + 12.]
                );
                assert_eq!(rt.state.terminals[&rt.state.term_key(block)].rect, grid);
            }
            let grid = rect(&rt, "grid:block:b");
            let commands: Vec<_> = sent.try_iter().collect();
            assert_eq!(commands.len(), 1, "only the owner's new size");
            assert!(
                matches!(&commands[0], HostCommand::Terminal { block, command: Command::Resize(cols, rows, w, h), .. }
                if block == "block:b" && (*cols, *rows, *w, *h) == ((grid[2]/cell.0).floor() as u16, (grid[3]/cell.1).floor() as u16, cell.0.ceil() as u16, cell.1.ceil() as u16))
            );
            assert!(
                host.is_empty() && rt.state.claimed.is_empty(),
                "no input, ownership or shared-layout change"
            );
            std::fs::remove_file(&rt.state.settings_path).ok();
        }
    }
}

#[test]
fn vertical_steps_resize_a_full_screen_terminal() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _host) = tabbed_workspace("single");
    ws.settings.pane_padding = 28.;
    ws.settings.interface.pane_padding_vertical = Some(2.);
    ws.settings.terminal.font.line_height = 20;
    let (sender, _sent) = flume::unbounded();
    let mut terminal = framed_terminal(&mut ws, "block:a", &sender, b"hi");
    terminal.resize(89, 24, 11, 26).unwrap();
    let key = ws.term_key("block:a");
    let t = ws.terminals.get_mut(&key).unwrap();
    {
        let mut model = t.connection.model.lock().unwrap();
        model.owner = true;
        model.frame = Some(std::sync::Arc::new(
            rex_rune::terminal::Renderer::new()
                .unwrap()
                .frame(&terminal)
                .unwrap(),
        ));
    }
    t.refresh();
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Terminal);
    let mut rt = runtime(ws);
    rt.update(|_, tx| tx.scroll_center("pane-padding-y-larger"));
    settle(&mut rt);
    for y in 3..=26 {
        click(&mut rt, "pane-padding-y-larger");
        settle(&mut rt);
        assert_eq!(rt.state.settings.padding(), (28., y as f32));
        assert_eq!(
            rect(&rt, "grid:block:a"),
            // Under the toolbar and the lone pane's header row.
            [28., 40. + 28. + y as f32, 968., 660. - 28. - 2. * y as f32]
        );
        assert_eq!(rt.state.terminals[&key].rect, rect(&rt, "grid:block:a"));
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn asymmetric_grid_mouse_wheel_cursor_links_selection_and_find_agree() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, host) = tabbed_workspace("single");
    ws.settings.pane_padding = 24.;
    ws.settings.interface.pane_padding_vertical = Some(2.);
    ws.settings.terminal.font.line_height = 20;
    ws.settings.terminal.font.spacing = 20;
    ws.settings.terminal.font.spacing_unit = SpacingUnit::Percent;
    let (sender, sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:a", &sender,
        b"\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x1b\\\r\nsecond\r\nthird\x1b[?1000h\x1b[?1006h");
    let mut rt = runtime(ws);
    settle(&mut rt);
    let grid = rect(&rt, "grid:block:a");
    assert_eq!(grid, [24., 70., 976., 628.], "under the lone pane's header");
    let cell = rt.state.metrics().cell;
    // The natural height at the saved size in points, converted to pixels, at +20%.
    let natural =
        (rt.state.settings.font_size * crate::app::platform::fonts::PT_TO_PX * 1.4).ceil();
    assert_eq!(cell.1, (natural * 1.2).ceil());
    let key = rt.state.term_key("block:a");
    let t = &rt.state.terminals[&key];
    assert_eq!(t.index(2.5 * cell.0, 2.5 * cell.1, cell), 82);
    assert_eq!(
        t.link_at(2.5 * cell.0, 0.5 * cell.1, cell, Default::default())
            .unwrap()
            .1
            .target
            .as_str(),
        "https://example.org/"
    );
    let cursor = rect(&rt, "gblock:a/cursor");
    // Rune quantizes drawn text/cursor geometry to 1/64 pt; input uses the exact cell.
    for (actual, expected) in
        cursor
            .into_iter()
            .zip([grid[0] + 5. * cell.0, grid[1] + 2. * cell.1, cell.0, cell.1])
    {
        assert!((actual - expected).abs() < 1. / 64.);
    }
    let (x, y) = (grid[0] + 20.5 * cell.0, grid[1] + 2.5 * cell.1);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    let events: Vec<_> = sent.try_iter().collect();
    assert_eq!(events.len(), 2);
    for (event, action) in events.iter().zip(["press", "release"]) {
        assert!(
            matches!(event, HostCommand::Terminal { command: Command::Mouse(p), .. }
            if p["action"] == action && p["x"] == 20 && p["y"] == 2)
        );
    }
    rt.wheel_event(rune::WheelEvent::new(0., -cell.1).at(x, y));
    settle(&mut rt);
    let events: Vec<_> = sent.try_iter().collect();
    assert_eq!(events.len(), 1);
    assert!(
        matches!(&events[0], HostCommand::Terminal { command: Command::Wheel(p), .. }
        if p["x"] == 20 && p["y"] == 2)
    );
    rt.update(|s, _| {
        let t = s.terminals.get_mut(&key).unwrap();
        std::sync::Arc::make_mut(t.frame.as_mut().unwrap()).mouse_tracking = false;
    });
    settle(&mut rt);
    let start = (grid[0] + 2.1 * cell.0, grid[1] + 1.5 * cell.1);
    let end = (grid[0] + 6.8 * cell.0, start.1);
    rt.pointer_down(start.0, start.1);
    rt.pointer_move(end.0 - 2., end.1);
    rt.pointer_move(end.0, end.1);
    rt.pointer_up(end.0, end.1);
    settle(&mut rt);
    let events: Vec<_> = sent
        .try_iter()
        .map(|c| match c {
            HostCommand::Terminal {
                command: Command::Selection(input),
                ..
            } => input.at,
            _ => panic!("selection must send no program input or ownership request"),
        })
        .collect();
    assert_eq!(events.first(), Some(&(2, 1)));
    assert_eq!(events.last(), Some(&(6, 1)));
    // Every corner, especially the bottom, must use the vertical inset, not horizontal.
    rt.update(|s, _| {
        s.terminals.get_mut(&key).unwrap().search = Some(rune::TextEdit::default());
    });
    for corner in [
        find::Corner::TopRight,
        find::Corner::BottomRight,
        find::Corner::BottomLeft,
        find::Corner::TopLeft,
    ] {
        rt.update(|s, _| s.terminals.get_mut(&key).unwrap().find.corner = corner);
        settle(&mut rt);
        let pane = find::Pane {
            size: (grid[2], grid[3]),
            cell,
            lowered: false,
        };
        let expected = pane.apron(corner);
        let apron = rect(&rt, &format!("find-apron:block:a:{corner:?}"));
        for (actual, expected) in apron.into_iter().zip([
            grid[0] + expected[0],
            grid[1] + expected[1],
            expected[2],
            expected[3],
        ]) {
            assert!((actual - expected).abs() < 1. / 64.);
        }
        let expected = pane.bar(corner);
        let bar = rect(&rt, "search:block:a");
        for (actual, expected) in bar.into_iter().zip([
            grid[0] + expected[0],
            grid[1] + expected[1],
            expected[2],
            expected[3],
        ]) {
            assert!((actual - expected).abs() < 0.01, "{corner:?}: {bar:?}");
        }
    }
    assert!(host.is_empty() && rt.state.claimed.is_empty());
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn outline_auto_and_explicit_choices_preserve_terminal_content_and_send_nothing() {
    for (tab, density) in [
        ("single", PaneDensity::Comfortable),
        ("split", PaneDensity::Comfortable),
        ("split", PaneDensity::Compact),
    ] {
        let (mut ws, host) = tabbed_workspace(tab);
        ws.settings.pane_density = density;
        let flat = tab == "single" || density == PaneDensity::Compact;
        let block = if tab == "single" {
            "block:a"
        } else {
            "block:b"
        };
        let (sender, sent) = flume::unbounded();
        framed_terminal(&mut ws, block, &sender, b"\x1b[31mred\x1b[0m unchanged");
        let mut rt = runtime(ws);
        settle(&mut rt);
        let content = |rt: &Runtime<Workspace>| {
            rt.elements()
                .into_iter()
                .filter(|e| e.path.contains(&format!("grid:{block}/")))
                .map(|e| (e.key, e.text, e.rect, e.fill, e.text_color, e.opacity))
                .collect::<Vec<_>>()
        };
        let before = content(&rt);
        assert!(!before.is_empty(), "terminal descendants were inspected");
        for choice in [None, Some(false), Some(true)] {
            rt.update(|s, _| s.settings.interface.highlight_active_pane = choice);
            settle(&mut rt);
            assert_eq!(
                panes::outlines(&rt.state, rt.state.model().window().unwrap(), flat),
                choice.unwrap_or(density == PaneDensity::Comfortable) && tab != "single"
            );
            assert_eq!(content(&rt), before, "outline changes only chrome");
            assert!(sent.is_empty() && host.is_empty() && rt.state.claimed.is_empty());
        }
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn compact_outline_overlays_foreign_background_without_changing_content() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, host) = tabbed_workspace("split");
    ws.settings.pane_density = PaneDensity::Compact;
    ws.settings.pane_header = PaneHeader::Hidden;
    ws.term_theme = Some(rex_rune::terminal_theme::TerminalTheme {
        background: Some(0x331122),
        ..Default::default()
    });
    let (sender, sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:b", &sender, b"\x1b]11;#331122\x07unchanged");
    let mut rt = runtime(ws);
    settle(&mut rt);
    let content = |rt: &Runtime<Workspace>| {
        rt.elements()
            .into_iter()
            .filter(|e| e.path.contains("grid:block:b/"))
            .map(|e| (e.key, e.text, e.rect, e.fill, e.text_color, e.opacity))
            .collect::<Vec<_>>()
    };
    let before = content(&rt);
    assert!(!before.is_empty());
    assert_eq!(
        rt.state.terminals[&rt.state.term_key("block:b")].body(&rt.state.term_colors()),
        0x331122
    );
    let grid_before = rect(&rt, "grid:block:b");
    for (outline, drop_hover, visible) in [
        (Some(true), false, true),
        (Some(false), false, false),
        (None, false, false),
        (Some(false), true, true),
    ] {
        rt.update(|s, _| {
            s.settings.interface.highlight_active_pane = outline;
            s.drop_hover = drop_hover.then(|| s.term_key("block:b"));
        });
        settle(&mut rt);
        let elements = rt.elements();
        let ring = elements
            .iter()
            .position(|e| !e.exiting && e.key.as_deref() == Some("pane-outline:block:b"));
        assert_eq!(ring.is_some(), visible);
        if let Some(index) = ring {
            assert_eq!(elements[index].rect, rect(&rt, "pane:block:b"));
            assert!(
                elements
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.path.contains("grid:block:b/"))
                    .all(|(i, _)| i < index),
                "outline paints after terminal descendants"
            );
        }
        assert_eq!(rect(&rt, "grid:block:b"), grid_before);
        assert_eq!(content(&rt), before);
        assert!(sent.is_empty() && host.is_empty() && rt.state.claimed.is_empty());
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// Run alone with REX_TEST_SNAP_DIR; REX_M27_MINIMUM=1 uses 640×480.
#[test]
fn pane_ergonomics_draw() {
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _host) = tabbed_workspace("split");
    let (sender, _sent) = flume::unbounded();
    for block in ["block:b", "block:c"] {
        framed_terminal(
            &mut ws,
            block,
            &sender,
            "┌──────────┐ ██\r\n│ 世界 é  │\r\n└──────────┘\r\n$ cargo test".as_bytes(),
        );
    }
    let size = if std::env::var_os("REX_M27_MINIMUM").is_some() {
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
    camera.snap(&mut rt, "panes-default");
    rt.update(|s, _| {
        s.settings.pane_padding = 24.;
        s.settings.interface.pane_padding_vertical = Some(2.);
        s.settings.terminal.font.line_height = 20;
        s.settings.terminal.font.spacing = 20;
        s.settings.terminal.font.spacing_unit = SpacingUnit::Percent;
    });
    settle(&mut rt);
    camera.snap(&mut rt, "panes-padding-24x2-metrics20");
    rt.update(|s, _| s.settings.interface.highlight_active_pane = Some(false));
    settle(&mut rt);
    camera.snap(&mut rt, "panes-outline-off");
    rt.update(|s, _| {
        s.settings.pane_density = PaneDensity::Compact;
        s.settings.interface.highlight_active_pane = Some(true);
    });
    settle(&mut rt);
    camera.snap(&mut rt, "panes-outline-compact");
    rt.update(|s, _| {
        s.term_theme = Some(rex_rune::terminal_theme::TerminalTheme {
            background: Some(0x331122),
            ..Default::default()
        });
        for block in ["block:b", "block:c"] {
            framed_terminal(
                s,
                block,
                &sender,
                b"\x1b]11;#331122\x07$ custom background\r\nunchanged content",
            );
        }
    });
    settle(&mut rt);
    camera.snap(&mut rt, "panes-outline-compact-foreign");
    rt.update(|s, _| s.settings.interface.highlight_active_pane = Some(false));
    settle(&mut rt);
    camera.snap(&mut rt, "panes-outline-compact-foreign-off");
    rt.update(|s, tx| {
        s.settings.interface.highlight_active_pane = Some(true);
        s.perform(Intent::Settings, tx);
    });
    tap(&mut rt, "active-pane-outline");
    camera.snap(&mut rt, "panes-outline-settings");
    press(&mut rt, Key::Escape);
    tap(&mut rt, "settings-section:terminal");
    rt.update(|_, tx| tx.scroll_center("pane-padding-y-larger"));
    settle(&mut rt);
    camera.snap(&mut rt, "panes-padding-settings");
    std::fs::remove_file(&rt.state.settings_path).ok();
}

fn publish_link_terminal(ws: &mut Workspace) {
    let term = ws.terminals[&ws.term_key("block:a")].connection.clone();
    let host = &ws.hosts[0];
    let mut worker = host.connection.model.lock().unwrap();
    worker.connected = true;
    worker.connection_epoch = host.model.connection_epoch;
    worker.terminals.insert("block:a".into(), term);
}

#[test]
fn app_link_policy_requires_a_click_and_keeps_file_confirmation() {
    use rex_rune::settings::terminal::AppLinks;
    if !crate::app::platform::open::PORTAL_SUPPORTED {
        return;
    }
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws, "block:a", &sender,
        b"\x1b]8;;ssh://demo@example.invalid\x1b\\report.html\x1b]8;;\x1b\\\r\nssh://host\r\n/tmp/report.html",
    );
    publish_link_terminal(&mut ws);
    let mut camera = Camera::new();
    let mut rt =
        super::pane_verb_tests::studio(ws, (640., 480.), Env::new(true, 2.), camera.is_some());
    rt.on_key = Some(crate::app::input::on_window_key);
    settle(&mut rt);
    let grid = rect(&rt, "grid:block:a");
    let cell = rt.state.metrics().cell;
    let click_link = |rt: &mut Runtime<Workspace>, row: f32, ctrl| {
        let (x, y) = (grid[0] + 1.5 * cell.0, grid[1] + (row + 0.5) * cell.1);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
            ctrl,
            ..Mods::default()
        }));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        settle(rt);
    };
    click_link(&mut rt, 0., false);
    assert!(rt.state.panel.is_none() && rt.state.opened_links.is_empty());
    click_link(&mut rt, 0., true);
    assert!(focused(&rt).is_some_and(|p| p.ends_with("cancel-link")));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("ssh://demo@example.invalid"))
    );
    if let Some(camera) = &mut camera {
        camera.snap(&mut rt, "app-link");
    }
    press(&mut rt, Key::Enter);
    assert!(rt.state.panel.is_none() && rt.state.opened_links.is_empty());
    click_link(&mut rt, 0., true);
    press(&mut rt, Key::Tab);
    assert!(focused(&rt).is_some_and(|p| p.ends_with("open-link")));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.opened_links, ["ssh://demo@example.invalid"]);
    click_link(&mut rt, 1., true);
    assert!(rt.state.panel.is_some());
    rt.update(|s, _| s.settings.terminal.links_open_apps = AppLinks::NeverOpen);
    rt.update(|s, tx| s.confirm_link(false, tx));
    click_link(&mut rt, 1., true);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.opened_links.len(), 1);
    rt.update(|s, _| s.settings.terminal.links_open_apps = AppLinks::AlwaysOpen);
    click_link(&mut rt, 1., false);
    assert_eq!(rt.state.opened_links.len(), 1);
    click_link(&mut rt, 1., true);
    assert!(rt.state.panel.is_none());
    assert_eq!(
        rt.state.opened_links,
        ["ssh://demo@example.invalid", "ssh://host"]
    );
    rt.update(|s, _| s.home.endpoint = s.settings.hosts[0].endpoint.clone());
    click_link(&mut rt, 2., true);
    assert!(focused(&rt).is_some_and(|p| p.ends_with("cancel-link")));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("reveal-file"))
    );
    assert_eq!(rt.state.opened_links.len(), 2);
}

#[test]
fn local_file_link_asks_about_the_actual_path_and_defaults_to_cancel() {
    if !crate::app::platform::open::PORTAL_SUPPORTED {
        return;
    }
    let (mut ws, _host) = tabbed_workspace("single");
    ws.home.endpoint = ws.settings.hosts[0].endpoint.clone();
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:a",
        &sender,
        b"Report ready\r\n\x1b]8;;file:///tmp/Build%20report.html\x1b\\View report\x1b]8;;\x1b\\",
    );
    publish_link_terminal(&mut ws);
    let mut camera = Camera::new();
    let mut rt =
        super::pane_verb_tests::studio(ws, (640., 480.), Env::new(true, 2.), camera.is_some());
    rt.on_key = Some(crate::app::input::on_window_key);
    settle(&mut rt);
    let grid = rect(&rt, "grid:block:a");
    let cell = rt.state.metrics().cell;
    let (x, y) = (grid[0] + 1.5 * cell.0, grid[1] + 1.5 * cell.1);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        ctrl: true,
        ..Mods::default()
    }));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1. / 60.);
    // Same label and cells, but the application changed the OSC 8 target.
    let key = rt.state.term_key("block:a");
    let original = rt.state.terminals[&key].frame.clone();
    let term = rt.state.terminals.get_mut(&key).unwrap();
    assert!(term.pressed_link.is_some());
    let frame = std::sync::Arc::make_mut(term.frame.as_mut().unwrap());
    for cell in std::sync::Arc::make_mut(&mut frame.cells[1]) {
        if cell.link.is_some() {
            cell.link = Some("file:///tmp/other.html".into());
        }
    }
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert!(rt.state.panel.is_none());
    rt.state.terminals.get_mut(&key).unwrap().frame = original;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    if let Some(camera) = &mut camera {
        camera.snap(&mut rt, "file-link");
    }
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("/tmp/Build report.html"))
    );
    assert!(focused(&rt).is_some_and(|p| p.ends_with("cancel-link")));
    press(&mut rt, Key::Enter);
    assert!(rt.state.panel.is_none());
    assert!(rt.state.opened_links.is_empty());

    rt.update(|s, _| {
        s.sidebar.set_open(true);
        s.hosts[0]
            .model
            .sessions
            .extend((0..30).map(|i| session(&format!("session-{i}"))));
    });
    settle(&mut rt);
    rt.pointer_move(30., 200.);
    let name = format!("تقرير-{}安全\u{200d}report.html", "report-".repeat(28));
    let path = format!("/{}{}", "long-directory/".repeat(90), name);
    rt.update(|s, _| s.activate_link(&s.term_key("block:a"), Target::LocalPath(path)));
    settle(&mut rt);
    if let Some(camera) = &mut camera {
        camera.snap(&mut rt, "file-link-long");
    }
    let filename = rect(&rt, "file-name");
    let details = rect(&rt, "file-path");
    let open = rect(&rt, "open-link");
    assert!(filename[1] >= 0. && filename[1] + filename[3] <= details[1]);
    assert!(details[1] + details[3] < open[1] && open[1] + open[3] <= 480.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(name.as_str()))
    );
    assert!(rt.elements().iter().any(|e| {
        e.text
            .as_deref()
            .is_some_and(|s| s.contains(r"\u{5b89}\u{5168}\u{200d}report.html"))
    }));
    let sidebar = rt.scroll_offset_f64("sidebar-list").unwrap();
    press(&mut rt, Key::PageDown);
    settle(&mut rt);
    let page = rt.scroll_offset_f64("file-path").unwrap().1;
    assert!(page > 0.);
    press(&mut rt, Key::End);
    settle(&mut rt);
    assert!(rt.scroll_offset_f64("file-path").unwrap().1 > page);
    assert_eq!(rt.scroll_offset_f64("sidebar-list"), Some(sidebar));
    assert!(focused(&rt).is_some_and(|p| p.ends_with("cancel-link")));
    if let Some(camera) = &mut camera {
        camera.snap(&mut rt, "file-link-end");
    }
    press(&mut rt, Key::PageUp);
    settle(&mut rt);
    assert!(rt.scroll_offset_f64("file-path").unwrap().1 > 0.);
    press(&mut rt, Key::Home);
    settle(&mut rt);
    assert_eq!(rt.scroll_offset_f64("file-path").unwrap().1, 0.);
    press(&mut rt, Key::Escape);
    assert!(rt.state.panel.is_none());
}

#[test]
fn local_file_actions_require_the_same_live_local_terminal() {
    if !crate::app::platform::open::PORTAL_SUPPORTED {
        return;
    }
    let dir = crate::app::scratch::Folder::new("links");
    let path = dir.path().canonicalize().unwrap().join("Build report.html");
    std::fs::write(&path, "report").unwrap();
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:a", &sender, b"report");
    publish_link_terminal(&mut ws);
    let key = ws.term_key("block:a");
    let ask =
        |s: &mut Workspace| s.activate_link(&key, Target::LocalPath(path.to_str().unwrap().into()));
    for endpoint in ["ssh://example.invalid", "unix:///tmp/custom.sock"] {
        ws.settings.hosts[0].endpoint = endpoint.into();
        ask(&mut ws);
        assert!(ws.panel.is_none());
    }
    ws.settings.hosts[0].endpoint = ws.home.endpoint.clone();
    ws.settings.hosts[0].shared = Some(rex_rune::settings::SharedLink {
        id: "shared".into(),
        from: "ssh://example.invalid".into(),
    });
    ask(&mut ws);
    assert!(ws.panel.is_none());
    ws.settings.hosts[0].shared = None;
    let mut rt = runtime_at(ws, (640., 480.));
    for reveal in [true, false] {
        rt.update(|s, tx| {
            ask(s);
            assert!(s.panel.is_some());
            // Same block, host and counters, but a different terminal after undo.
            framed_terminal(s, "block:a", &sender, b"replacement");
            publish_link_terminal(s);
            s.confirm_link(reveal, tx);
            assert!(s.downloads.shown.is_empty() && s.opened_links.is_empty());
        });
    }
    rt.update(|s, tx| {
        ask(s);
        assert!(s.panel.is_some());
        s.hosts[0]
            .connection
            .model
            .lock()
            .unwrap()
            .terminals
            .clear();
        s.confirm_link(false, tx);
        assert!(s.opened_links.is_empty());
        publish_link_terminal(s);
    });
    for action in ["cancel", "reveal", "stale", "restore", "open"] {
        rt.update(|s, _| ask(s));
        settle(&mut rt);
        assert!(focused(&rt).is_some_and(|p| p.ends_with("cancel-link")));
        if action == "cancel" {
            press(&mut rt, Key::Escape);
        } else {
            press(&mut rt, Key::Tab);
            assert!(focused(&rt).is_some_and(|p| p.ends_with("reveal-file")));
            if action != "reveal" {
                press(&mut rt, Key::Tab);
                assert!(focused(&rt).is_some_and(|p| p.ends_with("open-link")));
            }
            if action == "stale" {
                rt.update(|s, _| s.hosts[0].model.connection_epoch += 1);
            } else if action == "restore" {
                rt.state.terminals[&key]
                    .connection
                    .model
                    .lock()
                    .unwrap()
                    .restore_generation += 1;
            }
            press(&mut rt, Key::Enter);
            if action == "stale" {
                publish_link_terminal(&mut rt.state);
            }
        }
        assert!(rt.state.panel.is_none());
        assert_eq!(rt.state.opened_links.len(), usize::from(action == "open"));
        assert_eq!(
            rt.state.downloads.shown.len(),
            usize::from(action != "cancel")
        );
        settle(&mut rt);
    }
    assert_eq!(rt.state.opened_links, [path.to_str().unwrap()]);
    assert_eq!(rt.state.downloads.shown, [path]);
}
