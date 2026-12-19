use super::*;
use crate::app::{actions, bindings::Input};
use rex_rune::{
    connection::Command,
    keymap::{self, DefaultPlatform, Overrides},
};
use rune::{PhysicalInput, PhysicalKeyCode as Code};
use serde_json::{Value, json};

fn overrides(ws: &mut Workspace, value: Value) {
    ws.settings.shortcut_file.overrides = Overrides::parse(&value);
    ws.local_keymap = actions::resolve(&ws.settings.shortcut_file.overrides);
    ws.keymap_generation += 1;
}
fn key(rt: &mut Runtime<Workspace>, code: Code, event: KeyEvent, pressed: bool, repeat: bool) {
    rt.physical_key_input(
        PhysicalInput::Key {
            key: code,
            mods: event.mods,
            pressed,
            repeat,
            text: None,
            consumed_mods: Mods::default(),
        },
        event,
        None,
    );
    rt.frame(1. / 60.);
}
fn ctrl(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    }
}

fn server_map(
    ws: &mut Workspace,
    bindings: Vec<rexrs::api::client::Binding>,
    actions: Vec<rexrs::api::client::InspectResponseAction>,
) {
    let reply = rexrs::api::client::KeymapResponse {
        bindings,
        actions,
        ..Default::default()
    };
    ws.hosts[0].model.connected = true;
    ws.hosts[0].model.keymap = Some(std::sync::Arc::new(
        rex_rune::connection::keymap::Snapshot {
            generation: ws.keymap_generation,
            resolved: rex_rune::keymap::Resolved::from_server(
                &reply,
                &ws.settings.shortcut_file.overrides,
            ),
            reply,
        },
    ));
    ws.hosts[0].model.keymap_revision += 1;
}

#[test]
fn terminal_paste_shortcuts_follow_platform_defaults_and_overrides() {
    for platform in [
        DefaultPlatform::Linux,
        DefaultPlatform::Windows,
        DefaultPlatform::Macos,
    ] {
        let (mut ws, _rx) = tabbed_workspace("single");
        let defaults = keymap::defaults_for(platform);
        ws.local_keymap = keymap::resolve(
            std::slice::from_ref(&defaults),
            &Overrides::default(),
            &actions::declarations(),
        );
        let (sender, sent) = flume::unbounded();
        live_terminal(&mut ws, "block:a", &sender);
        let mut rt = runtime(ws);
        let clipboard = rune::clipboard::memory();
        clipboard.set_text("clipboard text");
        rt.use_clipboard(&clipboard);

        let check = |rt: &mut Runtime<Workspace>, event: KeyEvent, should_paste: bool| {
            for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
                key(rt, Code::KeyV, event.clone(), pressed, repeat);
            }
            let calls: Vec<_> = sent.try_iter().collect();
            if should_paste {
                assert!(
                    matches!(calls.as_slice(), [HostCommand::Terminal {
                        block, command: Command::Paste(text), ..
                    }] if block == "block:a" && text == "clipboard text"),
                    "{platform:?}: expected one paste for {event:?}"
                );
            } else {
                assert_eq!(calls.len(), 3, "{platform:?}: {event:?}");
                for (call, action) in calls.iter().zip(["press", "repeat", "release"]) {
                    assert!(
                        matches!(call, HostCommand::Terminal {
                            block, command: Command::Key(key), ..
                        } if block == "block:a" && key["action"] == action
                            && key["key"] == "key_v" && key["mods"] == "ctrl"),
                        "{platform:?}: expected {action} for {event:?}"
                    );
                }
            }
        };
        let windows = platform == DefaultPlatform::Windows;
        check(&mut rt, ctrl(Key::Command('v')), windows);
        rt.update(|s, _| {
            let action = (!windows).then_some("pane.paste");
            s.settings.shortcut_file.overrides =
                Overrides::parse(&json!([{"keys": "ctrl+v", "action": action}]));
            s.local_keymap = keymap::resolve(
                &[defaults],
                &s.settings.shortcut_file.overrides,
                &actions::declarations(),
            );
            s.keymap_generation += 1;
        });
        check(&mut rt, ctrl(Key::Command('v')), !windows);
        let mac = platform == DefaultPlatform::Macos;
        check(
            &mut rt,
            KeyEvent {
                key: Key::Command('v'),
                // Use Rex's logo modifier for Command without changing the global preset.
                mods: Mods {
                    ctrl: !mac,
                    shift: !mac,
                    logo: mac,
                    ..Mods::default()
                },
            },
            true,
        );
    }
}

#[test]
fn prompt_shortcuts_consume_presses_repeats_and_releases_but_are_removable() {
    let (mut ws, rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    for (code, named, older) in [
        (Code::ArrowUp, Key::Up, true),
        (Code::ArrowDown, Key::Down, false),
    ] {
        let event = KeyEvent {
            key: named,
            mods: Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            },
        };
        for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
            key(&mut rt, code, event.clone(), pressed, repeat);
        }
        let calls: Vec<_> = sent.try_iter().collect();
        assert_eq!(calls.len(), 2, "press and repeat only");
        assert!(calls.iter().all(|c| matches!(c, HostCommand::Terminal {
            command: Command::PromptStep(direction), ..
        } if *direction == older)));
    }
    assert!(requests(&rx).is_empty());
    rt.update(|s, _| {
        overrides(
            s,
            json!([
                {"keys":"ctrl+shift+up", "action":null},
                {"keys":"ctrl+shift+down", "action":null}
            ]),
        )
    });
    let event = KeyEvent {
        key: Key::Up,
        mods: Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    };
    key(&mut rt, Code::ArrowUp, event.clone(), true, false);
    key(&mut rt, Code::ArrowUp, event, false, false);
    assert_eq!(sent_keys(&sent).len(), 2, "unbound keys flow to client.key");
}

#[test]
fn forward_wins_over_local_and_sequence_echoes_original_prefix_with_release() {
    use rexrs::api::client::Binding;
    let (mut ws, rx) = tabbed_workspace("single");
    server_map(
        &mut ws,
        vec![
            Binding::new(["ctrl+shift+t"], "client.key.forward"),
            Binding::new(["ctrl+shift+t"], "client.tab.new"),
            Binding::new(["Control+X", "ctrl+s"], "client.key.forward"),
        ],
        vec![],
    );
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    let ev = KeyEvent {
        key: Key::Command('t'),
        mods: Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    };
    key(&mut rt, Code::KeyT, ev.clone(), true, false);
    key(&mut rt, Code::KeyT, ev, false, false);
    assert_eq!(sent_keys(&sent).len(), 2);
    assert!(requests(&rx).is_empty());
    key(&mut rt, Code::KeyX, ctrl(Key::Command('x')), true, false);
    key(&mut rt, Code::KeyX, ctrl(Key::Command('x')), false, false);
    key(&mut rt, Code::KeyS, ctrl(Key::Command('s')), true, false);
    key(&mut rt, Code::KeyS, ctrl(Key::Command('s')), true, true);
    let calls: Vec<_> = sent.try_iter().collect();
    assert_eq!(calls.len(), 1);
    assert!(
        matches!(&calls[0],HostCommand::Terminal{command:Command::KeyWithPrefix{prefix,key},..} if prefix==&["Control+X"] && key["action"]=="press")
    );
    key(&mut rt, Code::KeyS, ctrl(Key::Command('s')), false, false);
    assert_eq!(sent_keys(&sent)[0]["action"], "release");
}

#[test]
fn terminal_control_chords_follow_the_layout_on_every_edge() {
    let (mut ws, _) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    // Off macOS nothing holds focus here, so no `on_physical_input` sees these keys: the
    // character comes from the logical key alone.
    assert!(focused(&rt).is_none());
    // As Rune reports Control off macOS.
    let control = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let ctrl_shift = Mods {
        shift: true,
        ..control
    };
    // (physical key, logical key, mods, base, layout text, wire name, text sent)
    for (code, logical, mods, base, typed, name, expected) in [
        (Code::KeyU, 'l', control, 'l', "l", "key_u", "l"),
        (Code::KeyX, 'c', control, 'c', "c", "key_x", "c"),
        (Code::Minus, '_', ctrl_shift, '-', "_", "minus", "_"),
        (Code::Digit1, '!', ctrl_shift, '1', "!", "digit_1", "!"),
        // Russian Ctrl+С right after: Rune's US stand-in carries no layout text.
        (Code::KeyC, 'c', control, 'с', "с", "key_c", ""),
    ] {
        let event = KeyEvent {
            key: Key::Command(logical),
            mods,
        };
        for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
            rt.physical_key_input(
                PhysicalInput::Key {
                    key: code,
                    mods,
                    pressed,
                    repeat,
                    text: pressed.then(|| typed.to_owned()),
                    consumed_mods: Mods::default(),
                },
                event.clone(),
                Some(base),
            );
            rt.frame(1. / 60.);
        }
        let keys = sent_keys(&sent);
        assert_eq!(keys.len(), 3, "{name}");
        for (key, (action, text)) in
            keys.iter()
                .zip([("press", expected), ("repeat", expected), ("release", "")])
        {
            assert_eq!(key["key"], name);
            assert_eq!(key["action"], action, "{name}");
            assert_eq!(key["text"], text, "{name} {action}");
            assert_eq!(key["consumed_mods"], "", "{name} {action}");
            assert_eq!(key["unshifted_codepoint"], base as u32, "{name} {action}");
        }
    }
}

#[test]
fn activity_sidebar_rejected_shortcut_cannot_repeat_after_focus_changes() {
    use rexrs::api::client::{Binding, InspectResponseAction};
    let (mut rt, rx, id) = super::activity_sidebar_tests::select_split();
    server_map(
        &mut rt.state,
        vec![Binding::new(["ctrl+j"], "clear_screen")],
        vec![
            InspectResponseAction::new("clear_screen")
                .kind("lua")
                .repeats(true),
        ],
    );
    let event = ctrl(Key::Command('j'));
    key(&mut rt, Code::KeyJ, event.clone(), true, false);
    rt.update(|s, _| {
        let m = &mut s.hosts[0].model;
        m.navigation_result = Some((id, true));
        m.views.get_mut("s").unwrap().windows[0].focused_block_id = Some("split".into());
        s.observe_navigation();
        assert_eq!(s.focused_block().as_deref(), Some("split"));
    });
    key(&mut rt, Code::KeyJ, event.clone(), true, true);
    key(&mut rt, Code::KeyJ, event.clone(), false, false);
    assert!(
        !rx.try_iter()
            .any(|c| matches!(c, HostCommand::Action { .. }))
    );
    key(&mut rt, Code::KeyJ, event, true, false);
    assert!(
        rx.try_iter()
            .any(|c| matches!(c, HostCommand::Action { .. }))
    );
}

#[test]
fn activity_sidebar_waits_for_pane_focus_before_sending_configured_actions() {
    use rexrs::api::client::{Binding, InspectResponseAction};
    let (mut rt, rx, id) = super::activity_sidebar_tests::select_split();
    server_map(
        &mut rt.state,
        vec![Binding::new(["ctrl+j"], "clear_screen")],
        vec![InspectResponseAction::new("clear_screen").kind("lua")],
    );
    let mut focus_id = None;
    for step in 0..4 {
        rt.update(|s, tx| {
            let m = &mut s.hosts[0].model;
            if step == 1 {
                m.navigation_result = Some((id, true));
            } else if step == 2 {
                m.views.get_mut("s").unwrap().windows[0].focused_block_id = Some("split".into());
            } else if step == 3 {
                m.pane_focus_result = Some((focus_id.expect("worker received pane focus"), true));
            }
            s.observe_navigation();
            crate::app::commands::Run::ServerAction("clear_screen".into()).run(s, tx);
        });
        for down in [true, false] {
            key(&mut rt, Code::KeyJ, ctrl(Key::Command('j')), down, false);
        }
        let actions = rx
            .try_iter()
            .filter_map(|c| match c {
                HostCommand::Action { request, .. } => Some(request.block_id),
                HostCommand::FocusActivityPane(focus) => {
                    assert!(focus_id.replace(focus.id).is_none());
                    None
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if step < 3 {
            assert!(
                actions.is_empty(),
                "sent while awaiting focus at step {step}: {actions:?}"
            );
        } else {
            assert_eq!(actions, [Some("split".into()), Some("split".into())]);
        }
    }
}

#[test]
fn result_actions_are_classified_and_absent_args_are_omitted() {
    use rexrs::api::client::{Binding, InspectResponseAction};
    let (mut ws, rx) = tabbed_workspace("single");
    server_map(
        &mut ws,
        vec![
            Binding::new(["ctrl+j"], "client.mac.only"),
            Binding::new(["ctrl+j"], "clear_screen"),
        ],
        vec![InspectResponseAction::new("clear_screen").kind("lua")],
    );
    let mut rt = runtime(ws);
    key(&mut rt, Code::KeyJ, ctrl(Key::Command('j')), true, false);
    let request = rx
        .try_iter()
        .find_map(|c| match c {
            HostCommand::Action { request, .. } => Some(request),
            _ => None,
        })
        .unwrap();
    let value = serde_json::to_value(request).unwrap();
    assert_eq!(value["action"], "clear_screen");
    assert_eq!(value["origin"], "key");
    assert_eq!(value["session_id"], "s");
    assert_eq!(value["block_id"], "block:a");
    assert!(
        value.get("args").is_none()
            && value.get("servers").is_none()
            && value.get("server").is_none()
    );
}

#[test]
fn returned_client_actions_are_taken_once_in_order_unknown_names_ignored() {
    let mut ws = workspace();
    capture_host(&mut ws, 0);
    {
        let mut model = ws.hosts[0].connection.model.lock().unwrap();
        for action in [
            "client.zoom.in",
            "client.zoom.reset",
            "client.not_known",
            "client.sidebar.toggle",
        ] {
            model
                .client_actions
                .push(rex_rune::connection::actions::Queued {
                    generation: 0,
                    session: None,
                    block: None,
                    action: rexrs::api::client::ClientAction {
                        action: action.into(),
                        args: None,
                    },
                });
        }
    }
    let before = ws.sidebar.is_open();
    ws.sync(0, &mut rune::Tx::default());
    assert_eq!(ws.settings.ui_scale, 1.);
    assert_ne!(ws.sidebar.is_open(), before);
    assert!(
        ws.hosts[0]
            .connection
            .model
            .lock()
            .unwrap()
            .client_actions
            .is_empty()
    );
    assert!(ws.hosts[0].model.client_actions.is_empty());
    ws.sync(0, &mut rune::Tx::default());
    assert_ne!(ws.sidebar.is_open(), before);
}

#[test]
fn returned_actions_allow_changed_pane_focus_but_guard_workspace_and_panels() {
    for changed in ["pane", "session", "generation", "panel", "popup", "host"] {
        let (mut ws, _rx) = tabbed_workspace("split");
        let mut model = ws.hosts[0].model.clone();
        assert_eq!(ws.focused_block().as_deref(), Some("block:b"));
        model.views.get_mut("s").unwrap().windows[1].focused_block_id = Some("block:c".into());
        model
            .client_actions
            .push(rex_rune::connection::actions::Queued {
                generation: ws.keymap_generation,
                session: Some("s".into()),
                block: Some("block:b".into()),
                action: rexrs::api::client::ClientAction {
                    action: "client.sidebar.toggle".into(),
                    args: None,
                },
            });
        match changed {
            "session" => model.selected = Some("different".into()),
            "generation" => ws.keymap_generation += 1,
            "panel" => ws.perform(Intent::Settings, &mut rune::Tx::default()),
            "popup" => ws.picker(false),
            "host" => {
                ws.settings.hosts.push(ws.settings.hosts[0].clone());
                ws.connect_host(1, false);
                ws.active = 1;
            }
            _ => {}
        }
        *ws.hosts[0].connection.model.lock().unwrap() = model;
        let before = ws.sidebar.is_open();
        ws.sync(0, &mut rune::Tx::default());
        assert_eq!(
            ws.sidebar.is_open() != before,
            changed == "pane",
            "{changed}"
        );
        assert!(
            ws.hosts[0]
                .connection
                .model
                .lock()
                .unwrap()
                .client_actions
                .is_empty()
        );
        std::fs::remove_file(&ws.settings_path).ok();
    }
}

#[test]
fn settings_shows_effective_sequences_sources_and_pending_chip_cancels() {
    let mut ws = workspace();
    let path = rex_rune::settings::shortcuts::Shortcuts::path(&ws.settings_path);
    std::fs::write(
        &path,
        r#"[{"keys":"ctrl+k","action":null},{"keys":"ctrl+b>c","action":"client.tab.new"}]"#,
    )
    .unwrap();
    ws.settings.shortcut_file = rex_rune::settings::shortcuts::Shortcuts::load(&ws.settings_path);
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+k","action":null},
            {"keys":"ctrl+b>c","action":"client.tab.new"}
        ]),
    );
    let mut rt = runtime(ws);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    assert!(has(&rt, "pending-sequence"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.bindings.sequence.depth, 0);
    rt.frame(0.5);
    assert!(!has(&rt, "pending-sequence"));
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.open_section(crate::app::panel::SettingsSection::Shortcuts);
    });
    rt.frame(0.);
    let words: Vec<_> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(words.iter().any(|s| s == "›"));
    assert!(
        rt.elements().iter().any(|e| e
            .label
            .as_deref()
            .is_some_and(|label| label.contains("Ctrl B, C"))
            && e.path.contains("shortcut-keys:client.tab.new")),
        "the accessible binding still names both chords"
    );
    assert!(words.iter().any(|s| s == "shortcuts.json"));
    assert!(words.iter().any(|s| s == "Switch session"));
    assert!(words.iter().any(|s| s == "Not set"));
    assert!(
        rt.state
            .shortcut_chords("session.switch", &Value::Null)
            .is_empty()
    );
    assert!(!has(&rt, "shortcut-problem-0"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn commands_details_follow_rebinding_unbinding_and_argument_matches() {
    let (mut ws, _) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+shift+t","action":null},
            {"keys":"ctrl+b>c","action":"client.tab.new"},
            {"keys":"ctrl+shift+d","action":null},
            {"keys":"ctrl+j","action":"pane.split","args":{"direction":"right"}}
        ]),
    );
    ws.picker(false);
    let entries = ws.entries();
    assert_eq!(
        entries
            .iter()
            .find(|e| e.label == "New tab")
            .unwrap()
            .detail,
        "Ctrl B, C"
    );
    assert!(matches!(
        entries
            .iter()
            .find(|e| e.label == "New tab")
            .unwrap()
            .action,
        Intent::ClientAction("client.tab.new", _)
    ));
    assert_eq!(
        entries
            .iter()
            .find(|e| e.label == "Split right")
            .unwrap()
            .detail,
        "Ctrl J"
    );
    assert_eq!(
        entries
            .iter()
            .find(|e| e.label == "Split down")
            .unwrap()
            .detail,
        "Ctrl Alt D"
    );
    assert_eq!(
        entries
            .iter()
            .find(|e| e.label == "Back in history")
            .unwrap()
            .detail,
        "Mouse Back"
    );
    overrides(&mut ws, json!([{"keys":"ctrl+shift+t","action":null}]));
    assert_eq!(
        ws.entries()
            .iter()
            .find(|e| e.label == "New tab")
            .unwrap()
            .detail,
        ""
    );
}

#[test]
fn effective_map_swaps_by_host_and_generation_and_preserves_problems() {
    let mut ws = workspace_hosts(2);
    let overrides = Overrides::parse(&json!([{"keys":"ctrl+b>","action":"client.settings"}]));
    for (index, action) in [(0, "client.sidebar.toggle"), (1, "client.search")] {
        let reply = rexrs::api::client::KeymapResponse {
            bindings: vec![rexrs::api::client::Binding::new(["ctrl+j"], action)],
            ..Default::default()
        };
        ws.hosts[index].model.connected = true;
        ws.hosts[index].model.keymap = Some(std::sync::Arc::new(
            rex_rune::connection::keymap::Snapshot {
                generation: 0,
                resolved: rex_rune::keymap::Resolved::from_server(&reply, &overrides),
                reply,
            },
        ));
    }
    assert_eq!(
        ws.effective_keymap().bindings[0].binding.action,
        "client.sidebar.toggle"
    );
    assert_eq!(ws.effective_keymap().diagnostics.len(), 1);
    ws.active = 1;
    assert_eq!(
        ws.effective_keymap().bindings[0].binding.action,
        "client.search"
    );
    ws.keymap_generation = 1;
    assert_eq!(ws.effective_keymap(), &ws.local_keymap);
    ws.keymap_generation = 0;
    ws.hosts[1].model.connected = false;
    assert_eq!(ws.effective_keymap(), &ws.local_keymap);
}

#[test]
fn server_config_path_marks_only_missing_files() {
    for exists in [false, true] {
        let mut ws = workspace();
        server_map(&mut ws, vec![], vec![]);
        let snapshot = std::sync::Arc::make_mut(ws.hosts[0].model.keymap.as_mut().unwrap());
        snapshot.reply.config.path = "/server/init.lua".into();
        snapshot.reply.config.exists = exists;
        ws.perform(Intent::Settings, &mut rune::Tx::default());
        let mut rt = runtime(ws);
        click(&mut rt, "settings-section:shortcuts");
        let elements = rt.elements();
        let path = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("server-shortcuts-path"))
            .unwrap();
        assert_eq!(path.text.as_deref(), Some("/server/init.lua"));
        assert_eq!(has(&rt, "server-shortcuts-missing"), !exists);
    }
}

#[test]
fn changed_shortcuts_reach_offline_hosts_but_unchanged_touches_send_nothing() {
    use rex_rune::settings::shortcuts::Shortcuts;
    let mut ws = workspace_hosts(2);
    let receivers = [capture_host(&mut ws, 0), capture_host(&mut ws, 1)];
    ws.hosts[0].model.connected = true;
    ws.hosts[1].model.connected = false;
    let path = Shortcuts::path(&ws.settings_path);
    std::fs::write(&path, "[]").unwrap();
    ws.settings.shortcut_file = Shortcuts::load(&ws.settings_path);
    let old = ws.keymap_generation;
    std::fs::write(&path, r#"[{"keys":"ctrl+j","action":"client.tab.new"}]"#).unwrap();
    ws.reload_shortcuts();
    assert_eq!(ws.keymap_generation, old + 1);
    for rx in &receivers {
        let commands: Vec<_> = rx.try_iter().collect();
        assert_eq!(commands.len(), 1);
        let HostCommand::Keymap(declaration) = &commands[0] else {
            panic!("expected keymap declaration");
        };
        assert_eq!(declaration.generation, old + 1);
        assert_eq!(declaration.overrides, ws.settings.shortcut_file.overrides);
    }
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified + std::time::Duration::from_secs(1))
        .unwrap();
    assert!(
        ws.settings.shortcut_file.changed(),
        "exercise a genuine timestamp change"
    );
    ws.reload_shortcuts();
    assert_eq!(ws.keymap_generation, old + 1);
    assert!(!ws.settings.shortcut_file.changed());
    assert!(receivers.iter().all(|rx| rx.is_empty()));
    ws.reload_shortcuts();
    assert!(receivers.iter().all(|rx| rx.is_empty()));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn shortcut_import_notice_uses_custom_config_filenames() {
    let mut ws = workspace();
    ws.settings_path.set_file_name("custom-settings.json");
    std::fs::write(
        &ws.settings_path,
        r#"{"keybindings":[{"key":"ctrl+j","action":"client.tab.new"}]}"#,
    )
    .unwrap();
    let loaded = relaunch(&ws);
    let from = ws.settings_path.file_name().unwrap().to_string_lossy();
    let path = &loaded.settings.shortcut_file.path;
    let to = path.file_name().unwrap().to_string_lossy();
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n.text == format!("Moved 1 custom shortcut(s) from {from} to {to}."))
    );
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(&ws.settings_path).unwrap();
}

#[test]
fn a_bad_shortcut_entry_notifies_once_across_two_connected_hosts() {
    let mut ws = workspace_hosts(2);
    let path = rex_rune::settings::shortcuts::Shortcuts::path(&ws.settings_path);
    std::fs::write(&path, r#"[{"keys":"ctrl+b>","action":"client.settings"}]"#).unwrap();
    let _receivers = [capture_host(&mut ws, 0), capture_host(&mut ws, 1)];
    ws.reload_shortcuts();
    assert_eq!(ws.settings.shortcut_file.overrides.diagnostics.len(), 1);
    assert_eq!(ws.notices.len(), 1);
    assert!(ws.notices[0].text.contains(&path.display().to_string()));
    for index in 0..2 {
        {
            let mut model = ws.hosts[index].connection.model.lock().unwrap();
            let reply = rexrs::api::client::KeymapResponse::default();
            model.connected = true;
            model.keymap = Some(std::sync::Arc::new(
                rex_rune::connection::keymap::Snapshot {
                    generation: ws.keymap_generation,
                    resolved: rex_rune::keymap::Resolved::from_server(
                        &reply,
                        &ws.settings.shortcut_file.overrides,
                    ),
                    reply,
                },
            ));
        }
        ws.sync(index, &mut rune::Tx::default());
        assert_eq!(
            ws.notices.len(),
            1,
            "host {index} duplicated the file notice"
        );
    }
    assert_eq!(ws.effective_keymap().diagnostics.len(), 1);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn settings_diagnostic_sets_toast_once_per_host_never_file_or_linux() {
    let mut ws = workspace();
    capture_host(&mut ws, 0);
    let problem = |source: &str| rexrs::api::client::Diagnostic {
        source: Some(source.into()),
        message: "test diagnostic".into(),
        severity: "warning".into(),
        ..Default::default()
    };
    for (diagnostics, expected) in [
        (vec![problem("linux"), problem("init.lua:1")], 0),
        (vec![problem("settings")], 1),
        (vec![], 1),
        (vec![problem("settings")], 1),
    ] {
        let reply = rexrs::api::client::KeymapResponse {
            diagnostics,
            ..Default::default()
        };
        {
            let mut model = ws.hosts[0].connection.model.lock().unwrap();
            model.connected = true;
            model.keymap = Some(std::sync::Arc::new(
                rex_rune::connection::keymap::Snapshot {
                    generation: 0,
                    resolved: rex_rune::keymap::Resolved::from_server(
                        &reply,
                        &Overrides::default(),
                    ),
                    reply,
                },
            ));
        }
        ws.sync(0, &mut rune::Tx::default());
        assert_eq!(ws.notices.len(), expected);
    }
}

#[test]
fn copy_shortcut_forwards_both_edges_until_there_is_a_selection() {
    check_copy_chord('c', Code::KeyC, "key_c", json!([]));
}

#[test]
fn copy_override_shadows_new_tab_even_without_a_selection() {
    check_copy_chord(
        't',
        Code::KeyT,
        "key_t",
        json!([{"keys":"ctrl+shift+t","action":"pane.copy"}]),
    );
}

fn check_copy_chord(letter: char, code: Code, wire: &str, bindings: Value) {
    let (mut ws, host) = tabbed_workspace("single");
    overrides(&mut ws, bindings);
    let (sender, sent) = flume::unbounded();
    super::pane_verb_tests::framed_terminal(&mut ws, "block:a", &sender, b"alpha beta");
    let mut rt = runtime(ws);
    let clipboard = rune::clipboard::memory();
    clipboard.set_text("keep");
    rt.use_clipboard(&clipboard);
    let tap_copy = |rt: &mut Runtime<Workspace>| {
        let mut event = ctrl(Key::Command(letter));
        event.mods.shift = true;
        for down in [true, false] {
            key(rt, code, event.clone(), down, false);
        }
    };
    tap_copy(&mut rt);
    assert!(requests(&host).is_empty(), "no shadowed tab action");
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 2);
    for (payload, edge) in keys.iter().zip(["press", "release"]) {
        assert_eq!(payload["action"], edge);
        assert_eq!(payload["key"], wire);
        assert_eq!(payload["mods"], "shift+ctrl");
    }
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("keep")
    );

    let grid = super::pane_verb_tests::rect(&rt, "grid:block:a");
    let (width, height) = crate::app::term::metrics(rt.state.settings.font_size).cell;
    let y = grid[1] + height / 2.;
    rt.pointer_down(grid[0] + width * 0.5, y);
    rt.pointer_move(grid[0] + width * 4.5, y);
    rt.pointer_up(grid[0] + width * 4.5, y);
    rt.frame(1. / 60.);
    clipboard.set_text("before copy");
    tap_copy(&mut rt);
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("alpha")
    );
    assert!(sent_keys(&sent).is_empty());
    assert!(requests(&host).is_empty(), "only the local copy should run");
}

#[test]
fn caps_remapped_to_escape_forwards_both_edges_to_the_terminal() {
    let (mut ws, _rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    let event = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };
    for down in [true, false] {
        key(&mut rt, Code::CapsLock, event.clone(), down, false);
    }
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 2);
    for (payload, edge) in keys.iter().zip(["press", "release"]) {
        assert_eq!(payload["action"], edge);
        assert_eq!(payload["key"], "escape");
    }
}

#[test]
fn copy_sequence_keeps_both_chords_local_without_a_selection() {
    let (mut ws, _rx) = tabbed_workspace("single");
    overrides(&mut ws, json!([{"keys":"ctrl+b>c","action":"pane.copy"}]));
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    for (code, event) in [
        (Code::KeyB, ctrl(Key::Command('b'))),
        (
            Code::KeyC,
            KeyEvent {
                key: Key::Text("c".into()),
                mods: Mods::default(),
            },
        ),
    ] {
        for down in [true, false] {
            key(&mut rt, code, event.clone(), down, false);
        }
    }
    assert!(sent_keys(&sent).is_empty());
}

#[test]
fn unbound_ctrl_tab_press_and_release_are_forwarded() {
    let (mut ws, _) = tabbed_workspace("single");
    overrides(&mut ws, json!([{"keys":"ctrl+tab","action":null}]));
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    key(&mut rt, Code::Tab, ctrl(Key::Tab), true, false);
    assert!(
        rt.state.forwarded.contains_key(
            &Input {
                event: &ctrl(Key::Tab),
                code: Some(Code::Tab),
                base: None,
                repeat: false,
                alt_graph: false,
            }
            .identity()
        )
    );
    key(&mut rt, Code::Tab, ctrl(Key::Tab), false, false);
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["action"], "press");
    assert_eq!(keys[1]["action"], "release");
    assert!(rt.state.forwarded.is_empty());
}

#[test]
fn prefixes_repeats_and_failed_tails_do_not_leak_or_retry() {
    let (mut ws, requests_rx) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+b>c","action":"client.tab.new"},
            {"keys":"x","action":"client.settings"}
        ]),
    );
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, true);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), false, false);
    assert!(sent_keys(&sent).is_empty());
    key(
        &mut rt,
        Code::KeyX,
        KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        },
        true,
        false,
    );
    assert!(
        rt.state.panel.is_none(),
        "failed tail is not retried as Settings"
    );
    assert_eq!(sent_keys(&sent).len(), 1);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    key(
        &mut rt,
        Code::KeyC,
        KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods::default(),
        },
        true,
        false,
    );
    key(
        &mut rt,
        Code::KeyC,
        KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods::default(),
        },
        true,
        true,
    );
    assert_eq!(
        requests(&requests_rx)
            .iter()
            .filter(|r| r.0 == "session.new_window")
            .count(),
        1
    );
    assert!(sent_keys(&sent).is_empty());
}

#[test]
fn nonrepeating_logical_keys_and_consumed_release_survive_dialog_close() {
    let (mut ws, _) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([{"keys":"ctrl+j","action":"client.sidebar.toggle"}]),
    );
    let mut rt = runtime(ws);
    let ev = ctrl(Key::Command('j'));
    rt.key(ev.clone());
    rt.frame(0.);
    let open = rt.state.sidebar.is_open();
    rt.repeat_key(ev);
    rt.frame(0.);
    assert_eq!(
        rt.state.sidebar.is_open(),
        open,
        "logical-only repeats are suppressed too"
    );
    key(&mut rt, Code::Comma, ctrl(Key::Command(',')), true, false);
    assert!(rt.state.panel.is_some());
    rt.update(|s, tx| s.close_panel(tx));
    rt.frame(0.);
    key(&mut rt, Code::Comma, ctrl(Key::Command(',')), false, false);
    assert!(
        rt.state
            .bindings
            .consumed
            .keys()
            .all(|id| *id != crate::app::bindings::Identity::Physical(Code::Comma))
    );
}

#[test]
fn release_inside_settings_does_not_swallow_the_next_comma_hold() {
    let (mut ws, _) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    key(&mut rt, Code::Comma, ctrl(Key::Command(',')), true, false);
    assert!(rt.state.panel.is_some());
    key(&mut rt, Code::Comma, ctrl(Key::Command(',')), false, false);
    rt.update(|s, tx| s.close_panel(tx));
    rt.frame(0.);
    for repeat in [false, true, true] {
        key(
            &mut rt,
            Code::Comma,
            KeyEvent {
                key: Key::Text(",".into()),
                mods: Mods::default(),
            },
            true,
            repeat,
        );
    }
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert_eq!(keys[0]["action"], "press");
    assert_eq!(keys[1]["action"], "repeat");
    assert_eq!(keys[2]["action"], "repeat");
    assert!(keys.iter().all(|k| k["key"] == "comma"));
}

#[test]
fn holding_session_tab_navigation_steps_this_clients_tabs_and_stops_at_the_end() {
    // Two tabs, single then split. Each press steps from the tab the last one is going to,
    // so holding the key reaches the end once and then stops there, as Rex does (#237).
    for (code, key_event, from, to) in [
        (Code::PageUp, ctrl(Key::PageUp), "split", "single"),
        (Code::PageDown, ctrl(Key::PageDown), "single", "split"),
    ] {
        let (ws, rx) = tabbed_workspace(from);
        let mut rt = runtime(ws);
        for repeat in [false, true, true] {
            key(&mut rt, code, key_event.clone(), true, repeat);
        }
        let sent = requests(&rx);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].0, "session.focus_window", "a Navigate: {sent:?}");
        assert_eq!(sent[0].2["window_id"], to);
    }
}

#[test]
fn repeating_pane_focus_and_context_changes() {
    let (mut ws, rx) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([{"keys":"ctrl+b>c","action":"client.tab.new"}]),
    );
    let mut rt = runtime(ws);
    let focus = KeyEvent {
        key: Key::Left,
        mods: Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        },
    };
    key(&mut rt, Code::ArrowLeft, focus.clone(), true, false);
    key(&mut rt, Code::ArrowLeft, focus, true, true);
    assert_eq!(requests(&rx).len(), 2);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    rt.update(|s, tx| s.perform(Intent::AddHostManually, tx));
    rt.frame(0.);
    assert_eq!(rt.state.bindings.sequence.depth, 0);
    rt.update(|s, tx| s.close_panel(tx));
    rt.frame(0.);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), false, false);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    rt.state.keymap_generation += 1;
    press(&mut rt, Key::Text("c".into()));
    assert!(requests(&rx).is_empty());
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), false, false);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    rt.window_focus(false);
    rt.frame(0.);
    assert!(!rt.state.window_focused);
    assert_eq!(rt.state.bindings.sequence.depth, 0);
}

#[test]
fn custom_zoom_reaches_focused_query_and_form_without_editing_them() {
    for form in [false, true] {
        let mut ws = workspace();
        overrides(
            &mut ws,
            json!([{"keys":"ctrl+j","action":"client.zoom.in"}]),
        );
        if form {
            ws.perform(Intent::AddHostManually, &mut rune::Tx::default());
        } else {
            ws.picker(true);
        }
        ws.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new("keep");
        let mut rt = runtime(ws);
        rt.key(ctrl(Key::Command('j')));
        rt.frame(0.);
        assert_eq!(rt.state.settings.ui_scale, 1.1);
        assert_eq!(rt.state.panel.as_ref().unwrap().inputs[0].text, "keep");
    }
}

#[test]
fn send_key_uses_explicit_command_and_new_close_actions_ask() {
    let (mut ws, _) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+j","action":"pane.send_key","args":{"key":"ctrl+b"}},
            {"keys":"ctrl+k","action":"pane.send_key","args":{"key":"[CapsLock]"}},
            {"keys":"ctrl+u","action":"pane.send_key","args":{"key":"[NumLock]"}},
        ]),
    );
    let mut rt = runtime(ws);
    let send_keys = || {
        sent.try_iter()
            .filter_map(|c| match c {
                HostCommand::Terminal {
                    command: Command::SendKey(k),
                    ..
                } => Some(k),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    rt.key(ctrl(Key::Command('j')));
    rt.frame(0.);
    assert!(rt.state.last_terminal_input.take().is_some());
    let keys = send_keys();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["action"], "press");
    assert_eq!(keys[1]["action"], "release");
    // A lock key is sent on both edges and, like the keyboard's own, is not typing.
    for (shortcut, name) in [('k', "caps_lock"), ('u', "num_lock")] {
        rt.key(ctrl(Key::Command(shortcut)));
        rt.frame(0.);
        let keys = send_keys();
        assert_eq!(keys.len(), 2, "{name}");
        for (key, action) in keys.iter().zip(["press", "release"]) {
            assert_eq!(key["key"], name);
            assert_eq!(key["action"], action, "{name}");
        }
        assert!(rt.state.last_terminal_input.is_none(), "{name}");
    }
    // A terminal that is not live was not typed into: the pause does not start.
    rt.update(|s, _| {
        s.last_terminal_input = None;
        let term = s.active_terminal_mut().unwrap();
        term.connection.model.lock().unwrap().control_connected = false;
    });
    rt.key(ctrl(Key::Command('j')));
    rt.frame(0.);
    assert!(rt.state.last_terminal_input.is_none());
    rt.update(|s, tx| {
        assert!(actions::run(s, "client.tab.close", &Value::Null, tx));
    });
    rt.frame(0.);
    assert!(rt.state.panel.as_ref().unwrap().title.contains("Close"));
}

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

/// Caps Lock on its own key, Caps Lock on Escape's key (`caps:swapescape`) and Num Lock.
const LOCKS: [(Code, Key, &str); 3] = [
    (Code::CapsLock, Key::CapsLock, "caps_lock"),
    (Code::Escape, Key::CapsLock, "caps_lock"),
    (Code::NumLock, Key::NumLock, "num_lock"),
];

/// Press, repeat and release `code` as `logical`.
fn hold(rt: &mut Runtime<Workspace>, code: Code, logical: &Key) {
    for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
        key(rt, code, plain(logical.clone()), pressed, repeat);
    }
}

fn pty_input(rx: &flume::Receiver<HostCommand>) -> Vec<HostCommand> {
    rx.try_iter()
        .filter(|c| {
            matches!(
                c,
                HostCommand::Terminal {
                    command: Command::Key(_)
                        | Command::KeyWithPrefix { .. }
                        | Command::Paste(_)
                        | Command::SendKey(_),
                    ..
                }
            )
        })
        .collect()
}

#[test]
fn lock_keys_reach_the_terminal_as_themselves_and_layout_switches_stay_local() {
    let (mut ws, _rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    let host = rt.state.hosts[0].id;
    rt.state.last_keypress = None;
    rt.state.focus_history.walk = Some(crate::app::focus_history::Walk {
        host,
        epoch: 0,
        scope: rex_rune::connection::FocusHistoryScope::Any,
        cursor: Some(7),
        pending_id: None,
        pending_deadline: None,
    });
    // A kitty keyboard program asks for every key, Caps Lock and Num Lock included; Ghostty
    // encodes nothing for them otherwise. Named after what the key does: with
    // `caps:swapescape` the Escape key is Caps Lock and must never type Escape.
    for (code, logical, name) in LOCKS {
        hold(&mut rt, code, &logical);
        let keys = sent_keys(&sent);
        assert_eq!(keys.len(), 3, "{code:?} as {logical:?}");
        for (payload, edge) in keys.iter().zip(["press", "repeat", "release"]) {
            assert_eq!(payload["action"], edge);
            assert_eq!(payload["key"], name, "{code:?} as {logical:?}");
            assert_eq!(payload["text"], "");
            assert_eq!(payload["consumed_mods"], "");
            assert_eq!(payload["unshifted_codepoint"], 0);
        }
        assert!(rt.state.forwarded.is_empty(), "{code:?} as {logical:?}");
    }
    // Switching a lock is not typing: the prompt idle clock and a focus history walk stay,
    // and remote navigation has no pause to wait out.
    assert!(rt.state.last_keypress.is_none());
    assert!(rt.state.last_terminal_input.is_none());
    assert!(rt.state.focus_history.walk.is_some());
    // The layout switches are still the keyboard's alone.
    for (code, logical) in [
        (Code::ShiftLeft, Key::GroupNext),
        (Code::AltRight, Key::ModeChange),
    ] {
        hold(&mut rt, code, &logical);
        assert_eq!(sent.try_iter().count(), 0, "{code:?} as {logical:?}");
        assert!(rt.state.forwarded.is_empty(), "{code:?} as {logical:?}");
    }
    // Scroll Lock was a key before and still is, and so is the Escape key itself.
    for (code, logical, name) in [
        (Code::ScrollLock, Key::ScrollLock, "scroll_lock"),
        (Code::Escape, Key::Escape, "escape"),
    ] {
        for pressed in [true, false] {
            key(&mut rt, code, plain(logical.clone()), pressed, false);
        }
        let keys = sent_keys(&sent);
        assert_eq!(keys.len(), 2, "{name}");
        assert!(keys.iter().all(|key| key["key"] == name), "{keys:?}");
    }
}

#[test]
fn a_lock_release_reaches_the_terminal_only_after_its_press_did() {
    let (mut ws, _rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    for (code, logical, _) in LOCKS {
        // No press, no repeat or release.
        key(&mut rt, code, plain(logical.clone()), true, true);
        key(&mut rt, code, plain(logical.clone()), false, false);
        assert!(sent_keys(&sent).is_empty(), "{code:?} as {logical:?}");
        // A press a popup kept keeps its repeats and release, after the popup is gone too.
        rt.update(|s, _| s.picker(false));
        key(&mut rt, code, plain(logical.clone()), true, false);
        rt.update(|s, tx| s.close_panel(tx));
        rt.frame(1. / 60.);
        key(&mut rt, code, plain(logical.clone()), true, true);
        key(&mut rt, code, plain(logical.clone()), false, false);
        assert!(sent_keys(&sent).is_empty(), "{code:?} as {logical:?}");
        assert!(rt.state.forwarded.is_empty());
    }
    // Held with Hyper, a lock key is no more the terminal's than any other key.
    let none = rune::KeyModifierState::default();
    rt.set_key_modifier_state(none.with_hyper(true));
    hold(&mut rt, Code::CapsLock, &Key::CapsLock);
    rt.set_key_modifier_state(none);
    assert!(sent_keys(&sent).is_empty());
    // One physical key is one hold, whatever the layout makes of it in between. An Escape
    // whose release arrives as Caps Lock (the layout switched mid-hold) is retired and sends
    // no Caps Lock release; a Caps Lock whose release arrives as Escape is released as
    // Caps Lock, never as Escape. Either way one release empties `forwarded`.
    let edges = |rt: &mut Runtime<Workspace>, logical: Key, pressed: bool| {
        key(rt, Code::Escape, plain(logical), pressed, false);
        sent_keys(&sent)
            .iter()
            .map(|k| {
                format!(
                    "{} {}",
                    k["key"].as_str().unwrap(),
                    k["action"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(edges(&mut rt, Key::Escape, true), ["escape press"]);
    assert!(edges(&mut rt, Key::CapsLock, false).is_empty());
    assert!(rt.state.forwarded.is_empty());
    assert_eq!(edges(&mut rt, Key::CapsLock, true), ["caps_lock press"]);
    assert_eq!(edges(&mut rt, Key::Escape, false), ["caps_lock release"]);
    assert!(rt.state.forwarded.is_empty());
    assert!(edges(&mut rt, Key::CapsLock, false).is_empty());
}

/// XKB `grp:caps_toggle`: Shift+Caps Lock presses Caps Lock, and releasing Shift first
/// delivers that physical key's release as Group Next. The recorded hold still retires and
/// releases as the lock that was pressed, and a Group Next with no hold stays local.
#[test]
fn a_lock_released_as_group_next_still_retires_its_hold() {
    let (mut ws, _rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    key(&mut rt, Code::CapsLock, plain(Key::CapsLock), true, false);
    assert_eq!(sent_keys(&sent).len(), 1);
    key(&mut rt, Code::CapsLock, plain(Key::GroupNext), false, false);
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["key"], "caps_lock");
    assert_eq!(keys[0]["action"], "release");
    assert!(rt.state.forwarded.is_empty());
    // No press went out on this key, so the layout switch's release is still not the
    // terminal's.
    rt.update(|s, tx| {
        assert!(!crate::app::input::on_key_up(s, &plain(Key::GroupNext), tx));
    });
    assert!(sent_keys(&sent).is_empty());
    assert!(rt.state.forwarded.is_empty());
}

#[test]
fn a_held_lock_repeats_and_releases_only_in_the_pane_its_press_went_to() {
    let (mut ws, _rx) = tabbed_workspace("split");
    let (b_sender, b_sent) = flume::unbounded();
    let (c_sender, c_sent) = flume::unbounded();
    live_terminal(&mut ws, "block:b", &b_sender);
    live_terminal(&mut ws, "block:c", &c_sender);
    let mut rt = runtime(ws);
    assert_eq!(rt.state.focused_block().as_deref(), Some("block:b"));
    key(&mut rt, Code::CapsLock, plain(Key::CapsLock), true, false);
    rt.state.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
        Some("block:c".into());
    assert_eq!(rt.state.focused_block().as_deref(), Some("block:c"));
    key(&mut rt, Code::CapsLock, plain(Key::CapsLock), true, true);
    key(&mut rt, Code::CapsLock, plain(Key::CapsLock), false, false);
    // Pane C never saw the press, so it gets no repeat or release; pane B gets its release.
    assert!(sent_keys(&c_sent).is_empty());
    let edges: Vec<_> = sent_keys(&b_sent)
        .iter()
        .map(|k| {
            format!(
                "{} {}",
                k["key"].as_str().unwrap(),
                k["action"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(edges, ["caps_lock press", "caps_lock release"]);
    assert!(rt.state.forwarded.is_empty());
}

#[test]
fn a_prompt_or_session_inspector_keeps_a_held_locks_release() {
    let (mut ws, _rx) = tabbed_workspace("single");
    let (sender, sent) = flume::unbounded();
    live_terminal(&mut ws, "block:a", &sender);
    let mut rt = runtime(ws);
    // Opened between press and release, the session inspector keeps the release.
    key(&mut rt, Code::NumLock, plain(Key::NumLock), true, false);
    rt.update(|s, _| s.show_ports(None));
    assert!(rt.state.session_inspector_open());
    key(&mut rt, Code::NumLock, plain(Key::NumLock), false, false);
    let keys = sent_keys(&sent);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["action"], "press");
    assert!(rt.state.forwarded.is_empty());
    rt.update(|s, tx| s.close_panel(tx));
    rt.frame(1. / 60.);
    // Any other popup lets it through, as for every other key, so no program keeps it held.
    key(&mut rt, Code::NumLock, plain(Key::NumLock), true, false);
    rt.update(|s, _| s.picker(false));
    key(&mut rt, Code::NumLock, plain(Key::NumLock), false, false);
    let actions: Vec<_> = sent_keys(&sent)
        .iter()
        .map(|k| k["action"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(actions, ["press", "release"]);
}

#[test]
fn lock_keys_keep_the_selection_and_run_no_lock_shortcut() {
    let (mut ws, _host) = tabbed_workspace("single");
    // A binding on a lock key never runs: the key is the keyboard's and the terminal's.
    overrides(
        &mut ws,
        json!([
            {"keys":"[CapsLock]","action":"client.zoom.out"},
            {"keys":"[NumLock]","action":"client.zoom.out"}
        ]),
    );
    let (sender, sent) = flume::unbounded();
    super::pane_verb_tests::framed_terminal(&mut ws, "block:a", &sender, b"alpha beta");
    let mut rt = runtime(ws);
    let grid = super::pane_verb_tests::rect(&rt, "grid:block:a");
    let (width, height) = crate::app::term::metrics(rt.state.settings.font_size).cell;
    let y = grid[1] + height / 2.;
    rt.pointer_down(grid[0] + width * 0.5, y);
    rt.pointer_move(grid[0] + width * 4.5, y);
    rt.pointer_up(grid[0] + width * 4.5, y);
    rt.frame(1. / 60.);
    let block = rt.state.term_key("block:a");
    assert!(rt.state.terminals[&block].has_selection());
    sent.try_iter().count();
    for (code, logical, name) in LOCKS {
        hold(&mut rt, code, &logical);
        let calls: Vec<_> = sent.try_iter().collect();
        assert!(
            !calls.iter().any(|c| matches!(
                c,
                HostCommand::Terminal {
                    command: Command::Selection(_),
                    ..
                }
            )),
            "{code:?} as {logical:?} cleared the selection"
        );
        let keys: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                HostCommand::Terminal {
                    command: Command::Key(key),
                    ..
                } => Some(key["key"].as_str().unwrap()),
                _ => None,
            })
            .collect();
        assert_eq!(keys, [name; 3]);
        assert!(rt.state.terminals[&block].has_selection(), "{code:?}");
    }
    assert_eq!(rt.state.settings.ui_scale, 1.0);
    assert!(rt.state.panel.is_none());
}

#[test]
fn lock_keys_leave_a_pending_sequence_copy_mode_and_the_find_bar_alone() {
    let (mut ws, _host) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([{"keys":"ctrl+b>j","action":"client.zoom.in"}]),
    );
    let (sender, sent) = flume::unbounded();
    super::pane_verb_tests::framed_terminal(&mut ws, "block:a", &sender, b"$ ");
    let mut rt = runtime(ws);
    rt.frame(1. / 60.);
    // Between the two keys of a sequence: the sequence waits, and the terminal hears nothing.
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), false, false);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    for (code, logical, _) in LOCKS {
        hold(&mut rt, code, &logical);
        assert_eq!(rt.state.bindings.sequence.depth, 1, "{code:?}");
        assert!(pty_input(&sent).is_empty(), "{code:?} as {logical:?}");
    }
    key(
        &mut rt,
        Code::KeyJ,
        plain(Key::Text("j".into())),
        true,
        false,
    );
    key(
        &mut rt,
        Code::KeyJ,
        plain(Key::Text("j".into())),
        false,
        false,
    );
    assert_eq!(rt.state.settings.ui_scale, 1.1);
    assert!(pty_input(&sent).is_empty());

    // Copy mode keeps going, and the terminal hears nothing.
    rt.update(|s, tx| s.enter_copy_mode(tx));
    rt.frame(1. / 60.);
    assert!(rt.state.in_copy_mode());
    sent.try_iter().count();
    for (code, logical, _) in LOCKS {
        hold(&mut rt, code, &logical);
        assert!(rt.state.in_copy_mode(), "{code:?} as {logical:?}");
        assert!(pty_input(&sent).is_empty(), "{code:?} as {logical:?}");
    }
    rt.update(|s, _| s.exit_copy_mode());
    rt.frame(1. / 60.);

    // The find bar keeps the keyboard.
    rt.update(|s, _| s.open_search());
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let field = focused(&rt);
    assert!(
        field.as_deref().is_some_and(|f| f.contains("search")),
        "the find bar takes the keys: {field:?}"
    );
    sent.try_iter().count();
    for (code, logical, _) in LOCKS {
        hold(&mut rt, code, &logical);
        assert_eq!(focused(&rt), field, "{code:?} as {logical:?}");
        assert!(pty_input(&sent).is_empty(), "{code:?} as {logical:?}");
    }
    let block = rt.state.term_key("block:a");
    assert!(rt.state.terminals[&block].search.is_some());
    assert!(rt.state.forwarded.is_empty());
}

#[test]
fn caps_lock_in_a_focused_field_runs_no_shortcut_and_keeps_a_pending_sequence() {
    let mut ws = workspace();
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+b>j","action":"client.zoom.in"},
            {"keys":"[CapsLock]","action":"client.zoom.out"}
        ]),
    );
    ws.picker(false);
    ws.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new("keep");
    let mut rt = runtime(ws);
    click(&mut rt, "popup-search");
    assert!(
        focused(&rt).is_some_and(|path| path.contains("popup-search")),
        "the Commands field takes the keys: {:?}",
        focused(&rt)
    );
    let caps = KeyEvent {
        key: Key::CapsLock,
        mods: Mods::default(),
    };
    // A field hands its keys to the global shortcuts itself. Caps Lock is bound here, and
    // still runs nothing.
    key(&mut rt, Code::CapsLock, caps.clone(), true, false);
    key(&mut rt, Code::CapsLock, caps.clone(), false, false);
    assert_eq!(rt.state.settings.ui_scale, 1.0);
    // Switched between the two keys of a sequence, it leaves the sequence waiting.
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), true, false);
    key(&mut rt, Code::KeyB, ctrl(Key::Command('b')), false, false);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    key(&mut rt, Code::CapsLock, caps.clone(), true, false);
    key(&mut rt, Code::CapsLock, caps, false, false);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    let j = KeyEvent {
        key: Key::Text("J".into()),
        mods: Mods::default(),
    };
    key(&mut rt, Code::KeyJ, j, true, false);
    assert_eq!(rt.state.settings.ui_scale, 1.1);
    assert_eq!(rt.state.panel.as_ref().unwrap().inputs[0].text, "keep");
}

#[test]
fn a_key_held_with_hyper_or_a_separate_meta_is_not_the_bare_key() {
    let none = rune::KeyModifierState::default();
    for held in [none.with_hyper(true), none.with_xkb_meta(true)] {
        let (mut ws, _rx) = tabbed_workspace("single");
        overrides(&mut ws, json!([{"keys":"x","action":"client.settings"}]));
        let (sender, sent) = flume::unbounded();
        live_terminal(&mut ws, "block:a", &sender);
        let mut rt = runtime(ws);
        let bare = |c: &str| KeyEvent {
            key: Key::Text(c.into()),
            mods: Mods::default(),
        };
        // Rune leaves Hyper and a Meta of its own out of `Mods`: the key arrives looking bare.
        // A bare binding does not run for it, held or after the modifier is let go.
        rt.set_key_modifier_state(held);
        key(&mut rt, Code::KeyX, bare("x"), true, false);
        key(&mut rt, Code::KeyX, bare("x"), true, true);
        rt.set_key_modifier_state(none);
        key(&mut rt, Code::KeyX, bare("x"), true, true);
        key(&mut rt, Code::KeyX, bare("x"), false, false);
        assert!(rt.state.panel.is_none(), "{held:?}");
        assert_eq!(sent.try_iter().count(), 0, "{held:?}");
        // An unbound key is not typed into the terminal, and sends no release either.
        rt.set_key_modifier_state(held);
        for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
            key(&mut rt, Code::KeyK, bare("k"), pressed, repeat);
        }
        assert_eq!(sent.try_iter().count(), 0, "{held:?}");
        assert!(rt.state.forwarded.is_empty(), "{held:?}");
        // A key that went to the terminal before the modifier went down still gets its
        // release there, and none of its repeats in between.
        rt.set_key_modifier_state(none);
        key(&mut rt, Code::KeyK, bare("k"), true, false);
        rt.set_key_modifier_state(held);
        key(&mut rt, Code::KeyK, bare("k"), true, true);
        key(&mut rt, Code::KeyK, bare("k"), false, false);
        let actions: Vec<_> = sent_keys(&sent)
            .into_iter()
            .map(|key| key["action"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(actions, ["press", "release"], "{held:?}");
        // Pressed bare, the binding runs as it always did.
        rt.set_key_modifier_state(none);
        key(&mut rt, Code::KeyX, bare("x"), true, false);
        assert!(rt.state.panel.is_some(), "{held:?}");
    }
}

/// Send a native press with the key's unmodified layout character, as a real keyboard does.
fn key_with_base(
    rt: &mut Runtime<Workspace>,
    code: Code,
    event: KeyEvent,
    base: Option<char>,
    pressed: bool,
    repeat: bool,
) {
    rt.physical_key_input(
        PhysicalInput::Key {
            key: code,
            mods: event.mods,
            pressed,
            repeat,
            text: None,
            consumed_mods: Mods::default(),
        },
        event,
        base,
    );
    rt.frame(1. / 60.);
}

fn alt_graph(rt: &mut Runtime<Workspace>, held: bool) {
    rt.physical_key_input(
        PhysicalInput::Key {
            key: Code::AltRight,
            mods: Mods::default(),
            pressed: held,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        },
        KeyEvent {
            key: Key::Modifier {
                modifier: rune::Modifier::AltGraph,
                pressed: held,
            },
            mods: Mods::default(),
        },
        None,
    );
    rt.set_key_modifier_state(rune::KeyModifierState::default().with_alt_graph(held));
    rt.frame(1. / 60.);
}

#[test]
fn a_higher_layout_level_runs_its_own_shortcut_284() {
    let (mut ws, _rx) = tabbed_workspace("single");
    overrides(
        &mut ws,
        json!([
            {"keys": "ctrl+space>[", "action": "pane.copy_mode"},
            {"keys": "ctrl+space>e", "action": "client.settings"}
        ]),
    );
    let (sender, _sent) = flume::unbounded();
    super::pane_verb_tests::framed_terminal(&mut ws, "block:a", &sender, b"$ ");
    let mut rt = runtime(ws);
    let space = || KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    };
    // de(neo_qwertz): Ctrl+Space then Mod3+E, which types `[` while `e` is its base key.
    key(&mut rt, Code::Space, space(), true, false);
    key(&mut rt, Code::Space, space(), false, false);
    alt_graph(&mut rt, true);
    key_with_base(
        &mut rt,
        Code::KeyE,
        KeyEvent {
            key: Key::Text("[".into()),
            mods: Mods::default(),
        },
        Some('e'),
        true,
        false,
    );
    assert!(rt.state.in_copy_mode(), "Ctrl+Space>[ runs copy mode");
    assert!(rt.state.panel.is_none(), "Ctrl+Space>[ is not Ctrl+Space>e");
    // The plain key still spells its own shortcut.
    rt.update(|s, _| s.exit_copy_mode());
    rt.frame(1. / 60.);
    assert!(!rt.state.in_copy_mode());
    alt_graph(&mut rt, false);
    key(&mut rt, Code::Space, space(), true, false);
    key(&mut rt, Code::Space, space(), false, false);
    key_with_base(
        &mut rt,
        Code::KeyE,
        KeyEvent {
            key: Key::Text("e".into()),
            mods: Mods::default(),
        },
        Some('e'),
        true,
        false,
    );
    assert!(rt.state.panel.is_some(), "Ctrl+Space>e runs Settings");
    assert!(!rt.state.in_copy_mode(), "Ctrl+Space>e is not Ctrl+Space>[");
}

#[test]
fn recording_a_higher_layout_level_spells_its_own_character_284() {
    let (mut ws, _rx) = tabbed_workspace("single");
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(crate::app::panel::SettingsSection::Shortcuts);
    ws.record_shortcut("client.settings", None, &mut rune::Tx::default());
    let mut rt = runtime(ws);
    key(
        &mut rt,
        Code::Space,
        KeyEvent {
            key: Key::Text(" ".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        },
        true,
        false,
    );
    alt_graph(&mut rt, true);
    key_with_base(
        &mut rt,
        Code::KeyE,
        KeyEvent {
            key: Key::Text("[".into()),
            mods: Mods::default(),
        },
        Some('e'),
        true,
        false,
    );
    let spells = |rt: &Runtime<Workspace>| -> String {
        rt.state
            .recorder
            .as_ref()
            .expect("recording")
            .chords
            .iter()
            .map(rex_rune::keymap::Chord::spelling)
            .collect::<Vec<_>>()
            .join(">")
    };
    assert_eq!(spells(&rt), "ctrl+space>[");
}
