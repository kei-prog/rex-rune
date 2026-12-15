//! The cursor's blink (`cursor_blink.rs`): steady and timer-free by default, one phase on
//! the injected clock, drawn at once for typing and for output at the cursor, and never for
//! a cursor that does not have the keyboard.
use super::pane_verb_tests::framed_terminal;
use super::*;
use rex_rune::{settings::terminal::CursorBlink, terminal::Renderer};
use std::sync::Arc;

const CURSOR: &str = "gblock:a/cursor";

/// A one-pane tab at a prompt, polled as the app is, with the blink at `speed`.
fn blinking(speed: CursorBlink) -> Rig {
    let (mut ws, host) = tabbed_workspace("single");
    ws.settings.terminal.cursor_blink = speed;
    let (sender, pty) = flume::unbounded();
    let terminal = framed_terminal(&mut ws, "block:a", &sender, b"$ ");
    let mut rt = polled_runtime(ws);
    quiet(&mut rt);
    // A cycle begins at the first poll from here, whatever the fixture's own frames did.
    rt.update(|s, _| s.typed_into_terminal());
    rt.frame(0.001);
    host.drain();
    pty.drain();
    Rig {
        rt,
        host,
        pty,
        terminal,
    }
}

/// Leaves the runtime with no wake but the blink's: the fixture's first layout schedules a
/// window-size save on the real clock, which these frames never reach.
fn quiet(rt: &mut Runtime<Workspace>) {
    rt.update(|s, _| s.resized = None);
    rt.frame(2.);
}

struct Rig {
    rt: Runtime<Workspace>,
    host: flume::Receiver<HostCommand>,
    pty: flume::Receiver<HostCommand>,
    terminal: ghostty_vt::Terminal,
}

impl Rig {
    fn shown(&self) -> bool {
        has(&self.rt, CURSOR)
    }

    fn running(&self) -> bool {
        self.rt.state.cursor_blink.running()
    }

    /// How long until the runtime next wakes; none when nothing asked it to.
    fn wake(&self) -> Option<f64> {
        Some(self.rt.wake_deadline()? - self.rt.clock())
    }

    /// The program writes `output`, and its frame reaches the pane as a host wake brings it.
    fn output(&mut self, block: &str, output: &[u8]) {
        self.terminal.vt_write(output);
        let frame = Arc::new(Renderer::new().unwrap().frame(&self.terminal).unwrap());
        self.rt.update(move |s, _| {
            let key = s.term_key(block);
            s.terminals[&key].connection.model.lock().unwrap().frame = Some(frame);
            s.refresh_terminal(&key);
        });
    }

    fn type_a(&mut self) {
        self.rt.key(KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods::default(),
        });
    }
}

#[test]
fn blink_speed_off_keeps_the_cursor_steady_and_asks_for_no_wake() {
    let mut rig = blinking(CursorBlink::Off);
    for _ in 0..12 {
        rig.rt.frame(0.25);
        assert!(rig.shown() && !rig.running());
        assert_eq!(rig.wake(), None, "nothing wakes an idle window");
    }
    // Its poll changes nothing, so no frame is drawn for it either.
    let clock = rig.rt.clock();
    assert!(
        !rig.rt
            .state
            .poll_cursor_blink(clock, &mut rune::Tx::default())
    );
    assert_eq!(rig.wake(), None);
}

#[test]
fn the_cursor_is_drawn_for_the_first_half_of_each_cycle_and_wakes_only_at_phase_changes() {
    for (speed, cycle) in [
        (CursorBlink::Slow, 1.6),
        (CursorBlink::Normal, 1.2),
        (CursorBlink::Fast, 0.8),
    ] {
        let mut rig = blinking(speed);
        let half = cycle / 2.;
        let began = rig.rt.clock();
        assert!(rig.shown() && rig.running());
        let wake = rig.wake().expect("the next phase change");
        assert!((wake - half).abs() < 0.002, "{speed:?} wakes in {wake}");
        for (step, shown) in [
            (half - 0.02, true),
            (0.04, false),
            (half - 0.04, false),
            (0.04, true),
            (half, false),
            (half, true),
        ] {
            rig.rt.frame(step);
            assert_eq!(
                rig.shown(),
                shown,
                "{speed:?} at {}",
                rig.rt.clock() - began
            );
            // The input method's anchor stays where typing goes in both phases.
            assert!(has(&rig.rt, "gblock:a/ime"));
            // The one wake asked for is the next phase change: never a frame in between.
            let (wake, phase) = (rig.wake().unwrap(), (rig.rt.clock() - began) % half);
            assert!(
                (wake - (half - phase)).abs() < 0.002,
                "{speed:?} wakes in {wake}"
            );
        }
        assert!(rig.host.is_empty() && rig.pty.is_empty(), "nothing is sent");
    }
}

#[test]
fn a_custom_cycle_is_used_within_its_bounds() {
    let mut rig = blinking(CursorBlink::Custom);
    for (ms, half) in [(400, 0.2), (3000, 1.5), (50, 0.2)] {
        rig.rt.update(move |s, _| {
            s.settings.terminal.cursor_blink_ms = ms;
            // As after typing: the next poll begins a cycle.
            s.typed_into_terminal();
        });
        rig.rt.frame(0.001);
        rig.rt.frame(half - 0.02);
        assert!(rig.shown(), "{ms} ms");
        rig.rt.frame(0.04);
        assert!(!rig.shown(), "{ms} ms");
    }
}

#[test]
fn typing_draws_the_cursor_at_once_and_holds_it_for_half_a_cycle() {
    let mut rig = blinking(CursorBlink::Normal);
    rig.rt.frame(0.7);
    assert!(!rig.shown());
    rig.type_a();
    rig.rt.frame(0.001);
    assert!(rig.shown(), "the key press draws it");
    let keys = rig.pty.try_iter().count();
    assert_eq!(keys, 1, "one key reached the terminal, and nothing else");
    rig.rt.frame(0.55);
    assert!(rig.shown(), "held for the half cycle after the key");
    rig.rt.frame(0.1);
    assert!(!rig.shown(), "then it blinks again");
    assert!(rig.host.is_empty() && rig.pty.is_empty());
}

#[test]
fn output_on_the_cursors_row_and_cursor_movement_draw_it_at_once() {
    for output in [b"ls".as_slice(), b"\x1b[3;7H", b"\r\n"] {
        let mut rig = blinking(CursorBlink::Normal);
        rig.rt.frame(0.7);
        assert!(!rig.shown());
        rig.output("block:a", output);
        rig.rt.frame(0.001);
        assert!(rig.shown(), "{output:?}");
        rig.rt.frame(0.55);
        assert!(rig.shown(), "{output:?} holds it");
        rig.rt.frame(0.1);
        assert!(!rig.shown());
    }
    // Output that leaves the cursor and its row alone does not.
    let mut rig = blinking(CursorBlink::Normal);
    rig.rt.frame(0.7);
    rig.output("block:a", b"\x1b7\x1b[4;1Hstatus\x1b8");
    rig.rt.frame(0.001);
    assert!(!rig.shown());
}

#[test]
fn only_the_pane_with_the_keyboard_blinks() {
    let (mut ws, host) = tabbed_workspace("split");
    ws.settings.terminal.cursor_blink = CursorBlink::Fast;
    let (sender, pty) = flume::unbounded();
    framed_terminal(&mut ws, "block:b", &sender, b"$ ");
    let mut other = framed_terminal(&mut ws, "block:c", &sender, b"agent> ");
    let mut rt = polled_runtime(ws);
    quiet(&mut rt);
    rt.update(|s, _| s.typed_into_terminal());
    rt.frame(0.001);
    host.drain();
    let (active, inactive) = ("gblock:b/cursor", "gblock:c/cursor");
    let hollow = |rt: &Runtime<Workspace>, key: &str| {
        let cursor = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key));
        cursor.map(|e| e.fill.a == 0.)
    };
    assert_eq!(hollow(&rt, active), Some(false));
    rt.frame(0.45);
    assert_eq!(hollow(&rt, active), None, "the off half");
    assert_eq!(hollow(&rt, inactive), Some(true), "the hollow block stays");
    // Output in the other pane is not activity at the cursor that blinks.
    other.vt_write(b"working");
    let frame = Arc::new(Renderer::new().unwrap().frame(&other).unwrap());
    rt.update(move |s, _| {
        let key = s.term_key("block:c");
        s.terminals[&key].connection.model.lock().unwrap().frame = Some(frame);
        s.refresh_terminal(&key);
    });
    rt.frame(0.001);
    assert_eq!(hollow(&rt, active), None);
    assert_eq!(hollow(&rt, inactive), Some(true));

    for _ in 0..4 {
        rt.frame(0.4);
    }
    assert!(
        host.is_empty() && pty.is_empty(),
        "blinking claims no pane, resizes nothing and types nothing"
    );

    // An unfocused window shows two steady hollow blocks and stops the timer.
    rt.update(|s, _| s.window_focus(false));
    for _ in 0..5 {
        rt.frame(0.3);
        assert_eq!(hollow(&rt, active), Some(true));
        assert_eq!(hollow(&rt, inactive), Some(true));
        assert!(!rt.state.cursor_blink.running());
        assert_eq!(rt.wake_deadline(), None);
    }
    // Coming back starts with the cursor drawn.
    rt.update(|s, _| s.window_focus(true));
    rt.frame(0.001);
    assert_eq!(hollow(&rt, active), Some(false));
    assert!(rt.state.cursor_blink.running());
    rt.frame(0.45);
    assert_eq!(hollow(&rt, active), None);
    rt.frame(0.4);

    // A panel takes the keyboard: the pane's cursor is hollow and steady under it.
    rt.update(|s, tx| s.perform(Intent::Switcher, tx));
    for _ in 0..5 {
        rt.frame(0.3);
        assert_eq!(hollow(&rt, active), Some(true));
        assert!(!rt.state.cursor_blink.running());
    }
    assert!(pty.is_empty(), "no input reached a terminal");
}

#[test]
fn reduced_motion_a_hidden_cursor_and_a_window_out_of_sight_never_blink() {
    // The system's reduced motion.
    let mut rig = blinking(CursorBlink::Fast);
    rig.rt.set_system_reduced_motion(true);
    rig.rt.frame(0.001);
    for _ in 0..6 {
        rig.rt.frame(0.25);
        assert!(rig.shown() && !rig.running());
        assert_eq!(rig.wake(), None);
    }
    rig.rt.set_system_reduced_motion(false);
    rig.rt.frame(0.001);
    rig.rt.frame(0.001);
    assert!(rig.running());
    rig.rt.frame(0.45);
    assert!(!rig.shown());

    // A cursor the program hid has nothing to blink.
    rig.output("block:a", b"\x1b[?25l");
    for _ in 0..4 {
        rig.rt.frame(0.25);
        assert!(!rig.shown() && !rig.running());
        assert_eq!(rig.wake(), None);
    }
    rig.output("block:a", b"\x1b[?25h");
    rig.rt.frame(0.001);
    assert!(rig.shown() && rig.running());

    // The find field has the keys: the pane's cursor is hollow and steady.
    rig.rt.update(|s, _| s.open_search());
    for _ in 0..4 {
        rig.rt.frame(0.25);
        assert!(rig.shown() && !rig.running());
    }
}

#[test]
fn a_program_that_asks_for_a_steady_cursor_keeps_it_unless_force_style_is_on() {
    let mut rig = blinking(CursorBlink::Fast);
    for (asked, steady) in [
        (b"\x1b[2 q".as_slice(), true),
        (b"\x1b[1 q", false),
        (b"\x1b[4 q", true),
        (b"\x1b[0 q", false),
        (b"\x1b[6 q", true),
        (b"\x1b[5 q", false),
        (b"\x1b[?12l", true),
        (b"\x1b[?12h", false),
    ] {
        rig.output("block:a", asked);
        rig.rt.frame(0.001);
        let mut phases = Vec::new();
        for _ in 0..8 {
            rig.rt.frame(0.1);
            phases.push(rig.shown());
        }
        assert_eq!(rig.running(), !steady, "{asked:?}");
        assert_eq!(
            phases.iter().all(|shown| *shown),
            steady,
            "{asked:?}: {phases:?}"
        );
    }
    // Force style ignores the program's request, its steadiness included.
    rig.output("block:a", b"\x1b[6 q");
    rig.rt.frame(0.001);
    assert!(!rig.running());
    rig.rt
        .update(|s, _| s.settings.terminal.cursor_force = true);
    rig.rt.frame(0.001);
    assert!(rig.running() && rig.shown());
    rig.rt.frame(0.45);
    assert!(!rig.shown());
}

#[test]
fn the_settings_preview_blinks_alone_and_only_while_it_is_on_screen() {
    let mut rig = blinking(CursorBlink::Fast);
    let preview = "cursor-preview-sample/cursor";
    rig.rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.open_section(crate::app::panel::SettingsSection::Terminal);
    });
    rig.rt.frame(0.5);
    // The Cursor card is below the fold: nothing blinks for a preview nobody sees.
    assert!(!rig.running() && rig.shown());
    assert_eq!(rig.wake(), None);
    let rect = super::pane_verb_tests::rect;
    let scroll_by = |rig: &mut Rig, points: f32| {
        let page = rect(&rig.rt, "settings-scroll:terminal");
        let (x, y) = (page[0] + page[2] / 2., page[1] + page[3] / 2.);
        rig.rt.pointer_move(x, y);
        rig.rt.wheel(x, y, -points);
        for _ in 0..60 {
            rig.rt.frame(1. / 60.);
        }
    };
    let page = rect(&rig.rt, "settings-scroll:terminal");
    let down = rect(&rig.rt, "cursor-preview")[1] - (page[1] + page[3] / 2.);
    scroll_by(&mut rig, down);
    assert!(rig.running(), "the preview came on screen");
    let mut phases = Vec::new();
    for _ in 0..16 {
        rig.rt.frame(0.1);
        phases.push(has(&rig.rt, preview));
        assert!(rig.shown(), "the pane under Settings is steady");
    }
    assert!(
        phases.contains(&true) && phases.contains(&false),
        "{phases:?}"
    );
    // Scrolled away again, and then on another page, it stops and its wake is cancelled.
    scroll_by(&mut rig, -down);
    assert!(!rig.running());
    assert_eq!(rig.wake(), None);
    scroll_by(&mut rig, down);
    assert!(rig.running());
    rig.rt
        .update(|s, _| s.open_section(crate::app::panel::SettingsSection::Interface));
    rig.rt.frame(0.45);
    assert!(!rig.running() && !rig.rt.state.cursor_blink.preview_shown);
    assert_eq!(rig.wake(), None);
}

#[test]
fn a_reset_moves_the_one_wake_and_turning_blink_off_cancels_it() {
    let mut rig = blinking(CursorBlink::Normal);
    let began = rig.rt.clock();
    assert!((rig.wake().unwrap() - 0.6).abs() < 0.002);
    // Typing 300 ms into the cycle: the one deadline is now half a cycle after the key,
    // and nothing is left at the boundary the cycle had before.
    rig.rt.frame(0.3);
    rig.type_a();
    rig.rt.frame(0.001);
    let moved = rig.rt.wake_deadline().unwrap();
    assert!(
        (moved - (began + 0.9)).abs() < 0.005,
        "{moved} from {began}"
    );
    rig.rt.frame(0.35);
    assert!(rig.shown(), "past the old boundary, still drawn");
    assert_eq!(
        rig.rt.wake_deadline(),
        Some(moved),
        "and no other wake fired or was added"
    );
    rig.rt.frame(0.3);
    assert!(!rig.shown());
    // Off: the pending wake is cancelled, not left to fire.
    rig.rt
        .update(|s, _| s.settings.terminal.cursor_blink = CursorBlink::Off);
    rig.rt.frame(0.001);
    assert!(rig.shown() && !rig.running());
    assert_eq!(rig.rt.wake_deadline(), None);
    rig.rt.frame(2.);
    assert_eq!(rig.rt.wake_deadline(), None);
}

#[test]
fn a_cursor_beyond_this_panes_edge_arms_no_blink() {
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.terminal.cursor_blink = CursorBlink::Fast;
    let (sender, _pty) = flume::unbounded();
    let mut terminal = framed_terminal(&mut ws, "block:b", &sender, b"$ ");
    framed_terminal(&mut ws, "block:c", &sender, b"$ ");
    let mut rt = polled_runtime_at(ws, (640., 480.));
    quiet(&mut rt);
    let key = rt.state.term_key("block:b");
    let cols = rt.state.terminals[&key].visible_cols(rt.state.metrics().cell);
    assert!(
        cols < 40,
        "the 40 column terminal is wider than this pane: {cols}"
    );
    let mut write = |rt: &mut Runtime<Workspace>, output: String| {
        terminal.vt_write(output.as_bytes());
        let frame = Arc::new(Renderer::new().unwrap().frame(&terminal).unwrap());
        let key = key.clone();
        rt.update(move |s, _| {
            s.terminals[&key].connection.model.lock().unwrap().frame = Some(frame);
            s.refresh_terminal(&key);
        });
        rt.frame(0.001);
    };
    assert!(rt.state.cursor_blink.running());
    // As when another client sizes the terminal wider: the cursor is past the last column
    // this pane shows.
    write(&mut rt, format!("\x1b[1;{}H", cols + 1));
    assert!(!rt.state.cursor_blink.running());
    assert_eq!(rt.wake_deadline(), None);
    // Back inside the pane, it blinks again.
    write(&mut rt, format!("\x1b[1;{cols}H"));
    assert!(rt.state.cursor_blink.running());
    rt.frame(0.45);
    assert!(!has(&rt, "gblock:b/cursor"));
}

/// The two phases in a pane and the Cursor card with Custom chosen (run alone with
/// `--ignored` and `REX_TEST_SNAP_DIR`).
#[test]
#[ignore = "real-font captures: run alone with --ignored and REX_TEST_SNAP_DIR"]
fn cursor_blink_draw() {
    use super::pane_verb_tests::Camera;
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.terminal.cursor_blink = CursorBlink::Normal;
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:b",
        &sender,
        b"$ cargo test\r\n3 passed\r\n$ ",
    );
    framed_terminal(&mut ws, "block:c", &sender, b"agent> ");
    let mut rt = Runtime::with_text(
        ws,
        view,
        (1024., 700.),
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    rt.poll = Some(crate::app::poll);
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
    rt.update(|s, _| s.typed_into_terminal());
    rt.frame(0.001);
    rt.frame(0.3);
    assert!(has(&rt, "gblock:b/cursor"));
    camera.snap(&mut rt, "cursor-blink-on");
    rt.frame(0.6);
    assert!(!has(&rt, "gblock:b/cursor") && has(&rt, "gblock:c/cursor"));
    camera.snap(&mut rt, "cursor-blink-off");
    rt.update(|s, tx| {
        s.settings.terminal.cursor_blink = CursorBlink::Custom;
        s.perform(Intent::Settings, tx);
        s.open_section(crate::app::panel::SettingsSection::Terminal);
    });
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
    let rect = super::pane_verb_tests::rect;
    let (scroll, field) = (
        rect(&rt, "settings-scroll:terminal"),
        rect(&rt, "cursor-blink-cycle"),
    );
    let (x, y) = (scroll[0] + scroll[2] / 2., scroll[1] + scroll[3] / 2.);
    rt.pointer_move(x, y);
    rt.wheel(x, y, y - field[1]);
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
    // The drawn half of a cycle.
    while !has(&rt, "cursor-preview-sample/cursor") {
        rt.frame(0.05);
    }
    camera.snap(&mut rt, "cursor-blink-settings");
}
