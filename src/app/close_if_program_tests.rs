//! Ask before closing's "If a program is running" choice at every close that asks (#223).
use super::*;
use crate::app::{panel::PaneAction, tabs::TabAction};
use rex_rune::{
    connection::{MAX_UNDO_CLOSE_SECS, titles::Place},
    settings::interface::{CloseConfirm, UndoClose},
};
use serde_json::{Value, json};

/// The split tab on screen (`block:b` focused, `block:c` beside it) and the `single` tab
/// (`block:a`), on API 37, each pane with its own shell in front and its status read.
fn idle(mode: CloseConfirm) -> (Workspace, flume::Receiver<HostCommand>) {
    let (mut ws, rx) = tabbed_workspace("split");
    ws.settings.interface.close_confirm = mode;
    let model = &mut ws.hosts[0].model;
    model.protocol.api_revision = Some(37);
    model.connection_epoch = 7;
    model.attached.insert("s".into());
    for (n, block) in ["block:a", "block:b", "block:c"].into_iter().enumerate() {
        let shell = 100 + n as u64;
        model.places.insert(
            block.into(),
            Place {
                shell: Some(shell),
                ..Place::default()
            },
        );
        model.foreground.insert(block.into(), vec![shell, 1]);
        model.status_read.insert(block.into());
    }
    (ws, rx)
}

/// A program (pid 500) takes the foreground of `block`, under its shell.
fn busy(ws: &mut Workspace, block: &str) {
    ws.hosts[0]
        .model
        .foreground
        .get_mut(block)
        .unwrap()
        .insert(0, 500);
}

type Sent = (&'static str, Value, Option<u64>, Option<u32>);

/// Every close request sent, as (method, payload, the connection it is bound to, seconds
/// held for Undo close).
fn closes(rx: &flume::Receiver<HostCommand>) -> Vec<Sent> {
    rx.try_iter()
        .filter_map(|command| match command {
            HostCommand::Close {
                kind,
                payload,
                epoch,
                undo_for_secs,
            } => Some((kind.method(), payload, epoch, undo_for_secs)),
            _ => None,
        })
        .collect()
}

/// A silent close under If a program is running: bound to the connection it was checked on
/// and held for 600 s.
const QUIET: (Option<u64>, Option<u32>) = (Some(7), Some(600));
/// A confirmed close, as it always was.
const CONFIRMED: (Option<u64>, Option<u32>) = (None, None);

/// A close under Never, as it always was: only a session close is bound to its connection.
fn never(way: Way) -> (Option<u64>, Option<u32>) {
    match way {
        Way::Session => (Some(7), None),
        _ => (None, None),
    }
}

/// The places a person closes from.
#[derive(Clone, Copy, Debug)]
enum Way {
    Pane,
    OtherPanes,
    Tab,
    OtherTabs,
    Session,
    Keyboard,
}

const WAYS: [Way; 6] = [
    Way::Pane,
    Way::OtherPanes,
    Way::Tab,
    Way::OtherTabs,
    Way::Session,
    Way::Keyboard,
];

fn close(ws: &mut Workspace, way: Way) {
    let tx = &mut rune::Tx::default();
    match way {
        Way::Pane => {
            let target = ws.target("block:b").unwrap();
            ws.perform(Intent::Pane(target, PaneAction::Close), tx);
        }
        Way::OtherPanes => {
            let target = ws.target("block:b").unwrap();
            ws.close_other_panes(target, tx);
        }
        Way::Tab => {
            let target = ws.current_tab("split").unwrap();
            ws.perform(Intent::Window(target, TabAction::Close), tx);
        }
        Way::OtherTabs => {
            let target = ws.current_tab("split").unwrap();
            ws.perform(Intent::Window(target, TabAction::CloseOthers), tx);
        }
        Way::Session => ws.close_session_on_screen(tx),
        Way::Keyboard => ws.close_focused(tx),
    }
}

/// The panes each way ends, written out rather than derived from the view.
fn ends(way: Way) -> &'static [&'static str] {
    match way {
        Way::Pane | Way::Keyboard => &["block:b"],
        Way::OtherPanes => &["block:c"],
        Way::Tab => &["block:b", "block:c"],
        Way::OtherTabs => &["block:a"],
        Way::Session => &["block:a", "block:b", "block:c"],
    }
}

/// What each way sends once it goes ahead, bound and held as `hold` says.
fn sent(way: Way, hold: (Option<u64>, Option<u32>)) -> Vec<Sent> {
    let (method, payload) = match way {
        Way::Pane | Way::Keyboard => ("block.close", json!({"block_id":"block:b"})),
        Way::OtherPanes => ("block.close", json!({"block_id":"block:c"})),
        Way::Tab => ("session.close_window", json!({"window_id":"split"})),
        Way::OtherTabs => ("session.close_window", json!({"window_id":"single"})),
        Way::Session => ("session.destroy", json!({})),
    };
    let mut payload = payload;
    payload["session_id"] = json!("s");
    vec![(method, payload, hold.0, hold.1)]
}

fn asks(ws: &Workspace, way: Way) -> bool {
    let method = sent(way, CONFIRMED)[0].0;
    ws.panel
        .as_ref()
        .is_some_and(|p| matches!(&p.kind, PanelKind::Confirm { method: m, .. } if m == method))
}

#[test]
fn by_state_middle_click_checks_the_clicked_tab_for_a_quiet_close() {
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    busy(&mut ws, "block:b");
    ws.set_tab_position(rex_rune::settings::TabPosition::ByState);
    let key = ws
        .terminals_by_state(std::time::Instant::now())
        .into_iter()
        .find(|t| t.tab.id == "single")
        .unwrap()
        .key();
    let mut rt = runtime(ws);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    let [x, y, w, h] = super::pane_verb_tests::rect(&rt, &key);
    rt.button_down(x + w / 2., y + h / 2., rune::PointerButton::Middle);
    rt.button_up(x + w / 2., y + h / 2., rune::PointerButton::Middle);
    rt.frame(1. / 60.);
    assert!(rt.state.panel.is_none());
    assert_eq!(closes(&rx), sent(Way::OtherTabs, QUIET));
}

#[test]
fn idle_shells_close_without_asking_and_are_held_for_ten_minutes() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        close(&mut ws, way);
        assert!(ws.panel.is_none(), "{way:?}");
        assert_eq!(closes(&rx), sent(way, QUIET), "{way:?}");
    }
    assert_eq!(MAX_UNDO_CLOSE_SECS, 600);
}

#[test]
fn a_program_in_any_pane_that_would_end_asks_the_usual_question() {
    for way in WAYS {
        for pane in ["block:a", "block:b", "block:c"] {
            let (mut ws, rx) = idle(CloseConfirm::IfProgram);
            busy(&mut ws, pane);
            close(&mut ws, way);
            if ends(way).contains(&pane) {
                assert!(asks(&ws, way), "{way:?} with {pane} busy");
                assert!(rx.is_empty(), "{way:?} with {pane} busy");
                // Confirming sends what it always has, held for the default minute.
                ws.submit(&mut rune::Tx::default());
                assert_eq!(
                    closes(&rx),
                    sent(way, CONFIRMED),
                    "{way:?} with {pane} busy"
                );
            } else {
                assert!(ws.panel.is_none(), "{way:?} with {pane} busy");
                assert_eq!(closes(&rx), sent(way, QUIET), "{way:?} with {pane} busy");
            }
        }
    }
}

#[test]
fn working_or_waiting_asks_and_an_older_server_asks() {
    use rex_rune::connection::activity::{ProgramState, StatusRecord};
    for state in [ProgramState::Working, ProgramState::Blocked] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.activity.insert(
            "block:b".into(),
            [(
                String::new(),
                StatusRecord {
                    state,
                    ..StatusRecord::default()
                },
            )]
            .into(),
        );
        close(&mut ws, Way::Pane);
        assert!(asks(&ws, Way::Pane), "{state:?}");
        assert!(rx.is_empty());
    }
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.protocol.api_revision = Some(32);
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");
    }
}

#[test]
fn always_and_never_ignore_what_is_running() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::Always);
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");

        let (mut ws, rx) = idle(CloseConfirm::Never);
        for pane in ["block:a", "block:b", "block:c"] {
            busy(&mut ws, pane);
        }
        close(&mut ws, way);
        assert!(ws.panel.is_none(), "{way:?}");
        assert_eq!(closes(&rx), sent(way, never(way)), "{way:?}");
    }
}

#[test]
fn returned_actions_and_unclear_keyboard_targets_still_ask() {
    for action in [
        "client.close",
        "pane.close",
        "pane.close_others",
        "client.tab.close",
        "client.tab.close_others",
    ] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        queue_close_action(&mut ws, action);
        assert!(
            matches!(&ws.panel.as_ref().unwrap().kind, PanelKind::Confirm { .. }),
            "{action}"
        );
        assert!(closes(&rx).is_empty(), "{action}");
    }

    // Focus missing, or on a pane of the other tab: the whole tab, behind its question.
    for focused in [None, Some("block:a")] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
            focused.map(str::to_owned);
        close(&mut ws, Way::Keyboard);
        assert!(asks(&ws, Way::Tab), "{focused:?}");
        assert!(rx.is_empty(), "{focused:?}");
    }
}

#[test]
fn a_session_with_no_tabs_keeps_its_empty_check() {
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.hosts[0]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .windows
        .clear();
    close(&mut ws, Way::Session);
    assert!(ws.panel.is_none());
    assert!(matches!(
        &rx.try_iter().collect::<Vec<_>>()[..],
        [HostCommand::CheckEmptySession { epoch: 7, session, .. }] if session == "s"
    ));
}

#[test]
fn a_cached_view_this_connection_never_attached_asks() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.attached.clear();
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");
    }
}

#[test]
fn close_confirm_never_skips_ordinary_programs_but_asks_when_listed_program_runs() {
    // 1. Ordinary program (`vim`) closes without asking even on Rex API 31.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.hosts[0].model.protocol.api_revision = Some(31);
    ws.settings.interface.close_confirm_programs = vec!["zaly".into()];
    ws.hosts[0]
        .model
        .programs
        .insert("block:a".into(), "vim".into());
    ws.hosts[0]
        .model
        .programs
        .insert("block:b".into(), "zsh".into());
    close(&mut ws, Way::Tab);
    assert!(
        ws.panel.is_none(),
        "ordinary programs must close without asking"
    );
    assert!(
        closes(&rx)
            .iter()
            .any(|(method, _, _, _)| *method == "session.close_window"),
        "tab close request sent immediately"
    );

    // 2. Protected program (`zaly.ts` under `bun`) triggers confirmation for pane, tab, and session.
    for way in [Way::Pane, Way::Tab, Way::Session] {
        let (mut ws, rx) = idle(CloseConfirm::Never);
        ws.hosts[0].model.protocol.api_revision = Some(31);
        ws.settings.interface.close_confirm_programs = vec!["zaly".into()];
        ws.hosts[0]
            .model
            .programs
            .insert("block:b".into(), "zaly.ts".into());
        ws.hosts[0]
            .model
            .executables
            .insert("block:b".into(), "bun".into());
        close(&mut ws, way);
        assert!(asks(&ws, way), "protected program must confirm on {way:?}");
        assert!(
            rx.is_empty(),
            "must not close before confirmation on {way:?}"
        );
    }
}

/// What each Undo Close time limit asks a close to be held for: none is the default minute,
/// which the worker says, and 0 is no hold.
fn limit_held(limit: UndoClose) -> Option<u32> {
    match limit {
        UndoClose::Off => Some(0),
        UndoClose::Seconds30 => Some(30),
        UndoClose::Minute => None,
        UndoClose::Minutes2 => Some(120),
        UndoClose::Minutes5 => Some(300),
    }
}

#[test]
fn the_undo_close_time_limit_sets_how_long_an_asked_or_unasked_close_is_held() {
    for limit in UndoClose::ALL {
        for way in WAYS {
            // Behind its question, confirmed.
            let (mut ws, rx) = idle(CloseConfirm::Always);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            assert!(asks(&ws, way) && rx.is_empty(), "{limit:?} {way:?}");
            ws.submit(&mut rune::Tx::default());
            let held = limit_held(limit);
            assert_eq!(closes(&rx), sent(way, (None, held)), "{limit:?} {way:?}");

            // Under Never, with no question.
            let (mut ws, rx) = idle(CloseConfirm::Never);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            let bound = never(way).0;
            assert_eq!(closes(&rx), sent(way, (bound, held)), "{limit:?} {way:?}");
        }
    }
}

#[test]
fn a_close_that_skipped_its_question_is_held_ten_minutes_whatever_the_limit() {
    for limit in UndoClose::ALL {
        for way in WAYS {
            let (mut ws, rx) = idle(CloseConfirm::IfProgram);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            assert!(ws.panel.is_none(), "{limit:?} {way:?}");
            assert_eq!(closes(&rx), sent(way, QUIET), "{limit:?} {way:?}");
        }
        // The same mode's question, once answered, follows the limit like any other.
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.settings.interface.undo_close = limit;
        busy(&mut ws, "block:b");
        close(&mut ws, Way::Pane);
        ws.submit(&mut rune::Tx::default());
        assert_eq!(
            closes(&rx),
            sent(Way::Pane, (None, limit_held(limit))),
            "{limit:?}"
        );
    }
}

#[test]
fn undo_close_is_offered_with_the_limit_off_only_while_rex_may_still_hold_a_close() {
    use crate::app::{actions, commands::UNDO_CLOSE_OFF};
    let undo = |ws: &Workspace| {
        ws.commands()
            .into_iter()
            .find(|row| row.id == actions::UNDO_CLOSE)
            .unwrap()
            .entry
    };
    let asked = |ws: &mut Workspace, rx: &flume::Receiver<HostCommand>| {
        rx.drain();
        ws.undo_close();
        rx.try_iter()
            .any(|command| matches!(command, HostCommand::UndoClose { epoch: 7 }))
    };

    // Off, and nothing this client closed is held: no offer, and the reason is said.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(!undo(&ws).enabled);
    assert_eq!(undo(&ws).detail, UNDO_CLOSE_OFF);
    assert!(!asked(&mut ws, &rx));
    assert_eq!(ws.notices.last().unwrap().text, UNDO_CLOSE_OFF);
    // A close sent with the limit Off is not held, so there is still nothing to undo.
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, (None, Some(0))));
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));

    // A close that skipped its question is held for ten minutes even then.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(!undo(&ws).enabled);
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));

    // Rex's answers and reconnects never change the gate (round 2's sequence): a second
    // undo before the UI syncs, then a silent close, then the answers, the second empty.
    // Rex holds that new close, so the command stays offered.
    let answer = |ws: &mut Workspace, notice: Option<&str>| {
        let mut model = ws.hosts[0].model.clone();
        model.notice = notice.map(Into::into);
        *ws.hosts[0].connection.model.lock().unwrap() = model;
        ws.sync(0, &mut rune::Tx::default());
    };
    assert!(asked(&mut ws, &rx));
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    answer(&mut ws, None);
    answer(&mut ws, Some("Nothing to reopen"));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    // After an undo it can stay offered until the time passes: pressing it then shows
    // Rex's "Nothing to reopen", never a refusal of a close Rex still holds. A reconnect
    // leaves the time as it was.
    let id = ws.hosts[0].id;
    let held = ws.undo_until[&id];
    let mut model = ws.hosts[0].model.clone();
    model.connection_epoch += 1;
    *ws.hosts[0].connection.model.lock().unwrap() = model;
    ws.sync(0, &mut rune::Tx::default());
    assert_eq!(ws.undo_until[&id], held);
    assert!(undo(&ws).enabled);

    // Expiry: offered before the deadline, unavailable once it has passed.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Off;
    close(&mut ws, Way::Pane);
    rx.drain();
    let now = std::time::Instant::now();
    let id = ws.hosts[0].id;
    ws.undo_until
        .insert(id, now + std::time::Duration::from_secs(1));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    ws.undo_until
        .insert(id, now - std::time::Duration::from_millis(1));
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));
    assert_eq!(undo(&ws).detail, UNDO_CLOSE_OFF);

    // A later, shorter hold never shortens an earlier, longer one.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    let id = ws.hosts[0].id;
    let long = ws.undo_until[&id];
    ws.settings.interface.close_confirm = CloseConfirm::Never;
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, (None, Some(30))));
    assert_eq!(ws.undo_until[&id], long);
    let left = long - std::time::Instant::now();
    assert!((590..=600).contains(&left.as_secs()), "{left:?}");
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));

    // A close held under an earlier limit keeps its undo after the limit is turned off,
    // until its time is up.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    let id = ws.hosts[0].id;
    *ws.undo_until.get_mut(&id).unwrap() = std::time::Instant::now();
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));

    // An API 20 to 32 server holds any close that is not Off for its own minute.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.hosts[0].model.protocol.api_revision = Some(21);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    let held = ws.undo_until[&ws.hosts[0].id] - std::time::Instant::now();
    assert!((55..=60).contains(&held.as_secs()), "{held:?}");
    rx.drain();

    // With any limit but Off the command is offered as it always was, whatever this
    // client noted of its holds.
    for limit in UndoClose::ALL.into_iter().filter(|l| *l != UndoClose::Off) {
        let (mut ws, rx) = idle(CloseConfirm::Always);
        ws.settings.interface.undo_close = limit;
        assert!(undo(&ws).enabled && asked(&mut ws, &rx), "{limit:?}");
        let past = std::time::Instant::now() - std::time::Duration::from_secs(1);
        ws.undo_until.insert(ws.hosts[0].id, past);
        assert!(undo(&ws).enabled && asked(&mut ws, &rx), "{limit:?}");
    }
}

/// A Rex server on API 37 for a real host worker, which holds every close for Undo close as
/// Rex does. Session "s" shows the split tab, `block:b` and `block:c`, each a shell at its
/// prompt, and the view never changes: a held pane stays known, so it can close again.
struct HoldingRex {
    endpoint: String,
    /// What it answered, in order: each close with the seconds it was held for, each undo as
    /// `restored` or `nothing`, and `sentinel`.
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl HoldingRex {
    #[allow(clippy::result_large_err)] // tungstenite's callback fixes the error type.
    fn serve() -> Self {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::{Message, handshake::server::Response};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let rex = Self {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            log: Default::default(),
        };
        let log = rex.log.clone();
        let terminal = rex_rune::connection::activity::TERMINAL;
        let view = json!({"session_id": "s", "revision": 1, "active_window_id": "split",
            "windows": [{"window_id": "split", "label": "dev", "focused_block_id": "block:b",
                "layers": [{"kind": "tiled", "layout": {"split": {"direction": "horizontal",
                    "ratio": 0.5, "before": {"block_id": "block:b"},
                    "after": {"block_id": "block:c"}}},
                "blocks": [{"block_id": "block:b", "creator_name": terminal},
                    {"block_id": "block:c", "creator_name": terminal}]}]}]});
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
                    "api_revision": 37, "limits": {"max_message_bytes": 65536},
                    "client": {"id": "client:test", "reconnect_token": "test-token"}});
                ws.send(text(welcome)).await.unwrap();
                let mut held = 0;
                while let Some(Ok(frame)) = ws.next().await {
                    let Message::Text(frame) = frame else {
                        if frame.is_close() {
                            return;
                        }
                        continue;
                    };
                    let request: Value = serde_json::from_str(&frame).unwrap();
                    let method = request["method"].as_str().unwrap_or_default();
                    let mut said = None;
                    let answer = match method {
                        "session.bootstrap" => {
                            let mut boot = json!(rexrs::api::session::BootstrapResponse {
                                client_id: "client:test".into(),
                                ..Default::default()
                            });
                            boot["attach_all"] =
                                json!({"sessions": [{"session_id": "s", "label": "s"}]});
                            boot["selected_session"] = json!({
                                "session": {"session_id": "s", "label": "s"},
                                "view": view.clone()});
                            Ok(boot)
                        }
                        "session.attach" => Ok(json!({"client_id": "client:test", "view": view})),
                        "session.view" => Ok(view.clone()),
                        "session.attach_all" => {
                            Ok(json!({"sessions": [{"session_id": "s", "label": "s"}]}))
                        }
                        "block.close" | "session.close_window" | "session.destroy" => {
                            held += 1;
                            let secs = &request["payload"]["undoable_for_secs"];
                            said = Some(format!("{method} {secs}"));
                            Ok(json!({}))
                        }
                        "client.undo_close" if held > 0 => {
                            held -= 1;
                            said = Some("client.undo_close restored".into());
                            Ok(json!({"session_id": "s", "window_id": "split",
                                "block_id": "block:b"}))
                        }
                        "client.undo_close" => {
                            said = Some("client.undo_close nothing".into());
                            Err(json!({"code": "not_found", "message": "Nothing to reopen",
                                "status": 404}))
                        }
                        "test.sentinel" => {
                            said = Some("sentinel".into());
                            Ok(json!({}))
                        }
                        m if m == format!("{terminal}.program_status") => {
                            Ok(json!({"records": []}))
                        }
                        m if m == format!("{terminal}.title") => Ok(json!({"title": "~"})),
                        m if m == format!("{terminal}.process") => {
                            Ok(json!({"foreground": {"name": "zsh", "pid": 10}}))
                        }
                        _ => Ok(json!({})),
                    };
                    let reply = match answer {
                        Ok(payload) => json!({"type": "response", "id": request["id"],
                            "seq": 10, "payload": payload}),
                        Err(error) => json!({"type": "response", "id": request["id"],
                            "error": error}),
                    };
                    // Logged only once answered, so a test waiting for an entry knows the
                    // worker has the reply.
                    let sent = ws.send(text(reply)).await;
                    log.lock()
                        .unwrap()
                        .push(said.unwrap_or_else(|| method.to_owned()));
                    if sent.is_err() {
                        return;
                    }
                }
            });
        });
        rex
    }

    /// The closes, undos and sentinels it answered, in order.
    fn answered(&self) -> Vec<String> {
        let log = self.log.lock().unwrap();
        let kept = ["block.close", "client.undo_close", "sentinel"];
        log.iter()
            .filter(|entry| kept.iter().any(|k| entry.starts_with(k)))
            .cloned()
            .collect()
    }

    /// Wait until the host worker has had every reply to what was sent before: it sends the
    /// sentinel only once it has finished the commands ahead of it.
    fn settled(&self, ws: &mut Workspace) {
        let before = self.answered().len();
        ws.send(
            0,
            HostCommand::Request {
                method: "test.sentinel".into(),
                payload: json!({}),
            },
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while self.answered().len() <= before
            || self.answered().last().map(String::as_str) != Some("sentinel")
        {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the worker: {:?}",
                self.log.lock().unwrap()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// Issue #389: the round 2 sequence of #388 through the production host worker and the
/// replies of a Rex server, not an injected notice. With the Undo Close time limit Off, a
/// silent close is undone twice (Rex restores it, then has nothing to reopen) and a second
/// silent close follows, all before the UI syncs. Rex still holds that newer close, so Undo
/// close must stay offered until its time is up, whatever the earlier answers were (#388
/// invariant I1: never blocked while a hold this client created is inside its time).
#[test]
fn undo_close_stays_offered_for_a_newer_held_close_whatever_rex_answered_before_the_sync() {
    use crate::app::{actions, commands::UNDO_CLOSE_OFF};
    use rex_rune::connection::quiet_close::{Closing, quiet};
    let undo = |ws: &Workspace| {
        ws.commands()
            .into_iter()
            .find(|row| row.id == actions::UNDO_CLOSE)
            .unwrap()
            .entry
    };
    let rex = HoldingRex::serve();
    let mut ws = workspace();
    ws.settings.interface.close_confirm = CloseConfirm::IfProgram;
    ws.settings.interface.undo_close = UndoClose::Off;
    ws.hosts[0].connection =
        HostConnection::spawn(rex.endpoint.clone(), None, None, None, false, None);
    let closing = ["block:b".to_owned()];
    let closing = Closing::Panes {
        session: "s",
        blocks: &closing,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while !quiet(&ws.hosts[0].connection.model.lock().unwrap(), closing) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for a shell at its prompt in block:b: {}, {:?}",
            ws.hosts[0].connection.model.lock().unwrap().status,
            rex.log.lock().unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ws.sync(0, &mut rune::Tx::default());
    let epoch = ws.hosts[0].model.connection_epoch;
    assert!(!undo(&ws).enabled, "Off, and nothing is held yet");

    // Round 2's sequence, with no sync from here until every reply is in: a silent close,
    // two undos (Rex restores it, then has nothing to reopen), then a newer silent close.
    close(&mut ws, Way::Pane);
    assert!(ws.panel.is_none(), "an idle shell closes without asking");
    assert!(undo(&ws).enabled);
    ws.undo_close();
    ws.undo_close();
    let newer = std::time::Instant::now();
    close(&mut ws, Way::Pane);
    assert!(ws.panel.is_none());
    rex.settled(&mut ws);
    assert_eq!(
        rex.answered(),
        [
            "block.close 600",
            "client.undo_close restored",
            "client.undo_close nothing",
            "block.close 600",
            "sentinel",
        ]
    );
    ws.sync(0, &mut rune::Tx::default());
    assert_eq!(ws.hosts[0].model.connection_epoch, epoch, "no reconnect");

    // Rex holds the newer close for ten minutes, so the command is still offered and its
    // time is that close's own.
    assert!(undo(&ws).enabled, "{}", undo(&ws).detail);
    let id = ws.hosts[0].id;
    let held = std::time::Duration::from_secs(MAX_UNDO_CLOSE_SECS.into());
    assert!(ws.undo_until[&id] >= newer + held);
    // And pressing it brings back the pane Rex still held.
    ws.undo_close();
    rex.settled(&mut ws);
    assert_eq!(
        rex.answered()[5..],
        ["client.undo_close restored", "sentinel"]
    );
    ws.sync(0, &mut rune::Tx::default());
    assert!(undo(&ws).enabled, "offered until the time passes");

    // Ten minutes on, the newer close's hold is over: the command is blocked with the
    // reason, and nothing reaches Rex.
    *ws.undo_until.get_mut(&id).unwrap() -= held;
    assert!(!undo(&ws).enabled);
    assert_eq!(undo(&ws).detail, UNDO_CLOSE_OFF);
    ws.undo_close();
    assert_eq!(ws.notices.last().unwrap().text, UNDO_CLOSE_OFF);
    rex.settled(&mut ws);
    assert_eq!(rex.answered()[7..], ["sentinel"]);
}
