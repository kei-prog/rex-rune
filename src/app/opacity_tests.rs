//! Background opacity (#392): `interface.background_opacity` and
//! `interface.background_opacity_cells`, their Settings rows, the `--background-opacity`
//! override, the drawn alpha (never double blended), the default left as it was and nothing
//! sent to a server.
use super::header_fading_tests::settle;
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::{panel::SettingsSection, theme::palette};
use clap::Parser;
use rex_rune::{settings::ChromeTheme, terminal_theme::TerminalTheme};
use rexrs::api::session::Layer;
use rune::render::cpu_boot::{self, Scene as CpuScene, Target as CpuTarget};
use serde_json::{Value, json};

/// Rasterise the current headless `Runtime` frame through Rune's CPU painter and return
/// straight-RGBA `(r, g, b, a)` (from premultiplied BGRA8) at `(x, y)` in logical points.
fn render_cpu(rt: &Runtime<Workspace>) -> (Vec<u8>, u32, u32) {
    let (wf, hf) = rt.viewport();
    let (w, h) = (wf.round() as u32, hf.round() as u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let scene = CpuScene::new(
        &rt.instances,
        &rt.text.atlas,
        &rt.images,
        (w, h),
        rt.clear_color(),
    );
    assert_eq!(
        scene.needs_gpu(),
        None,
        "opacity scene must paint natively on cpu_boot"
    );
    cpu_boot::paint(&scene, &mut CpuTarget::new(&mut bgra, w, h), 1).expect("cpu_boot paints");
    (bgra, w, h)
}

/// Premultiplied `[r, g, b, a]` bytes at pixel `(x, y)` from a BGRA8 buffer.
fn premul_rgba(bgra: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [bgra[i + 2], bgra[i + 1], bgra[i], bgra[i + 3]]
}

fn assert_alpha_near(actual: [u8; 4], expected_alpha: u8, tol: u8, label: &str) {
    assert!(
        actual[3].abs_diff(expected_alpha) <= tol,
        "{label}: expected alpha ~{expected_alpha} (±{tol}), got premul RGBA {actual:?}"
    );
}

fn assert_premul_rgb_near(actual: [u8; 4], srgb_hex: u32, alpha: f32, tol: u8, label: &str) {
    let expected = [
        ((((srgb_hex >> 16) & 0xff) as f32) * alpha).round() as u8,
        ((((srgb_hex >> 8) & 0xff) as f32) * alpha).round() as u8,
        (((srgb_hex & 0xff) as f32) * alpha).round() as u8,
        (255.0 * alpha).round() as u8,
    ];
    for ch in 0..4 {
        assert!(
            actual[ch].abs_diff(expected[ch]) <= tol,
            "{label}: channel {ch} got {actual:?}, expected {expected:?} (tol {tol})"
        );
    }
}

/// Where a translucent window cannot be drawn (`platform::chrome::TRANSLUCENT_WINDOW`), checks
/// that every pixel of `rt` is opaque and says so, so the test stops there.
fn opaque_where_unoffered(rt: &Runtime<Workspace>) -> bool {
    if crate::app::platform::chrome::TRANSLUCENT_WINDOW {
        return false;
    }
    assert_eq!(rt.state.background_opacity(), 1.);
    let (bgra, _, _) = render_cpu(rt);
    assert!(
        bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
        "drawn opaque where background opacity is not offered"
    );
    true
}

fn press_key_target(rt: &mut Runtime<Workspace>, key: &str) {
    rt.click(key);
    settle(rt);
}

fn disk_json(ws: &Workspace) -> Value {
    serde_json::from_slice(&std::fs::read(&ws.settings_path).unwrap()).unwrap()
}

const CELLS: &str = "Background opacity for coloured cells";

#[test]
fn settings_rows_step_by_five_reset_search_save_locally_and_fit_the_smallest_window() {
    if !crate::app::platform::chrome::TRANSLUCENT_WINDOW {
        let mut rt = runtime(workspace());
        rt.update(|s, tx| {
            s.perform(Intent::Settings, tx);
            s.open_section(SettingsSection::Interface);
        });
        settle(&mut rt);
        assert!(!has(&rt, "background-opacity-smaller"));
        return;
    }
    for size in [(1024., 700.), (640., 480.)] {
        let mut ws = workspace();
        ws.settings.interface.background_opacity = 0.85;
        ws.viewport = [size.0, size.1];
        let mut rt = Runtime::new(ws, view, size, rune::Env::new(true, 1.0));
        rt.update(|s, tx| {
            s.perform(Intent::Settings, tx);
            s.open_section(SettingsSection::Interface);
        });
        settle(&mut rt);
        for key in [
            "background-opacity-smaller",
            "background-opacity-larger",
            "background-opacity-reset",
            "background-opacity-cells",
        ] {
            rt.update(|_, tx| tx.scroll_center(key));
            settle(&mut rt);
            let [x, y, w, h] = rect(&rt, key);
            assert!(w > 0. && h > 0., "{key} visible at {size:?}");
            assert!(
                x >= 0. && x + w <= size.0 + 1.,
                "{key} fits horizontally at {size:?}"
            );
            assert!(
                y >= 0. && y + h <= size.1 + 1.,
                "{key} fits vertically at {size:?}"
            );
        }
    }

    let (ws, sent) = tabbed_workspace("single");
    let mut rt = runtime(ws);
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.open_section(SettingsSection::Interface);
    });
    settle(&mut rt);

    // Opaque by default, with nothing to reset and no coloured-cells row to show.
    assert_eq!(rt.state.background_opacity(), 1.0);
    assert!(!rt.state.window_transparent());
    assert!(!rt.state.settings.interface.background_opacity_cells);
    assert!(!has(&rt, "background-opacity-cells"));
    press_key_target(&mut rt, "background-opacity-reset");
    assert_eq!(rt.state.background_opacity(), 1.0);

    // 100% -> 95% -> 90%, each saved, and the window asked to be transparent.
    press_key_target(&mut rt, "background-opacity-smaller");
    assert!((rt.state.background_opacity() - 0.95).abs() < 1e-5);
    assert!(rt.state.window_transparent());
    press_key_target(&mut rt, "background-opacity-smaller");
    assert!((rt.state.background_opacity() - 0.9).abs() < 1e-5);
    let saved = disk_json(&rt.state);
    assert!(
        (saved["interface"]["background_opacity"].as_f64().unwrap() - 0.9).abs() < 1e-4,
        "saved 0.9 to workspace.json: {saved}"
    );
    assert!(
        (relaunch(&rt.state).background_opacity() - 0.9).abs() < 1e-5,
        "a second launch draws the saved opacity"
    );
    press_key_target(&mut rt, "background-opacity-larger");
    assert!((rt.state.background_opacity() - 0.95).abs() < 1e-5);

    // A value between steps (set in the file) steps from where it is, unrounded, to the
    // next multiple of 5 that way.
    for (saved, down, up) in [
        (0.87, 85, 90),
        (0.849, 80, 85),
        (0.851, 85, 90),
        (0.85, 80, 90),
    ] {
        rt.update(|s, _| s.settings.interface.background_opacity = saved);
        rt.update(|s, tx| s.change_background_opacity(-1, tx));
        assert_eq!(rt.state.background_opacity_percent(), down, "{saved} down");
        rt.update(|s, _| s.settings.interface.background_opacity = saved);
        rt.update(|s, tx| s.change_background_opacity(1, tx));
        assert_eq!(rt.state.background_opacity_percent(), up, "{saved} up");
    }
    // 99.9% reads as 100% but is not opaque: Reset and the coloured-cells row are offered.
    rt.update(|s, _| s.settings.interface.background_opacity = 0.999);
    settle(&mut rt);
    assert_eq!(rt.state.background_opacity_percent(), 100);
    assert!(has(&rt, "background-opacity-cells"));
    press_key_target(&mut rt, "background-opacity-reset");
    assert_eq!(rt.state.background_opacity_setting(), 1.);

    // Stops at 0% and 100%.
    for _ in 0..30 {
        rt.update(|s, tx| s.change_background_opacity(-1, tx));
    }
    assert_eq!(rt.state.background_opacity(), 0.0);
    for _ in 0..30 {
        rt.update(|s, tx| s.change_background_opacity(1, tx));
    }
    assert_eq!(rt.state.background_opacity(), 1.0);
    assert!(
        disk_json(&rt.state)["interface"]
            .get("background_opacity")
            .is_none(),
        "opaque default omitted from workspace.json"
    );

    // Reset returns to 100%.
    rt.update(|s, tx| s.change_background_opacity(-1, tx));
    settle(&mut rt);
    press_key_target(&mut rt, "background-opacity-reset");
    assert_eq!(rt.state.background_opacity(), 1.0);
    assert!(!rt.state.window_transparent());

    // Coloured cells: shown below 100% only, saved only when on.
    rt.update(|s, tx| s.change_background_opacity(-1, tx));
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_center("background-opacity-cells"));
    settle(&mut rt);
    press_key_target(&mut rt, "background-opacity-cells");
    assert!(rt.state.settings.interface.background_opacity_cells);
    assert_eq!(
        disk_json(&rt.state)["interface"]["background_opacity_cells"],
        Value::Bool(true)
    );
    press_key_target(&mut rt, "background-opacity-cells");
    assert!(!rt.state.settings.interface.background_opacity_cells);
    assert!(
        disk_json(&rt.state)["interface"]
            .get("background_opacity_cells")
            .is_none()
    );

    // Settings search finds both rows, the coloured-cells one even while it is not shown.
    rt.update(|s, tx| s.change_background_opacity(0, tx));
    settle(&mut rt);
    rt.update(|s, _| {
        s.settings_nav.search = rune::TextEdit::new("opacity");
        s.settings_search_changed();
    });
    let labels: Vec<&str> = rt
        .state
        .settings_nav
        .hits()
        .iter()
        .map(|r| r.label.as_str())
        .collect();
    assert!(labels.contains(&"Background opacity"), "{labels:?}");
    assert!(labels.contains(&CELLS), "{labels:?}");

    // All of it is this client's: nothing went to the host.
    assert!(sent.try_iter().next().is_none());
}

#[test]
fn rounded_corners_and_opacity_share_one_transparent_window() {
    let mut ws = workspace();
    let corners = crate::app::platform::chrome::ROUND_WINDOW;
    let opacity = crate::app::platform::chrome::TRANSLUCENT_WINDOW;
    assert!(!ws.window_transparent());
    ws.settings.interface.rounded_window_corners = true;
    assert_eq!(ws.window_transparent(), corners);
    ws.settings.interface.background_opacity = 0.8;
    assert_eq!(ws.window_transparent(), corners || opacity);
    // Turning the corners off leaves the window transparent for the opacity.
    ws.settings.interface.rounded_window_corners = false;
    assert_eq!(ws.window_transparent(), opacity);
    let mut tx = rune::Tx::default();
    ws.change_background_opacity(0, &mut tx);
    assert!(!ws.window_transparent());
    // The window is created transparent for either, at launch.
    let mut settings = Settings::default();
    assert!(!crate::app::workspace::transparent_window(&settings, None));
    assert_eq!(
        crate::app::workspace::transparent_window(&settings, Some(0.5)),
        opacity
    );
    settings.interface.background_opacity = 0.5;
    assert!(!crate::app::workspace::transparent_window(
        &settings,
        Some(1.)
    ));
}

#[test]
fn without_a_compositor_the_background_is_drawn_opaque() {
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:a", &sender, b"$ ls");
    ws.settings.interface.background_opacity = 0.5;
    ws.settings.interface.background_opacity_cells = true;
    ws.window_composited = false;
    assert_eq!(ws.background_opacity(), 1.);
    assert!(!ws.term_colors().transparent_cell_bg);
    // The setting is kept: Settings still shows it.
    assert_eq!(ws.background_opacity_percent(), 50);
    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, 1.0));
    rt.set_transparent(true);
    settle(&mut rt);
    let (bgra, _, _) = render_cpu(&rt);
    assert!(
        bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
        "every pixel opaque"
    );
}

#[test]
fn the_default_draws_every_pixel_opaque_and_opacity_sends_nothing() {
    let (mut ws, sent) = tabbed_workspace("split");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:b",
        &sender,
        b"\x1b[48;2;200;40;40m red \x1b[0;7m inverse \x1b[0m plain",
    );
    framed_terminal(&mut ws, "block:c", &sender, b"$ ");
    assert_eq!(ws.background_opacity(), 1.);
    assert!(!ws.window_transparent());
    let colors = ws.term_colors();
    assert!(!colors.transparent_cell_bg);
    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, 1.0));
    settle(&mut rt);
    let (opaque, _, _) = render_cpu(&rt);
    assert!(opaque.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    // A translucent background changes only how this client draws: the theme it declares and
    // every request it makes stay as they were.
    let declared = rt.state.term_colors().background;
    rt.update(|s, tx| {
        s.settings.interface.background_opacity = 0.5;
        s.settings.interface.background_opacity_cells = true;
        tx.instant();
    });
    settle(&mut rt);
    assert_eq!(rt.state.term_colors().background, declared);
    assert!(sent.try_iter().next().is_none());
}

#[test]
fn cli_override_preserves_saved_opacity_until_edited_in_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.json");
    let mut settings = Settings::default();
    settings.interface.background_opacity = 0.75;
    settings.save(&path).unwrap();

    let options = Options::parse_from([
        "rex-rune",
        "--endpoint",
        "unix:///nonexistent/rex-test.sock",
        "--background-opacity",
        "0.5",
    ]);
    let loaded = Settings::load(&path).unwrap();
    let handle = rune::App::new(AppSpec::new("Rex", (1024., 700.), placeholder, view)).handle();
    let ws = Workspace::new(options, loaded, path.clone(), handle, None);
    assert!((ws.background_opacity_setting() - 0.5).abs() < 1e-6);

    let mut rt = runtime(ws);
    // Saving an unrelated setting must not overwrite the saved 0.75 with the launch override.
    rt.update(|s, _| {
        s.sidebar.toggle();
        s.save();
    });
    let on_disk = Settings::load(&path).unwrap();
    assert!(
        (on_disk.interface.background_opacity - 0.75).abs() < 1e-5,
        "unrelated save preserved saved 0.75"
    );
    assert!(
        (rt.state.background_opacity_setting() - 0.5).abs() < 1e-5,
        "active launch keeps 0.5"
    );

    // Explicitly editing in Settings replaces the launch override and persists the new value.
    rt.update(|s, tx| s.change_background_opacity(-1, tx));
    assert!((rt.state.background_opacity_setting() - 0.45).abs() < 1e-5);
    let on_disk = Settings::load(&path).unwrap();
    assert!(
        (on_disk.interface.background_opacity - 0.45).abs() < 1e-5,
        "editing in Settings persisted 0.45"
    );
}

#[test]
fn transparent_window_renders_exact_alpha_without_double_blending() {
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    // The colour the server's default background has, for cells that set it themselves.
    framed_terminal(&mut ws, "block:a", &sender, b"");
    let frame_bg = ws.terminals[&ws.term_key("block:a")]
        .frame
        .as_ref()
        .unwrap()
        .bg;
    let (r, g, b) = (frame_bg >> 16, (frame_bg >> 8) & 0xff, frame_bg & 0xff);
    // Row 0: cols 0..6 explicit red bg (200,40,40), cols 6..12 inverse video, cols 12.. default bg.
    // Row 1: cols 0..6 default, cols 6..12 an explicit background in the default's colour,
    // cols 12..18 inverse video whose block is the default's colour.
    let output = format!(
        "\x1b[48;2;200;40;40m      \x1b[0;7m      \x1b[0m\r\n      \
         \x1b[48;2;{r};{g};{b}m      \x1b[0m\x1b[38;2;{r};{g};{b};7m      \x1b[0m"
    );
    framed_terminal(&mut ws, "block:a", &sender, output.as_bytes());
    ws.settings.interface.background_opacity = 0.5;
    ws.settings.interface.background_opacity_cells = false;
    ws.settings.pane_header = rex_rune::settings::PaneHeader::Hidden;

    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, 1.0));
    rt.set_transparent(true);
    rt.set_srgb_blend(true);
    settle(&mut rt);
    rt.update(|s, _| {
        for t in s.terminals.values_mut() {
            t.draw_anyway(std::time::Instant::now() + std::time::Duration::from_secs(10));
        }
    });
    settle(&mut rt);
    if opaque_where_unoffered(&rt) {
        return;
    }

    let ground = palette().ground; // Midnight #001528
    let (bgra, w, _h) = render_cpu(&rt);

    // 1. Toolbar empty drag space sits on window ground: exact 0.5 alpha (128), NOT double-blended (191).
    let [dx, dy, dw, dh] = rect(&rt, "title-drag");
    let toolbar_px = premul_rgba(&bgra, w, (dx + dw / 2.) as u32, (dy + dh / 2.) as u32);
    assert_premul_rgb_near(toolbar_px, ground, 0.5, 4, "toolbar ground at 50%");

    // 2. Single-pane terminal default background area (empty lower half of grid): exact 0.5 alpha!
    let [gx, gy, gw, gh] = rect(&rt, "grid:block:a");
    let default_px = premul_rgba(&bgra, w, (gx + gw / 2.) as u32, (gy + gh * 0.75) as u32);
    assert_premul_rgb_near(default_px, ground, 0.5, 4, "single pane default bg at 50%");

    // 3. Explicit cell background with background_opacity_cells = false: OPAQUE red (alpha 255).
    let (cw, ch) = rt.state.metrics().cell;
    let red_x = (gx + cw * 2.5) as u32;
    let inv_x = (gx + cw * 8.5) as u32;
    let row0_y = (gy + ch * 0.5) as u32;
    let red_opaque = premul_rgba(&bgra, w, red_x, row0_y);
    assert_premul_rgb_near(
        red_opaque,
        0xc82828,
        1.0,
        4,
        "explicit cell bg opaque when background_opacity_cells is false",
    );

    // 3b. What a cell is drawn with follows what set its background, not its colour: a
    // program's background and inverse video in the default's colour stay opaque.
    let row1_y = (gy + ch * 1.5) as u32;
    let cell = |bgra: &[u8], col: f32| premul_rgba(bgra, w, (gx + cw * col) as u32, row1_y);
    assert_alpha_near(cell(&bgra, 2.5), 128, 4, "default cell at 50%");
    assert_alpha_near(
        cell(&bgra, 8.5),
        255,
        2,
        "explicit default-coloured cell opaque",
    );
    assert_alpha_near(
        cell(&bgra, 14.5),
        255,
        2,
        "inverse default-coloured block opaque",
    );

    // 3c. The tab track and the active tab's pill are as translucent as the window inside
    // their borders.
    let [kx, ky, _, kh] = rect(&rt, "tab-track");
    let track_px = premul_rgba(&bgra, w, (kx + 1.) as u32, (ky + kh / 2.) as u32);
    assert_alpha_near(track_px, 128, 4, "tab track at 50%");
    let pill = rect(&rt, "tab:single");
    let pill_px = premul_rgba(
        &bgra,
        w,
        (pill[0] + 4.) as u32,
        (pill[1] + pill[3] / 2.) as u32,
    );
    assert_premul_rgb_near(
        pill_px,
        palette().surface_active_tab,
        0.5,
        4,
        "active pill at 50%",
    );

    // 4. Enable background_opacity_cells = true: explicit red cell becomes 50% translucent (NOT double-blended!),
    // while inverse video cell stays opaque (255).
    rt.update(|s, tx| {
        s.settings.interface.background_opacity_cells = true;
        tx.instant();
    });
    settle(&mut rt);
    let (bgra, w, _h) = render_cpu(&rt);
    let red_translucent = premul_rgba(&bgra, w, red_x, row0_y);
    assert_premul_rgb_near(
        red_translucent,
        0xc82828,
        0.5,
        4,
        "explicit cell bg translucent at exact 50% when background_opacity_cells is true",
    );
    assert_alpha_near(
        cell(&bgra, 8.5),
        128,
        4,
        "explicit default-coloured cell takes it",
    );
    assert_alpha_near(
        cell(&bgra, 14.5),
        255,
        2,
        "inverse default-coloured block opaque",
    );
    let inv_px = premul_rgba(&bgra, w, inv_x, row0_y);
    assert_alpha_near(
        inv_px,
        255,
        2,
        "inverse video cell stays opaque even when background_opacity_cells is true",
    );

    // 5. Custom terminal theme background different from chrome ground (#336699 vs #001528):
    // pane body replaces ground via SrcAtop with exact 50% alpha and zero colour bleed.
    rt.update(|s, tx| {
        s.term_theme = Some(TerminalTheme {
            background: Some(0x336699),
            ..TerminalTheme::default()
        });
        tx.instant();
    });
    settle(&mut rt);
    let (bgra, w, _h) = render_cpu(&rt);
    let custom_bg_px = premul_rgba(&bgra, w, (gx + gw / 2.) as u32, (gy + gh * 0.75) as u32);
    assert_premul_rgb_near(
        custom_bg_px,
        0x336699,
        0.5,
        4,
        "mismatched terminal theme bg uses SrcAtop at exact 50%",
    );

    // 6. Sidebar in non-classic palette (Catppuccin Mocha: sidebar mantle != ground base):
    // sidebar background has exact mantle colour at 50% alpha (no double-blending).
    rt.update(|s, tx| {
        s.set_chrome(ChromeTheme::from_id("catppuccin_mocha"), tx);
        s.sidebar.set_open(true);
        tx.instant();
    });
    settle(&mut rt);
    let mocha_sidebar = palette().sidebar;
    assert_ne!(
        mocha_sidebar,
        palette().ground,
        "Catppuccin Mocha has distinct sidebar colour"
    );
    let (bgra, w, _h) = render_cpu(&rt);
    let [sx, sy, sw, sh] = rect(&rt, "sidebar");
    // Sample inside the sidebar's lower-left margin (outside panel rows).
    let sidebar_px = premul_rgba(&bgra, w, (sx + 4.) as u32, (sy + sh - 4.) as u32);
    assert_premul_rgb_near(
        sidebar_px,
        mocha_sidebar,
        0.5,
        4,
        "non-classic sidebar uses SrcAtop at exact 50%",
    );
    let _ = sw;

    // 6b. A theme with an opaque raised chip colour draws its chips as glass instead.
    rt.update(|s, tx| {
        s.set_chrome(ChromeTheme::from_id("s2-dark"), tx);
        tx.instant();
    });
    settle(&mut rt);
    assert!(palette().surface_raised.is_some());
    let (bgra, w, _h) = render_cpu(&rt);
    let [ix, iy, _, ih] = rect(&rt, "identity");
    let chip_px = premul_rgba(&bgra, w, (ix + 3.) as u32, (iy + ih / 2.) as u32);
    assert!(
        chip_px[3] < 160,
        "raised chip lets the backdrop through: {chip_px:?}"
    );

    // 7. Resetting to 100% opaque renders full alpha 255 everywhere.
    rt.update(|s, tx| s.change_background_opacity(0, tx));
    rt.set_transparent(false);
    settle(&mut rt);
    let (bgra, w, _h) = render_cpu(&rt);
    let [dx, dy, dw, dh] = rect(&rt, "title-drag");
    let opaque_px = premul_rgba(&bgra, w, (dx + dw / 2.) as u32, (dy + dh / 2.) as u32);
    assert_alpha_near(opaque_px, 255, 1, "opaque window at 100%");
}

#[test]
fn floating_layer_stays_opaque_over_translucent_tiled_pane() {
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:a", &sender, b"tiled");
    framed_terminal(&mut ws, "block:float", &sender, b"floating");
    // Add a floating layer in the centre of the window over the tiled pane.
    let view_model = ws.hosts[0].model.views.get_mut("s").unwrap();
    let floating_layer: Layer = serde_json::from_value(json!({
        "layer_id": "layer:float",
        "kind": "floating",
        "bounds": [0.25, 0.25, 0.5, 0.5],
        "layout": {"block_id": "block:float"},
        "blocks": [{"block_id": "block:float", "label": "float"}]
    }))
    .unwrap();
    view_model.windows[0].layers.push(floating_layer);
    ws.settings.interface.background_opacity = 0.5;
    ws.settings.pane_header = rex_rune::settings::PaneHeader::Hidden;

    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, 1.0));
    rt.set_transparent(true);
    rt.set_srgb_blend(true);
    settle(&mut rt);
    rt.update(|s, _| {
        for t in s.terminals.values_mut() {
            t.draw_anyway(std::time::Instant::now() + std::time::Duration::from_secs(10));
        }
    });
    settle(&mut rt);
    if opaque_where_unoffered(&rt) {
        return;
    }

    let (bgra, w, _h) = render_cpu(&rt);
    // Tiled pane corner outside the floating layer is 50% translucent.
    let [tx, ty, _, th] = rect(&rt, "grid:block:a");
    let tiled_px = premul_rgba(&bgra, w, (tx + 12.) as u32, (ty + th - 12.) as u32);
    assert_alpha_near(tiled_px, 128, 4, "tiled pane behind floating layer at 50%");

    // Floating pane interior stays opaque (255) so tiled text never bleeds through.
    let [fx, fy, fw, fh] = rect(&rt, "grid:block:float");
    let float_px = premul_rgba(&bgra, w, (fx + fw / 2.) as u32, (fy + fh * 0.75) as u32);
    assert_alpha_near(
        float_px,
        255,
        2,
        "floating layer stays opaque over tiled pane",
    );
}

#[test]
fn the_find_apron_hides_cells_and_keeps_the_panes_opacity() {
    let (mut ws, _host) = tabbed_workspace("split");
    let (sender, _sent) = flume::unbounded();
    let row = format!("\x1b[48;2;200;40;40m{}\x1b[0m", "X".repeat(40));
    framed_terminal(&mut ws, "block:b", &sender, row.as_bytes());
    framed_terminal(&mut ws, "block:c", &sender, b"$ ");
    ws.settings.interface.background_opacity = 0.5;
    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, 1.0));
    rt.set_transparent(true);
    rt.update(|s, _| s.open_search());
    settle(&mut rt);
    if opaque_where_unoffered(&rt) {
        return;
    }
    let body = rt.state.terminals[&rt.state.term_key("block:b")].body(&rt.state.term_colors());
    let apron = rt
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("find-apron:block:b"))
        })
        .expect("the apron")
        .rect;
    let (bgra, w, _h) = render_cpu(&rt);
    // Left of the bar, over red cells and their glyphs: the pane's background at 50%, with
    // a little of the bar's shadow on it.
    let px = premul_rgba(
        &bgra,
        w,
        (apron[0] + 1.) as u32,
        (apron[1] + apron[3] / 2.) as u32,
    );
    assert!(
        (124..=150).contains(&px[3]),
        "apron at the pane's opacity: {px:?}"
    );
    let half = |c: u32| ((c & 0xff) as f32 * 0.5).round() as u8;
    assert!(px[0] <= half(body >> 16) + 2, "no red cell shows: {px:?}");
}

#[test]
fn a_slot_header_is_as_translucent_as_its_slot() {
    let (mut ws, _hosts) = super::slots_tests::two_hosts(true, (960., 600.));
    ws.settings.interface.background_opacity = 0.5;
    let mut rt = runtime_at(ws, (960., 600.));
    rt.set_transparent(true);
    rt.update(|s, tx| s.split_workspace(rex_rune::slots::SplitAxis::Horizontal, tx));
    settle(&mut rt);
    if opaque_where_unoffered(&rt) {
        return;
    }
    let (bgra, w, _h) = render_cpu(&rt);
    for slot in 0..2 {
        let [x, y, hw, hh] = rect(&rt, &format!("slot-header:{slot}"));
        // The header's own background, between its picker and its tabs' row end.
        let px = premul_rgba(&bgra, w, (x + hw - 2.) as u32, (y + hh / 2.) as u32);
        assert_alpha_near(px, 128, 4, &format!("slot {slot} header at 50%"));
    }
}

/// Premultiplied RGBA `pixels` over a checkerboard of two known colours, as a compositor would
/// show the window over a desktop, so a capture shows what a translucent background lets through.
fn over_backdrop(pixels: &[u8], width: usize) -> Vec<u8> {
    const SQUARE: usize = 48;
    const LIGHT: [u8; 3] = [0xf2, 0xc1, 0x4e];
    const DARK: [u8; 3] = [0x2e, 0x86, 0xab];
    let mut out = Vec::with_capacity(pixels.len());
    for (i, px) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % width, i / width);
        let back = if (x / SQUARE + y / SQUARE).is_multiple_of(2) {
            LIGHT
        } else {
            DARK
        };
        let rest = 255 - u16::from(px[3]);
        for c in 0..3 {
            let v = u16::from(px[c]) + (u16::from(back[c]) * rest + 127) / 255;
            out.push(v.min(255) as u8);
        }
        out.push(255);
    }
    out
}

/// Real-font frames at 100%, 85% and 50% (85% with coloured cells), over a known backdrop,
/// and the Settings rows at 1024×700 and 640×480. Run alone with `REX_TEST_SNAP_DIR`.
#[test]
#[ignore = "run individually with REX_TEST_SNAP_DIR"]
fn background_opacity_draw() {
    if !crate::app::platform::chrome::TRANSLUCENT_WINDOW {
        return;
    }
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let dir = std::path::PathBuf::from(std::env::var_os("REX_TEST_SNAP_DIR").unwrap());
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let window = |size: (f32, f32)| {
        let (mut ws, host) = tabbed_workspace("split");
        let (sender, _sent) = flume::unbounded();
        framed_terminal(
            &mut ws,
            "block:b",
            &sender,
            b"$ cargo test\r\n3 passed, 0 failed\r\n\x1b[48;2;200;40;40m coloured cells \x1b[0m \x1b[7m inverse \x1b[0m\r\n$ ",
        );
        framed_terminal(
            &mut ws,
            "block:c",
            &sender,
            b"$ cargo run\r\n\r\nListening on localhost:8080",
        );
        ws.viewport = [size.0, size.1];
        let mut rt = Runtime::with_text(
            ws,
            view,
            size,
            rune::Env::new(true, 1.),
            rune::text::TextSystem::new(fonts.files, fonts.families),
        );
        rt.set_transparent(true);
        settle(&mut rt);
        // The host's channel stays open while the window is drawn.
        (rt, host)
    };
    let (mut rt, _host) = window((960., 640.));
    rt.update(|s, _| s.sidebar.set_open(true));
    for (name, opacity, cells) in [
        ("opacity-100", 1., false),
        ("opacity-85", 0.85, false),
        ("opacity-85-cells", 0.85, true),
        ("opacity-50", 0.5, false),
    ] {
        rt.update(|s, tx| {
            s.settings.interface.background_opacity = opacity;
            s.settings.interface.background_opacity_cells = cells;
            tx.instant();
        });
        settle(&mut rt);
        let pixels = camera.snap(&mut rt, name);
        let shown = over_backdrop(&pixels, 960);
        rune::render::write_png(
            &dir.join(format!("{name}-over-backdrop.png")),
            960,
            640,
            &shown,
        )
        .unwrap();
        let alpha = pixels[4 * (639 * 960 + 480) + 3];
        if opacity < 1. {
            assert!(alpha < 255, "{name}: the ground lets the backdrop through");
        } else {
            assert_eq!(alpha, 255, "{name}: opaque");
        }
    }
    let mut shoot = |rt: &mut Runtime<Workspace>, name: &str| {
        let pixels = camera.snap(rt, name);
        let shown = over_backdrop(&pixels, 960);
        rune::render::write_png(
            &dir.join(format!("{name}-over-backdrop.png")),
            960,
            640,
            &shown,
        )
        .unwrap();
    };
    // Find open over the coloured row, at 50%.
    rt.update(|s, _| s.open_search());
    settle(&mut rt);
    shoot(&mut rt, "opacity-50-find");
    // A theme with an opaque raised chip colour, at 50%.
    let (mut rt, _host) = window((960., 640.));
    rt.update(|s, tx| {
        s.settings.interface.background_opacity = 0.5;
        s.set_chrome(rex_rune::settings::ChromeTheme::from_id("s2-dark"), tx);
    });
    settle(&mut rt);
    assert!(palette().surface_raised.is_some());
    shoot(&mut rt, "opacity-50-s2-dark");
    // Two workspace slots, each with its header, at 50%.
    let (mut ws, _hosts) = super::slots_tests::two_hosts(true, (960., 640.));
    ws.settings.interface.background_opacity = 0.5;
    let mut slots = Runtime::with_text(
        ws,
        view,
        (960., 640.),
        rune::Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    slots.set_transparent(true);
    slots.update(|s, tx| s.split_workspace(rex_rune::slots::SplitAxis::Horizontal, tx));
    settle(&mut slots);
    shoot(&mut slots, "opacity-50-slots");
    for (name, size) in [
        ("settings-1024", (1024., 700.)),
        ("settings-640", (640., 480.)),
    ] {
        let (mut rt, _host) = window(size);
        rt.update(|s, tx| {
            s.settings.interface.background_opacity = 0.85;
            s.perform(Intent::Settings, tx);
            s.open_section(SettingsSection::Interface);
        });
        settle(&mut rt);
        rt.update(|_, tx| tx.scroll_center("background-opacity-cells"));
        settle(&mut rt);
        let pixels = camera.snap(&mut rt, name);
        let (w, h) = (size.0 as u32, size.1 as u32);
        let shown = over_backdrop(&pixels, w as usize);
        rune::render::write_png(&dir.join(format!("{name}-over-backdrop.png")), w, h, &shown)
            .unwrap();
    }
}
