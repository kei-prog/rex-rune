//! Issue #379: this computer's Rex config applies to sessions on other hosts.
//!
//! Every test has two saved hosts: `devbox`, on screen with session "s" and a split tab, and
//! `laptop`, the saved host on this user's own socket ("home"). Both workers' commands are
//! captured, so a test sees everything that would reach either server.
use super::key_mode_tests::ctrl;
use super::*;
use crate::app::{
    actions::{self, Kind, Scope, Unreachable},
    home::{Layer, SWITCH, Unavailable},
    panel::SettingsSection,
};
use rex_rune::{
    connection::{
        ConfigReload,
        keymap::{MergeDeclaration, Merged, Snapshot},
        relay,
    },
    keymap::{Overrides, Resolved, chain},
};
use rexrs::api::client::{Binding, InspectResponseAction, KeymapResponse, Mode};
use rune::PhysicalKeyCode as Code;
use serde_json::{Value, json};
use std::sync::Arc;

const HOST: usize = 0;
const HOME: usize = 1;

struct Rig {
    ws: Workspace,
    /// Commands to devbox's worker.
    host: flume::Receiver<HostCommand>,
    /// Commands to this computer's worker.
    home: flume::Receiver<HostCommand>,
    /// Commands from devbox's pane, which go to devbox's worker.
    pty: flume::Receiver<HostCommand>,
}

fn rig() -> Rig {
    let (mut ws, host) = with_tabs(workspace_hosts(2), "split");
    ws.settings.hosts[HOST].label = "devbox".into();
    ws.settings.hosts[HOME].label = "laptop".into();
    ws.home.endpoint = ws.settings.hosts[HOME].endpoint.clone();
    let home = capture_host(&mut ws, HOME);
    let (sender, pty) = flume::unbounded();
    live_terminal(&mut ws, "block:b", &sender);
    ws.hosts[HOST].model.connection_epoch = 3;
    ws.hosts[HOME].model.connection_epoch = 5;
    Rig {
        ws,
        host,
        home,
        pty,
    }
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
}

fn from(mut binding: Binding, source: &str) -> Binding {
    binding.source = Some(source.into());
    binding
}

fn lua(name: &str) -> InspectResponseAction {
    InspectResponseAction::new(name).kind("lua").title(name)
}

/// What a server answers this client's own request with: the client's layers, with the
/// server's `config` bindings above the defaults, highest first.
fn reply(
    ws: &Workspace,
    instance: &str,
    config: Vec<Binding>,
    actions: Vec<InspectResponseAction>,
    modes: Vec<Mode>,
) -> KeymapResponse {
    let mut reply = KeymapResponse {
        bindings: config,
        actions,
        modes,
        ..Default::default()
    };
    let client = ws.local_keymap.bindings.iter().map(|b| b.binding.clone());
    reply.bindings.extend(client);
    reply.config.instance_id = instance.into();
    reply.config.hash = format!("hash of {instance}");
    reply
}

/// Host `index` answered its keymap request with `reply`.
fn answered(ws: &mut Workspace, index: usize, reply: KeymapResponse) {
    let generation = ws.keymap_generation;
    let model = &mut ws.hosts[index].model;
    model.connected = true;
    model.keymap = Some(Arc::new(Snapshot {
        generation,
        resolved: Resolved::from_server(&reply, &Overrides::default()),
        reply,
    }));
    model.keymap_revision += 1;
    ws.sync_merged();
}

/// The merges this computer's worker was asked for, and nothing else: it is never sent
/// anything but a keymap declaration.
fn declared(home: &flume::Receiver<HostCommand>) -> Vec<MergeDeclaration> {
    home.try_iter()
        .filter_map(|command| match command {
            HostCommand::MergedKeymap(declaration) => Some(*declaration),
            HostCommand::Keymap(_) | HostCommand::DropMergedKeymap { .. } => None,
            _ => panic!("this computer's worker was sent something other than a keymap"),
        })
        .collect()
}

/// This computer's server's answer to `declaration`: its `config` above the layers sent.
fn merged(
    declaration: &MergeDeclaration,
    base: &KeymapResponse,
    config: Vec<Binding>,
) -> KeymapResponse {
    let mut reply = KeymapResponse {
        bindings: config,
        actions: base.actions.clone(),
        modes: base.modes.clone(),
        config: base.config.clone(),
        ..Default::default()
    };
    for layer in declaration.request.defaults.iter().rev() {
        let stamped = layer.bindings.iter().rev().cloned();
        reply
            .bindings
            .extend(stamped.map(|binding| from(binding, &layer.name)));
    }
    reply
}

/// Install the home worker's result for `declaration`, as its model would carry it.
fn resolved(ws: &mut Workspace, declaration: &MergeDeclaration, reply: KeymapResponse) {
    ws.hosts[HOME].model.merged.insert(
        declaration.for_host,
        Arc::new(Merged::new(declaration, reply)),
    );
    ws.sync_merged();
}

fn actions_sent(host: &flume::Receiver<HostCommand>) -> Vec<Value> {
    host.try_iter()
        .filter_map(|command| match command {
            HostCommand::Action { request, .. } => Some(json!(request)),
            _ => None,
        })
        .collect()
}

fn chip(rt: &Runtime<Workspace>) -> Option<String> {
    has(rt, "mode-chip").then(|| element_text(rt, "mode-name").join(""))
}

/// This computer's config for most tests: a prefix sequence, an exclusive mode, a shared
/// key, a custom action and a Lua function.
fn home_config() -> Vec<Binding> {
    vec![
        from(Binding::new(["ctrl+h"], "client.key.forward"), "init.lua:9"),
        from(Binding::new(["ctrl+e"], "where"), "init.lua:8"),
        from(
            Binding::new(["left"], "pane.resize")
                .args(json!({"direction":"left","amount":1}))
                .mode("resize"),
            "init.lua:7",
        ),
        from(
            Binding::new(["ctrl+r"], "client.mode.enter").args(json!({"name":"resize"})),
            "init.lua:6",
        ),
        from(
            Binding::new(["ctrl+g"], "client.sidebar.toggle"),
            "init.lua:5",
        ),
        from(
            Binding::new(["ctrl+a", "c"], "client.tab.new"),
            "init.lua:4",
        ),
    ]
}

fn home_reply(ws: &Workspace) -> KeymapResponse {
    reply(
        ws,
        "laptop",
        home_config(),
        vec![lua("where")],
        vec![Mode {
            name: "resize".into(),
            exclusive: true,
            blocked: Vec::new(),
        }],
    )
}

/// devbox's own config: a free key, the shared key, a Lua function and its own action.
fn host_reply(ws: &Workspace) -> KeymapResponse {
    reply(
        ws,
        "devbox",
        vec![
            from(Binding::new(["ctrl+y"], "client.key.forward"), "init.lua:3"),
            from(Binding::new(["ctrl+g"], "pane.zoom"), "init.lua:2"),
            from(Binding::new(["ctrl+j"], "ronly"), "keys.lua:1"),
        ],
        vec![lua("ronly")],
        Vec::new(),
    )
}

/// Both servers answered and the home worker resolved the merge.
fn layered() -> (Rig, MergeDeclaration) {
    let mut rig = rig();
    let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));
    (rig, declaration)
}

#[test]
fn a_host_with_no_config_takes_this_computers_sequence_and_exclusive_mode() {
    let mut rig = rig();
    rig.ws.settings.local_rex_config = false;
    let (host, home) = (
        reply(&rig.ws, "devbox", Vec::new(), Vec::new(), Vec::new()),
        home_reply(&rig.ws),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home);
    let mut rt = runtime(rig.ws);
    settle(&mut rt);

    // The issue: with only the host's own keymap, the prefix is the terminal's key.
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    let typed = sent_keys(&rig.pty);
    assert_eq!(typed.len(), 1);
    assert_eq!(
        (&typed[0]["key"], &typed[0]["mods"]),
        (&json!("key_a"), &json!("ctrl"))
    );
    assert!(requests(&rig.host).is_empty());

    // On: the host's config adds nothing, so this computer's own map is the answer and
    // no request is made for it.
    rt.update(|s, _| s.set_local_rex_config(true));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Home { .. }
    ));
    assert!(declared(&rig.home).is_empty());

    // The prefix sequence runs a client action on the session on screen: devbox's.
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    press(&mut rt, Key::Text("c".into()));
    let sent = requests(&rig.host);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (sent[0].0.as_str(), sent[0].1.as_str()),
        ("session.new_window", "s")
    );
    assert!(sent_keys(&rig.pty).is_empty(), "nothing was typed");

    // The exclusive mode: named at once, its own key runs on devbox, and a key it does not
    // bind goes nowhere.
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    press(&mut rt, Key::Left);
    assert_eq!(requests(&rig.host)[0].0, "session.resize_pane");
    press(&mut rt, Key::Text("z".into()));
    assert!(
        sent_keys(&rig.pty).is_empty(),
        "an exclusive mode takes unbound keys"
    );
    press(&mut rt, Key::Escape);
    assert_eq!(chip(&rt), None);

    // Nothing at all reached this computer's server: no session, no action, no key.
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn a_hosts_free_key_runs_on_the_host_and_this_computer_wins_a_shared_key() {
    let mut rig = rig();
    let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());

    // One merge is declared, to this computer's worker only: the host's config as a layer
    // with no sources, under the same actions and overrides as the ordinary request.
    let mut merges = declared(&rig.home);
    assert_eq!(merges.len(), 1);
    let declaration = merges.pop().unwrap();
    assert_eq!(declaration.for_host, rig.ws.hosts[HOST].id.0);
    assert_eq!(declaration.key.epoch, 3);
    assert_eq!(declaration.key.instance, "devbox");
    let ordinary = json!(rig.ws.keymap_declaration().request);
    let request = json!(declaration.request);
    for same in ["actions", "server_actions", "overrides"] {
        assert_eq!(request[same], ordinary[same], "{same}");
    }
    assert_eq!(request["defaults"][0]["name"], "linux");
    assert_eq!(request["defaults"][0], ordinary["defaults"][0]);
    assert_eq!(
        request["defaults"][1],
        json!({"name": "host", "bindings": [
            {"keys": ["ctrl+j"], "action": "ronly"},
            {"keys": ["ctrl+g"], "action": "pane.zoom"},
            {"keys": ["ctrl+y"], "action": "client.key.forward"},
        ]})
    );
    assert!(
        rig.host.try_iter().next().is_none(),
        "the host is asked nothing new"
    );

    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    // Until this computer's server answers, the host keeps its own keymap.
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_eq!(requests(&rig.host)[0].0, "session.zoom_block");

    let reply = merged(&declaration, &home, home_config());
    rt.update(|s, _| resolved(s, &declaration, reply.clone()));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // A free key the host bound to its own action: asked of the host, as it is today.
    ctrl(&mut rt, Code::KeyJ, 'j');
    rt.frame(1. / 60.);
    assert_eq!(
        actions_sent(&rig.host),
        [json!({"action": "ronly", "origin": "key", "session_id": "s", "block_id": "block:b"})]
    );
    // The shared key: this computer's binding runs, the host's does not.
    let open = rt.state.sidebar.is_open();
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_ne!(rt.state.sidebar.is_open(), open);
    assert!(
        requests(&rig.host).is_empty(),
        "the host's zoom lost the key"
    );
    // The host's Lua function still gets its key, through the host's own client.key.
    ctrl(&mut rt, Code::KeyY, 'y');
    rt.frame(1. / 60.);
    let typed = sent_keys(&rig.pty);
    assert_eq!(typed.len(), 1);
    assert_eq!(typed[0]["key"], "key_y");
    assert!(
        declared(&rig.home).is_empty(),
        "and this computer's server heard nothing"
    );
}

/// What the app asked devbox's worker to run, collected once: actions to run on this
/// computer's server, and devbox's own `client.action` requests.
fn runs_sent(host: &flume::Receiver<HostCommand>) -> (Vec<relay::HomeAction>, Vec<Value>) {
    let (mut home, mut own) = (Vec::new(), Vec::new());
    for command in host.try_iter() {
        match command {
            HostCommand::HomeAction(action) => home.push(*action),
            HostCommand::Action { request, .. } => own.push(json!(request)),
            _ => {}
        }
    }
    (home, own)
}

/// [`runs_sent`], when devbox's own actions must not have been asked for either.
fn home_actions_sent(host: &flume::Receiver<HostCommand>) -> Vec<relay::HomeAction> {
    let (home, own) = runs_sent(host);
    assert!(own.is_empty(), "devbox was asked to run {own:?}");
    home
}

#[test]
fn this_computers_action_runs_for_the_hosts_session_and_a_function_is_skipped_and_said_once() {
    let (rig, _) = layered();
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    // This computer's custom action: sent once, to devbox's worker (so it waits behind what
    // was typed there), naming this computer's worker and devbox's session and pane.
    ctrl(&mut rt, Code::KeyE, 'e');
    rt.frame(1. / 60.);
    let (sent, own) = runs_sent(&rig.host);
    assert_eq!(sent.len(), 1);
    assert!(own.is_empty(), "never devbox's own client.action");
    let action = &sent[0];
    assert_eq!(
        json!(action.request),
        json!({"action": "where", "origin": "key", "session_id": "s", "block_id": "block:b"}),
        "the worker adds servers and server; the app sends neither"
    );
    assert_eq!(
        (action.epoch, action.home.epoch, action.home.name.as_str()),
        (3, 5, "devbox")
    );
    assert_eq!(action.generation, rt.state.keymap_generation);
    assert!(
        action
            .home
            .commands
            .same_channel(&rt.state.hosts[HOME].connection.commands)
    );
    assert!(sent_keys(&rig.pty).is_empty(), "the key was the action's");
    assert!(
        rig.home.try_iter().next().is_none(),
        "this computer's worker hears of it only from devbox's"
    );
    // A Lua function of this computer's config is still skipped: the terminal gets it.
    ctrl(&mut rt, Code::KeyH, 'h');
    rt.frame(1. / 60.);
    let typed: Vec<_> = sent_keys(&rig.pty)
        .iter()
        .map(|key| key["key"].clone())
        .collect();
    assert_eq!(typed, [json!("key_h")]);
    assert!(rig.host.try_iter().next().is_none());
    assert_eq!(
        rt.state.keymap_problems(),
        [
            "Ctrl H is bound to a Lua function in this computer's Rex config. A function cannot run for a session on another host, so the key is skipped here. Define it with rex.action and bind its name to run it here too.",
        ]
    );
    // On this computer's own sessions both run as they always did.
    rt.update(|s, _| {
        s.active = HOME;
        s.update_visibility();
    });
    assert_eq!(rt.state.keymap_for(HOME).layer, Layer::Own);
    assert!(rt.state.keymap_problems().is_empty());
    let effective = rt.state.keymap_for(HOME);
    let kinds: Vec<_> = effective.resolved.bindings[..2]
        .iter()
        .map(|row| actions::classify_in(&row.binding, effective.scope))
        .collect();
    assert!(matches!(kinds[0], Kind::Forward));
    assert!(matches!(kinds[1], Kind::Server { .. }));
}

#[test]
fn a_hosts_binding_never_means_this_computers_action() {
    let home = [lua("where"), lua("shared")];
    let host = [lua("shared")];
    let scope = Scope {
        host: &host,
        home: Some(&home[..]),
    };
    // The server stamps a host layer's bindings `host`, whatever the host called them.
    let hosts = from(Binding::new(["ctrl+j"], "where"), chain::HOST_LAYER);
    assert_eq!(actions::unreachable(&hosts, scope), None);
    assert!(matches!(actions::classify_in(&hosts, scope), Kind::Skip));
    // A name both define is the host's own when the host bound it.
    let both = from(Binding::new(["ctrl+j"], "shared"), chain::HOST_LAYER);
    assert_eq!(actions::unreachable(&both, scope), None);
    assert!(matches!(
        actions::classify_in(&both, scope),
        Kind::Server { .. }
    ));
    // A binding with no source at all is treated as a host's, never as this computer's.
    let unsourced = Binding::new(["ctrl+j"], "where");
    assert_eq!(actions::unreachable(&unsourced, scope), None);
    assert!(matches!(
        actions::classify_in(&unsourced, scope),
        Kind::Skip
    ));
    // This computer's own binding, and a name bound from shortcuts.json, mean its action.
    for source in ["init.lua:4", "settings", "recorded"] {
        let ours = from(Binding::new(["ctrl+j"], "shared"), source);
        assert_eq!(actions::unreachable(&ours, scope), None, "{source}");
        assert!(
            matches!(actions::classify_in(&ours, scope), Kind::Home { .. }),
            "{source}"
        );
    }
    // None of the host's bindings above means it.
    for binding in [&hosts, &both, &unsourced] {
        assert!(actions::home_action(binding, scope).is_none());
    }
    // A function: the host's goes to the host, this computer's goes nowhere.
    let function = Binding::new(["ctrl+y"], "client.key.forward");
    assert!(matches!(
        actions::classify_in(&from(function.clone(), chain::HOST_LAYER), scope),
        Kind::Forward
    ));
    assert_eq!(
        actions::unreachable(&from(function, "init.lua:9"), scope),
        Some(Unreachable::Function)
    );

    // End to end, with a host that forges its sources: it names a binding after a file of
    // this computer's config and after the client's own layers. Each is sent as the host's
    // layer, comes back stamped as the host's, and runs nothing of this computer's.
    let mut rig = rig();
    let forged = reply(
        &rig.ws,
        "devbox",
        vec![
            from(Binding::new(["ctrl+e"], "where"), "init.lua:8"),
            from(Binding::new(["ctrl+j"], "where"), "settings"),
            from(Binding::new(["ctrl+u"], "where"), "linux"),
        ],
        Vec::new(),
        Vec::new(),
    );
    let home = reply(
        &rig.ws,
        "laptop",
        Vec::new(),
        vec![lua("where")],
        Vec::new(),
    );
    answered(&mut rig.ws, HOST, forged);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let layers = json!(declaration.request.defaults);
    assert_eq!(layers[1]["bindings"].as_array().unwrap().len(), 3);
    assert!(
        layers[0]["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|binding| binding["action"] != "where")
    );
    let reply = merged(&declaration, &home, Vec::new());
    resolved(&mut rig.ws, &declaration, reply);
    let effective = rig.ws.keymap_for(HOST);
    let forged: Vec<_> = effective
        .resolved
        .bindings
        .iter()
        .filter(|row| row.binding.action == "where")
        .collect();
    assert_eq!(forged.len(), 3);
    for row in forged {
        assert_eq!(row.binding.source.as_deref(), Some(chain::HOST_LAYER));
        assert_eq!(actions::unreachable(&row.binding, effective.scope), None);
        assert!(matches!(
            actions::classify_in(&row.binding, effective.scope),
            Kind::Skip
        ));
    }
    assert!(rig.ws.keymap_problems().is_empty());
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyE, 'e');
    rt.frame(1. / 60.);
    let sent: Vec<_> = rig.host.try_iter().collect();
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, HostCommand::Action { .. } | HostCommand::HomeAction(_))),
        "a forged source runs no action anywhere"
    );
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn the_switch_off_ends_a_mode_at_once_and_restores_the_hosts_own_keymap() {
    let (rig, declaration) = layered();
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));

    rt.update(|s, _| s.set_local_rex_config(false));
    rt.frame(1. / 60.);
    assert_eq!(
        chip(&rt),
        None,
        "the mode ended with its keymap, before any key"
    );
    assert!(rt.state.bindings.modes.is_empty());
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    // The merge is dropped on this computer's worker, and nothing else is sent anywhere.
    let dropped: Vec<_> = rig.home.try_iter().collect();
    assert!(matches!(
        dropped.as_slice(),
        [HostCommand::DropMergedKeymap { for_host }] if *for_host == declaration.for_host
    ));
    assert!(rig.host.try_iter().next().is_none());
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert_eq!(saved["local_rex_config"], false);

    // The host's own keymap again: its zoom has the shared key, and this computer's
    // sequence is the terminal's key.
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_eq!(requests(&rig.host)[0].0, "session.zoom_block");
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(sent_keys(&rig.pty)[0]["key"], "key_a");

    // On again: the same merge is declared again, and the setting is no longer written.
    rt.update(|s, _| s.set_local_rex_config(true));
    let again = declared(&rig.home);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].key, declaration.key);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert!(saved.get("local_rex_config").is_none());
}

/// Every request a worker would put on the wire comes from a command. With the switch off,
/// or with no host on this user's own socket, the commands are today's.
#[test]
fn off_or_without_a_home_host_every_command_is_todays() {
    for no_home in [false, true] {
        let mut rig = rig();
        if no_home {
            rig.ws.home.endpoint = "unix:///nonexistent/no-such-home.sock".into();
        } else {
            rig.ws.settings.local_rex_config = false;
        }
        let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
        answered(&mut rig.ws, HOST, host);
        answered(&mut rig.ws, HOME, home);
        assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
        let mut rt = runtime(rig.ws);
        settle(&mut rt);
        ctrl(&mut rt, Code::KeyJ, 'j');
        ctrl(&mut rt, Code::KeyG, 'g');
        ctrl(&mut rt, Code::KeyA, 'a');
        rt.frame(1. / 60.);
        // A shortcut is recorded: the one request every host gets is declared again.
        rt.update(|s, _| s.keymap_changed());
        let today = json!(
            rexrs::api::client::Keymap::new()
                .actions(actions::declarations())
                .server_actions("all")
                .defaults([rex_rune::keymap::defaults()])
                .overrides(crate::app::recorder::layers(&rt.state.settings))
        );
        assert_eq!(today["defaults"].as_array().unwrap().len(), 1);
        for (name, worker) in [("devbox", &rig.host), ("laptop", &rig.home)] {
            let mut keymaps = 0;
            for command in worker.try_iter() {
                match command {
                    HostCommand::Keymap(declaration) => {
                        assert_eq!(json!(declaration.request), today, "{name}");
                        keymaps += 1;
                    }
                    HostCommand::Action { request, .. } => assert_eq!(
                        json!(request),
                        json!({"action": "ronly", "origin": "key", "session_id": "s",
                            "block_id": "block:b"}),
                    ),
                    HostCommand::Request { method, .. } => {
                        assert_eq!((name, method.as_str()), ("devbox", "session.zoom_block"))
                    }
                    HostCommand::MergedKeymap(_) | HostCommand::DropMergedKeymap { .. } => {
                        panic!("{name} was sent a merge (no_home: {no_home})")
                    }
                    _ => panic!("{name} was sent an unexpected command"),
                }
            }
            assert_eq!(keymaps, 1, "{name}");
        }
        assert_eq!(sent_keys(&rig.pty)[0]["key"], "key_a");
    }
}

#[test]
fn home_going_away_mid_sequence_drops_the_prefix_and_replays_nothing() {
    let mut rig = rig();
    let (host, home) = (
        reply(&rig.ws, "devbox", Vec::new(), Vec::new(), Vec::new()),
        home_reply(&rig.ws),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(rt.state.bindings.sequence.depth, 1);

    // This computer's server stops: its worker's model says so, as on a real disconnect.
    let stopped = |s: &mut Workspace, tx: &mut rune::Tx| {
        let mut model = s.hosts[HOME].model.clone();
        model.connected = false;
        model.keymap = None;
        model.merged.clear();
        model.keymap_revision += 1;
        *s.hosts[HOME].connection.model.lock().unwrap() = model;
        s.sync_host(s.hosts[HOME].id, tx);
    };
    rt.update(stopped);
    assert_eq!(
        rt.state.bindings.sequence.depth, 0,
        "dropped where it happened"
    );
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    assert_eq!(rt.state.home_unavailable(), Some(Unavailable::NotRunning));
    // The rest of the sequence is an ordinary key now, and the prefix is not sent after it.
    press(&mut rt, Key::Text("c".into()));
    let typed = sent_keys(&rig.pty);
    assert!(typed.iter().all(|key| key["key"] != "key_a"), "{typed:?}");
    assert!(requests(&rig.host).is_empty(), "no tab was made");

    // The server comes back with its config: the layer applies again, and a mode entered
    // under it ends when the config is loaded again, not at the next key.
    rt.update(|s, _| answered(s, HOME, home.clone()));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Home { .. }
    ));
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    rt.update(|s, _| answered(s, HOME, home.clone()));
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt), None);
    // The same when the new config's keymap is slow to arrive: the worker says the old one
    // is being replaced and drops its merges, while still connected. (The worker's side of
    // this is `a_reload_of_this_computers_config_ends_the_merged_map_at_once`.)
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    rt.update(|s, tx| {
        let mut model = s.hosts[HOME].model.clone();
        model.keymap_refreshing = true;
        model.merged.clear();
        *s.hosts[HOME].connection.model.lock().unwrap() = model;
        s.sync_host(s.hosts[HOME].id, tx);
    });
    rt.frame(1. / 60.);
    assert_eq!(
        chip(&rt),
        None,
        "no mode outlives the keymap it was entered under"
    );
    assert!(rt.state.hosts[HOME].model.keymap.is_some());
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    // Nothing started, stopped or reconnected this computer's server, and no session or
    // action was asked of it.
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn a_stale_or_refused_merge_is_never_used() {
    let (mut rig, declaration) = layered();
    let serial = rig.ws.keymap_for(HOST).layer;
    // The host reconnects: its key changes, and the old merge is not used meanwhile.
    rig.ws.hosts[HOST].model.connection_epoch += 1;
    rig.ws.sync_merged();
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    let again = declared(&rig.home)
        .pop()
        .expect("declared again for the new connection");
    assert_eq!(again.key.epoch, declaration.key.epoch + 1);
    let home = home_reply(&rig.ws);
    resolved(&mut rig.ws, &again, merged(&again, &home, home_config()));
    assert_ne!(rig.ws.keymap_for(HOST).layer, serial);
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // This computer's config is loaded again: the merge over the old config is stale
    // until the worker's new one arrives.
    let mut reloaded = home.clone();
    reloaded.config.hash = "another hash".into();
    answered(&mut rig.ws, HOME, reloaded.clone());
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(
        declared(&rig.home).is_empty(),
        "the worker asks again by itself"
    );
    resolved(
        &mut rig.ws,
        &again,
        merged(&again, &reloaded, home_config()),
    );
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // This computer's server refuses the merge: the host keeps its own keymap and
    // Settings says why.
    let id = rig.ws.hosts[HOST].id.0;
    rig.ws.hosts[HOME].model.merged.remove(&id);
    // A refusal of an earlier merge, made from a keymap the host no longer has, says
    // nothing about this one: it is not shown, and the merge still counts as pending.
    let refused = |ws: &mut Workspace, key: &rex_rune::connection::keymap::MergeKey| {
        let errors = &mut ws.hosts[HOME].model.merged_errors;
        errors.insert(id, (key.clone(), "no layers here".into()));
        ws.sync_merged();
    };
    refused(&mut rig.ws, &declaration.key);
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(rig.ws.keymap_problems().is_empty());
    assert!(rig.ws.merge_pending(HOST));
    refused(&mut rig.ws, &again.key);
    assert!(!rig.ws.merge_pending(HOST));
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert_eq!(
        rig.ws.keymap_problems(),
        ["This computer's Rex config is not applied to sessions on devbox: no layers here"]
    );

    // A host that runs as the same machine and account reads the same files: not layered.
    let same = |ws: &mut Workspace, index: usize| {
        ws.hosts[index].model.server_info.process =
            rex_rune::connection::server_info::Answer::Reported(
                rex_rune::connection::server_info::Process {
                    host_id: Some("host:1".into()),
                    ..Default::default()
                },
            );
    };
    same(&mut rig.ws, HOST);
    same(&mut rig.ws, HOME);
    rig.ws.sync_merged();
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(rig.ws.keymap_problems().is_empty());
    let dropped: Vec<_> = rig.home.try_iter().collect();
    assert!(matches!(
        dropped.as_slice(),
        [HostCommand::DropMergedKeymap { .. }]
    ));
}

#[test]
fn hints_commands_and_settings_agree_with_what_the_keys_do() {
    let (rig, _) = layered();
    let ws = rig.ws;
    let effective = ws.keymap_for(HOST);
    // The hint cache is built from the map and scope dispatch reads.
    let cached: Vec<_> = ws
        .effective_bindings()
        .into_iter()
        .map(|row| row.binding.clone())
        .collect();
    let direct: Vec<_> = actions::effective_indices_in(effective.resolved, effective.scope)
        .into_iter()
        .map(|index| effective.resolved.bindings[index].binding.clone())
        .collect();
    assert_eq!(cached, direct);
    assert_eq!(
        ws.shortcut_detail("client.sidebar.toggle", &Value::Null),
        "Ctrl G"
    );
    assert_eq!(
        ws.shortcut_detail("client.tab.new", &Value::Null),
        "Ctrl A, C"
    );
    assert_eq!(
        ws.shortcut_detail("pane.zoom", &Value::Null),
        "Ctrl Shift Enter",
        "the host's Ctrl G lost to this computer's, so the default is the hint"
    );
    // This computer's action has its key; the host's own action keeps its own.
    assert_eq!(ws.shortcut_detail("where", &Value::Null), "Ctrl E");
    let commands = ws.commands();
    let row = |id: &str| commands.iter().find(|command| command.id == id);
    assert_eq!(
        row("server:ronly").expect("the host's action").entry.detail,
        "Ctrl J"
    );
    assert!(
        row("server:where").is_none(),
        "Server actions are the host's own"
    );
    let mine = row("local:where").expect("this computer's action");
    assert_eq!(
        (mine.group, mine.entry.detail.as_str()),
        (crate::app::commands::Group::Home, "Ctrl E")
    );

    // Settings, Shortcuts: each binding says whose config it is from.
    let rows = ws.shortcut_rows();
    let notes = |action: &str| {
        let row = rows.iter().find(|row| row.action == action).expect(action);
        row.notes.join(" · ")
    };
    assert!(
        notes("client.sidebar.toggle")
            .contains("Ctrl G from this computer's Rex config, init.lua:5"),
        "{}",
        notes("client.sidebar.toggle")
    );
    assert_eq!(notes("ronly"), "devbox's Rex config, keys.lua:1");
    assert!(
        notes("pane.zoom").contains("Ctrl G is taken by"),
        "{}",
        notes("pane.zoom")
    );
    assert!(
        notes("client.tab.new").contains("Ctrl A, C from this computer's Rex config, init.lua:4"),
        "{}",
        notes("client.tab.new")
    );
    // On a row with one binding the note stands alone.
    assert_eq!(
        notes("client.mode.enter"),
        "This computer's Rex config, init.lua:6"
    );
    assert_eq!(notes("where"), "This computer's Rex config, init.lua:8");
}

#[test]
fn the_switch_is_found_by_settings_search_saved_only_when_off_and_says_why_it_is_disabled() {
    let (rig, _) = layered();
    let mut rt = polled_runtime_at(rig.ws, (640., 480.));
    rt.update(|s, tx| s.perform(Intent::Settings, tx));
    settle(&mut rt);
    rt.update(|s, _| {
        // A filter left on the Shortcuts page would hide the section the hit opens.
        s.shortcut_filter = rune::TextEdit::new("ctrl+g");
        s.settings_nav.search.text = "computer's Rex config".into();
        s.settings_search_changed();
    });
    let hit = &rt.state.settings_nav.hits()[0];
    assert_eq!(hit.label, SWITCH);
    assert_eq!(hit.page, SettingsSection::Shortcuts);
    settle(&mut rt);
    click(&mut rt, "settings-hit:0");
    settle(&mut rt);
    assert_eq!(rt.state.shortcut_filter.text, "");
    let switch = |rt: &Runtime<Workspace>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("local-rex-config"))
            .expect("the switch")
    };
    assert_eq!(
        switch(&rt).rect,
        switch(&rt).visible,
        "the hit scrolls to it"
    );
    assert!(!switch(&rt).disabled);
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides this computer's Rex config, which overrides the host's"));
    for on in [false, true] {
        click(&mut rt, "local-rex-config");
        settle(&mut rt);
        assert_eq!(rt.state.settings.local_rex_config, on);
        let saved: Value =
            serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
        assert_eq!(
            saved.get("local_rex_config"),
            (!on).then_some(&json!(false))
        );
    }

    // This computer's server is not running: disabled, and the helper says why.
    let texts = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    rt.update(|s, _| {
        s.hosts[HOME].model.connected = false;
        s.sync_merged();
    });
    settle(&mut rt);
    assert!(switch(&rt).disabled);
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t == Unavailable::NotRunning.reason())
    );
    click(&mut rt, "local-rex-config");
    settle(&mut rt);
    assert!(
        rt.state.settings.local_rex_config,
        "a disabled switch keeps the saved choice"
    );
    // The footnote under it describes the layers in effect, which are the host's own now.
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides the host's Rex configuration"));
    assert!(!layers.contains("this computer's Rex config"));
    // No saved host is on this user's own socket.
    rt.update(|s, _| {
        s.home.endpoint = "unix:///nonexistent/no-such-home.sock".into();
        s.sync_merged();
    });
    settle(&mut rt);
    assert!(switch(&rt).disabled);
    assert!(texts(&rt).iter().any(|t| t == Unavailable::NoHost.reason()));
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides the host's Rex configuration"));
}

// Run alone with REX_TEST_SNAP_DIR and --ignored; the app's real fonts are process-global.
// REX_M379_MINIMUM selects 640×480; REX_M379_STOPPED draws the switch with home not running.
#[test]
#[ignore = "real-font capture"]
fn home_shortcuts_draw() {
    use super::pane_verb_tests::{Camera, studio};
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let (mut rig, _) = layered();
    let stopped = std::env::var_os("REX_M379_STOPPED").is_some();
    if stopped {
        rig.ws.hosts[HOME].model.connected = false;
        rig.ws.sync_merged();
    }
    let size = if std::env::var_os("REX_M379_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let mut rt = studio(rig.ws, size, Env::new(true, 1.), true);
    rt.poll = Some(crate::app::poll);
    rt.update(|s, tx| s.perform(Intent::Settings, tx));
    settle(&mut rt);
    rt.update(|s, _| {
        s.settings_nav.search.text = "computer's Rex config".into();
        s.settings_search_changed();
    });
    settle(&mut rt);
    click(&mut rt, "settings-hit:0");
    settle(&mut rt);
    camera.snap(
        &mut rt,
        if stopped {
            "home-switch-stopped"
        } else {
            "home-switch"
        },
    );
    if !stopped {
        // The rows that say whose config a binding is from: the filter finds them by key.
        rt.update(|s, _| s.shortcut_filter = rune::TextEdit::new("ctrl+g"));
        settle(&mut rt);
        camera.snap(&mut rt, "home-origin-notes");
    }
}

#[test]
fn a_stopped_home_keeps_no_merge_for_a_host_that_changed_or_left() {
    let away = |ws: &mut Workspace| {
        let model = &mut ws.hosts[HOME].model;
        model.connected = false;
        model.merged.clear();
        ws.sync_merged();
    };
    let dropped = |home: &flume::Receiver<HostCommand>, host: u64| {
        let sent: Vec<_> = home.try_iter().collect();
        matches!(sent.as_slice(),
            [HostCommand::DropMergedKeymap { for_host }] if *for_host == host)
    };
    // The host is still here with the keymap its merge was made from: the worker keeps
    // the declaration and asks again by itself when this computer's server is back.
    let (mut rig, declaration) = layered();
    away(&mut rig.ws);
    assert!(rig.home.try_iter().next().is_none());
    // The host reconnects meanwhile: that declaration is about a keymap it no longer has.
    rig.ws.hosts[HOST].model.connection_epoch += 1;
    rig.ws.sync_merged();
    assert!(dropped(&rig.home, declaration.for_host));

    // The host is removed while this computer's server is away: its bindings must not be
    // sent again when the server comes back.
    let (mut rig, declaration) = layered();
    away(&mut rig.ws);
    rig.ws.settings.hosts.remove(HOST);
    drop(rig.ws.hosts.remove(HOST));
    rig.ws.active = 0;
    rig.ws.sync_merged();
    assert!(dropped(&rig.home, declaration.for_host));
    let home = home_reply(&rig.ws);
    answered(&mut rig.ws, 0, home);
    assert!(declared(&rig.home).is_empty());
}

#[test]
fn a_problem_on_the_hosts_layer_names_the_host_not_the_layer() {
    let mut rig = rig();
    let (mut host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    // The host's config binds an action this client names but cannot run.
    host.bindings.insert(
        0,
        from(
            Binding::new(["ctrl+n"], "pane.move_to_new_tab"),
            "init.lua:4",
        ),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    // As a wake of this computer's worker applies its result.
    let result = rig.ws.hosts[HOME]
        .model
        .merged
        .get_mut(&declaration.for_host);
    actions::diagnose_compatibility(&mut Arc::make_mut(result.unwrap()).resolved);
    let problems = rig.ws.keymap_problems();
    assert!(
        problems
            .iter()
            .any(|line| line.starts_with("devbox's Rex config: ")),
        "{problems:?}"
    );
    assert!(problems.iter().all(|line| !line.starts_with("host:")));
}

#[test]
fn a_pending_merge_holds_back_the_hosts_own_shortcut_problems() {
    // devbox's own reply warns that a shortcuts.json removal found nothing, because the
    // binding it removes is in this computer's config.
    let warned = |ws: &Workspace| {
        let mut reply = host_reply(ws);
        reply.diagnostics.push(rexrs::api::client::Diagnostic {
            severity: "warning".into(),
            source: Some("settings".into()),
            message: "nothing is bound to \"ctrl+a c\"".into(),
            action: None,
            key: Some("ctrl+a c".into()),
            mode: None,
        });
        reply
    };
    // A worker's wake for host `index`, with the model the test set up.
    let wake = |ws: &mut Workspace, index: usize| {
        let model = ws.hosts[index].model.clone();
        *ws.hosts[index].connection.model.lock().unwrap() = model;
        ws.sync_host(ws.hosts[index].id, &mut rune::Tx::default());
    };
    let toasts = |ws: &Workspace| {
        let notices = ws.notices.iter();
        notices
            .filter(|notice| notice.text.contains("shortcut problem"))
            .count()
    };
    // Without the layer the warning is the keymap's, and is announced as it always was.
    let mut off = rig();
    off.ws.settings.local_rex_config = false;
    let host = warned(&off.ws);
    answered(&mut off.ws, HOST, host);
    wake(&mut off.ws, HOST);
    assert_eq!(toasts(&off.ws), 1);

    // With it, the host answers before this computer's server has resolved the merge.
    let mut rig = rig();
    let (host, home) = (warned(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOME, home.clone());
    answered(&mut rig.ws, HOST, host);
    assert!(rig.ws.merge_pending(HOST));
    wake(&mut rig.ws, HOST);
    assert_eq!(
        toasts(&rig.ws),
        0,
        "the host's reply is about to be replaced"
    );
    // The merge lands clean: the removal found this computer's binding. Nothing to say.
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert!(!rig.ws.merge_pending(HOST));
    assert_eq!(toasts(&rig.ws), 0);
    // A merge that does report a problem is announced when it arrives, on a wake of this
    // computer's worker, under the host's name.
    let mut reply = merged(&declaration, &home, home_config());
    reply.diagnostics = warned(&rig.ws).diagnostics;
    resolved(&mut rig.ws, &declaration, reply);
    wake(&mut rig.ws, HOME);
    assert_eq!(toasts(&rig.ws), 1);
    assert!(rig.ws.notices.iter().any(|n| n.text.contains("on devbox")));
}

/// A Rex server for a real host worker. It answers `session.bootstrap` with no sessions and
/// every `client.keymap` as a server with this config would: `config` above the layers the
/// request names, without the defaults on the `unbound` keys.
struct Fake {
    endpoint: String,
    hash: Arc<std::sync::Mutex<String>>,
    /// Take keymap requests but answer none until this is cleared.
    hold: Arc<std::sync::atomic::AtomicBool>,
    events: tokio::sync::mpsc::UnboundedSender<Value>,
}

impl Fake {
    #[allow(clippy::result_large_err)] // tungstenite's callback fixes the error type.
    fn serve(config: Vec<Binding>, unbound: &'static [&'static str], modes: Vec<Mode>) -> Self {
        use futures_util::{SinkExt, StreamExt};
        use std::sync::atomic::Ordering;
        use tokio_tungstenite::tungstenite::{Message, handshake::server::Response};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let fake = Self {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            hash: Arc::new(std::sync::Mutex::new("h1".into())),
            hold: Default::default(),
            events,
        };
        let (hash, hold) = (fake.hash.clone(), fake.hold.clone());
        let answer = move |asked: &Value, hash: &str| {
            let mut reply = KeymapResponse {
                bindings: config.clone(),
                modes: modes.clone(),
                ..Default::default()
            };
            let layers = |name: &str| -> Vec<rexrs::api::client::KeymapDefault> {
                serde_json::from_value(asked[name].clone()).unwrap_or_default()
            };
            let (defaults, overrides) = (layers("defaults"), layers("overrides"));
            for layer in overrides.iter().rev().chain(defaults.iter().rev()) {
                for binding in layer.bindings.iter().rev() {
                    let default = layer.name == "linux";
                    if !(default && unbound.contains(&binding.keys.join(" ").as_str())) {
                        reply.bindings.push(from(binding.clone(), &layer.name));
                    }
                }
            }
            reply.config.hash = hash.into();
            reply.config.instance_id = "fake".into();
            reply
        };
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let mut ws =
                    tokio_tungstenite::accept_hdr_async(tcp, |_: &_, mut response: Response| {
                        let name = "rex.control.v1".parse().unwrap();
                        response
                            .headers_mut()
                            .insert("Sec-WebSocket-Protocol", name);
                        Ok(response)
                    })
                    .await
                    .unwrap();
                let text = |value: Value| Message::Text(value.to_string().into());
                let _hello = ws.next().await;
                let welcome = json!({"type": "welcome", "protocol": "rex.control.v1",
                    "api_revision": 21, "limits": {"max_message_bytes": 65536},
                    "client": {"id": "client:test", "reconnect_token": "test-token"}});
                ws.send(text(welcome)).await.unwrap();
                loop {
                    tokio::select! {
                        frame = ws.next() => {
                            let Some(Ok(Message::Text(frame))) = frame else {
                                return;
                            };
                            let request: Value = serde_json::from_str(&frame).unwrap();
                            let payload = match request["method"].as_str().unwrap_or_default() {
                                "session.bootstrap" => {
                                    json!(rexrs::api::session::BootstrapResponse {
                                        client_id: "client:test".into(),
                                        ..Default::default()
                                    })
                                }
                                "client.keymap" => {
                                    while hold.load(Ordering::SeqCst) {
                                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                                    }
                                    json!(answer(&request["payload"], &hash.lock().unwrap()))
                                }
                                _ => json!({}),
                            };
                            let reply = json!({"type": "response", "id": request["id"],
                                "seq": 10, "payload": payload});
                            if ws.send(text(reply)).await.is_err() {
                                return;
                            }
                        }
                        Some(event) = receiver.recv() => {
                            if ws.send(text(event)).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            });
        });
        fake
    }

    /// The server's config changes to one with `hash`; its new keymap is held back or not.
    fn reload(&self, hash: &str, hold: bool) {
        self.hold.store(hold, std::sync::atomic::Ordering::SeqCst);
        *self.hash.lock().unwrap() = hash.into();
        let changed = json!({"type": "keymap_changed", "payload": {"hash": hash}});
        let event = json!({"type": "event", "seq": 1, "payload": changed});
        self.events.send(event).unwrap();
    }

    fn release(&self) {
        self.hold.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Give host `index` a real worker connected to `fake`, with the keymap declared as
/// `spawn_host` declares it.
fn attach(ws: &mut Workspace, index: usize, fake: &Fake) {
    let connection = HostConnection::spawn(fake.endpoint.clone(), None, None, None, false, None);
    let declaration = Box::new(ws.keymap_declaration());
    connection
        .commands
        .send(HostCommand::Keymap(declaration))
        .unwrap();
    ws.hosts[index].connection = connection;
}

/// Wait for host `index`'s worker to publish what `done` looks for, then apply its model as
/// its wake does.
fn woken(
    ws: &mut Workspace,
    index: usize,
    what: &str,
    done: impl Fn(&rex_rune::connection::HostModel) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while !done(&ws.hosts[index].connection.model.lock().unwrap()) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ws.sync_host(ws.hosts[index].id, &mut rune::Tx::default());
}

fn hash_of(model: &rex_rune::connection::HostModel) -> Option<&str> {
    Some(model.keymap.as_ref()?.reply.config.hash.as_str())
}

/// Judged plan invariant 2, through the real worker: with the switch off, or with no host on
/// this user's own socket, a host that reloads its config keeps its old keymap until the new
/// one arrives, exactly as before this feature.
#[test]
fn off_or_without_a_home_host_a_reloading_host_keeps_its_keymap_until_the_new_one() {
    for no_home in [false, true] {
        let mut ws = workspace_hosts(2);
        if !no_home {
            ws.home.endpoint = ws.settings.hosts[HOME].endpoint.clone();
            ws.settings.local_rex_config = false;
        }
        // devbox's config binds Ctrl G to the sidebar and unbinds the default key for it.
        let fake = Fake::serve(
            vec![from(
                Binding::new(["ctrl+g"], "client.sidebar.toggle"),
                "init.lua:1",
            )],
            &["ctrl+shift+b"],
            Vec::new(),
        );
        attach(&mut ws, HOST, &fake);
        woken(&mut ws, HOST, "devbox's keymap", |m| {
            m.connected && m.keymap.is_some()
        });
        let revision = ws.hosts[HOST].model.keymap_revision;
        let mut rt = runtime(ws);
        settle(&mut rt);
        let toggles = |rt: &mut Runtime<Workspace>, default: bool| {
            let before = rt.state.sidebar.is_open();
            if default {
                ctrl_shift(rt, 'b');
            } else {
                ctrl(rt, Code::KeyG, 'g');
            }
            rt.frame(1. / 60.);
            rt.state.sidebar.is_open() != before
        };
        assert!(toggles(&mut rt, false), "the host's binding");
        assert!(!toggles(&mut rt, true), "the host's unbinding");

        // The host's config changes and its new keymap is slow to arrive.
        fake.reload("h2", true);
        rt.update(|s, _| woken(s, HOST, "the reload", |m| m.keymap_refreshing));
        let model = &rt.state.hosts[HOST].model;
        assert_eq!(hash_of(model), Some("h1"), "no_home: {no_home}");
        assert_eq!(model.keymap_revision, revision);
        assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
        assert!(toggles(&mut rt, false), "the old binding still applies");
        assert!(!toggles(&mut rt, true), "and so does the old unbinding");
        assert_eq!(
            rt.state
                .shortcut_detail("client.sidebar.toggle", &Value::Null),
            "Ctrl G"
        );

        fake.release();
        rt.update(|s, _| {
            woken(s, HOST, "the new keymap", |m| {
                !m.keymap_refreshing && hash_of(m) == Some("h2")
            })
        });
        assert!(toggles(&mut rt, false));
        assert!(!toggles(&mut rt, true));
    }
}

/// Round 1 finding A1, through the real worker: when this computer's config is reloaded,
/// the merged map and a mode entered under it end at the event, while the new keymap is
/// still on its way, and the host's own keys apply meanwhile.
#[test]
fn a_reload_of_this_computers_config_ends_the_merged_map_at_once() {
    let mut rig = rig();
    let fake = Fake::serve(
        home_config(),
        &[],
        vec![Mode {
            name: "resize".into(),
            exclusive: true,
            blocked: Vec::new(),
        }],
    );
    let host = host_reply(&rig.ws);
    answered(&mut rig.ws, HOST, host);
    attach(&mut rig.ws, HOME, &fake);
    woken(&mut rig.ws, HOME, "this computer's keymap", |m| {
        m.keymap.is_some()
    });
    woken(&mut rig.ws, HOME, "the merge", |m| !m.merged.is_empty());
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));

    fake.reload("h2", true);
    rt.update(|s, _| {
        woken(s, HOME, "the reload", |m| {
            m.keymap_refreshing && m.merged.is_empty()
        })
    });
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt), None, "the mode ended at the event");
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    // This computer's own sessions keep its old keymap until the new one arrives.
    assert_eq!(hash_of(&rt.state.hosts[HOME].model), Some("h1"));
    // devbox's own binding has the shared key again meanwhile.
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_eq!(requests(&rig.host)[0].0, "session.zoom_block");

    fake.release();
    rt.update(|s, _| {
        woken(s, HOME, "the new merge", |m| {
            !m.keymap_refreshing && !m.merged.is_empty()
        })
    });
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));
    assert_eq!(hash_of(&rt.state.hosts[HOME].model), Some("h2"));
}

/// No toast for a host's own shortcut problem while this computer's keymap is on its way:
/// just connected, or reloading over a merge that was clean and will be again.
#[test]
fn a_reloading_or_just_connected_home_holds_back_the_hosts_own_shortcut_problems() {
    let wake = |ws: &mut Workspace, index: usize| {
        let model = ws.hosts[index].model.clone();
        *ws.hosts[index].connection.model.lock().unwrap() = model;
        ws.sync_host(ws.hosts[index].id, &mut rune::Tx::default());
    };
    let toasts = |ws: &Workspace| {
        let notices = ws.notices.iter();
        notices
            .filter(|notice| notice.text.contains("shortcut problem"))
            .count()
    };
    let warning = rexrs::api::client::Diagnostic {
        severity: "warning".into(),
        source: Some("settings".into()),
        message: "nothing is bound to \"ctrl+a c\"".into(),
        action: None,
        key: Some("ctrl+a c".into()),
        mode: None,
    };
    let (mut rig, mut off) = (rig(), rig());
    let (mut host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    host.diagnostics.push(warning.clone());

    // This computer's server is connected and has not answered yet.
    rig.ws.hosts[HOME].model.connected = true;
    answered(&mut rig.ws, HOST, host);
    assert!(rig.ws.merge_pending(HOST));
    wake(&mut rig.ws, HOST);
    assert_eq!(toasts(&rig.ws), 0, "this computer's keymap is on its way");
    // It answers, and the merge comes back clean.
    answered(&mut rig.ws, HOME, home.clone());
    wake(&mut rig.ws, HOME);
    let declaration = declared(&rig.home).pop().expect("one merge");
    let clean = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, clean.clone());
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert_eq!(toasts(&rig.ws), 0);

    // This computer's config is reloaded: its worker drops the merge and marks the base.
    let reloading = |ws: &mut Workspace| {
        let model = &mut ws.hosts[HOME].model;
        model.keymap_refreshing = true;
        model.merged.clear();
    };
    let reloaded = |ws: &mut Workspace, reply: KeymapResponse| {
        ws.hosts[HOME].model.keymap_refreshing = false;
        answered(ws, HOME, home.clone());
        resolved(ws, &declaration, reply);
    };
    reloading(&mut rig.ws);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(rig.ws.merge_pending(HOST));
    assert_eq!(toasts(&rig.ws), 0, "no toast during the refresh");
    reloaded(&mut rig.ws, clean);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert!(!rig.ws.merge_pending(HOST));
    assert_eq!(toasts(&rig.ws), 0, "none after a clean merge returns");

    // Reloaded again, and this time the merge itself has a problem: said once.
    reloading(&mut rig.ws);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert_eq!(toasts(&rig.ws), 0);
    let mut problem = merged(&declaration, &home, home_config());
    problem.diagnostics.push(warning.clone());
    reloaded(&mut rig.ws, problem);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert_eq!(toasts(&rig.ws), 1);

    // With the switch off the host's own warning is the keymap's, and is not held back.
    off.ws.settings.local_rex_config = false;
    off.ws.hosts[HOME].model.connected = true;
    let mut host = host_reply(&off.ws);
    host.diagnostics.push(warning);
    answered(&mut off.ws, HOST, host);
    assert!(!off.ws.merge_pending(HOST));
    wake(&mut off.ws, HOST);
    assert_eq!(toasts(&off.ws), 1);
}

#[test]
fn commands_list_this_computers_actions_for_the_hosts_session_and_run_them_there() {
    let (mut rig, _) = layered();
    // devbox also defines an action of the same title: this computer's row is the one.
    {
        let snapshot = rig.ws.hosts[HOST].model.keymap.as_mut().unwrap();
        let snapshot = Arc::make_mut(snapshot);
        snapshot.reply.actions.push(lua("where"));
        snapshot.reply.actions.push(
            InspectResponseAction::new("needs_args")
                .kind("lua")
                .title("Needs args")
                .args(json!({"required": ["name"]})),
        );
    }
    let home = rig.ws.hosts[HOME].model.merged.values_mut().next().unwrap();
    Arc::make_mut(home).reply.actions.extend([
        InspectResponseAction::new("needs_args")
            .kind("lua")
            .title("Mine with args")
            .args(json!({"required": ["name"]})),
        InspectResponseAction::new("untitled").kind("lua"),
    ]);
    let ws = &mut rig.ws;
    let rows: Vec<_> = ws
        .commands()
        .into_iter()
        .filter(|c| {
            matches!(
                c.group,
                crate::app::commands::Group::Home | crate::app::commands::Group::Server
            )
        })
        .map(|c| (c.id.to_string(), c.group, c.entry.label.clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "server:ronly".to_owned(),
                crate::app::commands::Group::Server,
                "ronly".to_owned()
            ),
            (
                "local:where".to_owned(),
                crate::app::commands::Group::Home,
                "where".to_owned()
            ),
        ],
        "only actions that need no arguments, and one row per title"
    );
    ws.picker(false);
    let headings: Vec<String> = ws.entries().into_iter().map(|e| e.group).collect();
    assert!(
        headings.iter().any(|h| h == "This computer"),
        "{headings:?}"
    );
    let row = ws
        .commands()
        .into_iter()
        .find(|c| c.id == "local:where")
        .unwrap();
    ws.perform(row.entry.action, &mut rune::Tx::default());
    let sent = home_actions_sent(&rig.host);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        json!(sent[0].request),
        json!({"action": "where", "origin": "palette", "session_id": "s", "block_id": "block:b"})
    );
    assert!(rig.home.try_iter().next().is_none());

    // With the switch off the group is gone, and so is the action for devbox's sessions.
    rig.ws.set_local_rex_config(false);
    assert!(
        rig.ws
            .commands()
            .iter()
            .all(|c| c.group != crate::app::commands::Group::Home)
    );
    rig.ws.run_home_action("where".into(), None, "palette");
    assert!(home_actions_sent(&rig.host).is_empty());
}

#[test]
fn a_hosts_request_can_never_start_this_computers_action() {
    let (mut rig, _) = layered();
    // While a host's request runs client actions, nothing of this computer's is started.
    let host = rig.ws.hosts[HOST].id;
    rig.ws.remote_dispatch = Some(host);
    rig.ws.run_home_action("where".into(), None, "key");
    rig.ws.remote_dispatch = None;
    assert!(home_actions_sent(&rig.host).is_empty());
    // No client action names one: what a host may run is the registered actions.
    assert!(actions::find("where").is_none());
    for spec in actions::SPECS {
        assert!(spec.name.contains('.'), "{}", spec.name);
    }
    // A name this computer no longer defines is not sent either.
    rig.ws.run_home_action("gone".into(), None, "key");
    assert!(home_actions_sent(&rig.host).is_empty());
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn what_this_computers_action_returns_runs_on_the_hosts_session_under_the_usual_guards() {
    let (mut rig, _) = layered();
    let queued = |name: &str, session: &str| rex_rune::connection::actions::Queued {
        generation: rig.ws.keymap_generation,
        session: Some(session.into()),
        block: Some("block:b".into()),
        action: rexrs::api::client::ClientAction {
            action: name.into(),
            args: None,
        },
    };
    // devbox's worker files them under devbox, with devbox's session.
    let mut shared = rig.ws.hosts[HOST].model.clone();
    shared.client_actions = vec![
        queued("client.sidebar.toggle", "s"),
        queued(crate::app::ports::ACTION, "s"),
    ];
    let other = queued("client.sidebar.toggle", "another session");
    *rig.ws.hosts[HOST].connection.model.lock().unwrap() = shared;
    let open = rig.ws.sidebar.is_open();
    rig.ws.sync(HOST, &mut rune::Tx::default());
    assert_ne!(rig.ws.sidebar.is_open(), open, "it ran on devbox's session");
    assert!(
        rig.ws.notices.iter().any(|n| n
            .text
            .contains("only the person at this computer can show listening ports")),
        "a person-only action is skipped"
    );
    // One for a session no longer on screen is skipped.
    let open = rig.ws.sidebar.is_open();
    rig.ws.hosts[HOST]
        .connection
        .model
        .lock()
        .unwrap()
        .client_actions
        .push(other);
    rig.ws.sync(HOST, &mut rune::Tx::default());
    assert_eq!(rig.ws.sidebar.is_open(), open);
}

/// Layered keymaps where devbox and this computer both define `shared`, under different
/// titles, each bound to its own key.
fn both_define_shared() -> Rig {
    both_define(true)
}

/// [`both_define_shared`], with this computer's `shared` bound to Ctrl E or to no key.
fn both_define(home_key: bool) -> Rig {
    let mut rig = rig();
    let shared = |title: &str| {
        InspectResponseAction::new("shared")
            .kind("lua")
            .title(title)
    };
    let host = reply(
        &rig.ws,
        "devbox",
        vec![from(Binding::new(["ctrl+j"], "shared"), "keys.lua:1")],
        vec![shared("Shared on devbox")],
        Vec::new(),
    );
    let mine: Vec<_> = (home_key.then(|| from(Binding::new(["ctrl+e"], "shared"), "init.lua:1")))
        .into_iter()
        .collect();
    let home = reply(
        &rig.ws,
        "laptop",
        mine.clone(),
        vec![
            shared("Shared here"),
            InspectResponseAction::new("home_only")
                .kind("lua")
                .title("Home only"),
        ],
        Vec::new(),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, mine);
    resolved(&mut rig.ws, &declaration, reply);
    rig
}

#[test]
fn each_commands_row_hints_the_key_that_runs_its_own_servers_action() {
    let rig = both_define_shared();
    let commands = rig.ws.commands();
    let detail = |id: &str| {
        let row = commands.iter().find(|c| c.id == id).expect(id);
        (row.entry.label.clone(), row.entry.detail.clone())
    };
    assert_eq!(
        detail("local:shared"),
        ("Shared here".to_owned(), "Ctrl E".to_owned())
    );
    assert_eq!(
        detail("server:shared"),
        ("Shared on devbox".to_owned(), "Ctrl J".to_owned())
    );
}

#[test]
fn settings_can_record_and_change_this_computers_actions() {
    let mut rig = both_define_shared();
    for snapshot in [true, false] {
        if !snapshot {
            // devbox has not answered: this computer's own map is in effect, and its
            // actions can still be recorded.
            rig.ws.hosts[HOST].model.keymap = None;
            rig.ws.sync_merged();
            assert!(matches!(rig.ws.keymap_for(HOST).layer, Layer::Home { .. }));
        }
        let rows = rig.ws.shortcut_rows();
        let row = |action: &str| {
            let found: Vec<_> = rows.iter().filter(|row| row.action == action).collect();
            assert_eq!(found.len(), 1, "one row for {action}");
            found[0]
        };
        let unbound = row("home_only");
        assert_eq!(unbound.title, "Home only");
        assert!(unbound.recordable, "snapshot {snapshot}");
        // A name both define is this computer's here: its title, and its key recordable.
        let shared = row("shared");
        assert_eq!(shared.title, "Shared here");
        assert!(shared.recordable, "snapshot {snapshot}");
    }
    // Ctrl Enter on a This computer row in Commands opens that row's recorder.
    rig.ws.picker(false);
    let entries = rig.ws.entries();
    let at = entries
        .iter()
        .position(|e| e.id.as_deref() == Some("local:home_only"))
        .expect("the row in Commands");
    rig.ws.panel.as_mut().unwrap().selected = at;
    rig.ws.edit_selected_shortcut(&mut rune::Tx::default());
    let want = rig
        .ws
        .shortcut_rows()
        .into_iter()
        .find(|row| row.action == "home_only")
        .unwrap()
        .id();
    assert_eq!(rig.ws.recorder.as_ref().map(|r| r.row.clone()), Some(want));
}

#[test]
fn this_computers_rows_need_a_connected_host_and_a_pane() {
    let (mut rig, _) = layered();
    let row = |ws: &Workspace| {
        ws.commands()
            .into_iter()
            .find(|c| c.id == "local:where")
            .map(|c| (c.entry.enabled, c.entry.detail))
            .unwrap()
    };
    assert_eq!(row(&rig.ws), (true, "Ctrl E".to_owned()));
    // An empty session has no pane: with `server` set Rex fills none in.
    for view in rig.ws.hosts[HOST].model.views.values_mut() {
        for window in &mut view.windows {
            window.focused_block_id = None;
        }
    }
    assert_eq!(row(&rig.ws), (false, "Needs a pane on screen".to_owned()));
    rig.ws.run_home_action("where".into(), None, "key");
    assert!(home_actions_sent(&rig.host).is_empty());
    assert!(
        rig.ws
            .notices
            .iter()
            .any(|n| n.text == "This computer's action needs a pane on screen.")
    );
    // A host that is not connected: the row says so, as the key does nothing.
    rig.ws.hosts[HOST].model.connected = false;
    assert_eq!(row(&rig.ws), (false, "Host not connected".to_owned()));
    rig.ws.run_home_action("where".into(), None, "palette");
    assert!(home_actions_sent(&rig.host).is_empty());
}

/// The keymap in effect for devbox's session before anything is recorded, kept because a
/// save asks the servers again and the fixture has no servers to answer.
struct Base {
    bindings: Vec<Binding>,
    host: Vec<InspectResponseAction>,
    home: Vec<InspectResponseAction>,
}

fn base(ws: &Workspace) -> Base {
    let effective = ws.keymap_for(HOST);
    Base {
        bindings: (effective.resolved.bindings.iter())
            .map(|row| row.binding.clone())
            .collect(),
        host: effective.scope.host.to_vec(),
        home: effective.scope.home.unwrap_or_default().to_vec(),
    }
}

/// Which server's action `key` runs for devbox's session once the servers resolve what
/// was recorded: the recorded layer above `base`.
fn runs_after(ws: &Workspace, base: &Base, key: &str) -> &'static str {
    let layer = ws.settings.recorded_shortcuts.layer();
    let scope = Scope {
        host: &base.host,
        home: Some(&base.home),
    };
    let removed = |b: &Binding| {
        layer.removals.iter().any(|r| {
            r.keys == b.keys && r.mode == b.mode && r.action.as_ref().is_none_or(|a| *a == b.action)
        })
    };
    let recorded = (layer.bindings.iter()).map(|b| from(b.clone(), rex_rune::keymap::RECORDED));
    let below = base.bindings.iter().filter(|b| !removed(b)).cloned();
    let winner = recorded
        .chain(below)
        .find(|b| b.keys == [key] && b.mode.is_none());
    match winner.map(|b| actions::classify_in(&b, scope)) {
        Some(Kind::Home { .. }) => "this computer",
        Some(Kind::Server { .. }) => "devbox",
        Some(Kind::Local(_)) => "client",
        _ => "nothing",
    }
}

/// Type `key` into the open recorder: what it says, then save.
fn type_and_save(ws: &mut Workspace, key: &str) -> String {
    let recorder = ws.recorder.as_mut().expect("a recorder");
    recorder.chords = rex_rune::keymap::parse_keys(&[key.to_owned()]).unwrap();
    let recorder = ws.recorder.clone().unwrap();
    let (words, _) = recorder.status(&recorder.verdict(&ws.shortcut_rows()));
    ws.save_recording(&mut rune::Tx::default());
    words
}

#[test]
fn a_recorded_key_always_changes_the_action_the_person_chose() {
    let mut rig = both_define_shared();
    let before = base(&rig.ws);
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+e"), "this computer");
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "devbox");
    let replaced = |ws: &Workspace| {
        ws.recorder
            .as_ref()
            .map(|r| r.replacing().map(|b| b.keys.clone()))
    };
    let ctrl_enter = |ws: &mut Workspace, id: &str| {
        ws.recorder = None;
        ws.panel = None;
        ws.picker(false);
        let at = ws
            .entries()
            .iter()
            .position(|e| e.id.as_deref() == Some(id))
            .expect(id);
        ws.panel.as_mut().unwrap().selected = at;
        ws.edit_selected_shortcut(&mut rune::Tx::default());
    };
    // The host's row: a key recorded for `shared` would run this computer's action, so
    // nothing is recorded and the person is told why.
    ctrl_enter(&mut rig.ws, "server:shared");
    assert!(rig.ws.recorder.is_none());
    assert!(rig.ws.notices.iter().any(|n| n.text
        == "Not recorded: a key for Shared on devbox would run this computer's action of the same name. Bind it in devbox's own Rex config, or rename one of the two."));
    assert!(rig.ws.settings.recorded_shortcuts.is_empty());

    // In Settings, devbox's Ctrl J on this computer's row is refused, naming its owner.
    let row = rig
        .ws
        .shortcut_rows()
        .into_iter()
        .find(|row| row.action == "shared")
        .unwrap();
    let keys: Vec<_> = row.shown().map(|held| held.binding.keys.clone()).collect();
    let at = |key: &str| keys.iter().position(|k| k[0] == key).expect(key);
    let mut tx = rune::Tx::default();
    rig.ws
        .record_shortcut(&row.id(), Some(at("ctrl+j")), &mut tx);
    assert!(rig.ws.recorder.is_none());
    assert!(
        rig.ws
            .notices
            .iter()
            .any(|n| n.text == "Ctrl J runs devbox's action. Change it in devbox's own Rex config.")
    );
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "devbox");
    assert!(rig.ws.settings.recorded_shortcuts.is_empty());

    // This computer's row replaces its own Ctrl E. Recording devbox's Ctrl J over it is
    // not "already its shortcut": it says whose key it is, and saving makes it this
    // computer's.
    ctrl_enter(&mut rig.ws, "local:shared");
    assert_eq!(replaced(&rig.ws), Some(Some(vec!["ctrl+e".to_owned()])));
    assert_eq!(
        type_and_save(&mut rig.ws, "ctrl+j"),
        "Ctrl J runs devbox's action of the same name. Saving makes it run this computer's."
    );
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "this computer");
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+e"), "nothing");

    // The same when this computer's action has no key of its own: Commands opens its
    // recorder over nothing, never over devbox's Ctrl J.
    let mut rig = both_define(false);
    let before = base(&rig.ws);
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "devbox");
    ctrl_enter(&mut rig.ws, "local:shared");
    assert_eq!(replaced(&rig.ws), Some(None));
    assert_eq!(
        type_and_save(&mut rig.ws, "ctrl+j"),
        "Ctrl J runs devbox's action of the same name. Saving makes it run this computer's."
    );
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "this computer");

    // Settings' own key on this computer's row is replaced as before.
    let mut rig = both_define_shared();
    let before = base(&rig.ws);
    rig.ws
        .record_shortcut(&row.id(), Some(at("ctrl+e")), &mut tx);
    assert_eq!(replaced(&rig.ws), Some(Some(vec!["ctrl+e".to_owned()])));
    assert_eq!(
        type_and_save(&mut rig.ws, "ctrl+alt+e"),
        "Enter saves · Esc cancels · Another key makes a sequence."
    );
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+alt+e"), "this computer");
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+e"), "nothing");
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+j"), "devbox");

    // A host action with no namesake here records as before.
    let (mut rig, _) = layered();
    let before = base(&rig.ws);
    ctrl_enter(&mut rig.ws, "server:ronly");
    assert_eq!(replaced(&rig.ws), Some(Some(vec!["ctrl+j".to_owned()])));
    type_and_save(&mut rig.ws, "ctrl+alt+j");
    assert_eq!(runs_after(&rig.ws, &before, "ctrl+alt+j"), "devbox");
}

/// What a worker was asked to reload, by connection epoch.
fn reloads(worker: &flume::Receiver<HostCommand>) -> Vec<u64> {
    worker
        .try_iter()
        .filter_map(|command| match command {
            HostCommand::ReloadConfig { epoch } => Some(epoch),
            _ => None,
        })
        .collect()
}

fn config_rows(ws: &Workspace) -> Vec<(String, String, bool)> {
    ws.commands()
        .into_iter()
        .filter(|row| row.id.starts_with("app.config"))
        .map(|row| (row.id.into_owned(), row.entry.label, row.entry.enabled))
        .collect()
}

fn row_action(ws: &Workspace, id: &str) -> Intent {
    (ws.commands().into_iter())
        .find(|row| row.id == id)
        .expect(id)
        .entry
        .action
}

fn texts(ws: &Workspace) -> Vec<String> {
    ws.notices.iter().map(|n| n.text.clone()).collect()
}

/// Both servers' config paths, as each reported with its keymap.
fn with_paths(rig: &mut Rig) {
    for (index, path) in [
        (HOST, "/srv/devbox/rex/init.lua"),
        (HOME, "/home/me/rex/init.lua"),
    ] {
        let keymap = rig.ws.hosts[index].model.keymap.as_mut().unwrap();
        Arc::make_mut(keymap).reply.config.path = path.into();
    }
}

fn clip(clipboard: &rune::clipboard::MemoryClipboard) -> Option<String> {
    clipboard.text().as_deref().map(String::to_owned)
}

/// #379 PR 3: while this computer's config is layered over devbox, Commands offers Reload
/// and Copy for both servers, each row and notice says whose, and each reaches only its own
/// server's worker, once.
#[test]
fn reload_and_copy_for_both_servers_name_their_owner_and_reach_only_that_server() {
    let (mut rig, _) = layered();
    with_paths(&mut rig);
    assert_eq!(
        config_rows(&rig.ws),
        [
            (
                "app.config_reload".into(),
                "Reload devbox's Rex config".into(),
                true
            ),
            (
                "app.config_path".into(),
                "Copy devbox's config file path".into(),
                true
            ),
            (
                "app.config_reload_home".into(),
                "Reload this computer's Rex config".into(),
                true
            ),
            (
                "app.config_path_home".into(),
                "Copy this computer's config file path".into(),
                true
            ),
        ]
    );
    let mut rt = runtime(rig.ws);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);

    // This computer's: its worker alone, on its connection, once.
    let action = row_action(&rt.state, "app.config_reload_home");
    rt.update(|s, tx| s.perform(action, tx));
    assert_eq!(reloads(&rig.home), [5]);
    assert_eq!(reloads(&rig.host), [0u64; 0], "devbox is asked nothing");
    // devbox's: its worker alone.
    let action = row_action(&rt.state, "app.config_reload");
    rt.update(|s, tx| s.perform(action, tx));
    assert_eq!(reloads(&rig.host), [3]);
    assert_eq!(reloads(&rig.home), [0u64; 0]);

    // Copy takes only the path each server reported, and says whose it is.
    let action = row_action(&rt.state, "app.config_path_home");
    rt.update(|s, tx| s.perform(action, tx));
    assert_eq!(clip(&clipboard).as_deref(), Some("/home/me/rex/init.lua"));
    let action = row_action(&rt.state, "app.config_path");
    rt.update(|s, tx| s.perform(action, tx));
    assert_eq!(
        clip(&clipboard).as_deref(),
        Some("/srv/devbox/rex/init.lua")
    );
    assert_eq!(
        texts(&rt.state),
        [
            "Copied this computer's config file path.",
            "Copied devbox's config file path."
        ]
    );
    assert!(rig.host.try_iter().next().is_none() && rig.home.try_iter().next().is_none());

    // Each outcome is said of the server it came from.
    let clean = ConfigReload::Reloaded {
        errors: Vec::new(),
        warnings: Vec::new(),
        count: 0,
    };
    rt.update(|s, _| {
        s.notices.clear();
        s.config_reload_ended(HOME, clean.clone());
        s.config_reload_ended(HOST, ConfigReload::Refused("forbidden over HTTPS".into()));
        s.config_reload_ended(HOME, ConfigReload::NotSent);
    });
    assert_eq!(
        texts(&rt.state),
        [
            "Reloaded this computer's Rex config.",
            "Could not reload devbox's Rex config: forbidden over HTTPS",
            "Did not reload this computer's Rex config: its connection changed first. Nothing was retried.",
        ]
    );
    rt.update(|s, _| {
        s.notices.clear();
        s.config_reload_ended(HOST, ConfigReload::Lost);
    });
    assert_eq!(
        texts(&rt.state),
        [
            "Could not confirm the reload of devbox's Rex config: the connection dropped before Rex answered. Nothing was retried."
        ]
    );
}

/// Rex answers a config with mistakes with success and what it found: the notice names
/// whose config it is and the first problem, and never says it reloaded cleanly.
#[test]
fn a_reload_with_problems_is_said_of_its_server_with_the_first_problem() {
    let (mut rig, _) = layered();
    let ended = |ws: &mut Workspace, index, errors: &[&str], warnings: &[&str], count| {
        ws.notices.clear();
        ws.config_reload_ended(
            index,
            ConfigReload::Reloaded {
                errors: errors.iter().map(|e| (*e).to_owned()).collect(),
                warnings: warnings.iter().map(|w| (*w).to_owned()).collect(),
                count,
            },
        );
        let notice = ws.notices.last().expect("a notice");
        let tone = match notice.tone {
            crate::app::workspace::NoticeTone::Error => "error",
            crate::app::workspace::NoticeTone::Warning => "warning",
            _ => "other",
        };
        (notice.text.clone(), tone)
    };
    assert_eq!(
        ended(&mut rig.ws, HOST, &["init.lua:3: unexpected symbol"], &["init.lua:9: unused mode"], 2),
        (
            "devbox's Rex config has errors (init.lua:3: unexpected symbol, and 1 more). Rex skipped what they affect; if the file did not load, the previous config is still in use.".into(),
            "error"
        )
    );
    assert_eq!(
        ended(&mut rig.ws, HOME, &["init.lua:1: '=' expected"], &[], 1).0,
        "This computer's Rex config has errors (init.lua:1: '=' expected). Rex skipped what they affect; if the file did not load, the previous config is still in use."
    );
    assert_eq!(
        ended(&mut rig.ws, HOME, &[], &["init.lua:9: unused mode"], 5),
        (
            "Reloaded this computer's Rex config with warnings (init.lua:9: unused mode, and 4 more).".into(),
            "warning"
        )
    );
}

/// Round 1 finding 1: Commands is open on devbox while a move from this computer to devbox
/// is pending; the person highlights devbox's Reload or Copy, the move fails and this
/// computer is on screen again. Enter, or the row's own press, is refused: it never runs
/// on this computer's server instead.
#[test]
fn a_failed_move_never_turns_devboxs_reload_or_copy_into_this_computers() {
    for id in ["app.config_reload", "app.config_path"] {
        let (mut rig, _) = layered();
        with_paths(&mut rig);
        let (sessions, views) = (
            rig.ws.hosts[HOST].model.sessions.clone(),
            rig.ws.hosts[HOST].model.views.clone(),
        );
        let home = &mut rig.ws.hosts[HOME].model;
        (home.sessions, home.views, home.selected) = (sessions, views, Some("s".into()));
        // Visited devbox, then this computer; Back goes to devbox and waits for it.
        rig.ws.observe_navigation();
        rig.ws.active = HOME;
        rig.ws.observe_navigation();
        let mut rt = runtime(rig.ws);
        let clipboard = rune::clipboard::memory();
        clipboard.set_text("unchanged");
        rt.use_clipboard(&clipboard);
        rt.update(|s, tx| s.navigate_history(-1, tx));
        assert_eq!(rt.state.active, HOST);
        assert!(rt.state.navigation.pending.is_some());
        rt.update(|s, _| {
            s.picker(false);
            let at = (s.entries().iter())
                .position(|e| {
                    e.id.as_deref()
                        .is_some_and(|row| row.starts_with(&format!("{id}@")))
                })
                .expect(id);
            s.select_row(at);
        });
        let label = rt.state.entries()[rt.state.panel.as_ref().unwrap().selected]
            .label
            .clone();
        assert!(label.contains("devbox's"), "{label}");
        let pressed = row_action(&rt.state, id);
        // The move fails: this computer is on screen again, with Commands still open.
        rt.update(|s, _| {
            let pending = s.navigation.pending.as_ref().unwrap().id;
            s.hosts[HOST].model.navigation_result = Some((pending, false));
            s.observe_navigation();
        });
        assert_eq!(rt.state.active, HOME);
        assert!(rt.state.panel.is_some());
        rt.update(|s, _| s.notices.clear());
        rt.update(|s, tx| s.submit(tx));
        assert_eq!(
            texts(&rt.state),
            ["That row is no longer in the list. Nothing was changed."]
        );
        // The row as it was drawn, pressed now: refused too, by the server it names.
        rt.update(|s, tx| s.perform(pressed, tx));
        let verb = if id.ends_with("reload") {
            "Did not reload devbox's Rex config"
        } else {
            "Did not copy devbox's config file path"
        };
        assert_eq!(
            texts(&rt.state)[1],
            format!(
                "{verb}: the host on screen or its connection changed after Commands listed it. Nothing was sent."
            )
        );
        assert_eq!(reloads(&rig.home), [0u64; 0], "{id}");
        assert_eq!(reloads(&rig.host), [0u64; 0], "{id}");
        assert_eq!(clip(&clipboard).as_deref(), Some("unchanged"), "{id}");
    }
}

/// Round 1 finding 4: keys bound to Reload and Copy in this computer's config, pressed in
/// devbox's session, act on devbox, the session's host.
#[test]
fn keys_from_this_computers_config_reload_and_copy_the_sessions_host() {
    let mut rig = rig();
    let mut config = home_config();
    config.push(from(
        Binding::new(["ctrl+k"], "client.config.reload"),
        "init.lua:10",
    ));
    config.push(from(
        Binding::new(["ctrl+u"], "client.config.copy_path"),
        "init.lua:11",
    ));
    let home = reply(
        &rig.ws,
        "laptop",
        config.clone(),
        vec![lua("where")],
        Vec::new(),
    );
    let host = host_reply(&rig.ws);
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    resolved(
        &mut rig.ws,
        &declaration,
        merged(&declaration, &home, config),
    );
    with_paths(&mut rig);
    let mut rt = runtime(rig.ws);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyK, 'k');
    rt.frame(1. / 60.);
    assert_eq!(reloads(&rig.host), [3]);
    assert_eq!(reloads(&rig.home), [0u64; 0]);
    ctrl(&mut rt, Code::KeyU, 'u');
    rt.frame(1. / 60.);
    assert_eq!(
        clip(&clipboard).as_deref(),
        Some("/srv/devbox/rex/init.lua")
    );
    assert_eq!(texts(&rt.state), ["Copied devbox's config file path."]);
    assert!(
        sent_keys(&rig.pty).is_empty(),
        "neither key reached the terminal"
    );
}

/// Ctrl Enter on this computer's rows records nothing: no key runs them.
#[test]
fn ctrl_enter_on_this_computers_reload_and_copy_records_nothing() {
    let (mut rig, _) = layered();
    for (id, label) in [
        (
            "app.config_reload_home",
            "Reload this computer's Rex config",
        ),
        (
            "app.config_path_home",
            "Copy this computer's config file path",
        ),
    ] {
        rig.ws.recorder = None;
        rig.ws.panel = None;
        rig.ws.notices.clear();
        rig.ws.picker(false);
        let at = (rig.ws.entries().iter())
            .position(|e| {
                e.id.as_deref()
                    .is_some_and(|row| row.starts_with(&format!("{id}@")))
            })
            .expect(id);
        rig.ws.panel.as_mut().unwrap().selected = at;
        rig.ws.edit_selected_shortcut(&mut rune::Tx::default());
        assert!(rig.ws.recorder.is_none(), "{id}");
        assert_eq!(
            texts(&rig.ws),
            [format!("{label} has no action a shortcut could run.")]
        );
    }
    // devbox's rows open the recorder of the action they run.
    rig.ws.panel = None;
    rig.ws.picker(false);
    let at = (rig.ws.entries().iter())
        .position(|e| {
            e.id.as_deref()
                .is_some_and(|row| row.starts_with("app.config_reload@"))
        })
        .unwrap();
    rig.ws.panel.as_mut().unwrap().selected = at;
    rig.ws.edit_selected_shortcut(&mut rune::Tx::default());
    assert!(rig.ws.recorder.is_some());
    assert!(
        rig.home
            .try_iter()
            .all(|c| !matches!(c, HostCommand::ReloadConfig { .. }))
    );
}

/// A key bound to Reload config always reloads the session's host; this computer's server
/// is reloaded only from its own row.
#[test]
fn a_reload_key_reloads_the_sessions_host_only() {
    let (mut rig, _) = layered();
    actions::run(
        &mut rig.ws,
        "client.config.reload",
        &Value::Null,
        &mut rune::Tx::default(),
    );
    assert_eq!(reloads(&rig.host), [3]);
    assert_eq!(reloads(&rig.home), [0u64; 0]);
}

/// Off, or with this computer on screen, there is one Reload and one Copy, named for the
/// server they act on.
#[test]
fn off_or_on_this_computer_there_is_one_reload_and_copy_named_for_its_server() {
    let (mut rig, _) = layered();
    rig.ws.set_local_rex_config(false);
    assert_eq!(
        config_rows(&rig.ws),
        [
            (
                "app.config_reload".into(),
                "Reload devbox's Rex config".into(),
                true
            ),
            (
                "app.config_path".into(),
                "Copy devbox's config file path".into(),
                true
            ),
        ]
    );
    let action = row_action(&rig.ws, "app.config_reload");
    rig.ws.perform(action, &mut rune::Tx::default());
    assert_eq!(reloads(&rig.host), [3]);
    assert_eq!(reloads(&rig.home), [0u64; 0]);

    // This computer on screen: its rows are the host's own, said as this computer's.
    rig.ws.set_local_rex_config(true);
    rig.ws.active = HOME;
    assert_eq!(
        config_rows(&rig.ws),
        [
            (
                "app.config_reload".into(),
                "Reload this computer's Rex config".into(),
                true
            ),
            (
                "app.config_path".into(),
                "Copy this computer's config file path".into(),
                true
            ),
        ]
    );
    actions::run(
        &mut rig.ws,
        "client.config.reload",
        &Value::Null,
        &mut rune::Tx::default(),
    );
    assert_eq!(reloads(&rig.home), [5]);
    assert_eq!(reloads(&rig.host), [0u64; 0]);
}

/// Round 1 finding 7: a host on the same machine and account as this computer's server
/// reads the same files, so it gets no second Reload or Copy and no second file.
#[test]
fn a_host_on_this_computers_machine_gets_no_second_reload_or_file() {
    let (mut rig, _) = layered();
    with_paths(&mut rig);
    for index in [HOST, HOME] {
        rig.ws.hosts[index].model.server_info.process =
            rex_rune::connection::server_info::Answer::Reported(
                rex_rune::connection::server_info::Process {
                    host_id: Some("host:1".into()),
                    ..Default::default()
                },
            );
    }
    rig.ws.sync_merged();
    let ids: Vec<_> = config_rows(&rig.ws).into_iter().map(|row| row.0).collect();
    assert_eq!(ids, ["app.config_reload", "app.config_path"]);
    rig.ws.perform(Intent::Settings, &mut rune::Tx::default());
    rig.ws.open_section(SettingsSection::Shortcuts);
    let mut rt = runtime_at(rig.ws, (1200., 900.));
    settle(&mut rt);
    assert!(has(&rt, "server-shortcuts-path"));
    assert!(!has(&rt, "home-shortcuts-path"));
}

/// Round 1 finding 5: a host named like this computer is quoted wherever Reload and Copy
/// name it, so its rows, notices and file never read as this computer's.
#[test]
fn a_host_named_this_computer_is_quoted_and_never_reads_as_this_computers() {
    let (mut rig, _) = layered();
    with_paths(&mut rig);
    rig.ws.settings.hosts[HOST].label = "This computer".into();
    let labels: Vec<_> = config_rows(&rig.ws).into_iter().map(|row| row.1).collect();
    assert_eq!(
        labels,
        [
            "Reload “This computer”'s Rex config",
            "Copy “This computer”'s config file path",
            "Reload this computer's Rex config",
            "Copy this computer's config file path",
        ]
    );
    rig.ws.config_reload_ended(HOST, ConfigReload::NotSent);
    assert!(texts(&rig.ws)[0].starts_with("Did not reload “This computer”'s Rex config"));
    rig.ws.perform(Intent::Settings, &mut rune::Tx::default());
    rig.ws.open_section(SettingsSection::Shortcuts);
    let mut rt = runtime_at(rig.ws, (1200., 900.));
    settle(&mut rt);
    let words: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for label in ["“This computer”'s Rex config", "This computer's Rex config"] {
        assert!(words.iter().any(|w| w == label), "{label}: {words:?}");
    }
}

/// This computer's server not running: its rows stay, disabled with the reason, and running
/// one anyway sends nothing and says so. Nothing is started.
#[test]
fn this_computers_rows_refuse_while_its_server_is_not_running() {
    let (mut rig, _) = layered();
    rig.ws.hosts[HOME].model.connected = false;
    rig.ws.sync_merged();
    let rows = rig.ws.commands();
    let blocked = |id: &str| {
        let row = rows.iter().find(|row| row.id == id).expect(id);
        (row.entry.enabled, row.entry.detail.clone())
    };
    for id in ["app.config_reload_home", "app.config_path_home"] {
        assert_eq!(
            blocked(id),
            (false, "This computer's Rex server is not running".into())
        );
    }
    let mut tx = rune::Tx::default();
    for id in ["app.config_reload_home", "app.config_path_home"] {
        let action = row_action(&rig.ws, id);
        rig.ws.perform(action, &mut tx);
    }
    assert_eq!(
        texts(&rig.ws),
        [
            "Did not reload this computer's Rex config: its server is not connected.",
            "Not copied: the path of this computer's Rex config is known once its keymap arrives.",
        ]
    );
    assert!(rig.home.try_iter().next().is_none(), "nothing reached it");
    assert!(reloads(&rig.host).is_empty());

    // Connected with no keymap yet: Reload is offered, Copy waits for the path.
    rig.ws.hosts[HOME].model.connected = true;
    rig.ws.hosts[HOME].model.keymap = None;
    let rows = rig.ws.commands();
    let row = |id: &str| rows.iter().find(|row| row.id == id).expect(id);
    assert!(row("app.config_reload_home").entry.enabled);
    assert_eq!(
        row("app.config_path_home").entry.detail,
        "Its keymap has not arrived"
    );
}

/// The worker's outcomes are taken from its model, every one in order, once, and said of
/// that server, even while another host is on screen.
#[test]
fn reload_outcomes_from_this_computers_worker_are_said_once_with_another_host_on_screen() {
    let mut rig = rig();
    rig.ws.hosts[HOME]
        .connection
        .model
        .lock()
        .unwrap()
        .config_reloads = vec![
        ConfigReload::Lost,
        ConfigReload::Refused("config_error: init.lua:3".into()),
    ];
    rig.ws.sync(HOME, &mut rune::Tx::default());
    rig.ws.sync(HOME, &mut rune::Tx::default());
    assert_eq!(
        texts(&rig.ws),
        [
            "Could not confirm the reload of this computer's Rex config: the connection dropped before Rex answered. Nothing was retried.",
            "Could not reload this computer's Rex config: config_error: init.lua:3",
        ]
    );
    assert_eq!(rig.ws.active, HOST);
    assert!(
        (rig.ws.hosts[HOME].connection.model.lock().unwrap())
            .config_reloads
            .is_empty()
    );
}

/// Settings, Shortcuts, Files: each server's config file under its owner's name.
#[test]
fn the_files_section_names_each_servers_config() {
    let (mut rig, _) = layered();
    with_paths(&mut rig);
    rig.ws.perform(Intent::Settings, &mut rune::Tx::default());
    rig.ws.open_section(SettingsSection::Shortcuts);
    let mut rt = runtime_at(rig.ws, (1200., 900.));
    settle(&mut rt);
    let words: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for label in ["devbox's Rex config", "This computer's Rex config"] {
        assert!(words.iter().any(|w| w == label), "{label}: {words:?}");
    }
    assert_eq!(
        element_text(&rt, "server-shortcuts-path").join(""),
        "/srv/devbox/rex/init.lua"
    );
    assert_eq!(
        element_text(&rt, "home-shortcuts-path").join(""),
        "/home/me/rex/init.lua"
    );
    // Off: the host's file alone.
    rt.update(|s, _| s.set_local_rex_config(false));
    settle(&mut rt);
    assert!(!has(&rt, "home-shortcuts-path"));
    assert!(has(&rt, "server-shortcuts-path"));
}

/// Round 3 (finding 1 by pointer): Commands filtered to devbox's Reload or Copy while a move
/// to devbox is pending, the pointer rests on devbox's row, the move fails and this computer
/// is on screen again. Enter is refused: the row the pointer chose is devbox's, never the
/// row of this computer's that took its place.
#[test]
fn a_hovered_row_never_turns_devboxs_reload_into_this_computers() {
    hovered_then_moved_back("reload config", "Reload devbox's Rex config", "reload");
}

#[test]
fn a_hovered_row_never_turns_devboxs_copy_into_this_computers() {
    hovered_then_moved_back("config file path", "Copy devbox's config file path", "copy");
}

fn hovered_then_moved_back(query: &str, devbox: &str, verb: &str) {
    let (mut rig, _) = layered();
    with_paths(&mut rig);
    let (sessions, views) = (
        rig.ws.hosts[HOST].model.sessions.clone(),
        rig.ws.hosts[HOST].model.views.clone(),
    );
    let home = &mut rig.ws.hosts[HOME].model;
    (home.sessions, home.views, home.selected) = (sessions, views, Some("s".into()));
    rig.ws.observe_navigation();
    rig.ws.active = HOME;
    rig.ws.observe_navigation();
    let mut rt = runtime_at(rig.ws, (1200., 800.));
    let clipboard = rune::clipboard::memory();
    clipboard.set_text("unchanged");
    rt.use_clipboard(&clipboard);
    rt.update(|s, tx| s.navigate_history(-1, tx));
    assert_eq!(rt.state.active, HOST);
    rt.update(|s, _| {
        s.picker(false);
        s.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new(query);
        s.query_changed();
    });
    settle(&mut rt);
    let at = |rt: &Runtime<Workspace>, label: &str| {
        (rt.state.entries().iter())
            .position(|e| e.label == label)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    // The keyboard is on another row; the pointer then rests on devbox's.
    let devbox_at = at(&rt, devbox);
    let other = (0..rt.state.entries().len())
        .find(|i| *i != devbox_at)
        .unwrap();
    rt.update(|s, _| s.select_row(other));
    settle(&mut rt);
    let key = format!("entry:{devbox_at}");
    let [x, y, w, h] = (rt.elements().into_iter())
        .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
        .expect("devbox's row is drawn")
        .rect;
    rt.pointer_move(x + w / 2., y + h / 2.);
    settle(&mut rt);
    assert_eq!(rt.state.panel.as_ref().unwrap().selected, devbox_at);
    // The move fails: this computer is on screen, and its own row now has that place.
    rt.update(|s, _| {
        let pending = s.navigation.pending.as_ref().unwrap().id;
        s.hosts[HOST].model.navigation_result = Some((pending, false));
        s.observe_navigation();
    });
    assert_eq!(rt.state.active, HOME);
    let now = rt.state.entries()[devbox_at].label.clone();
    assert!(now.contains("this computer's"), "{now}");
    rt.update(|s, _| s.notices.clear());
    press(&mut rt, Key::Enter);
    assert_eq!(
        reloads(&rig.home),
        [0u64; 0],
        "{verb}: this computer was reloaded"
    );
    assert_eq!(reloads(&rig.host), [0u64; 0], "{verb}");
    assert_eq!(clip(&clipboard).as_deref(), Some("unchanged"), "{verb}");
    assert_eq!(
        texts(&rt.state),
        ["That row is no longer in the list. Nothing was changed."],
        "{verb}"
    );
}
