//! Headless UI tests for external quick-preview routing (`quick_preview_command`).
use super::*;
use crate::app::quick_preview::SpawnRecord;
use rex_rune::{
    connection::{Connection, HostCommand, TerminalSender, titles::Place},
    download::{self, Event as DownloadEvent, Transfer},
    settings::Settings,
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

#[test]
fn quick_preview_command_persists_in_workspace_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.json");
    let settings = Settings {
        quick_preview_command: vec![
            "/home/kei/.config/hypr/scripts/quick-web-preview".into(),
            "--mode".into(),
            "fast".into(),
        ],
        ..Settings::default()
    };
    settings.save(&path).unwrap();

    let loaded = Settings::load(&path).unwrap();
    assert_eq!(
        loaded.quick_preview_command(),
        Some(settings.quick_preview_command.as_slice())
    );
}

#[test]
fn link_hints_route_urls_and_local_files_with_line_col_to_quick_preview() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("report.html");
    std::fs::write(&file, "<h1>hi</h1>").unwrap();

    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    ws.hosts[0].model.places.insert(
        "block:b".into(),
        Place {
            cwd: Some(dir.path().display().to_string()),
            ..Place::default()
        },
    );
    let output = "open https://example.com/a and ./report.html:42:7\r\n";
    let _rx = attach_pane(&mut ws, "block:b", 120, 8, output);
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    // 1. Open URL via hint 'a'.
    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    assert_eq!(
        rt.state.quick_preview.spawned,
        [SpawnRecord {
            command: vec!["/usr/local/bin/quick-web-preview".into()],
            target: "https://example.com/a".into(),
            line: None,
            col: None,
        }]
    );
    assert!(rt.state.opened_links.is_empty());

    // 2. Open local file with :42:7 via hint 's'.
    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("s".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    let file_spawn = rt
        .state
        .quick_preview
        .spawned
        .last()
        .expect("local file quick preview spawned");
    assert_eq!(
        file_spawn.command,
        vec!["/usr/local/bin/quick-web-preview".to_owned()]
    );
    assert_eq!(
        std::fs::canonicalize(&file_spawn.target).unwrap(),
        std::fs::canonicalize(&file).unwrap()
    );
    assert_eq!((file_spawn.line, file_spawn.col), (Some(42), Some(7)));

    // 3. When quick_preview fails, fall back cleanly to desktop opener.
    rt.state.quick_preview.fail_spawn = true;
    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    assert_eq!(rt.state.opened_links, ["https://example.com/a"]);
}

#[test]
fn remote_file_hint_downloads_via_api13_and_launches_quick_preview() {
    let (mut ws, host_rx) = tabbed_workspace("split");
    ws.settings.hosts[0].endpoint = "https://macbook-pro-rex.tail78b167.ts.net".into();
    ws.hosts[0].model.protocol.api_revision = Some(download::MIN_API_REVISION);
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    let _rx = attach_pane(
        &mut ws,
        "block:b",
        100,
        8,
        "remote /Users/kei/docs/spec.md:19:3\r\n",
    );
    let mut rt = runtime_at(ws, (1024., 700.));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.frame(1. / 60.);

    // Activate hint 'a' on remote host.
    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);

    if rex_rune::platform::downloads::available().is_err() {
        assert_eq!(
            clipboard.text().as_deref().map(String::as_str),
            Some("/Users/kei/docs/spec.md")
        );
        return;
    }

    // Expect a HostCommand::Download request on the host channel.
    let download_req = host_rx
        .try_iter()
        .find_map(|cmd| match cmd {
            HostCommand::Download(req) => Some(req),
            _ => None,
        })
        .expect("HostCommand::Download emitted for remote quick preview");
    let fixture_root = std::fs::canonicalize(rt.state.settings_path.parent().unwrap()).unwrap();
    assert!(
        download_req.directory.starts_with(&fixture_root),
        "test staging must stay inside the owned fixture folder, got {}",
        download_req.directory.display()
    );
    assert_eq!(download_req.path, "/Users/kei/docs/spec.md");
    assert_eq!(download_req.block, "block:b");
    let transfer_id = download_req.id;
    let saved_file = download_req.directory.join("spec.md");

    // Simulate download completion on the host model and run process_downloads.
    rt.update(|s, tx| {
        let mut transfer = Transfer::new(
            transfer_id,
            download_req.session.clone(),
            download_req.block.clone(),
            download_req.path.clone(),
            download_req.directory.clone(),
            s.hosts[0].model.connection_epoch,
        );
        assert!(transfer.apply(DownloadEvent::Begun {
            resolved: download_req.path.clone(),
            name: "spec.md".into(),
            hint: 128,
            confirmation: None,
        }));
        assert!(transfer.apply(DownloadEvent::Saved {
            path: saved_file.clone(),
            bytes: 128,
            short_of: None,
        }));
        s.hosts[0].model.downloads.push(transfer);
        s.process_downloads(0, tx);
    });
    rt.frame(1. / 60.);

    assert_eq!(
        rt.state.quick_preview.spawned,
        [SpawnRecord {
            command: vec!["/usr/local/bin/quick-web-preview".into()],
            target: saved_file.display().to_string(),
            line: Some(19),
            col: Some(3),
        }]
    );
    let host_id = rt.state.hosts[0].id;
    assert!(
        !rt.state
            .quick_preview
            .contains_pending(host_id, transfer_id)
    );
    let staged_dir = download_req.directory.clone();
    assert!(
        staged_dir.exists(),
        "staging dir stays alive while retained for the preview window"
    );
    drop(rt);
    assert!(
        !staged_dir.exists(),
        "retained staging dir must be removed automatically on workspace drop"
    );
}

#[test]
fn ctrl_click_routes_local_file_and_rejects_disallowed_osc8_scheme() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.md");
    std::fs::write(&file, "# notes").unwrap();

    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    ws.hosts[0].model.places.insert(
        "block:b".into(),
        Place {
            cwd: Some(dir.path().display().to_string()),
            ..Place::default()
        },
    );
    let output = "see ./notes.md:12:4 and \x1b]8;;ssh://evil.example\x1b\\bad\x1b]8;;\x1b\\\r\n";
    let _rx = attach_pane(&mut ws, "block:b", 120, 4, output);
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    let key = rt.state.term_key("block:b");
    let cell = rt.state.metrics().cell;
    // Column 5 lands inside the local file path (after "see ").
    let (_, link, target) = rt
        .state
        .terminal_target_at(&key, 5.5 * cell.0, 0.5 * cell.1, cell)
        .expect("local file target under Ctrl+click");
    assert!(link.target.as_str().contains("notes.md:12:4"));
    rt.update(|s, tx| s.open_clicked_target(key.clone(), target, tx));
    assert_eq!(rt.state.quick_preview.spawned.len(), 1);
    let clicked = &rt.state.quick_preview.spawned[0];
    assert_eq!(
        clicked.command,
        vec!["/usr/local/bin/quick-web-preview".to_owned()]
    );
    assert_eq!(
        std::fs::canonicalize(&clicked.target).unwrap(),
        std::fs::canonicalize(&file).unwrap()
    );
    assert_eq!((clicked.line, clicked.col), (Some(12), Some(4)));

    // Disallowed OSC 8 scheme (`ssh://`) must not resolve as a clickable target.
    let bad_col = ("see ./notes.md:12:4 and ".chars().count() + 1) as f32;
    assert!(
        rt.state
            .terminal_target_at(&key, (bad_col + 0.5) * cell.0, 0.5 * cell.1, cell)
            .is_none()
    );
}

#[test]
fn remote_quick_preview_failure_cleans_up_staging_directory() {
    if rex_rune::platform::downloads::available().is_err() {
        return;
    }
    let (mut ws, host_rx) = tabbed_workspace("split");
    ws.settings.hosts[0].endpoint = "https://macbook-pro-rex.tail78b167.ts.net".into();
    ws.hosts[0].model.protocol.api_revision = Some(download::MIN_API_REVISION);
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    let _rx = attach_pane(
        &mut ws,
        "block:b",
        100,
        8,
        "remote /Users/kei/docs/missing.md\r\n",
    );
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);

    let download_req = host_rx
        .try_iter()
        .find_map(|cmd| match cmd {
            HostCommand::Download(req) => Some(req),
            _ => None,
        })
        .expect("HostCommand::Download emitted");
    assert!(download_req.directory.exists());

    rt.update(|s, tx| {
        let mut transfer = Transfer::new(
            download_req.id,
            download_req.session.clone(),
            download_req.block.clone(),
            download_req.path.clone(),
            download_req.directory.clone(),
            s.hosts[0].model.connection_epoch,
        );
        transfer.apply(DownloadEvent::Failed(download::Failure::Server(
            "no such file".into(),
        )));
        s.hosts[0].model.downloads.push(transfer);
        s.process_downloads(0, tx);
    });
    rt.frame(1. / 60.);

    assert!(
        !download_req.directory.exists(),
        "failed quick-preview transfer must clean up staging dir"
    );
    assert!(rt.state.quick_preview.spawned.is_empty());
    let host_id = rt.state.hosts[0].id;
    assert!(
        !rt.state
            .quick_preview
            .contains_pending(host_id, download_req.id)
    );
}

#[test]
fn remote_quick_preview_opener_failure_drops_staging_directory_immediately() {
    if rex_rune::platform::downloads::available().is_err() {
        return;
    }
    let (mut ws, host_rx) = tabbed_workspace("split");
    ws.settings.hosts[0].endpoint = "https://macbook-pro-rex.tail78b167.ts.net".into();
    ws.hosts[0].model.protocol.api_revision = Some(download::MIN_API_REVISION);
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    ws.quick_preview.fail_spawn = true;
    let _rx = attach_pane(
        &mut ws,
        "block:b",
        100,
        8,
        "remote /Users/kei/docs/fail.md\r\n",
    );
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.frame(1. / 60.);

    rt.update(|s, tx| s.enter_link_hints(&json!({}), tx));
    rt.frame(1. / 60.);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);

    let download_req = host_rx
        .try_iter()
        .find_map(|cmd| match cmd {
            HostCommand::Download(req) => Some(req),
            _ => None,
        })
        .expect("HostCommand::Download emitted");
    let saved_file = download_req.directory.join("fail.md");
    std::fs::write(&saved_file, "hello").unwrap();

    rt.update(|s, tx| {
        let mut transfer = Transfer::new(
            download_req.id,
            download_req.session.clone(),
            download_req.block.clone(),
            download_req.path.clone(),
            download_req.directory.clone(),
            s.hosts[0].model.connection_epoch,
        );
        assert!(transfer.apply(DownloadEvent::Begun {
            resolved: download_req.path.clone(),
            name: "fail.md".into(),
            hint: 5,
            confirmation: None,
        }));
        assert!(transfer.apply(DownloadEvent::Saved {
            path: saved_file.clone(),
            bytes: 5,
            short_of: None,
        }));
        s.hosts[0].model.downloads.push(transfer);
        s.process_downloads(0, tx);
    });
    rt.frame(1. / 60.);

    assert!(
        !download_req.directory.exists(),
        "opener failure must delete staged file and directory immediately"
    );
    assert!(
        rt.state.download_rows().is_empty(),
        "transient quick-preview transfers must not appear in saved download rows"
    );
}

#[test]
fn ctrl_click_routes_preview_files_and_falls_back_to_upstream_app_links() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.md");
    std::fs::write(&file, "# notes").unwrap();
    let abs = std::fs::canonicalize(&file).unwrap();

    let (mut ws, _host) = tabbed_workspace("single");
    ws.home.endpoint = ws.settings.hosts[0].endpoint.clone();
    ws.settings.quick_preview_command = vec!["/usr/local/bin/quick-web-preview".into()];
    ws.hosts[0].model.places.insert(
        "block:a".into(),
        Place {
            cwd: Some(dir.path().display().to_string()),
            ..Place::default()
        },
    );
    let output = format!(
        "./notes.md:12:4\r\nssh://demo@example.invalid\r\n{}\r\n",
        abs.display()
    );
    let _rx = attach_pane(&mut ws, "block:a", 120, 6, &output);
    let mut rt = runtime_at(ws, (1024., 700.));
    rt.on_key = Some(crate::app::input::on_window_key);
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);

    let grid = rt
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("grid:block:a"))
        .expect("grid rect")
        .rect;
    let cell = rt.state.metrics().cell;
    let ctrl_click = |rt: &mut Runtime<Workspace>, row: f32| {
        let (x, y) = (grid[0] + 1.5 * cell.0, grid[1] + (row + 0.5) * cell.1);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
            ctrl: true,
            ..Mods::default()
        }));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        rt.frame(1. / 60.);
        rt.frame(1. / 60.);
    };

    // 1. With quick_preview_command set, Ctrl+click on a relative file launches quick preview.
    ctrl_click(&mut rt, 0.);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.quick_preview.spawned.len(), 1);
    assert_eq!(
        std::fs::canonicalize(&rt.state.quick_preview.spawned[0].target).unwrap(),
        abs
    );
    assert_eq!(
        (
            rt.state.quick_preview.spawned[0].line,
            rt.state.quick_preview.spawned[0].col
        ),
        (Some(12), Some(4))
    );

    if !crate::app::platform::open::PORTAL_SUPPORTED {
        return;
    }

    // 2. App links (ssh://) fall back to the upstream confirmation dialog.
    ctrl_click(&mut rt, 1.);
    assert!(rt.state.panel.is_some());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("ssh://demo@example.invalid"))
    );
    assert!(rt.state.opened_links.is_empty());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(1. / 60.);
    assert!(rt.state.panel.is_none());

    // 3. With quick_preview_command cleared, local absolute paths use the upstream portal dialog.
    rt.update(|s, _| s.settings.quick_preview_command.clear());
    ctrl_click(&mut rt, 2.);
    assert_eq!(rt.state.quick_preview.spawned.len(), 1);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("reveal-file"))
    );
}
