//! Commands: the pinned list of rows, its groups and search, the hints, and the actions the
//! list gained (sessions, hosts, view, app and the host's own).
use super::*;
use crate::app::{
    about, actions,
    commands::{self, Run},
    navigation::Visit,
};
use rex_rune::settings::PaneDensity;
use rexrs::api::client::{Binding, InspectResponseAction};
use serde_json::{Value, json};

/// Every row Commands lists for `fixture()`, in order. A row leaving this list is a command
/// someone can no longer reach: remove its id here only on purpose. `host.start_server`,
/// `host.check_key`, `host.install_rex`, `app.update`, `app.config_reload_home` and
/// `app.config_path_home` are listed only while they apply.
const IDS: &[&str] = &[
    "session.switch",
    "client.activity",
    "client.activity.priority",
    "client.activity.session",
    "client.ports",
    "client.program_resume",
    "session.new",
    "session.rename",
    "session.next",
    "session.previous",
    "history.back",
    "history.forward",
    "focus_history.reverse",
    "focus_history.session",
    "session.refresh",
    "session.close",
    "tab.new",
    "tab.rename",
    "tab.next",
    "tab.previous",
    "tab.next_global",
    "tab.previous_global",
    "focus_history.tab",
    "tab.move_to_previous_session",
    "tab.move_to_next_session",
    "tab.mute",
    "tab.move_left",
    "tab.move_right",
    "tab.close_others",
    "tab.close",
    "pane.copy",
    "pane.paste",
    "pane.select_all",
    "pane.copy_mode",
    "pane.hints",
    "pane.hints.copy",
    "pane.search",
    "pane.find_next",
    "pane.find_previous",
    "pane.split.right",
    "pane.split.left",
    "pane.split.down",
    "pane.split.up",
    "pane.split.best_fit",
    "pane.zoom",
    "pane.float",
    "pane.new_floating",
    "pane.minimize_layer",
    "pane.restore_layer",
    "pane.raise_layer",
    "pane.return_to_tiles",
    "pane.focus.next",
    "pane.focus.previous",
    "focus_history.pane",
    "pane.focus.left",
    "pane.focus.right",
    "pane.focus.up",
    "pane.focus.down",
    "pane.move.left",
    "pane.move.right",
    "pane.move.up",
    "pane.move.down",
    "pane.resize.left",
    "pane.resize.right",
    "pane.resize.up",
    "pane.resize.down",
    "pane.balance",
    "pane.move_to_tab",
    "pane.prompt_previous",
    "pane.prompt_next",
    "pane.page_up",
    "pane.page_down",
    "pane.rename",
    "pane.copy_id",
    "pane.download",
    "pane.insert_path",
    "pane.go_to_directory",
    "pane.clear",
    "pane.reset",
    "pane.reconnect",
    "pane.close_focused",
    "pane.close_others",
    "pane.close",
    "pane.close_layer",
    "host.switch",
    "host.add",
    "host.edit",
    "host.shell",
    "host.remote_control",
    "host.pair_device",
    "host.pairing.open",
    "host.reconnect",
    "client.undo_close",
    "host.filter",
    "host.collapse_others",
    "host.stop_server",
    "host.remove",
    "view.sidebar",
    "view.sidebar_activity",
    "view.tab_position",
    "view.tabs_by_state",
    "view.pane_density",
    "view.toolbar",
    "view.full_screen",
    "view.pane_headers",
    "view.terminal_theme",
    "view.interface_theme",
    "view.zoom.in",
    "view.zoom.out",
    "view.zoom.reset",
    "view.font.increase",
    "view.font.decrease",
    "view.font.reset",
    "app.shortcuts",
    "app.settings",
    "app.downloads",
    "app.check_updates",
    "app.about",
    "app.help",
    "app.report_issue",
    "app.copy_version",
    "app.copy_debug",
    "app.config_reload",
    "app.config_path",
    "app.mode_exit",
    "app.mode_exit_all",
    "app.close",
];

/// Two connected hosts: test-0 on session "s" (of "s" and "t") showing its split tab "dev",
/// and test-1 with session "u".
fn fixture() -> (
    Workspace,
    flume::Receiver<HostCommand>,
    flume::Receiver<HostCommand>,
) {
    let mut ws = workspace_hosts(2);
    let first = capture_host(&mut ws, 0);
    let second = capture_host(&mut ws, 1);
    let model = &mut ws.hosts[0].model;
    model.connected = true;
    model.sessions = vec![session("s"), session("t")];
    model.selected = Some("s".into());
    model.views.insert(
        "s".into(),
        serde_json::from_value(json!({
            "revision": 1, "session_id": "s", "label": "s-label", "active_window_id": "split",
            "windows": [
                {"window_id": "single", "label": "server", "focused_block_id": "block:a",
                 "layers": [{"kind": "tiled", "layout": {"block_id": "block:a"},
                    "blocks": [{"block_id": "block:a"}]}]},
                {"window_id": "split", "label": "dev", "focused_block_id": "block:b",
                 "layers": [{"kind": "tiled", "layout": {"split": {"direction": "horizontal",
                    "ratio": 0.5, "before": {"block_id": "block:b"},
                    "after": {"block_id": "block:c"}}},
                    "blocks": [{"block_id": "block:b", "label": "editor"},
                        {"block_id": "block:c"}]}]}
            ]
        }))
        .expect("a view"),
    );
    ws.hosts[1].model.connected = true;
    ws.hosts[1].model.sessions = vec![session("u")];
    (ws, first, second)
}

fn search(ws: &mut Workspace, query: &str) {
    ws.picker(false);
    ws.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new(query);
    ws.query_changed();
}

fn labels(ws: &Workspace) -> Vec<String> {
    ws.entries().into_iter().map(|e| e.label).collect()
}

/// The row with this id, as Commands would show it now.
fn command(ws: &Workspace, id: &str) -> commands::Command {
    ws.commands()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

fn choose(ws: &mut Workspace, id: &str) {
    ws.picker(false);
    let row = command(ws, id);
    assert!(row.entry.enabled, "{id} is disabled");
    ws.perform(row.entry.action, &mut rune::Tx::default());
}

fn run(ws: &mut Workspace, action: &str) {
    assert!(
        actions::run(ws, action, &Value::Null, &mut rune::Tx::default()),
        "{action}"
    );
}

fn notices(ws: &Workspace) -> Vec<&str> {
    ws.notices.iter().map(|n| n.text.as_str()).collect()
}

fn overrides(ws: &mut Workspace, value: Value) {
    ws.settings.shortcut_file.overrides = rex_rune::keymap::Overrides::parse(&value);
    ws.local_keymap = actions::resolve(&ws.settings.shortcut_file.overrides);
    ws.keymap_generation += 1;
}

/// The keymap host 0's server answered with: its bindings and the actions it offers.
fn server_map(ws: &mut Workspace, bindings: Vec<Binding>, actions: Vec<InspectResponseAction>) {
    let reply = rexrs::api::client::KeymapResponse {
        bindings,
        actions,
        ..Default::default()
    };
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

/// The sessions a host was asked to show, in order.
fn navigations(rx: &flume::Receiver<HostCommand>) -> Vec<(String, Option<String>)> {
    rx.try_iter()
        .filter_map(|c| match c {
            HostCommand::Navigate {
                session, window, ..
            } => Some((session, window)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_command_list_is_pinned_and_shown_whole() {
    let (mut ws, ..) = fixture();
    ws.picker(false);
    let ids: Vec<String> = ws.commands().iter().map(|c| c.id.to_string()).collect();
    assert_eq!(ids, IDS, "see IDS before changing this list");
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "ids are unique");
    // Nothing is held back until a search: the list shows every row.
    assert_eq!(
        labels(&ws),
        ws.commands()
            .into_iter()
            .map(|c| c.entry.label)
            .collect::<Vec<_>>()
    );
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn filtering_sidebar_hosts_opens_a_followup_from_commands() {
    let (mut ws, ..) = fixture();
    search(&mut ws, "Filter sidebar hosts");
    let entries = ws.entries();
    assert_eq!(entries[0].id.as_deref(), Some("host.filter"));
    assert!(entries[0].followup);
    ws.submit(&mut rune::Tx::default());
    assert!(matches!(
        ws.panel.as_ref().map(|p| &p.kind),
        Some(PanelKind::HostFilter)
    ));
}

#[test]
fn every_registered_action_has_a_row_or_a_stated_reason() {
    let (mut ws, ..) = fixture();
    ws.settings.experimental.multi_server_workspaces = true;
    ws.picker(false);
    let listed: std::collections::HashSet<&str> = ws
        .commands()
        .iter()
        .filter_map(|c| c.entry.action.shortcut().map(|(name, _)| name))
        .collect();
    for spec in actions::SPECS {
        let exempt = commands::NOT_LISTED
            .iter()
            .any(|(name, _)| *name == spec.name);
        assert!(
            listed.contains(spec.name) != exempt,
            "{}: give it a row in commands.rs, or say in NOT_LISTED why it has none (not both)",
            spec.name
        );
    }
    for (name, reason) in commands::NOT_LISTED {
        assert!(actions::find(name).is_some(), "{name} is not an action");
        assert!(!reason.is_empty());
    }
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn rows_sit_under_six_headings_that_name_what_is_on_screen() {
    let (mut ws, ..) = fixture();
    ws.picker(false);
    let mut headings: Vec<String> = Vec::new();
    for entry in ws.entries() {
        if headings.last() != Some(&entry.group) {
            headings.push(entry.group);
        }
    }
    assert_eq!(
        headings,
        [
            "Session · s-label",
            "Tab · dev",
            "Pane · editor",
            "Host · test-0",
            "View",
            "App"
        ]
    );
    assert_eq!(ws.panel.as_ref().unwrap().selected, 0);
    assert_eq!(ws.entries()[0].label, "Switch session…");

    // Offline with nothing chosen: no tab or pane to act on, and the headings say no more
    // than they know.
    let mut ws = workspace();
    ws.picker(false);
    let mut headings: Vec<String> = ws.entries().into_iter().map(|e| e.group).collect();
    headings.dedup();
    assert_eq!(headings, ["Session", "Tab", "Host · test-0", "View", "App"]);
    let enabled = |id: &str| command(&ws, id).entry.enabled;
    for id in [
        "session.new",
        "session.rename",
        "session.next",
        "session.refresh",
        "session.close",
        "tab.new",
        "tab.next",
    ] {
        assert!(!enabled(id), "{id} needs a connection");
    }
    for id in [
        "session.switch",
        "tab.next_global",
        "host.reconnect",
        "app.help",
    ] {
        assert!(enabled(id), "{id}");
    }
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_search_is_one_list_with_the_best_match_first() {
    let (mut ws, ..) = fixture();
    search(&mut ws, "close");
    let entries = ws.entries();
    assert!(entries.iter().all(|e| e.group == "Commands"));
    assert_eq!(
        labels(&ws),
        [
            "Close session…",
            "Close other tabs…",
            "Close tab…",
            "Close pane or tab…",
            "Close other panes…",
            "Close pane…",
            "Close floating layer…",
            "Close app",
            "Undo close"
        ]
    );
    assert_eq!(ws.panel.as_ref().unwrap().selected, 0);

    // A label that starts with the query comes before one that only contains it.
    search(&mut ws, "new");
    assert_eq!(
        labels(&ws)[..2],
        ["New session on test-0".to_owned(), "New tab".to_owned()]
    );
    // The command named exactly comes before a longer one that starts the same way.
    search(&mut ws, "close pane");
    assert_eq!(
        labels(&ws),
        [
            "Close pane…",
            "Close pane or tab…",
            "Close other panes…",
            "Close floating layer…",
            "Undo close"
        ]
    );
    search(&mut ws, "reopen pane");
    assert_eq!(labels(&ws), ["Undo close"]);
    // Words in any order; each must be found.
    search(&mut ws, "size font");
    assert_eq!(
        labels(&ws),
        [
            "Increase terminal font size",
            "Decrease terminal font size",
            "Reset terminal font size"
        ]
    );
    // Other names for a command, and its group's name, find it too.
    search(&mut ws, "quit");
    assert_eq!(labels(&ws), ["Close app"]);
    search(&mut ws, "view");
    assert_eq!(labels(&ws).len(), 16, "every View command");
    assert!(labels(&ws).iter().any(|l| l == "Show activity in sidebar"));
    // A shortcut is found as typed, not by its letters.
    search(&mut ws, "ctrl shift d");
    // The exact D shortcut ranks ahead of the Down prefix.
    assert_eq!(labels(&ws), ["Split right", "Next prompt"]);
    // What is on screen is not a keyword for the commands that act on it.
    search(&mut ws, "editor");
    assert!(labels(&ws).is_empty());
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_search_still_finds_sessions_and_tabs_after_the_commands() {
    let (mut ws, ..) = fixture();
    search(&mut ws, "t-label");
    let entries = ws.entries();
    assert_eq!(labels(&ws), ["t-label"]);
    assert_eq!(entries[0].group, "Sessions · all hosts");
    assert!(matches!(&entries[0].action, Intent::Select(0, id) if id == "t"));

    search(&mut ws, "dev");
    let entries = ws.entries();
    let groups: Vec<&str> = entries.iter().map(|e| e.group.as_str()).collect();
    assert_eq!(
        groups,
        [
            "Commands",
            "Commands",
            "Commands",
            "Tabs · test-0 / s-label"
        ],
        "Pair device, Pair new device, and listening ports match dev, followed by the tab named dev"
    );
    assert_eq!(
        labels(&ws),
        [
            "Pair device…",
            "Pair new device…",
            "Show listening ports…",
            "dev"
        ]
    );
    assert!(matches!(&entries[3].action, Intent::Tab(id) if id == "split"));

    // Commands come first when both match.
    search(&mut ws, "server");
    let groups: Vec<String> = ws.entries().into_iter().map(|e| e.group).collect();
    assert_eq!(
        groups,
        [
            "Commands",
            "Commands",
            "Commands",
            "Tabs · test-0 / s-label"
        ]
    );
    assert_eq!(
        labels(&ws),
        [
            "Stop server…",
            "Show listening ports…",
            "Add host…",
            "server"
        ]
    );
    std::fs::remove_file(&ws.settings_path).ok();
}

/// What the first row a search found lights in its label.
fn lit(ws: &Workspace) -> (String, Vec<String>) {
    let entry = ws.entries().into_iter().next().expect("a row");
    let lit = entry
        .highlights
        .iter()
        .map(|r| entry.label[r.clone()].to_owned())
        .collect();
    (entry.label, lit)
}

#[test]
fn an_abbreviation_finds_its_command_first_and_lights_its_letters() {
    let (mut ws, ..) = fixture();
    for (query, label, letters) in [
        ("splr", "Split right", &["Spl", "r"][..]),
        ("zmp", "Zoom pane", &["Z", "m", "p"]),
        ("clpt", "Close pane or tab…", &["Cl", "p", "t"]),
        ("cpid", "Copy pane ID", &["C", "p", "ID"]),
        ("rconf", "Reload test-0's Rex config", &["R", "conf"]),
        ("sbar", "Show sidebar", &["S", "bar"]),
        ("fscr", "Enter full screen", &["f", "scr"]),
    ] {
        search(&mut ws, query);
        let (first, lit) = lit(&ws);
        assert_eq!(first, label, "{query}: {:?}", labels(&ws));
        assert_eq!(lit, letters, "{query}");
    }
    // The prefix tiers light what was typed; words found in any order light each word.
    search(&mut ws, "close");
    assert_eq!(
        lit(&ws),
        ("Close session…".to_owned(), vec!["Close".to_owned()])
    );
    search(&mut ws, "size font");
    assert_eq!(
        lit(&ws).1,
        ["font", "size"],
        "Increase terminal font size lights both words"
    );
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_row_found_by_a_hidden_word_lights_only_what_its_label_holds() {
    let (mut ws, ..) = fixture();
    // A keyword, or the shortcut as typed: nothing of the label is lit, even where a key's
    // letter is in it (T in New tab, F in Find, tab in Next tab).
    for (query, row) in [
        ("quit", "Close app"),
        ("ctrl shift d", "Split right"),
        ("ctrl shift t", "New tab"),
        ("ctrl shift f", "Search terminal…"),
        ("ctrl pagedown", "Next tab"),
    ] {
        search(&mut ws, query);
        let entries = ws.entries();
        assert!(
            entries.iter().any(|e| e.label == row),
            "{query}: {:?}",
            labels(&ws)
        );
        assert!(
            entries.iter().all(|e| e.highlights.is_empty()),
            "{query}: {:?}",
            entries
                .iter()
                .map(|e| (&e.label, &e.highlights))
                .collect::<Vec<_>>()
        );
    }
    // "pane" is only Close floating layer's group: Close alone is lit.
    search(&mut ws, "close pane");
    let row = ws
        .entries()
        .into_iter()
        .find(|e| e.label == "Close floating layer…")
        .expect("the row");
    let lit: Vec<&str> = row
        .highlights
        .iter()
        .map(|r| &row.label[r.clone()])
        .collect();
    assert_eq!(lit, ["Close"]);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn sessions_and_tabs_are_found_by_abbreviation_too() {
    let (mut ws, ..) = fixture();
    search(&mut ws, "tlb");
    let entries = ws.entries();
    let found: Vec<(&str, &str)> = entries
        .iter()
        .filter(|e| e.group != "Commands")
        .map(|e| (e.label.as_str(), e.group.as_str()))
        .collect();
    assert_eq!(found, [("t-label", "Sessions · all hosts")]);
    let session = entries.iter().find(|e| e.label == "t-label").unwrap();
    assert_eq!(session.highlights, [0..1, 2..3, 4..5]);
    // A host's name still finds all of its sessions, with nothing lit.
    search(&mut ws, "test-1");
    let entries = ws.entries();
    let session = entries.iter().find(|e| e.label == "u-label").expect("u");
    assert!(session.highlights.is_empty());
    // Words across a row's name and what it carries, as before: nothing lit.
    for (query, row) in [("s-label test-0", "s-label"), ("dev tab", "dev")] {
        search(&mut ws, query);
        let entries = ws.entries();
        let found = entries
            .iter()
            .find(|e| e.label == row && e.group != "Commands")
            .unwrap_or_else(|| panic!("{query}: {:?}", labels(&ws)));
        assert!(found.highlights.is_empty(), "{query}");
    }
    std::fs::remove_file(&ws.settings_path).ok();
}

/// Commands with the letters of an abbreviation lit, at 1024x700 or (REX_FUZZY_MINIMUM)
/// 640x480, with real fonts; a long label is cut with its lit letters. Captured with
/// REX_TEST_SNAP_DIR.
#[test]
fn fuzzy_highlights_draw() {
    let mut camera = super::pane_verb_tests::Camera::new();
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let (mut ws, ..) = fixture();
    let long = "Open the project dashboard with every pane, every tab and every session laid out";
    server_map(
        &mut ws,
        Vec::new(),
        vec![
            InspectResponseAction::new("dashboard")
                .kind("lua")
                .title(long),
        ],
    );
    let size = if std::env::var_os("REX_FUZZY_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    ws.viewport = [size.0, size.1];
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    for (query, first) in [("clpt", "Close pane or tab…"), ("optd", long)] {
        rt.update(|s, _| search(s, query));
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.state.entries()[0].label, first, "{query}");
        assert!(!rt.state.entries()[0].highlights.is_empty(), "{query}");
        // Lit letters leave the label one text and one name for assistive technology.
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| e.text.as_deref() == Some(first) && e.path.contains("entry:0")),
            "{query}: the label is one text"
        );
        assert!(
            elements
                .iter()
                .any(|e| e.role == "menuitem" && e.label.as_deref() == Some(first)),
            "{query}: the row is named whole"
        );
        if let Some(camera) = &mut camera {
            camera.snap(&mut rt, &format!("fuzzy-{query}"));
        }
    }
}

#[test]
fn a_name_in_any_script_finds_itself_in_the_switcher_and_commands() {
    let (mut ws, ..) = fixture();
    ws.hosts[1].model.sessions = vec![rexrs::api::session::Session {
        session_id: "greek".into(),
        label: "ΟΣ".into(),
    }];
    // str::to_lowercase spells the last Σ as ς; the matcher's own fold does not.
    for sessions_only in [true, false] {
        ws.picker(sessions_only);
        ws.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new("ΟΣ");
        ws.query_changed();
        let entries = ws.entries();
        let row = entries
            .iter()
            .find(|e| e.label == "ΟΣ")
            .unwrap_or_else(|| panic!("{sessions_only}: {:?}", labels(&ws)));
        let lit: Vec<&str> = row
            .highlights
            .iter()
            .map(|r| &row.label[r.clone()])
            .collect();
        assert_eq!(lit, ["ΟΣ"], "{sessions_only}");
    }
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_query_of_more_words_than_the_cap_is_not_matched_word_by_word() {
    let (mut ws, ..) = fixture();
    let words = |n: usize| vec!["split"; n].join(" ");
    search(&mut ws, &words(rex_rune::fuzzy::MAX_QUERY_CHARS));
    assert!(labels(&ws).contains(&"Split right".to_owned()));
    search(&mut ws, &words(rex_rune::fuzzy::MAX_QUERY_CHARS + 1));
    assert!(labels(&ws).is_empty(), "{:?}", labels(&ws));
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_server_actions_keywords_fold_as_the_query_does() {
    let (mut ws, ..) = fixture();
    server_map(
        &mut ws,
        Vec::new(),
        vec![
            InspectResponseAction::new("greek")
                .kind("lua")
                .title("Open notes")
                .keywords("ΟΣ"),
        ],
    );
    search(&mut ws, "ΟΣ");
    assert_eq!(labels(&ws), ["Open notes"]);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_wake_that_reranks_a_search_keeps_the_keyboard_on_its_row() {
    let (mut ws, first, _) = fixture();
    search(&mut ws, "splr");
    assert_eq!(labels(&ws)[0], "Split right");
    // The host now offers an action named exactly what was typed: it ranks first.
    server_map(
        &mut ws,
        Vec::new(),
        vec![InspectResponseAction::new("splr").kind("lua").title("Splr")],
    );
    assert_eq!(
        labels(&ws)[..2],
        ["Splr".to_owned(), "Split right".to_owned()]
    );
    ws.restore_row_selection();
    let selected = ws.panel.as_ref().unwrap().selected;
    assert_eq!(ws.entries()[selected].label, "Split right");
    ws.submit(&mut rune::Tx::default());
    let sent = requests(&first);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "session.new_split", "Enter ran Split right");
    assert_eq!(sent[0].2["direction"], "horizontal");
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_wake_that_removes_the_searched_row_leaves_enter_running_nothing() {
    let (mut ws, first, second) = fixture();
    server_map(&mut ws, Vec::new(), offered());
    search(&mut ws, "pin");
    assert_eq!(labels(&ws)[0], "Pin note");
    // The host stops offering it: another row now sits where it was.
    server_map(&mut ws, Vec::new(), Vec::new());
    ws.restore_row_selection();
    assert_ne!(labels(&ws).first().map(String::as_str), Some("Pin note"));
    ws.submit(&mut rune::Tx::default());
    assert_eq!(first.try_iter().count(), 0, "nothing was sent");
    assert_eq!(second.try_iter().count(), 0, "nothing was sent");
    assert!(
        notices(&ws).contains(&"That row is no longer in the list. Nothing was changed."),
        "{:?}",
        notices(&ws)
    );

    // A tab found by its name is followed by its identity too.
    search(&mut ws, "dev");
    let at = labels(&ws)
        .iter()
        .position(|l| l == "dev")
        .expect("tab dev");
    ws.select_row(at);
    let view = ws.hosts[0].model.views.get_mut("s").unwrap();
    view.windows
        .retain(|w| w.window_id.as_deref() != Some("split"));
    ws.restore_row_selection();
    ws.submit(&mut rune::Tx::default());
    assert!(
        navigations(&first).is_empty(),
        "no other tab was shown in its place"
    );
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn hints_are_the_effective_bindings() {
    let (mut ws, ..) = fixture();
    let hint = |ws: &Workspace, id: &str| command(ws, id).entry.detail;
    for (id, keys) in [
        ("session.switch", "Ctrl K"),
        ("session.new", "Ctrl Shift N"),
        ("tab.next", "Ctrl PageDown"),
        ("tab.move_left", "Ctrl Shift PageUp"),
        ("pane.split.right", "Ctrl Shift D"),
        ("pane.focus.left", "Ctrl Alt Left"),
        ("pane.copy", "Ctrl Shift C"),
        ("pane.copy_mode", "Ctrl Shift X"),
        ("pane.prompt_previous", "Ctrl Shift Up"),
        ("pane.prompt_next", "Ctrl Shift Down"),
        ("pane.close_focused", "Ctrl Shift W"),
        ("view.sidebar", "Ctrl Shift B"),
        // The main block's keys, not the numpad's.
        ("view.zoom.in", "Ctrl Plus"),
        ("view.zoom.out", "Ctrl -"),
        ("view.zoom.reset", "Ctrl 0"),
        ("app.settings", "Ctrl ,"),
        ("history.back", "Mouse Back"),
        // Unbound by default.
        ("session.next", ""),
        ("session.refresh", ""),
        ("session.close", ""),
        ("view.terminal_theme", ""),
        ("app.copy_version", ""),
    ] {
        assert_eq!(hint(&ws, id), keys, "{id}");
    }
    overrides(
        &mut ws,
        json!([
            {"keys":"ctrl+k","action":null},
            {"keys":"ctrl+alt+r","action":"session.refresh"},
            {"keys":"ctrl+alt+]","action":"session.next"},
            {"keys":"ctrl+b>t","action":"client.theme.choose"},
            {"keys":"ctrl+alt+q","action":"session.close"},
            {"keys":"ctrl+alt+h","action":"client.sidebar.collapse_others"},
            {"keys":"ctrl+alt+v","action":"client.version.copy"},
            {"keys":"ctrl+alt+i","action":"client.issue.report"}
        ]),
    );
    assert!(
        ws.local_keymap.diagnostics.is_empty(),
        "the new actions are bindable: {:?}",
        ws.local_keymap.diagnostics
    );
    for (id, keys) in [
        ("session.switch", ""),
        ("session.refresh", "Ctrl Alt R"),
        ("session.next", "Ctrl Alt ]"),
        ("view.terminal_theme", "Ctrl B, T"),
        ("session.close", "Ctrl Alt Q"),
        ("host.collapse_others", "Ctrl Alt H"),
        ("app.copy_version", "Ctrl Alt V"),
        ("app.report_issue", "Ctrl Alt I"),
    ] {
        assert_eq!(hint(&ws, id), keys, "{id}");
    }
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn next_and_previous_session_follow_the_sidebar_across_hosts_and_wrap() {
    let (mut ws, first, second) = fixture();
    let mut tx = rune::Tx::default();
    choose(&mut ws, "session.next");
    assert!(ws.panel.is_none());
    assert_eq!(navigations(&first), [("t".to_owned(), None)]);
    // Until the server answers, the session asked for is where the next step starts.
    run(&mut ws, commands::NEXT_SESSION);
    assert_eq!(navigations(&second), [("u".to_owned(), None)]);
    assert_eq!(ws.active, 1);
    run(&mut ws, commands::NEXT_SESSION);
    assert_eq!(navigations(&first), [("s".to_owned(), None)], "wraps");
    assert_eq!(ws.active, 0);
    run(&mut ws, commands::PREVIOUS_SESSION);
    assert_eq!(navigations(&second), [("u".to_owned(), None)]);

    // An offline host's sessions are passed over.
    let (mut ws, first, second) = fixture();
    ws.hosts[1].model.connected = false;
    ws.cycle_session(-1, &mut tx);
    assert_eq!(navigations(&first), [("t".to_owned(), None)]);
    assert!(navigations(&second).is_empty());

    // With one session there is nowhere to go, and Commands says so.
    let (mut ws, rx) = tabbed_workspace("single");
    ws.picker(false);
    for id in ["session.next", "session.previous"] {
        assert!(!command(&ws, id).entry.enabled, "{id}");
    }
    run(&mut ws, commands::NEXT_SESSION);
    assert!(navigations(&rx).is_empty());
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_session_stop_is_the_session_not_a_remembered_tab() {
    let (mut ws, first, _second) = fixture();
    ws.cycle_session(1, &mut rune::Tx::default());
    assert_eq!(
        ws.navigation.pending.as_ref().map(|p| p.visit.clone()),
        Some(Visit {
            host: ws.hosts[0].id,
            session: "t".into(),
            window: None
        })
    );
    assert_eq!(navigations(&first), [("t".to_owned(), None)]);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn refresh_asks_each_connected_host_to_read_again_and_says_so() {
    let (mut ws, first, second) = fixture();
    choose(&mut ws, "session.refresh");
    for rx in [&first, &second] {
        let sent: Vec<HostCommand> = rx.try_iter().collect();
        assert_eq!(sent.len(), 1);
        assert!(matches!(sent[0], HostCommand::RefreshSessions));
    }
    assert_eq!(notices(&ws), ["Reading sessions again from 2 hosts"]);

    let (mut ws, first, second) = fixture();
    ws.hosts[1].model.connected = false;
    run(&mut ws, commands::REFRESH_SESSIONS);
    assert_eq!(first.try_iter().count(), 1);
    assert_eq!(
        second.try_iter().count(),
        0,
        "nothing is sent to an offline host"
    );
    assert_eq!(notices(&ws), ["Reading sessions again from test-0"]);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn close_session_asks_first_and_names_the_session() {
    let (mut ws, first, _second) = fixture();
    choose(&mut ws, "session.close");
    let panel = ws.panel.as_ref().expect("a confirmation");
    assert_eq!(panel.title, "Close s-label?");
    let PanelKind::Confirm {
        method, payload, ..
    } = &panel.kind
    else {
        panic!("not a confirmation");
    };
    assert_eq!(method, "session.destroy");
    assert_eq!(payload, &json!({"session_id":"s"}));
    assert_eq!(
        panel.session.as_ref().map(|s| s.session.as_str()),
        Some("s")
    );
    assert_eq!(
        first.try_iter().count(),
        0,
        "nothing is sent before the answer"
    );

    // The action does the same from a key, and nothing while the host is away.
    ws.panel = None;
    run(&mut ws, commands::CLOSE_SESSION);
    assert!(matches!(
        ws.panel.as_ref().unwrap().kind,
        PanelKind::Confirm { .. }
    ));
    ws.panel = None;
    ws.hosts[0].model.connected = false;
    run(&mut ws, commands::CLOSE_SESSION);
    assert!(ws.panel.is_none());
    assert!(!command(&ws, "session.close").entry.enabled);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn tab_transfers_append_the_foreground_tab_in_this_hosts_session_order() {
    for (action, id, destination) in [
        (
            actions::MOVE_TAB_PREVIOUS,
            "tab.move_to_previous_session",
            "z",
        ),
        (actions::MOVE_TAB_NEXT, "tab.move_to_next_session", "a"),
    ] {
        let (mut ws, first, second) = fixture();
        let model = &mut ws.hosts[0].model;
        model.sessions = vec![session("z"), session("s"), session("a")];
        model.protocol.api_revision = Some(22);
        model.connection_epoch = 42;
        model.foreground_window = Some("single".into());
        let spec = actions::find(action).unwrap();
        assert!(spec.requires_person() && matches!(spec.remote(), actions::Remote::Never(_)));
        assert!(!spec.accepts(&json!({"session_id":"u"})));
        let entry = command(&ws, id).entry;
        assert!(entry.keys.is_empty());
        assert!(ws.shortcut_rows().iter().any(|row| row.action == action
            && row.title == entry.label
            && row.keys.is_empty()
            && row.recordable));
        choose(&mut ws, id);
        let HostCommand::LayoutDrop {
            epoch: 42,
            operation,
        } = first.try_recv().unwrap()
        else {
            panic!("expected a transfer on the current connection");
        };
        assert_eq!(
            operation.wire(),
            (
                "session.transfer_window",
                json!({
                    "session_id":"s", "window_id":"single", "to_session_id":destination
                })
            )
        );
        assert!(first.is_empty() && second.is_empty());
        assert_eq!(ws.model().selected.as_deref(), Some("s"));
        assert_eq!(ws.model().view().unwrap().windows.len(), 2);
    }
}

#[test]
fn returned_tab_transfers_explain_the_refusal_without_moving_a_tab() {
    for action in [actions::MOVE_TAB_PREVIOUS, actions::MOVE_TAB_NEXT] {
        let (mut ws, first, second) = fixture();
        let mut model = ws.hosts[0].model.clone();
        model.sessions = vec![session("before"), session("s"), session("after")];
        model.protocol.api_revision = Some(41);
        model
            .client_actions
            .push(rex_rune::connection::actions::Queued {
                generation: ws.keymap_generation,
                session: model.selected.clone(),
                block: None,
                action: serde_json::from_value(json!({"action": action})).unwrap(),
            });
        *ws.hosts[0].connection.model.lock().unwrap() = model;
        ws.sync(0, &mut rune::Tx::default());
        assert_eq!(
            notices(&ws),
            [
                "Returned client action skipped: only the person at this computer can move a tab between sessions."
            ]
        );
        assert!(
            !first
                .try_iter()
                .chain(second.try_iter())
                .any(|c| matches!(c, HostCommand::LayoutDrop { .. }))
        );
    }
}

#[test]
fn tab_transfer_rows_and_dispatch_share_the_same_boundaries() {
    for (connected, revision, reason) in [
        (false, Some(41), "Host disconnected"),
        (true, None, "Requires Rex Server API 22 or later"),
        (true, Some(21), "Requires Rex Server API 22 or later"),
        (true, Some(41), "No previous session"),
    ] {
        let (mut ws, first, second) = fixture();
        let model = &mut ws.hosts[0].model;
        model.connected = connected;
        model.protocol.api_revision = revision;
        let entry = command(&ws, "tab.move_to_previous_session").entry;
        assert!(!entry.enabled);
        assert_eq!(entry.detail, reason);
        run(&mut ws, actions::MOVE_TAB_PREVIOUS);
        assert_eq!(notices(&ws).last(), Some(&reason));
        assert!(first.is_empty() && second.is_empty());
    }
    let (mut ws, first, second) = fixture();
    ws.hosts[0].model.protocol.api_revision = Some(41);
    ws.hosts[0].model.sessions.reverse();
    run(&mut ws, actions::MOVE_TAB_NEXT);
    assert_eq!(notices(&ws).last(), Some(&"No next session"));
    ws.hosts[0].model.views.clear();
    run(&mut ws, actions::MOVE_TAB_PREVIOUS);
    assert_eq!(notices(&ws).last(), Some(&"No tab to move"));
    assert!(first.is_empty() && second.is_empty());
}

#[test]
fn tab_transfer_shortcut_never_types_into_the_pane_even_at_the_end() {
    let (mut ws, first, second) = fixture();
    ws.hosts[0].model.protocol.api_revision = Some(41);
    let (sender, pty) = flume::unbounded();
    live_terminal(&mut ws, "block:b", &sender);
    overrides(
        &mut ws,
        json!([{"keys":"q","action":actions::MOVE_TAB_NEXT}]),
    );
    let mut rt = runtime(ws);
    press(&mut rt, Key::Text("q".into()));
    rt.update(|s, _| s.hosts[0].model.sessions.reverse());
    press(&mut rt, Key::Text("q".into()));
    assert_eq!(notices(&rt.state).last(), Some(&"No next session"));
    let moves: Vec<_> = first
        .try_iter()
        .filter_map(|cmd| match cmd {
            HostCommand::LayoutDrop { operation, .. } => Some(operation.wire()),
            _ => None,
        })
        .collect();
    assert_eq!(
        moves,
        [(
            "session.transfer_window",
            json!({
                "session_id":"s", "window_id":"split", "to_session_id":"t"
            })
        )]
    );
    assert!(second.is_empty() && sent_keys(&pty).is_empty());
}

#[test]
fn undo_close_is_local_unbound_and_available_only_on_the_connected_active_host() {
    let (mut ws, first, second) = fixture();
    let action = actions::UNDO_CLOSE;
    let spec = actions::find(action).unwrap();
    assert!(matches!(spec.remote(), actions::Remote::Never(_)));
    assert!(spec.requires_person());
    assert!(ws.shortcut_chords(action, &Value::Null).is_empty());
    assert!(
        ws.shortcut_rows().iter().any(|row| {
            row.action == action && row.title == "Undo close" && row.keys.is_empty()
        })
    );
    overrides(&mut ws, json!([{"keys":"ctrl+alt+f1","action":action}]));
    for (connected, revision, reason) in [
        (false, 21, Some("Connect to the host to undo a close")),
        (true, 10, Some("Requires Rex Server API 20 or later")),
        (true, 13, Some("Requires Rex Server API 20 or later")),
        (true, 19, Some("Requires Rex Server API 20 or later")),
        (true, 20, None),
        (true, 21, None),
    ] {
        let model = &mut ws.hosts[0].model;
        model.connected = connected;
        model.protocol.api_revision = Some(revision);
        model.connection_epoch = 42;
        model.selected = None;
        let row = ws
            .commands()
            .into_iter()
            .find(|row| row.id == action)
            .unwrap();
        assert_eq!(row.entry.enabled, reason.is_none());
        if let Some(reason) = reason {
            assert_eq!(row.entry.detail, reason);
            run(&mut ws, action);
            assert!(first.is_empty());
            assert_eq!(notices(&ws).last(), Some(&reason));
        } else {
            assert_eq!(row.entry.keys, ws.shortcut_chords(action, &Value::Null));
            choose(&mut ws, action);
            assert!(matches!(
                first.try_recv(),
                Ok(HostCommand::UndoClose { epoch: 42 })
            ));
        }
        assert!(second.is_empty());
    }
}

#[test]
fn commands_close_exact_targets_without_asking_under_never() {
    use rex_rune::{connection::HumanClose, settings::interface::CloseConfirm};

    for (id, kind, payload) in [
        (
            "pane.close",
            HumanClose::Pane,
            json!({"session_id":"s","block_id":"block:b"}),
        ),
        (
            "pane.close_others",
            HumanClose::Pane,
            json!({"session_id":"s","block_id":"block:c"}),
        ),
        (
            "tab.close",
            HumanClose::Tab,
            json!({"session_id":"s","window_id":"split"}),
        ),
        (
            "tab.close_others",
            HumanClose::Tab,
            json!({"session_id":"s","window_id":"single"}),
        ),
        (
            "session.close",
            HumanClose::Session,
            json!({"session_id":"s"}),
        ),
    ] {
        let (mut ws, first, second) = fixture();
        ws.settings.interface.close_confirm = CloseConfirm::Never;
        ws.hosts[0].model.connection_epoch = 7;
        let expected_epoch = (kind == HumanClose::Session || id == "pane.close").then_some(7);
        choose(&mut ws, id);
        assert!(ws.panel.is_none(), "{id}");
        assert!(
            matches!(
                first.try_recv(),
                Ok(HostCommand::Close { kind: actual, payload: sent, epoch, undo_for_secs: None })
                    if actual == kind && sent == payload && epoch == expected_epoch
            ),
            "{id}"
        );
        assert!(first.is_empty() && second.is_empty(), "{id}");
    }
}

#[test]
fn undo_close_human_confirmations_mark_pane_tab_and_session_even_on_old_clients() {
    use rex_rune::connection::HumanClose;
    for revision in [13, 19, 20, 21, 32, 33, 37] {
        let (mut ws, rx) = tabbed_workspace("split");
        ws.hosts[0].model.protocol.api_revision = Some(revision);
        ws.hosts[0].model.sessions = vec![session("s")];
        for (action, kind) in [
            ("pane.close", HumanClose::Pane),
            ("pane.close_others", HumanClose::Pane),
            ("client.tab.close", HumanClose::Tab),
            ("client.tab.close_others", HumanClose::Tab),
            ("session.close", HumanClose::Session),
        ] {
            run(&mut ws, action);
            assert!(matches!(
                ws.panel.as_ref().unwrap().kind,
                PanelKind::Confirm { .. }
            ));
            assert!(rx.is_empty(), "asks first");
            ws.submit(&mut rune::Tx::default());
            assert!(
                matches!(
                    rx.try_recv(),
                    Ok(HostCommand::Close { kind: actual, payload, .. })
                        if actual == kind && payload["session_id"] == "s"
                            && payload.get("undoable").is_none()
                            && payload.get("undoable_for_secs").is_none()
                ),
                "{action}: the worker, not the UI, adds the flag from the live revision"
            );
        }
    }
}

#[test]
fn undo_close_empty_history_notice_reaches_the_ui_and_returned_actions_cannot_undo() {
    let (mut ws, first, _second) = fixture();
    let mut model = ws.hosts[0].model.clone();
    model.protocol.api_revision = Some(21);
    model.connection_epoch = 42;
    model.notice = Some("Nothing to reopen".into());
    model
        .client_actions
        .push(rex_rune::connection::actions::Queued {
            generation: ws.keymap_generation,
            session: model.selected.clone(),
            block: None,
            action: serde_json::from_value(json!({"action":actions::UNDO_CLOSE})).unwrap(),
        });
    *ws.hosts[0].connection.model.lock().unwrap() = model;
    ws.sync(0, &mut rune::Tx::default());
    assert_eq!(ws.model().notice.as_deref(), Some("Nothing to reopen"));
    assert!(notices(&ws).iter().any(|n| n.contains("only the person")));
    assert!(
        !first
            .try_iter()
            .any(|c| matches!(c, HostCommand::UndoClose { .. }))
    );
    let mut rt = runtime(ws);
    for _ in 0..10 {
        rt.frame(1. / 60.);
    }
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Nothing to reopen"))
    );
}

#[test]
fn collapse_other_hosts_folds_the_sidebar_to_the_host_on_screen() {
    let (mut ws, ..) = fixture();
    assert!(
        !command(&ws, "host.collapse_others").entry.enabled,
        "nothing to see with the sidebar closed"
    );
    ws.toggle_sidebar();
    choose(&mut ws, "host.collapse_others");
    let collapsed: Vec<bool> = ws.settings.hosts.iter().map(|h| h.collapsed).collect();
    assert_eq!(collapsed, [false, true]);
    assert!(
        relaunch(&ws).settings.hosts[1].collapsed,
        "saved with the workspace"
    );
    assert!(
        !command(&ws, "host.collapse_others").entry.enabled,
        "already folded"
    );
    // Showing one of its sessions opens a folded host again.
    ws.select(1, "u".into(), &mut rune::Tx::default());
    assert!(!ws.settings.hosts[1].collapsed);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn the_theme_pickers_open_from_commands_and_close_without_settings() {
    let (mut ws, ..) = fixture();
    let mut tx = rune::Tx::default();
    choose(&mut ws, "view.terminal_theme");
    let panel = ws.panel.as_ref().expect("the theme list");
    assert!(matches!(panel.kind, PanelKind::Themes));
    assert!(panel.back.is_none());
    let follow = ws
        .entries()
        .into_iter()
        .find(|e| e.label == "Rex default colours")
        .unwrap();
    ws.perform(follow.action, &mut tx);
    assert!(ws.panel.is_none(), "a choice closes the list");
    assert_eq!(ws.settings.terminal_theme, TerminalThemeChoice::RexDefault);

    choose(&mut ws, "view.interface_theme");
    assert!(matches!(
        ws.panel.as_ref().unwrap().kind,
        PanelKind::Chromes(crate::app::appearance::ChromeSlot::Manual)
    ));
    ws.cancel_panel(&mut tx);
    assert!(ws.panel.is_none(), "Escape leaves, not back to Settings");

    // The action opens the same list from a key.
    run(&mut ws, commands::CHOOSE_THEME);
    assert!(matches!(ws.panel.as_ref().unwrap().kind, PanelKind::Themes));
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn view_commands_name_the_change_they_make() {
    let (mut ws, ..) = fixture();
    let label = |ws: &Workspace, id: &str| command(ws, id).entry.label;
    assert_eq!(label(&ws, "view.tab_position"), "Show tabs in sidebar");
    choose(&mut ws, "view.tab_position");
    assert!(ws.settings.vertical_tabs && ws.sidebar.is_open());
    assert_eq!(label(&ws, "view.tab_position"), "Show tabs in toolbar");
    assert_eq!(label(&ws, "view.sidebar"), "Hide sidebar");
    choose(&mut ws, "view.tab_position");
    assert!(!ws.settings.vertical_tabs);

    assert_eq!(label(&ws, "view.tabs_by_state"), "List tabs by state");
    choose(&mut ws, "view.tabs_by_state");
    assert!(ws.by_state() && !ws.activity_sidebar());
    assert_eq!(label(&ws, "host.filter"), "Filter sidebar tabs…");
    assert_eq!(
        label(&ws, "view.sidebar_activity"),
        "Show activity in sidebar"
    );
    choose(&mut ws, "view.sidebar_activity");
    assert!(ws.activity_sidebar());
    assert_eq!(label(&ws, "host.filter"), "Filter sidebar activity…");
    assert_eq!(
        label(&ws, "view.sidebar_activity"),
        "Show all tabs in sidebar"
    );
    choose(&mut ws, "view.sidebar_activity");
    assert!(ws.by_state() && !ws.activity_sidebar());
    ws.settings.interface.keep_tabs_in_toolbar = true;
    assert_eq!(label(&ws, "view.tab_position"), "Show tabs in toolbar only");
    ws.settings.interface.keep_tabs_in_toolbar = false;
    assert_eq!(label(&ws, "view.tabs_by_state"), "List tabs by session");
    assert_eq!(label(&ws, "session.switch"), "Find a terminal…");
    assert_eq!(command(&ws, "session.switch").entry.detail, "Ctrl K");
    assert!(command(&ws, "session.switcher").entry.keys.is_empty());
    choose(&mut ws, "session.switch");
    assert!(matches!(
        ws.panel.as_ref().unwrap().kind,
        PanelKind::Terminals
    ));
    ws.close_panel(&mut rune::Tx::default());
    choose(&mut ws, "session.switcher");
    assert!(matches!(
        ws.panel.as_ref().unwrap().kind,
        PanelKind::Picker(true)
    ));
    ws.close_panel(&mut rune::Tx::default());
    choose(&mut ws, "view.tabs_by_state");
    assert!(!ws.by_state() && ws.sidebar_tabs());
    assert_eq!(label(&ws, "session.switch"), "Switch session…");

    assert_eq!(label(&ws, "view.pane_density"), "Use compact panes");
    choose(&mut ws, "view.pane_density");
    assert_eq!(ws.settings.pane_density, PaneDensity::Compact);
    assert_eq!(label(&ws, "view.pane_density"), "Use comfortable panes");
    assert_eq!(relaunch(&ws).settings.pane_density, PaneDensity::Compact);
    choose(&mut ws, "view.pane_density");
    assert_eq!(ws.settings.pane_density, PaneDensity::Comfortable);

    assert_eq!(label(&ws, "view.full_screen"), "Enter full screen");
    ws.traffic_lights(0., 38.);
    assert_eq!(label(&ws, "view.full_screen"), "Exit full screen");
    ws.traffic_lights(76., 38.);
    assert_eq!(label(&ws, "view.full_screen"), "Enter full screen");
    // A window with no traffic lights says so itself.
    ws.window_resized([1920., 1080.], false, true);
    assert_eq!(label(&ws, "view.full_screen"), "Exit full screen");
    ws.window_resized([1024., 700.], false, false);
    assert_eq!(label(&ws, "view.full_screen"), "Enter full screen");
    let full_screen = crate::app::actions::find(crate::app::actions::FULL_SCREEN).unwrap();
    assert!(matches!(
        full_screen.remote(),
        crate::app::actions::Remote::Never(_)
    ));

    // A zoom step that would change nothing is disabled, as the font steps are.
    let zoom = |ws: &Workspace| {
        ["view.zoom.in", "view.zoom.out", "view.zoom.reset"].map(|id| command(ws, id).entry.enabled)
    };
    assert_eq!(zoom(&ws), [true, true, false]);
    choose(&mut ws, "view.zoom.in");
    assert_eq!(ws.settings.ui_scale, 1.1);
    assert_eq!(zoom(&ws), [true, true, true]);
    ws.settings.ui_scale = 1.5;
    assert_eq!(zoom(&ws), [false, true, true]);
    ws.settings.ui_scale = 0.7;
    assert_eq!(zoom(&ws), [true, false, true]);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn app_commands_copy_the_version_and_open_the_issue_form() {
    let (ws, ..) = fixture();
    let mut rt = runtime(ws);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let perform = |rt: &mut Runtime<Workspace>, id: &str| {
        rt.update(|s, tx| {
            s.picker(false);
            let row = command(s, id);
            s.perform(row.entry.action, tx);
        });
        rt.frame(1. / 60.);
    };
    perform(&mut rt, "app.copy_version");
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(about::version_info(&rt.state).as_str())
    );
    assert_eq!(notices(&rt.state), ["Copied version info to clipboard."]);
    assert!(rt.state.panel.is_none());

    perform(&mut rt, "app.report_issue");
    assert_eq!(
        rt.state.opened_links,
        ["https://github.com/shuv1337/rex-rune/issues/new"]
    );
    assert_eq!(rt.state.opened_links, [commands::issue_url()]);
    std::fs::remove_file(&rt.state.settings_path).ok();
}

fn offered() -> Vec<InspectResponseAction> {
    vec![
        InspectResponseAction::new("dev_layout")
            .kind("lua")
            .title("Dev layout")
            .category("Layouts")
            .keywords("editor tests"),
        // Needs an argument Commands cannot ask for.
        {
            let mut action = InspectResponseAction::new("open_project")
                .kind("lua")
                .title("Open project");
            action.args = Some(
                json!({"type":"object","properties":{"name":{"type":"string"}},
                "required":["name"]}),
            );
            action
        },
        InspectResponseAction::new("com.example.notes.pin")
            .kind("block")
            .title("Pin note"),
        // A block type's method: an API, not a command.
        InspectResponseAction::new("com.example.notes.read").kind("block"),
        // A command already offers this by the same name.
        InspectResponseAction::new("com.example.terminal.zoom")
            .kind("block")
            .title("Zoom Pane"),
        // What a stock server offers every terminal. The Pane group's own rows do the same
        // through `terminal.clear` and `terminal.reset`.
        InspectResponseAction::new("com.superlogical.terminal.clear")
            .kind("block")
            .title("Clear Terminal"),
        InspectResponseAction::new("com.superlogical.terminal.reset")
            .kind("block")
            .title("Reset Terminal"),
        // This client's own actions come back in the list too.
        InspectResponseAction::new("client.settings")
            .kind("client")
            .title("Settings"),
    ]
}

#[test]
fn the_hosts_own_actions_are_listed_after_its_commands() {
    let (mut ws, ..) = fixture();
    server_map(
        &mut ws,
        vec![Binding::new(["ctrl+alt+l"], "dev_layout")],
        offered(),
    );
    ws.picker(false);
    let server: Vec<commands::Command> = ws
        .commands()
        .into_iter()
        .filter(|c| c.group == commands::Group::Server)
        .collect();
    assert_eq!(
        server
            .iter()
            .map(|c| (
                c.id.as_ref(),
                c.entry.label.as_str(),
                c.entry.detail.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            ("server:dev_layout", "Dev layout", "Ctrl Alt L"),
            ("server:com.example.notes.pin", "Pin note", ""),
        ]
    );
    // The stock server's Clear Terminal and Reset Terminal are the Pane group's rows, once.
    let all = ws.commands();
    for (id, label) in [
        ("pane.clear", "Clear terminal"),
        ("pane.reset", "Reset terminal"),
    ] {
        let rows: Vec<_> = all
            .iter()
            .filter(|c| c.entry.label.eq_ignore_ascii_case(label))
            .map(|c| (c.id.as_ref(), c.group))
            .collect();
        assert_eq!(rows, [(id, commands::Group::Pane)], "{label}");
    }
    let mut headings: Vec<String> = ws.entries().into_iter().map(|e| e.group).collect();
    headings.dedup();
    assert_eq!(
        headings[3..5],
        [
            "Host · test-0".to_owned(),
            "Server actions · test-0".to_owned()
        ]
    );
    // Found by the server's own keywords and category, and by the action's name.
    for query in ["layouts", "tests", "dev_layout"] {
        search(&mut ws, query);
        // Reload and Copy config name test-0, so its name finds them too.
        let found: Vec<_> = labels(&ws)
            .into_iter()
            .filter(|label| !label.contains("test-0's"))
            .collect();
        assert_eq!(found, ["Dev layout"], "{query}");
    }

    // Another host's actions are not this one's.
    ws.active = 1;
    assert!(
        ws.commands()
            .iter()
            .all(|c| c.group != commands::Group::Server)
    );
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn a_server_action_runs_once_on_its_host_for_the_pane_on_screen() {
    let (mut ws, first, second) = fixture();
    server_map(&mut ws, Vec::new(), offered());
    choose(&mut ws, "server:dev_layout");
    assert!(ws.panel.is_none());
    let sent: Vec<HostCommand> = first.try_iter().collect();
    assert_eq!(sent.len(), 1);
    let HostCommand::Action {
        generation,
        request,
        window: rex_rune::connection::ActionWindow::Session,
    } = &sent[0]
    else {
        panic!("not an action");
    };
    assert_eq!(*generation, ws.keymap_generation);
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({"action":"dev_layout","origin":"palette","session_id":"s","block_id":"block:b"})
    );
    assert_eq!(second.try_iter().count(), 0);

    // A block action needs a pane to act on; one from the configuration file does not.
    ws.hosts[0].model.selected = None;
    assert!(!command(&ws, "server:com.example.notes.pin").entry.enabled);
    assert!(command(&ws, "server:dev_layout").entry.enabled);
    ws.picker(false);
    let row = command(&ws, "server:dev_layout");
    ws.perform(row.entry.action.clone(), &mut rune::Tx::default());
    let sent: Vec<HostCommand> = first.try_iter().collect();
    let HostCommand::Action { request, .. } = &sent[0] else {
        panic!("not an action");
    };
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({"action":"dev_layout","origin":"palette"})
    );
    assert!(matches!(
        row.entry.action,
        Intent::Command(Run::ServerAction(_))
    ));
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn the_list_shows_thirteen_rows_and_scrolls_to_the_rest() {
    let (ws, ..) = fixture();
    // The app's poll hook reveals the selection as it moves.
    let mut rt = polled_runtime_at(ws, (1440., 1000.));
    click(&mut rt, "commands");
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    let rect = |rt: &Runtime<Workspace>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    };
    let texts = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    let viewport = rect(&rt, "results-scroll");
    assert_eq!(
        viewport[3].round(),
        399.,
        "22 pt heading, thirteen 28 pt rows and thirteen 1 pt gaps"
    );
    let last = rect(&rt, "entry:12");
    assert_eq!(last[3], 28.);
    assert_eq!(last[1] + last[3], viewport[1] + viewport[3]);
    assert!(rect(&rt, "entry:13")[1] >= viewport[1] + viewport[3]);
    let content = rect(&rt, "results");
    assert!(
        content[3] > viewport[3] * 2.,
        "the whole list is there to scroll to: {content:?}"
    );
    let words = texts(&rt);
    // A heading's words are small capitals and the name in it keeps its case, so it is read
    // by its accessible name.
    let headings = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.role == "heading")
            .filter_map(|e| e.label)
            .collect()
    };
    for heading in ["Session · s-label", "Tab · dev", "View", "App"] {
        assert!(headings(&rt).iter().any(|w| w == heading), "{heading}");
    }
    for (caps, name) in [("Session ·", "s-label"), ("Tab ·", "dev")] {
        assert!(
            words.iter().any(|w| w == caps) && words.iter().any(|w| w == name),
            "{caps} is drawn apart from {name}, which keeps its case"
        );
    }
    assert!(
        words
            .iter()
            .any(|w| w == "More below: Tab · Pane · Host · View · App"),
        "the hint names the groups further down: {words:?}"
    );
    let new_tab = rt
        .state
        .entries()
        .iter()
        .position(|e| e.label == "New tab")
        .expect("a New tab row");
    assert!(rect(&rt, &format!("entry:{new_tab}"))[1] >= viewport[1] + viewport[3]);
    rt.update(|s, _| s.select_row(new_tab));
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert!(
        texts(&rt)
            .iter()
            .any(|w| w == "More below: Pane · Host · View · App")
    );
    let row = rect(&rt, &format!("entry:{new_tab}"));
    assert!(
        row[1] + row[3] <= viewport[1] + viewport[3],
        "Tab's first row is on screen, so Tab is not named as below: {row:?}"
    );

    rt.update(|s, _| s.select_row(0));
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    // Down from the last row on screen scrolls the next one into view.
    for _ in 0..25 {
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        });
        rt.frame(1. / 60.);
    }
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    let selected = rt.state.panel.as_ref().unwrap().selected;
    assert!(selected > 20, "past the first screen: {selected}");
    let row = rect(&rt, &format!("entry:{selected}"));
    let viewport = rect(&rt, "results-scroll");
    assert!(
        row[1] >= viewport[1] - 1. && row[1] + row[3] <= viewport[1] + viewport[3] + 1.,
        "the selection is in view: {row:?} in {viewport:?}"
    );

    // A search drops the headings for one list.
    rt.update(|s, _| {
        s.panel.as_mut().unwrap().inputs[0] = rune::TextEdit::new("close");
        s.query_changed();
    });
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
    let words = texts(&rt);
    assert!(words.iter().any(|w| w == "Commands"));
    assert!(!headings(&rt).iter().any(|w| w == "Session · s-label"));
    let short = rect(&rt, "results-scroll");
    assert!(
        short[3] < 340. && rect(&rt, "results")[3] <= short[3] + 1.,
        "close results fit without scrolling: {short:?}"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}
