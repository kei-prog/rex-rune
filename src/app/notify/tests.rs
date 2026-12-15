use super::{worker::*, *};
use rex_rune::connection::activity::ProgramState::*;

fn note(window: &str, kind: Kind) -> Note {
    Note {
        note_gen: None,
        summary: window.into(),
        body: String::new(),
        kind,
        target: Some(NoteTarget {
            host: HostId(1),
            session: "session".into(),
            window: Some(window.into()),
        }),
    }
}

#[test]
fn a_peer_sees_the_tab_during_send_and_a_late_wake_spares_a_reused_id() {
    use rex_rune::notify_coord::{Coordinator, SeenSnapshot, Server};
    let dir = tempfile::tempdir().unwrap();
    let sender = Coordinator::in_dir(dir.path());
    let viewer = Coordinator::in_dir(dir.path());
    let server = Server::new(&Default::default(), "host");
    let mut seen = SeenSnapshot::default();
    seen.add(&server, "session", "one", std::iter::empty());
    let send = |out: &mut Outbox, state| {
        let mut n = note("one", Kind::Activity(state));
        n.note_gen = sender
            .claim_activity(server.activity("session", "one", state), true, false)
            .note_gen;
        assert!(n.note_gen.is_some());
        out.execute(Command::Send(n));
    };
    let mut out = Outbox::default();
    out.ledger.coord = sender.clone();
    let peer = viewer.clone();
    let front = seen.clone();
    out.during_send = Some(Box::new(move || {
        peer.publish(&front);
        peer.publish(&SeenSnapshot::default());
    }));
    send(&mut out, Blocked);
    assert_eq!(out.closed, [1]);
    send(&mut out, Error);
    viewer.dismiss(&seen);
    send(&mut out, Done);
    assert_eq!(out.sent.last().unwrap().1, 2);
    out.wake();
    assert_eq!(out.closed, [1]);
    assert_eq!(out.ledger.remembered(), 1);
}

#[test]
fn a_refused_close_is_not_trouble_but_an_unanswered_one_is() {
    let n = note("one", Kind::Activity(Blocked));
    // The daemon no longer has the notification: closed is what was wanted.
    let mut out = Outbox::default();
    out.execute(Command::Send(n.clone()));
    out.close_failure = Some(Service::Rejected);
    out.execute(Command::Seen(n.target.clone().unwrap()));
    assert_eq!(out.ledger.health.service, Service::Available);
    // No answer is trouble, and the close is still not tried again.
    let silent = Service::Unreachable("Service did not respond".into());
    out.execute(Command::Send(n.clone()));
    out.close_failure = Some(silent.clone());
    out.execute(Command::Seen(n.target.clone().unwrap()));
    assert_eq!(out.ledger.health.service, silent);
    out.execute(Command::Seen(n.target.clone().unwrap()));
    assert_eq!(out.closed.len(), 2, "one attempt per notification");
    // A daemon that does not answer is asked once, not once per remaining notification.
    for _ in 0..3 {
        out.execute(Command::Send(note("one", Kind::Program)));
    }
    out.close_failure = Some(silent);
    out.execute(Command::Seen(n.target.clone().unwrap()));
    assert_eq!(out.closed.len(), 3);
    out.execute(Command::Seen(n.target.unwrap()));
    assert_eq!(out.closed.len(), 3, "and the rest are not tried later");
}

#[tokio::test(start_paused = true)]
async fn a_busy_record_after_a_wake_is_retried_without_another_datagram() {
    use rex_rune::notify_coord::{Coordinator, SeenSnapshot, Server};
    let dir = tempfile::tempdir().unwrap();
    let sender = Coordinator::in_dir(dir.path());
    let viewer = Coordinator::in_dir(dir.path());
    let server = Server::new(&Default::default(), "host");
    let mut n = note("one", Kind::Activity(Blocked));
    n.note_gen = sender
        .claim_activity(server.activity("session", "one", Blocked), true, false)
        .note_gen;
    let mut out = Outbox::default();
    out.ledger.coord = sender;
    out.execute(Command::Send(n));
    let mut front = SeenSnapshot::default();
    front.add(&server, "session", "one", std::iter::empty());
    viewer.publish(&front);
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .open(dir.path().join("notifications-v1/state.lock"))
        .unwrap();
    lock.lock().unwrap();
    out.wake();
    assert!(out.closed.is_empty());
    drop(lock);
    let now = tokio::time::Instant::now();
    wait_for_dismissal(None, out.ledger.retry_at).await;
    assert_eq!(now.elapsed(), std::time::Duration::from_millis(250));
    out.wake();
    assert_eq!(out.closed, [1]);
    assert!(out.ledger.retry_at.is_none());
}

#[test]
fn a_click_leads_once_and_a_replacement_with_its_id_is_a_new_notification() {
    let mut out = Outbox::default();
    let n = note("one", Kind::Activity(Blocked));
    out.execute(Command::Send(n.clone()));
    assert_eq!(out.ledger.click(1), n.target);
    assert_eq!(
        out.ledger.click(1),
        None,
        "a repeated action does not navigate again"
    );
    assert_eq!(out.ledger.click(99), None, "not ours");
    // The close after the click never reached the daemon; the next note reuses the id.
    out.execute(Command::Send(n.clone()));
    assert_eq!(out.sent[1], (n.clone(), 1, 1));
    assert_eq!(
        out.ledger.click(1),
        n.target,
        "the new notification can be clicked"
    );
    out.ledger.closed(1);
    assert_eq!(out.ledger.click(1), None);
}

#[test]
fn only_the_newest_notifications_are_remembered() {
    let mut out = Outbox::default();
    let total = REMEMBERED + 6;
    for i in 0..total {
        out.execute(Command::Send(note(&format!("tab-{i}"), Kind::Program)));
    }
    assert_eq!(out.ledger.remembered(), REMEMBERED);
    // The oldest are forgotten, not closed: seeing their tab asks the daemon nothing.
    assert_eq!(out.ledger.target(1), None);
    out.execute(Command::Seen(note("tab-0", Kind::Program).target.unwrap()));
    assert!(out.closed.is_empty());
    let newest = note(&format!("tab-{}", total - 1), Kind::Program);
    out.execute(Command::Seen(newest.target.unwrap()));
    assert_eq!(out.closed, [total as u32]);
    assert_eq!(out.ledger.remembered(), REMEMBERED - 1);
}

#[test]
fn repeats_replace_but_hosts_sessions_and_tabs_are_isolated() {
    let mut out = Outbox::default();
    let first = note("one", Kind::Activity(Blocked));
    out.execute(Command::Send(first.clone()));
    out.execute(Command::Send(first.clone()));
    assert_eq!(out.sent[1].1, out.sent[0].2);
    let mut other_host = first.clone();
    other_host.target.as_mut().unwrap().host = HostId(2);
    let mut other_session = first.clone();
    other_session.target.as_mut().unwrap().session = "other".into();
    for n in [
        note("two", Kind::Activity(Blocked)),
        other_host,
        other_session,
    ] {
        out.execute(Command::Send(n));
        assert_eq!(out.sent.last().unwrap().1, 0);
    }
    out.execute(Command::Seen(first.target.unwrap()));
    assert_eq!(out.closed, [out.sent[0].2]);
    for (_, _, id) in &out.sent[2..] {
        assert!(out.ledger.target(*id).is_some());
    }
}

#[test]
fn program_messages_are_unreplaced_but_close_with_their_tab() {
    let mut out = Outbox::default();
    let n = note("one", Kind::Activity(Blocked));
    out.execute(Command::Send(n.clone()));
    for _ in 0..2 {
        out.execute(Command::Send(note("one", Kind::Program)));
    }
    out.execute(Command::Send(n.clone()));
    assert_eq!(
        out.sent
            .iter()
            .map(|(_, replaces, _)| *replaces)
            .collect::<Vec<_>>(),
        [0, 0, 0, 1]
    );
    out.execute(Command::Seen(n.target.clone().unwrap()));
    out.closed.sort_unstable();
    assert_eq!(out.closed, [1, 2, 3]);
    out.execute(Command::Seen(n.target.unwrap()));
    assert_eq!(out.closed, [1, 2, 3], "no double close");
}

#[test]
fn failed_notify_drops_once_and_a_later_note_succeeds() {
    let mut out = Outbox {
        send_failure: Some(Service::Rejected),
        ..Default::default()
    };
    out.execute(Command::Send(note("failed", Kind::Activity(Blocked))));
    assert_eq!(out.ledger.health.service, Service::Rejected);
    out.execute(Command::Send(note("later", Kind::Activity(Blocked))));
    assert_eq!(
        out.attempts
            .iter()
            .map(|n| n.summary.as_str())
            .collect::<Vec<_>>(),
        ["failed", "later"]
    );
    assert_eq!(out.sent.len(), 1);
    assert_eq!(out.sent[0].0.summary, "later");
    assert_eq!(out.sent[0].1, 0);
    assert_eq!(out.ledger.health.service, Service::Available);
}

#[test]
fn missing_service_and_lost_bus_recover_only_on_a_later_command() {
    for failure in [
        Service::NotFound,
        Service::Unreachable("Session bus disconnected".into()),
    ] {
        let mut out = Outbox {
            failure: Some(failure.clone()),
            ..Default::default()
        };
        assert_eq!(out.ledger.health, Health::default());
        out.execute(Command::Test);
        assert_eq!(out.ledger.health.service, failure);
        assert_eq!(
            out.ledger.health.test,
            TestResult::Failed(failure.reason().into())
        );
        assert!(out.attempts.is_empty());
        out.execute(Command::Check);
        assert_eq!(out.ledger.health.service, Service::Available);
        assert!(out.attempts.is_empty(), "checks never send or replay");
        out.execute(Command::Test);
        assert_eq!(out.ledger.health.test, TestResult::Sent);
        assert_eq!(out.attempts, [Note::test()]);
        assert_eq!(out.ledger.target(out.sent[0].2), None);
    }
}

#[test]
fn dismissed_and_restarted_daemon_ids_are_not_reused_or_closed() {
    let mut out = Outbox::default();
    let n = note("one", Kind::Activity(Blocked));
    out.execute(Command::Send(n.clone()));
    out.ledger.closed(1);
    out.execute(Command::Send(n.clone()));
    assert_eq!(out.sent[1].1, 0);
    out.owner = Some("new-daemon".into());
    out.execute(Command::Seen(n.target.clone().unwrap()));
    assert!(out.closed.is_empty());
    out.execute(Command::Send(n));
    assert_eq!(out.sent[2].1, 0);
}

#[test]
fn failed_replacement_keeps_the_previous_live_id() {
    let mut out = Outbox::default();
    let n = note("one", Kind::Activity(Blocked));
    out.execute(Command::Send(n.clone()));
    out.send_failure = Some(Service::Rejected);
    out.execute(Command::Send(n.clone()));
    out.execute(Command::Seen(n.target.unwrap()));
    assert_eq!(out.closed, [1]);
}
