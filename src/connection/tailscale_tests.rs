use super::*;
use tailscale::TailscaleAction;

/// Welcome and a bootstrap whose status reports built-in Tailscale as `status` (none: left out).
async fn ready(ws: &mut WebSocketStream<TcpStream>, status: Option<Value>) {
    welcome(ws, 37).await;
    let request = next(ws).await;
    assert_eq!(request["method"], "session.bootstrap");
    let mut boot = serde_json::to_value(boot()).unwrap();
    boot["server_status"]["pid"] = json!(7);
    if let Some(status) = status {
        boot["server_status"]["tailscale"] = status;
    }
    reply(ws, &request, 1, boot).await;
}

fn status(state: &str, allow: bool) -> Value {
    json!({"state": state, "allow_tailnet_members": allow})
}

async fn answer(ws: &mut WebSocketStream<TcpStream>, request: &Value, tailscale: Value) {
    send(
        ws,
        json!({"type":"response","id":request["id"],"payload":{"tailscale":tailscale}}),
    )
    .await;
}

async fn barrier(ws: &mut WebSocketStream<TcpStream>) {
    let barrier = next(ws).await;
    assert_eq!(
        barrier["method"], "test.barrier",
        "nothing else was sent or retried"
    );
    reply(ws, &barrier, 2, json!({})).await;
}

fn send_barrier(host: &HostConnection) {
    host.commands
        .send(HostCommand::Request {
            method: "test.barrier".into(),
            payload: json!({}),
        })
        .unwrap();
}

fn change(host: &HostConnection, epoch: u64, action: TailscaleAction) {
    host.commands
        .send(HostCommand::Tailscale { epoch, action })
        .unwrap();
}

fn state(m: &HostModel) -> Option<String> {
    tailscale::reported(&m.server_info).map(|t| t.state.clone())
}

async fn settled(host: &HostConnection) -> HostModel {
    until(host, |m| {
        !m.tailscale_in_flight && m.tailscale_result.is_some()
    })
    .await;
    let mut m = host.model.lock().unwrap();
    let model = m.clone();
    m.tailscale_result = None;
    model
}

#[tokio::test]
async fn each_change_sends_one_request_applies_its_reply_and_refuses_overlap() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (hold, held) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("disabled", true))).await;
        let enable = next(&mut ws).await;
        assert_eq!(enable["method"], "server.tailscale.enable");
        assert_eq!(
            enable["payload"],
            json!({"allow_tailnet_members": true}),
            "member access is kept; outbound is Rex's default"
        );
        assert!(enable["id"].as_str().unwrap().starts_with("detached:"));
        held.await.unwrap();
        answer(
            &mut ws,
            &enable,
            json!({"state":"running","allow_tailnet_members":true,"outbound":true,
                "https":{"state":"available","url":"https://rex.tail1234.ts.net"}}),
        )
        .await;
        // A member change echoes the outbound the latest report holds.
        let members = next(&mut ws).await;
        assert_eq!(members["method"], "server.tailscale.enable");
        assert_eq!(
            members["payload"],
            json!({"allow_tailnet_members": false, "outbound": true})
        );
        answer(&mut ws, &members, status("running", false)).await;
        for (method, reply) in [
            ("server.tailscale.disable", status("disabled", false)),
            ("server.tailscale.enable", status("needs_login", false)),
            ("server.tailscale.login", {
                let mut s = status("needs_login", false);
                s["auth_url"] = json!("https://login.tailscale.com/a/1");
                s
            }),
            ("server.tailscale.logout", status("disabled", false)),
        ] {
            let request = next(&mut ws).await;
            assert_eq!(request["method"], method);
            answer(&mut ws, &request, reply).await;
        }
        barrier(&mut ws).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(
        &host,
        epoch,
        TailscaleAction::Enable {
            allow_tailnet_members: true,
        },
    );
    until(&host, |m| m.tailscale_in_flight).await;
    // A second change while the first waits is refused, never queued or sent.
    change(&host, epoch, TailscaleAction::Disable);
    until(&host, |m| {
        m.notice
            .as_deref()
            .is_some_and(|n| n.contains("still waiting"))
    })
    .await;
    assert!(host.model.lock().unwrap().tailscale_in_flight);
    host.model.lock().unwrap().tailscale_result = None;
    hold.send(()).unwrap();
    let m = settled(&host).await;
    assert_eq!(state(&m).as_deref(), Some("running"));
    let t = tailscale::reported(&m.server_info).unwrap();
    assert_eq!(t.outbound, Some(true));
    assert!(
        m.server_info.process.reported().unwrap().pid == Some(7),
        "only Tailscale changes"
    );
    assert!(
        m.tailscale_result
            .as_deref()
            .unwrap()
            .starts_with("Done. Built-in Tailscale is running.")
    );
    assert!(m.connected);

    let steps = [
        (
            TailscaleAction::SetMemberAccess {
                allow_tailnet_members: false,
            },
            "running",
        ),
        (TailscaleAction::Disable, "disabled"),
        (
            TailscaleAction::Enable {
                allow_tailnet_members: false,
            },
            "needs_login",
        ),
        (TailscaleAction::Login, "needs_login"),
        (TailscaleAction::Logout, "disabled"),
    ];
    for (action, expected) in steps {
        let login = action == TailscaleAction::Login;
        change(&host, epoch, action);
        let m = settled(&host).await;
        assert_eq!(state(&m).as_deref(), Some(expected));
        if login {
            assert!(
                m.tailscale_result
                    .unwrap()
                    .contains("open the sign-in link")
            );
        }
    }
    send_barrier(&host);
    until(&host, |m| m.notice.is_none() && m.connected).await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn refusals_are_explained_sanitized_and_never_disconnect_or_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let cases = [
        ("forbidden", 403, "only over its own Unix socket"),
        ("not_supported", 400, "cannot run built-in Tailscale"),
        ("conflict", 409, "conflict: shutting down"),
        ("bad_request", 400, "bad_request: tags need members"),
    ];
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("running", true))).await;
        for (code, status, _) in cases {
            let request = next(&mut ws).await;
            assert_eq!(request["method"], "server.tailscale.disable");
            let message = match code {
                "conflict" => "shutting\u{7} down\u{202e}\n",
                "bad_request" => "tags need members",
                _ => "private refusal",
            };
            send(
                &mut ws,
                json!({"type":"response","id":request["id"],
                    "error":{"code":code,"status":status,"message":message}}),
            )
            .await;
            barrier(&mut ws).await;
        }
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    for (_, _, words) in cases {
        change(&host, epoch, TailscaleAction::Disable);
        until(&host, |m| {
            m.tailscale_result.is_some() && m.notice.is_some()
        })
        .await;
        {
            let mut m = host.model.lock().unwrap();
            let result = m.tailscale_result.take().unwrap();
            assert!(result.starts_with("Could not turn off built-in Tailscale"));
            assert!(result.contains(words), "{result}");
            assert!(result.contains("Nothing was retried"));
            assert!(!result.contains("private refusal"));
            assert!(!result.chars().any(|c| c.is_control() || c == '\u{202e}'));
            assert_eq!(m.notice.as_deref(), Some(result.as_str()));
            assert!(m.connected && !m.tailscale_in_flight);
            assert_eq!(m.connection_epoch, epoch, "the host stays connected");
            assert_eq!(state(&m).as_deref(), Some("running"), "nothing applied");
        }
        send_barrier(&host);
        until(&host, |m| m.notice.is_none()).await;
    }
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn stale_epochs_and_servers_without_tailscale_never_reach_the_wire() {
    for reported in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut ws = accept(&listener, "rex.control.v1").await;
            ready(&mut ws, reported.then(|| status("running", true))).await;
            barrier(&mut ws).await;
            assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
        });
        let host = HostConnection::spawn(endpoint, None, None, None, false, None);
        connected(&host).await;
        let epoch = host.model.lock().unwrap().connection_epoch;
        change(
            &host,
            if reported { epoch + 1 } else { epoch },
            TailscaleAction::Logout,
        );
        until(&host, |m| m.notice.is_some()).await;
        {
            let m = host.model.lock().unwrap();
            let notice = m.notice.as_deref().unwrap();
            assert!(
                notice.contains(if reported {
                    "connection changed"
                } else {
                    "does not report built-in Tailscale"
                }),
                "{notice}"
            );
            assert!(!m.tailscale_in_flight);
            // A stale request's words do not land on this connection's Settings line.
            assert_eq!(m.tailscale_result.is_some(), !reported);
        }
        send_barrier(&host);
        until(&host, |m| m.notice.is_none()).await;
        drop(host);
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn a_dropped_connection_ends_the_change_unconfirmed_and_reconnect_starts_clean() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (reconnect, reconnected) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("running", true))).await;
        let request = next(&mut ws).await;
        assert_eq!(request["method"], "server.tailscale.disable");
        drop(ws);
        reconnected.await.unwrap();
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("running", true))).await;
        // Nothing is replayed on the new connection.
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(&host, epoch, TailscaleAction::Disable);
    until(&host, |m| !m.connected).await;
    until(&host, |m| {
        !m.tailscale_in_flight && m.tailscale_result.is_some()
    })
    .await;
    {
        let m = host.model.lock().unwrap();
        let result = m.tailscale_result.as_deref().unwrap();
        // Whichever saw it first, the reply's end or the connection's, says so.
        assert!(result.contains("dropped first"), "{result}");
        assert!(result.contains("Nothing was retried"));
    }
    // Asked while disconnected: refused, never queued for the next connection.
    change(&host, epoch, TailscaleAction::Login);
    until(&host, |m| {
        m.tailscale_result
            .as_deref()
            .is_some_and(|r| r.contains("not sent"))
    })
    .await;
    reconnect.send(()).unwrap();
    until(&host, |m| m.connected && m.connection_epoch == epoch + 1).await;
    {
        let m = host.model.lock().unwrap();
        assert!(!m.tailscale_in_flight);
        assert_eq!(m.tailscale_result, None, "a new connection starts clean");
        assert_eq!(state(&m).as_deref(), Some("running"));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_finished_change_reads_the_status_again_for_an_identified_front_end() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("disabled", false))).await;
        let version = next(&mut ws).await;
        assert_eq!(version["method"], "server.version");
        send(
            &mut ws,
            json!({"type":"response","id":version["id"],"payload":{"rex_version":"1"}}),
        )
        .await;
        let enable = next(&mut ws).await;
        assert_eq!(enable["method"], "server.tailscale.enable");
        assert_eq!(enable["payload"], json!({"allow_tailnet_members": false}));
        answer(&mut ws, &enable, status("starting", false)).await;
        let status_read = next(&mut ws).await;
        assert_eq!(status_read["method"], "server.status");
        send(
            &mut ws,
            json!({"type":"response","id":status_read["id"],"payload":{"pid":7,
                "listeners":[{"endpoint":"tailnet://:7297","transport":"tailscale"}],
                "tailscale":{"state":"running","allow_tailnet_members":false}}}),
        )
        .await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    host.commands.send(HostCommand::Identify).unwrap();
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(
        &host,
        epoch,
        TailscaleAction::Enable {
            allow_tailnet_members: false,
        },
    );
    until(&host, |m| {
        state(m).as_deref() == Some("running")
            && m.server_info
                .process
                .reported()
                .is_some_and(|p| p.listeners.len() == 1)
    })
    .await;
    assert!(
        host.model
            .lock()
            .unwrap()
            .tailscale_result
            .as_deref()
            .unwrap()
            .contains("starting"),
        "the reply's own state is the result"
    );
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

/// Welcome, a bootstrap reporting `status`, and the version read an identified front end sends.
async fn identified(ws: &mut WebSocketStream<TcpStream>, status: Value) {
    ready(ws, Some(status)).await;
    let version = next(ws).await;
    assert_eq!(version["method"], "server.version");
    send(
        ws,
        json!({"type":"response","id":version["id"],"payload":{"rex_version":"1"}}),
    )
    .await;
}

/// The status read after a change or a `tailscale_status_changed` event, answered with `status`.
async fn status_read(ws: &mut WebSocketStream<TcpStream>, status: Value) {
    let read = next(ws).await;
    assert_eq!(read["method"], "server.status");
    send(
        ws,
        json!({"type":"response","id":read["id"],"payload":{"pid":7,"tailscale":status}}),
    )
    .await;
}

fn spawn_identified(endpoint: String, timeout: Option<Duration>) -> HostConnection {
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    // Set before the server task can run, so the first connection's writer reads it.
    host.model.lock().unwrap().tailscale_timeout = timeout;
    host.commands.send(HostCommand::Identify).unwrap();
    host
}

#[tokio::test]
async fn a_member_change_after_an_off_or_tagged_report_never_reaches_the_wire() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        identified(&mut ws, status("running", false)).await;
        let mut tagged = status("running", true);
        tagged["tags"] = json!(["tag:rex"]);
        for (seq, report) in [(2, status("disabled", false)), (3, tagged)] {
            send(
                &mut ws,
                json!({"type":"event","seq":seq,"payload":{"type":"tailscale_status_changed","payload":{}}}),
            )
            .await;
            status_read(&mut ws, report).await;
            // The queued member change is refused: the next request is the barrier.
            barrier(&mut ws).await;
        }
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, None);
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    for (expected, words) in [
        ((false, false), "only sent while it is on"),
        ((true, true), "tagged"),
    ] {
        until(&host, |m| {
            tailscale::reported(&m.server_info)
                .map(|t| (tailscale::Phase::of(t).is_on(), !t.tags.is_empty()))
                == Some(expected)
        })
        .await;
        change(
            &host,
            epoch,
            TailscaleAction::SetMemberAccess {
                allow_tailnet_members: true,
            },
        );
        until(&host, |m| m.notice.is_some()).await;
        {
            let m = host.model.lock().unwrap();
            let result = m.tailscale_result.as_deref().unwrap();
            assert!(result.contains(words), "{result}");
            assert!(!m.tailscale_in_flight && m.connected);
        }
        send_barrier(&host);
        until(&host, |m| m.notice.is_none()).await;
    }
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn an_exclusive_action_does_not_hold_back_the_deadline_only_the_status_read() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        identified(&mut ws, status("running", false)).await;
        let disable = next(&mut ws).await;
        assert_eq!(disable["method"], "server.tailscale.disable");
        let action = next(&mut ws).await;
        assert_eq!(action["method"], "client.action");
        released.await.unwrap();
        reply(&mut ws, &action, 2, json!({})).await;
        // Only once the action is done does the status read go out.
        status_read(&mut ws, status("running", false)).await;
        barrier(&mut ws).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, Some(Duration::from_millis(300)));
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(&host, epoch, TailscaleAction::Disable);
    until(&host, |m| m.tailscale_in_flight).await;
    host.commands
        .send(HostCommand::Action {
            generation: 1,
            request: Box::new(rexrs::api::client::Action::new("test.hold")),
            window: ActionWindow::Session,
        })
        .unwrap();
    until(&host, |m| m.actions_in_flight == 1).await;
    // The action holds the control connection far past the deadline; the change still ends.
    until(&host, |m| {
        !m.tailscale_in_flight
            && m.tailscale_result
                .as_deref()
                .is_some_and(|r| r.contains("did not answer"))
    })
    .await;
    assert_eq!(host.model.lock().unwrap().actions_in_flight, 1);
    release.send(()).unwrap();
    until(&host, |m| m.actions_in_flight == 0).await;
    send_barrier(&host);
    until(&host, |m| m.notice.is_none()).await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_late_reply_after_the_deadline_changes_nothing_and_nothing_is_resent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (late, send_late) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        identified(&mut ws, status("running", false)).await;
        let disable = next(&mut ws).await;
        assert_eq!(disable["method"], "server.tailscale.disable");
        // No answer in time: the client gives up and reads the status again.
        status_read(&mut ws, status("running", false)).await;
        send_late.await.unwrap();
        answer(&mut ws, &disable, status("disabled", false)).await;
        // Nothing is sent again for the change.
        barrier(&mut ws).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, Some(Duration::from_millis(300)));
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(&host, epoch, TailscaleAction::Disable);
    until(&host, |m| {
        !m.tailscale_in_flight && m.tailscale_result.is_some() && m.notice.is_some()
    })
    .await;
    let result = host.model.lock().unwrap().tailscale_result.clone().unwrap();
    assert!(
        result.starts_with("Could not turn off built-in Tailscale: Rex did not answer"),
        "{result}"
    );
    assert!(result.contains("Nothing was retried"));
    late.send(()).unwrap();
    // Give the late reply time to arrive before the barrier that follows it on the wire.
    tokio::time::sleep(Duration::from_millis(100)).await;
    send_barrier(&host);
    until(&host, |m| m.notice.is_none()).await;
    {
        let m = host.model.lock().unwrap();
        assert_eq!(
            state(&m).as_deref(),
            Some("running"),
            "the late reply is ignored"
        );
        assert_eq!(m.tailscale_result.as_deref(), Some(result.as_str()));
        assert!(m.connected && !m.tailscale_in_flight);
    }
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_member_change_waits_for_the_status_read_a_change_event_starts() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (asked, read_asked) = tokio::sync::oneshot::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (failed, read_failed) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        identified(&mut ws, status("running", false)).await;
        send(
            &mut ws,
            json!({"type":"event","seq":2,"payload":{"type":"tailscale_status_changed","payload":{}}}),
        )
        .await;
        // Withhold the read's answer while the member change is asked for.
        let read = next(&mut ws).await;
        assert_eq!(read["method"], "server.status");
        asked.send(()).unwrap();
        barrier(&mut ws).await;
        released.await.unwrap();
        send(
            &mut ws,
            json!({"type":"response","id":read["id"],"payload":{"pid":7,
                "tailscale":status("running", false)}}),
        )
        .await;
        // On the fresh report, the member change goes out.
        let members = next(&mut ws).await;
        assert_eq!(members["method"], "server.tailscale.enable");
        assert_eq!(members["payload"], json!({"allow_tailnet_members": true}));
        answer(&mut ws, &members, status("running", true)).await;
        status_read(&mut ws, status("running", true)).await;
        // A refresh that fails leaves the report out of date.
        send(
            &mut ws,
            json!({"type":"event","seq":3,"payload":{"type":"tailscale_status_changed","payload":{}}}),
        )
        .await;
        let read = next(&mut ws).await;
        assert_eq!(read["method"], "server.status");
        send(
            &mut ws,
            json!({"type":"response","id":read["id"],
                "error":{"code":"internal","status":500,"message":"no"}}),
        )
        .await;
        failed.send(()).unwrap();
        barrier(&mut ws).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, None);
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    let members = |allow| TailscaleAction::SetMemberAccess {
        allow_tailnet_members: allow,
    };
    read_asked.await.unwrap();
    until(&host, |m| m.server_info.tailscale_stale).await;
    change(&host, epoch, members(true));
    until(&host, |m| m.notice.is_some()).await;
    {
        let m = host.model.lock().unwrap();
        let result = m.tailscale_result.as_deref().unwrap();
        assert!(result.contains("has not been read yet"), "{result}");
        assert!(!m.tailscale_in_flight);
    }
    send_barrier(&host);
    until(&host, |m| m.notice.is_none()).await;
    release.send(()).unwrap();
    until(&host, |m| !m.server_info.tailscale_stale).await;
    host.model.lock().unwrap().tailscale_result = None;
    change(&host, epoch, members(true));
    let m = settled(&host).await;
    assert!(m.tailscale_result.as_deref().unwrap().starts_with("Done."));
    assert!(
        tailscale::reported(&m.server_info)
            .unwrap()
            .allow_tailnet_members
    );
    read_failed.await.unwrap();
    until(&host, |m| m.server_info.tailscale_stale).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(host.model.lock().unwrap().server_info.tailscale_stale);
    change(&host, epoch, members(false));
    until(&host, |m| m.notice.is_some()).await;
    assert!(
        host.model
            .lock()
            .unwrap()
            .tailscale_result
            .as_deref()
            .unwrap()
            .contains("has not been read yet")
    );
    send_barrier(&host);
    until(&host, |m| m.notice.is_none()).await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn turning_on_when_the_latest_report_is_on_sends_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        ready(&mut ws, Some(status("running", false))).await;
        barrier(&mut ws).await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = HostConnection::spawn(endpoint, None, None, None, false, None);
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(
        &host,
        epoch,
        TailscaleAction::Enable {
            allow_tailnet_members: false,
        },
    );
    until(&host, |m| m.tailscale_result.is_some()).await;
    {
        let m = host.model.lock().unwrap();
        assert_eq!(
            m.tailscale_result.as_deref(),
            Some("Built-in Tailscale is already on. Nothing was sent.")
        );
        assert_eq!(m.notice, None, "not an error");
        assert!(!m.tailscale_in_flight);
    }
    send_barrier(&host);
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_change_reply_does_not_clear_an_announced_change_still_unread() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (withheld, reads_withheld) = tokio::sync::oneshot::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        identified(&mut ws, status("running", false)).await;
        let members = next(&mut ws).await;
        assert_eq!(members["method"], "server.tailscale.enable");
        // Rex announces a change while the write is in flight.
        send(
            &mut ws,
            json!({"type":"event","seq":2,"payload":{"type":"tailscale_status_changed","payload":{}}}),
        )
        .await;
        let announced = next(&mut ws).await;
        assert_eq!(announced["method"], "server.status");
        answer(&mut ws, &members, status("running", true)).await;
        // The write's own follow-up read; neither read is answered yet.
        let follow_up = next(&mut ws).await;
        assert_eq!(follow_up["method"], "server.status");
        withheld.send(()).unwrap();
        barrier(&mut ws).await;
        released.await.unwrap();
        send(
            &mut ws,
            json!({"type":"response","id":follow_up["id"],"payload":{"pid":7,
                "tailscale":status("disabled", true)}}),
        )
        .await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, None);
    connected(&host).await;
    until(&host, |m| m.server_info.build.settled()).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    change(
        &host,
        epoch,
        TailscaleAction::SetMemberAccess {
            allow_tailnet_members: true,
        },
    );
    let m = settled(&host).await;
    assert!(m.tailscale_result.unwrap().starts_with("Done."));
    reads_withheld.await.unwrap();
    {
        let m = host.model.lock().unwrap();
        assert_eq!(
            state(&m).as_deref(),
            Some("running"),
            "the reply still shows"
        );
        assert!(
            m.server_info.tailscale_stale,
            "the announced change is unread"
        );
    }
    change(
        &host,
        epoch,
        TailscaleAction::SetMemberAccess {
            allow_tailnet_members: false,
        },
    );
    until(&host, |m| m.notice.is_some()).await;
    assert!(
        host.model
            .lock()
            .unwrap()
            .tailscale_result
            .as_deref()
            .unwrap()
            .contains("has not been read yet")
    );
    send_barrier(&host);
    until(&host, |m| m.notice.is_none()).await;
    release.send(()).unwrap();
    until(&host, |m| {
        !m.server_info.tailscale_stale && state(m).as_deref() == Some("disabled")
    })
    .await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_change_announced_before_the_reads_start_is_read_once_they_do() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (withheld, read_withheld) = tokio::sync::oneshot::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener, "rex.control.v1").await;
        welcome(&mut ws, 37).await;
        let request = next(&mut ws).await;
        assert_eq!(request["method"], "session.bootstrap");
        // Announced before the snapshot's reply, so it is handled before the reads start.
        send(
            &mut ws,
            json!({"type":"event","seq":2,"payload":{"type":"tailscale_status_changed","payload":{}}}),
        )
        .await;
        let mut boot = serde_json::to_value(boot()).unwrap();
        boot["server_status"]["pid"] = json!(7);
        boot["server_status"]["tailscale"] = status("running", false);
        reply(&mut ws, &request, 1, boot).await;
        let version = next(&mut ws).await;
        assert_eq!(version["method"], "server.version");
        let read = next(&mut ws).await;
        assert_eq!(
            read["method"], "server.status",
            "the announced change is read"
        );
        send(
            &mut ws,
            json!({"type":"response","id":version["id"],"payload":{"rex_version":"1"}}),
        )
        .await;
        withheld.send(()).unwrap();
        released.await.unwrap();
        send(
            &mut ws,
            json!({"type":"response","id":read["id"],"payload":{"pid":7,
                "tailscale":status("disabled", false)}}),
        )
        .await;
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
    });
    let host = spawn_identified(endpoint, None);
    read_withheld.await.unwrap();
    until(&host, |m| m.connected && m.server_info.build.settled()).await;
    {
        let m = host.model.lock().unwrap();
        assert_eq!(state(&m).as_deref(), Some("running"));
        assert!(
            m.server_info.tailscale_stale,
            "unread until the status answers"
        );
    }
    release.send(()).unwrap();
    until(&host, |m| {
        !m.server_info.tailscale_stale && state(m).as_deref() == Some("disabled")
    })
    .await;
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn connecting_out_is_sent_from_api_32_keeping_member_access_even_when_tagged() {
    for revision in [31u32, 32, 33, 34, 37, 41] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut ws = accept(&listener, "rex.control.v1").await;
            welcome(&mut ws, revision).await;
            let request = next(&mut ws).await;
            assert_eq!(request["method"], "session.bootstrap");
            let mut boot = serde_json::to_value(boot()).unwrap();
            // As API 32+ reports it while on and never asked: no `outbound`. Tagged, with
            // members allowed, as a tagged device must be.
            boot["server_status"]["tailscale"] =
                json!({"state":"running","allow_tailnet_members":true,"tags":["tag:rex"]});
            reply(&mut ws, &request, 1, boot).await;
            if revision >= 32 {
                let on = next(&mut ws).await;
                assert_eq!(on["method"], "server.tailscale.enable");
                assert_eq!(
                    on["payload"],
                    json!({"allow_tailnet_members": true, "outbound": true}),
                    "API {revision}"
                );
                answer(
                    &mut ws,
                    &on,
                    json!({"state":"running","allow_tailnet_members":true,"tags":["tag:rex"],"outbound":true}),
                )
                .await;
                let off = next(&mut ws).await;
                assert_eq!(
                    off["payload"],
                    json!({"allow_tailnet_members": true, "outbound": false})
                );
                answer(
                    &mut ws,
                    &off,
                    json!({"state":"running","allow_tailnet_members":true,"tags":["tag:rex"],"outbound":false}),
                )
                .await;
            }
            barrier(&mut ws).await;
            assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
        });
        let host = HostConnection::spawn(endpoint, None, None, None, false, None);
        connected(&host).await;
        let epoch = host.model.lock().unwrap().connection_epoch;
        change(
            &host,
            epoch,
            TailscaleAction::SetOutbound { outbound: true },
        );
        let m = settled(&host).await;
        let reported = tailscale::reported(&m.server_info).unwrap();
        if revision < 32 {
            assert!(
                m.notice.as_deref().unwrap().contains("older than API 32"),
                "{:?}",
                m.notice
            );
            assert_eq!(reported.outbound, None);
            host.model.lock().unwrap().notice = None;
        } else {
            assert_eq!(reported.outbound, Some(true), "API {revision}");
            assert!(reported.allow_tailnet_members);
            // Already on: nothing is sent, and it is not a problem.
            host.model.lock().unwrap().notice = None;
            change(
                &host,
                epoch,
                TailscaleAction::SetOutbound { outbound: true },
            );
            let m = settled(&host).await;
            assert!(
                m.tailscale_result
                    .as_deref()
                    .unwrap()
                    .contains("already on")
            );
            assert_eq!(m.notice, None, "satisfied, not refused");
            // A change from another connection epoch is never sent.
            change(
                &host,
                epoch + 1,
                TailscaleAction::SetOutbound { outbound: false },
            );
            until(&host, |m| {
                m.notice
                    .as_deref()
                    .is_some_and(|n| n.contains("connection changed"))
            })
            .await;
            host.model.lock().unwrap().notice = None;
            change(
                &host,
                epoch,
                TailscaleAction::SetOutbound { outbound: false },
            );
            let m = settled(&host).await;
            assert_eq!(
                tailscale::reported(&m.server_info).unwrap().outbound,
                Some(false)
            );
        }
        send_barrier(&host);
        until(&host, |m| m.connected && m.notice.is_none()).await;
        drop(host);
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
    }
}
