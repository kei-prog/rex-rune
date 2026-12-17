use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn target(host: &str, port: u16) -> TailnetTarget {
    TailnetTarget {
        host: host.into(),
        port,
    }
}

#[test]
fn only_saved_https_endpoints_on_tailnet_names_and_addresses_are_targets() {
    for (endpoint, host, port) in [
        (
            "https://studio.tail1234.ts.net",
            "studio.tail1234.ts.net",
            443,
        ),
        (
            "https://studio.tail1234.ts.net/",
            "studio.tail1234.ts.net",
            443,
        ),
        (
            "wss://studio.tail1234.ts.net",
            "studio.tail1234.ts.net",
            443,
        ),
        (
            "https://Studio.Tail1234.TS.NET",
            "studio.tail1234.ts.net",
            443,
        ),
        (
            "https://my-box.tail-x.ts.net:8443",
            "my-box.tail-x.ts.net",
            8443,
        ),
        (
            "https://xn--bcher-kva.tail1234.ts.net",
            "xn--bcher-kva.tail1234.ts.net",
            443,
        ),
        ("https://100.64.0.1", "100.64.0.1", 443),
        ("https://100.127.255.254:7000", "100.127.255.254", 7000),
        ("https://100.101.102.103", "100.101.102.103", 443),
        ("https://[fd7a:115c:a1e0::1]", "fd7a:115c:a1e0::1", 443),
        (
            "https://[fd7a:115c:a1e0:ab12::42]:444",
            "fd7a:115c:a1e0:ab12::42",
            444,
        ),
    ] {
        assert_eq!(
            TailnetTarget::parse(endpoint),
            Some(target(host, port)),
            "{endpoint}"
        );
    }
    for endpoint in [
        "",
        // Not HTTPS.
        "http://studio.tail1234.ts.net",
        "ws://studio.tail1234.ts.net",
        "unix:///run/user/1000/rex/server.sock",
        "ssh://me@studio.tail1234.ts.net/run/rex.sock",
        "studio.tail1234.ts.net",
        // Not MagicDNS: suffix confusion, too few labels, a trailing dot, bad labels.
        "https://evil-ts.net",
        "https://studio.evil-ts.net",
        "https://studio.tail1234.ts.net.evil.com",
        "https://studio.ts.net.evil",
        "https://tail1234.ts.net",
        "https://ts.net",
        "https://studio",
        "https://studio.tail1234.ts.net.",
        "https://-studio.tail1234.ts.net",
        "https://studio-.tail1234.ts.net",
        "https://stu_dio.tail1234.ts.net",
        "https://example.com",
        // Addresses outside Tailscale's ranges, or its DNS resolvers.
        "https://127.0.0.1",
        "https://localhost",
        "https://169.254.169.254",
        "https://10.0.0.1",
        "https://192.168.1.10",
        "https://172.16.0.1",
        "https://100.63.255.255",
        "https://100.128.0.1",
        "https://100.100.100.100",
        "https://[::1]",
        "https://[fe80::1]",
        "https://[fd7a:115c:a1e0::53]",
        "https://[fd7a:115c:a1e1::1]",
        "https://[::ffff:100.64.0.1]",
        "https://[::ffff:127.0.0.1]",
        // Credentials, query, fragment, a path.
        "https://user@studio.tail1234.ts.net",
        "https://user:pw@studio.tail1234.ts.net",
        "https://studio.tail1234.ts.net?x=1",
        "https://studio.tail1234.ts.net?",
        "https://studio.tail1234.ts.net#f",
        "https://studio.tail1234.ts.net/api",
        "https://studio.tail1234.ts.net:0",
        // What the URL parser would drop or normalize to a bare name.
        "https://@studio.tail1234.ts.net",
        "https://:@studio.tail1234.ts.net",
        "https://studio.tail1234.ts.net/foo/..",
        "https://studio.tail1234.ts.net/.",
        "https://studio.tail1234.ts.net/./",
        "https://studio.tail1234.ts.net//",
        "https://studio.tail1234.ts.net\\",
        "https://studio.tail1234.ts.net\\..",
        // Hidden characters.
        " https://studio.tail1234.ts.net",
        "https://studio.tail1234.ts.net ",
        "https://studio.tail1234.ts.net\n",
        "https://studio\t.tail1234.ts.net",
        "https://stüdio.tail1234.ts.net",
        "https://studio.tail1234.ts.net\u{202e}",
    ] {
        assert_eq!(TailnetTarget::parse(endpoint), None, "{endpoint:?}");
    }
}

#[test]
fn the_route_and_protocol_follow_the_revision() {
    let relay = |api_revision| TailnetRelay {
        socket_path: "/run/rex.sock".into(),
        api_revision,
        epoch: 1,
    };
    assert_eq!(relay(31).protocol(), None);
    assert_eq!(relay(32).protocol(), Some("rex.tailnet.tcp.v1"));
    assert_eq!(relay(33).protocol(), Some("rex.tailnet.tcp.v1"));
    for revision in [34, 37, 41, 46] {
        assert_eq!(relay(revision).protocol(), Some("rex.bytes.v1"));
    }
}

#[test]
fn the_request_has_fixed_headers_and_an_encoded_destination_only() {
    assert_eq!(
        request(&target("studio.tail1234.ts.net", 443), "rex.bytes.v1"),
        "GET /api/tailnet/dial?host=studio.tail1234.ts.net&port=443 HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n"
    );
    let v6 = request(&target("fd7a:115c:a1e0::1", 8443), "rex.tailnet.tcp.v1");
    assert!(
        v6.starts_with(
            "GET /api/tailnet/dial?host=fd7a%3A115c%3Aa1e0%3A%3A1&port=8443 HTTP/1.1\r\n"
        ),
        "{v6}"
    );
    for text in [&v6, &request(&target("100.64.0.1", 1), "rex.bytes.v1")] {
        let lower = text.to_ascii_lowercase();
        for absent in ["cookie", "authorization", "ticket", "token", "tls=", "x-"] {
            assert!(!lower.contains(absent), "{absent} in {text}");
        }
        assert_eq!(
            text.matches("\r\n").count(),
            5,
            "four headers and the blank line"
        );
    }
}

/// Run `upgrade` against a server that reads the request and writes `answer` in `pieces`.
async fn answered(
    answer: &[u8],
    pieces: usize,
) -> (
    Result<PrefixedStream<tokio::io::DuplexStream>, DialError>,
    String,
) {
    let (client, mut server) = tokio::io::duplex(64 * 1024);
    let answer = answer.to_vec();
    let serving = tokio::spawn(async move {
        let mut asked = Vec::new();
        while !asked.ends_with(b"\r\n\r\n") {
            let mut byte = [0u8; 1];
            if server.read(&mut byte).await.unwrap() == 0 {
                break;
            }
            asked.push(byte[0]);
        }
        let size = answer.len().div_ceil(pieces.max(1)).max(1);
        for piece in answer.chunks(size) {
            server.write_all(piece).await.unwrap();
            server.flush().await.unwrap();
            tokio::task::yield_now().await;
        }
        // The answer ends here: the client reads end of stream after it.
        server.shutdown().await.unwrap();
        String::from_utf8(asked).unwrap()
    });
    let result = upgrade(
        client,
        &target("studio.tail1234.ts.net", 443),
        "rex.bytes.v1",
    )
    .await;
    (result, serving.await.unwrap())
}

#[tokio::test]
async fn a_switch_keeps_the_bytes_after_the_head_for_the_tls_handshake() {
    let head = b"HTTP/1.1 101 Switching Protocols\r\nConnection: keep-alive, Upgrade\r\nUPGRADE: Rex.Bytes.V1\r\n\r\n";
    for pieces in [1, 3, head.len() + 6] {
        let mut answer = head.to_vec();
        answer.extend_from_slice(b"\x16\x03\x01tls");
        let (result, asked) = answered(&answer, pieces).await;
        assert!(asked.starts_with("GET /api/tailnet/dial?host=studio.tail1234.ts.net&port=443 "));
        let mut stream = result.unwrap_or_else(|e| panic!("{pieces}: {e}"));
        let mut first = Vec::new();
        stream.read_to_end(&mut first).await.unwrap();
        assert_eq!(first, b"\x16\x03\x01tls", "{pieces} pieces");
    }
}

#[tokio::test]
async fn a_switch_without_the_asked_protocol_or_connection_upgrade_is_refused() {
    for head in [
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: rex.tailnet.tcp.v1\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection: keep-alive\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1\r\nUpgrade: websocket\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1, websocket\r\n\r\n",
        "HTTP/2 101\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "HTTP/1.1 1010 Switching\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\n Connection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection Upgrade\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\u{7}\r\nUpgrade: rex.bytes.v1\r\n\r\n",
        "garbage\r\n\r\n",
    ] {
        let (result, _) = answered(head.as_bytes(), 1).await;
        let error = result.err().unwrap_or_else(|| panic!("accepted {head:?}"));
        assert!(matches!(error, DialError::Failed(_)), "{head:?}: {error:?}");
        assert!(!error.falls_back(), "{head:?}");
    }
}

#[tokio::test]
async fn an_oversized_or_cut_off_answer_never_falls_back() {
    let mut big = b"HTTP/1.1 101 Switching Protocols\r\n".to_vec();
    while big.len() <= MAX_HEAD + 100 {
        big.extend_from_slice(
            b"X-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n",
        );
    }
    big.extend_from_slice(b"Connection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n");
    for answer in [big, b"HTTP/1.1 101 Switching".to_vec(), Vec::new()] {
        let (result, _) = answered(&answer, 4).await;
        let error = result.err().expect("refused");
        assert!(matches!(error, DialError::Failed(_)), "{error:?}");
    }
}

#[tokio::test]
async fn a_switch_must_be_http_1_1() {
    let head =
        "HTTP/1.0 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: rex.bytes.v1\r\n\r\n";
    let (result, _) = answered(head.as_bytes(), 1).await;
    let error = result.err().expect("refused");
    assert!(matches!(error, DialError::Failed(_)), "{error:?}");
}

#[tokio::test]
async fn a_badly_framed_refusal_never_falls_back() {
    let body = r#"{"code":"conflict"}"#;
    let n = body.len();
    for status in ["404 Not Found", "409 Conflict", "400 Bad Request"] {
        let code = &status[..3];
        for answer in [
            // A bare line feed or a control character in the reason phrase.
            format!("HTTP/1.1 {code} Con\nflict\r\nContent-Length: {n}\r\n\r\n{body}"),
            format!("HTTP/1.1 {code} Conflict\nX-Smuggled: 1\r\n\r\n"),
            format!("HTTP/1.1 {code} Con\u{7}flict\r\n\r\n"),
            // Two lengths, equal or not, or one that is not a number.
            format!(
                "HTTP/1.1 {status}\r\nContent-Length: {n}\r\nContent-Length: {n}\r\n\r\n{body}"
            ),
            format!("HTTP/1.1 {status}\r\nContent-Length: {n}\r\nContent-Length: 0\r\n\r\n{body}"),
            format!("HTTP/1.1 {status}\r\nContent-Length: {n}, {n}\r\n\r\n{body}"),
            format!("HTTP/1.1 {status}\r\nContent-Length: +{n}\r\n\r\n{body}"),
            format!("HTTP/1.1 {status}\r\nContent-Length:\r\n\r\n{body}"),
            // Whitespace HTTP does not allow around the length.
            format!("HTTP/1.1 {status}\r\nContent-Length: \u{a0}{n}\r\n\r\n{body}"),
            format!("HTTP/1.1 {status}\r\nContent-Length: {n}\u{3000}\r\n\r\n{body}"),
            // A length beside a transfer coding, in either order.
            format!(
                "HTTP/1.1 {status}\r\nTransfer-Encoding: chunked\r\nContent-Length: {n}\r\n\r\n{body}"
            ),
            format!(
                "HTTP/1.1 {status}\r\nContent-Length: {n}\r\nTransfer-Encoding: identity\r\n\r\n{body}"
            ),
        ] {
            let (result, _) = answered(answer.as_bytes(), 2).await;
            let error = result.err().expect("refused");
            assert!(
                matches!(error, DialError::Failed(_)),
                "{answer:?}: {error:?}"
            );
            assert!(!error.falls_back(), "{answer:?}");
        }
        // The same refusal framed plainly, with HTTP's own spaces and tabs, still falls back.
        let plain = format!("HTTP/1.1 {status}\r\nContent-Length: \t{n} \t\r\n\r\n{body}");
        let (result, _) = answered(plain.as_bytes(), 2).await;
        assert_eq!(
            result.err().map(|e| e.falls_back()),
            Some(code != "400"),
            "{plain:?}"
        );
    }
}

fn refusal(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[tokio::test]
async fn refusals_are_classified_and_never_repeat_the_servers_words() {
    let secret = "studio.tail1234.ts.net:443 SECRET-TOKEN-abc";
    for (status, reason, body, falls_back, words) in [
        (
            409,
            "Conflict",
            r#"{"error":"turn on Tailscale","code":"conflict"}"#.to_owned(),
            true,
            "cannot connect out",
        ),
        (
            404,
            "Not Found",
            "404 page not found\n".to_owned(),
            true,
            "too old",
        ),
        (
            400,
            "Bad Request",
            r#"{"error":"x","code":"not_supported"}"#.to_owned(),
            true,
            "cannot run built-in Tailscale",
        ),
        (
            403,
            "Forbidden",
            format!(r#"{{"error":"{secret}","code":"refused"}}"#),
            false,
            "Settings > Remote Hosts",
        ),
        (
            403,
            "Forbidden",
            r#"{"error":"over TCP"}"#.to_owned(),
            false,
            "status 403",
        ),
        (
            400,
            "Bad Request",
            format!(r#"{{"error":"{secret}","code":"bad_request"}}"#),
            false,
            "not take studio.tail1234.ts.net",
        ),
        (
            400,
            "Bad Request",
            r#"{"error":"ask to upgrade to rex.bytes.v1"}"#.to_owned(),
            false,
            "status 400",
        ),
        (
            502,
            "Bad Gateway",
            format!(r#"{{"error":"{secret}"}}"#),
            false,
            "could not reach studio.tail1234.ts.net:443",
        ),
        (302, "Found", String::new(), false, "redirect"),
        (
            500,
            "Internal Server Error",
            secret.to_owned(),
            false,
            "status 500",
        ),
    ] {
        let (result, _) = answered(&refusal(status, reason, &body), 2).await;
        let error = result.err().expect("refused");
        assert_eq!(error.falls_back(), falls_back, "{status} {body}: {error:?}");
        let text = error.to_string();
        assert!(text.contains(words), "{status}: {text}");
        assert!(!text.contains("SECRET"), "{status}: {text}");
        assert!(!text.chars().any(char::is_control), "{status}: {text}");
    }
    let (result, _) = answered(&refusal(403, "Forbidden", r#"{"code":"refused"}"#), 1).await;
    assert_eq!(
        result.err(),
        Some(DialError::NotInHostList {
            host: "studio.tail1234.ts.net".into(),
            port: 443
        })
    );
    // A code past the body limit, or one that is not a plain word, is not read.
    let long = format!(r#"{{"code":"refused","pad":"{}"}}"#, "a".repeat(MAX_BODY));
    let (result, _) = answered(&refusal(403, "Forbidden", &long), 1).await;
    assert!(matches!(result.err(), Some(DialError::Failed(_))));
    let (result, _) = answered(
        &refusal(400, "Bad Request", r#"{"code":"not_supported\n"}"#),
        1,
    )
    .await;
    assert!(matches!(result.err(), Some(DialError::Failed(_))));
}

#[tokio::test]
async fn a_missing_local_socket_falls_back_without_naming_its_path() {
    let relay = TailnetRelay {
        socket_path: "/nonexistent/rex-tailnet-relay-test/server.sock".into(),
        api_revision: 34,
        epoch: 1,
    };
    let error = dial(&relay, &target("studio.tail1234.ts.net", 443))
        .await
        .err()
        .expect("no socket");
    if crate::platform::local::TAILNET_RELAY {
        assert!(error.falls_back(), "{error:?}");
    }
    assert!(!error.to_string().contains("nonexistent"), "{error}");
    let old = TailnetRelay {
        api_revision: 31,
        ..relay
    };
    assert!(
        dial(&old, &target("studio.tail1234.ts.net", 443))
            .await
            .err()
            .expect("too old")
            .falls_back()
    );
}

#[test]
fn a_prefixed_stream_hands_out_its_prefix_across_small_reads() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (client, mut server) = tokio::io::duplex(64);
        server.write_all(b"-after").await.unwrap();
        drop(server);
        let mut stream = PrefixedStream::new(b"before".to_vec(), client);
        assert_eq!(stream.pending(), b"before");
        let mut two = [0u8; 2];
        stream.read_exact(&mut two).await.unwrap();
        assert_eq!(&two, b"be");
        assert_eq!(stream.pending(), b"fore");
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"fore-after");
    });
}
