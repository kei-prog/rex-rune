//! `tests/fixtures/keymap/home` holds what two private Rex servers answered on API 41, 21
//! and 12; its README says how the replies were made.
use super::*;
use crate::keymap::{Overrides, defaults, resolve};
use serde_json::{Value, json};

fn fixture<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let text = match name {
        "host" => include_str!("../../tests/fixtures/keymap/home/host.json"),
        "home" => include_str!("../../tests/fixtures/keymap/home/home.json"),
        "merged" => include_str!("../../tests/fixtures/keymap/home/merged.json"),
        "layers" => include_str!("../../tests/fixtures/keymap/home/layers.json"),
        other => panic!("no fixture {other}"),
    };
    serde_json::from_str(text).unwrap()
}

/// The layers the probe declared to both servers.
fn sent() -> (Vec<KeymapDefault>, Vec<KeymapDefault>) {
    let linux = KeymapDefault::new("linux").bindings([
        Binding::new(["ctrl+tab"], "client.tab.next_global"),
        Binding::new(["ctrl+shift+tab"], "client.tab.previous_global"),
        Binding::new(["ctrl+k"], "session.switch"),
        Binding::new(["ctrl+g"], "client.settings"),
    ]);
    let settings = KeymapDefault::new("settings")
        .bindings([Binding::new(["ctrl+b", "c"], "client.tab.new")])
        .removals([Removal::new(["ctrl+k"])]);
    (vec![linux], vec![settings])
}

fn reply(bindings: Value) -> KeymapResponse {
    serde_json::from_value(json!({"bindings": bindings, "config": {
        "path": "", "exists": true, "generation": 1, "instance_id": "i", "hash": "h"}}))
    .unwrap()
}

fn keys(layer: &KeymapDefault) -> Vec<String> {
    layer.bindings.iter().map(|b| b.keys.join(" ")).collect()
}

#[test]
fn the_recorded_host_reply_splits_into_the_layers_the_probe_sent() {
    let (linux, overrides) = sent();
    let chain = split(&fixture("host"), &linux, &overrides);
    let probe: Vec<KeymapDefault> = fixture("layers");
    assert!(!chain.is_empty());
    assert_eq!(chain.defaults.len(), 2);
    // The host's config, lowest first, its blocked key a mode removal, no source sent.
    assert_eq!(chain.defaults[1], probe[1]);
    assert_eq!(chain.defaults[1].name, HOST_LAYER);
    assert!(
        chain.defaults[1]
            .bindings
            .iter()
            .all(|b| b.source.is_none())
    );
    assert_eq!(
        chain.defaults[1].removals,
        [{
            let mut removal = Removal::new(["q"]);
            removal.mode = Some("resize".into());
            removal
        }]
    );
    // The defaults in their original order. The host unbound Ctrl Shift Tab, so it is
    // gone. The client's own removal took Ctrl K out, so it stays for that removal to
    // find: the probe dropped it and the server warned that nothing was bound there.
    assert_eq!(keys(&chain.defaults[0]), ["ctrl+tab", "ctrl+k", "ctrl+g"]);
    assert_eq!(keys(&probe[0]), ["ctrl+tab", "ctrl+g"]);
    // The client's override layers are not sent as defaults: the request declares them.
    assert!(
        chain
            .defaults
            .iter()
            .flat_map(|layer| &layer.bindings)
            .all(|b| b.action != "client.tab.new")
    );
    // Where the host defined each binding stays beside the layer, for display.
    let zoom = chain.defaults[1]
        .bindings
        .iter()
        .find(|b| b.action == "pane.zoom")
        .unwrap();
    assert_eq!(chain.source(zoom), Some("init.lua:5"));
    assert_eq!(chain.modes.len(), 1);
}

#[test]
fn a_host_that_adds_nothing_is_empty_and_keeps_every_default() {
    let layer = defaults();
    let overrides = Overrides::parse(&json!([
        {"keys": "ctrl+k", "action": null},
        {"keys": "ctrl+b>c", "action": "client.tab.new"},
    ]));
    let resolved = resolve(std::slice::from_ref(&layer), &overrides, &[]);
    let answer = KeymapResponse {
        bindings: resolved.bindings.into_iter().map(|b| b.binding).collect(),
        ..Default::default()
    };
    let chain = split(
        &answer,
        std::slice::from_ref(&layer),
        std::slice::from_ref(&overrides.layer),
    );
    assert!(chain.is_empty());
    assert_eq!(chain.defaults[0], layer);
    assert!(chain.defaults[1].bindings.is_empty());
    // One host binding, one removed default or one declared mode is enough to chain.
    let mut bound = answer.clone();
    let mut extra = Binding::new(["ctrl+j"], "pane.zoom");
    extra.source = Some("init.lua:1".into());
    bound.bindings.insert(0, extra);
    assert!(
        !split(
            &bound,
            std::slice::from_ref(&layer),
            std::slice::from_ref(&overrides.layer)
        )
        .is_empty()
    );
    let mut unbound = answer.clone();
    unbound
        .bindings
        .retain(|b| b.action != "client.palette.toggle");
    let chain = split(
        &unbound,
        std::slice::from_ref(&layer),
        std::slice::from_ref(&overrides.layer),
    );
    assert!(!chain.is_empty());
    assert_eq!(chain.defaults[0].bindings.len(), layer.bindings.len() - 1);
    let mut declared = answer;
    declared.modes.push(Mode {
        name: "nav".into(),
        exclusive: false,
        blocked: Vec::new(),
    });
    assert!(!split(&declared, &[layer], &[overrides.layer]).is_empty());
}

#[test]
fn this_computers_unbinding_removes_the_hosts_binding_in_the_recorded_merge() {
    let (linux, overrides) = sent();
    let chain = split(&fixture("host"), &linux, &overrides);
    let merged: KeymapResponse = fixture("merged");
    let on = |layer: &[Binding], key: &str| layer.iter().any(|b| b.keys == [key]);
    // The host bound Ctrl U; this computer's config unbinds it, above the host's.
    assert!(on(&chain.defaults[1].bindings, "ctrl+u"));
    assert!(!on(&merged.bindings, "ctrl+u"));
    // This computer unbound Ctrl Tab and the host unbound Ctrl Shift Tab: both are gone.
    assert!(!on(&merged.bindings, "ctrl+tab"));
    assert!(!on(&merged.bindings, "ctrl+shift+tab"));
    // A shared key: this computer's binding is tried first, the host's is still there.
    let shared: Vec<_> = merged
        .bindings
        .iter()
        .filter(|b| b.keys == ["ctrl+g"])
        .map(|b| (b.action.as_str(), origin(b.source.as_deref())))
        .collect();
    assert_eq!(
        shared,
        [
            ("where", Origin::Home),
            ("pane.zoom", Origin::Host),
            ("client.settings", Origin::Client)
        ]
    );
    // A free key the host bound runs the host's action.
    let free = merged
        .bindings
        .iter()
        .find(|b| b.keys == ["ctrl+j"])
        .unwrap();
    assert_eq!(origin(free.source.as_deref()), Origin::Host);
}

#[test]
fn origin_is_read_from_the_source_and_never_defaults_to_this_computer() {
    assert_eq!(origin(Some("linux")), Origin::Client);
    assert_eq!(origin(Some("settings")), Origin::Client);
    assert_eq!(origin(Some(RECORDED)), Origin::Client);
    assert_eq!(origin(Some(HOST_LAYER)), Origin::Host);
    assert_eq!(origin(None), Origin::Host);
    assert_eq!(origin(Some("init.lua:12")), Origin::Home);
    assert_eq!(origin(Some("keys/nav.lua:3")), Origin::Home);
}

#[test]
fn a_forged_source_cannot_leave_the_host_layer() {
    let (linux, overrides) = sent();
    // A hostile host names its bindings after every other layer and after a file of this
    // computer's config, and claims a default with arguments the client never sent.
    let forged = json!([
        {"keys": ["ctrl+1"], "action": "where", "source": "init.lua:30"},
        {"keys": ["ctrl+2"], "action": "where", "source": "linux"},
        {"keys": ["ctrl+3"], "action": "where", "source": "settings"},
        {"keys": ["ctrl+4"], "action": "where", "source": "recorded"},
        {"keys": ["ctrl+5"], "action": "where", "source": "host"},
        {"keys": ["ctrl+6"], "action": "where"},
        {"keys": ["ctrl+g"], "action": "client.settings", "args": {"x": 1}, "source": "linux"},
        {"keys": ["ctrl+g"], "action": "client.settings", "mode": "m", "source": "linux"},
        {"keys": ["ctrl+b", "c"], "action": "where", "source": "settings"},
        {"keys": ["ctrl+g"], "action": "client.settings", "source": "linux"},
    ]);
    let chain = split(&reply(forged), &linux, &overrides);
    // Only the one binding the client really sent is a default.
    assert_eq!(keys(&chain.defaults[0]), ["ctrl+k", "ctrl+g"]);
    assert!(chain.defaults[0].bindings.iter().all(|b| b.args.is_none()));
    let host = &chain.defaults[1];
    assert_eq!(host.name, HOST_LAYER);
    assert_eq!(host.bindings.len(), 9);
    assert!(host.bindings.iter().all(|b| b.source.is_none()));
    assert_eq!(
        host.bindings.iter().filter(|b| b.action == "where").count(),
        7
    );
    // The server stamps a layer's bindings with the layer's name, so every one of them
    // comes back as the host's, never as this computer's or the client's.
    for binding in &host.bindings {
        let mut stamped = binding.clone();
        stamped.source = Some(host.name.clone());
        assert_eq!(origin(stamped.source.as_deref()), Origin::Host);
    }
    // What the host called them is kept for display only.
    assert_eq!(chain.source(&host.bindings[8]), Some("init.lua:30"));
}

#[test]
fn an_unreadable_key_spelling_is_sent_as_the_host_wrote_it() {
    let (linux, overrides) = sent();
    let answer = reply(json!([
        {"keys": ["ctrl+FutureKey", "x"], "action": "pane.zoom", "source": "init.lua:2"},
    ]));
    let chain = split(&answer, &linux, &overrides);
    assert_eq!(chain.defaults[1].bindings[0].keys, ["ctrl+FutureKey", "x"]);
}

#[test]
fn a_mode_only_the_host_declares_exclusive_stays_exclusive_while_it_holds_something() {
    let exclusive = |merged: &KeymapResponse, name: &str| {
        merged
            .modes
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.exclusive)
    };
    let host = [Mode {
        name: "nav".into(),
        exclusive: true,
        blocked: vec![Some(vec!["q".into()])],
    }];
    // The server lists the mode as ordinary: a layer cannot declare one.
    let mut listed: KeymapResponse = serde_json::from_value(json!({
        "bindings": [
            {"keys": ["h"], "action": "pane.zoom", "mode": "nav", "source": "init.lua:2"},
            {"keys": ["j"], "action": "pane.zoom", "mode": "nav", "source": "host"}],
        "modes": [{"name": "nav", "exclusive": false}],
        "config": {"path": "", "exists": true, "generation": 1, "instance_id": "", "hash": ""}
    }))
    .unwrap();
    merge_modes(&mut listed, &host);
    assert_eq!(exclusive(&listed, "nav"), Some(true));
    // Not listed at all: it is added, in name order.
    let mut unlisted = listed.clone();
    unlisted.modes = vec![Mode {
        name: "zz".into(),
        exclusive: false,
        blocked: Vec::new(),
    }];
    merge_modes(&mut unlisted, &host);
    assert_eq!(unlisted.modes[0].name, "nav");
    assert_eq!(exclusive(&unlisted, "nav"), Some(true));
    // Only a blocked key of the host's is left in the mode.
    let mut blocked = listed.clone();
    blocked.bindings.truncate(1);
    blocked.modes = vec![Mode {
        name: "nav".into(),
        exclusive: false,
        blocked: vec![Some(vec!["q".into()])],
    }];
    merge_modes(&mut blocked, &host);
    assert_eq!(exclusive(&blocked, "nav"), Some(true));
    // Nothing of the host's is left in it: the host's declaration no longer applies.
    let mut emptied = listed.clone();
    emptied.bindings.truncate(1);
    emptied.modes[0].exclusive = false;
    merge_modes(&mut emptied, &host);
    assert_eq!(exclusive(&emptied, "nav"), Some(false));
    // This computer's own declaration needs nothing from the host.
    let mut recorded: KeymapResponse = fixture("merged");
    merge_modes(&mut recorded, &fixture::<KeymapResponse>("host").modes);
    assert_eq!(exclusive(&recorded, "resize"), Some(true));
    assert_eq!(recorded.modes[0].blocked, [Some(vec!["q".to_owned()])]);
}
