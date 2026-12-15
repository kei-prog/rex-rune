//! The window's own buttons in the toolbar, laid out as the desktop's button layout says
//! (#229): which are drawn, at which end, what the window system rules out, and what a
//! press asks of the window.
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::platform::chrome::buttons::{Button, ButtonLayout};
use rex_rune::settings::interface::ToolbarBehavior;
use rune::{WindowActions, WindowManagerState};

const WIDTH: f32 = 1024.;
/// The toolbar's own controls, left to right.
const OWN: [&str; 5] = [
    "toggle-sidebar",
    "identity",
    "commands",
    "new-tab",
    "settings",
];
const WINDOW: [&str; 3] = ["minimize-app", "maximize-app", "close-app"];

/// Frames for the app's own poll to run in, as the window runs it: layout feedback, the
/// active tab's reveal and a hover toolbar's delays.
fn settle(rt: &mut Runtime<Workspace>) {
    rt.poll = Some(crate::app::poll);
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
}

fn window(layout: &str, size: (f32, f32)) -> Runtime<Workspace> {
    let (mut ws, _host) = tabbed_workspace("split");
    ws.window_buttons = ButtonLayout::parse(layout);
    let mut rt = runtime_at(ws, size);
    settle(&mut rt);
    rt
}

fn lay_out(rt: &mut Runtime<Workspace>, layout: &str) {
    let layout = ButtonLayout::parse(layout);
    rt.update(move |s, _| s.window_buttons = layout);
    settle(rt);
}

/// The window buttons drawn, left to right.
fn drawn(rt: &Runtime<Workspace>) -> Vec<&'static str> {
    let mut keys: Vec<_> = WINDOW.into_iter().filter(|key| has(rt, key)).collect();
    keys.sort_by(|a, b| rect(rt, a)[0].total_cmp(&rect(rt, b)[0]));
    keys
}

fn bands(rt: &Runtime<Workspace>) -> Vec<String> {
    let mut bands: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .filter_map(|k| k.strip_prefix("resize:").map(str::to_owned))
        .collect();
    bands.sort();
    bands
}

fn label(rt: &Runtime<Workspace>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.label)
}

/// Every control is drawn whole inside the window, and none overlaps the next.
fn assert_in_order(rt: &Runtime<Workspace>, keys: &[&str], width: f32) {
    let mut end = 0.;
    for key in keys {
        let r = rect(rt, key);
        assert!(r[2] > 0., "{key} is drawn: {r:?}");
        assert!(
            r[0] >= end - 0.5,
            "{key} starts after the one before: {r:?}"
        );
        end = r[0] + r[2];
    }
    assert!(end <= width + 0.5, "{keys:?} end inside the window: {end}");
}

#[test]
fn close_alone_at_the_right_is_the_default_and_gnomes() {
    let (ws, _host) = tabbed_workspace("split");
    assert_eq!(ws.window_buttons, ButtonLayout::CLOSE);
    let mut rt = runtime_at(ws, (WIDTH, 700.));
    settle(&mut rt);
    let before = [
        rect(&rt, "toggle-sidebar"),
        rect(&rt, "identity"),
        rect(&rt, "settings"),
        rect(&rt, "toolbar-divider"),
        rect(&rt, "close-app"),
    ];
    assert_eq!(drawn(&rt), ["close-app"]);
    // What Rex drew before it read a layout: Close takes the corner, 46 pt of the bar.
    assert_eq!(before[4], [WIDTH - 44., 0., 44., 40.]);
    assert_eq!(before[0][0], 8., "the toolbar keeps its left margin");
    assert_eq!(
        bands(&rt),
        [
            "East",
            "North",
            "NorthWest",
            "South",
            "SouthEast",
            "SouthWest",
            "West"
        ],
        "the corner above Close is Close's"
    );
    lay_out(&mut rt, "appmenu:close");
    let after = [
        rect(&rt, "toggle-sidebar"),
        rect(&rt, "identity"),
        rect(&rt, "settings"),
        rect(&rt, "toolbar-divider"),
        rect(&rt, "close-app"),
    ];
    assert_eq!(before, after, "GNOME's default changes nothing");
}

#[test]
fn a_layout_at_the_right_draws_its_buttons_in_the_desktops_order() {
    let mut rt = window("appmenu:minimize,maximize,close", (WIDTH, 700.));
    assert_eq!(drawn(&rt), WINDOW);
    let (minimize, maximize, close) = (
        rect(&rt, "minimize-app"),
        rect(&rt, "maximize-app"),
        rect(&rt, "close-app"),
    );
    assert_eq!(close, [WIDTH - 44., 0., 44., 40.], "Close keeps the corner");
    assert_eq!(maximize, [close[0] - 36., 0., 36., 40.]);
    assert_eq!(minimize, [maximize[0] - 36., 0., 36., 40.]);
    let (settings, divider) = (rect(&rt, "settings"), rect(&rt, "toolbar-divider"));
    assert!(
        settings[0] + settings[2] <= divider[0] && divider[0] + divider[2] <= minimize[0],
        "a divider sets them off from the toolbar's own: {settings:?} {divider:?} {minimize:?}"
    );
    assert!(!has(&rt, "toolbar-divider-left"), "none at the left end");
    assert_eq!(rect(&rt, "toggle-sidebar")[0], 8.);
    assert_in_order(&rt, &[&OWN[..], &WINDOW[..]].concat(), WIDTH);

    lay_out(&mut rt, ":close,maximize,minimize");
    assert_eq!(drawn(&rt), ["close-app", "maximize-app", "minimize-app"]);
    assert_eq!(
        rect(&rt, "minimize-app"),
        [WIDTH - 44., 0., 44., 40.],
        "the last one named takes the corner"
    );
    assert_eq!(bands(&rt).len(), 7);
    assert!(!bands(&rt).contains(&"NorthEast".to_owned()));
}

#[test]
fn a_layout_at_the_left_puts_them_before_the_sidebar_toggle() {
    let mut rt = window("close,minimize,maximize:", (WIDTH, 700.));
    assert_eq!(drawn(&rt), ["close-app", "minimize-app", "maximize-app"]);
    let (close, minimize, maximize) = (
        rect(&rt, "close-app"),
        rect(&rt, "minimize-app"),
        rect(&rt, "maximize-app"),
    );
    assert_eq!(close, [0., 0., 44., 40.], "the first takes the left corner");
    assert_eq!(minimize, [44., 0., 36., 40.]);
    assert_eq!(maximize, [80., 0., 36., 40.]);
    let (divider, toggle) = (
        rect(&rt, "toolbar-divider-left"),
        rect(&rt, "toggle-sidebar"),
    );
    assert!(
        maximize[0] + maximize[2] <= divider[0] && divider[0] + divider[2] <= toggle[0],
        "then the divider and the toolbar's own controls: {divider:?} {toggle:?}"
    );
    assert!(!has(&rt, "toolbar-divider"), "none at the right end");
    let settings = rect(&rt, "settings");
    assert!(
        (WIDTH - (settings[0] + settings[2]) - 8.).abs() < 0.5,
        "nothing follows Settings but the margin: {settings:?}"
    );
    assert_in_order(
        &rt,
        &[
            "close-app",
            "minimize-app",
            "maximize-app",
            "toggle-sidebar",
            "identity",
            "commands",
            "new-tab",
            "settings",
        ],
        WIDTH,
    );
    assert_eq!(
        bands(&rt),
        [
            "East",
            "North",
            "NorthEast",
            "South",
            "SouthEast",
            "SouthWest",
            "West"
        ],
        "the left corner is the button's, and the right one resizes again"
    );
    // The session list still opens under the identity chip.
    let identity = rect(&rt, "identity");
    click(&mut rt, "identity");
    settle(&mut rt);
    let list = rect(&rt, "menu-surface");
    assert!(
        (list[0] - identity[0]).abs() < 0.5,
        "the list starts where the chip does: {list:?} {identity:?}"
    );
}

#[test]
fn a_layout_split_across_both_ends_draws_each_where_it_is_named() {
    let rt = window("close:minimize,maximize", (WIDTH, 700.));
    assert_eq!(drawn(&rt), ["close-app", "minimize-app", "maximize-app"]);
    assert_eq!(rect(&rt, "close-app"), [0., 0., 44., 40.]);
    assert_eq!(rect(&rt, "maximize-app"), [WIDTH - 44., 0., 44., 40.]);
    assert_eq!(rect(&rt, "minimize-app"), [WIDTH - 80., 0., 36., 40.]);
    // Each end has its own divider, under its own key.
    for key in ["toolbar-divider-left", "toolbar-divider"] {
        let drawn = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some(key))
            .count();
        assert_eq!(drawn, 1, "{key}");
    }
    let (left, right) = (
        rect(&rt, "toolbar-divider-left"),
        rect(&rt, "toolbar-divider"),
    );
    assert!(44. <= left[0] && left[0] + left[2] <= rect(&rt, "toggle-sidebar")[0]);
    let settings = rect(&rt, "settings");
    assert!(settings[0] + settings[2] <= right[0] && right[0] + right[2] <= WIDTH - 80.);
    assert_in_order(
        &rt,
        &[
            "close-app",
            "toggle-sidebar",
            "identity",
            "commands",
            "new-tab",
            "settings",
            "minimize-app",
            "maximize-app",
        ],
        WIDTH,
    );
    assert_eq!(
        bands(&rt),
        ["East", "North", "South", "SouthEast", "SouthWest", "West"],
        "both top corners belong to buttons"
    );
}

#[test]
fn a_button_the_layout_leaves_out_is_not_drawn() {
    let mut rt = window("appmenu:maximize,close", (WIDTH, 700.));
    assert_eq!(drawn(&rt), ["maximize-app", "close-app"]);
    lay_out(&mut rt, "appmenu:minimize,close");
    assert_eq!(drawn(&rt), ["minimize-app", "close-app"]);
    lay_out(&mut rt, "icon,appmenu:spacer,close");
    assert_eq!(drawn(&rt), ["close-app"]);
    lay_out(&mut rt, "minimize:");
    assert_eq!(drawn(&rt), ["minimize-app"]);
    assert_eq!(rect(&rt, "minimize-app"), [0., 0., 44., 40.]);
    // A layout that names none draws none, and the toolbar keeps both margins.
    for layout in ["appmenu:", ":", ""] {
        lay_out(&mut rt, layout);
        assert!(drawn(&rt).is_empty(), "{layout:?}");
        assert!(
            !has(&rt, "toolbar-divider") && !has(&rt, "toolbar-divider-left"),
            "{layout:?}: nothing to set off"
        );
        let (toggle, settings) = (rect(&rt, "toggle-sidebar"), rect(&rt, "settings"));
        assert_eq!(toggle[0], 8., "{layout:?}");
        assert!((WIDTH - (settings[0] + settings[2]) - 8.).abs() < 0.5);
        assert_eq!(
            bands(&rt).len(),
            8,
            "{layout:?}: every edge and corner resizes"
        );
    }
}

#[test]
fn a_button_the_window_system_rules_out_is_left_out() {
    let mut rt = window("appmenu:minimize,maximize,close", (WIDTH, 700.));
    assert_eq!(drawn(&rt), WINDOW);
    let actions = |minimize, maximize| {
        WindowManagerState::default().with_actions(
            WindowActions::default()
                .with_minimize(minimize)
                .with_maximize(maximize),
        )
    };
    // A tiling compositor that neither minimizes nor maximizes: Close alone, where it was.
    rt.set_window_manager_state(actions(Some(false), Some(false)));
    settle(&mut rt);
    assert_eq!(drawn(&rt), ["close-app"]);
    assert_eq!(rect(&rt, "close-app"), [WIDTH - 44., 0., 44., 40.]);
    rt.set_window_manager_state(actions(Some(false), Some(true)));
    settle(&mut rt);
    assert_eq!(drawn(&rt), ["maximize-app", "close-app"]);
    // A window system that does not say counts as yes.
    rt.set_window_manager_state(actions(None, None));
    settle(&mut rt);
    assert_eq!(drawn(&rt), WINDOW);
    // At the left, the next button takes the corner of one that is ruled out.
    lay_out(&mut rt, "minimize,close:");
    rt.set_window_manager_state(actions(Some(false), Some(true)));
    settle(&mut rt);
    assert_eq!(drawn(&rt), ["close-app"]);
    assert_eq!(rect(&rt, "close-app"), [0., 0., 44., 40.]);
    // With every left button ruled out the toolbar is as it is with none.
    lay_out(&mut rt, "minimize:close");
    assert_eq!(drawn(&rt), ["close-app"]);
    assert_eq!(rect(&rt, "toggle-sidebar")[0], 8.);
    assert!(bands(&rt).contains(&"NorthWest".to_owned()));
}

#[test]
fn a_press_asks_the_window_and_maximize_names_what_it_will_do() {
    let mut rt = window("appmenu:minimize,maximize,close", (WIDTH, 700.));
    assert_eq!(label(&rt, "minimize-app").as_deref(), Some("Minimize"));
    assert_eq!(label(&rt, "maximize-app").as_deref(), Some("Maximize"));
    assert_eq!(label(&rt, "close-app").as_deref(), Some("Close app"));
    click(&mut rt, "minimize-app");
    click(&mut rt, "maximize-app");
    assert_eq!(
        rt.state.window_presses,
        [Button::Minimize, Button::Maximize]
    );
    assert!(rt.shell_request.is_none(), "neither closes the window");
    // The window system confirms the change; Rex never draws it ahead.
    assert_eq!(label(&rt, "maximize-app").as_deref(), Some("Maximize"));
    rt.set_maximized(true);
    settle(&mut rt);
    assert_eq!(label(&rt, "maximize-app").as_deref(), Some("Restore"));
    assert!(
        bands(&rt).is_empty(),
        "a maximized window has no resize bands"
    );
    assert_eq!(rect(&rt, "close-app"), [WIDTH - 44., 0., 44., 40.]);
    click(&mut rt, "close-app");
    assert_eq!(rt.state.window_presses.last(), Some(&Button::Close));
    assert!(rt.shell_request.take().is_some(), "Close closes the window");
    // The terminal keeps the keyboard through all of it.
    assert!(rt.state.panel.is_none());
}

#[test]
fn the_buttons_fit_the_smallest_window_and_a_zoomed_one() {
    for layout in [
        "appmenu:minimize,maximize,close",
        "close,minimize,maximize:",
        "close:minimize,maximize",
    ] {
        let (mut ws, _host) = tabbed_workspace("split");
        ws.window_buttons = ButtonLayout::parse(layout);
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        let mut keys: Vec<&str> = OWN.into_iter().chain(WINDOW).collect();
        keys.sort_by(|a, b| rect(&rt, a)[0].total_cmp(&rect(&rt, b)[0]));
        assert_in_order(&rt, &keys, 640.);
        let drag = rect(&rt, "title-drag");
        assert!(drag[2] >= 48., "{layout}: the window still drags: {drag:?}");

        // At 125% an 800 pt window lays its bar out in the same 640 points, and every
        // control ends inside the window's 800.
        let (mut ws, _host) = tabbed_workspace("split");
        ws.window_buttons = ButtonLayout::parse(layout);
        ws.settings.ui_scale = 1.25;
        let mut rt = runtime_at(ws, (800., 600.));
        settle(&mut rt);
        assert_eq!(
            rt.state.ui_scale(),
            1.25,
            "{layout}: the zoom is not clamped"
        );
        assert_eq!(rt.state.bar_room() + reserve(layout), 640., "{layout}");
        assert_in_order(&rt, &keys, 800.);
        let end = keys
            .iter()
            .map(|key| rect(&rt, key))
            .map(|r| r[0] + r[2])
            .fold(0., f32::max);
        assert!(end <= 800.5, "{layout}: the controls end at {end}");
        // Zoomed with the bar: a 36 pt button is 45 window points wide.
        assert_eq!(rect(&rt, "minimize-app")[2], 45., "{layout}");
        let drag = rect(&rt, "title-drag");
        assert!(drag[2] >= 60., "{layout}: the window still drags: {drag:?}");
    }
}

/// What a layout's buttons take of the bar beyond Close alone at the right: two more 36 pt
/// buttons there; or three at the left with their divider and gap for the margin, less
/// Close and its divider at the right; or one at the left and one more at the right.
fn reserve(layout: &str) -> f32 {
    match layout {
        "appmenu:minimize,maximize,close" => 72.,
        "close,minimize,maximize:" => (116. + 7. + 6. - 8.) - (13. + 44. - 8.),
        "close:minimize,maximize" => (44. + 7. + 6. - 8.) + 36.,
        _ => panic!("no reserve noted for {layout}"),
    }
}

#[test]
fn a_window_the_system_frames_draws_none_whatever_the_layout() {
    let mut rt = window("close,minimize:maximize", (WIDTH, 700.));
    assert_eq!(drawn(&rt).len(), 3);
    rt.update(|s, _| s.own_frame = false);
    settle(&mut rt);
    assert!(drawn(&rt).is_empty());
    assert!(!has(&rt, "toolbar-divider") && !has(&rt, "toolbar-divider-left"));
    assert!(bands(&rt).is_empty());
    assert_eq!(rect(&rt, "toggle-sidebar")[0], 8.);
    // The title row of a unified window is the system's, with its traffic lights.
    rt.update(|s, _| {
        s.own_frame = true;
        s.unified_title = true;
    });
    settle(&mut rt);
    assert!(
        drawn(&rt).is_empty(),
        "the title row draws no buttons of Rex's"
    );
}

#[test]
fn a_toolbar_that_floats_or_hides_takes_its_buttons_and_their_corners_with_it() {
    let all = |rt: &Runtime<Workspace>| bands(rt).len() == 8;
    let mut rt = window("close:minimize,maximize", (WIDTH, 700.));
    assert_eq!(
        bands(&rt).len(),
        6,
        "in its row both top corners are buttons'"
    );
    rt.update(|s, tx| s.set_toolbar(ToolbarBehavior::Hidden, tx));
    settle(&mut rt);
    assert!(
        drawn(&rt).is_empty(),
        "no toolbar, no buttons over the terminal"
    );
    assert!(all(&rt), "and no button to keep a corner from resizing");
    rt.update(|s, _| s.toggle_toolbar());
    settle(&mut rt);
    assert_eq!(drawn(&rt), ["close-app", "minimize-app", "maximize-app"]);
    assert_eq!(rect(&rt, "close-app"), [0., 0., 44., 40.]);
    assert_eq!(rect(&rt, "maximize-app"), [WIDTH - 44., 0., 44., 40.]);
    assert_eq!(
        bands(&rt).len(),
        6,
        "revealed, the corners are the buttons' again"
    );
    rt.update(|s, _| s.toggle_toolbar());
    settle(&mut rt);
    assert!(
        drawn(&rt).is_empty() && all(&rt),
        "put back, they resize again"
    );

    // Shown on hover: the corners resize until the pointer brings the toolbar out.
    rt.update(|s, tx| s.set_toolbar(ToolbarBehavior::OnHover, tx));
    settle(&mut rt);
    assert!(drawn(&rt).is_empty() && all(&rt));
    rt.pointer_move(300., 200.);
    settle(&mut rt);
    rt.pointer_move(300., 4.);
    settle(&mut rt);
    assert_eq!(
        drawn(&rt).len(),
        3,
        "the pointer on the top edge brings it out"
    );
    assert_eq!(bands(&rt).len(), 6);
    rt.pointer_move(300., 400.);
    settle(&mut rt);
    assert!(
        drawn(&rt).is_empty() && all(&rt),
        "and it leaves with the pointer"
    );

    // One end only: the other corner resizes throughout.
    lay_out(&mut rt, "appmenu:minimize,maximize,close");
    rt.update(|s, tx| s.set_toolbar(ToolbarBehavior::Hidden, tx));
    settle(&mut rt);
    assert!(all(&rt));
    rt.update(|s, _| s.toggle_toolbar());
    settle(&mut rt);
    assert!(!bands(&rt).contains(&"NorthEast".to_owned()));
    assert!(bands(&rt).contains(&"NorthWest".to_owned()));
}

/// The strip that scrolls the tabs shows as much of the active tab's pill as it can: all of
/// it, or a strip's width of it where the strip is the narrower.
fn assert_tab_in_view(rt: &Runtime<Workspace>, tab: &str, note: &str) {
    let (strip, pill) = (rect(rt, "tabs"), rect(rt, tab));
    let shown = (pill[0] + pill[2]).min(strip[0] + strip[2]) - pill[0].max(strip[0]);
    assert!(
        shown >= pill[2].min(strip[2]) - 0.5,
        "{note}: {shown} pt of the pill shows: {pill:?} in {strip:?}"
    );
}

/// Whether the window element clips its content to the rounded shape.
fn rounded(rt: &Runtime<Workspace>) -> bool {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("window"))
        .unwrap()
        .clips
}

#[test]
fn rounded_window_corners_follow_the_frame_and_keep_resize_targets() {
    if !crate::app::platform::chrome::ROUND_WINDOW {
        return;
    }
    let (w, h) = (640., 480.);
    let mut rt = window("appmenu:minimize,maximize,close", (w, h));
    // What the pointer reaches: the corner and edge resize bands, the corner's window
    // button, the toolbar's drag space and the panes.
    let drag = rect(&rt, "title-drag");
    let probes = [
        (1., 1.),
        (w - 2., 1.),
        (w - 4., 4.),
        (1., h - 2.),
        (w - 2., h - 2.),
        (4., h - 4.),
        (w / 2., 2.),
        (w / 2., h - 2.),
        (2., h / 2.),
        (w - 2., h / 2.),
        (drag[0] + drag[2] / 2., drag[1] + drag[3] / 2.),
        (w / 2., h / 2.),
    ];
    let reached = |rt: &Runtime<Workspace>| {
        probes.map(|(x, y)| rt.element_at_with(x, y, rune::Pick::new().interactive(true)))
    };
    let placed = |rt: &Runtime<Workspace>| {
        let mut keys = vec!["title-drag", "toolbar", "body"];
        keys.extend(WINDOW);
        let mut rects: Vec<_> = keys.into_iter().map(|key| rect(rt, key)).collect();
        rects.extend(bands(rt).iter().map(|b| rect(rt, &format!("resize:{b}"))));
        rects
    };
    let (targets, reach, places) = (bands(&rt), reached(&rt), placed(&rt));
    assert_eq!(
        reach[..5]
            .iter()
            .flatten()
            .filter_map(|p| p.key())
            .collect::<Vec<_>>(),
        [
            "resize:NorthWest",
            "close-app",
            "close-app",
            "resize:SouthWest",
            "resize:SouthEast"
        ],
        "corners resize, except the one that is its button's"
    );
    assert!(!rounded(&rt));

    rt.update(|s, _| s.settings.interface.rounded_window_corners = true);
    settle(&mut rt);
    assert!(rounded(&rt));
    assert_eq!(bands(&rt), targets);
    assert_eq!(drawn(&rt), WINDOW);
    assert_eq!(placed(&rt), places, "nothing moves or changes size");
    assert_eq!(reached(&rt), reach, "every target is where it was");
    // The corner's button still takes a press inside the curve.
    rt.pointer_down(w - 4., 4.);
    rt.pointer_up(w - 4., 4.);
    settle(&mut rt);
    assert_eq!(rt.state.window_presses, [Button::Close]);
    assert!(rt.shell_request.take().is_some(), "Close closes the window");

    // Maximized, full screen and tiled windows are square.
    rt.set_maximized(true);
    settle(&mut rt);
    assert!(!rounded(&rt));
    rt.set_maximized(false);
    rt.set_full_screen(true);
    settle(&mut rt);
    assert!(!rounded(&rt));
    rt.set_full_screen(false);
    for edges in [
        rune::TiledEdges::new(false, false, false, true),
        rune::TiledEdges::new(true, false, false, false),
        rune::TiledEdges::ALL,
    ] {
        rt.set_window_manager_state(WindowManagerState::default().with_tiled_edges(Some(edges)));
        settle(&mut rt);
        assert!(!rounded(&rt), "{edges:?}");
    }
    rt.set_window_manager_state(
        WindowManagerState::default().with_tiled_edges(Some(rune::TiledEdges::NONE)),
    );
    settle(&mut rt);
    assert!(rounded(&rt), "a desktop that reports no tiled edge");
    rt.set_window_manager_state(WindowManagerState::default());
    settle(&mut rt);
    assert!(rounded(&rt));

    // A desktop that cannot show what is behind the corners (X11 without a compositing
    // manager) keeps the window square and whole: the ground is painted edge to edge.
    let ground = |rt: &Runtime<Workspace>| {
        let root = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("root"))
            .unwrap();
        root.fill.a
    };
    assert_eq!(ground(&rt), 0., "a rounded window paints its ground once");
    rt.update(|s, _| s.window_composited = false);
    settle(&mut rt);
    assert!(!rounded(&rt));
    assert_eq!(ground(&rt), 1.);
    assert_eq!(placed(&rt), places);
    // The system's own frame leaves the window's shape to the system.
    rt.update(|s, _| {
        s.window_composited = true;
        s.own_frame = false;
    });
    settle(&mut rt);
    assert!(!rounded(&rt));
}

#[test]
#[ignore = "run individually with REX_TEST_SNAP_DIR"]
fn rounded_window_corners_draw() {
    if !crate::app::platform::chrome::ROUND_WINDOW {
        return;
    }
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _host) = tabbed_workspace("split");
    ws.window_buttons = ButtonLayout::parse("appmenu:minimize,maximize,close");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:b",
        &sender,
        b"$ cargo test\r\n3 passed, 0 failed\r\n\r\n$ ",
    );
    framed_terminal(
        &mut ws,
        "block:c",
        &sender,
        b"$ cargo run\r\n\r\nListening on localhost:8080",
    );
    let mut rt = Runtime::with_text(
        ws,
        view,
        (960., 640.),
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    settle(&mut rt);
    let square = camera.snap(&mut rt, "square");
    // Headless Rune has no native surface to reconfigure.
    rt.set_transparent(true);
    rt.update(|s, _| s.settings.interface.rounded_window_corners = true);
    settle(&mut rt);
    let rounded = camera.snap(&mut rt, "rounded");
    for (i, pixel) in rounded.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % 960, i / 960);
        assert_eq!(square[4 * i + 3], 255);
        if (x == 0 || x == 959) && (y == 0 || y == 639) {
            assert_eq!(pixel[3], 0);
        } else if (19..941).contains(&x) || (19..621).contains(&y) {
            // The continuous curve eases into each edge over about 1.53 radii.
            assert_eq!(pixel[3], 255, "{x}, {y}");
        }
    }
    // At 1x, sample both ends of each horizontal edge. Allow rounding
    // differences across GPUs, but catch a circular clip or a second fill.
    for y in [0_usize, 639] {
        for right in [false, true] {
            let alpha = |offset: usize| {
                let x = if right { 959 - offset } else { offset };
                rounded[4 * (y * 960 + x) + 3]
            };
            // The 12 pt curve's edge row: clear for 7 pixels, then easing in.
            assert_eq!(alpha(6), 0);
            assert!((55..=125).contains(&alpha(8)));
            assert!(alpha(8) < alpha(9) && alpha(9) < alpha(10));
            assert!((215..=250).contains(&alpha(12)));
        }
    }
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.open_section(crate::app::panel::SettingsSection::Interface);
    });
    settle(&mut rt);
    let settings = camera.snap(&mut rt, "rounded-settings");
    assert_eq!(settings[3], 0);
}

#[test]
fn a_layout_change_reveals_the_active_tab_in_its_narrower_strip() {
    for layout in [
        "appmenu:minimize,maximize,close",
        "close,minimize,maximize:appmenu",
        "close:minimize,maximize",
    ] {
        // The second tab is active and the default bar has room for both pills.
        let (ws, _host) = tabbed_workspace("split");
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        assert_tab_in_view(&rt, "tab:split", "Close alone");
        let before = rect(&rt, "tabs")[2];
        // The desktop changes its layout while Rex runs: the strip narrows under the pill.
        lay_out(&mut rt, layout);
        let strip = rect(&rt, "tabs");
        assert!(
            strip[2] < before - 10.,
            "{layout}: the strip gave room: {strip:?} {before}"
        );
        assert_tab_in_view(&rt, "tab:split", layout);
        // And back: the wider strip shows the pill whole again.
        lay_out(&mut rt, "appmenu:close");
        assert_tab_in_view(&rt, "tab:split", "Close alone again");
        // A button the window system rules out later widens the strip the same way.
        lay_out(&mut rt, layout);
        rt.set_window_manager_state(
            WindowManagerState::default().with_actions(
                WindowActions::default()
                    .with_minimize(Some(false))
                    .with_maximize(Some(false)),
            ),
        );
        settle(&mut rt);
        assert_tab_in_view(&rt, "tab:split", "ruled out");
    }
}

/// Run individually with REX_TEST_SNAP_DIR; real fonts must not leak into parallel tests.
/// `REX_M229_MINIMUM=1` selects 640×480 instead of 1024×700.
#[test]
fn window_buttons_draw() {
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
        b"$ gsettings get org.gnome.desktop.wm.preferences button-layout\r\n'appmenu:minimize,maximize,close'",
    );
    framed_terminal(
        &mut ws,
        "block:c",
        &sender,
        b"$ tail -f server.log\r\nListening on private socket",
    );
    let (size, suffix) = if std::env::var_os("REX_M229_MINIMUM").is_some() {
        ((640., 480.), "-minimum")
    } else {
        ((1024., 700.), "")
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
    for (name, layout) in [
        ("close-right", "appmenu:close"),
        ("all-right", "appmenu:minimize,maximize,close"),
        ("all-left", "close,minimize,maximize:appmenu"),
        ("split", "close:minimize,maximize"),
        ("no-minimize", "appmenu:maximize,close"),
        ("none", "appmenu:"),
    ] {
        lay_out(&mut rt, layout);
        camera.snap(&mut rt, &format!("window-buttons-{name}{suffix}"));
    }
    lay_out(&mut rt, "appmenu:minimize,maximize,close");
    rt.set_maximized(true);
    settle(&mut rt);
    camera.snap(&mut rt, &format!("window-buttons-maximized{suffix}"));
    rt.set_maximized(false);
    // The pointer on a button: its round wash, and Close's in the danger colour.
    for key in ["maximize-app", "close-app"] {
        let r = rect(&rt, key);
        rt.pointer_move(r[0] + 17., r[1] + r[3] / 2.);
        settle(&mut rt);
        camera.snap(&mut rt, &format!("window-buttons-hover-{key}{suffix}"));
    }
    // The crowded bar: a key mode and a receiving download beside each layout.
    rt.pointer_move(size.0 / 2., size.1 / 2.);
    rt.update(|s, _| {
        s.enter_key_mode("resize", false);
        let mut transfer = rex_rune::download::Transfer::new(
            1,
            "s".into(),
            "block:b".into(),
            "~/img-a.iso".into(),
            std::env::temp_dir(),
            1,
        );
        transfer.name = Some("img-a.iso".into());
        transfer.state = rex_rune::download::State::Receiving {
            received: 30,
            hint: 600,
        };
        s.hosts[0].model.downloads.push(transfer);
    });
    // Each bar again with Number tabs on (#227), whose numbers widen the pills.
    for numbered in [false, true] {
        rt.update(move |s, _| {
            s.settings.interface.tab_numbers = numbered;
            s.reveal_tab_again = true;
        });
        let numbers = if numbered { "-numbered" } else { "" };
        for (name, layout) in [
            ("close-right", "appmenu:close"),
            ("all-right", "appmenu:minimize,maximize,close"),
            ("all-left", "close,minimize,maximize:appmenu"),
            ("split", "close:minimize,maximize"),
        ] {
            lay_out(&mut rt, layout);
            camera.snap(
                &mut rt,
                &format!("window-buttons-crowded-{name}{numbers}{suffix}"),
            );
            // What the picture shows is what the tests assert: nothing past the window's edge.
            for key in WINDOW.into_iter().chain(OWN) {
                if has(&rt, key) {
                    let r = rect(&rt, key);
                    assert!(
                        r[0] >= -0.5 && r[0] + r[2] <= size.0 + 0.5,
                        "{name}{numbers}: {key} {r:?}"
                    );
                }
            }
        }
    }
    // And numbered without the chips, where the pills have their room.
    rt.update(|s, _| {
        s.bindings.clear_modes();
        s.hosts[0].model.downloads.clear();
        s.reveal_tab_again = true;
    });
    for (name, layout) in [
        ("close-right", "appmenu:close"),
        ("all-right", "appmenu:minimize,maximize,close"),
        ("all-left", "close,minimize,maximize:appmenu"),
        ("split", "close:minimize,maximize"),
    ] {
        lay_out(&mut rt, layout);
        camera.snap(&mut rt, &format!("window-buttons-{name}-numbered{suffix}"));
    }
}
