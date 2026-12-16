use super::*;

const SOCKET: &str = "unix:///run/user/1000/rex/server.sock";

fn link(host: LinkHost, session: &str, window: Option<&str>) -> SessionLink {
    SessionLink {
        host,
        session: session.into(),
        window: window.map(Into::into),
    }
}

#[test]
fn a_session_and_a_tab_link_read_back_as_written() {
    let session = format(SOCKET, "session:0123-abcd", None).unwrap();
    assert_eq!(
        session,
        "rex://session?host=unix:///run/user/1000/rex/server.sock&session=session:0123-abcd"
    );
    assert_eq!(
        parse(&session),
        Ok(link(
            LinkHost::Endpoint(SOCKET.into()),
            "session:0123-abcd",
            None
        ))
    );
    let tab = format("ssh://me@Box.example/run/rex.sock", "s", Some("window:3")).unwrap();
    assert_eq!(
        tab,
        "rex://session?host=ssh://me%40box.example/run/rex.sock&session=s&tab=window:3"
    );
    let parsed = parse(&tab).unwrap();
    assert_eq!(
        parsed,
        link(
            LinkHost::Endpoint("ssh://me@box.example/run/rex.sock".into()),
            "s",
            Some("window:3")
        )
    );
    assert_eq!(parsed.to_url(), tab, "one canonical form");
}

#[test]
fn copied_links_never_carry_a_secret_from_the_saved_endpoint() {
    for (saved, expected) in [
        (
            "https://alice:hunter2@rex.example.com:443/rex/?token=abc#frag",
            "https://rex.example.com/rex",
        ),
        (
            "WSS://bob@Rex.Example.com:8443/",
            "wss://rex.example.com:8443",
        ),
        ("http://:pw@10.0.0.2:80", "http://10.0.0.2"),
        (
            "ssh://carol:secret@box/run/rex.sock",
            "ssh://carol@box/run/rex.sock",
        ),
        ("ssh://:secret@box", "ssh://box"),
    ] {
        assert_eq!(
            sanitize_endpoint(saved).as_deref(),
            Some(expected),
            "{saved}"
        );
        let copied = format(saved, "s", Some("w")).unwrap();
        for secret in [
            "hunter2", "alice", "bob", "token", "abc", "frag", "secret", "pw",
        ] {
            assert!(!copied.contains(secret), "{copied} carries {secret}");
        }
        let parsed = parse(&copied).unwrap();
        assert_eq!(parsed.host, LinkHost::Endpoint(expected.into()));
        // And it opens on the host saved with those secrets.
        assert_eq!(
            resolve(&parsed.host, ["unix:///other", saved], SOCKET),
            Resolution::Found(1)
        );
    }
}

#[test]
fn ssh_endpoints_with_queries_or_fragments_are_not_copied() {
    for saved in [
        "ssh://box?token=secret",
        "SSH://carol@box/run/rex.sock#secret",
        "ssh://carol:secret?pass@box/run/rex.sock",
    ] {
        assert_eq!(format(saved, "s", Some("w")), None);
    }
}

/// A fixed-seed xorshift, so the property runs the same way every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn word(&mut self, alphabet: &[u8], max: usize) -> String {
        let len = 1 + (self.next() as usize) % max;
        (0..len)
            .map(|_| alphabet[(self.next() as usize) % alphabet.len()] as char)
            .collect()
    }
}

/// For any saved web or SSH endpoint with a user name, password, query and fragment, the copied
/// link holds none of them, reads back, and finds that saved host again. The secrets are
/// checked against what was put in, not against the sanitizer's own idea of a secret.
#[test]
fn no_generated_secret_survives_a_copied_link() {
    const SECRET: &[u8] = b"QXZJKqxzjk0123456789";
    const NAME: &[u8] = b"abcdefghimnoprstuvwy";
    let mut rng = Rng(0x5eed_1234_abcd_0420);
    for _ in 0..2000 {
        let user = format!("U{}", rng.word(SECRET, 12));
        let password = format!("P{}", rng.word(SECRET, 16));
        let token = format!("T{}", rng.word(SECRET, 16));
        let fragment = format!("F{}", rng.word(SECRET, 8));
        let host = format!("{}.example", rng.word(NAME, 10));
        let scheme = ["https", "http", "wss", "ws", "ssh"][(rng.next() % 5) as usize];
        let saved = if scheme == "ssh" {
            format!("{scheme}://{user}:{password}@{host}/run/rex.sock")
        } else {
            format!("{scheme}://{user}:{password}@{host}/rex?token={token}#{fragment}")
        };
        let session = format!("session:{}", rng.word(NAME, 20));
        let copied = format(&saved, &session, Some("window:1")).unwrap();
        let mut secrets = vec![&password, &token, &fragment];
        if scheme != "ssh" {
            secrets.push(&user);
        }
        for secret in secrets {
            assert!(!copied.contains(secret.as_str()), "{saved} → {copied}");
        }
        let parsed = parse(&copied).unwrap_or_else(|e| panic!("{copied}: {e}"));
        assert_eq!(parsed.session, session);
        assert_eq!(
            resolve(&parsed.host, [saved.as_str()], SOCKET),
            Resolution::Found(0),
            "{copied}"
        );
    }
}

#[test]
fn local_names_this_computers_own_server() {
    let parsed = parse("rex://session?host=local&session=s").unwrap();
    assert_eq!(parsed.host, LinkHost::Local);
    assert_eq!(
        resolve(&parsed.host, ["ssh://box", SOCKET], SOCKET),
        Resolution::Found(1)
    );
    assert_eq!(
        resolve(&parsed.host, ["ssh://box"], SOCKET),
        Resolution::Unknown,
        "no saved local host: nothing is added"
    );
}

#[test]
fn a_link_finds_exactly_one_saved_host_or_none() {
    let host = LinkHost::Endpoint("ssh://box".into());
    assert_eq!(resolve(&host, ["ssh://box"], SOCKET), Resolution::Found(0));
    assert_eq!(resolve(&host, ["SSH://BOX/"], SOCKET), Resolution::Found(0));
    assert_eq!(resolve(&host, ["ssh://other"], SOCKET), Resolution::Unknown);
    assert_eq!(resolve(&host, [], SOCKET), Resolution::Unknown);
    assert_eq!(
        resolve(&host, ["ssh://box", "ssh://box/"], SOCKET),
        Resolution::Ambiguous
    );
}

#[test]
fn hand_written_links_in_another_case_or_with_a_slash_still_open() {
    for text in [
        "REX://SESSION?host=ssh://box&session=s",
        "rex://session/?host=ssh://box&session=s",
        "rex://session?session=s&host=ssh%3A%2F%2Fbox",
        "rex://session?host=SSH://BOX/&session=s",
    ] {
        assert_eq!(
            parse(text),
            Ok(link(LinkHost::Endpoint("ssh://box".into()), "s", None)),
            "{text}"
        );
    }
}

#[test]
fn malformed_links_are_refused_with_their_reason() {
    let long = format!(
        "rex://session?host=ssh://box&session={}",
        "s".repeat(MAX_LEN)
    );
    for (text, why) in [
        ("", Refusal::NotRex),
        ("https://example.com", Refusal::NotRex),
        ("rex:session?host=local&session=s", Refusal::NotRex),
        ("rex://tab?host=local&session=s", Refusal::UnknownKind),
        ("rex://?host=local&session=s", Refusal::UnknownKind),
        (long.as_str(), Refusal::TooLong),
        (
            "rex://session?host=local&session=s s",
            Refusal::BadCharacter,
        ),
        (
            "rex://session?host=local&session=s\n",
            Refusal::BadCharacter,
        ),
        (
            "rex://session?host=local&session=s\u{7f}",
            Refusal::BadCharacter,
        ),
        ("rex://session?host=local&session=sé", Refusal::BadCharacter),
        ("rex://me@session?host=local&session=s", Refusal::Authority),
        ("rex://session:80?host=local&session=s", Refusal::Authority),
        (
            "rex://session/x?host=local&session=s",
            Refusal::PathOrFragment,
        ),
        (
            "rex://session?host=local&session=s#top",
            Refusal::PathOrFragment,
        ),
        (
            "rex://session#?host=local&session=s",
            Refusal::PathOrFragment,
        ),
        ("rex://session?host=local&session", Refusal::Malformed),
        ("rex://session?host=local&&session=s", Refusal::Malformed),
        ("rex://session?host=local&session=", Refusal::Malformed),
        ("rex://session?host=local&session=%4", Refusal::Malformed),
        ("rex://session?host=local&session=%zz", Refusal::Malformed),
        ("rex://session?host=local&session=%FF", Refusal::Malformed),
        ("rex://session?host=local&session=a+b", Refusal::Malformed),
        ("rex://session?host=local&session=a?b", Refusal::Malformed),
        (
            "rex://session?host=local&session=%0A",
            Refusal::BadCharacter,
        ),
        (
            "rex://session?host=local&session=%1B",
            Refusal::BadCharacter,
        ),
        (
            "rex://session?host=local&session=s&block=b",
            Refusal::UnknownKey,
        ),
        (
            "rex://session?host=local&Host=x&session=s",
            Refusal::UnknownKey,
        ),
        (
            "rex://session?host=local&session=s&session=t",
            Refusal::RepeatedKey,
        ),
        (
            "rex://session?host=local&host=local&session=s",
            Refusal::RepeatedKey,
        ),
        ("rex://session?session=s", Refusal::MissingHost),
        ("rex://session", Refusal::MissingHost),
        ("rex://session?host=local", Refusal::MissingSession),
        (
            "rex://session?host=local&session=a%2Fb",
            Refusal::BadSession,
        ),
        (
            "rex://session?host=local&session=a%20b",
            Refusal::BadSession,
        ),
        (
            "rex://session?host=local&session=s&tab=a%26b",
            Refusal::BadTab,
        ),
    ] {
        assert_eq!(parse(text), Err(why), "{text:?}");
    }
    let long_id = "a".repeat(MAX_ID_LEN + 1);
    assert_eq!(
        parse(&format!("rex://session?host=local&session={long_id}")),
        Err(Refusal::BadSession)
    );
}

#[test]
fn pairing_links_are_refused_without_reading_them() {
    for text in [
        "rex://pair?code=123456&token=s3cr3t",
        "REX://Pair?token=s3cr3t",
        "rex://pair/with spaces and\ncontrols",
        "rex://me@pair:9?token=s3cr3t",
        &format!("rex://pair?token={}", "x".repeat(MAX_LEN * 2)),
    ] {
        assert_eq!(parse(text), Err(Refusal::Pair), "{text:?}");
    }
}

#[test]
fn no_refusal_repeats_the_link() {
    let reasons = [
        Refusal::NotRex,
        Refusal::Pair,
        Refusal::UnknownKind,
        Refusal::TooLong,
        Refusal::BadCharacter,
        Refusal::Authority,
        Refusal::PathOrFragment,
        Refusal::Malformed,
        Refusal::UnknownKey,
        Refusal::RepeatedKey,
        Refusal::MissingHost,
        Refusal::MissingSession,
        Refusal::BadHost,
        Refusal::BadSession,
        Refusal::BadTab,
    ];
    for reason in reasons {
        let words = reason.to_string();
        assert!(!words.contains("rex://") && !words.contains('?'), "{words}");
        assert!(!words.contains('\u{2014}'), "no em dash: {words}");
    }
}

#[test]
fn ids_and_endpoints_that_cannot_be_linked_give_no_link() {
    assert_eq!(format(SOCKET, "", None), None);
    assert_eq!(format(SOCKET, "a b", None), None);
    assert_eq!(format(SOCKET, "s", Some("w/1")), None);
    assert_eq!(format("", "s", None), None);
    assert_eq!(format("unix:///run/\u{1b}x", "s", None), None);
    assert!(valid_id("session:01234567-89ab-cdef-0123-456789abcde1"));
    assert!(valid_id("window:1"));
    assert!(!valid_id("session:1\0"));
}

#[test]
fn an_endpoint_with_spaces_or_unicode_travels_escaped() {
    let saved = "unix:///home/ana/Mes documents/rex é.sock";
    let copied = format(saved, "s", None).unwrap();
    assert!(copied.is_ascii() && !copied.contains(' '), "{copied}");
    assert_eq!(
        parse(&copied).unwrap().host,
        LinkHost::Endpoint(saved.into())
    );
}

#[test]
fn arguments_that_look_like_links() {
    assert!(looks_like_link("rex://session?host=local&session=s"));
    assert!(looks_like_link("REX:anything"));
    assert!(!looks_like_link("rex"));
    assert!(!looks_like_link("--endpoint"));
    assert!(!looks_like_link("/tmp/rex:x"));
}
