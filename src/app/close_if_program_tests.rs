//! Ask before closing's "If a program is running" choice at every close that asks (#223).
use super::*;
use crate::app::{panel::PaneAction, tabs::TabAction};
use rex_rune::{
    connection::{MAX_UNDO_CLOSE_SECS, titles::Place},
    settings::interface::CloseConfirm,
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
