//! Headless UI tests for keyboard link & code hints (`pane.hints`).
use super::*;
use crate::app::{actions, hints};
use rex_rune::{
    connection::{Command, Connection, HostCommand, TerminalSender},
    keymap::Overrides,
    terminal::Renderer,
};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;
use std::sync::Arc;

fn attach_pane(
    ws: &mut Workspace,
    block: &str,
    cols: u16,
    rows: u16,
    output: &str,
) -> flume::Receiver<HostCommand> {
    let (tx, rx) = flume::unbounded();
    let connection = Connection {
        model: Default::default(),
        commands: TerminalSender::new(tx, "s".into(), block.into()),
        wake: flume::unbounded().1,
    };
    let mut terminal = ghostty_vt::Terminal::new(ghostty_vt::TerminalOptions {
        cols,
        rows,
        max_scrollback: 0,
    })
    .unwrap();
    terminal.vt_write(output.as_bytes());
    let frame = Renderer::new().unwrap().frame(&terminal).unwrap();
    {
        let mut m = connection.model.lock().unwrap();
        m.connected = true;
        m.control_connected = true;
        m.frame = Some(Arc::new(frame));
    }
    let key = ws.term_key(block);
    let mut term = crate::app::term::Term::new(connection.clone());
    term.refresh();
    ws.terminals.insert(key, term);
    ws.hosts[0].model.visible = true;
    ws.hosts[0].model.terminals.insert(block.into(), connection);
    *ws.hosts[0].connection.model.lock().unwrap() = ws.hosts[0].model.clone();
    rx
}

fn key_text(ch: &str, mods: Mods) -> KeyEvent {
    KeyEvent {
        key: Key::Text(ch.into()),
        mods,
    }
}

#[test]
fn link_hints_open_url_via_keyboard_without_leaking_to_pty() {
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.shortcut_file.overrides = Overrides::parse(&json!([
        {"keys": "alt+f", "action": hints::ACTION},
        {"keys": "alt+shift+f", "action": hints::ACTION, "args": {"action": "copy"}}
    ]));
    ws.local_keymap = actions::resolve(&ws.settings.shortcut_file.overrides);
    ws.keymap_generation += 1;
    let rx = attach_pane(
        &mut ws,
        "block:b",
        100,
        10,
        "docs https://example.com/one and https://example.com/two\r\n",
    );

    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    // Activate link hints with Alt+F.
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    rt.key(key_text("f", alt));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());
    assert_eq!(
        rt.state.link_hints_chip_label().as_deref(),
        Some("hints · open")
    );
    assert!(has(&rt, "hint-badge:a"));
    assert!(has(&rt, "hint-badge:s"));

    // Type 's' to open the second URL.
    rt.key(key_text("s", Mods::default()));
    rt.frame(1. / 60.);
    assert!(!rt.state.in_link_hints());
    assert_eq!(rt.state.opened_links, ["https://example.com/two"]);

    // Verify no keystrokes leaked to the PTY.
    let leaked_keys = rx
        .try_iter()
        .filter(|cmd| {
            matches!(
                cmd,
                HostCommand::Terminal {
                    command: Command::Key(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(leaked_keys, 0, "leaked PTY keys: {leaked_keys}");
}

#[test]
fn copy_hints_copy_code_snippet_to_clipboard_and_escape_cancels() {
    let (mut ws, _host) = tabbed_workspace("split");
    let rx = attach_pane(
        &mut ws,
        "block:b",
        100,
        10,
        "visit https://example.com\r\n```sh\r\n$ cargo test --locked\r\n```\r\n",
    );

    let mut rt = runtime_at(ws, (1024., 700.));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.frame(1. / 60.);

    // Enter copy hints mode (`action: "copy"` includes both links and code blocks).
    rt.update(|s, tx| s.enter_link_hints(&json!({"action": "copy"}), tx));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());
    assert_eq!(
        rt.state.link_hints_chip_label().as_deref(),
        Some("hints · copy")
    );
    let session = rt.state.link_hints.as_ref().expect("active hints");
    assert_eq!(session.hints.len(), 2);
    let code_label = session.hints[1].label.clone();

    // Pressing Escape cancels cleanly without copying.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    assert!(!rt.state.in_link_hints());
    assert!(clipboard.text().is_none());

    // Enter again and select the code snippet label.
    rt.update(|s, tx| s.enter_link_hints(&json!({"action": "copy"}), tx));
    rt.frame(1. / 60.);
    for ch in code_label.chars() {
        rt.key(key_text(&ch.to_string(), Mods::default()));
    }
    rt.frame(1. / 60.);
    assert!(!rt.state.in_link_hints());
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("cargo test --locked")
    );

    let leaked_keys = rx
        .try_iter()
        .filter(|cmd| {
            matches!(
                cmd,
                HostCommand::Terminal {
                    command: Command::Key(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(leaked_keys, 0, "leaked PTY keys: {leaked_keys}");
}

#[test]
fn link_hints_backspace_restores_filtered_labels() {
    let (mut ws, _host) = tabbed_workspace("split");
    // Emit 28 URLs inside the visible split pane (2 per row x 14 rows) so labels become 2 chars.
    let mut output = String::new();
    for i in 0..28 {
        output.push_str(&format!("https://ex.test/{i} "));
        if (i + 1) % 2 == 0 {
            output.push_str("\r\n");
        }
    }
    let _rx = attach_pane(&mut ws, "block:b", 50, 16, &output);
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    let first_label = rt.state.link_hints.as_ref().expect("active hints").hints[0]
        .label
        .clone();
    assert_eq!(first_label.len(), 2);

    let first_ch = first_label.chars().next().unwrap().to_string();
    rt.key(key_text(&first_ch, Mods::default()));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());
    assert_eq!(rt.state.link_hints.as_ref().unwrap().typed, first_ch);

    rt.key(KeyEvent {
        key: Key::Backspace,
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());
    assert!(rt.state.link_hints.as_ref().unwrap().typed.is_empty());
}

#[test]
fn link_hints_blocks_terminal_paste_shortcut_while_active() {
    let (mut ws, _host) = tabbed_workspace("split");
    let rx = attach_pane(&mut ws, "block:b", 100, 10, "see https://example.com\r\n");
    let mut rt = runtime_at(ws, (1024., 700.));
    let clipboard = rune::clipboard::memory();
    clipboard.set_text("should-not-paste");
    rt.use_clipboard(&clipboard);
    rt.frame(1. / 60.);

    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());

    // Ctrl+Shift+V (default paste shortcut) must not paste into the PTY while hints are active.
    let ctrl_shift = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    rt.key(key_text("V", ctrl_shift));
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert!(rt.state.in_link_hints());
    let pasted = rx
        .try_iter()
        .filter(|cmd| {
            matches!(
                cmd,
                HostCommand::Terminal {
                    command: Command::Paste(_) | Command::Key(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(pasted, 0, "clipboard paste leaked into PTY during hints");
}

#[test]
fn link_hints_cancels_when_terminal_frame_updates() {
    let (mut ws, _host) = tabbed_workspace("split");
    let _rx = attach_pane(&mut ws, "block:b", 100, 10, "see https://old.example\r\n");
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());

    // Simulate a new terminal frame arriving on the active pane while hints are open.
    let mut terminal = ghostty_vt::Terminal::new(ghostty_vt::TerminalOptions {
        cols: 100,
        rows: 10,
        max_scrollback: 0,
    })
    .unwrap();
    terminal.vt_write(b"now https://new.example\r\n");
    let new_frame = Arc::new(Renderer::new().unwrap().frame(&terminal).unwrap());
    let key = rt.state.term_key("block:b");
    rt.update(|s, _| {
        if let Some(term) = s.terminals.get(&key) {
            term.connection.model.lock().unwrap().frame = Some(new_frame.clone());
        }
        s.refresh_terminal(&key);
    });
    rt.frame(1. / 60.);
    assert!(
        !rt.state.in_link_hints(),
        "frame update must invalidate active hint session"
    );
    assert!(rt.state.opened_links.is_empty());
}

#[test]
fn link_hints_open_cjk_prefixed_wrapped_url_via_alt_f() {
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.shortcut_file.overrides = Overrides::parse(&json!([
        {"keys": "alt+f", "action": hints::ACTION}
    ]));
    ws.local_keymap = actions::resolve(&ws.settings.shortcut_file.overrides);
    ws.keymap_generation += 1;
    let output = "   ● 返信を開く：https://www.addness.com/chat/rooms/41e528f2-637d-4a23-9e8c-e6a1b744b9f3?messageId=b0e88d77-3b46-47ea-bd7b-ea888b5e21a5&parentMessageId=0861b1ff-bedf-5646-\r\n   b375-c71bfceac532\r\n";
    let _rx = attach_pane(&mut ws, "block:b", 172, 10, output);

    let mut rt = runtime_at(ws, (1920., 700.));
    rt.frame(1. / 60.);

    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    rt.key(key_text("f", alt));
    rt.frame(1. / 60.);
    assert!(rt.state.in_link_hints());
    assert!(has(&rt, "hint-badge:a"));

    rt.key(key_text("a", Mods::default()));
    rt.frame(1. / 60.);
    assert!(!rt.state.in_link_hints());
    assert_eq!(
        rt.state.opened_links,
        [
            "https://www.addness.com/chat/rooms/41e528f2-637d-4a23-9e8c-e6a1b744b9f3?messageId=b0e88d77-3b46-47ea-bd7b-ea888b5e21a5&parentMessageId=0861b1ff-bedf-5646-b375-c71bfceac532"
        ]
    );
}
