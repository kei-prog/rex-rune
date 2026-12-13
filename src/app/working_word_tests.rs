//! The opt-in Working word on toolbar pills and sidebar rows (#289): quiet by default, a
//! muted static word when Settings -> Notifications -> Working in tabs is on, and always
//! below needs you, Error, Bell or Paused and Done.
use super::*;
use rex_rune::connection::activity::{ProgramState, StatusRecord, TerminalProgress};
use rex_rune::settings::MutedTab;

/// Session `s` (the one on screen) has tabs `single` and `split`; session `other` has tabs
/// `build` and `agent`, both out of sight.
fn fixture() -> (Workspace, flume::Receiver<HostCommand>) {
    let (mut ws, rx) = tabbed_workspace("single");
    ws.window_focused = true;
    ws.settings.notifications.system_notifications = false;
    ws.sidebar.toggle();
    let model = &mut ws.hosts[0].model;
    model.sessions.push(session("other"));
    model.views.insert(
        "other".into(),
        serde_json::from_value(serde_json::json!({
            "revision": 1,
            "session_id": "other",
            "active_window_id": "build",
            "windows": [
                {"window_id": "build", "label": "build", "focused_block_id": "block:build",
                 "layers": [{"kind": "tiled", "blocks": [{"block_id": "block:build"}]}]},
                {"window_id": "agent", "label": "agent", "focused_block_id": "block:agent",
                 "layers": [{"kind": "tiled", "blocks": [{"block_id": "block:agent"}]}]}
            ]
        }))
        .expect("a view"),
    );
    (ws, rx)
}

fn working(ws: &mut Workspace, block: &str) {
    ws.hosts[0].model.activity.insert(
        block.into(),
        [(
            String::new(),
            StatusRecord {
                state: ProgramState::Working,
                app: Some("cargo".into()),
                live: true,
                ..Default::default()
            },
        )]
        .into(),
    );
}

fn muted_tab(ws: &mut Workspace, session: &str, window: &str) {
    ws.settings.muted_tabs.push(MutedTab {
        endpoint: ws.settings.hosts[0].endpoint.clone(),
        session: session.into(),
        window: window.into(),
    });
}

fn element(rt: &Runtime<Workspace>, key: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn word(rt: &Runtime<Workspace>, key: &str) -> Option<(String, Option<rune::Color>)> {
    element(rt, key).map(|e| (e.text.unwrap_or_default(), e.text_color))
}

/// The word in a sidebar tab's row. Its element carries no key of its own, so the row's key
/// in its path finds it.
fn sidebar_tab_word(
    rt: &Runtime<Workspace>,
    session: &str,
    tab: &str,
) -> Option<(String, Option<rune::Color>)> {
    let marker = format!("sidebar-tab:0:{session}:{tab}");
    rt.elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.path.contains(&marker)
                && matches!(e.text.as_deref(), Some("Working" | "Done" | "Bell"))
        })
        .map(|e| (e.text.unwrap_or_default(), e.text_color))
}

#[test]
fn the_working_word_is_quiet_by_default_on_every_surface() {
    let (mut ws, _rx) = fixture();
    working(&mut ws, "block:b");
    working(&mut ws, "block:build");
    let rt = runtime(ws);
    assert!(word(&rt, "tab-word:split").is_none(), "no word on a pill");
    assert!(
        word(&rt, "session-word:0:other").is_none(),
        "no word on a session row"
    );
    assert_eq!(rt.state.session_word(0, "other"), None);
    std::fs::remove_file(&rt.state.settings_path).ok();

    // Sidebar tab rows exist with the Sidebar tab position.
    let (mut ws, _rx) = fixture();
    ws.settings.vertical_tabs = true;
    working(&mut ws, "block:b");
    let rt = runtime(ws);
    assert!(
        sidebar_tab_word(&rt, "s", "split").is_none(),
        "no word on a sidebar tab row"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn the_working_word_is_opt_in_on_pills_and_session_rows() {
    use crate::app::theme::{muted, muted_on_rail, palette, rgb};
    let (mut ws, _rx) = fixture();
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    working(&mut ws, "block:build");
    let rt = runtime(ws);
    assert_eq!(
        word(&rt, "tab-word:split"),
        Some(("Working".into(), Some(rgb(palette().muted_on_track))))
    );
    assert_eq!(
        element(&rt, "tab:split").and_then(|e| e.label),
        Some("dev · Working".into()),
        "the pill's accessible name carries the word"
    );
    assert_eq!(
        word(&rt, "session-word:0:other"),
        Some(("Working".into(), Some(rgb(muted_on_rail()))))
    );
    // The tone the word carries is the palette's own muted ink; only each surface's
    // legible variant is drawn.
    let (_, tone, tab) = rt.state.session_word(0, "other").expect("the row's word");
    assert_eq!((tone, tab.as_str()), (muted(), "build"));
    std::fs::remove_file(&rt.state.settings_path).ok();

    let (mut ws, _rx) = fixture();
    ws.settings.vertical_tabs = true;
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    let rt = runtime(ws);
    assert_eq!(
        sidebar_tab_word(&rt, "s", "split"),
        Some(("Working".into(), Some(rgb(muted_on_rail()))))
    );
    assert_eq!(
        element(&rt, "sidebar-tab:0:s:split").and_then(|e| e.label),
        Some("dev · Working".into()),
        "the sidebar row's accessible name carries the word"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_progress_bar_speaks_alone_on_a_pill_but_a_session_row_still_says_working() {
    let (mut ws, _rx) = fixture();
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    ws.hosts[0]
        .model
        .progress
        .insert("block:b".into(), TerminalProgress::Set(Some(25)));
    working(&mut ws, "block:build");
    ws.hosts[0]
        .model
        .progress
        .insert("block:build".into(), TerminalProgress::Set(Some(40)));
    let rt = runtime(ws);
    // The pill already draws the report; "Working" would repeat it.
    assert!(element(&rt, "tab-progress:split").is_some());
    assert!(word(&rt, "tab-word:split").is_none());
    // A session row has no bar, so it still says the program is working.
    assert_eq!(
        word(&rt, "session-word:0:other").map(|(word, _)| word),
        Some("Working".into())
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn working_ranks_below_done_bell_pause_error_and_needs_you() {
    use crate::app::theme::{accent, danger, muted, warning};
    let (mut ws, _rx) = fixture();
    ws.settings.notifications.show_working_in_tabs = true;
    // Working on the earlier tab, every higher word on the later one, so tab order can't
    // stand in for the ranking.
    working(&mut ws, "block:build");
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, tone, tab)| (word.into_owned(), tone, tab)),
        Some(("Working".into(), muted(), "build".into()))
    );
    let host = ws.hosts[0].id;
    ws.unseen_done.insert((host, "agent".into()));
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, tone, tab)| (word.into_owned(), tone, tab)),
        Some(("Done".into(), accent(), "agent".into()))
    );
    ws.unseen_done.remove(&(host, "agent".into()));
    ws.unseen_bells.insert((host, "agent".into()));
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, ..)| word.into_owned()),
        Some("Bell".into())
    );
    ws.unseen_bells.clear();
    ws.hosts[0]
        .model
        .progress
        .insert("block:agent".into(), TerminalProgress::Paused(Some(30)));
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, ..)| word.into_owned()),
        Some("Paused 30%".into())
    );
    ws.hosts[0].model.progress.remove("block:agent");
    ws.hosts[0].model.activity.insert(
        "block:agent".into(),
        [(
            String::new(),
            StatusRecord {
                state: ProgramState::Error,
                app: Some("cargo".into()),
                live: true,
                ..Default::default()
            },
        )]
        .into(),
    );
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, tone, _)| (word.into_owned(), tone)),
        Some(("Error".into(), danger()))
    );
    ws.hosts[0].model.activity.insert(
        "block:agent".into(),
        [(
            String::new(),
            StatusRecord {
                state: ProgramState::Blocked,
                app: Some("cargo".into()),
                live: true,
                ..Default::default()
            },
        )]
        .into(),
    );
    assert_eq!(
        ws.session_word(0, "other")
            .map(|(word, tone, _)| (word.into_owned(), tone)),
        Some(("Needs input".into(), warning()))
    );
}

#[test]
fn the_activity_switch_and_a_mute_silence_the_working_word() {
    let (mut ws, _rx) = fixture();
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    working(&mut ws, "block:build");
    let mut rt = runtime(ws);
    assert!(element(&rt, "tab-word:split").is_some());
    rt.update(|s, _| s.settings.notifications.show_in_tabs = false);
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert!(
        element(&rt, "tab-word:split").is_none(),
        "Activity in tabs is off"
    );
    assert_eq!(rt.state.session_word(0, "other"), None);

    rt.update(|s, _| {
        s.settings.notifications.show_in_tabs = true;
        muted_tab(s, "s", "split");
        muted_tab(s, "other", "build");
    });
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert!(
        element(&rt, "tab-word:split").is_none(),
        "a muted tab stays quiet"
    );
    assert_eq!(
        rt.state.session_word(0, "other"),
        None,
        "a muted session tab says nothing"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();

    // The same mute keeps a sidebar tab row quiet.
    let (mut ws, _rx) = fixture();
    ws.settings.vertical_tabs = true;
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    muted_tab(&mut ws, "s", "split");
    let rt = runtime(ws);
    assert!(sidebar_tab_word(&rt, "s", "split").is_none());
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn the_working_word_uses_legible_inks_on_a_pill_and_a_rail() {
    use crate::app::theme::{
        muted, muted_on_popover, muted_on_rail, muted_on_selected, palette, rgb,
    };
    // Gruvbox is one of the palettes whose plain muted ink misses 4.5:1 on a pill's
    // active fill, the rail's selected fill, the resting popover and the selected row.
    let (mut ws, _rx) = fixture();
    ws.set_chrome(
        rex_rune::settings::ChromeTheme::from_id("gruvbox_dark"),
        &mut rune::Tx::default(),
    );
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    working(&mut ws, "block:build");
    let rt = runtime(ws);
    assert_ne!(
        palette().muted_on_track,
        muted(),
        "Gruvbox needs a pill variant"
    );
    assert_ne!(muted_on_rail(), muted(), "Gruvbox needs a rail variant");
    assert_ne!(
        muted_on_popover(),
        muted(),
        "Gruvbox needs a popover variant"
    );
    assert_ne!(
        muted_on_selected(),
        muted(),
        "Gruvbox needs a selected popover variant"
    );
    let pill = word(&rt, "tab-word:split").expect("the pill's word").1;
    let row = word(&rt, "session-word:0:other").expect("the row's word").1;
    assert_eq!(pill, Some(rgb(palette().muted_on_track)));
    assert_eq!(row, Some(rgb(muted_on_rail())));
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn the_switcher_draws_working_with_legible_popover_and_selected_inks() {
    use crate::app::theme::{muted_on_popover, muted_on_selected, rgb};
    let (mut ws, _rx) = fixture();
    ws.set_chrome(
        rex_rune::settings::ChromeTheme::from_id("gruvbox_dark"),
        &mut rune::Tx::default(),
    );
    working(&mut ws, "block:build");
    ws.picker(true);
    let mut rt = runtime(ws);
    let switcher_working = |rt: &Runtime<Workspace>| -> Option<Option<rune::Color>> {
        rt.elements()
            .into_iter()
            .find(|e| {
                !e.exiting && e.path.contains("entry:") && e.text.as_deref() == Some("Working")
            })
            .map(|e| e.text_color)
    };
    // Default off: Switch session stays quiet.
    assert_eq!(switcher_working(&rt), None);

    // Opt in: unselected row uses `muted_on_popover`, selected row uses `muted_on_selected`.
    rt.update(|s, _| {
        s.settings.notifications.show_working_in_tabs = true;
        // Start with the first row (`s`, current session) highlighted so `other` is at rest.
        s.panel.as_mut().unwrap().selected = 0;
    });
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert_eq!(
        switcher_working(&rt),
        Some(Some(rgb(muted_on_popover()))),
        "resting switcher row uses muted_on_popover"
    );

    rt.update(|s, _| {
        let at = s
            .entries()
            .iter()
            .position(|e| matches!(&e.action, Intent::Select(0, id) if id == "other"))
            .expect("other session row");
        s.panel.as_mut().unwrap().selected = at;
    });
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert_eq!(
        switcher_working(&rt),
        Some(Some(rgb(muted_on_selected()))),
        "selected switcher row uses muted_on_selected"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_disconnected_host_shows_no_working_word_anywhere() {
    let (mut ws, _rx) = fixture();
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    working(&mut ws, "block:build");
    ws.hosts[0].model.connected = false;
    ws.picker(true);
    let rt = runtime(ws);
    assert!(
        element(&rt, "tab:split").is_some(),
        "the disconnected tab pill is still drawn"
    );
    assert!(
        word(&rt, "tab-word:split").is_none(),
        "no Working word on a disconnected toolbar pill"
    );
    assert!(
        word(&rt, "session-word:0:other").is_none(),
        "no Working word on a disconnected session row"
    );
    assert_eq!(rt.state.session_word(0, "other"), None);
    assert!(
        rt.elements().into_iter().any(|e| !e.exiting
            && e.path.contains("entry:")
            && e.text.as_deref() == Some("other-label")),
        "the switcher row for the disconnected session is drawn"
    );
    assert!(
        !rt.elements().into_iter().any(|e| !e.exiting
            && e.path.contains("entry:")
            && e.text.as_deref() == Some("Working")),
        "no Working word in the switcher for a disconnected host"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();

    let (mut ws, _rx) = fixture();
    ws.settings.vertical_tabs = true;
    ws.settings.notifications.show_working_in_tabs = true;
    working(&mut ws, "block:b");
    ws.hosts[0].model.connected = false;
    let rt = runtime(ws);
    assert!(
        element(&rt, "sidebar-tab:0:s:split").is_some(),
        "the disconnected sidebar tab row is still drawn"
    );
    assert!(
        sidebar_tab_word(&rt, "s", "split").is_none(),
        "no Working word on a disconnected sidebar tab row"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}
