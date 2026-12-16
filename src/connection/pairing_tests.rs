use super::*;
use tokio::net::{UnixListener, UnixStream};

#[allow(clippy::result_large_err)]
async fn accept_pairing(listener: &UnixListener) -> WebSocketStream<UnixStream> {
    let (stream, _) = listener.accept().await.unwrap();
    tokio_tungstenite::accept_hdr_async(
        stream,
        |_: &_, mut response: tokio_tungstenite::tungstenite::handshake::server::Response| {
            response
                .headers_mut()
                .insert("Sec-WebSocket-Protocol", "rex.control.v1".parse().unwrap());
            Ok(response)
        },
    )
    .await
    .unwrap()
}
async fn receive(ws: &mut WebSocketStream<UnixStream>) -> Value {
    serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap()
}
async fn answer(ws: &mut WebSocketStream<UnixStream>, value: Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}
async fn ready(ws: &mut WebSocketStream<UnixStream>, pairing: Value) {
    let hello = receive(ws).await;
    assert_eq!(hello["api_revision"], transport::API_REVISION);
    answer(ws, json!({"type":"welcome","protocol":"rex.control.v1","api_revision":30,
        "limits":{"max_message_bytes":65536},"client":{"id":"client:test","reconnect_token":"test-token"}})).await;
    let request = receive(ws).await;
    assert_eq!(request["method"], "session.bootstrap");
    let mut payload = serde_json::to_value(boot()).unwrap();
    payload["server_status"]["pairing"] = pairing;
    answer(
        ws,
        json!({"type":"response","id":request["id"],"seq":1,"payload":payload}),
    )
    .await;
}

#[tokio::test]
async fn pairing_open_is_detached_one_shot_and_link_can_be_zeroed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let initial = json!({"state":"off","devices":[]});
    let opened = json!({"state":"on","open_until":"2099-01-01T00:00:00Z","devices":[]});
    let server = tokio::spawn(async move {
        let mut ws = accept_pairing(&listener).await;
        ready(&mut ws, initial).await;
        let request = receive(&mut ws).await;
        assert_eq!(request["method"], "server.pairing.open");
        assert_eq!(request["payload"], json!({}));
        assert!(request["id"].as_str().unwrap().starts_with("detached:"));
        answer(
            &mut ws,
            json!({"type":"response","id":request["id"],"payload":{
                "pairing":opened.clone(),"link":"rex://pair?a=example.test&n=Studio&t=secret"
            }}),
        )
        .await;
        loop {
            let request = receive(&mut ws).await;
            match request["method"].as_str() {
                Some("server.status") => answer(&mut ws,
                    json!({"type":"response","id":request["id"],"payload":{"pairing":opened.clone()}})).await,
                Some("test.barrier") => {
                    answer(&mut ws, json!({"type":"response","id":request["id"],"payload":{}})).await;
                    break;
                }
                other => panic!("unexpected method: {other:?}"),
            }
        }
    });
    let host = HostConnection::spawn(
        format!("unix://{}", path.display()),
        None,
        None,
        None,
        false,
        None,
    );
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    host.commands
        .send(HostCommand::OpenPairing { epoch })
        .unwrap();
    until(&host, |m| m.pairing_link.is_some()).await;
    let link = host.model.lock().unwrap().pairing_link.clone().unwrap();
    assert_eq!(format!("{link:?}"), "<redacted>");
    assert!(link.with_bytes(|b| b.starts_with(b"rex://pair?")));
    host.commands
        .send(HostCommand::ForgetPairingLink { epoch })
        .unwrap();
    until(&host, |m| m.pairing_link.is_none()).await;
    assert!(link.with_bytes(|b| b.is_empty()));
    host.commands
        .send(HostCommand::OpenPairing { epoch: epoch - 1 })
        .unwrap();
    host.commands
        .send(HostCommand::Request {
            method: "test.barrier".into(),
            payload: json!({}),
        })
        .unwrap();
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn reject_confirm_remove_and_close_use_exact_ids_and_one_shot_methods() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let requested = format!("nodekey:{}", "a".repeat(64));
    let paired = format!("nodekey:{}", "b".repeat(64));
    let status = json!({"state":"on","open_until":"2099-01-01T00:00:00Z",
        "request":{"device_id":requested,"name":"Phone","code":"123456","requested_at":"2026-12-15T00:00:00Z"},
        "devices":[{"id":paired,"name":"Tablet","connected":true}]});
    let server_status = status.clone();
    let (finished_tx, finished_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut ws = accept_pairing(&listener).await;
        ready(&mut ws, server_status.clone()).await;
        let expected = [
            ("server.pairing.reject", requested.clone()),
            ("server.pairing.confirm", requested),
            ("server.pairing.remove", paired),
            ("server.pairing.close", String::new()),
        ];
        let mut at = 0;
        while at < expected.len() {
            let request = receive(&mut ws).await;
            if request["method"] == "server.status" {
                answer(&mut ws, json!({"type":"response","id":request["id"],"payload":{"pairing":server_status.clone()}})).await;
                continue;
            }
            assert_eq!(request["method"], expected[at].0);
            assert!(request["id"].as_str().unwrap().starts_with("detached:"));
            if expected[at].1.is_empty() {
                assert_eq!(request["payload"], json!({}));
            } else {
                assert_eq!(request["payload"], json!({"device_id":expected[at].1}));
            }
            answer(&mut ws, json!({"type":"response","id":request["id"],"payload":{"pairing":server_status.clone()}})).await;
            at += 1;
        }
        let _ = finished_rx.await;
    });
    let host = HostConnection::spawn(
        format!("unix://{}", path.display()),
        None,
        None,
        None,
        false,
        None,
    );
    connected(&host).await;
    let epoch = host.model.lock().unwrap().connection_epoch;
    let request_id = status["request"]["device_id"].as_str().unwrap().to_owned();
    let paired_id = status["devices"][0]["id"].as_str().unwrap().to_owned();
    for (command, result) in [
        (
            HostCommand::RejectPairing {
                epoch,
                device_id: request_id.clone(),
            },
            "Pairing request rejected.",
        ),
        (
            HostCommand::ConfirmPairing {
                epoch,
                device_id: request_id,
            },
            "Device paired.",
        ),
        (
            HostCommand::RemovePairedDevice {
                epoch,
                device_id: paired_id,
            },
            "Paired device removed.",
        ),
        (
            HostCommand::ClosePairing { epoch },
            "Pairing window closed.",
        ),
    ] {
        host.commands.send(command).unwrap();
        until(&host, |m| {
            !m.pairing_in_flight && m.pairing_result.as_deref() == Some(result)
        })
        .await;
        host.model.lock().unwrap().pairing_result = None;
    }
    let _ = finished_tx.send(());
    drop(host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}
