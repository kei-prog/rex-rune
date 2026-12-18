//! M2.8 colour only: cached glyphs, unchanged chrome/terminal geometry and input.
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::tab_icon_tests::{element, five_programs, settle};
use super::*;
use crate::app::{
    activity::{PaneProgram, tab_programs},
    program_icons::{all, program_icon, shell},
    tab_icons::*,
    theme::*,
};
use rex_rune::settings::{ChromeTheme, interface::TabIconColor};

const MODES: [TabIconColor; 4] = [
    TabIconColor::Always,
    TabIconColor::ActivePane,
    TabIconColor::ActiveTab,
    TabIconColor::Never,
];

fn glyph_color(rt: &Runtime<Workspace>, key: &str) -> rune::Color {
    let root = element(rt, key);
    rt.elements()
        .iter()
        .find(|e| {
            !e.exiting && e.path.starts_with(&format!("{}/", root.path)) && e.text_color.is_some()
        })
        .unwrap_or_else(|| panic!("no glyph below {key}"))
        .text_color
        .unwrap()
}

#[test]
fn complete_colour_truth_table_and_focused_dedup_fallback_counts() {
    for (mode, expected) in MODES.into_iter().zip([
        [true, true, true, true],
        [false, false, false, true],
        [false, false, true, true],
        [false, false, false, false],
    ]) {
        for ((on_screen, focused), expected) in
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .zip(expected)
        {
            assert_eq!(
                in_color(mode, on_screen, focused),
                expected,
                "{mode:?} {on_screen} {focused}"
            );
        }
    }
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, _) = tabbed_workspace("split");
    five_programs(&mut ws);
    let model = &mut ws.hosts[0].model;
    model.programs.insert("block:d".into(), "bash".into()); // same glyph as focused zsh
    model.programs.insert("block:f".into(), "nvim".into());
    let mut tab = model.views["s"].windows[1].clone();
    for focus in [Some("block:b"), Some("block:e"), None, Some("missing")] {
        tab.focused_block_id = focus.map(str::to_owned);
        for count in [0, 1, 5] {
            let icons = icons_of(&tab_programs(model, &tab), count);
            let first = if focus == Some("block:e") {
                "git"
            } else {
                "shell"
            };
            assert_eq!(
                icons.first().map(|i| i.icon.slug),
                (count > 0).then_some(first)
            );
            let names: std::collections::HashSet<_> = icons.iter().map(|i| i.icon.slug).collect();
            assert_eq!(names.len(), icons.len());
            assert_eq!(icons.len(), if count == 5 { 4 } else { usize::from(count) });
        }
    }
    let named = |name: Option<&str>| PaneProgram {
        name: name.map(str::to_owned),
        executable: None,
        script: None,
    };
    for programs in [
        vec![],
        vec![named(None)],
        vec![named(Some("mystery")), named(Some("zsh"))],
    ] {
        for count in [0, 1, 5] {
            let icons = icons_of(&programs, count);
            assert_eq!(icons.len(), usize::from(count > 0));
            if count > 0 {
                assert!(std::ptr::eq(icons[0].icon, shell()));
            }
        }
    }
}

#[test]
fn modes_change_only_real_glyph_colours_not_geometry_content_or_channels() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        for sidebar in [false, true] {
            for fill in [false, true] {
                for count in [0, 1, 5] {
                    let (mut ws, host) = tabbed_workspace("split");
                    five_programs(&mut ws);
                    ws.settings.interface.tab_icon_count = count;
                    ws.settings.interface.tabs_fill_available_space = fill;
                    ws.settings.vertical_tabs = sidebar;
                    if sidebar {
                        ws.sidebar.toggle();
                    }
                    ws.sync_prefetch();
                    ws.hosts[0].model.progress.insert(
                        "block:c".into(),
                        rex_rune::connection::activity::TerminalProgress::Paused(Some(42)),
                    );
                    let (sender, sent) = flume::unbounded();
                    for block in ["block:b", "block:c"] {
                        framed_terminal(&mut ws, block, &sender, b"\x1b[31mred\x1b[0m unchanged");
                        let t = ws.terminals.get_mut(&ws.term_key(block)).unwrap();
                        t.connection.model.lock().unwrap().owner = block == "block:b";
                    }
                    let mut rt = runtime_at(ws, size);
                    settle(&mut rt);
                    rt.update(|s, _| {
                        for t in s.terminals.values_mut() {
                            t.draw_anyway(
                                std::time::Instant::now() + std::time::Duration::from_secs(60),
                            );
                        }
                    });
                    settle(&mut rt);
                    let before: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
                    // Inter's advances differ from a terminal cell, so the renderer
                    // intentionally emits one text segment per character here.
                    let grid = element(&rt, "grid:block:b");
                    let content: String = before
                        .iter()
                        .filter(|e| e.path.starts_with(&format!("{}/", grid.path)))
                        .filter_map(|e| e.text.as_deref())
                        .collect();
                    assert!(content.starts_with("red unchanged"), "{content:?}");
                    host.drain();
                    sent.drain();
                    for mode in MODES {
                        rt.update(|s, _| s.settings.interface.tab_icon_color = mode);
                        settle(&mut rt);
                        let after: Vec<_> =
                            rt.elements().into_iter().filter(|e| !e.exiting).collect();
                        assert_eq!(before.len(), after.len());
                        for (a, b) in before.iter().zip(&after) {
                            assert_eq!(
                                (
                                    &a.path, &a.key, &a.text, &a.label, &a.help, a.rect, a.fill,
                                    a.opacity
                                ),
                                (
                                    &b.path, &b.key, &b.text, &b.label, &b.help, b.rect, b.fill,
                                    b.opacity
                                ),
                                "{size:?} sidebar={sidebar} fill={fill} count={count} mode={mode:?}"
                            );
                            if !a.path.contains("tab-icon:") && !a.path.contains("pane-icon:") {
                                assert_eq!(a.text_color, b.text_color, "non-icon {}", a.path);
                            }
                        }
                        for (tab, active) in [("split", true), ("single", false)] {
                            let key = if sidebar {
                                format!("sidebar-tab-icon:0:s:{tab}")
                            } else {
                                format!("tab-icon:{tab}")
                            };
                            let tab = rt.state.hosts[0].model.views["s"]
                                .windows
                                .iter()
                                .find(|t| t.window_id.as_deref() == Some(tab))
                                .unwrap();
                            let icons =
                                icons_of(&tab_programs(&rt.state.hosts[0].model, tab), count);
                            assert_eq!(has(&rt, &key), count > 0);
                            for (i, icon) in icons.iter().enumerate() {
                                let expected = match mode {
                                    TabIconColor::Always => icon.icon.tint,
                                    TabIconColor::ActiveTab if active => icon.icon.tint,
                                    TabIconColor::ActivePane if active && i == 0 => icon.icon.tint,
                                    _ => {
                                        if active {
                                            ink()
                                        } else {
                                            muted()
                                        }
                                    }
                                };
                                let key = if i == 0 {
                                    key.clone()
                                } else {
                                    format!("{key}:{i}")
                                };
                                assert_eq!(glyph_color(&rt, &key), rgb(expected));
                            }
                        }
                        assert!(host.is_empty() && sent.is_empty() && rt.state.claimed.is_empty());
                        if !sidebar {
                            assert!(rect(&rt, "title-drag")[2] >= 48.);
                        }
                    }
                    std::fs::remove_file(&rt.state.settings_path).ok();
                }
            }
        }
    }
}

#[test]
fn sidebar_on_screen_requires_host_session_and_window_not_colliding_ids() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (source, _) = tabbed_workspace("split");
    let mut ws = workspace_hosts(2);
    let channels = [capture_host(&mut ws, 0), capture_host(&mut ws, 1)];
    for host in &mut ws.hosts {
        host.model.connected = true;
        host.model.sessions = vec![session("s"), session("other")];
        host.model.selected = Some("s".into());
        for id in ["s", "other"] {
            let mut v = source.hosts[0].model.views["s"].clone();
            v.session_id = Some(id.into());
            host.model.views.insert(id.into(), v);
        }
        host.model.programs.insert("block:b".into(), "git".into());
        host.model.programs.insert("block:c".into(), "nvim".into());
    }
    ws.settings.vertical_tabs = true;
    ws.settings.interface.tab_icon_count = 5;
    if !ws.sidebar.is_open() {
        ws.sidebar.toggle();
    }
    ws.sync_prefetch();
    let mut rt = runtime_at(ws, (1024., 700.));
    settle(&mut rt);
    for rx in &channels {
        rx.drain();
    }
    for mode in MODES {
        rt.update(|s, _| s.settings.interface.tab_icon_color = mode);
        settle(&mut rt);
        for host in 0..2 {
            for session in ["s", "other"] {
                let active = host == 0 && session == "s";
                for (i, name) in ["git", "nvim"].into_iter().enumerate() {
                    let key = format!("sidebar-tab-icon:{host}:{session}:split");
                    let key = if i == 0 { key } else { format!("{key}:{i}") };
                    let colored = match mode {
                        TabIconColor::Always => true,
                        TabIconColor::ActiveTab => active,
                        TabIconColor::ActivePane => active && i == 0,
                        TabIconColor::Never => false,
                    };
                    let color = if colored {
                        program_icon(Some(name), None, None).tint
                    } else if active {
                        ink()
                    } else {
                        muted()
                    };
                    assert_eq!(glyph_color(&rt, &key), rgb(color), "{mode:?} {key}");
                }
            }
        }
        assert!(channels.iter().all(|rx| rx.is_empty()) && rt.state.claimed.is_empty());
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn colour_search_anchored_keyboard_save_relaunch_and_inert_count_preview() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("single");
        let (sender, sent) = flume::unbounded();
        framed_terminal(&mut ws, "block:a", &sender, b"no leaked input");
        ws.perform(Intent::Settings, &mut rune::Tx::default());
        let mut rt = runtime_at(ws, size);
        rt.update(|s, _| {
            s.settings_nav.search.text = "Use colour for tab icons".into();
            s.settings_search_changed();
        });
        let hit = &rt.state.settings_nav.hits()[0];
        assert_eq!(hit.label, "Use colour for tab icons");
        assert_eq!(hit.page, crate::app::panel::SettingsSection::Interface);
        press(&mut rt, Key::Enter);
        settle(&mut rt);
        assert_eq!(
            element(&rt, "tab-icon-color").rect,
            element(&rt, "tab-icon-color").visible
        );
        host.drain();
        sent.drain();
        for (i, mode) in MODES.into_iter().enumerate() {
            click(&mut rt, "tab-icon-color");
            settle(&mut rt);
            assert_eq!(
                rt.state.panel.as_ref().unwrap().anchor_to.as_deref(),
                Some("tab-icon-color")
            );
            let control = rect(&rt, "tab-icon-color");
            let rows: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| !e.exiting && e.role == "menuitem")
                .collect();
            assert_eq!(rows.len(), 4);
            assert_eq!(
                rows.iter()
                    .map(|e| e.label.as_deref().unwrap())
                    .collect::<Vec<_>>(),
                ["Always", "Active pane", "Active tab", "Never"]
            );
            for row in &rows {
                let [x, y, w, h] = row.rect;
                assert!(x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1);
                assert!(x < control[0] + control[2] && x + w > control[0]);
            }
            // The kit preselects the saved choice. Navigate from Never, then from
            // the prior index: exercise real popup key routing, not direct apply.
            let current = if i == 0 { 3 } else { i - 1 };
            for _ in i..current {
                press(&mut rt, Key::Up);
            }
            for _ in current..i {
                press(&mut rt, Key::Down);
            }
            press(&mut rt, Key::Enter);
            settle(&mut rt);
            assert!(matches!(
                rt.state.panel.as_ref().map(|p| &p.kind),
                Some(PanelKind::Settings)
            ));
            assert!(focused(&rt).unwrap().contains("tab-icon-color"));
            assert_eq!(rt.state.settings.interface.tab_icon_color, mode);
            assert_eq!(
                Settings::load(&rt.state.settings_path)
                    .unwrap()
                    .interface
                    .tab_icon_color,
                mode
            );
            assert_eq!(relaunch(&rt.state).settings.interface.tab_icon_color, mode);
            for count in [0, 1, 5] {
                rt.update(|s, tx| {
                    s.settings.interface.tab_icon_count = count;
                    tx.scroll_center("tab-icons-preview");
                });
                settle(&mut rt);
                for (active, key) in [
                    (true, "tab-icons-preview-icon"),
                    (false, "tab-icons-preview-inactive"),
                ] {
                    assert_eq!(has(&rt, key), count > 0);
                    for (j, name) in ["zsh", "claude", "nvim", "git", "cargo"]
                        .into_iter()
                        .take(count as usize)
                        .enumerate()
                    {
                        let key = if j == 0 {
                            key.to_owned()
                        } else {
                            format!("{key}:{j}")
                        };
                        let e = element(&rt, &key);
                        assert_eq!(e.rect, e.visible, "{size:?} {key}");
                        let expected = if in_color(mode, active, j == 0) {
                            program_icon(Some(name), None, None).tint
                        } else if active {
                            ink()
                        } else {
                            muted()
                        };
                        assert_eq!(glyph_color(&rt, &key), rgb(expected));
                    }
                }
                assert!(element(&rt, "tab-icons-preview").inert);
                click(&mut rt, "tab-icons-preview");
                assert!(host.is_empty() && sent.is_empty() && rt.state.claimed.is_empty());
                if count == 0 {
                    assert!(rt.elements().iter().any(|e| e.text.as_deref()
                        == Some("No icons are shown while Show tab icons is 0.")));
                }
            }
            rt.update(|_, tx| tx.scroll_center("tab-icon-color"));
            settle(&mut rt);
        }
        // Escape dismisses just the choice and restores its control.
        click(&mut rt, "tab-icon-color");
        press(&mut rt, Key::Escape);
        settle(&mut rt);
        assert!(focused(&rt).unwrap().contains("tab-icon-color"));
        assert_eq!(
            rt.state.settings.interface.tab_icon_color,
            TabIconColor::Never
        );
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn light_glyph_tint_does_not_overflow_into_another_channel() {
    assert_eq!(glyph_tint(0, false), 0);
    assert_eq!(glyph_tint(0x000001, false), 0x0000ff);
}

/// Actual tab, header and preview surfaces are composited in encoded sRGB.
#[test]
fn glyph_tints_contrast_on_supported_tab_and_preview_surfaces() {
    use rex_rune::color::{contrast, over};
    for chrome in ChromeTheme::all() {
        let p = palette_of(&chrome);
        let overlay = if p.dark { 0xffffff } else { p.ink };
        for (surface, base) in [
            (
                "toolbar",
                p.surface_raised
                    .unwrap_or_else(|| over(overlay, p.ground, 0.055)),
            ),
            ("sidebar", p.sidebar),
            ("header", p.card),
            ("preview", over(overlay, p.popover, 0.04)),
        ] {
            for (state, alpha) in [("plain", 0.), ("hover", 0.05), ("selected", 0.11)] {
                let bg = over(overlay, base, alpha);
                for icon in all() {
                    let fg = glyph_tint(icon.tint, p.dark);
                    assert!(
                        contrast(fg, bg) >= 3.,
                        "{} {surface} {state} {}",
                        chrome.name(),
                        icon.slug
                    );
                }
            }
        }
    }
}

/// Real-font captures are run individually, including all supported chrome palettes.
#[test]
fn tab_icon_colours_draw() {
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _) = tabbed_workspace("split");
    five_programs(&mut ws);
    ws.settings.interface.tab_icon_count = 5;
    let (sender, _) = flume::unbounded();
    for block in ["block:b", "block:c"] {
        framed_terminal(
            &mut ws,
            block,
            &sender,
            b"$ colour is local chrome\r\n\x1b[31mTerminal red stays red.",
        );
    }
    // Both tabs show five distinct cached programs; inactive is a read-only sample.
    let layers = ws.hosts[0].model.views["s"].windows[1].layers.clone();
    ws.hosts[0].model.views.get_mut("s").unwrap().windows[0].layers = layers;
    ws.hosts[0].model.views.get_mut("s").unwrap().windows[0].focused_block_id =
        Some("block:b".into());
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
    for (palette, chrome) in ChromeTheme::all().enumerate() {
        for (mode_id, mode) in MODES.into_iter().enumerate() {
            rt.update(|s, _| {
                s.settings.chrome_theme = chrome.clone();
                s.sync_chrome(&mut rune::Tx::default());
                s.settings.interface.tab_icon_color = mode;
            });
            settle(&mut rt);
            camera.snap(
                &mut rt,
                &format!("palette-{palette}-mode-{mode_id}-toolbar"),
            );
            if mode == TabIconColor::Always {
                let [x, y, w, h] = element(&rt, "tab:single").visible;
                rt.pointer_move(x + w / 2., y + h / 2.);
                settle(&mut rt);
                camera.snap(&mut rt, &format!("palette-{palette}-toolbar-hover"));
                rt.pointer_move(0., 0.);
            }
            rt.update(|s, _| {
                s.settings.vertical_tabs = true;
                s.sidebar.toggle();
            });
            settle(&mut rt);
            camera.snap(
                &mut rt,
                &format!("palette-{palette}-mode-{mode_id}-sidebar"),
            );
            if mode == TabIconColor::Always {
                let [x, y, w, h] = rect(&rt, "sidebar-tab:0:s:single");
                rt.pointer_move(x + w / 2., y + h / 2.);
                settle(&mut rt);
                camera.snap(&mut rt, &format!("palette-{palette}-sidebar-hover"));
                rt.pointer_move(0., 0.);
                rt.update(|s, _| {
                    for (block, program) in ["block:b", "block:c", "block:d", "block:e", "block:f"]
                        .into_iter()
                        .zip(["codex", "opencode", "pi", "ssh", "unknown"])
                    {
                        s.hosts[0]
                            .model
                            .programs
                            .insert(block.into(), program.into());
                    }
                });
                settle(&mut rt);
                camera.snap(&mut rt, &format!("palette-{palette}-remaining-glyphs"));
                rt.update(|s, _| five_programs(s));
            }
            rt.update(|s, _| {
                s.sidebar.toggle();
                s.settings.vertical_tabs = false;
            });
            rt.update(|s, tx| {
                s.perform(Intent::Settings, tx);
                tx.scroll_center("tab-icons-preview");
            });
            settle(&mut rt);
            camera.snap(
                &mut rt,
                &format!("palette-{palette}-mode-{mode_id}-preview"),
            );
            press(&mut rt, Key::Escape);
            settle(&mut rt);
        }
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

fn icon_graphic(rt: &Runtime<Workspace>, key: &str) -> rune::ElementInfo {
    let root = element(rt, key);
    rt.elements()
        .into_iter()
        .find(|e| {
            !e.exiting && e.path.starts_with(&format!("{}/", root.path)) && e.text_color.is_some()
        })
        .unwrap_or_else(|| panic!("no icon below {key}"))
}

fn assert_tile(rt: &Runtime<Workspace>, key: &str, ctx: &str) {
    let icon = icon_graphic(rt, key);
    assert_eq!(icon.rect[2], 17., "expected 17pt tile width ({ctx})");
    assert_eq!(icon.rect[3], 17., "expected 17pt tile height ({ctx})");
    assert_eq!(
        icon.text_color,
        Some(rune::Color::WHITE),
        "expected untinted tile ({ctx})"
    );
}

fn assert_glyph(rt: &Runtime<Workspace>, key: &str, expected: rune::Color, ctx: &str) {
    let icon = icon_graphic(rt, key);
    assert_eq!(icon.rect[2], 13., "expected 13pt glyph width ({ctx})");
    assert_eq!(icon.rect[3], 13., "expected 13pt glyph height ({ctx})");
    assert_eq!(icon.text_color, Some(expected), "glyph colour ({ctx})");
}

#[test]
fn full_colour_tiles_switch_only_coloured_icons_and_keep_layout_local() {
    let _families = rune::text::with_families("Inter", "Inter");
    for sidebar in [false, true] {
        let (mut ws, host) = tabbed_workspace("split");
        ws.hosts[0]
            .model
            .programs
            .insert("block:b".into(), "antigravity".into());
        ws.hosts[0]
            .model
            .programs
            .insert("block:c".into(), "claude".into());
        ws.hosts[0]
            .model
            .programs
            .insert("block:a".into(), "claude".into());
        ws.settings.interface.tab_icon_count = 2;
        ws.settings.vertical_tabs = sidebar;
        if sidebar {
            ws.sidebar.toggle();
        }
        ws.sync_prefetch();
        let (sender, sent) = flume::unbounded();
        framed_terminal(&mut ws, "block:b", &sender, b"unchanged");
        let mut rt = runtime_at(ws, (1024., 700.));
        settle(&mut rt);
        let before: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
        host.drain();
        sent.drain();

        for mode in MODES {
            rt.update(|s, _| {
                s.settings.interface.tab_icon_color = mode;
                s.settings.interface.tab_icon_tiles = true;
            });
            settle(&mut rt);
            let after: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
            assert_eq!(before.len(), after.len());
            for (a, b) in before.iter().zip(&after) {
                let is_icon = a.path.contains("tab-icon:") || a.path.contains("pane-icon:");
                if !is_icon {
                    assert_eq!(
                        (&a.path, &a.key, &a.text, a.rect, a.text_color),
                        (&b.path, &b.key, &b.text, b.rect, b.text_color),
                        "non-icon {mode:?} sidebar={sidebar} {}",
                        a.path
                    );
                }
            }
            for (tab, active, count) in [("split", true, 2usize), ("single", false, 1usize)] {
                let base = if sidebar {
                    format!("sidebar-tab-icon:0:s:{tab}")
                } else {
                    format!("tab-icon:{tab}")
                };
                for i in 0..count {
                    let key = if i == 0 {
                        base.clone()
                    } else {
                        format!("{base}:{i}")
                    };
                    let ctx = format!("{mode:?} sidebar={sidebar} {key}");
                    if in_color(mode, active, i == 0) {
                        assert_tile(&rt, &key, &ctx);
                    } else {
                        assert_glyph(&rt, &key, rgb(if active { ink() } else { muted() }), &ctx);
                    }
                }
            }
            // Pane headers follow the same rule.
            for (block, focused) in [("block:b", true), ("block:c", false)] {
                let key = format!("pane-icon:{block}");
                let ctx = format!("{mode:?} sidebar={sidebar} {key}");
                if in_color(mode, focused, true) {
                    assert_tile(&rt, &key, &ctx);
                } else {
                    assert_glyph(&rt, &key, rgb(if focused { ink() } else { muted() }), &ctx);
                }
            }
            assert!(host.is_empty() && sent.is_empty() && rt.state.claimed.is_empty());
        }
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn full_colour_tiles_settings_search_toggle_save_and_preview() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, host) = tabbed_workspace("single");
    ws.settings.interface.tab_icon_color = TabIconColor::Always;
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.update(|s, _| {
        s.settings_nav.search.text = "Full-colour tab icons".into();
        s.settings_search_changed();
    });
    let hit = &rt.state.settings_nav.hits()[0];
    assert_eq!(hit.label, "Full-colour tab icons");
    assert_eq!(hit.page, crate::app::panel::SettingsSection::Interface);
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    host.drain();

    // Off by default: preview draws tinted glyph.
    assert!(!rt.state.settings.interface.tab_icon_tiles);
    rt.update(|_, tx| tx.scroll_center("tab-icons-preview"));
    settle(&mut rt);
    assert_glyph(
        &rt,
        "tab-icons-preview-icon",
        rgb(shell().tint),
        "default preview",
    );

    // Toggle on: persists to disk, survives relaunch, and preview draws full-colour tiles.
    rt.update(|_, tx| tx.scroll_center("tab-icon-tiles"));
    settle(&mut rt);
    click(&mut rt, "tab-icon-tiles");
    settle(&mut rt);
    assert!(rt.state.settings.interface.tab_icon_tiles);
    assert!(
        Settings::load(&rt.state.settings_path)
            .unwrap()
            .interface
            .tab_icon_tiles
    );
    assert!(relaunch(&rt.state).settings.interface.tab_icon_tiles);

    rt.update(|_, tx| tx.scroll_center("tab-icons-preview"));
    settle(&mut rt);
    assert_tile(&rt, "tab-icons-preview-icon", "active preview tile");
    assert_tile(&rt, "tab-icons-preview-inactive", "inactive preview tile");

    // Toggle back off: omits key from workspace.json and restores tinted glyphs.
    rt.update(|_, tx| tx.scroll_center("tab-icon-tiles"));
    settle(&mut rt);
    click(&mut rt, "tab-icon-tiles");
    settle(&mut rt);
    assert!(!rt.state.settings.interface.tab_icon_tiles);
    let disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert!(disk["interface"].get("tab_icon_tiles").is_none());
    rt.update(|_, tx| tx.scroll_center("tab-icons-preview"));
    settle(&mut rt);
    assert_glyph(
        &rt,
        "tab-icons-preview-icon",
        rgb(shell().tint),
        "restored preview glyph",
    );
    assert!(host.is_empty() && rt.state.claimed.is_empty());
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn full_colour_tiles_fade_in_inactive_headers_and_disconnected_sidebar() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut ws, host) = tabbed_workspace("split");
    ws.hosts[0]
        .model
        .programs
        .insert("block:b".into(), "antigravity".into());
    ws.hosts[0]
        .model
        .programs
        .insert("block:c".into(), "claude".into());
    ws.settings.interface.tab_icon_color = TabIconColor::Always;
    ws.settings.interface.tab_icon_tiles = true;
    ws.settings.interface.fade_inactive_pane_headers = true;
    let (sender, sent) = flume::unbounded();
    for block in ["block:b", "block:c"] {
        framed_terminal(&mut ws, block, &sender, b"unchanged");
    }
    let mut rt = runtime_at(ws, (1024., 700.));
    settle(&mut rt);
    host.drain();
    sent.drain();

    // Focused pane tile stays opaque; unfocused faded header tile dims to 0.85 and restores on hover.
    assert_tile(&rt, "pane-icon:block:b", "focused pane tile");
    assert_eq!(icon_graphic(&rt, "pane-icon:block:b").opacity, 1.);
    assert_tile(&rt, "pane-icon:block:c", "unfocused pane tile");
    assert!((icon_graphic(&rt, "pane-icon:block:c").opacity - 0.85).abs() < 0.02);

    let [x, y, w, h] = rect(&rt, "pane-header:block:c");
    rt.pointer_move(x + w / 2., y + h / 2.);
    settle(&mut rt);
    assert!((icon_graphic(&rt, "pane-icon:block:c").opacity - 1.).abs() < 0.02);

    rt.pointer_move(0., 0.);
    settle(&mut rt);
    assert!((icon_graphic(&rt, "pane-icon:block:c").opacity - 0.85).abs() < 0.02);

    // Disconnected sidebar tab dims its tile to 0.65.
    rt.update(|s, _| {
        s.settings.vertical_tabs = true;
        s.sidebar.toggle();
        s.hosts[0].model.connected = false;
    });
    settle(&mut rt);
    assert_tile(
        &rt,
        "sidebar-tab-icon:0:s:split",
        "disconnected sidebar tile",
    );
    assert!((icon_graphic(&rt, "sidebar-tab-icon:0:s:split").opacity - 0.65).abs() < 0.02);

    assert!(host.is_empty() && sent.is_empty() && rt.state.claimed.is_empty());
    std::fs::remove_file(&rt.state.settings_path).ok();
}
