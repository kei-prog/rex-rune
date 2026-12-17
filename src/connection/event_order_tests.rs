//! Live reports and the reads that cross them on the wire, in the orders they can arrive in.
use super::status_sweep_tests::{block_event, metadata, status, terminal_view};
use super::*;
use std::collections::BTreeMap;

/// The newest title, foreground program and root status record the model holds for `block`.
fn shown(
    m: &HostModel,
    block: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<activity::ProgramState>,
) {
    (
        m.titles.get(block).map(|(text, _)| text.clone()),
        m.programs.get(block).cloned(),
        m.activity
            .get(block)
            .and_then(|r| r.get(""))
            .map(|r| r.state),
    )
}

/// A marker the client applies in order after everything before it on the wire.
fn progress_marker(seq: u64, session: &str, block: &str) -> Value {
    block_event(
        seq,
        session,
        block,
        "progress_report",
        json!({"state":"indeterminate"}),
    )
}

#[tokio::test]
async fn a_status_report_queued_before_an_attach_reply_is_kept() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (sent, mut ready) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 13).await;
        let request = recv(&mut ws).await;
        reply(&mut ws, &request, 1, boot_with(&[OTHER])).await;
        // The pass reads the other session's pane: its program works.
        let request = prefetched(&mut ws, OTHER).await;
        reply(&mut ws, &request, 2, terminal_view(OTHER, &["b"])).await;
        let request = status(&mut ws, OTHER, "b").await;
        let working = json!({"records":[{"id":"","state":"working"}]});
        reply(&mut ws, &request, 2, working).await;
        sent.send(()).unwrap();
        // The person opens that session. Just before the server starts the attach, the
        // program asks a question: the report is queued ahead of the reply, and the reply's
        // seq covers it, but a view carries no program status.
        let request = next(&mut ws).await;
        assert_eq!(request["method"], "session.attach");
        let question = json!({"id":"","record":{"state":"blocked","kind":"question"}});
        send(
            &mut ws,
            block_event(3, OTHER, "b", "program_status_changed", question),
        )
        .await;
        let attached = json!({"client_id":"client:test","view":terminal_view(OTHER, &["b"])});
        reply(&mut ws, &request, 3, attached).await;
        metadata(&mut ws, "b").await;
        send(&mut ws, progress_marker(4, OTHER, "b")).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    ready.recv().await.unwrap();
    until(&host, |m| {
        !m.activity_reading && m.activity.contains_key("b")
    })
    .await;
    host.commands
        .send(HostCommand::Select(OTHER.into()))
        .unwrap();
    until(&host, |m| m.progress.contains_key("b")).await;
    let status = shown(&host.model.lock().unwrap(), "b").2;
    assert_eq!(
        status,
        Some(activity::ProgramState::Blocked),
        "the question asked just before the attach was lost"
    );
    drop(host);
    server.await.unwrap();
}

#[tokio::test]
async fn title_process_and_status_reports_queued_before_a_view_reply_are_kept() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 13).await;
        let request = recv(&mut ws).await;
        let mut boot = boot_with(&[]);
        boot["selected_session"]["view"] = terminal_view(SESSION, &["front"]);
        reply(&mut ws, &request, 1, boot).await;
        // The selected pane is read once: a shell at its prompt.
        for (method, answer) in [
            ("program_status", json!({"records":[]})),
            ("title", json!({"title":"~"})),
            ("process", json!({"foreground":{"name":"zsh","pid":10}})),
        ] {
            let request = next(&mut ws).await;
            assert_eq!(
                request["method"],
                format!("{}.{method}", activity::TERMINAL)
            );
            reply(&mut ws, &request, 1, answer).await;
        }
        // Another client opens a tab, so this client reads the layout again. Just before
        // the server starts that read, a program starts in the pane: its title, its
        // process and its first status report are queued ahead of the reply.
        let changed = json!({"type":"event","seq":2,"payload":{"type":"session_event","payload":{
            "session_id":SESSION,"event":{"type":"session_view_changed","payload":{"revision":2}}}}});
        send(&mut ws, changed).await;
        let request = next(&mut ws).await;
        assert_eq!(request["method"], "session.view");
        let process =
            json!({"foreground":{"name":"cargo","pid":11},"ancestors":[{"name":"zsh","pid":10}]});
        let working = json!({"id":"","record":{"state":"working"}});
        for event in [
            block_event(
                3,
                SESSION,
                "front",
                "title_changed",
                json!({"title":"cargo build"}),
            ),
            block_event(4, SESSION, "front", "process_changed", process),
            block_event(5, SESSION, "front", "program_status_changed", working),
        ] {
            send(&mut ws, event).await;
        }
        let mut view = terminal_view(SESSION, &["front"]);
        view["revision"] = json!(2);
        reply(&mut ws, &request, 5, view).await;
        send(&mut ws, progress_marker(6, SESSION, "front")).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    until(&host, |m| m.progress.contains_key("front")).await;
    let front = shown(&host.model.lock().unwrap(), "front");
    assert_eq!(
        front,
        (
            Some("cargo build".to_owned()),
            Some("cargo".to_owned()),
            Some(activity::ProgramState::Working)
        ),
        "reports queued just before the view reply were lost"
    );
    drop(host);
    server.await.unwrap();
}

#[tokio::test]
async fn a_report_from_a_pane_closed_before_a_view_reply_does_not_bring_it_back() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 13).await;
        let request = recv(&mut ws).await;
        let mut boot = boot_with(&[]);
        boot["selected_session"]["view"] = terminal_view(SESSION, &["front", "gone"]);
        reply(&mut ws, &request, 1, boot).await;
        for _ in 0..6 {
            let request = next(&mut ws).await;
            reply(&mut ws, &request, 1, json!({})).await;
        }
        let changed = json!({"type":"event","seq":2,"payload":{"type":"session_event","payload":{
            "session_id":SESSION,"event":{"type":"session_view_changed","payload":{"revision":2}}}}});
        send(&mut ws, changed).await;
        let request = next(&mut ws).await;
        assert_eq!(request["method"], "session.view");
        // A pane reports, then closes, just before the server starts the read: the view
        // no longer has it, and its report comes in behind the reply's seq.
        let working = json!({"id":"","record":{"state":"working"}});
        send(
            &mut ws,
            block_event(3, SESSION, "gone", "program_status_changed", working),
        )
        .await;
        let closed = json!({"type":"event","seq":4,"payload":{"type":"session_event","payload":{
            "session_id":SESSION,"event":{"type":"block_closed","payload":{"block_id":"gone"}}}}});
        send(&mut ws, closed).await;
        let mut view = terminal_view(SESSION, &["front"]);
        view["revision"] = json!(2);
        reply(&mut ws, &request, 4, view).await;
        send(&mut ws, progress_marker(5, SESSION, "front")).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    until(&host, |m| m.progress.contains_key("front")).await;
    let closed = host.model.lock().unwrap().activity.get("gone").cloned();
    assert_eq!(closed, None, "a closed pane's report came back");
    drop(host);
    server.await.unwrap();
}

// The model: a server whose values carry versions sends live reports with seqs and answers
// status, title, process and layout reads; a reply's seq is fixed when the server starts the
// read, what it holds when it answers. The host takes frames, reports and replies in any
// order its loop can: waiting in a layout read with reports buffered, inside the selected
// session's metadata reads with reports queued behind the replies, or free to take either.
// That is a superset of what the loop does, which after most busy steps first drains the
// reports it has already received. Panes closing, dropped events and reconnects are left out.

/// A fixed-seed xorshift, so the property runs the same way every time.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const SESSIONS: [&str; 3] = ["session:one", "session:two", "session:three"];
const RECORDS: [&str; 2] = ["", "agent"];
const STATES: [&str; 4] = ["working", "blocked", "error", "done"];
const RUNS: u64 = 1000;
const STEPS: usize = 200;

fn blocks(session: &str) -> [String; 3] {
    [0, 1, 2].map(|i| format!("{session}/{i}"))
}

fn session_of(block: &str) -> &str {
    block.rsplit_once('/').expect("a pane of a session").0
}

fn view(session: &str) -> session::ViewResponse {
    let blocks = blocks(session).map(|b| json!({"block_id":b,"creator_name":activity::TERMINAL}));
    serde_json::from_value(json!({"session_id":session,"revision":1,
        "windows":[{"window_id":format!("{session}/tab"),"layers":[{"kind":"tiled","blocks":blocks}]}]}))
    .unwrap()
}

/// Every change takes the next version, and the value carries it: `t7`, `p7`, `a7`.
fn title(version: u64) -> Value {
    json!({"title":format!("t{version}"),"owner":{"pid":7}})
}
fn process(version: u64) -> Value {
    json!({"foreground":{"pid":7,"name":format!("p{version}")},"child":{"pid":1,"name":"zsh"}})
}
fn record(version: u64) -> Value {
    json!({"state":STATES[version as usize % STATES.len()],"app":format!("a{version}")})
}
fn version(value: &str) -> u64 {
    value[1..].parse().expect("a versioned value")
}

/// What the client asks: a pane's status, title or process, or a session's view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Status,
    Title,
    Process,
    View,
}

impl Ask {
    /// The values a reply tells: `title`, `process` or the ids of status records.
    fn values(self) -> &'static [&'static str] {
        match self {
            Ask::Status => &RECORDS,
            Ask::Title => &["title"],
            Ask::Process => &["process"],
            Ask::View => &[],
        }
    }
}

/// A value's version, and whether it is there: `false` for a status record removed (or
/// never set, at version 0).
type Version = (u64, bool);

/// What a frame tells the client, by pane and value: at least these versions.
type Told = Vec<(String, String, Version)>;

enum Frame {
    Event(rexrs::Event, Told),
    Reply(u64, u64, Value, Told),
}

struct Asked {
    id: u64,
    target: String,
    ask: Ask,
    /// When the server started the request: the seq of the last event queued then, and
    /// what the target held, which the reply holds or something newer.
    started: Option<(u64, Told)>,
}

/// The server's side: every value of every pane, the requests it has not answered, and
/// the frames on the wire in the order it sent them.
#[derive(Default)]
struct Server {
    panes: BTreeMap<String, BTreeMap<&'static str, Version>>,
    /// The versions at which each status record was removed.
    removals: HashMap<(String, String), Vec<u64>>,
    version: u64,
    seq: u64,
    asked: Vec<Asked>,
    wire: VecDeque<Frame>,
}

impl Server {
    fn new() -> Self {
        let mut server = Self::default();
        for block in SESSIONS.iter().flat_map(|s| blocks(s)) {
            // What was there before this client connected: only a read tells it.
            server.version += 1;
            let v = (server.version, true);
            let values =
                BTreeMap::from([("title", v), ("process", v), ("", v), ("agent", (0, false))]);
            server.panes.insert(block, values);
        }
        server
    }

    fn change(&mut self, rng: &mut Rng) {
        let block = self
            .panes
            .keys()
            .nth(rng.below(self.panes.len()))
            .unwrap()
            .clone();
        self.version += 1;
        self.seq += 1;
        let v = self.version;
        let values = self.panes.get_mut(&block).unwrap();
        let id = RECORDS[rng.below(RECORDS.len())];
        let (name, body, what, present) = match rng.below(4) {
            0 => ("title_changed", title(v), "title", true),
            1 => ("process_changed", process(v), "process", true),
            2 if values[id].1 => ("program_status_removed", json!({"ids":[id]}), id, false),
            _ => {
                let body = json!({"id":id,"record":record(v)});
                ("program_status_changed", body, id, true)
            }
        };
        values.insert(what, (v, present));
        if !present {
            let removals = self.removals.entry((block.clone(), what.to_owned()));
            removals.or_default().push(v);
        }
        let event = rexrs::Event {
            name: "block_event".into(),
            seq: self.seq,
            session_id: Some(session_of(&block).into()),
            payload: json!({"block_id":block,"creator_name":activity::TERMINAL,
                "name":name,"payload":body}),
        };
        let told = vec![(block, what.to_owned(), (v, present))];
        self.wire.push_back(Frame::Event(event, told));
    }

    /// Start a request: its reply's seq is the last event queued now, while what it reads
    /// may also take in changes made before it answers.
    fn start(&mut self, index: usize) {
        let asked = &mut self.asked[index];
        if asked.started.is_none() {
            let told = asked
                .ask
                .values()
                .iter()
                .map(|what| {
                    let held = self.panes[&asked.target][what];
                    (asked.target.clone(), (*what).to_owned(), held)
                })
                .collect();
            asked.started = Some((self.seq, told));
        }
    }

    /// Start a request not started yet, if there is one.
    fn start_one(&mut self, rng: &mut Rng) {
        let waiting: Vec<usize> = (0..self.asked.len())
            .filter(|i| self.asked[*i].started.is_none())
            .collect();
        if !waiting.is_empty() {
            self.start(waiting[rng.below(waiting.len())]);
        }
    }

    /// Answer a request with what the server holds now.
    fn answer(&mut self, index: usize) {
        self.start(index);
        let asked = self.asked.remove(index);
        let (seq, told) = asked.started.unwrap();
        let payload = match asked.ask {
            Ask::View => json!({}),
            Ask::Title => title(self.panes[&asked.target]["title"].0),
            Ask::Process => process(self.panes[&asked.target]["process"].0),
            Ask::Status => json!({"records":RECORDS.iter().filter_map(|id| {
                let (v, present) = self.panes[&asked.target][id];
                let mut r = record(v);
                r["id"] = json!(id);
                present.then_some(r)
            }).collect::<Vec<_>>()}),
        };
        self.wire
            .push_back(Frame::Reply(asked.id, seq, payload, told));
    }
}

/// Where the host loop is: free to take events and replies, waiting in `session.attach`
/// or `session.view` (events are buffered), or inside the selected session's metadata
/// reads (events are queued behind their replies).
#[derive(PartialEq)]
enum Mode {
    Free,
    View(u64, String),
    Batch,
}

/// The host worker's side, with the state its loop keeps, and the newest version of each
/// value a live report or a reply it took told it.
struct Host {
    shared: Shared,
    state: ControlState,
    sweep: status_sweep::Reader,
    mode: Mode,
    events: VecDeque<(rexrs::Event, Told)>,
    /// Replies the transport has handed over: request id, seq, payload, what it tells.
    arrived: Vec<(u64, u64, Value, Told)>,
    /// Requests out: the pane, what was asked, and whether the metadata batch asked it.
    out: HashMap<u64, (String, Ask, bool)>,
    told: HashMap<(String, String), Version>,
    /// The status records live reports named, and the versions they set.
    reported: HashMap<(String, String), HashSet<u64>>,
    next_id: u64,
}

impl Host {
    fn new() -> Self {
        let model = HostModel {
            sessions: SESSIONS
                .iter()
                .map(|id| session::Session {
                    session_id: (*id).into(),
                    label: (*id).into(),
                })
                .collect(),
            views: SESSIONS
                .iter()
                .map(|id| ((*id).to_owned(), view(id)))
                .collect(),
            selected: Some(SESSIONS[0].into()),
            ..Default::default()
        };
        Self {
            shared: Shared {
                dial: Default::default(),
                wake: title_wake::HostWake::new(flume::unbounded().0),
                model: Arc::new(Mutex::new(model)),
            },
            state: ControlState::default(),
            sweep: status_sweep::Reader::default(),
            mode: Mode::Free,
            events: VecDeque::new(),
            arrived: Vec::new(),
            out: HashMap::new(),
            told: HashMap::new(),
            reported: HashMap::new(),
            next_id: 0,
        }
    }

    fn tell(&mut self, told: Told) {
        for (block, what, version) in told {
            let known = self.told.entry((block, what)).or_insert(version);
            if version.0 > known.0 {
                *known = version;
            }
        }
    }

    fn ask(&mut self, server: &mut Server, target: String, ask: Ask, batch: bool) -> u64 {
        self.next_id += 1;
        self.out.insert(self.next_id, (target.clone(), ask, batch));
        server.asked.push(Asked {
            id: self.next_id,
            target,
            ask,
            started: None,
        });
        self.next_id
    }

    /// The paced arm of the host loop starts a background status read.
    fn sweep_read(&mut self, server: &mut Server, block: String) {
        if self.mode != Mode::Free || !self.state.status_queried.insert(block.clone()) {
            return;
        }
        self.ask(server, block, Ask::Status, false);
    }

    /// `attach`, `refresh` and `refresh_background`: a read of the session's layout the
    /// loop waits for.
    fn view_read(&mut self, server: &mut Server, session: &str) {
        if self.mode != Mode::Free {
            return;
        }
        let id = self.ask(server, session.into(), Ask::View, false);
        self.mode = Mode::View(id, session.into());
    }

    /// The person opens a session: it is attached, then its panes' metadata is read.
    fn select(&mut self, server: &mut Server, session: &str) {
        if self.mode != Mode::Free {
            return;
        }
        self.shared.update(|m| m.selected = Some(session.into()));
        self.view_read(server, session);
    }

    /// `query_activity`: what the selected session's panes hold, read once each.
    fn batch(&mut self, server: &mut Server) {
        if self.mode != Mode::Free {
            return;
        }
        let session = self.shared.model.lock().unwrap().selected.clone().unwrap();
        for block in blocks(&session) {
            if !self.state.queried.insert(block.clone()) {
                continue;
            }
            for ask in [Ask::Status, Ask::Title, Ask::Process] {
                if ask == Ask::Status && !self.state.status_queried.insert(block.clone()) {
                    continue;
                }
                self.ask(server, block.clone(), ask, true);
                self.mode = Mode::Batch;
            }
        }
    }

    /// The transport reads the next frame: a reply goes to its request, an event to the loop.
    fn receive(&mut self, server: &mut Server) {
        match server.wire.pop_front() {
            Some(Frame::Event(event, told)) => self.events.push_back((event, told)),
            Some(Frame::Reply(id, seq, payload, told)) => {
                if let Mode::View(waiting, session) = &self.mode
                    && *waiting == id
                {
                    let session = session.clone();
                    self.out.remove(&id);
                    self.mode = Mode::Free;
                    self.state.view_seq.insert(session.clone(), seq);
                    self.state.attached.insert(session.clone());
                    replace_view(
                        &self.shared,
                        &mut self.state,
                        &mut self.sweep,
                        &session,
                        view(&session),
                    );
                } else {
                    self.arrived.push((id, seq, payload, told));
                }
            }
            None => {}
        }
    }

    /// The host loop handles the next live report, when it is free to.
    async fn event(&mut self, control: &mut Client) {
        if self.mode != Mode::Free {
            return;
        }
        let Some((event, told)) = self.events.pop_front() else {
            return;
        };
        handle_event(
            event,
            control,
            &self.shared,
            &mut HashMap::new(),
            &mut self.state,
            &mut self.sweep,
            &keymap::Declared::default(),
            &mut Default::default(),
            &mut Default::default(),
        )
        .await
        .unwrap();
        for (block, what, (version, present)) in &told {
            if RECORDS.contains(&what.as_str()) {
                let versions = self.reported.entry((block.clone(), what.clone()));
                let versions = versions.or_default();
                if *present {
                    versions.insert(*version);
                }
            }
        }
        self.tell(told);
    }

    /// Take a reply that has arrived: a background status read's when the loop is free,
    /// a metadata read's inside the batch. Its seq, if one was taken.
    fn reply(&mut self, rng: &mut Rng) -> Option<u64> {
        let batch = match self.mode {
            Mode::Free => false,
            Mode::Batch => true,
            Mode::View(..) => return None,
        };
        let ready: Vec<usize> = (0..self.arrived.len())
            .filter(|i| self.out[&self.arrived[*i].0].2 == batch)
            .collect();
        if ready.is_empty() {
            return None;
        }
        let (id, seq, value, told) = self.arrived.remove(ready[rng.below(ready.len())]);
        let (block, ask, _) = self.out.remove(&id).unwrap();
        let session = session_of(&block).to_owned();
        let reply = Some(rexrs::Reply { seq, value });
        let name = match ask {
            Ask::Status => "program_status",
            Ask::Title => "title",
            Ask::Process => "process",
            Ask::View => unreachable!("the loop waits for a view"),
        };
        if batch {
            batch::record(&self.shared, &mut self.state, &session, &block, name, reply);
        } else {
            status_sweep::record(&self.shared, &mut self.state, &session, &block, reply);
        }
        self.tell(told);
        if batch && !self.out.values().any(|(_, _, batch)| *batch) {
            self.mode = Mode::Free;
        }
        Some(seq)
    }

    /// The version the client holds of a value, if it holds one.
    fn held(&self, block: &str, what: &str) -> Option<u64> {
        let m = self.shared.model.lock().unwrap();
        match what {
            "title" => m.titles.get(block).map(|(text, _)| version(text)),
            "process" => m.programs.get(block).map(|name| version(name)),
            id => m
                .activity
                .get(block)
                .and_then(|records| records.get(id))
                .map(|r| version(r.app.as_deref().unwrap())),
        }
    }

    /// Nothing the client holds is older than what a live report or a reply it took told it.
    fn check_never_older(&self, server: &Server, run: u64, step: usize) {
        for ((block, what), (told, present)) in &self.told {
            let held = self.held(block, what);
            let fine = match held {
                Some(held) if *present => held >= *told,
                // Set again since the removal: a read may bring that before its event.
                Some(held) => held > *told,
                // Removed since: a read may bring that before its event.
                None => {
                    !present
                        || server
                            .removals
                            .get(&(block.clone(), what.clone()))
                            .is_some_and(|r| r.iter().any(|r| r > told))
                }
            };
            assert!(
                fine,
                "run {run} step {step}: {block} {what:?} holds {held:?} after being told of \
                 version {told} ({})",
                if *present { "set" } else { "removed" }
            );
        }
        // A status record is news exactly when a live report set what it holds, whether
        // the report or a read that holds it came first; one no report named never is.
        let m = self.shared.model.lock().unwrap();
        for (block, records) in &m.activity {
            for (id, record) in records {
                let version = version(record.app.as_deref().unwrap());
                match self.reported.get(&(block.clone(), id.clone())) {
                    Some(versions) if versions.contains(&version) => assert!(
                        record.live,
                        "run {run} step {step}: {block} {id:?} version {version} was reported \
                         live but is not news"
                    ),
                    None => assert!(
                        !record.live,
                        "run {run} step {step}: {block} {id:?} is news no report made"
                    ),
                    Some(_) => {}
                }
            }
        }
    }

    /// Once every request has answered and every frame arrived, the client holds what the
    /// server holds of every value it read or was told about.
    fn check_same(&self, server: &Server, run: u64, step: usize) {
        for (block, values) in &server.panes {
            for (what, (version, present)) in values {
                let held = self.held(block, what);
                let read = if RECORDS.contains(what) {
                    self.state.status_queried.contains(block)
                } else {
                    self.state.queried.contains(block)
                };
                if read || held.is_some() {
                    let expected = present.then_some(*version);
                    assert_eq!(held, expected, "run {run} step {step}: {block} {what:?}");
                }
            }
        }
    }

    fn quiet(&self, server: &Server) -> bool {
        server.wire.is_empty()
            && server.asked.is_empty()
            && self.events.is_empty()
            && self.arrived.is_empty()
            && self.mode == Mode::Free
    }
}

/// Let everything arrive, in any order the host loop could take it, checking on the way
/// that nothing goes back; with `read`, after the client has made every read it makes by
/// itself.
async fn settle(
    host: &mut Host,
    server: &mut Server,
    control: &mut Client,
    rng: &mut Rng,
    read: bool,
    (run, step): (u64, usize),
) {
    for _ in 0..10_000 {
        host.check_never_older(server, run, step);
        if read && host.mode == Mode::Free {
            let panes: Vec<_> = server.panes.keys().cloned().collect();
            for block in panes {
                host.sweep_read(server, block);
            }
            host.batch(server);
        }
        if host.quiet(server) {
            return;
        }
        match rng.below(4) {
            0 if !server.asked.is_empty() => server.answer(rng.below(server.asked.len())),
            1 => host.receive(server),
            2 => host.event(control).await,
            _ => {
                host.reply(rng);
            }
        }
    }
    panic!(
        "delivery did not end: wire {} asked {} events {} arrived {}",
        server.wire.len(),
        server.asked.len(),
        host.events.len(),
        host.arrived.len(),
    );
}

/// How often the orders that matter came up.
#[derive(Debug, Default)]
struct Orders {
    /// A live report taken after a view reply whose seq covers it.
    behind_view: usize,
    /// A reply taken with an older live report still waiting behind it.
    reply_first: usize,
    /// A live report taken with an older reply still waiting.
    event_first: usize,
    settled: usize,
}

#[tokio::test]
async fn reports_reads_and_layout_replies_in_any_order_never_go_back_and_end_as_the_server_is() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (client, _socket) = tokio::join!(transport::control(&endpoint, None), async {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 31).await;
        ws
    });
    let mut control = client.unwrap();
    let mut rng = Rng(0x5eed_0de2_c0de_f00d);
    let mut orders = Orders::default();
    for run in 0..RUNS {
        let mut server = Server::new();
        let mut host = Host::new();
        for step in 0..STEPS {
            let session = SESSIONS[rng.below(SESSIONS.len())];
            match rng.below(18) {
                0..=2 => server.change(&mut rng),
                3 | 4 => {
                    let block = blocks(session)[rng.below(3)].clone();
                    host.sweep_read(&mut server, block);
                }
                5 | 6 => server.start_one(&mut rng),
                7 if !server.asked.is_empty() => server.answer(rng.below(server.asked.len())),
                8 | 9 => host.receive(&mut server),
                10..=12 => {
                    if host.mode == Mode::Free
                        && let Some((event, _)) = host.events.front()
                    {
                        let session = event.session_id.as_deref().unwrap();
                        if event.seq <= host.state.view_seq.get(session).copied().unwrap_or(0) {
                            orders.behind_view += 1;
                        }
                        if host.arrived.iter().any(|(_, seq, ..)| *seq < event.seq) {
                            orders.event_first += 1;
                        }
                    }
                    host.event(&mut control).await
                }
                13 => {
                    let oldest = host.events.front().map(|(e, _)| e.seq);
                    if let (Some(oldest), Some(seq)) = (oldest, host.reply(&mut rng))
                        && oldest <= seq
                    {
                        orders.reply_first += 1;
                    }
                }
                14 => host.view_read(&mut server, session),
                15 => host.select(&mut server, session),
                _ => host.batch(&mut server),
            }
            host.check_never_older(&server, run, step);
            if rng.below(25) == 0 {
                settle(
                    &mut host,
                    &mut server,
                    &mut control,
                    &mut rng,
                    false,
                    (run, step),
                )
                .await;
                host.check_same(&server, run, step);
                orders.settled += 1;
            }
        }
        settle(
            &mut host,
            &mut server,
            &mut control,
            &mut rng,
            true,
            (run, STEPS),
        )
        .await;
        host.check_same(&server, run, STEPS);
    }
    let runs = RUNS as usize;
    assert!(
        orders.behind_view > runs / 10
            && orders.reply_first > runs / 10
            && orders.event_first > runs / 100
            && orders.settled > runs,
        "{orders:?}"
    );
}
