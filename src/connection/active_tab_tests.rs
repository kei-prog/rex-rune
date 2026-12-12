//! This client's own tab per session (#237): pinned once, never moved by the server's choice,
//! and stepped to a neighbour only when the tab itself goes.
use super::*;
use serde_json::json;

const S: &str = "session:s";

fn view(revision: u64, active: Option<&str>, tabs: &[&str]) -> session::ViewResponse {
    serde_json::from_value(json!({
        "revision": revision,
        "session_id": S,
        "active_window_id": active,
        "windows": tabs.iter().map(|id| json!({"window_id": id, "layers": []})).collect::<Vec<_>>(),
    }))
    .unwrap()
}

fn model(sessions: &[&str]) -> HostModel {
    HostModel {
        sessions: sessions
            .iter()
            .map(|id| session::Session {
                session_id: (*id).into(),
                label: (*id).into(),
            })
            .collect(),
        ..Default::default()
    }
}

/// What the host worker does with a view: apply it, then settle.
fn apply(m: &mut HostModel, session: &str, view: session::ViewResponse) {
    super::super::apply_view_to_model(m, session, view);
    m.settle_tabs();
}

fn tab(m: &HostModel) -> Option<&str> {
    m.active_window_id(S)
}

#[test]
fn the_selected_session_pins_the_servers_tab_once() {
    let mut m = model(&[S]);
    apply(&mut m, S, view(1, Some("t2"), &["t1", "t2"]));
    assert!(m.local_tabs.is_empty(), "not selected: nothing pinned");
    assert_eq!(
        tab(&m),
        Some("t2"),
        "the server's tab until this client has one"
    );
    m.selected = Some(S.into());
    m.settle_tabs();
    assert_eq!(
        m.local_tabs[S],
        LocalTab {
            window_id: "t2".into(),
            index: 1,
            choice_seq: 0,
        }
    );
    // Without an active tab the first one is pinned.
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, None, &["t1", "t2"]));
    assert_eq!(m.local_tabs[S].window_id, "t1");
}

#[test]
fn reusing_focus_requires_a_pinned_tab_that_is_still_listed() {
    let mut m = model(&[S]);
    apply(&mut m, S, view(1, Some("t1"), &["t1"]));
    assert!(m.is_active_window(S, "t1"), "the server fallback");
    assert!(m.synced_tab_view(S, "t1").is_none());
    m.selected = Some(S.into());
    m.settle_tabs();
    assert_eq!(m.synced_tab_view(S, "t1").unwrap().revision, 1);
    m.background_views.insert(S.into());
    assert!(m.synced_tab_view(S, "t1").is_none());
    m.background_views.clear();
    m.views.insert(S.into(), view(2, Some("t1"), &["t2"]));
    assert!(
        m.synced_tab_view(S, "t1").is_none(),
        "a stale id cannot prove focus"
    );
}

#[test]
fn another_clients_tab_switch_is_not_followed() {
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t1"), &["t1"]));
    // Another client opens a tab and focuses it.
    apply(&mut m, S, view(2, Some("t2"), &["t1", "t2"]));
    assert_eq!(tab(&m), Some("t1"));
    assert_eq!(m.window().unwrap().window_id.as_deref(), Some("t1"));
    assert!(m.is_active_window(S, "t1"));
    assert!(!m.is_active_window(S, "t2"));
    assert_eq!(m.server_active_window_id(S), Some("t2"));
    assert_eq!(m.drifted_tab(S).as_deref(), Some("t1"));
    // ...and switches back: nothing to align any more.
    apply(&mut m, S, view(3, Some("t1"), &["t1", "t2"]));
    assert_eq!(m.drifted_tab(S), None);
}

#[test]
fn background_views_never_pin_a_tab() {
    let mut m = model(&[S, "session:other"]);
    m.selected = Some(S.into());
    apply(&mut m, "session:other", view(1, Some("o2"), &["o1", "o2"]));
    m.background_views.insert("session:other".into());
    m.settle_tabs();
    assert!(!m.local_tabs.contains_key("session:other"));
    assert_eq!(m.active_window_id("session:other"), Some("o2"));
}

#[test]
fn a_closed_tab_falls_back_to_the_neighbour_the_server_would_pick() {
    for (closed, tabs_after, expected) in [
        // The middle tab: the next one takes its place.
        ("t2", &["t1", "t3"][..], Some("t3")),
        // The last tab: the one before it.
        ("t3", &["t1", "t2"][..], Some("t2")),
        // The first tab.
        ("t1", &["t2", "t3"][..], Some("t2")),
    ] {
        let mut m = model(&[S]);
        m.selected = Some(S.into());
        apply(&mut m, S, view(1, Some(closed), &["t1", "t2", "t3"]));
        // Another client focuses t1 and then closes this client's tab.
        apply(&mut m, S, view(2, Some("t1"), tabs_after));
        assert_eq!(tab(&m), expected, "closing {closed}");
        assert_eq!(m.local_tabs[S].window_id, expected.unwrap());
    }
    // The only tab: the entry goes with it.
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t1"), &["t1"]));
    m.selected = None;
    apply(&mut m, S, view(2, None, &[]));
    assert!(m.local_tabs.is_empty());
}

#[test]
fn a_restored_tab_does_not_take_this_client_back() {
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t2"), &["t1", "t2", "t3"]));
    apply(&mut m, S, view(2, Some("t3"), &["t1", "t3"]));
    assert_eq!(tab(&m), Some("t3"));
    // Another client undoes the close: its tab comes back, this client stays.
    apply(&mut m, S, view(3, Some("t2"), &["t1", "t2", "t3"]));
    assert_eq!(tab(&m), Some("t3"));
}

#[test]
fn a_reordered_tab_keeps_its_place_for_the_next_close() {
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t1"), &["t1", "t2", "t3"]));
    apply(&mut m, S, view(2, Some("t1"), &["t2", "t3", "t1"]));
    assert_eq!(m.local_tabs[S].index, 2);
    apply(&mut m, S, view(3, Some("t2"), &["t2", "t3"]));
    assert_eq!(tab(&m), Some("t3"));
}

#[test]
fn stale_views_and_reconnects_keep_the_tab() {
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(5, Some("t1"), &["t1", "t2"]));
    assert!(m.choose_tab(S, "t2"));
    assert_eq!(m.active_tab_choice_seq(S), Some(1));
    assert!(!m.choose_tab(S, "gone"), "only a listed tab can be chosen");
    assert_eq!(m.active_tab_choice_seq(S), Some(1));
    // An older revision is ignored, whatever it says.
    apply(&mut m, S, view(4, Some("t1"), &["t1"]));
    assert_eq!(tab(&m), Some("t2"));
    // A reconnect drops every view, but not this client's tabs.
    m.views.clear();
    m.settle_tabs();
    assert_eq!(m.local_tabs[S].window_id, "t2");
    assert_eq!(tab(&m), None);
    apply(&mut m, S, view(1, Some("t1"), &["t1", "t2"]));
    assert_eq!(tab(&m), Some("t2"));
    // The tab closed while the client was away: its neighbour by the saved place.
    m.views.clear();
    apply(&mut m, S, view(1, Some("t1"), &["t1"]));
    assert_eq!(tab(&m), Some("t1"));
}

#[test]
fn close_recovery_leaves_choice_seq_unchanged_while_choose_tab_bumps_it() {
    let mut m = model(&[S]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t1"), &["t1", "t2", "t3"]));
    assert_eq!(m.active_tab_choice_seq(S), Some(0));
    // Another client closes t1; settle_tabs falls back to t2 without bumping choice_seq.
    apply(&mut m, S, view(2, Some("t2"), &["t2", "t3"]));
    assert_eq!(tab(&m), Some("t2"));
    assert_eq!(m.active_tab_choice_seq(S), Some(0));
    // Explicit choice by this client bumps choice_seq.
    assert!(m.choose_tab(S, "t3"));
    assert_eq!(tab(&m), Some("t3"));
    assert_eq!(m.active_tab_choice_seq(S), Some(1));
}

#[test]
fn an_ended_session_forgets_its_tab() {
    let mut m = model(&[S, "session:other"]);
    m.selected = Some(S.into());
    apply(&mut m, S, view(1, Some("t1"), &["t1"]));
    m.selected = Some("session:other".into());
    m.sessions.retain(|s| s.session_id != S);
    m.settle_tabs();
    assert!(!m.local_tabs.contains_key(S));
}

#[test]
fn window_with_block_names_the_blocks_tab() {
    let mut m = model(&[S]);
    let view: session::ViewResponse = serde_json::from_value(json!({
        "revision": 1, "session_id": S, "active_window_id": "t1",
        "windows": [
            {"window_id": "t1", "layers": [{"kind": "tiled", "blocks": [{"block_id": "b1"}]}]},
            {"window_id": "t2", "layers": [{"kind": "tiled", "blocks": [{"block_id": "b2"}]}]},
        ],
    }))
    .unwrap();
    apply(&mut m, S, view);
    assert_eq!(m.window_with_block(S, "b2").as_deref(), Some("t2"));
    assert_eq!(m.window_with_block(S, "nope"), None);
}
