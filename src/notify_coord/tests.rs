use super::*;
use ProgramState::*;

fn server() -> Server {
    Server::new(&HostModel::default(), "ssh://secret-user@host")
}

fn activity(state: ProgramState) -> Event {
    server().activity("session", "tab", state)
}

fn message(window: Option<&str>) -> Event {
    server().program(
        &DesktopNotice {
            session: "session".into(),
            block: "block".into(),
            title: "private title".into(),
            body: "private body".into(),
        },
        window,
    )
}

fn front() -> SeenSnapshot {
    let mut seen = SeenSnapshot::default();
    seen.add(&server(), "session", "tab", ["block"].into_iter());
    seen
}

fn peers<const N: usize>() -> (tempfile::TempDir, [Coordinator; N]) {
    let dir = tempfile::tempdir().unwrap();
    let peers = std::array::from_fn(|_| Coordinator::in_dir(dir.path()));
    (dir, peers)
}

#[test]
fn server_identity_follows_the_process_and_falls_back_to_the_canonical_endpoint() {
    use crate::connection::server_info::{Answer, Process};
    let mut model = HostModel::default();
    let key = |model: &HostModel, endpoint| Server::new(model, endpoint).key("s", "w");
    assert_eq!(key(&model, "ssh://Host/"), key(&model, "ssh://host"));
    assert_ne!(key(&model, "ssh://host"), key(&model, "ssh://other"));
    model.server_info.process = Answer::Reported(Process {
        instance_id: Some("first".into()),
        ..Default::default()
    });
    let first = key(&model, "ssh://host");
    assert_eq!(first, key(&model, "unix:///socket"));
    model.server_info.process = Answer::Reported(Process {
        instance_id: Some("second".into()),
        ..Default::default()
    });
    assert_ne!(first, key(&model, "ssh://host"));
    assert_ne!(digest(&["a", "bc"]), digest(&["ab", "c"]));
}

#[test]
fn simultaneous_claims_have_one_winner_per_channel() {
    let (_dir, windows) = peers::<3>();
    let start = std::sync::Barrier::new(3);
    std::thread::scope(|scope| {
        let threads = windows.each_ref().map(|window| {
            scope.spawn(|| {
                start.wait();
                window.claim_activity(activity(Blocked), true, true)
            })
        });
        let results = threads.map(|t| t.join().unwrap());
        assert_eq!(results.iter().filter(|c| c.desktop).count(), 1);
        assert_eq!(results.iter().filter(|c| c.sound).count(), 1);
    });
}

#[test]
fn identical_reports_pair_in_order_even_if_one_window_is_two_reports_ahead() {
    let (dir, windows) = peers::<3>();
    let mut programs = 0;
    let mut done = 0;
    for (i, window) in windows.iter().enumerate() {
        for _ in 0..2 {
            programs += usize::from(
                window
                    .claim_program(message((i != 0).then_some("tab")))
                    .desktop,
            );
        }
        for state in [Done, Working, Done] {
            let won = window.claim_activity(activity(state), true, false);
            done += usize::from(state == Done && won.desktop);
        }
    }
    assert_eq!((programs, done), (2, 2));
    let json = fs::read_to_string(dir.path().join("notifications-v1/state.json")).unwrap();
    for private in ["private title", "private body", "secret-user"] {
        assert!(!json.contains(private));
    }
    let new = Coordinator::in_dir(dir.path());
    assert!(
        new.claim_program(message(None)).desktop,
        "no pre-launch claims"
    );
}

#[test]
fn seen_blocks_cover_unknown_tabs_and_suppression_outlasts_focus() {
    let (_dir, [a, b, c]) = peers();
    a.publish(&front());
    assert!(!b.claim_program(message(None)).desktop);
    let claim = b.claim_activity(activity(Done), true, true);
    assert!(!claim.desktop && !claim.sound);
    a.claim_batch(vec![Request {
        event: activity(Error),
        seen: true,
        desktop: false,
        sound: false,
    }]);
    a.publish(&SeenSnapshot::default());
    assert!(!c.claim_program(message(Some("tab"))).desktop);
    for state in [Done, Error] {
        let late = c.claim_activity(activity(state), true, true);
        assert!(!late.desktop && !late.sound);
    }
    assert!(c.claim_program(message(None)).desktop);
    assert!(c.claim_activity(activity(Error), true, true).sound);
}

#[test]
fn independent_channels_and_a_shared_playback_interval() {
    let (_dir, [a, b]) = peers();
    let sound = a.claim_activity(activity(Blocked), false, true);
    let desktop = b.claim_activity(activity(Blocked), true, false);
    assert!(sound.sound && !sound.desktop && desktop.desktop && !desktop.sound);
    assert!(a.claim_sound_playback(Duration::from_secs(1)));
    assert!(!b.claim_sound_playback(Duration::from_secs(1)));
    assert!(b.claim_sound_playback(Duration::ZERO));
}

#[test]
fn a_dismissal_waits_for_its_sender_and_cannot_take_a_newer_generation() {
    let (_dir, [a, b]) = peers();
    let old = a
        .claim_activity(activity(Blocked), true, false)
        .note_gen
        .unwrap();
    let program = a.claim_program(message(None)).note_gen.unwrap();
    let other = b
        .claim_activity(activity(Error), true, false)
        .note_gen
        .unwrap();
    let new = a
        .claim_activity(activity(Done), true, false)
        .note_gen
        .unwrap();
    assert!(
        a.reconcile(&[program], &[]).unwrap().is_empty(),
        "old still in flight"
    );
    assert!(b.reconcile(&[other], &[]).unwrap().is_empty());
    assert_eq!(a.reconcile(&[old, program, new], &[]).unwrap(), [old]);
    assert_eq!(b.reconcile(&[other], &[]).unwrap(), [other]);
    b.publish(&front());
    b.publish(&SeenSnapshot::default());
    assert_eq!(a.reconcile(&[program, new], &[]).unwrap(), [program, new]);
    assert!(a.reconcile(&[program, new], &[]).unwrap().is_empty());
    a.unregister();
    assert!(!a.publish(&front()));
    assert_eq!(b.update(|s, _, _| s.windows.len()), Some(1));
}

#[test]
fn stale_or_recycled_processes_and_out_of_range_clocks_expire() {
    let (_dir, [a, b]) = peers();
    a.publish(&front());
    b.update(|s, this, _| {
        let p = s
            .windows
            .iter_mut()
            .find(|p| p.owner != this.owner)
            .unwrap();
        p.owner.started += 1;
        p.updated_ms = u64::MAX;
        if process_start_time() == 0 {
            p.owner.pid = u32::MAX;
        }
    })
    .unwrap();
    assert!(b.claim_activity(activity(Blocked), true, false).desktop);
    b.update(|s, this, _| {
        assert_eq!(s.windows.len(), 1);
        for when in [1000, 4001] {
            s.occurrences[0].created_at_ms = when;
            let mut copy =
                serde_json::from_slice::<State>(&serde_json::to_vec(s).unwrap()).unwrap();
            copy.sweep(4000, &this.dir);
            assert!(copy.occurrences.is_empty());
        }
    })
    .unwrap();
}

#[test]
fn a_stopped_lock_holder_and_unwritable_storage_fail_open() {
    let (dir, [a]) = peers();
    let lock = a.0.as_ref().unwrap().lock().unwrap();
    let start = Instant::now();
    let batch = (0..32)
        .map(|i| Request {
            event: if i % 2 == 0 {
                activity(Done)
            } else {
                message(None)
            },
            seen: i == 0,
            desktop: true,
            sound: i % 2 == 0,
        })
        .collect();
    let claims = a.claim_batch(batch);
    assert_eq!(claims.len(), 32);
    assert!(!claims[0].desktop && !claims[0].sound);
    assert!(
        claims[1..]
            .iter()
            .all(|c| c.desktop && c.note_gen.is_none())
    );
    assert!(claims[2].sound);
    assert!(start.elapsed() < Duration::from_secs(1));
    drop(lock);
    let blocked = dir.path().join("file");
    fs::write(&blocked, b"").unwrap();
    let local = Coordinator::in_dir(&blocked);
    assert!(local.claim_program(message(None)).desktop);
}

#[test]
fn bad_records_reset_and_busy_clients_bound_both_lists() {
    let (dir, [a]) = peers();
    let path = dir.path().join("notifications-v1/state.json");
    let mut previous = 0;
    for bad in [
        "not JSON".into(),
        serde_json::to_string(&State {
            version: VERSION + 1,
            next_note_gen: 1000,
            ..Default::default()
        })
        .unwrap(),
    ] {
        fs::write(&path, bad).unwrap();
        let generation = a.claim_program(message(None)).note_gen.unwrap();
        assert!(generation > previous && generation < 1000);
        previous = generation;
    }
    for _ in 0..MAX_OCCURRENCES + 2 {
        assert!(a.claim_program(message(None)).desktop);
    }
    let state: State = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(state.active_notes.len(), MAX_NOTES);
    assert!(state.occurrences.len() <= MAX_OCCURRENCES);
}
