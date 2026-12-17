use super::input_tests::{close, key, live_pane, next, prompt_barrier};
use super::*;
use tokio::sync::oneshot;

fn target(session: &str, window: Option<&str>) -> VisibleWindow {
    VisibleWindow {
        session: session.into(),
        window: window.map(str::to_owned),
    }
}

fn view(windows: &[(&str, &str)]) -> session::ViewResponse {
    let windows: Vec<_> = windows
        .iter()
        .map(|(window, block)| {
            json!({
                "window_id": window,
                "focused_block_id": block,
                "layers": [{"kind":"tiled", "blocks":[{"block_id":block}]}]
            })
        })
        .collect();
    serde_json::from_value(json!({
        "revision": 1, "active_window_id": windows[0]["window_id"], "windows": windows
    }))
    .unwrap()
}

#[test]
fn selected_and_split_visibility_use_distinct_window_sets() {
    let mut m = HostModel {
        selected: Some("s".into()),
        ..Default::default()
    };
    m.views.insert("s".into(), view(&[("a", "1"), ("b", "2")]));
    m.views.insert("other".into(), view(&[("c", "3")]));
    store_visibility(&mut m, selected_visibility(true));
    assert!(m.block_on_screen("s", "1"));
    assert!(!m.block_on_screen("s", "2"));
    store_visibility(
        &mut m,
        Visible::Windows(vec![
            target("s", Some("b")),
            target("other", None),
            target("s", Some("closed")),
        ]),
    );
    assert!(m.block_on_screen("s", "2"));
    assert!(m.block_on_screen("other", "3"));
    assert!(!m.block_on_screen("s", "1"));
    assert!(!m.block_on_screen("other", "2"));
    store_visibility(&mut m, selected_visibility(false));
    assert!(!m.block_on_screen("s", "2"));
    assert!(m.visible_windows.is_empty() && m.foreground_window.is_none());
}

#[test]
fn only_listed_unattached_sessions_are_eligible_after_bootstrap() {
    let mut m = HostModel {
        sessions: ["a", "b"]
            .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
            .into(),
        ..Default::default()
    };
    let mut state = ControlState::default();
    store_visibility(
        &mut m,
        Visible::Windows(vec![
            target("deleted", None),
            target("b", Some("2")),
            target("a", Some("1")),
        ]),
    );
    assert_eq!(next_slot_attach(&m, &state).as_deref(), Some("b"));
    state.attached.insert("b".into());
    assert_eq!(next_slot_attach(&m, &state).as_deref(), Some("a"));
    state.slot_attach_failed.insert("a".into());
    assert!(next_slot_attach(&m, &state).is_none());
    mirror_visible_foreground(&mut m, &state);
    assert!(m.selected.is_none());
    m.visible_windows.swap(0, 1);
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("b"));
    assert_eq!(m.foreground_window.as_deref(), Some("2"));
    assert!(next_slot_attach(&m, &state).is_none());
    assert_eq!(
        next_slot_attach(&m, &ControlState::default()).as_deref(),
        Some("b")
    );
}

#[test]
fn clipboard_accepts_only_the_foreground_slot_of_the_foreground_host() {
    let mut m = HostModel {
        selected: Some("s".into()),
        ..Default::default()
    };
    m.views.insert("s".into(), view(&[("a", "1"), ("b", "2")]));
    store_visibility(
        &mut m,
        Visible::Windows(vec![target("s", Some("b")), target("s", Some("a"))]),
    );
    m.foreground_window = Some("b".into());
    assert!(clipboard::accepts(&m, "s", "2"));
    assert!(!clipboard::accepts(&m, "s", "1"));
    m.clipboard_background = true;
    assert!(!clipboard::accepts(&m, "s", "2"));
}

#[tokio::test]
async fn reconciliation_keeps_one_worker_per_visible_terminal() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let terminal_view = |tabs: &[(&str, &str)]| {
                let mut view = view(tabs);
                for block in view
                    .windows
                    .iter_mut()
                    .flat_map(|w| &mut w.layers)
                    .flat_map(|l| &mut l.blocks)
                {
                    block.creator_name = Some(activity::TERMINAL.into());
                }
                view
            };
            let mut m = HostModel {
                selected: Some(SESSION.into()),
                views: HashMap::from([
                    (SESSION.into(), terminal_view(&[("a", "1"), ("b", "2")])),
                    (OTHER.into(), terminal_view(&[("c", "3")])),
                ]),
                sessions: vec![
                    session::Session {
                        session_id: SESSION.into(),
                        label: "first".into(),
                    },
                    session::Session {
                        session_id: OTHER.into(),
                        label: "second".into(),
                    },
                ],
                ..Default::default()
            };
            store_visibility(
                &mut m,
                Visible::Windows(vec![
                    target(SESSION, Some("a")),
                    target(SESSION, Some("b")),
                    target(OTHER, Some("c")),
                ]),
            );
            let shared = Shared {
                dial: Default::default(),
                model: Arc::new(Mutex::new(m)),
                wake: title_wake::HostWake::new(flume::bounded(1).0),
            };
            let mut workers = HashMap::new();
            let (commands, _) = flume::unbounded();
            let mut state = ControlState {
                attached: HashSet::from([SESSION.to_owned()]),
                ..Default::default()
            };
            // No yield between reconciliations: inspect the real worker map without connecting
            // these tasks to a data socket.
            reconcile("unused", &shared, &commands, &mut workers, &state, false);
            assert_eq!(workers.len(), 2);
            let first = shared.model.lock().unwrap().terminals["1"].model.clone();
            state.attached.insert(OTHER.to_owned());
            reconcile("unused", &shared, &commands, &mut workers, &state, false);
            assert_eq!(workers.len(), 3);
            shared.update(|m| {
                m.visible_windows.remove(1);
            });
            reconcile("unused", &shared, &commands, &mut workers, &state, false);
            assert_eq!(workers.len(), 2);
            let model = shared.model.lock().unwrap();
            assert!(!model.terminals.contains_key("2"));
            assert!(Arc::ptr_eq(&model.terminals["1"].model, &first));
        })
        .await;
}

#[tokio::test]
async fn newer_visibility_cannot_overtake_a_deferred_older_visibility() {
    let (_listener, host, mut ws) = live_pane().await;
    key(&host, "held");
    let held = next(&mut ws, "client.key").await;
    let request = |method: &str| HostCommand::Request {
        method: method.into(),
        payload: json!({}),
    };

    host.commands.send(request("test.blocked")).unwrap();
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(vec![target(
            SESSION,
            Some("w1"),
        )])))
        .unwrap();
    prompt_barrier(&host, &mut ws, "old queued").await;
    let latest = vec![target(SESSION, None)];
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(
            latest.clone(),
        )))
        .unwrap();
    prompt_barrier(&host, &mut ws, "new queued").await;
    assert!(
        host.model.lock().unwrap().visible_windows.is_empty(),
        "both changes await the input fence"
    );

    reply(&mut ws, &held, 5, json!({})).await;
    let blocked = next(&mut ws, "test.blocked").await;
    reply(&mut ws, &blocked, 6, json!({})).await;
    host.commands.send(request("test.done")).unwrap();
    // Neither applying visibility nor changing the foreground of an already attached
    // session may emit session.view; the only next request is the fence.
    let done = next(&mut ws, "test.done").await;
    assert_eq!(host.model.lock().unwrap().visible_windows, latest);
    reply(&mut ws, &done, 7, json!({})).await;
    close(host, &mut ws).await;
}

#[tokio::test]
async fn unowned_claim_refusal_keeps_the_notice_and_connection() {
    let (_listener, host, mut ws) = live_pane().await;
    host.model.lock().unwrap().notice = Some("Existing notice".into());
    host.commands
        .send(HostCommand::Claim {
            session: SESSION.into(),
            blocks: vec!["block:a".into()],
            mode: OwnMode::Request,
        })
        .unwrap();
    let claim = next(&mut ws, "session.own_block").await;
    assert_eq!(claim["payload"]["mode"], "request");
    send(
        &mut ws,
        json!({
            "type":"response", "id":claim["id"], "seq":5,
            "error":{"code":"block_not_found","message":"The pane closed","status":404},
        }),
    )
    .await;
    host.commands
        .send(HostCommand::Request {
            method: "test.still_connected".into(),
            payload: json!({}),
        })
        .unwrap();
    let fence = next(&mut ws, "test.still_connected").await;
    assert_eq!(
        host.model.lock().unwrap().notice.as_deref(),
        Some("Existing notice")
    );
    reply(&mut ws, &fence, 6, json!({})).await;
    close(host, &mut ws).await;
}

#[tokio::test]
async fn slot_attach_waits_for_exclusive_action_and_reconnect_skips_deleted_targets() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (boot_seen, boot_wait) = oneshot::channel();
    let (queued, wait_queued) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = recv(&mut ws).await;
        assert_eq!(req["method"], "session.bootstrap");
        boot_seen.send(()).unwrap();
        wait_queued.await.unwrap();
        let mut initial = boot();
        initial.attach_all.sessions.push(session::Session {
            session_id: OTHER.into(),
            label: "other".into(),
        });
        initial.selected_session.as_mut().unwrap().view =
            view(&[("tab:a", "pane:a"), ("tab:b", "pane:b")]);
        reply(&mut ws, &req, 1, json!(initial)).await;
        let req = recv(&mut ws).await;
        assert_eq!(req["method"], "client.action");
        assert!(
            tokio::time::timeout(Duration::from_millis(80), ws.next())
                .await
                .is_err(),
            "The exclusive action defers slot attachment and background view reads"
        );
        reply(&mut ws, &req, 2, json!({})).await;
        let req = recv(&mut ws).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], OTHER);
        reply(
            &mut ws,
            &req,
            3,
            json!({
                "client_id":"client:test", "view":view(&[("tab:other","pane:other")])
            }),
        )
        .await;
        let req = recv(&mut ws).await;
        assert_eq!(
            req["method"], "test.sentinel",
            "Changing slot foreground sends no RPC"
        );
        reply(&mut ws, &req, 4, json!({})).await;
        let _ = ws.close(None).await;

        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = recv(&mut ws).await;
        assert_eq!(req["method"], "session.bootstrap");
        assert_eq!(req["payload"]["attach_session_ids"], json!([]));
        let mut next = boot();
        next.selected_session = None;
        reply(&mut ws, &req, 10, json!(next)).await;
        let req = recv(&mut ws).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], SESSION);
        reply(
            &mut ws,
            &req,
            11,
            json!({
                "client_id":"client:test", "view":view(&[("tab:a","pane:a"),("tab:b","pane:b")])
            }),
        )
        .await;
        let req = recv(&mut ws).await;
        assert_eq!(
            req["method"], "test.done",
            "Deleted slot target is never sent"
        );
        reply(&mut ws, &req, 12, json!({})).await;
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    tokio::time::timeout(Duration::from_secs(8), boot_wait)
        .await
        .unwrap()
        .unwrap();
    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(rexrs::api::client::Action::new("probe")),
            window: ActionWindow::Session,
        })
        .unwrap();
    let first = target(SESSION, Some("tab:b"));
    let second = target(OTHER, Some("tab:other"));
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(vec![
            first.clone(),
            second.clone(),
        ])))
        .unwrap();
    queued.send(()).unwrap();
    until(&host, |m| m.block_on_screen(OTHER, "pane:other")).await;
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(vec![
            second, first,
        ])))
        .unwrap();
    until(&host, |m| m.selected.as_deref() == Some(OTHER)).await;
    host.commands
        .send(HostCommand::Request {
            method: "test.sentinel".into(),
            payload: json!({}),
        })
        .unwrap();
    until(&host, |m| !m.connected && m.connection_epoch == 1).await;
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| {
        m.connected && m.connection_epoch > 1 && m.block_on_screen(SESSION, "pane:b")
    })
    .await;
    host.commands
        .send(HostCommand::Request {
            method: "test.done".into(),
            payload: json!({}),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn returning_to_one_view_restores_the_selection_from_before_the_split() {
    let mut m = HostModel {
        sessions: ["a", "b", "c"]
            .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
            .into(),
        selected: Some("a".into()),
        ..Default::default()
    };
    let mut state = ControlState::default();
    state.attached.extend(["a", "b", "c"].map(String::from));
    store_visibility(&mut m, Visible::Windows(vec![target("b", Some("2"))]));
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("b"));
    // Slots change while split; the record stays the one from before the first.
    store_visibility(&mut m, Visible::Windows(vec![target("c", None)]));
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("c"));
    assert_eq!(m.pre_split_selected, Some(Some("a".into())));
    // A host going to the background restores, and a later split records afresh.
    store_visibility(&mut m, selected_visibility(false));
    assert_eq!(m.selected.as_deref(), Some("a"));
    assert!(m.pre_split_selected.is_none());
    store_visibility(&mut m, Visible::Windows(vec![target("b", None)]));
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.pre_split_selected, Some(Some("a".into())));
    // A session that went away while split is not brought back.
    m.sessions.retain(|s| s.session_id != "a");
    store_visibility(&mut m, selected_visibility(false));
    assert_eq!(m.selected.as_deref(), Some("b"));
    assert!(m.pre_split_selected.is_none());
}

#[test]
fn the_host_left_on_screen_keeps_the_focused_slots_session() {
    let mut m = HostModel {
        sessions: ["s0", "s0b"]
            .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
            .into(),
        selected: Some("s0".into()),
        ..Default::default()
    };
    let mut state = ControlState::default();
    state.attached.extend(["s0", "s0b"].map(String::from));
    // With nothing usable selected (a reconnect while split before the slot attached), it
    // falls back to the pre-split selection.
    store_visibility(&mut m, Visible::Windows(vec![target("s0b", None)]));
    m.selected = None;
    store_visibility(&mut m, selected_visibility(true));
    assert_eq!(m.selected.as_deref(), Some("s0"));
    assert!(m.pre_split_selected.is_none());
    store_visibility(&mut m, Visible::Windows(vec![target("s0b", None)]));
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("s0b"));
    assert_eq!(m.pre_split_selected, Some(Some("s0".into())));
    // Experimental off with this host's slot focused: it stays on screen as it was, so
    // its streams are not torn down and the old selection never flashes.
    store_visibility(&mut m, selected_visibility(true));
    assert_eq!(m.selected.as_deref(), Some("s0b"));
    assert!(m.pre_split_selected.is_none());
    assert!(m.visible && m.visible_windows.is_empty());
}

#[test]
fn a_background_host_restores_a_pre_split_selection_of_none() {
    let mut m = HostModel {
        sessions: ["a", "b"]
            .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
            .into(),
        ..Default::default()
    };
    let mut state = ControlState::default();
    state.attached.extend(["a", "b"].map(String::from));
    store_visibility(&mut m, Visible::Windows(vec![target("b", None)]));
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("b"));
    assert_eq!(m.pre_split_selected, Some(None));
    store_visibility(&mut m, selected_visibility(false));
    assert!(
        m.selected.is_none(),
        "no selection before the split, none after"
    );
    assert!(m.pre_split_selected.is_none());
}

#[test]
fn a_selection_restored_after_a_reconnect_while_split_attaches_once_visible() {
    let mut m = HostModel {
        sessions: ["s0", "s1"]
            .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
            .into(),
        selected: Some("s0".into()),
        ..Default::default()
    };
    store_visibility(&mut m, Visible::Windows(vec![target("s1", None)]));
    // A reconnect while split starts a fresh state and attaches no selection.
    let mut state = ControlState::default();
    m.selected = None;
    state.attached.insert("s1".into());
    mirror_visible_foreground(&mut m, &state);
    assert_eq!(m.selected.as_deref(), Some("s1"));
    // Leaving the split for the background restores s0, unattached; a hidden host still
    // attaches nothing eagerly.
    store_visibility(&mut m, selected_visibility(false));
    state.attach_restored_selection = true;
    assert_eq!(m.selected.as_deref(), Some("s0"));
    assert!(next_slot_attach(&m, &state).is_none());
    // Brought back on screen, s0 is attached.
    store_visibility(&mut m, selected_visibility(true));
    assert_eq!(m.selected.as_deref(), Some("s0"));
    assert_eq!(next_slot_attach(&m, &state).as_deref(), Some("s0"));
    state.attached.insert("s0".into());
    assert!(next_slot_attach(&m, &state).is_none());
    // Without a restore on this connection (an ordinary detach, say), nothing is attached.
    state.attached.remove("s0");
    state.attach_restored_selection = false;
    assert!(next_slot_attach(&m, &state).is_none());
}

#[test]
fn leaving_a_split_with_an_attached_selection_does_not_reattach_after_detach() {
    let shared = Shared {
        dial: Default::default(),
        model: Arc::new(Mutex::new(HostModel {
            sessions: ["s0", "s1"]
                .map(|id| serde_json::from_value(json!({"session_id":id,"label":id})).unwrap())
                .into(),
            selected: Some("s0".into()),
            ..Default::default()
        })),
        wake: title_wake::HostWake::new(flume::bounded(1).0),
    };
    let (tx, _rx) = flume::unbounded();
    let mut workers = HashMap::new();
    let mut state = ControlState::default();
    state.attached.insert("s0".into());
    state.attached.insert("s1".into());

    apply_visibility(
        Visible::Windows(vec![target("s1", None)]),
        "unix:///tmp/test.sock",
        &shared,
        &tx,
        &mut workers,
        &mut state,
    );
    assert!(!state.attach_restored_selection);

    // Leaving split mode when the kept/restored selection is already attached must not arm
    // attach_restored_selection, so a later session.detach will not immediately reattach it.
    apply_visibility(
        selected_visibility(true),
        "unix:///tmp/test.sock",
        &shared,
        &tx,
        &mut workers,
        &mut state,
    );
    assert!(!state.attach_restored_selection);
    state.attached.remove("s1");
    assert!(next_slot_attach(&shared.model.lock().unwrap(), &state).is_none());
}

/// The next request that is not a background read, which is answered.
async fn next_control(ws: &mut WebSocketStream<TcpStream>, seq: u64) -> Value {
    loop {
        let req = recv(ws).await;
        match req["method"].as_str().unwrap_or("") {
            "session.view" => reply(ws, &req, seq, json!(view(&[("tab:a", "pane:a")]))).await,
            "com.superlogical.terminal.program_status" => {
                reply(ws, &req, seq, json!({"records": []})).await;
            }
            "com.superlogical.terminal.title" => {
                reply(ws, &req, seq, json!({"title": ""})).await;
            }
            "com.superlogical.terminal.process" => reply(ws, &req, seq, json!({})).await,
            _ => return req,
        }
    }
}

#[tokio::test]
async fn leaving_a_split_reconnected_while_split_attaches_the_restored_selection_when_shown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (attached, wait_attached) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.bootstrap");
        let mut initial = boot();
        initial.attach_all.sessions.push(session::Session {
            session_id: OTHER.into(),
            label: "other".into(),
        });
        initial.selected_session.as_mut().unwrap().view = view(&[("tab:a", "pane:a")]);
        reply(&mut ws, &req, 1, json!(initial)).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], OTHER);
        let other = json!({
            "client_id":"client:test", "view":view(&[("tab:other","pane:other")])
        });
        reply(&mut ws, &req, 2, other.clone()).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "test.sentinel");
        reply(&mut ws, &req, 3, json!({})).await;
        let _ = ws.close(None).await;

        // Reconnected while split: no selection is attached, only the slot's session.
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.bootstrap");
        assert_eq!(req["payload"]["attach_session_ids"], json!([]));
        let mut next = boot();
        next.attach_all.sessions.push(session::Session {
            session_id: OTHER.into(),
            label: "other".into(),
        });
        next.selected_session = None;
        reply(&mut ws, &req, 10, json!(next)).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], OTHER);
        reply(&mut ws, &req, 11, other).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(
            req["method"], "test.hidden",
            "A hidden host attaches its restored selection only once shown"
        );
        reply(&mut ws, &req, 12, json!({})).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], SESSION);
        reply(
            &mut ws,
            &req,
            13,
            json!({"client_id":"client:test", "view":view(&[("tab:a","pane:a")])}),
        )
        .await;
        attached.send(()).unwrap();
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "test.done");
        reply(&mut ws, &req, 14, json!({})).await;
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    until(&host, |m| m.connected).await;
    host.commands
        .send(HostCommand::VisibleWindows(Visible::Windows(vec![target(
            OTHER,
            Some("tab:other"),
        )])))
        .unwrap();
    until(&host, |m| m.block_on_screen(OTHER, "pane:other")).await;
    host.commands
        .send(HostCommand::Request {
            method: "test.sentinel".into(),
            payload: json!({}),
        })
        .unwrap();
    until(&host, |m| !m.connected && m.connection_epoch == 1).await;
    host.commands.send(HostCommand::Reconnect).unwrap();
    until(&host, |m| {
        m.connected && m.connection_epoch > 1 && m.block_on_screen(OTHER, "pane:other")
    })
    .await;
    host.commands.send(HostCommand::Visibility(false)).unwrap();
    until(&host, |m| {
        !m.visible && m.selected.as_deref() == Some(SESSION)
    })
    .await;
    host.commands
        .send(HostCommand::Request {
            method: "test.hidden".into(),
            payload: json!({}),
        })
        .unwrap();
    host.commands.send(HostCommand::Visibility(true)).unwrap();
    tokio::time::timeout(Duration::from_secs(8), wait_attached)
        .await
        .unwrap()
        .unwrap();
    until(&host, |m| m.block_on_screen(SESSION, "pane:a")).await;
    assert_eq!(
        host.model.lock().unwrap().selected.as_deref(),
        Some(SESSION)
    );
    host.commands
        .send(HostCommand::Request {
            method: "test.done".into(),
            payload: json!({}),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap();
}

/// Like `next_control`, but does NOT swallow `session.view`, so tests asserting that no
/// `session.view` RPC is sent fail immediately if one arrives.
async fn next_control_strict_no_view(ws: &mut WebSocketStream<TcpStream>) -> Value {
    loop {
        let req = recv(ws).await;
        match req["method"].as_str().unwrap_or("") {
            "com.superlogical.terminal.program_status" => {
                reply(ws, &req, 9, json!({"records": []})).await;
            }
            "com.superlogical.terminal.title" => {
                reply(ws, &req, 9, json!({"title": ""})).await;
            }
            "com.superlogical.terminal.process" => reply(ws, &req, 9, json!({})).await,
            _ => return req,
        }
    }
}

#[tokio::test]
async fn configured_action_aligns_to_slot_window_or_refuses() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.bootstrap");
        let mut initial = boot();
        initial.selected_session.as_mut().unwrap().view =
            view(&[("tab:a", "pane:a"), ("tab:b", "pane:b")]);
        reply(&mut ws, &req, 1, json!(initial)).await;

        // Server and local_tabs both start on tab:a, while the action targets slot window tab:b.
        // The worker must focus tab:b on the server before sending client.action.
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.focus_window");
        assert_eq!(req["payload"]["session_id"], SESSION);
        assert_eq!(req["payload"]["window_id"], "tab:b");
        reply(&mut ws, &req, 2, json!({})).await;

        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.attach");
        let mut focused_b = view(&[("tab:a", "pane:a"), ("tab:b", "pane:b")]);
        focused_b.revision = 2;
        focused_b.active_window_id = Some("tab:b".into());
        reply(
            &mut ws,
            &req,
            3,
            json!({"client_id":"client:test", "view": focused_b}),
        )
        .await;

        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "client.action");
        assert_eq!(req["payload"]["action"], "split_here");
        reply(&mut ws, &req, 4, json!({})).await;

        // Follow-up refresh after config action.
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.attach");
        reply(
            &mut ws,
            &req,
            5,
            json!({"client_id":"client:test", "view": focused_b}),
        )
        .await;

        // A missing target window must be refused locally without sending client.action.
        let req = next_control(&mut ws, 9).await;
        assert_eq!(
            req["method"], "test.done",
            "action targeting missing window must not be sent"
        );
        reply(&mut ws, &req, 6, json!({})).await;
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    until(&host, |m| {
        m.connected && m.active_window_id(SESSION) == Some("tab:a")
    })
    .await;
    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(
                rexrs::api::client::Action::new("split_here")
                    .origin("key")
                    .session_id(SESSION),
            ),
            window: ActionWindow::Tab("tab:b".into()),
        })
        .unwrap();
    until(&host, |m| {
        m.server_active_window_id(SESSION) == Some("tab:b") && m.actions_in_flight == 0
    })
    .await;

    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(
                rexrs::api::client::Action::new("never_sent")
                    .origin("key")
                    .session_id(SESSION),
            ),
            window: ActionWindow::Tab("tab:missing".into()),
        })
        .unwrap();
    until(&host, |m| m.notice.as_deref() == Some(ACTION_NOT_ALIGNED)).await;
    {
        host.model.lock().unwrap().notice = None;
    }
    // An unresolved workspace slot (opening/no view yet) must also refuse without sending
    // client.action even when local_tabs is empty.
    {
        host.model.lock().unwrap().local_tabs.clear();
    }
    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(
                rexrs::api::client::Action::new("never_sent_unresolved")
                    .origin("key")
                    .session_id(SESSION),
            ),
            window: ActionWindow::Unresolved,
        })
        .unwrap();
    until(&host, |m| m.notice.as_deref() == Some(ACTION_NOT_ALIGNED)).await;
    {
        host.model.lock().unwrap().notice = None;
    }
    // A vacant workspace slot has `session_id: None` and `ActionWindow::Unresolved`; it must
    // also refuse with ACTION_NOT_ALIGNED and send zero `client.action` requests.
    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(
                rexrs::api::client::Action::new("never_sent_vacant").origin("palette"),
            ),
            window: ActionWindow::Unresolved,
        })
        .unwrap();
    until(&host, |m| m.notice.as_deref() == Some(ACTION_NOT_ALIGNED)).await;
    host.commands
        .send(HostCommand::Request {
            method: "test.done".into(),
            payload: json!({}),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn restore_selected_never_sends_focus_window_or_view_on_api19() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 21).await;
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "session.bootstrap");
        let mut initial = boot();
        initial.attach_all.sessions.push(session::Session {
            session_id: OTHER.into(),
            label: "other".into(),
        });
        initial.selected_session.as_mut().unwrap().view =
            view(&[("tab:a", "pane:a"), ("tab:b", "pane:b")]);
        reply(&mut ws, &req, 1, json!(initial)).await;

        // Let any post-bootstrap background sweep finish before testing RestoreSelected.
        let req = next_control(&mut ws, 9).await;
        assert_eq!(req["method"], "test.ready");
        reply(&mut ws, &req, 2, json!({})).await;

        // First RestoreSelected(OTHER) while OTHER is unattached may send session.attach only:
        // never session.focus_window and never session.view (strictly checked).
        let req = next_control_strict_no_view(&mut ws).await;
        assert_eq!(req["method"], "session.attach");
        assert_eq!(req["payload"]["session_id"], OTHER);
        let mut other_view = view(&[("tab:o1", "pane:o1"), ("tab:o2", "pane:o2")]);
        other_view.active_window_id = Some("tab:o2".into());
        reply(
            &mut ws,
            &req,
            3,
            json!({"client_id":"client:test", "view": other_view}),
        )
        .await;

        // Second RestoreSelected(SESSION) while SESSION is already attached with tab drift
        // must emit zero RPCs (strictly checking no session.focus_window and no session.view)
        // before test.done.
        let req = next_control_strict_no_view(&mut ws).await;
        assert_eq!(
            req["method"], "test.done",
            "RestoreSelected must not emit session.focus_window or session.view"
        );
        reply(&mut ws, &req, 4, json!({})).await;
    });

    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    until(&host, |m| {
        m.connected && m.active_window_id(SESSION) == Some("tab:a")
    })
    .await;
    // Drain post-bootstrap background sweep before sending RestoreSelected commands.
    host.commands
        .send(HostCommand::Request {
            method: "test.ready".into(),
            payload: json!({}),
        })
        .unwrap();
    // Simulate tab drift on SESSION (server shows tab:b, local_tabs has tab:a).
    {
        let mut m = host.model.lock().unwrap();
        m.views.get_mut(SESSION).unwrap().active_window_id = Some("tab:b".into());
    }
    host.commands
        .send(HostCommand::RestoreSelected(OTHER.into()))
        .unwrap();
    until(&host, |m| m.selected.as_deref() == Some(OTHER)).await;
    host.commands
        .send(HostCommand::RestoreSelected(SESSION.into()))
        .unwrap();
    host.commands
        .send(HostCommand::Request {
            method: "test.done".into(),
            payload: json!({}),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        host.model.lock().unwrap().selected.as_deref(),
        Some(SESSION)
    );
}
