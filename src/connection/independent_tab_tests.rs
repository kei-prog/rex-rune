//! This client's own tab per session (#237) on the production host worker, against a small
//! fake Rex server that keeps sessions, tabs and an active tab, and lets a second client
//! change them underneath.
use super::*;

const S: &str = SESSION;
const R: &str = OTHER;

#[derive(Clone)]
struct Tab {
    id: String,
    blocks: Vec<String>,
    focused: Option<String>,
}

#[derive(Clone)]
struct Sess {
    id: String,
    tabs: Vec<Tab>,
    active: Option<String>,
    revision: u64,
}

enum Closed {
    Tab(String, usize, Tab),
    Session(usize, Sess),
}

/// A request as it arrived, with the server's active tab in its session at that moment.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    payload: Value,
    active: Option<String>,
}

#[derive(Default)]
struct Fake {
    sessions: Vec<Sess>,
    seq: u64,
    closed: Vec<Closed>,
    log: Vec<Seen>,
    next: u32,
    /// Another client opens and focuses a tab just before a `session.new_window` reply.
    interleave: bool,
    /// Consecutive visits to the same session and tab count once.
    visits: Vec<(String, String)>,
    /// Override the recorded target for tests that start mid-history.
    history: Option<(String, String)>,
    /// The tab a config `client.action` focuses, as a Lua action may.
    action_switch: Option<String>,
    /// Refuse `session.focus_window`, as for a tab that just closed.
    refuse_focus: bool,
    /// Accept `session.focus_window` but leave the active tab, as when another client
    /// switches it straight back.
    focus_undone: bool,
    /// Another client focuses this tab while a `session.move_block` is handled.
    switch_on_move: Option<String>,
    /// Destroy the session right after `session.focus_block` succeeds, before the view read.
    destroy_after_focus_block: bool,
    /// Return this API error on the next `session.attach` / `session.view` read.
    fail_view_read: Option<&'static str>,
}

fn tab(id: &str, blocks: &[&str]) -> Tab {
    Tab {
        id: id.into(),
        blocks: blocks.iter().map(|b| (*b).into()).collect(),
        focused: blocks.first().map(|b| (*b).into()),
    }
}

fn layout(blocks: &[String]) -> Value {
    match blocks {
        [] => Value::Null,
        [one] => json!({"block_id": one}),
        [first, rest @ ..] => json!({"split": {"direction": "horizontal", "ratio": 0.5,
            "before": {"block_id": first}, "after": layout(rest)}}),
    }
}

type Reply = std::result::Result<Value, &'static str>;

impl Fake {
    fn with(sessions: Vec<(&str, Vec<Tab>, &str)>) -> Self {
        Self {
            sessions: sessions
                .into_iter()
                .map(|(id, tabs, active)| Sess {
                    id: id.into(),
                    tabs,
                    active: Some(active.into()),
                    revision: 1,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn session(&mut self, id: &str) -> Option<&mut Sess> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    fn view(&self, id: &str) -> Value {
        let s = self.sessions.iter().find(|s| s.id == id).unwrap();
        json!({
            "session_id": s.id, "label": s.id, "revision": s.revision,
            "active_window_id": s.active,
            "windows": s.tabs.iter().map(|t| json!({
                "window_id": t.id, "label": t.id, "focused_block_id": t.focused,
                "layers": if t.blocks.is_empty() { json!([]) } else { json!([{
                    "kind": "tiled", "bounds": [0, 0, 1, 1], "layout": layout(&t.blocks),
                    "blocks": t.blocks.iter().map(|b| json!({"block_id": b,
                        "creator_name": activity::TERMINAL})).collect::<Vec<_>>(),
                }]) },
            })).collect::<Vec<_>>(),
        })
    }

    fn listed(&self) -> Value {
        json!(
            self.sessions
                .iter()
                .map(|s| json!({"session_id": s.id, "label": s.id}))
                .collect::<Vec<_>>()
        )
    }

    /// The session's layout changed: a new revision and its event.
    fn changed(&mut self, id: &str) -> Value {
        self.seq += 1;
        let s = self.session(id).unwrap();
        s.revision += 1;
        let revision = s.revision;
        json!({"type": "event", "seq": self.seq, "payload": {"type": "session_event",
            "payload": {"session_id": id, "event": {"type": "session_view_changed",
            "payload": {"revision": revision}}}}})
    }

    fn focus(
        &mut self,
        session: &str,
        window: &str,
    ) -> std::result::Result<Vec<Value>, &'static str> {
        let s = self.session(session).ok_or("session_not_found")?;
        if !s.tabs.iter().any(|t| t.id == window) {
            return Err("conflict");
        }
        if s.active.as_deref() == Some(window) {
            return Ok(vec![]);
        }
        s.active = Some(window.into());
        Ok(vec![self.changed(session)])
    }

    fn new_tab(&mut self, session: &str, focus: bool) -> (String, Vec<Value>) {
        self.next += 1;
        let id = format!("n{}", self.next);
        let block = format!("block:{id}");
        let s = self.session(session).unwrap();
        s.tabs.push(tab(&id, &[&block]));
        if focus {
            s.active = Some(id.clone());
        }
        (id, vec![self.changed(session)])
    }

    /// Close a tab; the one now at its place, or the last, becomes active if it was.
    fn close(&mut self, session: &str, window: &str) -> Vec<Value> {
        let s = self.session(session).unwrap();
        let index = s.tabs.iter().position(|t| t.id == window).unwrap();
        let closed = s.tabs.remove(index);
        if s.active.as_deref() == Some(window) {
            s.active = s
                .tabs
                .get(index.min(s.tabs.len() - 1))
                .map(|t| t.id.clone());
        }
        self.closed.push(Closed::Tab(session.into(), index, closed));
        vec![self.changed(session)]
    }

    fn record_visit(&mut self, session: &str) {
        let Some(window) = self.session(session).unwrap().active.clone() else {
            return;
        };
        let visit = (session.to_owned(), window);
        if self.visits.last() != Some(&visit) {
            self.visits.push(visit);
        }
    }

    fn handle(&mut self, method: &str, payload: &Value) -> (Reply, Vec<Value>) {
        let session = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let active = self
            .sessions
            .iter()
            .find(|s| s.id == session)
            .and_then(|s| s.active.clone());
        self.log.push(Seen {
            method: method.into(),
            payload: payload.clone(),
            active,
        });
        let exists = self.sessions.iter().any(|s| s.id == session);
        match method {
            "session.bootstrap" => {
                let mut boot = serde_json::to_value(boot()).unwrap();
                boot["attach_all"]["sessions"] = self.listed();
                match payload["attach_session_ids"].as_array() {
                    Some(ids) => {
                        boot["selected_session"] = Value::Null;
                        boot["attached_sessions"] = json!(
                            ids.iter()
                                .filter_map(Value::as_str)
                                .filter(|id| self.sessions.iter().any(|s| s.id == *id))
                                .map(|id| json!({"session": {"session_id": id, "label": id},
                                    "view": self.view(id)}))
                                .collect::<Vec<_>>()
                        );
                    }
                    None => {
                        let id = self.sessions[0].id.clone();
                        boot["selected_session"] = json!({"session": {"session_id": id,
                            "label": id}, "view": self.view(&id)});
                    }
                }
                (Ok(boot), vec![])
            }
            "session.attach_all" => (Ok(json!({"sessions": self.listed()})), vec![]),
            "session.attach" | "session.view" if self.fail_view_read.is_some() => {
                (Err(self.fail_view_read.take().unwrap()), vec![])
            }
            "session.attach" | "session.view" if !exists => (Err("session_not_found"), vec![]),
            "session.attach" => (
                Ok(json!({"client_id": "client:test", "view": self.view(&session)})),
                vec![],
            ),
            "session.view" => {
                self.record_visit(&session);
                (Ok(self.view(&session)), vec![])
            }
            "session.focus_window" if self.refuse_focus => (Err("conflict"), vec![]),
            "session.focus_window" if self.focus_undone => {
                (Ok(json!({})), vec![self.changed(&session)])
            }
            "session.focus_window" => {
                let events = match self.focus(&session, payload["window_id"].as_str().unwrap()) {
                    Ok(events) => events,
                    Err(code) => return (Err(code), vec![]),
                };
                self.record_visit(&session);
                let revision = self.session(&session).unwrap().revision;
                (Ok(json!({"revision": revision})), events)
            }
            "session.new_window" => {
                let mut events = Vec::new();
                if self.interleave {
                    events.extend(self.new_tab(&session, true).1);
                }
                let (id, more) = self.new_tab(&session, payload["focus"] != json!(false));
                events.extend(more);
                if self.interleave {
                    events.extend(self.new_tab(&session, true).1);
                }
                let revision = self.session(&session).unwrap().revision;
                (
                    Ok(
                        json!({"window_id": id, "block_ids": [format!("block:{id}")],
                        "revision": revision}),
                    ),
                    events,
                )
            }
            "session.close_window" => {
                let events = self.close(&session, payload["window_id"].as_str().unwrap());
                (Ok(json!({})), events)
            }
            "session.destroy" => {
                let index = self.sessions.iter().position(|s| s.id == session).unwrap();
                let gone = self.sessions.remove(index);
                self.closed.push(Closed::Session(index, gone));
                self.seq += 1;
                let event = json!({"type": "event", "seq": self.seq, "payload": {
                    "type": "session_destroyed", "payload": {"session_id": session}}});
                (Ok(json!({})), vec![event])
            }
            "client.undo_close" => match self.closed.pop() {
                Some(Closed::Tab(session, index, tab)) => {
                    let id = tab.id.clone();
                    let s = self.session(&session).unwrap();
                    s.tabs.insert(index.min(s.tabs.len()), tab);
                    s.active = Some(id.clone());
                    let events = vec![self.changed(&session)];
                    (Ok(json!({"session_id": session, "window_id": id})), events)
                }
                Some(Closed::Session(index, s)) => {
                    let id = s.id.clone();
                    self.sessions.insert(index, s);
                    (Ok(json!({"session_id": id})), vec![])
                }
                None => (Err("not_found"), vec![]),
            },
            "session.focus_next_window" | "session.focus_previous_window" => {
                let s = self.session(&session).unwrap();
                let at = s
                    .tabs
                    .iter()
                    .position(|t| Some(&t.id) == s.active.as_ref())
                    .unwrap();
                let to = if method.ends_with("next_window") {
                    (at + 1).min(s.tabs.len() - 1)
                } else {
                    at.saturating_sub(1)
                };
                s.active = Some(s.tabs[to].id.clone());
                (Ok(json!({})), vec![self.changed(&session)])
            }
            "session.focus_block" => {
                let block = payload["block_id"].as_str().unwrap();
                let s = self.session(&session).unwrap();
                let window = s.tabs.iter().find(|t| t.blocks.iter().any(|b| b == block));
                s.active = window.map(|t| t.id.clone());
                let events = vec![self.changed(&session)];
                if self.destroy_after_focus_block {
                    self.destroy_after_focus_block = false;
                    self.sessions.retain(|s| s.id != session);
                }
                (Ok(json!({})), events)
            }
            // The moved block goes beside its anchor. Moving the active tab's focused pane
            // takes the active tab with it; any other pane leaves it.
            "session.move_block" => {
                let block = payload["block_id"].as_str().unwrap().to_owned();
                let anchor = payload["anchor_block_id"].as_str().unwrap();
                let s = self.session(&session).unwrap();
                let from = s
                    .tabs
                    .iter()
                    .position(|t| t.blocks.contains(&block))
                    .unwrap();
                let to = s
                    .tabs
                    .iter()
                    .position(|t| t.blocks.iter().any(|b| b == anchor))
                    .unwrap();
                let focused = s.active.as_ref() == Some(&s.tabs[from].id)
                    && s.tabs[from].focused.as_ref() == Some(&block);
                s.tabs[from].blocks.retain(|b| *b != block);
                s.tabs[from].focused = s.tabs[from].blocks.first().cloned();
                s.tabs[to].blocks.push(block);
                if focused {
                    s.active = Some(s.tabs[to].id.clone());
                }
                if let Some(window) = self.switch_on_move.take() {
                    self.session(&session).unwrap().active = Some(window);
                }
                (Ok(json!({})), vec![self.changed(&session)])
            }
            "focus_history.reverse" => {
                let Some((session, window)) = self
                    .history
                    .clone()
                    .or_else(|| self.visits.iter().rev().nth(1).cloned())
                else {
                    return (Ok(json!({"reversed": false})), vec![]);
                };
                let events = self.focus(&session, &window).unwrap();
                (
                    Ok(json!({"reversed": true, "cursor": 1, "session_id": session,
                        "window_id": window})),
                    events,
                )
            }
            "client.action" => {
                let mut events = Vec::new();
                if let Some(window) = self.action_switch.take() {
                    events = self.focus(&session, &window).unwrap();
                }
                (Ok(json!({"client_actions": []})), events)
            }
            "data.connect" => (Err("not_found"), vec![]),
            _ => (Ok(json!({})), vec![]),
        }
    }

    fn count(&self, method: &str) -> usize {
        self.log.iter().filter(|s| s.method == method).count()
    }
}

type Act = Box<dyn FnOnce(&mut Fake) -> Vec<Value> + Send>;

enum Other {
    /// Change the state, send the events, then say so.
    Act(Act, tokio::sync::oneshot::Sender<()>),
    Hang,
}

/// The fake server and its second client.
struct Server {
    fake: Arc<Mutex<Fake>>,
    other: tokio::sync::mpsc::UnboundedSender<Other>,
    task: tokio::task::JoinHandle<()>,
    endpoint: String,
}

impl Server {
    async fn start(fake: Fake) -> Self {
        Self::start_at(fake, 21).await
    }

    async fn start_at(fake: Fake, api: u32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let fake = Arc::new(Mutex::new(fake));
        let (other, mut acts) = tokio::sync::mpsc::unbounded_channel();
        let shared = fake.clone();
        let task = tokio::spawn(async move {
            loop {
                let mut ws = accept(&listener, "rex.control.v1").await;
                welcome(&mut ws, api).await;
                loop {
                    tokio::select! {
                        message = ws.next() => {
                            let text = match message {
                                Some(Ok(Message::Text(text))) => text,
                                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                                Some(Ok(_)) => continue,
                            };
                            let request: Value = serde_json::from_str(&text).unwrap();
                            let method = request["method"].as_str().unwrap_or_default().to_owned();
                            let (result, events) = shared.lock().unwrap().handle(&method, &request["payload"]);
                            let seq = shared.lock().unwrap().seq;
                            let response = match result {
                                Ok(payload) => json!({"type": "response", "id": request["id"],
                                    "seq": seq, "payload": payload}),
                                Err(code) => json!({"type": "response", "id": request["id"],
                                    "error": {"code": code, "message": "fake refusal",
                                    "status": if code == "conflict" { 409 } else { 404 }}}),
                            };
                            send(&mut ws, response).await;
                            for event in events {
                                send(&mut ws, event).await;
                            }
                        }
                        act = acts.recv() => match act {
                            Some(Other::Act(act, done)) => {
                                let events = act(&mut shared.lock().unwrap());
                                for event in events {
                                    send(&mut ws, event).await;
                                }
                                let _ = done.send(());
                            }
                            Some(Other::Hang) => break,
                            None => return,
                        },
                    }
                }
            }
        });
        Self {
            fake,
            other,
            task,
            endpoint,
        }
    }

    /// What another client does: changes the server's state and its events go out.
    async fn other(&self, act: impl FnOnce(&mut Fake) -> Vec<Value> + Send + 'static) {
        let (done, sent) = tokio::sync::oneshot::channel();
        self.other.send(Other::Act(Box::new(act), done)).unwrap();
        sent.await.unwrap();
    }

    fn with<T>(&self, read: impl FnOnce(&mut Fake) -> T) -> T {
        read(&mut self.fake.lock().unwrap())
    }

    fn spawn(&self, visible: bool) -> HostConnection {
        HostConnection::spawn(self.endpoint.clone(), None, None, None, visible, None)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn tab_of(m: &HostModel, session: &str) -> Option<String> {
    m.active_window_id(session).map(str::to_owned)
}

/// The tab this client shows in `session` once its view has `revision`.
async fn shown(host: &HostConnection, session: &str, revision: u64) -> Option<String> {
    until(host, |m| {
        m.views.get(session).is_some_and(|v| v.revision >= revision)
    })
    .await;
    tab_of(&host.model.lock().unwrap(), session)
}

fn revision(server: &Server, session: &str) -> u64 {
    server.with(|f| f.session(session).unwrap().revision)
}

async fn navigated(host: &HostConnection, id: u64, session: &str, window: Option<&str>) {
    host.commands
        .send(HostCommand::Navigate {
            id,
            epoch: None,
            deadline: Instant::now() + Duration::from_secs(8),
            session: session.into(),
            window: window.map(str::to_owned),
            claim: false,
            focus_generation: None,
            size: None,
        })
        .unwrap();
    until(host, |m| m.navigation_result == Some((id, true))).await;
}

fn request(host: &HostConnection, method: &str, mut payload: Value) {
    payload["session_id"] = json!(payload["session_id"].as_str().unwrap_or(S));
    host.commands
        .send(HostCommand::Request {
            method: method.into(),
            payload,
        })
        .unwrap();
}

/// Wait until the fake has seen `count` requests of `method`, then for the worker's follow-up.
async fn served(server: &Server, host: &HostConnection, method: &str, count: usize) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while server.with(|f| f.count(method)) < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{method} #{count} never arrived"));
    // A refresh ends every request; wait for the view the fake has now.
    let revision = revision(server, S);
    until(host, |m| {
        m.views.get(S).is_none_or(|v| v.revision >= revision)
    })
    .await;
}

fn sent_after(server: &Server, from: usize) -> Vec<Seen> {
    server.with(|f| f.log[from..].to_vec())
}

fn log_len(server: &Server) -> usize {
    server.with(|f| f.log.len())
}

fn navigation_rpcs(server: &Server, from: usize, session: &str) -> Vec<String> {
    sent_after(server, from)
        .into_iter()
        .filter(|s| s.payload["session_id"] == session)
        .map(|s| s.method)
        .collect()
}

/// A switch opens its panes in one round trip after the attach: it takes them (as the UI would
/// right after), sizes a lone pane to the grid the UI gives it, then fetches their tickets, so
/// the first snapshot comes at that size.
#[tokio::test]
async fn a_switch_claims_sizes_and_fetches_tickets_for_its_panes_in_one_go() {
    for (claim, size) in [(true, Some((100, 30, 9, 18))), (false, None)] {
        let server = Server::start(Fake::with(vec![
            (S, vec![tab("t", &[])], "t"),
            (R, vec![tab("r", &["block:r1"])], "r"),
        ]))
        .await;
        let host = server.spawn(false);
        connected(&host).await;
        let from = log_len(&server);
        host.commands
            .send(HostCommand::Navigate {
                id: 1,
                epoch: Some(host.model.lock().unwrap().connection_epoch),
                deadline: Instant::now() + Duration::from_secs(8),
                session: R.into(),
                window: None,
                claim,
                focus_generation: None,
                size,
            })
            .unwrap();
        until(&host, |m| m.navigation_result == Some((1, true))).await;
        let seen = sent_after(&server, from);
        let methods = navigation_rpcs(&server, from, R);
        let at = |method: &str| methods.iter().position(|m| m == method);
        assert!(at("session.attach") < at("data.connect"), "{methods:?}");
        let ticket = seen.iter().find(|s| s.method == "data.connect").unwrap();
        assert_eq!(ticket.payload["block_id"], "block:r1");
        if !claim {
            assert_eq!(at("session.own_block"), None, "{methods:?}");
            assert_eq!(at("com.superlogical.terminal.resize"), None, "{methods:?}");
            continue;
        }
        let own = seen
            .iter()
            .find(|s| s.method == "session.own_block")
            .unwrap();
        assert_eq!(own.payload["block_ids"], json!(["block:r1"]));
        assert_eq!(own.payload["mode"], "take");
        let resize = seen
            .iter()
            .find(|s| s.method == "com.superlogical.terminal.resize")
            .unwrap();
        assert_eq!(resize.payload["block_id"], "block:r1");
        assert_eq!(
            (
                &resize.payload["args"]["columns"],
                &resize.payload["args"]["rows"]
            ),
            (&json!(100), &json!(30))
        );
        assert!(
            at("session.attach") < at("session.own_block"),
            "{methods:?}"
        );
        assert!(at("session.own_block") < at("com.superlogical.terminal.resize"));
        assert!(at("com.superlogical.terminal.resize") < at("data.connect"));
    }
}

/// A `Navigate` carrying an older connection epoch is rejected before `attach`, `predial`, or
/// any pipelined `bring_up` request can run on the new connection.
#[tokio::test]
async fn stale_epoch_navigation_is_rejected_without_pipelined_requests() {
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t", &[])], "t"),
        (R, vec![tab("r", &["block:r1"])], "r"),
    ]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    let live_epoch = host.model.lock().unwrap().connection_epoch;
    let from = log_len(&server);
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(live_epoch.saturating_sub(1)),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, false))).await;
    let methods = navigation_rpcs(&server, from, R);
    for forbidden in [
        "session.attach",
        "session.own_block",
        "com.superlogical.terminal.resize",
        "data.connect",
    ] {
        assert!(
            !methods.iter().any(|m| m == forbidden),
            "stale epoch Navigate must not send {forbidden}: {methods:?}"
        );
    }
    assert_eq!(host.model.lock().unwrap().selected.as_deref(), Some(S));
}

/// `bring_up` never resizes a multi-pane split or claims in workspace-slot mode, and a
/// background prefetch/view fetch never claims, resizes, or opens data tickets.
#[tokio::test]
async fn bring_up_never_resizes_split_or_workspace_slot_and_prefetch_never_claims() {
    // 1. Multi-pane split: claims both panes and fetches both tickets, sends zero resize.
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t", &[])], "t"),
        (R, vec![tab("r", &["block:r1", "block:r2"])], "r"),
    ]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    let from = log_len(&server);
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(host.model.lock().unwrap().connection_epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, true))).await;
    let methods = navigation_rpcs(&server, from, R);
    assert!(methods.iter().any(|m| m == "session.own_block"));
    assert!(
        !methods
            .iter()
            .any(|m| m == "com.superlogical.terminal.resize"),
        "a split tab must not receive the single-pane size guess: {methods:?}"
    );
    drop(host);

    // 2. Workspace slot mode (`VisibleWindows` active): `bring_up` refuses `claim: true` and `size`.
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t", &[])], "t"),
        (R, vec![tab("r", &["block:r1"])], "r"),
    ]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(vec![
            VisibleWindow {
                session: S.into(),
                window: Some("t".into()),
            },
        ])))
        .unwrap();
    until(&host, |m| !m.visible_windows.is_empty()).await;
    let from = log_len(&server);
    host.commands
        .send(HostCommand::Navigate {
            id: 2,
            epoch: Some(host.model.lock().unwrap().connection_epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((2, true))).await;
    let methods = navigation_rpcs(&server, from, R);
    assert!(
        !methods.iter().any(|m| m == "session.own_block"),
        "workspace slots must never take ownership in bring_up: {methods:?}"
    );
    assert!(
        !methods
            .iter()
            .any(|m| m == "com.superlogical.terminal.resize"),
        "workspace slots must never resize in bring_up: {methods:?}"
    );
    drop(host);

    // 3. Background `FetchView` / `PrefetchViews` never claims, resizes, or fetches tickets.
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t", &[])], "t"),
        (R, vec![tab("r", &["block:r1"])], "r"),
    ]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::FetchView {
            id: 9,
            epoch,
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
        })
        .unwrap();
    until(&host, |m| m.views.contains_key(R)).await;
    let methods = navigation_rpcs(&server, 0, R);
    assert!(
        methods.iter().any(|m| m == "session.view"),
        "background view read uses session.view: {methods:?}"
    );
    for forbidden in [
        "session.attach",
        "session.own_block",
        "com.superlogical.terminal.resize",
        "data.connect",
    ] {
        assert!(
            !methods.iter().any(|m| m == forbidden),
            "background view fetch must never send {forbidden}: {methods:?}"
        );
    }
}

/// When earlier detached replies in `bring_up` error or arrive after the final awaited
/// `data.connect`, the switch still completes and each missed step falls back to the normal path:
/// owner stays un-updated (for `claim_visible`), missing tickets fall back to `HostCommand::Ticket`,
/// and failed theme declarations fall back to `declare_themes`.
#[tokio::test]
async fn bring_up_falls_back_when_detached_replies_error_or_arrive_late() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let fallback_ticket_seen = Arc::new(tokio::sync::Notify::new());
    let fallback_theme_seen = Arc::new(tokio::sync::Notify::new());
    let ticket_notify = fallback_ticket_seen.clone();
    let theme_notify = fallback_theme_seen.clone();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 37).await;
        let mut seq = 1u64;
        let mut held_r1_ticket: Option<Value> = None;
        let mut r1_ticket_requests = 0usize;
        let mut theme_requests = 0usize;
        let r_view = || {
            json!({
                "session_id": R,
                "label": R,
                "revision": 1,
                "active_window_id": "r",
                "windows": [{
                    "window_id": "r",
                    "label": "r",
                    "focused_block_id": "block:r1",
                    "layers": [{
                        "kind": "tiled",
                        "bounds": [0, 0, 1, 1],
                        "layout": {"type": "split", "direction": "horizontal", "ratio": 0.5,
                            "first": {"type": "leaf", "block_id": "block:r1"},
                            "second": {"type": "leaf", "block_id": "block:r2"}},
                        "blocks": [
                            {"block_id": "block:r1", "creator_name": activity::TERMINAL, "owner": "other"},
                            {"block_id": "block:r2", "creator_name": activity::TERMINAL},
                        ]
                    }]
                }]
            })
        };
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let req: Value = serde_json::from_str(&text).unwrap();
            let method = req["method"].as_str().unwrap_or_default();
            seq += 1;
            match method {
                "session.bootstrap" => {
                    let mut b = serde_json::to_value(boot()).unwrap();
                    b["attach_all"]["sessions"] = json!([
                        {"session_id": S, "label": S},
                        {"session_id": R, "label": R},
                    ]);
                    reply(&mut ws, &req, seq, b).await;
                }
                "session.attach" if req["payload"]["session_id"] == R => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"client_id": "client:test", "view": r_view()}),
                    )
                    .await;
                }
                "session.view" => {
                    reply(&mut ws, &req, seq, r_view()).await;
                }
                "session.own_block" => {
                    send(
                        &mut ws,
                        json!({"type": "response", "id": req["id"], "seq": seq,
                            "error": {"code": "conflict", "status": 409, "message": "busy"}}),
                    )
                    .await;
                }
                "com.superlogical.terminal.set_theme" => {
                    theme_requests += 1;
                    if theme_requests == 1 {
                        // First (pipelined) attempt fails with an API error.
                        send(
                            &mut ws,
                            json!({"type": "response", "id": req["id"], "seq": seq,
                                "error": {"code": "conflict", "status": 409, "message": "try again"}}),
                        )
                        .await;
                    } else {
                        // Fallback `declare_themes` retries and succeeds.
                        reply(&mut ws, &req, seq, json!({})).await;
                        theme_notify.notify_one();
                    }
                }
                "data.connect" if req["payload"]["block_id"] == "block:r1" => {
                    r1_ticket_requests += 1;
                    if r1_ticket_requests == 1 {
                        // Hold the detached reply until after `block:r2`'s awaited reply so
                        // `bring_up`'s `try_recv()` sees it missing.
                        held_r1_ticket = Some(req);
                    } else {
                        reply(
                            &mut ws,
                            &req,
                            seq,
                            json!({"ticket": "fallback-r1", "expires_in_ms": 30_000}),
                        )
                        .await;
                        ticket_notify.notify_one();
                    }
                }
                "data.connect" if req["payload"]["block_id"] == "block:r2" => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"ticket": "early-r2", "expires_in_ms": 30_000}),
                    )
                    .await;
                    if let Some(late) = held_r1_ticket.take() {
                        seq += 1;
                        reply(
                            &mut ws,
                            &late,
                            seq,
                            json!({"ticket": "late-r1", "expires_in_ms": 30_000}),
                        )
                        .await;
                    }
                }
                _ => reply(&mut ws, &req, seq, json!({})).await,
            }
        }
    });

    let mut theme = SetTheme::new();
    theme.background = Some("#001528".into());
    let host = HostConnection::spawn(endpoint, None, None, None, true, Some(theme));
    connected(&host).await;
    // Plant an already-expired early ticket to confirm `bring_up` prunes expired entries before extend.
    host.model.lock().unwrap().early_tickets.insert(
        "block:expired".into(),
        (
            "old".into(),
            Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
        ),
    );
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: None,
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, true))).await;

    // 1. Failed `own_block` left `block:r1`'s owner as "other" and `block:r2` unowned, exposed
    //    `ClaimOutcome::Refused` and `bring_up_claimed`, pruned expired tickets, and left `early_sizes` empty.
    {
        let m = host.model.lock().unwrap();
        let blocks = &m.views[R].windows[0].layers[0].blocks;
        assert_eq!(blocks[0].owner.as_deref(), Some("other"));
        assert_eq!(blocks[1].owner.as_deref(), None);
        assert!(
            !m.early_tickets.contains_key("block:expired"),
            "expired early_tickets entry must be pruned before extend"
        );
        assert!(m.early_sizes.is_empty());
        assert!(m.claim_results.iter().any(|r| {
            r.epoch == epoch
                && r.outcome == ClaimOutcome::Refused
                && r.blocks == vec!["block:r1", "block:r2"]
        }));
        assert!(m.bring_up_claimed.iter().any(|c| {
            c.epoch == epoch
                && c.session == R
                && c.window.as_deref() == Some("r")
                && c.blocks == vec!["block:r1", "block:r2"]
        }));
    }

    // 2. Missing detached `data.connect` for `block:r1` fell back to `HostCommand::Ticket`.
    tokio::time::timeout(Duration::from_secs(5), fallback_ticket_seen.notified())
        .await
        .expect("block:r1 should fall back to asking for its own data.connect ticket");

    // 3. Failed pipelined `SetTheme` was not recorded in `state.themed`, so `declare_themes`
    //    fell back and declared the theme on the unowned block.
    tokio::time::timeout(Duration::from_secs(5), fallback_theme_seen.notified())
        .await
        .expect("failed pipelined SetTheme should fall back to declare_themes");
    until(&host, |m| m.theme_declared).await;
    drop(host);
    server.abort();
}

/// If the control connection drops during `bring_up`'s awaited `data.connect`, navigation fails
/// instead of reporting success on a dead socket, and `early_tickets` are cleared.
#[tokio::test]
async fn bring_up_propagates_transport_drop_instead_of_reporting_success() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let dropped_on_connect = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dropped_flag = dropped_on_connect.clone();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 37).await;
        let mut seq = 1u64;
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let req: Value = serde_json::from_str(&text).unwrap();
            let method = req["method"].as_str().unwrap_or_default();
            seq += 1;
            match method {
                "session.bootstrap" => {
                    let mut b = serde_json::to_value(boot()).unwrap();
                    b["attach_all"]["sessions"] = json!([
                        {"session_id": S, "label": S},
                        {"session_id": R, "label": R},
                    ]);
                    reply(&mut ws, &req, seq, b).await;
                }
                "session.attach" if req["payload"]["session_id"] == R => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"client_id": "client:test", "view": {
                            "session_id": R,
                            "label": R,
                            "revision": 1,
                            "active_window_id": "r",
                            "windows": [{
                                "window_id": "r",
                                "label": "r",
                                "focused_block_id": "block:r1",
                                "layers": [{
                                    "kind": "tiled",
                                    "bounds": [0, 0, 1, 1],
                                    "layout": {"type": "leaf", "block_id": "block:r1"},
                                    "blocks": [{"block_id": "block:r1", "creator_name": activity::TERMINAL}]
                                }]
                            }]
                        }}),
                    )
                    .await;
                }
                "data.connect" => {
                    // Drop the control socket mid-`bring_up`.
                    dropped_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    drop(ws);
                    return;
                }
                _ => reply(&mut ws, &req, seq, json!({})).await,
            }
        }
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, false))).await;
    assert!(
        dropped_on_connect.load(std::sync::atomic::Ordering::SeqCst),
        "failure must come from transport drop during bring_up's data.connect"
    );
    {
        let m = host.model.lock().unwrap();
        assert_eq!(m.selected.as_deref(), Some(S));
        assert!(m.early_tickets.is_empty());
        assert!(m.early_sizes.is_empty());
    }
    drop(host);
    let _ = server.await;
}

/// A queued `Navigate` blocked behind an earlier request must not send `session.own_block` or
/// `com.superlogical.terminal.resize` if the window loses focus before `bring_up` runs.
#[tokio::test]
async fn queued_navigate_skips_claim_and_resize_after_window_loses_focus() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (claim_seen_tx, claim_seen_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let seen_methods = Arc::new(Mutex::new(Vec::<String>::new()));
    let methods_log = seen_methods.clone();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 37).await;
        let mut seq = 1u64;
        let mut claim_seen = Some(claim_seen_tx);
        let mut release = Some(release_rx);
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let req: Value = serde_json::from_str(&text).unwrap();
            let method = req["method"].as_str().unwrap_or_default().to_owned();
            seq += 1;
            if req["payload"]["session_id"] == R {
                methods_log.lock().unwrap().push(method.clone());
            }
            match method.as_str() {
                "session.bootstrap" => {
                    let mut b = serde_json::to_value(boot()).unwrap();
                    b["attach_all"]["sessions"] = json!([
                        {"session_id": S, "label": S},
                        {"session_id": R, "label": R},
                    ]);
                    reply(&mut ws, &req, seq, b).await;
                }
                "session.own_block" if req["payload"]["session_id"] == S => {
                    if let Some(tx) = claim_seen.take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = release.take() {
                        let _ = rx.await;
                    }
                    reply(&mut ws, &req, seq, json!({"blocks": []})).await;
                }
                "session.attach" if req["payload"]["session_id"] == R => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"client_id": "client:test", "view": {
                            "session_id": R,
                            "label": R,
                            "revision": 1,
                            "active_window_id": "r",
                            "windows": [{
                                "window_id": "r",
                                "label": "r",
                                "focused_block_id": "block:r1",
                                "layers": [{
                                    "kind": "tiled",
                                    "bounds": [0, 0, 1, 1],
                                    "layout": {"type": "leaf", "block_id": "block:r1"},
                                    "blocks": [{"block_id": "block:r1", "creator_name": activity::TERMINAL}]
                                }]
                            }]
                        }}),
                    )
                    .await;
                }
                "data.connect" => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"ticket": "tok", "expires_in_ms": 30_000}),
                    )
                    .await;
                }
                _ => reply(&mut ws, &req, seq, json!({})).await,
            }
        }
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    host.set_window_focus(true, 1);
    let epoch = host.model.lock().unwrap().connection_epoch;
    // Block the worker queue behind an earlier command.
    host.commands
        .send(HostCommand::Claim {
            session: S.into(),
            blocks: vec!["block:hold".into()],
            mode: OwnMode::Take,
        })
        .unwrap();
    claim_seen_rx.await.unwrap();
    // Queue a focused Navigate while the worker is busy.
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: Some(1),
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    // Window blurs before Navigate runs.
    host.set_window_focus(false, 2);
    release_tx.send(()).unwrap();
    until(&host, |m| m.navigation_result == Some((1, true))).await;
    let methods = seen_methods.lock().unwrap().clone();
    assert!(
        methods.iter().any(|m| m == "session.attach"),
        "switch still completed: {methods:?}"
    );
    assert!(
        !methods.iter().any(|m| m == "session.own_block"),
        "blurred window must not send own_block: {methods:?}"
    );
    assert!(
        !methods
            .iter()
            .any(|m| m == "com.superlogical.terminal.resize"),
        "blurred window must not send resize: {methods:?}"
    );
    drop(host);
    server.abort();
}

/// When `reselect_recorded`'s detached `session.view` returns `Conflict`/`NotFound`, the
/// worker follows up with `refresh`, matching `reselect`.
#[tokio::test]
async fn reselect_recorded_refreshes_when_detached_view_returns_conflict() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 37).await;
        let mut seq = 1u64;
        let mut attached_r = false;
        let mut post_attach_views = 0usize;
        let make_view = |rev: u64| {
            json!({
                "session_id": R,
                "label": R,
                "revision": rev,
                "active_window_id": "r",
                "windows": [{
                    "window_id": "r",
                    "label": "r",
                    "focused_block_id": "block:r1",
                    "layers": [{
                        "kind": "tiled",
                        "bounds": [0, 0, 1, 1],
                        "layout": {"type": "leaf", "block_id": "block:r1"},
                        "blocks": [{"block_id": "block:r1", "creator_name": activity::TERMINAL}]
                    }]
                }]
            })
        };
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let req: Value = serde_json::from_str(&text).unwrap();
            let method = req["method"].as_str().unwrap_or_default();
            seq += 1;
            match method {
                "session.bootstrap" => {
                    let mut b = serde_json::to_value(boot()).unwrap();
                    b["attach_all"]["sessions"] = json!([
                        {"session_id": S, "label": S},
                        {"session_id": R, "label": R},
                    ]);
                    reply(&mut ws, &req, seq, b).await;
                }
                "session.attach" if req["payload"]["session_id"] == R => {
                    attached_r = true;
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"client_id": "client:test", "view": make_view(1)}),
                    )
                    .await;
                }
                "session.view" if req["payload"]["session_id"] == R => {
                    if !attached_r {
                        // Background status_sweep view read before Navigate.
                        reply(&mut ws, &req, seq, make_view(1)).await;
                        continue;
                    }
                    post_attach_views += 1;
                    if post_attach_views == 1 {
                        // The detached `reselect_recorded` read fails with `conflict`.
                        send(
                            &mut ws,
                            json!({"type": "response", "id": req["id"], "seq": seq,
                                "error": {"code": "conflict", "status": 409, "message": "tab moved"}}),
                        )
                        .await;
                    } else {
                        // Follow-up `refresh` delivers revision 2.
                        reply(&mut ws, &req, seq, make_view(2)).await;
                    }
                }
                "data.connect" => {
                    reply(
                        &mut ws,
                        &req,
                        seq,
                        json!({"ticket": "tok", "expires_in_ms": 30_000}),
                    )
                    .await;
                }
                _ => reply(&mut ws, &req, seq, json!({})).await,
            }
        }
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(epoch),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: false,
            focus_generation: None,
            size: None,
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, true))).await;
    assert_eq!(
        host.model.lock().unwrap().views[R].revision,
        2,
        "Conflict on detached session.view must trigger follow-up refresh"
    );
    drop(host);
    server.abort();
}

/// If the control connection drops mid-switch and reconnects on epoch 2, none of the
/// interrupted switch's pipelined `own_block`, `resize`, or `data.connect` requests are replayed.
#[tokio::test]
async fn mid_switch_reconnect_never_replays_bring_up_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let epoch2_methods = Arc::new(Mutex::new(Vec::<String>::new()));
    let epoch2_log = epoch2_methods.clone();
    let server = tokio::spawn(async move {
        // Epoch 1: accept bootstrap and session.attach for R, then drop mid-bring_up.
        {
            let mut ws = accept(&listener, "rex.control.v1").await;
            welcome(&mut ws, 37).await;
            let mut seq = 1u64;
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let req: Value = serde_json::from_str(&text).unwrap();
                let method = req["method"].as_str().unwrap_or_default();
                seq += 1;
                match method {
                    "session.bootstrap" => {
                        let mut b = serde_json::to_value(boot()).unwrap();
                        b["attach_all"]["sessions"] = json!([
                            {"session_id": S, "label": S},
                            {"session_id": R, "label": R},
                        ]);
                        reply(&mut ws, &req, seq, b).await;
                    }
                    "session.attach" if req["payload"]["session_id"] == R => {
                        reply(
                            &mut ws,
                            &req,
                            seq,
                            json!({"client_id": "client:test", "view": {
                                "session_id": R,
                                "label": R,
                                "revision": 1,
                                "active_window_id": "r",
                                "windows": [{
                                    "window_id": "r",
                                    "label": "r",
                                    "focused_block_id": "block:r1",
                                    "layers": [{
                                        "kind": "tiled",
                                        "bounds": [0, 0, 1, 1],
                                        "layout": {"type": "leaf", "block_id": "block:r1"},
                                        "blocks": [{"block_id": "block:r1", "creator_name": activity::TERMINAL}]
                                    }]
                                }]
                            }}),
                        )
                        .await;
                    }
                    "data.connect" => {
                        drop(ws);
                        break;
                    }
                    _ => reply(&mut ws, &req, seq, json!({})).await,
                }
            }
        }
        // Epoch 2: skip any aborted pre-dialed `/api/data` socket from epoch 1 and accept
        // epoch 2's `/api/control` connection.
        #[allow(clippy::result_large_err)]
        let mut ws = loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut is_control = false;
            let upgraded = tokio_tungstenite::accept_hdr_async(
                tcp,
                |req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                 mut res: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    if req.uri().path() == "/api/control" {
                        is_control = true;
                        res.headers_mut()
                            .insert("Sec-WebSocket-Protocol", "rex.control.v1".parse().unwrap());
                    }
                    Ok(res)
                },
            )
            .await;
            if let Ok(ws) = upgraded
                && is_control
            {
                break ws;
            }
        };
        welcome(&mut ws, 37).await;
        let mut seq = 1u64;
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let req: Value = serde_json::from_str(&text).unwrap();
            let method = req["method"].as_str().unwrap_or_default().to_owned();
            seq += 1;
            epoch2_log.lock().unwrap().push(method.clone());
            match method.as_str() {
                "session.bootstrap" => {
                    let mut b = serde_json::to_value(boot()).unwrap();
                    b["attach_all"]["sessions"] = json!([
                        {"session_id": S, "label": S},
                        {"session_id": R, "label": R},
                    ]);
                    reply(&mut ws, &req, seq, b).await;
                }
                _ => reply(&mut ws, &req, seq, json!({})).await,
            }
        }
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch1 = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::Navigate {
            id: 1,
            epoch: Some(epoch1),
            deadline: Instant::now() + Duration::from_secs(8),
            session: R.into(),
            window: None,
            claim: true,
            focus_generation: None,
            size: Some((100, 30, 9, 18)),
        })
        .unwrap();
    until(&host, |m| m.navigation_result == Some((1, false))).await;
    // Wait for epoch 2 to connect cleanly.
    until(&host, |m| m.connected && m.connection_epoch > epoch1).await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let seen = epoch2_methods.lock().unwrap().clone();
    for forbidden in [
        "session.own_block",
        "com.superlogical.terminal.resize",
        "data.connect",
    ] {
        assert!(
            !seen.iter().any(|m| m == forbidden),
            "interrupted switch must never replay {forbidden} on epoch 2: {seen:?}"
        );
    }
    {
        let m = host.model.lock().unwrap();
        assert_eq!(m.selected.as_deref(), Some(S));
        assert!(m.early_tickets.is_empty());
        assert!(m.early_sizes.is_empty());
    }
    drop(host);
    server.abort();
}

/// Worker-level check of `Model::opening` through real `run_data` execution: a failed first
/// open clears `opening` and `early_ticket` via `PaneShared::failed`, and an explicit
/// `DataCommand::Reconnect` also clears `opening` so the reconnecting strip shows.
#[tokio::test]
async fn pane_worker_clears_opening_on_failed_first_open_and_on_reconnect_command() {
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            // 1. Failed first open: ticket request rejected -> `PaneShared::failed` clears opening.
            let (host_tx, host_rx) = flume::unbounded();
            let (cmd_tx, cmd_rx) = flume::unbounded();
            let (wake_tx, _wake_rx) = flume::bounded(1);
            let (host_wake_tx, _host_wake_rx) = flume::bounded(1);
            let model = Arc::new(Mutex::new(Model {
                session: S.into(),
                block: "block:a".into(),
                status: "Restoring terminal…".into(),
                control_connected: true,
                opening: true,
                opening_since: Some(Instant::now()),
                early_ticket: Some(("expired".into(), Instant::now())),
                ..Default::default()
            }));
            let pane = PaneShared {
                model: model.clone(),
                wake: wake_tx,
                host_wake: title_wake::HostWake::new(host_wake_tx),
                dial: transport::DialContext::direct(),
            };
            let task = tokio::task::spawn_local(run_data(
                "http://127.0.0.1:1".into(),
                S.into(),
                "block:a".into(),
                host_tx,
                cmd_rx,
                pane,
            ));
            // Answer the pane's ticket request with an error so `open_data` fails via `PaneShared::failed`.
            if let Ok(HostCommand::Ticket { reply, .. }) =
                tokio::time::timeout(Duration::from_secs(2), host_rx.recv_async())
                    .await
                    .unwrap()
            {
                let _ = reply.send(Err("refused".into()));
            }
            tokio::time::timeout(Duration::from_secs(2), async {
                while model.lock().unwrap().opening {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("failed first open must clear Model::opening");
            {
                let m = model.lock().unwrap();
                assert!(!m.connected);
                assert!(!m.opening);
                assert!(m.opening_since.is_none());
                assert!(m.early_ticket.is_none());
                assert!(m.status.contains("Reconnecting"), "{}", m.status);
            }
            let _ = cmd_tx.send(DataCommand::Stop);
            task.abort();

            // 2. Real `run_data` handshake (WELCOME without snapshot yet -> still opening), then
            //    explicit `DataCommand::Reconnect` clears `opening` and shows "Reconnecting terminal…".
            //    Then a second stream delivers a real snapshot (live), and dropping that stream
            //    shows the reconnecting strip via `PaneShared::failed`.
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let data_endpoint = format!("http://{}", listener.local_addr().unwrap());
            let mut source = ghostty_vt::Terminal::new(ghostty_vt::TerminalOptions {
                cols: 40,
                rows: 4,
                ..Default::default()
            })
            .unwrap();
            source.vt_write(b"$ ready");
            let snapshot = ghostty_vt::snapshot::encode(&source).unwrap().to_vec();
            drop(source);

            let data_server = tokio::spawn(async move {
                // First stream: send WELCOME only (no snapshot), keep socket open until client reconnects.
                let mut ws1 = accept(&listener, wire::PROTOCOL).await;
                let _ = ws1.next().await;
                let mut welcome1 = vec![0u8; 32];
                welcome1[0] = 0x81;
                welcome1[24] = 1;
                ws1.send(Message::Binary(welcome1.into())).await.unwrap();
                // Second stream (after DataCommand::Reconnect): send WELCOME + snapshot, then drop.
                let mut ws2 = accept(&listener, wire::PROTOCOL).await;
                let _ = ws2.next().await;
                let mut welcome2 = vec![0u8; 32];
                welcome2[0] = 0x81;
                welcome2[24] = 1;
                ws2.send(Message::Binary(welcome2.into())).await.unwrap();
                ws2.send(Message::Binary(snapshot.into())).await.unwrap();
                tokio::time::sleep(Duration::from_millis(80)).await;
                drop(ws2);
                drop(ws1);
            });

            let (host_tx2, host_rx2) = flume::unbounded();
            let ticket_task = tokio::spawn(async move {
                while let Ok(cmd) = host_rx2.recv_async().await {
                    if let HostCommand::Ticket { reply, .. } = cmd {
                        let _ = reply.send(Ok(TerminalTicket {
                            token: "AAAAAAAAAAAAAAAAAAAAAA".into(),
                            bundled: false,
                        }));
                    }
                }
            });
            let (cmd_tx2, cmd_rx2) = flume::unbounded();
            let (wake_tx2, _wake_rx2) = flume::bounded(1);
            let (host_wake_tx2, _host_wake_rx2) = flume::bounded(1);
            let model2 = Arc::new(Mutex::new(Model {
                session: S.into(),
                block: "block:b".into(),
                status: "Restoring terminal…".into(),
                control_connected: true,
                opening: true,
                opening_since: Some(Instant::now()),
                ..Default::default()
            }));
            let pane2 = PaneShared {
                model: model2.clone(),
                wake: wake_tx2,
                host_wake: title_wake::HostWake::new(host_wake_tx2),
                dial: transport::DialContext::direct(),
            };
            let task2 = tokio::task::spawn_local(run_data(
                data_endpoint,
                S.into(),
                "block:b".into(),
                host_tx2,
                cmd_rx2,
                pane2,
            ));
            // Give the first stream a moment to finish WELCOME (still opening, no snapshot yet).
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(model2.lock().unwrap().opening);
            cmd_tx2.send(DataCommand::Reconnect).unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while model2.lock().unwrap().opening {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("DataCommand::Reconnect must clear opening");
            // Second stream delivers snapshot -> pane goes live.
            tokio::time::timeout(Duration::from_secs(2), async {
                while !model2.lock().unwrap().connected {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("second stream should deliver snapshot and go live");
            // Server drops the live stream -> connected becomes false, opening stays false -> strip shown.
            tokio::time::timeout(Duration::from_secs(2), async {
                while model2.lock().unwrap().connected {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("later stream drop must flip connected to false");
            {
                let m2 = model2.lock().unwrap();
                assert!(!m2.connected);
                assert!(!m2.opening);
                assert!(m2.opening_since.is_none());
                assert!(m2.status.contains("Reconnecting"), "{}", m2.status);
            }
            let _ = cmd_tx2.send(DataCommand::Stop);
            task2.abort();
            ticket_task.abort();
            let _ = data_server.await;
        })
        .await;
}

#[tokio::test]
async fn returning_to_an_attached_host_confirms_focus_without_rereading_an_unchanged_view() {
    // One tab per host, as for repeated Ctrl+Tab across two hosts (#345).
    let a = Server::start(Fake::with(vec![(S, vec![tab("t", &[])], "t")])).await;
    let b = Server::start(Fake::with(vec![(S, vec![tab("t", &[])], "t")])).await;
    let hosts = [a.spawn(true), b.spawn(false)];
    for host in &hosts {
        connected(host).await;
    }
    for id in 1..=4 {
        let target = id as usize % 2;
        for (index, host) in hosts.iter().enumerate() {
            host.commands
                .send(HostCommand::Visibility(index == target))
                .unwrap();
        }
        let server = [&a, &b][target];
        let from = log_len(server);
        navigated(&hosts[target], id, S, Some("t")).await;
        assert_eq!(navigation_rpcs(server, from, S), ["session.focus_window"]);
        let m = hosts[target].model.lock().unwrap();
        assert!(m.visible);
        assert_eq!(m.active_tab_choice_seq(S), Some(id.div_ceil(2)));
    }
}

#[tokio::test]
async fn previous_focus_after_returning_to_a_host_with_a_background_visit() {
    check_previous_focus(false).await;
}

#[tokio::test]
async fn previous_focus_before_the_other_sessions_creation_event() {
    check_previous_focus(true).await;
}

async fn check_previous_focus(delayed_creation: bool) {
    for api in [19, 21, 37] {
        let mut fake = Fake::with(vec![
            (S, vec![tab("t", &[])], "t"),
            (R, vec![tab("r", &[])], "r"),
        ]);
        let unseen = delayed_creation.then(|| fake.sessions.pop().unwrap());
        fake.record_visit(S);
        let server = Server::start_at(fake, api).await;
        let host = server.spawn(false);
        if let Some(other) = unseen {
            connected(&host).await;
            // Another client creates and views R before we hear about it.
            server.with(|f| {
                f.sessions.push(other);
                f.record_visit(R);
            });
            assert_eq!(host.model.lock().unwrap().sessions.len(), 1);
        } else {
            // The background sweep reads R with session.view. S remains selected locally.
            until(&host, |m| m.connected && m.background_views.contains(R)).await;
        }
        let epoch = host.model.lock().unwrap().connection_epoch;
        assert_eq!(
            server.with(|f| f.visits.clone()),
            [
                (S.to_owned(), "t".to_owned()),
                (R.to_owned(), "r".to_owned())
            ]
        );
        let from = log_len(&server);
        host.commands.send(HostCommand::Visibility(true)).unwrap();
        navigated(&host, 1, S, Some("t")).await;
        host.commands
            .send(HostCommand::ReverseFocusHistory {
                epoch,
                id: 1,
                scope: FocusHistoryScope::Any,
                cursor: None,
                deadline: Instant::now() + Duration::from_secs(8),
            })
            .unwrap();
        until(&host, |m| m.focus_history_result.is_some()).await;
        {
            let m = host.model.lock().unwrap();
            let previous = m.focus_history_result.as_ref().unwrap();
            assert_eq!(previous.session_id.as_deref(), Some(R), "API {api}");
            assert_eq!(previous.window_id.as_deref(), Some("r"));
        }
        assert_eq!(navigation_rpcs(&server, from, S), ["session.focus_window"]);
        until(&host, |m| m.selected.as_deref() == Some(R)).await;
    }
}

#[tokio::test]
async fn returning_before_the_second_tabs_creation_event() {
    for api in [19, 21, 37] {
        let server = Server::start_at(Fake::with(vec![(S, vec![tab("t1", &[])], "t1")]), api).await;
        let host = server.spawn(false);
        connected(&host).await;
        let delayed = server.with(|f| {
            f.session(S).unwrap().tabs.push(tab("t2", &[]));
            f.focus(S, "t2").unwrap()
        });
        assert_eq!(host.model.lock().unwrap().views[S].windows.len(), 1);
        let from = log_len(&server);
        host.commands.send(HostCommand::Visibility(true)).unwrap();
        navigated(&host, 1, S, Some("t1")).await;
        assert_eq!(
            server
                .with(|f| f.session(S).unwrap().active.clone())
                .as_deref(),
            Some("t1")
        );
        assert_eq!(
            navigation_rpcs(&server, from, S),
            ["session.focus_window", "session.view"]
        );
        assert_eq!(host.model.lock().unwrap().views[S].windows.len(), 2);
        server.other(move |_| delayed).await;
    }
}

#[tokio::test]
async fn returning_before_another_clients_tab_event_restores_the_named_tab() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    let delayed = server.with(|f| f.focus(S, "t2").unwrap());
    let from = log_len(&server);
    host.commands.send(HostCommand::Visibility(true)).unwrap();
    navigated(&host, 1, S, Some("t1")).await;
    assert_eq!(
        server
            .with(|f| f.session(S).unwrap().active.clone())
            .as_deref(),
        Some("t1")
    );
    assert_eq!(
        host.model.lock().unwrap().views[S].revision,
        revision(&server, S)
    );
    assert_eq!(
        navigation_rpcs(&server, from, S),
        ["session.focus_window", "session.view"]
    );
    server.other(move |_| delayed).await;
    let from = log_len(&server);
    navigated(&host, 2, S, Some("t1")).await;
    assert_eq!(navigation_rpcs(&server, from, S), ["session.focus_window"]);
}

#[tokio::test]
async fn named_session_switch_records_history_and_reconnect_requires_a_new_attachment() {
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t", &[])], "t"),
        (R, vec![tab("r", &[])], "r"),
    ]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| m.connected && m.background_views.contains(R)).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    let from = log_len(&server);
    navigated(&host, 1, R, Some("r")).await;
    let cold = ["session.attach", "session.focus_window", "session.view"];
    assert_eq!(navigation_rpcs(&server, from, R), cold);
    // Both sessions are now attached. Every foreground switch still records the visit.
    for (id, session, window) in [(2, S, "t"), (3, R, "r")] {
        let from = log_len(&server);
        navigated(&host, id, session, Some(window)).await;
        assert_eq!(
            navigation_rpcs(&server, from, session),
            ["session.focus_window"]
        );
    }
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| {
        m.connected && m.connection_epoch > epoch && m.background_views.contains(S)
    })
    .await;
    {
        let m = host.model.lock().unwrap();
        assert!(!m.attached.contains(S));
        assert_eq!(m.local_tabs[S].window_id, "t");
    }
    let from = log_len(&server);
    navigated(&host, 4, S, Some("t")).await;
    assert_eq!(navigation_rpcs(&server, from, S), cold);
}

#[tokio::test]
async fn a_named_session_switch_confirms_focus_once_even_if_the_server_moved() {
    for api in [18, 19] {
        let server = Server::start_at(
            Fake::with(vec![
                (S, vec![tab("t1", &[]), tab("t2", &[])], "t1"),
                (R, vec![tab("r", &[])], "r"),
            ]),
            api,
        )
        .await;
        let host = server.spawn(false);
        connected(&host).await;
        navigated(&host, 1, R, Some("r")).await;
        // The other client's tab change has not reached us yet.
        server.with(|f| f.focus(S, "t2").unwrap());
        let from = log_len(&server);
        navigated(&host, 2, S, Some("t1")).await;
        let mut expected = vec!["session.focus_window", "session.view"];
        if api == 18 {
            expected.insert(0, "session.attach");
        }
        assert_eq!(navigation_rpcs(&server, from, S), expected);
        assert_eq!(
            host.model.lock().unwrap().server_active_window_id(S),
            Some("t1")
        );
    }
}

#[tokio::test]
async fn a_named_visit_requires_agreement_between_the_local_and_server_tab() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    for (id, target) in [(1, "t1"), (2, "t2")] {
        server.other(|f| f.focus(S, "t2").unwrap()).await;
        assert_eq!(
            shown(&host, S, revision(&server, S)).await.as_deref(),
            Some("t1")
        );
        let from = log_len(&server);
        navigated(&host, id, S, Some(target)).await;
        assert_eq!(
            navigation_rpcs(&server, from, S),
            ["session.focus_window", "session.view"]
        );
        assert_eq!(
            tab_of(&host.model.lock().unwrap(), S).as_deref(),
            Some(target)
        );
    }
}

#[tokio::test]
async fn a_tab_change_before_the_view_event_invalidates_the_fast_path() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    connected(&host).await;
    // active_window_changed precedes session_view_changed. Use a label event as a
    // fence so the worker has received the change, but still holds the old view.
    server.other(|f| {
        f.session(S).unwrap().active = Some("t2".into());
        f.seq += 2;
        vec![
            json!({"type":"event","seq":f.seq - 1,"payload":{"type":"session_event",
                "payload":{"session_id":S,"event":{"type":"active_window_changed","payload":{"window_id":"t2"}}}}}),
            json!({"type":"event","seq":f.seq,"payload":{"type":"session_event",
                "payload":{"session_id":S,"event":{"type":"session_label_changed","payload":{"label":"fence"}}}}}),
        ]
    }).await;
    until(&host, |m| m.sessions[0].label == "fence").await;
    let from = log_len(&server);
    navigated(&host, 1, S, Some("t1")).await;
    navigated(&host, 2, S, Some("t1")).await;
    assert_eq!(
        navigation_rpcs(&server, from, S),
        [
            "session.focus_window",
            "session.view",
            "session.focus_window"
        ]
    );
    assert_eq!(
        server
            .with(|f| f.session(S).unwrap().active.clone())
            .as_deref(),
        Some("t1")
    );
}

#[tokio::test]
async fn another_clients_new_tab_is_neither_shown_nor_streamed() {
    let server = Server::start(Fake::with(vec![(S, vec![tab("t1", &["block:t1"])], "t1")])).await;
    let host = server.spawn(true);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1") && m.terminals.contains_key("block:t1")
    })
    .await;
    assert_eq!(host.model.lock().unwrap().local_tabs[S].window_id, "t1");
    // Another client opens a tab and focuses it.
    server.other(|f| f.new_tab(S, true).1).await;
    assert_eq!(shown(&host, S, 2).await.as_deref(), Some("t1"));
    {
        let m = host.model.lock().unwrap();
        assert_eq!(m.server_active_window_id(S), Some("n1"));
        assert_eq!(m.window().unwrap().window_id.as_deref(), Some("t1"));
        assert_eq!(m.focused(), Some("block:t1"));
        assert!(
            !m.terminals.contains_key("block:n1"),
            "the other tab is not streamed"
        );
    }
    assert!(
        server.with(|f| f
            .log
            .iter()
            .all(|s| s.method != "data.connect" || s.payload["block_id"] == "block:t1")),
        "data.connect only for this client's tab"
    );
    // Choosing the other tab here shows it, and the other client's later switch back
    // does not move this one.
    navigated(&host, 1, S, Some("n1")).await;
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("n1")
    );
    until(&host, |m| m.terminals.contains_key("block:n1")).await;
    server.other(|f| f.focus(S, "t1").unwrap()).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("n1"));
}

#[tokio::test]
async fn a_new_tab_is_shown_from_its_reply_not_from_whatever_landed_last() {
    let server = Server::start(Fake::with(vec![(S, vec![tab("t1", &[])], "t1")])).await;
    let host = server.spawn(false);
    until(&host, |m| tab_of(m, S).as_deref() == Some("t1")).await;
    server.with(|f| f.interleave = true);
    request(&host, "session.new_window", json!({"focus": true}));
    served(&server, &host, "session.new_window", 1).await;
    // n1 by another client, then this client's n2, then n3 by another client.
    until(&host, |m| tab_of(m, S).as_deref() == Some("n2")).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("n2"));
    server.with(|f| f.interleave = false);
    // A tab opened without focus leaves this client where it is.
    request(&host, "session.new_window", json!({"focus": false}));
    served(&server, &host, "session.new_window", 2).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("n2"));
    assert_eq!(server.with(|f| f.session(S).unwrap().tabs.len()), 5);
}

#[tokio::test]
async fn closes_undo_and_focus_history_choose_this_clients_tab() {
    let server = Server::start(Fake::with(vec![
        (
            S,
            vec![tab("t1", &[]), tab("t2", &[]), tab("t3", &[])],
            "t2",
        ),
        (R, vec![tab("r1", &[]), tab("r2", &[])], "r1"),
    ]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| tab_of(m, S).as_deref() == Some("t2")).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    // Another client focuses t1 and closes this client's tab: the one now in its place.
    server
        .other(|f| {
            let mut events = f.focus(S, "t1").unwrap();
            events.extend(f.close(S, "t2"));
            events
        })
        .await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t3"));
    assert_eq!(
        server
            .with(|f| f.session(S).unwrap().active.clone())
            .as_deref(),
        Some("t1")
    );
    // This client undoes the close: it shows the tab it brought back.
    host.commands
        .send(HostCommand::UndoClose { epoch })
        .unwrap();
    until(&host, |m| tab_of(m, S).as_deref() == Some("t2")).await;
    // This client closes its own tab, then the session it is in, and undoes both.
    host.commands
        .send(HostCommand::Close {
            kind: HumanClose::Tab,
            payload: json!({"session_id": S, "window_id": "t2"}),
            epoch: None,
            undo_for_secs: None,
        })
        .unwrap();
    until(&host, |m| {
        m.views.get(S).is_some_and(|v| v.windows.len() == 2)
            && tab_of(m, S).as_deref() == Some("t3")
    })
    .await;
    host.commands
        .send(HostCommand::UndoClose { epoch })
        .unwrap();
    until(&host, |m| tab_of(m, S).as_deref() == Some("t2")).await;

    // Focus history steps back to a tab of another session: that session and that tab.
    server.with(|f| f.history = Some((R.into(), "r2".into())));
    host.commands
        .send(HostCommand::ReverseFocusHistory {
            epoch,
            id: 1,
            scope: FocusHistoryScope::Any,
            cursor: None,
            deadline: Instant::now() + Duration::from_secs(8),
        })
        .unwrap();
    until(&host, |m| m.selected.as_deref() == Some(R)).await;
    {
        let m = host.model.lock().unwrap();
        assert_eq!(tab_of(&m, R).as_deref(), Some("r2"));
        assert_eq!(m.window().unwrap().window_id.as_deref(), Some("r2"));
        assert_eq!(tab_of(&m, S).as_deref(), Some("t2"), "S keeps its own tab");
    }

    // A destroyed and restored session starts again on the server's tab.
    host.commands
        .send(HostCommand::Close {
            kind: HumanClose::Session,
            payload: json!({"session_id": R}),
            epoch: None,
            undo_for_secs: None,
        })
        .unwrap();
    until(&host, |m| {
        !m.local_tabs.contains_key(R) && m.selected.as_deref() != Some(R)
    })
    .await;
    host.commands
        .send(HostCommand::UndoClose { epoch })
        .unwrap();
    until(&host, |m| {
        m.selected.as_deref() == Some(R) && m.views.contains_key(R)
    })
    .await;
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), R).as_deref(),
        Some("r2")
    );
}

#[tokio::test]
async fn relative_verbs_and_coming_back_align_the_server_only_when_it_drifted() {
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t1", &[]), tab("t2", &[])], "t1"),
        (R, vec![tab("r1", &[])], "r1"),
    ]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    // In step: the verb goes alone.
    let from = log_len(&server);
    request(
        &host,
        "session.focus_direction",
        json!({"direction": "right"}),
    );
    served(&server, &host, "session.focus_direction", 1).await;
    let sent = sent_after(&server, from);
    assert_eq!(
        sent.iter()
            .filter(|s| s.method == "session.focus_window")
            .count(),
        0
    );
    // Another client moves the server's tab: the verb acts on this client's tab.
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t1"));
    let from = log_len(&server);
    request(&host, "session.focus_next_pane", json!({"wrap": true}));
    served(&server, &host, "session.focus_next_pane", 1).await;
    let sent = sent_after(&server, from);
    let focus = sent
        .iter()
        .position(|s| s.method == "session.focus_window")
        .unwrap();
    let verb = sent
        .iter()
        .position(|s| s.method == "session.focus_next_pane")
        .unwrap();
    assert!(focus < verb, "{sent:?}");
    assert_eq!(sent[focus].payload["window_id"], "t1");
    assert_eq!(sent[verb].active.as_deref(), Some("t1"));

    // Away to R, while another client moves S's tab, then back to S without naming a tab:
    // the server is told this client's tab, which records it in focus history.
    navigated(&host, 1, R, None).await;
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    shown(&host, S, latest).await;
    let from = log_len(&server);
    navigated(&host, 2, S, None).await;
    let sent = sent_after(&server, from);
    assert!(
        sent.iter()
            .any(|s| s.method == "session.focus_window" && s.payload["window_id"] == "t1"),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|s| s.method == "session.view" && s.payload["session_id"] == S),
        "the focus records the visit, not a view read: {sent:?}"
    );
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t1")
    );
    // In step again: coming back reads the view as before.
    navigated(&host, 3, R, None).await;
    let from = log_len(&server);
    navigated(&host, 4, S, None).await;
    let sent = sent_after(&server, from);
    assert!(
        !sent.iter().any(|s| s.method == "session.focus_window"),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|s| s.method == "session.view" && s.payload["session_id"] == S)
    );
}

#[tokio::test]
async fn dropped_events_and_reconnects_keep_the_tab_or_its_neighbour() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[]), tab("t3", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    navigated(&host, 1, S, Some("t2")).await;
    // Another client focuses t3 and its event is lost.
    server
        .other(|f| {
            f.session(S).unwrap().active = Some("t3".into());
            f.session(S).unwrap().revision += 1;
            f.seq += 1;
            vec![
                json!({"type": "event", "seq": f.seq, "payload": {"type": "event_dropped",
            "payload": {"session_id": S, "event_type": "session_view_changed"}}}),
            ]
        })
        .await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t2"));
    // A reconnect keeps it.
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands.send(HostCommand::Reconnect).unwrap();
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| {
        m.connected && m.connection_epoch > epoch && m.views.contains_key(S)
    })
    .await;
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t2")
    );
    // The tab closes while this client is away: its neighbour, by its saved place.
    let epoch = host.model.lock().unwrap().connection_epoch;
    server.other.send(Other::Hang).unwrap();
    until(&host, |m| !m.connected).await;
    server.with(|f| {
        f.close(S, "t2");
    });
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| {
        m.connected && m.connection_epoch > epoch && m.views.contains_key(S)
    })
    .await;
    let m = host.model.lock().unwrap();
    assert_eq!(tab_of(&m, S).as_deref(), Some("t3"));
    assert_eq!(m.local_tabs[S].index, 1);
}

fn action(host: &HostConnection, name: &str) {
    let mut request = rexrs::api::client::Action::new(name).origin("key");
    request.session_id = Some(S.into());
    host.commands
        .send(HostCommand::Action {
            generation: 0,
            request: Box::new(request),
            window: ActionWindow::Session,
        })
        .unwrap();
}

#[tokio::test]
async fn a_config_action_shows_the_tab_it_switched_to_but_a_block_action_does_not() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[]), tab("t3", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    shown(&host, S, latest).await;
    // The action runs on this client's tab and switches nothing: still t1.
    let from = log_len(&server);
    action(&host, "layout");
    served(&server, &host, "client.action", 1).await;
    let sent = sent_after(&server, from);
    let action_at = sent
        .iter()
        .position(|s| s.method == "client.action")
        .unwrap();
    assert_eq!(sent[action_at].active.as_deref(), Some("t1"), "{sent:?}");
    until(&host, |m| m.actions_in_flight == 0).await;
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t1")
    );
    // A config action that switches the tab: this client follows it.
    server.with(|f| f.action_switch = Some("t3".into()));
    action(&host, "next_project");
    served(&server, &host, "client.action", 2).await;
    until(&host, |m| tab_of(m, S).as_deref() == Some("t3")).await;
    // A block action is never aligned or followed.
    server.with(|f| f.action_switch = Some("t1".into()));
    let from = log_len(&server);
    action(&host, "com.superlogical.terminal.copy");
    served(&server, &host, "client.action", 3).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t3"));
    assert!(
        !sent_after(&server, from)
            .iter()
            .any(|s| s.method == "session.focus_window")
    );
}

fn move_block(host: &HostConnection, block: &str, anchor: &str) {
    request(
        host,
        "session.move_block",
        json!({"block_id": block, "anchor_block_id": anchor}),
    );
}

#[tokio::test]
async fn moving_a_pane_shows_its_tab_only_when_it_was_the_focused_pane() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![
            tab("t1", &["block:a", "block:x"]),
            tab("t2", &["block:b"]),
            tab("t3", &["block:c"]),
        ],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    // An unfocused pane, while another client switches the server to t3 at the same moment:
    // this client stays where it is.
    server.with(|f| f.switch_on_move = Some("t3".into()));
    move_block(&host, "block:x", "block:b");
    served(&server, &host, "session.move_block", 1).await;
    assert_eq!(
        server
            .with(|f| f.session(S).unwrap().active.clone())
            .as_deref(),
        Some("t3")
    );
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t1")
    );
    // The focused pane: this client goes with it, although another client had already left
    // the server on that tab (so the server's tab does not change).
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t1"));
    move_block(&host, "block:a", "block:b");
    served(&server, &host, "session.move_block", 2).await;
    until(&host, |m| tab_of(m, S).as_deref() == Some("t2")).await;
}

#[tokio::test]
async fn focusing_a_pane_shows_its_tab_even_when_the_server_is_already_there() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &["block:a"]), tab("t2", &["block:b"])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t1"));
    request(&host, "session.focus_block", json!({"block_id": "block:b"}));
    served(&server, &host, "session.focus_block", 1).await;
    until(&host, |m| tab_of(m, S).as_deref() == Some("t2")).await;
    // Zooming a pane of the tab on screen keeps it, whatever the server had.
    server.other(|f| f.focus(S, "t1").unwrap()).await;
    request(&host, "session.zoom_block", json!({"block_id": "block:b"}));
    served(&server, &host, "session.zoom_block", 1).await;
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t2")
    );
}

#[tokio::test]
async fn a_config_action_is_not_sent_when_the_server_cannot_show_this_clients_tab() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    shown(&host, S, latest).await;
    server.with(|f| f.refuse_focus = true);
    action(&host, "layout");
    until(&host, |m| m.notice.as_deref() == Some(ACTION_NOT_ALIGNED)).await;
    // Anything sent after it arrives after it: the action never went.
    request(
        &host,
        "session.set_window_label",
        json!({"window_id": "t1", "label": "x"}),
    );
    served(&server, &host, "session.set_window_label", 1).await;
    assert_eq!(server.with(|f| f.count("session.focus_window")), 1);
    assert_eq!(server.with(|f| f.count("client.action")), 0);
    assert_eq!(
        tab_of(&host.model.lock().unwrap(), S).as_deref(),
        Some("t1")
    );
}

#[tokio::test]
async fn a_config_action_is_not_sent_when_the_server_still_shows_another_tab_after_aligning() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &[]), tab("t2", &[])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    server.other(|f| f.focus(S, "t2").unwrap()).await;
    let latest = revision(&server, S);
    shown(&host, S, latest).await;
    // The focus succeeds, but the view read after it still names t2.
    server.with(|f| f.focus_undone = true);
    action(&host, "layout");
    until(&host, |m| m.notice.as_deref() == Some(ACTION_NOT_ALIGNED)).await;
    request(
        &host,
        "session.set_window_label",
        json!({"window_id": "t1", "label": "x"}),
    );
    served(&server, &host, "session.set_window_label", 1).await;
    assert_eq!(server.with(|f| f.count("session.focus_window")), 1);
    assert_eq!(server.with(|f| f.count("client.action")), 0);
    let m = host.model.lock().unwrap();
    assert_eq!(m.server_active_window_id(S), Some("t2"));
    assert_eq!(tab_of(&m, S).as_deref(), Some("t1"));
}

#[tokio::test]
async fn coming_back_after_this_clients_tab_closed_unseen_settles_on_its_neighbour() {
    let server = Server::start(Fake::with(vec![
        (S, vec![tab("t1", &[]), tab("t2", &[])], "t1"),
        (R, vec![tab("r1", &[])], "r1"),
    ]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    navigated(&host, 1, S, Some("t2")).await;
    navigated(&host, 2, R, None).await;
    server.other(|f| f.focus(S, "t1").unwrap()).await;
    let latest = revision(&server, S);
    assert_eq!(shown(&host, S, latest).await.as_deref(), Some("t2"));
    // Another client closes t2; its event has not reached this client yet.
    server.with(|f| {
        f.close(S, "t2");
    });
    let from = log_len(&server);
    navigated(&host, 3, S, None).await;
    let sent = sent_after(&server, from);
    assert!(
        sent.iter()
            .any(|s| s.method == "session.focus_window" && s.payload["window_id"] == "t2"),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|s| s.method == "session.view" && s.payload["session_id"] == S)
    );
    let m = host.model.lock().unwrap();
    assert_eq!(m.selected.as_deref(), Some(S));
    assert_eq!(tab_of(&m, S).as_deref(), Some("t1"));
}

#[tokio::test]
async fn a_startup_block_shows_its_tab() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &["block:a"]), tab("t2", &["block:b"])],
        "t1",
    )]))
    .await;
    let host = HostConnection::spawn(
        server.endpoint.clone(),
        None,
        None,
        Some("block:b".into()),
        false,
        None,
    );
    until(&host, |m| m.connected).await;
    let m = host.model.lock().unwrap();
    assert_eq!(tab_of(&m, S).as_deref(), Some("t2"));
    assert_eq!(m.focused(), Some("block:b"));
}

#[tokio::test]
async fn activity_focus_expires_in_the_worker_and_only_confirms_a_fresh_view() {
    let server = Server::start(Fake::with(vec![(
        S,
        vec![tab("t1", &["block:a"]), tab("t2", &["block:b", "block:c"])],
        "t1",
    )]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1")
    })
    .await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    let before = revision(&server, S);
    // The fake acknowledges a request for c but leaves b focused in the view.
    for (id, block, sent, confirmed) in [
        (1, "block:b", 0, false), // expired
        (2, "block:b", 0, false), // reconnected
        (3, "block:b", 0, false), // wrong window
        (4, "block:c", 1, false), // stale focus
        (5, "block:b", 2, true),
    ] {
        let now = Instant::now();
        host.commands
            .send(HostCommand::FocusActivityPane(PaneFocus {
                id,
                epoch: if id == 2 { epoch + 1 } else { epoch },
                deadline: if id == 1 {
                    now
                } else {
                    now + Duration::from_secs(5)
                },
                session: S.into(),
                window: if id == 3 { "t1" } else { "t2" }.into(),
                block: block.into(),
            }))
            .unwrap();
        until(&host, |m| {
            m.pane_focus_result
                .is_some_and(|(request, _)| request == id)
        })
        .await;
        let result = host.model.lock().unwrap().pane_focus_result;
        assert_eq!(result, Some((id, confirmed)));
        assert_eq!(server.with(|f| f.count("session.focus_block")), sent);
    }
    let model = host.model.lock().unwrap();
    assert!(model.views[S].revision > before);
    assert_eq!(tab_of(&model, S).as_deref(), Some("t2"));
}

#[tokio::test]
async fn activity_focus_api_error_on_confirm_read_rejects_without_disconnecting() {
    let server = Server::start(Fake::with(vec![
        (
            S,
            vec![tab("t1", &["block:a"]), tab("t2", &["block:b", "block:c"])],
            "t1",
        ),
        (R, vec![tab("r1", &["block:r1", "block:r2"])], "r1"),
    ]))
    .await;
    let host = server.spawn(false);
    until(&host, |m| {
        m.connected && tab_of(m, S).as_deref() == Some("t1") && m.views.contains_key(R)
    })
    .await;
    let epoch = host.model.lock().unwrap().connection_epoch;

    // 1. Generic API error (`conflict`) on the confirming view read keeps the connection live.
    server.with(|f| f.fail_view_read = Some("conflict"));
    host.commands
        .send(HostCommand::FocusActivityPane(PaneFocus {
            id: 10,
            epoch,
            deadline: Instant::now() + Duration::from_secs(5),
            session: S.into(),
            window: "t2".into(),
            block: "block:b".into(),
        }))
        .unwrap();
    until(&host, |m| m.pane_focus_result == Some((10, false))).await;
    {
        let m = host.model.lock().unwrap();
        assert!(m.connected);
        assert_eq!(m.connection_epoch, epoch);
    }

    // 2. Session `R` destroyed between `session.focus_block` and the confirming read also
    // rejects cleanly without disconnecting.
    server.with(|f| f.destroy_after_focus_block = true);
    host.commands
        .send(HostCommand::FocusActivityPane(PaneFocus {
            id: 11,
            epoch,
            deadline: Instant::now() + Duration::from_secs(5),
            session: R.into(),
            window: "r1".into(),
            block: "block:r1".into(),
        }))
        .unwrap();
    until(&host, |m| m.pane_focus_result == Some((11, false))).await;
    let m = host.model.lock().unwrap();
    assert!(m.connected);
    assert_eq!(m.connection_epoch, epoch);
    assert!(!m.views.contains_key(R));
}
