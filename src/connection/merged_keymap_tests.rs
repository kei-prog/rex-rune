//! The merged keymap request on this computer's worker (#379): one extra `client.keymap`
//! per host, asked again when this server's config may have changed and after a reconnect,
//! never when it did not change, and a refusal that changes nothing else.
use super::*;
use crate::keymap::{Overrides, chain};
use rexrs::api::client::{Keymap, KeymapResponse};
use std::sync::atomic::{AtomicBool, Ordering};

/// Another host, by the front end's name for it.
const HOST: u64 = 7;

#[derive(Clone, Default)]
struct Home {
    /// Every `client.keymap` payload, in the order they arrived.
    requests: Arc<Mutex<Vec<Value>>>,
    /// The config hash the next replies carry.
    hash: Arc<Mutex<String>>,
    /// Refuse a request that carries the host's layer.
    refuse: Arc<AtomicBool>,
    /// Take keymap requests but answer none until this is cleared.
    hold: Arc<AtomicBool>,
    /// Drop the connection instead of answering a held request.
    cut: Arc<AtomicBool>,
}

fn chained(request: &Value) -> bool {
    request["defaults"].as_array().is_some_and(|layers| {
        layers
            .iter()
            .any(|layer| layer["name"] == chain::HOST_LAYER)
    })
}

/// This computer's server: answers every request, sends what `events` carries, and drops
/// the connection on `None`, after which the client connects again.
async fn serve(
    listener: TcpListener,
    home: Home,
    mut events: tokio::sync::mpsc::UnboundedReceiver<Option<Value>>,
) {
    'connection: loop {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        loop {
            tokio::select! {
                frame = ws.next() => {
                    let Some(Ok(Message::Text(text))) = frame else {
                        return;
                    };
                    let request: Value = serde_json::from_str(&text).unwrap();
                    let id = request["id"].clone();
                    let payload = match request["method"].as_str().unwrap() {
                        "session.bootstrap" => json!(boot()),
                        "client.keymap" => {
                            let asked = request["payload"].clone();
                            let merge = chained(&asked);
                            home.requests.lock().unwrap().push(asked);
                            while home.hold.load(Ordering::SeqCst) {
                                if home.cut.swap(false, Ordering::SeqCst) {
                                    continue 'connection;
                                }
                                tokio::time::sleep(Duration::from_millis(5)).await;
                            }
                            if merge && home.refuse.load(Ordering::SeqCst) {
                                send(&mut ws, json!({"type":"response","id":id,"error":{
                                    "code":"bad_request","message":"no layers here","status":400}})).await;
                                continue;
                            }
                            let mut reply = KeymapResponse::default();
                            reply.config.hash = home.hash.lock().unwrap().clone();
                            reply.config.instance_id = "home".into();
                            json!(reply)
                        }
                        _ => json!({}),
                    };
                    send(&mut ws, json!({"type":"response","id":id,"seq":10,"payload":payload})).await;
                }
                event = events.recv() => match event {
                    Some(Some(event)) => send(&mut ws, event).await,
                    Some(None) => break,
                    None => return,
                },
            }
        }
    }
}

fn base(generation: u64) -> Box<keymap::Declaration> {
    Box::new(keymap::Declaration {
        generation,
        request: Keymap::new()
            .actions([rexrs::api::client::InspectResponseAction::new("pane.zoom")])
            .server_actions("all")
            .defaults([crate::keymap::defaults()])
            .overrides([rexrs::api::client::KeymapDefault::new("settings")]),
        overrides: Overrides::default(),
    })
}

/// A merge for [`HOST`], whose own reply is the recorded one.
fn merge(generation: u64) -> Box<keymap::MergeDeclaration> {
    let host: KeymapResponse =
        serde_json::from_str(include_str!("../../tests/fixtures/keymap/home/host.json")).unwrap();
    let base = base(generation);
    let chain = chain::split(&host, &[crate::keymap::defaults()], &[]);
    let mut request = base.request.clone();
    request.defaults = chain.defaults.clone();
    Box::new(keymap::MergeDeclaration {
        for_host: HOST,
        key: keymap::MergeKey {
            generation,
            epoch: 4,
            instance: host.config.instance_id,
            hash: host.config.hash,
        },
        request,
        overrides: base.overrides,
        chain: Arc::new(chain),
    })
}

async fn until(host: &HostConnection, what: &str, done: impl Fn(&HostModel) -> bool) {
    tokio::time::timeout(Duration::from_secs(12), async {
        while !done(&host.model.lock().unwrap()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

fn event(kind: &str, payload: Value) -> Option<Value> {
    Some(json!({"type":"event","seq":1,"payload":{"type":kind,"payload":payload}}))
}

fn merged_hash(m: &HostModel) -> Option<String> {
    Some(m.merged.get(&HOST)?.reply.config.hash.clone())
}

#[tokio::test]
async fn a_merge_is_asked_once_then_again_on_a_config_change_and_after_a_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let home = Home::default();
    *home.hash.lock().unwrap() = "h1".into();
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(serve(listener, home.clone(), receiver));
    let asked = || home.requests.lock().unwrap().clone();
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    host.commands.send(HostCommand::Keymap(base(3))).unwrap();
    until(&host, "the base keymap", |m| m.keymap.is_some()).await;
    assert_eq!(asked().len(), 1);
    assert!(host.model.lock().unwrap().merged.is_empty());

    let declared = merge(3);
    host.commands
        .send(HostCommand::MergedKeymap(declared.clone()))
        .unwrap();
    until(&host, "the merge", |m| m.merged.contains_key(&HOST)).await;
    let requests = asked();
    assert_eq!(requests.len(), 2, "one extra request, and no other");
    // The host's own request is today's, byte for byte, with merges declared or not.
    assert_eq!(requests[0], json!(base(3).request));
    assert!(!chained(&requests[0]));
    // The chained request names the two layers and carries the same actions and overrides.
    let names: Vec<_> = requests[1]["defaults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|layer| layer["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["linux", "host"]);
    for same in ["actions", "server_actions", "overrides"] {
        assert_eq!(requests[1][same], requests[0][same], "{same}");
    }
    assert!(requests[1].get("servers").is_none() && requests[1].get("server").is_none());
    let first = host.model.lock().unwrap().merged[&HOST].clone();
    assert_eq!(first.key, declared.key);
    assert_eq!(first.reply.config.hash, "h1");
    assert_eq!(first.chain, declared.chain);

    // The same config, loaded again: nothing is asked.
    events
        .send(event("keymap_changed", json!({"hash":"h1","generation":9})))
        .unwrap();
    // A changed config: the base map, then the merge over it.
    *home.hash.lock().unwrap() = "h2".into();
    events
        .send(event("keymap_changed", json!({"hash":"h2"})))
        .unwrap();
    until(&host, "the merge over h2", |m| {
        merged_hash(m).as_deref() == Some("h2")
    })
    .await;
    let requests = asked();
    assert_eq!(requests.len(), 4);
    assert!(!chained(&requests[2]) && chained(&requests[3]));
    assert_eq!(requests[3], requests[1]);
    let second = host.model.lock().unwrap().merged[&HOST].clone();
    assert!(second.serial > first.serial, "every result is a new one");

    // A changed config whose reply is slow. The merge over the old config goes when the
    // event arrives. The base map stays, with its revision, until the replacement does,
    // as it always has: it is only marked as being replaced.
    let held = |m: &HostModel, hash: &str, revision: u64| {
        m.connected
            && m.keymap_refreshing
            && m.merged.is_empty()
            && m.keymap_revision == revision
            && m.keymap
                .as_ref()
                .is_some_and(|k| k.reply.config.hash == hash)
    };
    let revision = host.model.lock().unwrap().keymap_revision;
    home.hold.store(true, Ordering::SeqCst);
    *home.hash.lock().unwrap() = "h2b".into();
    events
        .send(event("keymap_changed", json!({"hash":"h2b"})))
        .unwrap();
    until(&host, "the merge to go and the base to stay", |m| {
        held(m, "h2", revision) && asked().len() == 5
    })
    .await;
    home.hold.store(false, Ordering::SeqCst);
    until(&host, "the merge over h2b", |m| {
        merged_hash(m).as_deref() == Some("h2b")
    })
    .await;
    let second = host.model.lock().unwrap().merged[&HOST].clone();
    assert!(!host.model.lock().unwrap().keymap_refreshing);
    assert_eq!(asked().len(), 6);

    // A dropped event means the config may have changed: the same, and both are asked
    // again.
    let revision = host.model.lock().unwrap().keymap_revision;
    home.hold.store(true, Ordering::SeqCst);
    events
        .send(event(
            "event_dropped",
            json!({"event_type":"keymap_changed"}),
        ))
        .unwrap();
    until(&host, "the merge to go after a dropped event", |m| {
        held(m, "h2b", revision) && asked().len() == 7
    })
    .await;
    home.hold.store(false, Ordering::SeqCst);
    until(&host, "the merge after a dropped event", |m| {
        m.merged
            .get(&HOST)
            .is_some_and(|merged| merged.serial > second.serial)
    })
    .await;
    assert!(!host.model.lock().unwrap().keymap_refreshing);
    assert_eq!(asked().len(), 8);

    // The connection drops while a replacement is awaited. The mark goes with the
    // connection, and the next one asks again without being told to: the declaration is
    // the worker's to keep.
    let epoch = host.model.lock().unwrap().connection_epoch;
    home.hold.store(true, Ordering::SeqCst);
    *home.hash.lock().unwrap() = "h3".into();
    events
        .send(event("keymap_changed", json!({"hash":"h3"})))
        .unwrap();
    until(&host, "the reload to be asked for", |m| {
        m.keymap_refreshing && asked().len() == 9
    })
    .await;
    home.cut.store(true, Ordering::SeqCst);
    until(&host, "the connection to drop", |m| !m.connected).await;
    {
        let m = host.model.lock().unwrap();
        assert!(!m.keymap_refreshing && m.keymap.is_none() && m.merged.is_empty());
    }
    home.hold.store(false, Ordering::SeqCst);
    until(&host, "the merge on the next connection", |m| {
        merged_hash(m).as_deref() == Some("h3")
    })
    .await;
    {
        let m = host.model.lock().unwrap();
        assert!(m.connected && m.connection_epoch > epoch && !m.keymap_refreshing);
        assert_eq!(m.keymap.as_ref().unwrap().reply.config.hash, "h3");
    }
    let requests = asked();
    assert_eq!(requests.len(), 11);
    assert!(!chained(&requests[9]) && chained(&requests[10]));

    // Dropped: the result goes at once, and a later change asks for the base map alone.
    host.commands
        .send(HostCommand::DropMergedKeymap { for_host: HOST })
        .unwrap();
    until(&host, "the merge to go", |m| m.merged.is_empty()).await;
    *home.hash.lock().unwrap() = "h4".into();
    events
        .send(event("keymap_changed", json!({"hash":"h4"})))
        .unwrap();
    until(&host, "the base map over h4", |m| {
        m.keymap
            .as_ref()
            .is_some_and(|k| k.reply.config.hash == "h4")
    })
    .await;
    let requests = asked();
    assert_eq!(requests.len(), 12);
    assert!(!chained(&requests[11]));
    assert!(host.model.lock().unwrap().merged.is_empty());
    drop(host);
    server.await.unwrap();
}

#[tokio::test]
async fn a_refused_merge_keeps_the_connection_and_a_new_generation_forgets_old_merges() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let home = Home::default();
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(serve(listener, home.clone(), receiver));
    let asked = || home.requests.lock().unwrap().len();
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    host.commands.send(HostCommand::Keymap(base(3))).unwrap();
    host.commands
        .send(HostCommand::MergedKeymap(merge(3)))
        .unwrap();
    until(&host, "the merge", |m| m.merged.contains_key(&HOST)).await;

    // The server refuses the merge on the next connection. The stale result went with the
    // old connection, the refusal is kept as the reason, and nothing else changes.
    home.refuse.store(true, Ordering::SeqCst);
    events.send(None).unwrap();
    until(&host, "the refusal", |m| {
        m.merged_errors.contains_key(&HOST)
    })
    .await;
    {
        let m = host.model.lock().unwrap();
        assert!(m.connected);
        assert!(m.merged.is_empty());
        let (key, error) = &m.merged_errors[&HOST];
        assert!(error.contains("no layers here"));
        assert_eq!(*key, merge(3).key, "a refusal names the merge it refused");
        assert!(m.keymap.is_some() && m.keymap_error.is_none());
        assert!(m.notice.is_none());
    }
    // Declared again and answered: the reason goes.
    home.refuse.store(false, Ordering::SeqCst);
    host.commands
        .send(HostCommand::MergedKeymap(merge(3)))
        .unwrap();
    until(&host, "the merge again", |m| m.merged.contains_key(&HOST)).await;
    assert!(host.model.lock().unwrap().merged_errors.is_empty());

    // A new keymap generation: merges made under the old one are forgotten, not asked
    // again, until the front end declares them for the new generation.
    let before = asked();
    host.commands.send(HostCommand::Keymap(base(4))).unwrap();
    until(&host, "generation 4", |m| {
        m.keymap.as_ref().is_some_and(|k| k.generation == 4)
    })
    .await;
    assert!(host.model.lock().unwrap().merged.is_empty());
    assert_eq!(asked(), before + 1);
    events
        .send(event(
            "event_dropped",
            json!({"event_type":"keymap_changed"}),
        ))
        .unwrap();
    // The dropped event asks for the base map only.
    until(&host, "the base map after a dropped event", |_| {
        asked() == before + 2
    })
    .await;
    host.commands
        .send(HostCommand::MergedKeymap(merge(4)))
        .unwrap();
    until(&host, "the merge for generation 4", |m| {
        m.merged
            .get(&HOST)
            .is_some_and(|merged| merged.key.generation == 4)
    })
    .await;
    assert_eq!(asked(), before + 3);
    drop(host);
    server.await.unwrap();
}
