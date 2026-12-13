//! Fade inactive panes and Focus follows mouse (#304): local preferences, the veil's rendered
//! boundaries, and when a hover focuses a pane.
use super::header_fading_tests::{assert_same, cues, element, settle, subtree};
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::{
    focus_history::Walk,
    pane_focus::{FOCUS_AFTER, VEIL_ON_DARK, VEIL_ON_LIGHT},
    panel::SettingsSection,
    theme::*,
};
use rex_rune::{
    connection::{FocusHistoryScope, LocalTab},
    settings::{PaneDensity, PaneHeader},
};
use rune::PointerButton;
use serde_json::json;

type Sent = flume::Receiver<HostCommand>;

/// The split tab with a live terminal in each pane, `block:b` focused. The first receiver is
/// the host's; the second hears what the panes' terminals send, a focus request included.
fn scene(configure: impl FnOnce(&mut Workspace)) -> (Runtime<Workspace>, Sent, Sent) {
    let (mut ws, host) = tabbed_workspace("split");
    let (sender, sent) = flume::unbounded();
    for block in ["block:b", "block:c"] {
        framed_terminal(
            &mut ws,
            block,
            &sender,
            b"\x1b[31mred\x1b[0m unchanged\r\nselection",
        );
    }
    configure(&mut ws);
    let mut rt = runtime(ws);
    settle(&mut rt);
    // Channel-backed workers cannot return a frame at the requested size: advance the
    // initial-snapshot deadline explicitly, not by waiting.
    rt.update(|s, _| {
        for t in s.terminals.values_mut() {
            t.draw_anyway(std::time::Instant::now() + std::time::Duration::from_secs(10));
        }
    });
    settle(&mut rt);
    sent.drain();
    host.drain();
    (rt, host, sent)
}

fn follows(ws: &mut Workspace) {
    ws.settings.interface.focus_follows_mouse = true;
}

/// The panes Rex was asked to focus since the last look, and what else was sent, by kind.
fn asked(rx: &Sent) -> (Vec<String>, Vec<String>) {
    let (mut focus, mut other) = (vec![], vec![]);
    for command in rx.try_iter() {
        match command {
            HostCommand::Request { method, payload } if method == "session.focus_block" => {
                assert_eq!(payload["session_id"], "s");
                focus.push(payload["block_id"].as_str().unwrap().to_owned());
            }
            HostCommand::Request { method, .. } => other.push(method),
            HostCommand::Terminal { .. } => other.push("terminal".into()),
            HostCommand::Claim { .. } => other.push("claim".into()),
            _ => other.push("other".into()),
        }
    }
    (focus, other)
}

fn nothing(host: &Sent, sent: &Sent, why: &str) {
    assert_eq!(asked(sent), (vec![], vec![]), "{why}");
    assert_eq!(asked(host), (vec![], vec![]), "{why}");
}

fn centre(rt: &Runtime<Workspace>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = rect(rt, key);
    (x + w / 2., y + h / 2.)
}

fn frames(rt: &mut Runtime<Workspace>, count: usize) {
    for _ in 0..count {
        rt.frame(1. / 60.);
    }
}

/// Move the pointer into `key` and leave it there well past the hover delay.
fn rest_in(rt: &mut Runtime<Workspace>, key: &str) {
    let (x, y) = centre(rt, key);
    rt.pointer_move(x, y);
    frames(rt, 30);
}

/// What Rex would answer a focus request with: `block` is the tab's focused pane.
fn focus(rt: &mut Runtime<Workspace>, block: &str) {
    rt.update(|s, _| {
        s.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
            Some(block.into());
    });
    frames(rt, 4);
}

fn veiled(rt: &Runtime<Workspace>) -> Vec<String> {
    let mut blocks: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key?.strip_prefix("pane-veil:").map(str::to_owned))
        .collect();
    blocks.sort();
    blocks
}

#[test]
fn both_switches_default_off_search_save_and_fit_at_minimum_size() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let (mut ws, host) = tabbed_workspace("split");
        assert!(!ws.settings.interface.fade_inactive_panes);
        assert!(!ws.settings.interface.focus_follows_mouse);
        ws.perform(Intent::Settings, &mut rune::Tx::default());
        let mut rt = runtime_at(ws, size);
        for (key, label) in [
            ("fade-inactive-panes", "Fade inactive panes"),
            ("focus-follows-mouse", "Focus follows mouse"),
        ] {
            rt.update(|s, _| {
                s.settings_nav.search.text = label.into();
                s.settings_search_changed();
            });
            let hits = rt.state.settings_nav.hits();
            assert_eq!(hits[0].label, label);
            assert_eq!(hits[0].page, SettingsSection::Interface);
            rt.update(|s, tx| {
                s.settings_nav.search.text.clear();
                s.settings_search_changed();
                tx.scroll_center(key);
            });
            settle(&mut rt);
            let e = element(&rt, key);
            let [x, y, w, h] = e.rect;
            assert!(x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1);
            assert_eq!(e.rect, e.visible);
            for on in [true, false, true] {
                click(&mut rt, key);
                settle(&mut rt);
                let saved = Settings::load(&rt.state.settings_path).unwrap();
                assert_eq!(
                    if key == "fade-inactive-panes" {
                        saved.interface.fade_inactive_panes
                    } else {
                        saved.interface.focus_follows_mouse
                    },
                    on
                );
                // Neither is the header switch beside it.
                assert!(!saved.interface.fade_inactive_pane_headers);
                assert!(!saved.interface.fade_pane_headers_in_inactive_window);
            }
        }
        // The header switch before them is still the first hit for its own label.
        rt.update(|s, _| {
            s.settings_nav.search.text = "Fade inactive pane headers".into();
            s.settings_search_changed();
        });
        assert_eq!(
            rt.state.settings_nav.hits()[0].label,
            "Fade inactive pane headers"
        );
        let again = relaunch(&rt.state);
        assert!(again.settings.interface.fade_inactive_panes);
        assert!(again.settings.interface.focus_follows_mouse);
        assert!(host.is_empty() && rt.state.claimed.is_empty());
    }
}

#[test]
fn the_veil_covers_only_inactive_terminals_and_changes_nothing_they_draw() {
    let _families = rune::text::with_families("Inter", "Inter");
    for density in [PaneDensity::Comfortable, PaneDensity::Compact] {
        for header in [
            PaneHeader::Auto,
            PaneHeader::Always,
            PaneHeader::OnHover,
            PaneHeader::Hidden,
        ] {
            let (mut rt, host, sent) = scene(|ws| {
                ws.settings.pane_density = density;
                ws.settings.pane_header = header;
                for block in ["block:b", "block:c"] {
                    let key = ws.term_key(block);
                    // Layout feedback on an owned pane as well as an unowned one.
                    ws.terminals[&key].connection.model.lock().unwrap().owner = block == "block:b";
                    let t = ws.terminals.get_mut(&key).unwrap();
                    t.selection = Some((40, 44));
                    std::sync::Arc::make_mut(t.frame.as_mut().unwrap()).selection_rows[1] =
                        Some((0, 4));
                }
                cues(ws);
            });
            let case = format!("{density:?} {header:?}");
            let blocks = ["block:b", "block:c"];
            let headed = has(&rt, "pane-header:block:c");
            for focused in blocks {
                for window_focused in [true, false] {
                    rt.update(|s, _| {
                        s.window_focused = window_focused;
                        s.settings.interface.fade_inactive_panes = false;
                    });
                    focus(&mut rt, focused);
                    settle(&mut rt);
                    assert_eq!(veiled(&rt), Vec::<String>::new(), "off by default: {case}");
                    let grids: Vec<_> = blocks
                        .iter()
                        .map(|b| subtree(&rt, &format!("grid:{b}")))
                        .collect();
                    assert!(
                        grids
                            .iter()
                            .all(|grid| grid.iter().any(|e| e.text.is_some())),
                        "inspect actual terminal cells, not empty containers"
                    );
                    let cards: Vec<_> = blocks
                        .iter()
                        .map(|b| element(&rt, &format!("pane:{b}")))
                        .collect();
                    let cue_keys = ["pane-word:block:c", "pane-progress:block:c", "strip"];
                    let before_cues: Vec<_> = cue_keys
                        .iter()
                        .filter(|key| has(&rt, key))
                        .map(|key| subtree(&rt, key))
                        .collect();
                    let name = headed.then(|| element(&rt, "pane-name:block:c").text_color);
                    sent.drain();
                    host.drain();
                    let claimed = rt.state.claimed.clone();

                    rt.update(|s, _| s.settings.interface.fade_inactive_panes = true);
                    // One frame: the veil lands at once, on no spring.
                    rt.frame(1. / 60.);
                    let other = if focused == "block:b" {
                        "block:c"
                    } else {
                        "block:b"
                    };
                    assert_eq!(veiled(&rt), [other], "{case} {focused} {window_focused}");
                    settle(&mut rt);
                    assert_eq!(veiled(&rt), [other]);

                    // The terminals: every cell, colour, cursor and selection as before.
                    for (block, before) in blocks.iter().zip(&grids) {
                        assert_same(before, &subtree(&rt, &format!("grid:{block}")));
                    }
                    // Geometry: the cards where they were.
                    for (block, before) in blocks.iter().zip(&cards) {
                        let after = element(&rt, &format!("pane:{block}"));
                        assert_eq!(
                            (before.rect, before.fill, before.opacity),
                            (after.rect, after.fill, after.opacity)
                        );
                    }
                    // The cues at full strength.
                    for (key, before) in cue_keys
                        .iter()
                        .filter(|key| has(&rt, key))
                        .zip(&before_cues)
                    {
                        assert_same(before, &subtree(&rt, key));
                    }

                    // The veil itself: the terminal's own background, inert, inside the card
                    // and below a header row, at full opacity (its colour carries the alpha).
                    let veil = element(&rt, &format!("pane-veil:{other}"));
                    let card = element(&rt, &format!("pane:{other}"));
                    assert!(veil.inert);
                    assert_eq!(veil.opacity, 1.);
                    let body = {
                        let key = rt.state.term_key(other);
                        rt.state.terminals[&key].body(&rt.state.term_colors())
                    };
                    assert_eq!(veil.fill, rgb(body).alpha(VEIL_ON_DARK));
                    let edge = if density == PaneDensity::Compact {
                        0.
                    } else {
                        1.
                    };
                    let [cx, cy, cw, ch] = card.rect;
                    let [vx, vy, vw, vh] = veil.rect;
                    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
                    assert!(close(vx, cx + edge) && close(vw, cw - 2. * edge), "{case}");
                    assert!(close(vy + vh, cy + ch - edge), "{case}");
                    let other_headed =
                        has(&rt, &format!("pane-header:{other}")) && !has(&rt, "pane-header-float");
                    if other_headed {
                        let [_, hy, _, hh] = rect(&rt, &format!("pane-header:{other}"));
                        assert!(close(vy, hy + hh), "the header row is not veiled: {case}");
                    } else {
                        assert!(close(vy, cy + edge), "{case}");
                    }
                    let grid = rect(&rt, &format!("grid:{other}"));
                    assert!(
                        vx <= grid[0]
                            && vy <= grid[1]
                            && vx + vw >= grid[0] + grid[2]
                            && vy + vh >= grid[1] + grid[3],
                        "the whole terminal is under it: {case}"
                    );

                    // The inactive pane's header recedes with it, the way header fading does.
                    if let Some(name) = name
                        && other == "block:c"
                    {
                        assert_ne!(name, Some(rgb(palette().header_muted_faded)));
                        assert_eq!(
                            element(&rt, "pane-name:block:c").text_color,
                            Some(rgb(palette().header_muted_faded))
                        );
                    }
                    assert_eq!(
                        asked(&sent),
                        (vec![], vec![]),
                        "no resize, focus, ownership or input: {case}"
                    );
                    assert_eq!(asked(&host), (vec![], vec![]));
                    assert_eq!(rt.state.claimed, claimed);
                }
            }

            // A popup, a dialog and copy mode leave the veil where it is.
            rt.update(|s, _| s.window_focused = true);
            focus(&mut rt, "block:b");
            settle(&mut rt);
            assert_eq!(veiled(&rt), ["block:c"]);
            rt.update(|s, _| s.pane_menu("block:b".into(), None));
            settle(&mut rt);
            assert_eq!(veiled(&rt), ["block:c"]);
            rt.update(|s, tx| {
                s.close_panel(tx);
                s.perform(Intent::Settings, tx);
            });
            settle(&mut rt);
            assert_eq!(veiled(&rt), ["block:c"]);
            rt.update(|s, tx| {
                s.close_panel(tx);
                s.enter_copy_mode(tx);
            });
            settle(&mut rt);
            assert!(rt.state.in_copy_mode());
            assert_eq!(veiled(&rt), ["block:c"]);
            rt.update(|s, _| s.exit_copy_mode());
            settle(&mut rt);
            assert_eq!(veiled(&rt), ["block:c"]);

            // Moving focus moves the veil in the frame the server's answer lands.
            rt.update(|s, _| {
                s.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
                    Some("block:c".into());
            });
            rt.frame(1. / 60.);
            assert_eq!(veiled(&rt), ["block:b"]);
            assert!(
                rt.elements()
                    .iter()
                    .all(|e| e.key.as_deref() != Some("pane-veil:block:c")),
                "nothing fades out: {case}"
            );
        }
    }
}

#[test]
fn a_lone_or_zoomed_pane_never_fades_and_a_light_or_themed_background_veils_in_its_own_colour() {
    let _families = rune::text::with_families("Inter", "Inter");
    // The only pane of its tab, whichever pane Rex says is focused.
    for focused in [Some("block:a"), Some("block:gone"), None] {
        let (mut ws, host) = tabbed_workspace("single");
        ws.settings.interface.fade_inactive_panes = true;
        ws.settings.interface.fade_inactive_pane_headers = false;
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[0].focused_block_id =
            focused.map(str::to_owned);
        let (sender, sent) = flume::unbounded();
        framed_terminal(&mut ws, "block:a", &sender, b"alone");
        let mut rt = runtime(ws);
        settle(&mut rt);
        assert_eq!(veiled(&rt), Vec::<String>::new(), "{focused:?}");
        assert_eq!(
            element(&rt, "pane-name:block:a").text_color.unwrap().a,
            1.,
            "its header keeps its strength too"
        );
        sent.drain();
        nothing(&host, &sent, "a lone pane");
    }

    // Zoomed over the whole tab: one pane on screen, focused or not.
    for focused in ["block:b", "block:c"] {
        let (mut rt, _host, _sent) = scene(|ws| {
            ws.settings.interface.fade_inactive_panes = true;
            let window = &mut ws.hosts[0].model.views.get_mut("s").unwrap().windows[1];
            window.zoomed_block_id = Some("block:b".into());
            window.focused_block_id = Some(focused.into());
        });
        assert!(has(&rt, "pane:block:b") && !has(&rt, "pane:block:c"));
        assert_eq!(
            veiled(&rt),
            Vec::<String>::new(),
            "zoomed, focus on {focused}"
        );
        // Restored, the pane without the keyboard fades again.
        rt.update(|s, _| {
            s.hosts[0].model.views.get_mut("s").unwrap().windows[1].zoomed_block_id = None;
        });
        settle(&mut rt);
        let other = if focused == "block:b" {
            "block:c"
        } else {
            "block:b"
        };
        assert_eq!(veiled(&rt), [other]);
    }

    // A program's light background (OSC 11) is veiled in that colour, more lightly; a
    // declared dark theme in its own, inside the card's border.
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.interface.fade_inactive_panes = true;
    ws.term_theme = Some(rex_rune::terminal_theme::TerminalTheme {
        background: Some(0x10_14_18),
        ..Default::default()
    });
    let (sender, _sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:b", &sender, b"focused");
    framed_terminal(
        &mut ws,
        "block:c",
        &sender,
        b"\x1b]11;#fdf6e3\x07light program",
    );
    let mut rt = runtime(ws);
    settle(&mut rt);
    assert_eq!(veiled(&rt), ["block:c"]);
    assert_eq!(
        element(&rt, "pane-veil:block:c").fill,
        rgb(0xfd_f6_e3).alpha(VEIL_ON_LIGHT)
    );
    focus(&mut rt, "block:c");
    settle(&mut rt);
    assert_eq!(veiled(&rt), ["block:b"]);
    let veil = element(&rt, "pane-veil:block:b");
    assert_eq!(veil.fill, rgb(0x10_14_18).alpha(VEIL_ON_DARK));
    let card = rect(&rt, "pane:block:b");
    let header = rect(&rt, "pane-header:block:b");
    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(
        close(veil.rect[0], card[0] + 1.)
            && close(veil.rect[1], header[1] + header[3])
            && close(veil.rect[2], card[2] - 2.)
            && close(veil.rect[1] + veil.rect[3], card[1] + card[3] - 1.),
        "the themed fill's own box: {:?} in {card:?}",
        veil.rect
    );
    // The fill changing colour under it (another theme) takes the veil along in that frame:
    // its colour is never on a spring.
    rt.update(|s, _| {
        s.term_theme = Some(rex_rune::terminal_theme::TerminalTheme {
            background: Some(0x30_20_28),
            ..Default::default()
        });
    });
    rt.frame(1. / 60.);
    assert_eq!(
        element(&rt, "pane-veil:block:b").fill,
        rgb(0x30_20_28).alpha(VEIL_ON_DARK)
    );
}

/// Tab "dev": a tiled pane `block:a` with `block:f` floating over its middle.
fn floating(configure: impl FnOnce(&mut Workspace)) -> (Runtime<Workspace>, Sent, Sent) {
    let mut ws = workspace();
    let host = capture_host(&mut ws, 0);
    let model = &mut ws.hosts[0].model;
    model.connected = true;
    model.protocol.api_revision = Some(21);
    model.sessions = vec![session("s")];
    model.selected = Some("s".into());
    model.views.insert(
        "s".into(),
        serde_json::from_value(json!({
            "revision": 1, "session_id": "s", "active_window_id": "dev",
            "windows": [{"window_id": "dev", "label": "dev", "focused_block_id": "block:a",
                "layers": [
                    {"layer_id": "tiled", "kind": "tiled", "bounds": [0, 0, 1, 1],
                     "layout": {"split": {"direction": "horizontal", "ratio": 0.5,
                        "before": {"block_id": "block:a"}, "after": {"block_id": "block:t"}}},
                     "blocks": [{"block_id": "block:a"}, {"block_id": "block:t"}]},
                    {"layer_id": "float", "kind": "floating", "bounds": [0.3, 0.3, 0.4, 0.4],
                     "layout": {"block_id": "block:f"},
                     "blocks": [{"block_id": "block:f"}]}
                ]}]
        }))
        .expect("a view"),
    );
    configure(&mut ws);
    let (sender, sent) = flume::unbounded();
    for block in ["block:a", "block:t", "block:f"] {
        framed_terminal(&mut ws, block, &sender, b"$ ");
    }
    let mut rt = runtime(ws);
    settle(&mut rt);
    sent.drain();
    host.drain();
    (rt, host, sent)
}

fn focus_floating(rt: &mut Runtime<Workspace>, block: &str) {
    rt.update(|s, _| {
        s.hosts[0].model.views.get_mut("s").unwrap().windows[0].focused_block_id =
            Some(block.into());
    });
    frames(rt, 4);
}

#[test]
fn floating_cards_and_a_tiled_zoom_behind_them_fade_each_on_its_own() {
    let _families = rune::text::with_families("Inter", "Inter");
    let (mut rt, host, sent) = floating(|ws| ws.settings.interface.fade_inactive_panes = true);
    assert_eq!(veiled(&rt), ["block:f", "block:t"]);
    focus_floating(&mut rt, "block:f");
    assert_eq!(
        veiled(&rt),
        ["block:a", "block:t"],
        "the tiled panes behind the focused card"
    );
    // The card's veil is its own: it ends at the card, over none of the pane behind it.
    focus_floating(&mut rt, "block:t");
    let (veil, card) = (rect(&rt, "pane-veil:block:f"), rect(&rt, "pane:block:f"));
    assert!(
        veil[0] >= card[0]
            && veil[1] >= card[1]
            && veil[0] + veil[2] <= card[0] + card[2]
            && veil[1] + veil[3] <= card[1] + card[3]
    );
    // A tiled zoom behind the floating card: the zoomed pane and the card are on screen.
    rt.update(|s, _| {
        let window = &mut s.hosts[0].model.views.get_mut("s").unwrap().windows[0];
        window.zoomed_block_id = Some("block:a".into());
        window.tiled_zoomed_block_id = Some("block:a".into());
        window.focused_block_id = Some("block:f".into());
    });
    settle(&mut rt);
    assert!(has(&rt, "pane:block:a") && has(&rt, "pane:block:f") && !has(&rt, "pane:block:t"));
    assert_eq!(veiled(&rt), ["block:a"]);
    // A minimized layer is not drawn, so the zoomed pane is alone and does not fade.
    rt.update(|s, _| {
        let window = &mut s.hosts[0].model.views.get_mut("s").unwrap().windows[0];
        window.layers[1].state = Some("minimized".into());
    });
    settle(&mut rt);
    assert_eq!(veiled(&rt), Vec::<String>::new());
    nothing(&host, &sent, "fading asks Rex for nothing");
}

#[test]
fn a_hover_focuses_once_after_its_delay_and_never_for_the_focused_pane() {
    // Off by default: resting on the other pane does nothing.
    let (mut rt, host, sent) = scene(|_| {});
    rest_in(&mut rt, "grid:block:c");
    nothing(&host, &sent, "default off");

    // Turned on under a resting pointer: the pane it never moved into is left alone.
    rt.update(|s, _| s.settings.interface.focus_follows_mouse = true);
    frames(&mut rt, 30);
    nothing(&host, &sent, "the pointer has not moved");

    // The focused pane: nothing to ask for, however long the pointer stays or moves.
    rest_in(&mut rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:b");
    for step in 0..10 {
        rt.pointer_move(x + step as f32, y);
        frames(&mut rt, 3);
    }
    nothing(&host, &sent, "already focused");

    // Into the other pane: nothing before the delay, then the one request a click sends.
    let (x, y) = centre(&rt, "grid:block:c");
    rt.pointer_move(x, y);
    let early = (FOCUS_AFTER.as_secs_f32() * 60.) as usize - 2;
    frames(&mut rt, early);
    nothing(&host, &sent, "before the delay");
    frames(&mut rt, 6);
    assert_eq!(asked(&sent), (vec!["block:c".to_owned()], vec![]));
    // Rex has not answered yet. Staying and moving inside the pane asks nothing more.
    for step in 0..20 {
        rt.pointer_move(x + step as f32, y + step as f32);
        frames(&mut rt, 3);
    }
    frames(&mut rt, 60);
    nothing(&host, &sent, "once for the pane, not once a move");

    // Rex answers; back over the first pane is a new change, asked for once.
    focus(&mut rt, "block:c");
    rest_in(&mut rt, "grid:block:b");
    assert_eq!(asked(&sent), (vec!["block:b".to_owned()], vec![]));
    frames(&mut rt, 60);
    nothing(&host, &sent, "once");
    // A header is part of its pane: its name, and a button on it, focus the pane too.
    focus(&mut rt, "block:b");
    rest_in(&mut rt, "pane-name:block:c");
    assert_eq!(asked(&sent), (vec!["block:c".to_owned()], vec![]));
    focus(&mut rt, "block:c");
    assert!(!has(&rt, "pane-close:block:b"));
    let [x, y, w, h] = rect(&rt, "pane-actions:block:b");
    rt.pointer_move(x + w - 12., y + h / 2.);
    frames(&mut rt, 3);
    assert!(has(&rt, "pane-close:block:b"));
    rest_in(&mut rt, "pane-close:block:b");
    assert_eq!(asked(&sent), (vec!["block:b".to_owned()], vec![]));
    // Hovering changed no state ahead of the server and took the keyboard from nothing.
    assert_eq!(rt.state.focused_block().as_deref(), Some("block:c"));
    assert_eq!(asked(&host), (vec![], vec![]));
}

#[test]
fn a_pass_over_a_pane_and_a_gutter_focus_nothing() {
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    // Across the other pane and back, quicker than the delay.
    let (x, y) = centre(&rt, "grid:block:c");
    rt.pointer_move(x, y);
    frames(&mut rt, 3);
    let (bx, by) = centre(&rt, "grid:block:b");
    rt.pointer_move(bx, by);
    frames(&mut rt, 60);
    nothing(&host, &sent, "too quick to mean it");
    // The gutter between the cards belongs to neither pane.
    let (dx, dy) = centre(&rt, "divider:block:b:block:c");
    rt.pointer_move(dx, dy);
    frames(&mut rt, 60);
    nothing(&host, &sent, "the divider is not a pane");
}

#[test]
fn a_held_button_or_a_drag_never_lets_a_hover_focus() {
    // A selection dragged from the focused pane into the other one.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    let (bx, by) = centre(&rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    rt.pointer_down(bx, by);
    rt.pointer_move(x, y);
    frames(&mut rt, 60);
    let (focus, other) = asked(&sent);
    assert_eq!(focus, Vec::<String>::new(), "held: no focus");
    assert!(
        other.iter().all(|kind| kind == "terminal"),
        "only the selection's own reports: {other:?}"
    );
    // Released, and moved on inside the pane a frame later, before any delay could pass:
    // the pane was entered with a button held, and stays that way until the pointer leaves.
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    rt.pointer_move(x + 4., y);
    frames(&mut rt, 30);
    assert_eq!(
        asked(&sent).0,
        Vec::<String>::new(),
        "an overshoot is not a crossing"
    );
    for step in 0..6 {
        rt.pointer_move(x + 4. + step as f32, y + step as f32);
        frames(&mut rt, 10);
    }
    assert_eq!(
        asked(&sent).0,
        Vec::<String>::new(),
        "however it moves there"
    );
    assert_eq!(asked(&host), (vec![], vec![]));
    // Out and back in with no button held is a crossing: exactly one request.
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent), (vec!["block:c".to_owned()], vec![]));
    frames(&mut rt, 60);
    nothing(&host, &sent, "once");

    // Leaving for the gutter, or for the toolbar, and coming back is a crossing too.
    for outside in ["gutter", "toolbar"] {
        let (mut rt, host, sent) = scene(follows);
        rest_in(&mut rt, "grid:block:b");
        let (bx, by) = centre(&rt, "grid:block:b");
        let (x, y) = centre(&rt, "grid:block:c");
        rt.pointer_down(bx, by);
        rt.pointer_move(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        rt.pointer_move(x + 4., y);
        frames(&mut rt, 30);
        assert_eq!(asked(&sent).0, Vec::<String>::new(), "{outside}: overshoot");
        let (ox, oy) = if outside == "gutter" {
            centre(&rt, "divider:block:b:block:c")
        } else {
            (x, 20.)
        };
        rt.pointer_move(ox, oy);
        frames(&mut rt, 4);
        rt.pointer_move(x, y);
        frames(&mut rt, 30);
        assert_eq!(asked(&sent).0, ["block:c"], "back from the {outside}");
        assert_eq!(asked(&host), (vec![], vec![]));
    }

    // A quick pass over the pane into the gutter, then a divider dragged back into it and
    // dropped: the earlier pass does not make the drag a crossing.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    let (dx, dy) = centre(&rt, "divider:block:b:block:c");
    rt.pointer_move(x, y);
    rt.frame(1. / 60.);
    rt.pointer_move(dx, dy);
    rt.frame(1. / 60.);
    rt.pointer_down(dx, dy);
    rt.pointer_move(dx + 40., dy);
    rt.pointer_up(dx + 40., dy);
    rt.frame(1. / 60.);
    rt.pointer_move(dx + 44., dy);
    frames(&mut rt, 60);
    assert_eq!(asked(&sent).0, Vec::<String>::new(), "dropped in the pane");
    assert_eq!(asked(&host).0, Vec::<String>::new());

    // The secondary button, held and moved across.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    let (bx, by) = centre(&rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    rt.secondary_down(bx, by);
    rt.pointer_move(x, y);
    frames(&mut rt, 60);
    nothing(&host, &sent, "secondary held");
    rt.secondary_up(x, y);
    frames(&mut rt, 60);
    nothing(&host, &sent, "and released at rest");

    // The middle button, with PRIMARY paste taking middle presses.
    let (mut rt, host, sent) = scene(|ws| {
        follows(ws);
        ws.settings.terminal.primary_selection = true;
    });
    rest_in(&mut rt, "grid:block:b");
    let (bx, by) = centre(&rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    rt.button_down(bx, by, PointerButton::Middle);
    rt.pointer_move(x, y);
    frames(&mut rt, 60);
    assert_eq!(asked(&sent).0, Vec::<String>::new(), "middle held");
    assert_eq!(asked(&host), (vec![], vec![]));

    // A split divider dragged into the other pane.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    let (dx, dy) = centre(&rt, "divider:block:b:block:c");
    rt.pointer_down(dx, dy);
    rt.pointer_move(dx + 120., dy);
    frames(&mut rt, 60);
    assert!(rt.state.drag.is_some(), "the divider is held");
    assert_eq!(asked(&sent).0, Vec::<String>::new(), "divider drag");
    assert_eq!(asked(&host).0, Vec::<String>::new());
    rt.pointer_up(dx + 120., dy);
    frames(&mut rt, 60);
    assert_eq!(asked(&sent).0, Vec::<String>::new());
    assert_eq!(asked(&host).0, Vec::<String>::new());

    // A finger: dragged from one pane into the other and lifted there.
    let (mut rt, host, sent) = scene(follows);
    let (bx, by) = centre(&rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    use rune::TouchPhase::*;
    rt.touch(1, Started, bx, by, 0.);
    rt.frame(1. / 60.);
    for step in 1..=8 {
        let t = step as f32 / 8.;
        rt.touch(
            1,
            Moved,
            bx + (x - bx) * t,
            by + (y - by) * t,
            f64::from(step) * 0.016,
        );
        rt.frame(1. / 60.);
    }
    frames(&mut rt, 30);
    rt.touch(1, Ended, x, y, 0.8);
    frames(&mut rt, 60);
    assert_eq!(
        asked(&sent).0,
        Vec::<String>::new(),
        "a finger has no hover"
    );
    assert_eq!(asked(&host), (vec![], vec![]));
}

#[test]
fn a_popup_dialog_prompt_copy_mode_find_bar_or_unfocused_window_keeps_focus_where_it_is() {
    use rex_rune::connection::prompt::{PromptEvent, PromptEventKind};
    type Open = fn(&mut Workspace, &mut rune::Tx);
    let cases: [(&str, Open); 7] = [
        ("pane menu", |s, _| s.pane_menu("block:b".into(), None)),
        ("commands", |s, _| s.picker(false)),
        ("settings", |s, tx| s.perform(Intent::Settings, tx)),
        ("script prompt", |s, tx| {
            let epoch = s.hosts[0].model.connection_epoch;
            s.process_prompt_events_at(
                0,
                std::collections::VecDeque::from([PromptEvent {
                    epoch,
                    kind: PromptEventKind::Requested(super::prompt_tests::input_prompt(
                        "call-1", "Deploy?",
                    )),
                }]),
                std::time::Instant::now(),
                tx,
            );
            assert!(s.is_prompt_open(), "the prompt opened");
        }),
        ("copy mode", |s, tx| {
            s.enter_copy_mode(tx);
            assert!(s.in_copy_mode());
        }),
        ("find bar", |s, _| {
            s.open_search();
            assert!(s.active_terminal().unwrap().search.is_some());
        }),
        // A file dragged in from another app, over the focused pane and on its way across.
        ("file drag", |s, _| {
            s.drop_hover = Some(s.term_key("block:b"))
        }),
    ];
    for (name, open) in cases {
        let (mut rt, host, sent) = scene(follows);
        rest_in(&mut rt, "grid:block:b");
        rt.update(open);
        settle(&mut rt);
        sent.drain();
        host.drain();
        rest_in(&mut rt, "grid:block:c");
        let (x, y) = centre(&rt, "grid:block:c");
        for step in 0..6 {
            rt.pointer_move(x + step as f32, y);
            frames(&mut rt, 10);
        }
        assert_eq!(asked(&sent).0, Vec::<String>::new(), "{name}");
        assert_eq!(asked(&host).0, Vec::<String>::new(), "{name}");
        assert_eq!(rt.state.focused_block().as_deref(), Some("block:b"));
        // Nothing the pointer passed over was ended, closed or cleared for it.
        match name {
            "copy mode" => assert!(rt.state.in_copy_mode()),
            "find bar" => assert!(rt.state.active_terminal().unwrap().search.is_some()),
            "file drag" => assert!(rt.state.drop_hover.is_some()),
            _ => assert!(rt.state.panel.is_some(), "{name} is still open"),
        }
    }

    // The window without focus: nothing, and coming back with the pointer where it was
    // focuses nothing either.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    rt.window_focus(false);
    frames(&mut rt, 4);
    assert!(!rt.state.window_focused);
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, Vec::<String>::new(), "unfocused window");
    rt.window_focus(true);
    frames(&mut rt, 60);
    assert_eq!(
        asked(&sent).0,
        Vec::<String>::new(),
        "focus came back, pointer at rest"
    );
    let (_, other) = asked(&host);
    assert_eq!(
        other,
        ["claim"],
        "focus-in keeps its existing claim, and adds nothing"
    );
    // The pointer crossing into a pane again is an ordinary hover.
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, ["block:c"]);
}

#[test]
fn a_resting_pointer_never_takes_focus_from_the_keyboard_or_a_new_layout() {
    // Rex moved focus (a key, another client): the pointer still resting in the pane it
    // focused, or moving inside it, does not take it back.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, ["block:c"]);
    focus(&mut rt, "block:c");
    focus(&mut rt, "block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    for step in 0..10 {
        rt.pointer_move(x + step as f32, y);
        frames(&mut rt, 10);
    }
    nothing(&host, &sent, "the keyboard's choice stands");

    // A tab switched to under a resting pointer: the pane that appears there keeps the
    // focus Rex gave its tab.
    let (mut ws, host) = tabbed_workspace("single");
    follows(&mut ws);
    let (sender, sent) = flume::unbounded();
    for block in ["block:a", "block:b", "block:c"] {
        framed_terminal(&mut ws, block, &sender, b"$ ");
    }
    let mut rt = runtime(ws);
    settle(&mut rt);
    let [x, y, w, h] = rect(&rt, "grid:block:a");
    // Where the split tab's second pane will be.
    rt.pointer_move(x + w * 0.8, y + h / 2.);
    frames(&mut rt, 30);
    sent.drain();
    host.drain();
    rt.update(|s, _| {
        s.hosts[0].model.local_tabs.insert(
            "s".into(),
            LocalTab {
                window_id: "split".into(),
                index: 1,
                choice_seq: 0,
            },
        );
    });
    settle(&mut rt);
    let [cx, cy, cw, ch] = rect(&rt, "pane:block:c");
    let (px, py) = rt.pointer().unwrap();
    assert!(
        px > cx && px < cx + cw && py > cy && py < cy + ch,
        "the pointer rests on it"
    );
    frames(&mut rt, 60);
    assert_eq!(
        asked(&sent).0,
        Vec::<String>::new(),
        "it only appeared there"
    );
    assert_eq!(asked(&host).0, Vec::<String>::new());
    // Out and back in is a crossing, and focuses it.
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, ["block:c"]);
}

#[test]
fn a_hover_sends_no_input_keeps_selections_and_ends_a_focus_walk_only_when_it_focuses() {
    let (mut rt, host, sent) = scene(|ws| {
        follows(ws);
        for block in ["block:b", "block:c"] {
            let key = ws.term_key(block);
            let t = ws.terminals.get_mut(&key).unwrap();
            t.selection = Some((40, 44));
            std::sync::Arc::make_mut(t.frame.as_mut().unwrap()).selection_rows[1] = Some((0, 4));
        }
    });
    let walk = Walk {
        host: rt.state.hosts[0].id,
        epoch: 0,
        scope: FocusHistoryScope::Any,
        cursor: Some(55),
        pending_id: None,
        pending_deadline: None,
    };
    rt.update(|s, _| s.focus_history.walk = Some(walk.clone()));
    let grids: Vec<_> = ["block:b", "block:c"]
        .iter()
        .map(|b| subtree(&rt, &format!("grid:{b}")))
        .collect();

    // Over the focused pane, and a pass over the other: nothing is asked, so the walk goes on.
    rest_in(&mut rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    rt.pointer_move(x, y);
    frames(&mut rt, 3);
    rest_in(&mut rt, "grid:block:b");
    nothing(&host, &sent, "nothing asked");
    assert_eq!(rt.state.focus_history.walk, Some(walk.clone()));

    // Suppressed (a popup is open): the walk is not this hover's to end.
    rt.update(|s, _| {
        s.pane_menu("block:b".into(), None);
        s.focus_history.walk = Some(walk.clone());
    });
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, Vec::<String>::new());
    assert_eq!(rt.state.focus_history.walk, Some(walk.clone()));
    rt.update(|s, tx| {
        s.close_panel(tx);
        s.focus_history.walk = Some(walk.clone());
    });
    rest_in(&mut rt, "grid:block:b");
    sent.drain();
    host.drain();

    // A hover that focuses is a focus move like a click: one request, and the walk ends.
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(
        asked(&sent),
        (vec!["block:c".to_owned()], vec![]),
        "the focus request and no terminal input"
    );
    assert_eq!(asked(&host), (vec![], vec![]));
    assert_eq!(rt.state.focus_history.walk, None);
    // Both selections, and every cell under them, as they were.
    for (block, before) in ["block:b", "block:c"].iter().zip(&grids) {
        let key = rt.state.term_key(block);
        assert_eq!(rt.state.terminals[&key].selection, Some((40, 44)));
        assert_same(before, &subtree(&rt, &format!("grid:{block}")));
    }
    assert!(rt.state.claimed.is_empty());

    // A request that could not be queued (the host's worker is gone) asked for nothing: the
    // walk is not ended for it.
    let (mut rt, host, sent) = scene(follows);
    drop(sent);
    rest_in(&mut rt, "grid:block:b");
    rt.update(|s, _| s.focus_history.walk = Some(walk.clone()));
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(rt.state.focus_history.walk, Some(walk));
    assert_eq!(asked(&host), (vec![], vec![]));
}

#[test]
fn a_hover_asks_only_the_connection_the_pointer_crossed_in_on() {
    // The host reconnects during the delay and the pane comes back under the same id: the
    // crossing was into the old connection's pane, and asks nothing of the new one.
    let (mut rt, host, sent) = scene(follows);
    rest_in(&mut rt, "grid:block:b");
    let (x, y) = centre(&rt, "grid:block:c");
    rt.pointer_move(x, y);
    frames(&mut rt, 3);
    rt.update(|s, _| s.hosts[0].model.connection_epoch += 1);
    frames(&mut rt, 60);
    nothing(&host, &sent, "a stale crossing");
    rt.pointer_move(x + 4., y);
    frames(&mut rt, 30);
    nothing(&host, &sent, "still the same stay");
    // Crossing in again is on the new connection.
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent), (vec!["block:c".to_owned()], vec![]));
    assert_eq!(asked(&host), (vec![], vec![]));

    // The host drops during the delay: nothing is sent into a connection that is gone.
    rest_in(&mut rt, "grid:block:b");
    rt.pointer_move(x, y);
    frames(&mut rt, 3);
    rt.update(|s, _| s.hosts[0].model.connected = false);
    frames(&mut rt, 60);
    nothing(&host, &sent, "disconnected");
}

#[test]
fn a_floating_pane_takes_a_hover_like_a_click_and_hides_the_pane_under_it() {
    let (mut rt, host, sent) = floating(follows);
    // The uncovered left edge of the tiled pane, then onto the card over its middle.
    let [ax, ay, _, ah] = rect(&rt, "pane:block:a");
    rt.pointer_move(ax + 20., ay + ah / 2.);
    frames(&mut rt, 30);
    nothing(&host, &sent, "already focused");
    rest_in(&mut rt, "grid:block:f");
    assert_eq!(
        asked(&sent),
        (vec!["block:f".to_owned()], vec![]),
        "focus alone: no raise, as a click on its terminal"
    );
    assert_eq!(asked(&host), (vec![], vec![]));
    focus_floating(&mut rt, "block:f");
    // Still over the card: the tiled pane under it heard nothing.
    frames(&mut rt, 60);
    nothing(&host, &sent, "the pane under the card");
    // Off the card onto the other tiled pane's uncovered edge.
    let [tx, ty, tw, th] = rect(&rt, "pane:block:t");
    rt.pointer_move(tx + tw - 20., ty + th / 2.);
    frames(&mut rt, 30);
    assert_eq!(asked(&sent), (vec!["block:t".to_owned()], vec![]));
    assert_eq!(asked(&host), (vec![], vec![]));
}

/// Real-font evidence only when requested; run individually, never with parallel font loaders.
#[test]
#[ignore = "real-font captures: run alone with --ignored and REX_TEST_SNAP_DIR"]
fn pane_fade_focus_draw() {
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _host) = tabbed_workspace("split");
    let (sender, sent) = flume::unbounded();
    for block in ["block:b", "block:c"] {
        framed_terminal(
            &mut ws,
            block,
            &sender,
            b"\x1b[31mred output\x1b[0m unchanged\r\n\x1b[1;32m$\x1b[0m cargo test\r\n\x1b[44;97m status \x1b[0m \x1b[2mdim\x1b[0m \x1b[33mwarning\x1b[0m",
        );
    }
    cues(&mut ws);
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
    rt.update(|s, _| s.settings.interface.fade_inactive_panes = true);
    settle(&mut rt);
    camera.snap(&mut rt, "panes-faded");
    // Focus follows mouse: the pointer rests in the faded pane and Rex answers.
    rt.update(|s, _| s.settings.interface.focus_follows_mouse = true);
    settle(&mut rt);
    sent.drain();
    rest_in(&mut rt, "grid:block:b");
    rest_in(&mut rt, "grid:block:c");
    assert_eq!(asked(&sent).0, ["block:c"]);
    focus(&mut rt, "block:c");
    settle(&mut rt);
    camera.snap(&mut rt, "panes-faded-hover-focused");
    rt.pointer_move(0., 0.);
    rt.update(|s, _| {
        s.settings.pane_density = PaneDensity::Compact;
        s.settings.pane_header = PaneHeader::Hidden;
    });
    settle(&mut rt);
    camera.snap(&mut rt, "panes-faded-compact");
    rt.update(|s, _| {
        s.settings.pane_density = PaneDensity::Comfortable;
        s.settings.pane_header = PaneHeader::Auto;
    });
    rt.update(|s, tx| {
        s.set_chrome(rex_rune::settings::ChromeTheme::light_default(), tx);
        // The terminals a light theme's server would send: its background and text.
        for block in ["block:b", "block:c"] {
            framed_terminal(
                s,
                block,
                &sender,
                b"\x1b]11;#fdf6e3\x07\x1b]10;#586e75\x07\x1b[31mred output\x1b[0m unchanged\r\n\x1b[1;32m$\x1b[0m cargo test\r\n\x1b[44;97m status \x1b[0m \x1b[2mdim\x1b[0m \x1b[33mwarning\x1b[0m",
            );
        }
    });
    settle(&mut rt);
    camera.snap(&mut rt, "panes-faded-light");
    rt.update(|s, tx| {
        s.set_chrome(rex_rune::settings::ChromeTheme::Midnight, tx);
        s.perform(Intent::Settings, tx);
        tx.scroll_center("fade-inactive-panes");
    });
    settle(&mut rt);
    camera.snap(&mut rt, "pane-fade-focus-settings");
}
