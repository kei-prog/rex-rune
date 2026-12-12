//! The "If a program is running" predicate over a hand-built host model.
use super::*;
use crate::connection::{UNDO_CLOSE_SECS_MIN_API_REVISION, activity::StatusRecord, titles::Place};
use serde_json::json;

const SESSION: &str = "s";

/// Tab `one` holds `a`; tab `two` holds tiled `b` and floating `c`. Every pane shows its own
/// shell (pid 100 + n) with its status read and nothing reported, on API 37.
fn model() -> HostModel {
    let mut model = HostModel {
        connected: true,
        ..HostModel::default()
    };
    model.protocol.api_revision = Some(37);
    model.attached.insert(SESSION.into());
    model.views.insert(
        SESSION.into(),
        serde_json::from_value(json!({
            "revision": 1,
            "session_id": SESSION,
            "windows": [
                {"window_id": "one", "layers": [{"kind": "tiled", "layout": {"block_id": "a"},
                    "blocks": [{"block_id": "a"}]}]},
                {"window_id": "two", "layers": [
                    {"kind": "tiled", "layout": {"block_id": "b"}, "blocks": [{"block_id": "b"}]},
                    {"kind": "floating", "layer_id": "f", "layout": {"block_id": "c"},
                        "blocks": [{"block_id": "c"}]}]}
            ]
        }))
        .unwrap(),
    );
    for (n, block) in ["a", "b", "c"].into_iter().enumerate() {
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
    model
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn panes<'a>(blocks: &'a [String]) -> Closing<'a> {
    Closing::Panes {
        session: SESSION,
        blocks,
    }
}

fn tabs<'a>(windows: &'a [String]) -> Closing<'a> {
    Closing::Tabs {
        session: SESSION,
        windows,
    }
}

/// Whether each way of closing pane `c` is quiet: alone, with `a`, its tab, both tabs and
/// the session.
fn quiet_with_c(model: &HostModel) -> [bool; 5] {
    [
        quiet(model, panes(&ids(&["c"]))),
        quiet(model, panes(&ids(&["a", "c"]))),
        quiet(model, tabs(&ids(&["two"]))),
        quiet(model, tabs(&ids(&["one", "two"]))),
        quiet(model, Closing::Session(SESSION)),
    ]
}

fn record(state: ProgramState) -> std::collections::BTreeMap<String, StatusRecord> {
    [(
        String::new(),
        StatusRecord {
            state,
            ..StatusRecord::default()
        },
    )]
    .into()
}

#[test]
fn idle_shells_close_quietly_at_every_scope() {
    let model = model();
    assert!(quiet_with_c(&model).iter().all(|q| *q));
    assert!(quiet(&model, tabs(&ids(&["one"]))));
}

#[test]
fn a_program_in_front_of_the_shell_asks() {
    let mut model = model();
    // `vim` (pid 500) runs under c's shell (102).
    model.foreground.insert("c".into(), vec![500, 102, 1]);
    assert!(quiet_with_c(&model).iter().all(|q| !q));
    assert!(
        quiet(&model, tabs(&ids(&["one"]))),
        "tab one does not hold c"
    );
    assert!(quiet(&model, panes(&ids(&["a", "b"]))));
}

#[test]
fn an_unknown_foreground_or_shell_asks() {
    for unknown in [
        "foreground",
        "empty foreground",
        "shell",
        "place",
        "status read",
    ] {
        let mut model = model();
        match unknown {
            "foreground" => {
                model.foreground.remove("c");
            }
            "empty foreground" => {
                model.foreground.insert("c".into(), vec![]);
            }
            // A terminal that started something other than a shell.
            "shell" => model.places.get_mut("c").unwrap().shell = None,
            "place" => {
                model.places.remove("c");
            }
            _ => {
                model.status_read.remove("c");
            }
        }
        assert!(quiet_with_c(&model).iter().all(|q| !q), "{unknown}");
        assert!(quiet(&model, tabs(&ids(&["one"]))), "{unknown}");
    }
}

#[test]
fn working_or_waiting_asks_and_finished_states_do_not() {
    for (state, asks) in [
        (ProgramState::Working, true),
        (ProgramState::Blocked, true),
        (ProgramState::Idle, false),
        (ProgramState::Done, false),
        // The program that failed has already left the shell in front; closing ends
        // nothing but its report, which Activity and Undo close keep within reach.
        (ProgramState::Error, false),
    ] {
        let mut model = model();
        model.activity.insert("c".into(), record(state));
        assert!(quiet_with_c(&model).iter().all(|q| *q != asks), "{state:?}");
    }
    // Any of a pane's records counts, not only its root record.
    let mut model = model();
    let mut records = record(ProgramState::Done);
    records.insert(
        "agent".into(),
        StatusRecord {
            state: ProgramState::Blocked,
            ..StatusRecord::default()
        },
    );
    model.activity.insert("c".into(), records);
    assert!(quiet_with_c(&model).iter().all(|q| !q));
}

#[test]
fn servers_that_cannot_hold_a_close_long_or_are_offline_ask() {
    for revision in [
        None,
        Some(0),
        Some(20),
        Some(UNDO_CLOSE_SECS_MIN_API_REVISION - 1),
    ] {
        let mut model = model();
        model.protocol.api_revision = revision;
        assert!(quiet_with_c(&model).iter().all(|q| !q), "{revision:?}");
    }
    let mut model = model();
    model.protocol.api_revision = Some(UNDO_CLOSE_SECS_MIN_API_REVISION);
    assert!(quiet_with_c(&model).iter().all(|q| *q));
    model.connected = false;
    assert!(quiet_with_c(&model).iter().all(|q| !q));
}

#[test]
fn targets_the_view_cannot_account_for_ask() {
    let model = model();
    // A pane or tab the view does not hold, and nothing at all.
    for closing in [
        panes(&ids(&["a", "gone"])),
        panes(&[]),
        tabs(&ids(&["one", "gone"])),
        tabs(&[]),
        Closing::Session("other"),
    ] {
        assert!(!quiet(&model, closing), "{closing:?}");
    }

    // A view cached without this connection ever attaching: Rex would not hold the close.
    let mut unattached = model.clone();
    unattached.attached.clear();
    assert!(quiet_with_c(&unattached).iter().all(|q| !q));
    assert!(!quiet(&unattached, tabs(&ids(&["one"]))));

    // A session read only for Activity has not been opened here.
    let mut background = model.clone();
    background.background_views.insert(SESSION.into());
    assert!(!quiet(&background, Closing::Session(SESSION)));
    assert!(!quiet(&background, panes(&ids(&["a"]))));

    // A session with no tabs: the empty-session check decides, not this.
    let mut empty = model.clone();
    empty.views.get_mut(SESSION).unwrap().windows.clear();
    assert!(!quiet(&empty, Closing::Session(SESSION)));

    // A pane the view lists without an ID could be anything.
    let mut nameless = model;
    nameless.views.get_mut(SESSION).unwrap().windows[1].layers[0].blocks[0].block_id = None;
    assert!(!quiet(&nameless, tabs(&ids(&["two"]))));
    assert!(!quiet(&nameless, Closing::Session(SESSION)));
    assert!(quiet(&nameless, tabs(&ids(&["one"]))));
}

#[test]
fn interrupted_program_report_stops_matching_when_shell_returns() {
    let mut m = model();
    let patterns = ids(&["zaly"]);
    let windows = ids(&["one"]);
    let mut reports = record(ProgramState::Working);
    reports.get_mut("").unwrap().app = Some("zaly".into());
    m.activity.insert("a".into(), reports);
    m.foreground.insert("a".into(), vec![200, 100, 1]);
    assert!(matches_program(&m, tabs(&windows), &patterns));

    m.foreground.insert("a".into(), vec![100, 1]);
    m.programs.insert("a".into(), "zsh".into());
    assert!(!matches_program(&m, tabs(&windows), &patterns));
}

#[test]
fn matches_program_detects_script_stem_ancestors_and_ignores_other_programs() {
    let mut m = model();
    // Simulate older Rex API 31 (where `quiet` is false) — protected program check still works.
    m.protocol.api_revision = Some(31);
    let patterns = vec!["zaly".to_owned()];

    // Plain shell and unrelated programs do not match.
    m.programs.insert("a".into(), "zsh".into());
    m.programs.insert("b".into(), "vim".into());
    assert!(!matches_program(&m, tabs(&ids(&["one"])), &patterns));
    assert!(!matches_program(&m, panes(&ids(&["a", "b"])), &patterns));

    // `bun .../bin/zaly.ts` sets program="zaly.ts", executable="bun", script=".../zaly.ts".
    m.programs.insert("c".into(), "zaly.ts".into());
    m.executables.insert("c".into(), "bun".into());
    m.scripts.insert(
        "c".into(),
        "/home/kei/ghq/github.com/kei-prog/zaly/packages/cli/bin/zaly.ts".into(),
    );
    assert!(matches_program(&m, panes(&ids(&["c"])), &patterns));
    assert!(matches_program(&m, tabs(&ids(&["two"])), &patterns));
    assert!(matches_program(&m, Closing::Session(SESSION), &patterns));
    assert!(!matches_program(&m, tabs(&ids(&["one"])), &patterns));

    // Child editor (`nvim`) running inside `zaly.ts` still matches via ancestor chain.
    m.programs.insert("c".into(), "nvim".into());
    m.executables.insert("c".into(), "nvim".into());
    m.scripts.remove("c");
    m.process_ancestors
        .insert("c".into(), vec!["zaly.ts".into(), "bun".into()]);
    assert!(matches_program(&m, tabs(&ids(&["two"])), &patterns));

    // Unvisited background view or missing process metadata conservatively requires confirmation.
    let mut bg = model();
    bg.background_views.insert(SESSION.into());
    assert!(matches_program(&bg, Closing::Session(SESSION), &patterns));

    let mut no_proc = model();
    no_proc.foreground.remove("a");
    no_proc.programs.remove("a");
    no_proc.executables.remove("a");
    no_proc.scripts.remove("a");
    assert!(matches_program(&no_proc, tabs(&ids(&["one"])), &patterns));

    // Missing session view conservatively returns true when patterns are configured.
    m.views.clear();
    assert!(matches_program(&m, Closing::Session(SESSION), &patterns));
}
