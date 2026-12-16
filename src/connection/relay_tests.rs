//! This computer's actions for a session on another host (#379), on two production host
//! workers against two fake Rex servers: "home" (this computer's) and "devbox" (the
//! session's). The event shape is the one recorded on Rex API 41, 21 and 12:
//! `{"type":"client_call_requested","payload":{"call_id","method","server","args"}}`, with
//! `args` absent when there are none and `server` the `id` the client sent.
use super::*;

const BLOCK: &str = "block:1";

/// A fake Rex server: answers bootstrap, `session.view` and every request whose method is
/// not in `manual` at once; hands the rest to the test and sends what the test gives it.
/// `None` drops the connection, after which the client connects again.
struct Fake {
    requests: tokio::sync::mpsc::UnboundedReceiver<Value>,
    frames: tokio::sync::mpsc::UnboundedSender<Option<Value>>,
    log: Arc<Mutex<Vec<String>>>,
    endpoint: String,
}

impl Fake {
    async fn start(manual: &'static [&'static str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (to_test, requests) = tokio::sync::mpsc::unbounded_channel();
        let (frames, mut from_test) = tokio::sync::mpsc::unbounded_channel::<Option<Value>>();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        tokio::spawn(async move {
            loop {
                let mut ws = accept(&listener, "rex.control.v1").await;
                welcome(&mut ws, 21).await;
                loop {
                    tokio::select! {
                        frame = ws.next() => {
                            let Some(Ok(Message::Text(text))) = frame else { break };
                            let request: Value = serde_json::from_str(&text).unwrap();
                            let method = request["method"].as_str().unwrap_or_default().to_owned();
                            seen.lock().unwrap().push(method.clone());
                            let payload = match method.as_str() {
                                "session.bootstrap" => json!(boot()),
                                "session.view" => json!({"session_id": SESSION, "label": "snapshot",
                                    "revision": 1}),
                                method if manual.contains(&method) => {
                                    let _ = to_test.send(request);
                                    continue;
                                }
                                _ => json!({}),
                            };
                            let _ = ws.send(Message::Text(json!({"type":"response",
                                "id":request["id"],"seq":10,"payload":payload}).to_string().into())).await;
                        }
                        frame = from_test.recv() => match frame {
                            Some(Some(frame)) => {
                                let _ = ws.send(Message::Text(frame.to_string().into())).await;
                            }
                            Some(None) => break,
                            None => return,
                        },
                    }
                }
            }
        });
        Self {
            requests,
            frames,
            log,
            endpoint,
        }
    }

    async fn next(&mut self, what: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(12), self.requests.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
            .unwrap()
    }

    /// Nothing the test handles arrives for a while.
    async fn quiet(&mut self, what: &str, wait: Duration) {
        if let Ok(Some(request)) = tokio::time::timeout(wait, self.requests.recv()).await {
            panic!("{what}: {request}");
        }
    }

    fn answer(&self, request: &Value, payload: Value) {
        self.frames
            .send(Some(
                json!({"type":"response","id":request["id"],"seq":11,"payload":payload}),
            ))
            .unwrap();
    }

    fn fail(&self, request: &Value, code: &str, message: &str) {
        self.frames
            .send(Some(json!({"type":"response","id":request["id"],
                "error":{"code":code,"message":message,"status":409}})))
            .unwrap();
    }

    fn event(&self, kind: &str, payload: Value) {
        self.frames
            .send(Some(
                json!({"type":"event","seq":20,"payload":{"type":kind,"payload":payload}}),
            ))
            .unwrap();
    }

    /// The action calls `method` on the other server, as Rex sends it.
    fn call(&self, server: &str, call_id: &str, method: &str, args: Option<Value>) {
        let mut payload = json!({"call_id": call_id, "method": method, "server": server});
        if let Some(args) = args {
            payload["args"] = args;
        }
        self.event(relay::EVENT, payload);
    }

    fn drop_connection(&self) {
        self.frames.send(None).unwrap();
    }

    fn methods(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

struct Pair {
    home: Fake,
    host: Fake,
    home_worker: HostConnection,
    host_worker: HostConnection,
}

/// What this computer's action calls on devbox in these tests, by method.
const HOST_METHODS: &[&str] = &[
    "com.superlogical.terminal.title",
    "session.new_split",
    "session.set_label",
    "server.version",
    "hosts.put",
    "block.method",
    "client.set_script",
];

async fn pair() -> Pair {
    let home = Fake::start(&["client.action", "client.reply"]).await;
    let host = Fake::start(HOST_METHODS).await;
    let home_worker = HostConnection::spawn(home.endpoint.clone(), None, None, None, false, None);
    let host_worker = HostConnection::spawn(host.endpoint.clone(), None, None, None, false, None);
    connected(&home_worker).await;
    connected(&host_worker).await;
    Pair {
        home,
        host,
        home_worker,
        host_worker,
    }
}

fn epoch(worker: &HostConnection) -> u64 {
    worker.model.lock().unwrap().connection_epoch
}

/// The app's command for this computer's action `name`, for devbox's session on screen.
fn home_action(pair: &Pair, name: &str) -> HostCommand {
    let mut request = rexrs::api::client::Action::new(name).origin("key");
    request.session_id = Some(SESSION.into());
    request.block_id = Some(BLOCK.into());
    HostCommand::HomeAction(Box::new(relay::HomeAction {
        generation: 3,
        epoch: epoch(&pair.host_worker),
        request,
        window: ActionWindow::Session,
        home: relay::HomeHost {
            commands: pair.home_worker.commands.clone(),
            epoch: epoch(&pair.home_worker),
            name: "devbox".into(),
        },
    }))
}

/// Start this computer's action and return its `client.action` and the token for devbox.
async fn started(pair: &mut Pair) -> (Value, String) {
    pair.host_worker
        .commands
        .send(home_action(pair, "where"))
        .unwrap();
    let action = pair.home.next("client.action").await;
    assert_eq!(action["method"], "client.action");
    let token = action["payload"]["servers"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (action, token)
}

async fn reply_to(home: &mut Fake, call_id: &str) -> Value {
    let reply = home.next("client.reply").await;
    assert_eq!(reply["method"], "client.reply");
    assert_eq!(reply["payload"]["call_id"], call_id);
    reply["payload"].clone()
}

async fn until(worker: &HostConnection, what: &str, done: impl Fn(&HostModel) -> bool) {
    tokio::time::timeout(Duration::from_secs(12), async {
        while !done(&worker.model.lock().unwrap()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[test]
fn the_refused_set_is_pinned() {
    use relay::{Verdict, verdict};
    let refused = [
        "client.action",
        "client.key",
        "client.keymap",
        "client.perform",
        "client.reply",
        "client.set_script",
        "client.set_label",
        "client.list",
        "client.inspect",
        "session.attach",
        "session.attach_all",
        "session.bootstrap",
        "session.detach",
        "data.connect",
        "server.stop",
        "server.tailscale",
        "server.tailscale.set",
        "server.tailscale.logout",
        "server.pairing",
        "server.pairing.open",
        "server.pairing.confirm",
        "server.pairing.remove",
        "hosts.put",
        "hosts.remove",
    ];
    for method in refused {
        assert_eq!(verdict(method, None), Verdict::Refuse, "{method}");
        // A block method is judged by the method it names.
        let inner = json!({"method": method, "session_id": SESSION, "block_id": BLOCK});
        assert_eq!(
            verdict("block.method", Some(&inner)),
            Verdict::Refuse,
            "block.method {method}"
        );
    }
    // Everything else is made, newer methods and Rex's own helpers' calls included.
    let made = [
        "session.view",
        "session.list",
        "session.new_split",
        "session.new_block",
        "session.new_window",
        "session.create",
        "session.destroy",
        "session.detach_block",
        "session.set_label",
        "block.close",
        "server.version",
        "server.status",
        "server.config_reload",
        "hosts.list",
        "com.superlogical.terminal.title",
        "com.superlogical.terminal.write",
        "a.method.newer.than.this.client",
        // Not a refused prefix: only the dotted family is.
        "clients",
        "database.read",
    ];
    for method in made {
        assert_eq!(verdict(method, None), Verdict::Relay, "{method}");
    }
    for inner in ["process", "format", "title"] {
        let args = json!({"method": inner, "args": {}});
        assert_eq!(
            verdict("block.method", Some(&args)),
            Verdict::Relay,
            "{inner}"
        );
    }
    // Spelled otherwise, or saying nothing, is refused too.
    for (method, args) in [
        ("Client.Action", None),
        (" hosts.put ", None),
        ("HOSTS.REMOVE", None),
        ("", None),
        ("   ", None),
        ("block.method", None),
        ("block.method", Some(json!({}))),
        ("block.method", Some(json!({"method": 7}))),
        ("block.method", Some(json!({"method": ""}))),
        ("block.method", Some(json!({"method": "block.method"}))),
        (
            "Block.Method",
            Some(json!({"method": " Client.Set_Script "})),
        ),
    ] {
        assert_eq!(
            verdict(method, args.as_ref()),
            Verdict::Refuse,
            "{method:?} {args:?}"
        );
    }
    let mixed = json!({"method": " Process "});
    assert_eq!(verdict(" Block.Method", Some(&mixed)), Verdict::Relay);
}

#[tokio::test(start_paused = true)]
async fn the_hold_ends_at_its_own_limit_and_a_question_extends_it() {
    let held = || relay::Held {
        generation: 1,
        session: Some(SESSION.into()),
        block: None,
        tab: None,
    };
    let mut hold = relay::Hold::default();
    let _link = hold.start("token".into(), "devbox".into(), held());
    assert!(hold.exclusive());
    tokio::time::advance(actions::TIMEOUT - Duration::from_millis(1)).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(0), hold.next())
            .await
            .is_err()
    );
    tokio::time::advance(Duration::from_millis(2)).await;
    assert!(matches!(
        hold.next().await,
        relay::Step::Ended(relay::Ended::Expired, _)
    ));
    assert!(!hold.active() && !hold.exclusive());

    // A question on this computer's server lets typing go on and moves the limit.
    let link = hold.start("token".into(), "devbox".into(), held());
    let asked = std::time::Instant::now() + Duration::from_secs(300);
    link.send(relay::ToHost::Promote(asked));
    assert!(
        tokio::time::timeout(Duration::from_millis(0), hold.next())
            .await
            .is_err()
    );
    assert!(hold.active() && !hold.exclusive());
    tokio::time::advance(actions::TIMEOUT + Duration::from_secs(1)).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(0), hold.next())
            .await
            .is_err(),
        "the hold outlives its first limit after a question"
    );
    // This computer's worker going away ends it without an answer.
    drop(link);
    assert!(matches!(
        hold.next().await,
        relay::Step::Ended(relay::Ended::Closed, _)
    ));
}

#[tokio::test]
async fn an_action_runs_on_home_with_the_hosts_ids_and_its_calls_are_made_once_on_the_host() {
    let mut pair = pair().await;
    let (action, token) = started(&mut pair).await;
    // Typed after the key: it waits behind the action, as for the host's own actions.
    pair.host_worker
        .commands
        .send(HostCommand::Request {
            method: "session.set_label".into(),
            payload: json!({"session_id": SESSION, "label": "typed after"}),
        })
        .unwrap();
    // Only the session's host is offered, under its name and a random id that is not an
    // address; the host's own session and pane go unchecked to the action.
    let payload = &action["payload"];
    assert_eq!(
        payload["servers"],
        json!([{"name": "devbox", "id": token}]),
        "one server, the session's"
    );
    assert_eq!(payload["server"], "devbox");
    assert_eq!(
        (&payload["action"], &payload["origin"]),
        (&json!("where"), &json!("key"))
    );
    assert_eq!(
        (&payload["session_id"], &payload["block_id"]),
        (&json!(SESSION), &json!(BLOCK))
    );
    assert!(token.len() >= 20);
    assert!(!token.contains(&pair.host.endpoint) && !token.contains("127.0.0.1"));
    assert!(
        !pair.host.methods().contains(&"client.action".to_owned()),
        "the host is never asked to run it"
    );

    // A call is made on devbox, once, with the args unchanged, and its result goes back.
    let args = json!({"session_id": SESSION, "block_id": BLOCK, "args": {}});
    pair.home.call(
        &token,
        "1",
        "com.superlogical.terminal.title",
        Some(args.clone()),
    );
    let made = pair.host.next("the relayed title call").await;
    assert_eq!(made["method"], "com.superlogical.terminal.title");
    assert_eq!(made["payload"], args);
    pair.host.answer(&made, json!({"title": "vim"}));
    assert_eq!(
        reply_to(&mut pair.home, "1").await,
        json!({"call_id": "1", "result": {"title": "vim"}})
    );

    // A refused method is answered at once and never reaches devbox, by name or inside
    // block.method.
    for (call_id, method, args) in [
        ("2", "hosts.put", Some(json!({"host": {}}))),
        (
            "3",
            "block.method",
            Some(json!({"session_id": SESSION, "block_id": BLOCK, "method": "client.set_script"})),
        ),
        ("4", "client.set_script", None),
    ] {
        pair.home.call(&token, call_id, method, args);
        let reply = reply_to(&mut pair.home, call_id).await;
        assert_eq!(reply["error"]["code"], "refused", "{method}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("does not make"),
            "{reply}"
        );
    }
    // An id this action did not offer is refused at once too.
    pair.home
        .call("someone-else", "5", "session.new_split", None);
    let reply = reply_to(&mut pair.home, "5").await;
    assert_eq!(reply["error"]["code"], "refused");
    // The host's error passes through unchanged; a call without args is sent with none.
    pair.home.call(&token, "6", "session.new_split", None);
    let made = pair.host.next("the relayed split").await;
    assert_eq!(made["payload"], json!({}));
    pair.host.fail(&made, "conflict", "busy");
    assert_eq!(
        reply_to(&mut pair.home, "6").await,
        json!({"call_id": "6", "error": {"code": "conflict", "message": "busy"}})
    );
    assert!(
        !pair
            .host
            .methods()
            .contains(&"session.set_label".to_owned()),
        "typing waits while the action runs"
    );

    // The action ends: what it returned runs against devbox's session, not this computer's.
    pair.home.answer(
        &action,
        json!({"client_actions": [{"action": "pane.zoom"}], "result": {}}),
    );
    let typed = pair.host.next("the request typed during the action").await;
    assert_eq!(typed["method"], "session.set_label");
    pair.host.answer(&typed, json!({}));
    until(&pair.host_worker, "the returned action", |m| {
        !m.client_actions.is_empty()
    })
    .await;
    {
        let model = pair.host_worker.model.lock().unwrap();
        let queued: Vec<_> = model
            .client_actions
            .iter()
            .map(|q| {
                (
                    q.generation,
                    q.session.as_deref(),
                    q.block.as_deref(),
                    q.action.action.as_str(),
                )
            })
            .collect();
        assert_eq!(queued, [(3, Some(SESSION), Some(BLOCK), "pane.zoom")]);
        assert!(model.notice.is_none(), "{:?}", model.notice);
    }
    assert!(
        pair.home_worker
            .model
            .lock()
            .unwrap()
            .client_actions
            .is_empty()
    );
    // Each call was made once; the refused ones never.
    let made = pair.host.methods();
    for (method, times) in [
        ("com.superlogical.terminal.title", 1),
        ("session.new_split", 1),
        ("hosts.put", 0),
        ("block.method", 0),
        ("client.set_script", 0),
    ] {
        assert_eq!(
            made.iter().filter(|m| *m == method).count(),
            times,
            "{method}"
        );
    }
    let home = pair.home.methods();
    assert_eq!(home.iter().filter(|m| *m == "client.action").count(), 1);
    for never in ["session.create", "session.new_window", "session.new_block"] {
        assert!(!home.iter().any(|m| m == never), "{never} on home");
        assert!(!made.iter().any(|m| m == never), "{never} on the host");
    }
}

#[tokio::test]
async fn one_call_at_a_time_and_sixty_four_per_action() {
    let mut pair = pair().await;
    let (action, token) = started(&mut pair).await;
    pair.home.call(&token, "1", "server.version", None);
    let first = pair.host.next("the first call").await;
    // A second while the first is out is refused at once, without touching devbox.
    pair.home.call(&token, "2", "server.version", None);
    let reply = reply_to(&mut pair.home, "2").await;
    assert_eq!(reply["error"]["code"], "refused");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("still running")
    );
    pair.host.answer(&first, json!({"rex_version": "x"}));
    reply_to(&mut pair.home, "1").await;
    // The same call delivered again is not made a second time.
    pair.home.call(&token, "1", "server.version", None);
    let reply = reply_to(&mut pair.home, "1").await;
    assert_eq!(reply["error"]["code"], "refused");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not made twice")
    );
    for n in 2..=relay::MAX_CALLS {
        let call_id = format!("n{n}");
        pair.home.call(&token, &call_id, "server.version", None);
        let made = pair.host.next("a call under the limit").await;
        pair.host.answer(&made, json!({}));
        assert!(
            reply_to(&mut pair.home, &call_id)
                .await
                .get("error")
                .is_none()
        );
    }
    pair.home.call(&token, "over", "server.version", None);
    let reply = reply_to(&mut pair.home, "over").await;
    assert_eq!(reply["error"]["code"], "refused");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("64 calls")
    );
    pair.host
        .quiet(
            "nothing past the limit reaches devbox",
            Duration::from_millis(300),
        )
        .await;
    pair.home.answer(&action, json!({"client_actions": []}));
    let versions = pair
        .host
        .methods()
        .iter()
        .filter(|m| *m == "server.version")
        .count();
    assert_eq!(versions, relay::MAX_CALLS);
}

#[tokio::test]
async fn a_call_the_host_does_not_answer_fails_after_eight_seconds_and_is_never_made_again() {
    let mut pair = pair().await;
    let (action, token) = started(&mut pair).await;
    let started = std::time::Instant::now();
    pair.home.call(&token, "1", "session.new_split", None);
    let made = pair.host.next("the call").await;
    let reply = reply_to(&mut pair.home, "1").await;
    let waited = started.elapsed();
    assert!(
        waited >= relay::CALL_TIMEOUT - Duration::from_millis(200)
            && waited < relay::CALL_TIMEOUT + Duration::from_secs(3),
        "{waited:?}"
    );
    assert_eq!(reply["error"]["code"], "timeout");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("may have run")
    );
    // Its late answer is dropped, and the next call is made as usual.
    pair.host.answer(&made, json!({"late": true}));
    pair.home.call(&token, "2", "server.version", None);
    let next = pair.host.next("the next call").await;
    pair.host.answer(&next, json!({"rex_version": "x"}));
    assert_eq!(
        reply_to(&mut pair.home, "2").await["result"],
        json!({"rex_version": "x"})
    );
    pair.home.answer(&action, json!({"client_actions": []}));
    assert_eq!(
        pair.host
            .methods()
            .iter()
            .filter(|m| *m == "session.new_split")
            .count(),
        1
    );
}

#[tokio::test]
async fn home_reconnecting_drops_a_late_answer_and_lets_typing_go_on() {
    let mut pair = pair().await;
    let (_action, token) = started(&mut pair).await;
    pair.host_worker
        .commands
        .send(HostCommand::Request {
            method: "session.set_label".into(),
            payload: json!({"session_id": SESSION, "label": "typed after"}),
        })
        .unwrap();
    pair.home.call(&token, "1", "session.new_split", None);
    let made = pair.host.next("the call").await;
    let before = epoch(&pair.home_worker);
    pair.home.drop_connection();
    until(&pair.home_worker, "this computer's reconnect", |m| {
        m.connected && m.connection_epoch > before
    })
    .await;
    // The hold ended with the connection: typing goes on, and the person is told.
    let typed = pair.host.next("the request typed during the action").await;
    assert_eq!(typed["method"], "session.set_label");
    pair.host.answer(&typed, json!({}));
    until(&pair.host_worker, "the notice", |m| {
        m.notice.as_deref() == Some(HOME_ACTION_LOST)
    })
    .await;
    // devbox's answer to the old call reaches nothing on the new connection.
    pair.host.answer(&made, json!({}));
    pair.home
        .quiet(
            "an answer for the old connection was sent",
            Duration::from_millis(500),
        )
        .await;
    assert_eq!(
        pair.home
            .methods()
            .iter()
            .filter(|m| *m == "client.action")
            .count(),
        1,
        "nothing was retried"
    );
}

#[tokio::test]
async fn the_host_reconnecting_refuses_the_rest_without_touching_it() {
    let mut pair = pair().await;
    let (action, token) = started(&mut pair).await;
    let before = epoch(&pair.host_worker);
    pair.host.drop_connection();
    until(&pair.host_worker, "devbox's reconnect", |m| {
        m.connected && m.connection_epoch > before
    })
    .await;
    pair.home.call(&token, "1", "session.new_split", None);
    let reply = reply_to(&mut pair.home, "1").await;
    assert_eq!(reply["error"]["code"], "refused");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no longer waiting")
    );
    pair.host
        .quiet(
            "a call reached the new connection",
            Duration::from_millis(300),
        )
        .await;
    // What the action returns now runs nowhere.
    pair.home.answer(
        &action,
        json!({"client_actions": [{"action": "pane.zoom"}]}),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        pair.host_worker
            .model
            .lock()
            .unwrap()
            .client_actions
            .is_empty()
    );
    assert!(
        pair.home_worker
            .model
            .lock()
            .unwrap()
            .client_actions
            .is_empty()
    );
}

#[tokio::test]
async fn a_question_from_the_action_lets_typing_to_the_host_go_on() {
    let mut pair = pair().await;
    let (action, _token) = started(&mut pair).await;
    pair.host_worker
        .commands
        .send(HostCommand::Request {
            method: "session.set_label".into(),
            payload: json!({"session_id": SESSION, "label": "typed after"}),
        })
        .unwrap();
    pair.host
        .quiet(
            "typing went on before the question",
            Duration::from_millis(300),
        )
        .await;
    pair.home.event(
        "client_prompt_requested",
        json!({"call_id": "p1", "kind": "input", "title": "Name?", "timeout_ms": 60000}),
    );
    // Prompts are off for this worker, so it says no to the question; Rex relaxed its queue
    // for it all the same.
    let refusal = pair.home.next("the prompt's refusal").await;
    assert_eq!(refusal["payload"]["call_id"], "p1");
    let typed = pair.host.next("the request typed during the action").await;
    assert_eq!(typed["method"], "session.set_label");
    pair.host.answer(&typed, json!({}));
    pair.home.answer(&action, json!({"client_actions": []}));
}

#[tokio::test]
async fn stale_epochs_send_nothing_and_a_stray_call_is_refused_at_once() {
    let mut pair = pair().await;
    // devbox reconnected since the key: nothing is sent anywhere.
    let mut stale = home_action(&pair, "where");
    if let HostCommand::HomeAction(action) = &mut stale {
        action.epoch -= 1;
    }
    pair.host_worker.commands.send(stale).unwrap();
    until(&pair.host_worker, "the stale notice", |m| {
        m.notice.as_deref() == Some(HOME_ACTION_STALE)
    })
    .await;
    // This computer's server reconnected since: devbox says so, and home runs nothing.
    let mut stale = home_action(&pair, "where");
    if let HostCommand::HomeAction(action) = &mut stale {
        action.home.epoch -= 1;
    }
    pair.host_worker.commands.send(stale).unwrap();
    until(&pair.host_worker, "the reconnected notice", |m| {
        m.notice.as_deref() == Some(HOME_ACTION_RECONNECTED)
    })
    .await;
    // A call no running action asked for is refused at once.
    pair.home.call("anything", "s1", "session.view", None);
    let reply = reply_to(&mut pair.home, "s1").await;
    assert_eq!(reply["error"]["code"], "refused");
    assert!(!pair.home.methods().contains(&"client.action".to_owned()));
    assert!(
        pair.host
            .methods()
            .iter()
            .all(|m| !HOST_METHODS.contains(&m.as_str()))
    );
}

/// A session host that can stop reading its socket. Until told to stall it answers like
/// [`Fake`], handing `manual` methods to the test; told to stall, it keeps that connection
/// open and never reads it again, then serves the client's next connection as usual. Its
/// sockets take a small receive buffer and its welcome allows messages far larger than the
/// buffers on both ends, so one big request cannot finish writing while it is stalled.
/// Unix only, as its one test is (see there).
#[cfg(unix)]
struct Stalling {
    requests: tokio::sync::mpsc::UnboundedReceiver<Value>,
    stall: tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
    log: Arc<Mutex<Vec<String>>>,
    endpoint: String,
}

#[cfg(unix)]
impl Stalling {
    const MAX_MESSAGE_BYTES: usize = 32 << 20;

    async fn start(manual: &'static [&'static str]) -> Self {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        // Accepted sockets take this before the handshake, so the window stays small.
        socket.set_recv_buffer_size(4096).unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = socket.listen(4).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (to_test, requests) = tokio::sync::mpsc::unbounded_channel();
        let (stall, mut stalls) =
            tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<()>>();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        tokio::spawn(async move {
            // Stalled connections stay open, unread, until the test ends.
            let mut stalled = Vec::new();
            loop {
                let mut ws = accept(&listener, "rex.control.v1").await;
                recv(&mut ws).await;
                send(
                    &mut ws,
                    json!({"type":"welcome", "protocol":"rex.control.v1",
                    "api_revision":21, "limits":{"max_message_bytes":Self::MAX_MESSAGE_BYTES},
                    "client":{"id":"client:test", "reconnect_token":"test-token"}}),
                )
                .await;
                loop {
                    tokio::select! {
                        frame = ws.next() => {
                            let Some(Ok(Message::Text(text))) = frame else { break };
                            let request: Value = serde_json::from_str(&text).unwrap();
                            let method = request["method"].as_str().unwrap_or_default().to_owned();
                            seen.lock().unwrap().push(method.clone());
                            let payload = match method.as_str() {
                                "session.bootstrap" => json!(boot()),
                                "session.view" => json!({"session_id": SESSION,
                                    "label": "snapshot", "revision": 1}),
                                method if manual.contains(&method) => {
                                    let _ = to_test.send(request);
                                    continue;
                                }
                                _ => json!({}),
                            };
                            let _ = ws.send(Message::Text(json!({"type":"response",
                                "id":request["id"],"seq":10,"payload":payload}).to_string().into())).await;
                        }
                        stall = stalls.recv() => {
                            let Some(stalled_now) = stall else { return };
                            stalled.push(ws);
                            let _ = stalled_now.send(());
                            break;
                        }
                    }
                }
            }
        });
        Self {
            requests,
            stall,
            log,
            endpoint,
        }
    }

    /// Stop reading the current connection; returns once nothing more is read from it.
    async fn stall(&self) {
        let (stalled, confirmed) = tokio::sync::oneshot::channel();
        self.stall.send(stalled).unwrap();
        tokio::time::timeout(Duration::from_secs(5), confirmed)
            .await
            .expect("the fake host confirms the stall")
            .unwrap();
    }

    /// Wait until the client has sent nothing for `quiet`, so a stall cuts off no request
    /// of its own connection work.
    async fn settle(&self, quiet: Duration) {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut seen = self.log.lock().unwrap().len();
            loop {
                tokio::time::sleep(quiet).await;
                let now = self.log.lock().unwrap().len();
                if now == seen {
                    return;
                }
                seen = now;
            }
        })
        .await
        .expect("the host's connection work settles");
    }

    /// No `manual` request arrives for a while.
    async fn quiet_for(&mut self, wait: Duration) {
        if let Ok(Some(request)) = tokio::time::timeout(wait, self.requests.recv()).await {
            panic!(
                "the call was made again: {} {}",
                request["method"], request["id"]
            );
        }
    }

    fn methods(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

/// #394: a relayed call whose write cannot finish (the host stopped reading and the request
/// is larger than both ends' socket buffers) ends the host's connection at the call's
/// deadline, this computer's server gets its answer by then, and the call is never written
/// again once the host is back.
///
/// Unix only: a Windows nonblocking send copies the whole request into the socket's buffer
/// however large it is, so the write finishes without the host reading and there is no
/// stall to test there (#403's Windows CI run). Linux and macOS block once the send and
/// receive buffers are full.
#[cfg(unix)]
#[tokio::test]
async fn a_relayed_write_the_host_never_reads_ends_its_connection_at_the_deadline_and_is_not_replayed()
 {
    const METHOD: &str = "com.superlogical.terminal.write";
    // Far more than the kernel buffers on both ends of a loopback connection (the host's
    // receive buffer is clamped; macOS grows a send buffer to 4 MiB by default), and under the
    // home client's 16 MiB frame limit.
    const DATA_BYTES: usize = 12 << 20;
    let mut home = Fake::start(&["client.action", "client.reply"]).await;
    let mut host = Stalling::start(&[METHOD]).await;
    let home_worker = HostConnection::spawn(home.endpoint.clone(), None, None, None, false, None);
    let host_worker = HostConnection::spawn(host.endpoint.clone(), None, None, None, false, None);
    connected(&home_worker).await;
    connected(&host_worker).await;
    host.settle(Duration::from_millis(300)).await;

    let mut request = rexrs::api::client::Action::new("paste").origin("key");
    request.session_id = Some(SESSION.into());
    request.block_id = Some(BLOCK.into());
    host_worker
        .commands
        .send(HostCommand::HomeAction(Box::new(relay::HomeAction {
            generation: 1,
            epoch: epoch(&host_worker),
            request,
            window: ActionWindow::Session,
            home: relay::HomeHost {
                commands: home_worker.commands.clone(),
                epoch: epoch(&home_worker),
                name: "devbox".into(),
            },
        })))
        .unwrap();
    let action = home.next("client.action").await;
    let token = action["payload"]["servers"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = epoch(&host_worker);
    host.stall().await;

    let args = json!({"session_id": SESSION, "block_id": BLOCK, "data": "x".repeat(DATA_BYTES)});
    let asked = std::time::Instant::now();
    home.call(&token, "1", METHOD, Some(args));

    // The host's connection ends at the call's deadline, and this computer's server has its
    // answer by then; each is timed when it happens. The host's end and this computer's
    // timer share that deadline, so the answer is the timeout or the connection ending,
    // whichever this computer's worker sees first; both say the call may have run.
    let margin = Duration::from_secs(3);
    let disconnected = async {
        while {
            let m = host_worker.model.lock().unwrap();
            m.connected && m.connection_epoch == before
        } {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        asked.elapsed()
    };
    let answered = async {
        let reply = reply_to(&mut home, "1").await;
        (reply, asked.elapsed())
    };
    let window = (relay::CALL_TIMEOUT + margin).saturating_sub(asked.elapsed());
    let (dropped, (reply, answered)) =
        tokio::time::timeout(window, async { tokio::join!(disconnected, answered) })
            .await
            .expect("the host is disconnected and the call answered once its deadline passes");
    for (what, at) in [("disconnected", dropped), ("answered", answered)] {
        assert!(
            at >= relay::CALL_TIMEOUT - Duration::from_millis(200)
                && at < relay::CALL_TIMEOUT + margin,
            "{what} at {at:?}"
        );
    }
    let status = host_worker.model.lock().unwrap().status.clone();
    assert!(
        status.contains("relayed call write timed out; it was not retried"),
        "{status}"
    );
    let code = reply["error"]["code"].as_str().unwrap();
    assert!(["timeout", "unavailable"].contains(&code), "{reply}");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("may have run"),
        "{reply}"
    );
    assert!(reply.get("result").is_none(), "{reply}");

    // The host comes back; the call is not written on the new connection, and the action
    // can make no more calls there.
    until(&host_worker, "the host's reconnect", |m| {
        m.connected && m.connection_epoch > before
    })
    .await;
    host.settle(Duration::from_millis(300)).await;
    home.call(
        &token,
        "2",
        METHOD,
        Some(json!({"session_id": SESSION, "block_id": BLOCK})),
    );
    let reply = reply_to(&mut home, "2").await;
    assert_eq!(reply["error"]["code"], "refused", "{reply}");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no longer waiting"),
        "{reply}"
    );
    home.answer(&action, json!({"client_actions": []}));
    host.quiet_for(Duration::from_millis(500)).await;
    assert!(
        !host.methods().iter().any(|m| m == METHOD),
        "the call reached the host: {:?}",
        host.methods()
    );
    home.quiet(
        "this computer's server got a second answer",
        Duration::from_millis(300),
    )
    .await;
    assert_eq!(
        home.methods()
            .iter()
            .filter(|m| *m == "client.action")
            .count(),
        1,
        "the action was not sent again"
    );
}

#[tokio::test]
async fn a_same_host_action_still_sends_neither_servers_nor_server() {
    let mut host = Fake::start(&["client.action"]).await;
    let worker = HostConnection::spawn(host.endpoint.clone(), None, None, None, false, None);
    connected(&worker).await;
    let mut request = rexrs::api::client::Action::new("where").origin("key");
    request.session_id = Some(SESSION.into());
    request.block_id = Some(BLOCK.into());
    worker
        .commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(request),
            window: ActionWindow::Session,
        })
        .unwrap();
    let action = host.next("client.action").await;
    assert_eq!(
        action["payload"],
        json!({"action": "where", "origin": "key", "session_id": SESSION, "block_id": BLOCK})
    );
    host.answer(&action, json!({}));
}
