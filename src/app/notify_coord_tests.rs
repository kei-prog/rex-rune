//! Real Workspace decisions with private shared storage and fake desktop and audio.
use super::*;
use crate::app::{
    notify::Command,
    sounds::{Request, Sound},
};
use rex_rune::{
    connection::activity::{DesktopNotice, ProgramState::*},
    notify_coord::Coordinator,
};
use std::time::Duration;

fn pair() -> (tempfile::TempDir, [Workspace; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let windows = std::array::from_fn(|_| {
        let (mut ws, _) = tabbed_workspace("single");
        ws.notify_coord = Coordinator::in_dir(dir.path());
        ws.settings.notifications.play_sounds = true;
        ws.window_focused = false;
        ws.track_activity(0);
        ws
    });
    (dir, windows)
}

fn notice() -> DesktopNotice {
    DesktopNotice {
        session: "s".into(),
        block: "block:a".into(),
        title: "Build".into(),
        body: "Ready".into(),
    }
}

#[test]
fn one_delivery_but_both_windows_latch_done_and_the_bell() {
    let (_dir, [mut a, mut b]) = pair();
    for ws in [&mut a, &mut b] {
        set_activity(ws, "block:a", &[("", record(Working, true))]);
        set_activity(ws, "block:a", &[]);
        ws.ring_bells(0, vec![("s".into(), "block:a".into())]);
        assert!(ws.unseen("single") && ws.bell_on(0, "single"));
        ws.sounds.fake.advance(Duration::from_millis(100));
    }
    assert_eq!(a.notification_outbox.sent.len(), 1);
    assert_eq!(a.sounds.fake.player.lookups, [Sound::Done]);
    assert!(b.notification_outbox.sent.is_empty() && b.sounds.fake.player.lookups.is_empty());
    b.window_focus(true);
    assert!(b.notifier.is_none() && b.notification_outbox.commands.is_empty());
    assert!(!b.unseen("single") && !b.bell_on(0, "single"));
    a.notification_outbox.wake();
    assert_eq!(a.notification_outbox.closed, [1]);
    assert!(a.unseen("single") && a.bell_on(0, "single"));
}

#[test]
fn mixed_preferences_share_an_event_but_never_a_test() {
    let (_dir, [mut a, mut b]) = pair();
    a.settings.notifications.system_notifications = false;
    b.settings.notifications.play_sounds = false;
    for ws in [&mut a, &mut b] {
        set_activity(ws, "block:b", &[("", record(Blocked, true))]);
        ws.sounds.fake.advance(Duration::from_millis(100));
    }
    assert!(a.notification_outbox.sent.is_empty());
    assert_eq!(b.notification_outbox.sent.len(), 1);
    assert_eq!(a.sounds.fake.player.lookups, [Sound::NeedsYou]);
    assert!(b.sounds.fake.player.lookups.is_empty());
    for ws in [&mut a, &mut b] {
        ws.notification_command(Command::Test);
        ws.sound_request(Request::Test);
        assert_eq!(
            ws.notification_outbox.sent.last().unwrap().0.kind,
            crate::app::notify::Kind::Test
        );
        assert_eq!(ws.sounds.fake.player.lookups.last(), Some(&Sound::Done));
    }
}

#[test]
fn a_quiet_viewer_suppresses_an_unknown_tab_and_late_reports() {
    let (_dir, [mut a, mut b]) = pair();
    a.settings.notifications.system_notifications = false;
    a.settings.notifications.play_sounds = false;
    a.window_focus(true);
    b.hosts[0].model.views.clear();
    b.deliver_program_notices(0, vec![notice()]);
    assert!(b.notification_outbox.sent.is_empty());
    a.deliver_program_notices(0, vec![notice(), notice()]);
    set_activity(&mut a, "block:a", &[("", record(Error, true))]);
    a.window_focus(false);
    b.deliver_program_notices(0, vec![notice()]);
    b.hosts[0].model.views = a.hosts[0].model.views.clone();
    set_activity(&mut b, "block:a", &[("", record(Error, true))]);
    b.sounds.fake.advance(Duration::from_millis(100));
    assert!(b.notification_outbox.sent.is_empty() && b.sounds.fake.player.lookups.is_empty());
    b.deliver_program_notices(0, vec![notice()]);
    assert_eq!(b.notification_outbox.sent.len(), 1);
}

#[test]
fn a_disconnected_window_draining_reports_cannot_silence_or_beat_a_connected_peer() {
    for focused in [true, false] {
        let (_dir, [mut a, mut b]) = pair();
        a.window_focus(focused);
        a.hosts[0].model.connected = false;
        for ws in [&mut a, &mut b] {
            set_activity(ws, "block:a", &[("", record(Error, true))]);
            ws.deliver_program_notices(0, vec![notice()]);
            ws.sounds.fake.advance(Duration::from_millis(100));
        }
        assert!(a.notification_outbox.sent.is_empty());
        assert!(a.sounds.fake.player.lookups.is_empty());
        assert_eq!(b.notification_outbox.sent.len(), 2);
        assert_eq!(b.sounds.fake.player.lookups, [Sound::Error]);
    }
}

#[test]
fn a_disabled_window_observes_the_first_occurrence_before_seeing_the_second() {
    let (_dir, [mut a, mut b]) = pair();
    a.settings.notifications.system_notifications = false;
    a.settings.notifications.play_sounds = false;
    for ws in [&mut a, &mut b] {
        ws.deliver_program_notices(0, vec![notice()]);
        set_activity(ws, "block:a", &[("", record(Error, true))]);
        set_activity(ws, "block:a", &[("", record(Working, true))]);
    }
    assert_eq!(b.notification_outbox.sent.len(), 2);
    a.window_focus(true);
    a.deliver_program_notices(0, vec![notice()]);
    set_activity(&mut a, "block:a", &[("", record(Error, true))]);
    a.window_focus(false);
    b.deliver_program_notices(0, vec![notice()]);
    set_activity(&mut b, "block:a", &[("", record(Error, true))]);
    assert_eq!(b.notification_outbox.sent.len(), 2);
    assert!(a.notification_outbox.sent.is_empty());
}

#[test]
fn only_a_successful_activity_replacement_withdraws_the_other_senders_note() {
    let (_dir, [mut a, mut b]) = pair();
    set_activity(&mut a, "block:a", &[("", record(Blocked, true))]);
    b.notification_outbox.send_failure = Some(crate::app::notify::Service::Rejected);
    set_activity(&mut b, "block:a", &[("", record(Error, true))]);
    a.notification_outbox.wake();
    assert!(a.notification_outbox.closed.is_empty());
    assert_eq!(a.notification_outbox.ledger.remembered(), 1);
    set_activity(&mut b, "block:a", &[("", record(Done, true))]);
    a.notification_outbox.wake();
    assert_eq!(a.notification_outbox.closed, [1]);
}

#[test]
fn both_connected_slots_suppress_even_when_only_one_has_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _rx) = slots_tests::two_hosts(true, (1024., 700.));
    let (mut b, _other) = slots_tests::two_hosts(true, (1024., 700.));
    a.notify_coord = Coordinator::in_dir(dir.path());
    b.notify_coord = Coordinator::in_dir(dir.path());
    b.window_focused = false;
    let mut rt = runtime(a);
    rt.update(|ws, tx| ws.split_workspace(rex_rune::slots::SplitAxis::Horizontal, tx));
    for host in 0..2 {
        let session = format!("s{host}");
        assert!(rt.state.tab_seen(host, &session, "w"));
        b.deliver_program_notices(
            host,
            vec![DesktopNotice {
                session,
                block: "block:shared".into(),
                ..notice()
            }],
        );
    }
    assert!(b.notification_outbox.sent.is_empty());
    rt.update(|ws, _| {
        ws.hosts[0].model.connected = false;
        ws.track_activity(0);
    });
    b.deliver_program_notices(
        0,
        vec![DesktopNotice {
            session: "s0".into(),
            block: "block:shared".into(),
            ..notice()
        }],
    );
    assert_eq!(b.notification_outbox.sent.len(), 1);
}

#[test]
fn muting_in_a_peer_closes_both_program_messages_on_the_sender() {
    let (_dir, [mut a, mut b]) = pair();
    for ws in [&mut a, &mut b] {
        ws.deliver_program_notices(0, vec![notice(), notice()]);
    }
    assert_eq!(a.notification_outbox.sent.len(), 2);
    assert!(b.notification_outbox.sent.is_empty());
    b.set_tab_muted(
        &crate::app::tabs::TabTarget {
            host: 0,
            session: "s".into(),
            window: "single".into(),
            name: "server".into(),
        },
        true,
    );
    a.notification_outbox.wake();
    assert_eq!(a.notification_outbox.closed, [1, 2]);
}
