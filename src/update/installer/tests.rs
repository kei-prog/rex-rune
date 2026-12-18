use super::*;
use crate::ssh::fake_tool;
use std::net::TcpListener;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// How long the loopback server waits for each request before it gives up on its own.
const SERVE_DEADLINE: Duration = Duration::from_secs(30);
/// How often the loopback server looks for a stop while it waits.
const SERVE_POLL: Duration = Duration::from_millis(10);

/// A loopback HTTP server that answers one request with each body, in order.
///
/// It never blocks forever: [`Server::finish`] stops it at once and says how many bodies
/// went unrequested, and a server that is dropped instead (a test that panicked) stops too.
struct Server {
    base: String,
    expected: usize,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<usize, String>>>,
}

impl Server {
    /// Stop the server, then fail unless every body was requested.
    fn finish(mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::SeqCst);
        let served = self
            .thread
            .take()
            .expect("the server is finished once")
            .join()
            .map_err(|_| "the loopback server panicked".to_owned())??;
        if served == self.expected {
            Ok(())
        } else {
            Err(format!(
                "the loopback server answered {served} of {} requests: the client stopped early",
                self.expected
            ))
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(bodies: Vec<Vec<u8>>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let expected = bodies.len();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let thread = std::thread::spawn(move || -> Result<usize, String> {
        for (served, body) in bodies.into_iter().enumerate() {
            let deadline = Instant::now() + SERVE_DEADLINE;
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        if stopped.load(Ordering::SeqCst) {
                            return Ok(served);
                        }
                        if Instant::now() >= deadline {
                            return Err(format!(
                                "the loopback server waited {SERVE_DEADLINE:?} for request {} of {expected}",
                                served + 1
                            ));
                        }
                        std::thread::sleep(SERVE_POLL);
                    }
                    Err(error) => return Err(format!("accept failed: {error}")),
                }
            };
            // Short reads, so a client that connected and then went quiet cannot hold
            // `finish` or a drop for the whole deadline.
            let answer = (|| -> io::Result<bool> {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(SERVE_POLL))?;
                stream.set_write_timeout(Some(SERVE_DEADLINE))?;
                let deadline = Instant::now() + SERVE_DEADLINE;
                let mut request = [0; 4096];
                loop {
                    match stream.read(&mut request) {
                        Ok(0) => return Err(io::Error::other("empty request")),
                        Ok(_) => break,
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                            ) =>
                        {
                            if stopped.load(Ordering::SeqCst) {
                                return Ok(false);
                            }
                            if Instant::now() >= deadline {
                                return Err(io::Error::new(
                                    io::ErrorKind::TimedOut,
                                    format!("no request within {SERVE_DEADLINE:?}"),
                                ));
                            }
                        }
                        Err(error) => return Err(error),
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )?;
                stream.write_all(&body)?;
                Ok(true)
            })();
            match answer {
                Ok(true) => {}
                Ok(false) => return Ok(served),
                Err(error) => return Err(format!("request {} of {expected}: {error}", served + 1)),
            }
        }
        Ok(expected)
    });
    Server {
        base,
        expected,
        stop,
        thread: Some(thread),
    }
}

/// A fresh fixture folder by its canonical path.
///
/// The updater compares canonical paths (the running executable, the receipt's binary), so
/// a fixture under a `TMPDIR` that runs through a symlink has to be named canonically too.
fn temp_dir() -> (tempfile::TempDir, PathBuf) {
    temp_dir_in(&std::env::temp_dir())
}

fn temp_dir_in(parent: &Path) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir_in(parent).unwrap();
    let root = fs::canonicalize(temp.path()).unwrap();
    (temp, root)
}

#[test]
fn the_loopback_server_stops_promptly_when_requests_never_arrive() {
    let start = Instant::now();
    let error = serve(vec![b"a".to_vec(), b"b".to_vec()])
        .finish()
        .unwrap_err();
    assert!(error.contains("answered 0 of 2"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(5));

    let server = serve(vec![b"a".to_vec(), b"b".to_vec()]);
    let mut response = ureq::get(format!("{}/a", server.base)).call().unwrap();
    assert_eq!(response.body_mut().read_to_vec().unwrap(), b"a");
    let error = server.finish().unwrap_err();
    assert!(error.contains("answered 1 of 2"), "{error}");

    let server = serve(vec![b"a".to_vec()]);
    let mut response = ureq::get(format!("{}/a", server.base)).call().unwrap();
    assert_eq!(response.body_mut().read_to_vec().unwrap(), b"a");
    server.finish().unwrap();

    // A test that panics before finishing drops its server, which must not hang either.
    let start = Instant::now();
    drop(serve(vec![b"a".to_vec()]));
    assert!(start.elapsed() < Duration::from_secs(5));

    // Nor does a client that connected and then sent nothing hold it for the deadline.
    for finish in [true, false] {
        let server = serve(vec![b"a".to_vec()]);
        let idle = std::net::TcpStream::connect(server.base.trim_start_matches("http://")).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let start = Instant::now();
        if finish {
            let error = server.finish().unwrap_err();
            assert!(error.contains("answered 0 of 1"), "{error}");
        } else {
            drop(server);
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        drop(idle);
    }
}

/// When `TMPDIR` runs through a symlink (`~/.cache/agent-ws` to another disk, say), the
/// fixtures still name the canonical folders, and the updater checks pass.
#[test]
fn installer_fixtures_work_under_a_symlinked_temporary_folder() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_outer, outer) = temp_dir();
    let real = outer.join("real");
    fs::create_dir(&real).unwrap();
    let link = outer.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let (_temp, root) = temp_dir_in(&link);
    assert!(root.starts_with(&real), "{}", root.display());
    let layout = layout(&root);
    layout.validate_paths().unwrap();
    layout.validate_receipt("0.7.3").unwrap();
    let before = contents(&layout);
    interrupt(&layout, 5, false);
    assert_eq!(
        recover_install_at(&layout, RECOVERY_WAIT, false).unwrap(),
        Recovery::Restored(layout.binary.clone())
    );
    assert_eq!(contents(&layout), before);

    // The updater itself stays strict: a binary named through the symlink is not the
    // canonical binary its receipt names, and recovery does not treat it as under ~/.local.
    let linked = link.join(root.file_name().unwrap());
    let through_link = InstallLayout {
        local: linked.join(".local"),
        binary: linked.join(".local/bin/rex-rune"),
        data: linked.join(".local/share"),
    };
    assert!(through_link.validate_receipt("0.7.3").is_err());
    fs::create_dir(through_link.transaction()).unwrap();
    assert!(recover_install_at(&through_link, RECOVERY_WAIT, false).is_err());
}

#[test]
fn untrusted_equal_older_and_unsupported_releases_never_download_or_modify_install() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for (version, floor, expected, tamper, unknown, highest) in [
        ("0.7.3", "0.7.0", "0.7.3", false, false, None),
        ("0.7.2", "0.7.0", "0.7.2", false, false, None),
        ("0.9.0", "0.8.0", "0.9.0", false, false, None),
        ("0.8.0", "0.7.0", "0.9.0", false, false, None),
        ("0.8.0", "0.7.0", "0.8.0", false, false, Some("0.9.0")),
        ("0.8.0", "0.7.0", "0.8.0", true, false, None),
        ("0.8.0", "0.7.0", "0.8.0", false, true, None),
    ] {
        let (_temp, temp) = temp_dir();
        let layout = layout(&temp);
        let old = contents(&layout);
        let mut bytes = super::super::tests::sample_manifest_json(version, floor);
        let (id, pair, key) = super::super::tests::test_keypair();
        let sig = super::super::tests::sign_minisig(
            &id,
            &pair,
            &bytes,
            &format!("rex-linux v{version} latest.json"),
            true,
        );
        if tamper {
            bytes.push(b' ');
        }
        let server = serve(vec![bytes, sig.into_bytes()]);
        let base = server.base.clone();
        let config = CheckConfig {
            current_version: "0.7.3".into(),
            manifest_url: format!("{base}/latest.json"),
            signature_url: format!("{base}/latest.json.minisig"),
            public_keys: vec![if unknown { CI_PUBLIC_KEY.into() } else { key }],
            state_path: temp.join("state.json"),
            allow_loopback_http: true,
        };
        UpdateState {
            highest_verified: highest.map(str::to_owned),
            ..UpdateState::default()
        }
        .save(&config.state_path)
        .unwrap();
        assert!(
            install_with(&config, expected, &layout, &mut |_| {}, |_, _, _| panic!(
                "must not download"
            ))
            .is_err()
        );
        // Each refusal comes after the manifest and its signature were fetched and checked.
        server
            .finish()
            .unwrap_or_else(|error| panic!("{version} (floor {floor}): {error}"));
        assert_eq!(contents(&layout), old);
        assert!(!layout.transaction().exists());
    }
}

fn layout(temp: &Path) -> InstallLayout {
    let layout = InstallLayout {
        local: temp.join(".local"),
        binary: temp.join(".local/bin/rex-rune"),
        data: temp.join(".local/share"),
    };
    for path in layout.destinations() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"old").unwrap();
    }
    fs::write(
        layout.receipt(),
        serde_json::to_vec(&InstallReceipt {
            schema: 1,
            path: layout.binary.to_string_lossy().into(),
            version: "0.7.3".into(),
            sha256: hash_file(&layout.binary).unwrap(),
        })
        .unwrap(),
    )
    .unwrap();
    layout
}

fn archive(files: &[(&str, &[u8], tar::EntryType)]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(gzip);
    for (name, bytes, kind) in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        header.set_entry_type(*kind);
        // Real Python tarfile releases use PAX for long paths.
        if name.len() > 100 {
            builder
                .append_pax_extensions([("path", name.as_bytes())])
                .unwrap();
            header.set_path("pax-placeholder").unwrap();
        } else {
            // Raw paths deliberately allow constructing hostile fixture entries.
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        }
        if kind.is_symlink() || kind.is_hard_link() {
            header.set_link_name("../../escape").unwrap();
        }
        header.set_cksum();
        builder.append(&header, *bytes).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

#[test]
fn hostile_tar_paths_links_duplicates_and_sizes_are_rejected() {
    let (_temp, temp) = temp_dir();
    for name in [
        "/pkg/file",
        "pkg/../escape",
        "pkg/./file",
        "other/file",
        "pkg//file",
    ] {
        assert!(safe_path(name.as_bytes(), "pkg").is_err(), "{name}");
        let file = temp.join("bad.tar.gz");
        fs::write(&file, archive(&[(name, b"bad", tar::EntryType::Regular)])).unwrap();
        let (_out, out) = temp_dir();
        assert!(extract(&file, &out, "pkg").is_err(), "{name}");
    }
    for kind in [
        tar::EntryType::Symlink,
        tar::EntryType::Link,
        tar::EntryType::Fifo,
        tar::EntryType::Char,
    ] {
        let file = temp.join("bad.tar.gz");
        fs::write(&file, archive(&[("pkg/link", b"", kind)])).unwrap();
        let (_out, out) = temp_dir();
        assert!(extract(&file, &out, "pkg").is_err());
    }
    let file = temp.join("duplicate.tar.gz");
    fs::write(
        &file,
        archive(&[
            ("pkg/file", b"a", tar::EntryType::Regular),
            ("pkg/file", b"b", tar::EntryType::Regular),
        ]),
    )
    .unwrap();
    let (_out, out) = temp_dir();
    assert!(extract(&file, &out, "pkg").is_err());

    // A huge declared size must fail before allocating/writing its payload.
    let mut header = tar::Header::new_gnu();
    header.set_path("pkg/bomb").unwrap();
    header.set_size(MAX_UNPACKED + 1);
    header.set_mode(0o644);
    header.set_cksum();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(header.as_bytes()).unwrap();
    fs::write(&file, gzip.finish().unwrap()).unwrap();
    let error = extract(&file, &out, "pkg").unwrap_err();
    assert!(error.to_string().contains("exceeds 1 GiB"), "{error:#}");
    assert!(!out.join("pkg/bomb").exists());

    let names: Vec<_> = (0..20_001).map(|i| format!("pkg/{i}")).collect();
    let files: Vec<_> = names
        .iter()
        .map(|n| (n.as_str(), &b""[..], tar::EntryType::Regular))
        .collect();
    fs::write(&file, archive(&files)).unwrap();
    let (_out, out) = temp_dir();
    let error = extract(&file, &out, "pkg").unwrap_err();
    assert!(
        error.to_string().contains("too many tar entries"),
        "{error:#}"
    );
    assert!(!out.join("pkg/20000").exists());
}

#[test]
fn download_is_exactly_bounded_and_hash_verified() {
    for error in [
        anyhow::Error::from(ureq::Error::Timeout(ureq::Timeout::Global)),
        anyhow::Error::from(io::Error::new(io::ErrorKind::TimedOut, "receive stalled")),
        anyhow::Error::from(io::Error::other(ureq::Error::Timeout(
            ureq::Timeout::Global,
        ))),
    ] {
        assert!(download_error(error).to_string().contains("timed out"));
    }
    let (_temp, temp) = temp_dir();
    let file = temp.join("tarball");
    for (bytes, limit) in [
        (&b"abc"[..], 2),
        (&b"a"[..], 2),
        (&b""[..], 0),
        (&b""[..], MAX_ARCHIVE + 1),
    ] {
        assert!(copy_download(bytes, &file, limit, &mut |_| {}).is_err());
    }
    copy_download(&b"abc"[..], &file, 3, &mut |_| {}).unwrap();
    let mut artifact = TarballArtifact {
        url: "https://example.com/a".into(),
        size: 3,
        sha256: hex_sha256(b"abc"),
    };
    verify_archive(&file, &artifact).unwrap();
    artifact.sha256 = hex_sha256(b"bad");
    assert!(verify_archive(&file, &artifact).is_err());
    artifact.size = 4;
    assert!(verify_archive(&file, &artifact).is_err());
    assert!(
        download(
            &TarballArtifact {
                url: "http://127.0.0.1/a".into(),
                ..artifact
            },
            &file,
            &mut |_| {}
        )
        .is_err()
    );
}

fn stage(layout: &InstallLayout) -> tempfile::TempDir {
    let stage = tempfile::tempdir_in(layout.binary.parent().unwrap()).unwrap();
    for i in 0..layout.destinations().len() {
        fs::write(stage.path().join(format!("new-{i}")), b"new").unwrap();
    }
    stage
}

fn interrupt(layout: &InstallLayout, replaced: usize, running_test_binary: bool) {
    let stage = stage(layout);
    if running_test_binary {
        let binary = stage.path().join("new-4");
        fs::remove_file(&binary).unwrap();
        fs::copy(std::env::current_exe().unwrap(), binary).unwrap();
    }
    let destinations = layout.destinations();
    let existed: Vec<_> = destinations.iter().map(|p| p.exists()).collect();
    for (i, dest) in destinations.iter().enumerate() {
        if existed[i] {
            fs::hard_link(dest, stage.path().join(format!("old-{i}"))).unwrap();
        }
    }
    let journal = Journal {
        binary: layout.binary.clone(),
        data: layout.data.clone(),
        existed,
        new_inodes: (0..destinations.len())
            .map(|i| identity(&stage.path().join(format!("new-{i}"))).unwrap())
            .collect(),
    };
    fs::write(
        stage.path().join("journal.json"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    fs::rename(stage.path(), layout.transaction()).unwrap();
    for (i, dest) in destinations.iter().enumerate().take(replaced) {
        fs::rename(layout.transaction().join(format!("new-{i}")), dest).unwrap();
    }
}

/// The updater copies and renames standalone binaries. Only the install
/// child opens the executable for writing, so sibling tests cannot inherit it.
fn write_standalone_tool(path: &Path, body: &str) {
    let script = fake_tool::write_body(path, body);
    assert!(
        Command::new("install")
            .arg("-m755")
            .arg(script)
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn manual_install_repair_supersedes_interrupted_update() {
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    interrupt(&layout, 5, false);
    let repair = temp.join("repair-binary");
    write_standalone_tool(&repair, "#!/bin/sh\necho 'rex-rune 99.0.0'\n");
    assert!(
        Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/scripts/install-desktop.sh"
            ))
            .args(["--copy", "--receipt-version", "99.0.0"])
            .arg(&repair)
            .env("HOME", &temp)
            .env("XDG_BIN_HOME", layout.binary.parent().unwrap())
            .env("XDG_DATA_HOME", &layout.data)
            .env("REX_INSTALL_QUIET_SUMMARY", "1")
            .status()
            .unwrap()
            .success()
    );
    let repaired = contents(&layout);
    assert_eq!(recover(&layout).unwrap(), Recovery::Superseded);
    assert_eq!(contents(&layout), repaired);
    layout.validate_receipt("99.0.0").unwrap();
    assert!(!layout.transaction().exists());
}

#[test]
fn later_file_at_previously_absent_destination_supersedes_whole_transaction() {
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let dest = &layout.destinations()[0];
    fs::remove_file(dest).unwrap();
    interrupt(&layout, 5, false);
    let later = temp.join("later");
    fs::write(&later, b"belongs to later installer").unwrap();
    fs::rename(later, dest).unwrap();
    let before = contents(&layout);
    assert_eq!(recover(&layout).unwrap(), Recovery::Superseded);
    assert_eq!(contents(&layout), before);
    assert!(!layout.transaction().exists());
}

#[test]
fn partial_rollback_failure_retains_journal_and_retries_remaining_files() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let before = contents(&layout);
    let error = commit(&layout, stage(&layout), |i| {
        if i == 5 {
            fs::create_dir(layout.transaction().join("restore-4"))?;
            bail!("injected commit failure");
        }
        Ok(())
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("rollback needs recovery"));
    assert!(layout.transaction().join("journal.json").exists());
    assert_eq!(&contents(&layout)[..4], &before[..4]);
    assert_eq!(fs::read(&layout.binary).unwrap(), b"new");
    fs::remove_dir(layout.transaction().join("restore-4")).unwrap();
    assert_eq!(
        recover(&layout).unwrap(),
        Recovery::Restored(layout.binary.clone())
    );
    assert_eq!(contents(&layout), before);
    assert!(!layout.transaction().exists());
}

#[test]
fn ordinary_launch_skips_busy_lock_and_root_housekeeping_without_notice() {
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let stage = layout.binary.parent().unwrap().join(".rex-update-stale");
    fs::create_dir(&stage).unwrap();
    let lock = layout.lock().unwrap();
    let start = Instant::now();
    assert_eq!(
        recover_install_at(&layout, RECOVERY_WAIT, false).unwrap(),
        Recovery::Unchanged
    );
    assert!(start.elapsed() < Duration::from_millis(500));
    assert!(stage.exists());
    drop(lock);
    // Inject effective-root status without requiring privileged tests or changing uid.
    assert_eq!(
        recover_install_at(&layout, RECOVERY_WAIT, true).unwrap(),
        Recovery::Unchanged
    );
    assert!(stage.exists());
    fs::create_dir(layout.transaction()).unwrap();
    assert!(recover_install_at(&layout, RECOVERY_WAIT, true).is_err());
}

#[test]
fn rollback_cleanup_failure_preserves_restored_binary_result() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let before = contents(&layout);
    interrupt(&layout, 5, false);
    let result = recover_with_cleanup(&layout, |_| bail!("injected cleanup failure"));
    assert_eq!(result.unwrap(), Recovery::Restored(layout.binary.clone()));
    assert_eq!(contents(&layout), before);
    assert!(layout.transaction().join("committed").exists());
    assert_eq!(recover(&layout).unwrap(), Recovery::Unchanged);
    assert!(!layout.transaction().exists());
}

#[test]
fn sweep_failure_does_not_prevent_rollback_or_reexec() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let before = contents(&layout);
    interrupt(&layout, 5, false);
    let stage = layout
        .binary
        .parent()
        .unwrap()
        .join(".rex-update-unreadable");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("partial"), b"partial").unwrap();
    fs::set_permissions(&stage, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(sweep_staging(&layout).is_err());
    let result = recover_install_at(&layout, RECOVERY_WAIT, false);
    fs::set_permissions(&stage, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(result.unwrap(), Recovery::Restored(layout.binary.clone()));
    assert_eq!(contents(&layout), before);
}

#[test]
fn reused_inode_with_different_size_or_nanosecond_mtime_supersedes_transaction() {
    for size_changed in [false, true] {
        let (_temp, temp) = temp_dir();
        let layout = layout(&temp);
        interrupt(&layout, 5, false);
        let recorded = identity(&layout.binary).unwrap();
        // Deterministically simulate reuse: retain dev/ino while changing either
        // size or only mtime's nanoseconds (not its seconds or file length).
        fs::write(
            &layout.binary,
            if size_changed {
                b"repair".as_slice()
            } else {
                b"NEW"
            },
        )
        .unwrap();
        let nanos = if size_changed {
            recorded.mtime_nsec
        } else {
            (recorded.mtime_nsec + 1) % 1_000_000_000
        };
        File::open(&layout.binary)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::new(recorded.mtime as u64, nanos as u32))
            .unwrap();
        let foreign = identity(&layout.binary).unwrap();
        assert_eq!((foreign.dev, foreign.ino), (recorded.dev, recorded.ino));
        assert_ne!(foreign, recorded);
        let before = contents(&layout);
        assert_eq!(recover(&layout).unwrap(), Recovery::Superseded);
        assert_eq!(contents(&layout), before);
        assert!(!layout.transaction().exists());
    }
}

#[test]
fn recovery_waits_for_lock_times_out_and_sweeps_only_retired_stages() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let before = contents(&layout);
    interrupt(&layout, 5, false);
    let parent = layout.binary.parent().unwrap();
    let stage = parent.join(".rex-update-stale");
    let cleanup = parent.join(".rex-update-cleanup-stale");
    fs::create_dir(&stage).unwrap();
    fs::create_dir(&cleanup).unwrap();
    fs::write(stage.join("archive"), b"partial").unwrap();
    let lock = layout.lock().unwrap();
    let error = recover_install_at(&layout, Duration::from_millis(40), false).unwrap_err();
    assert!(format!("{error:#}").contains("timed out"));
    assert!(stage.exists());
    assert!(layout.transaction().exists());
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        drop(lock);
    });
    assert_eq!(
        recover_install_at(&layout, Duration::from_secs(2), false).unwrap(),
        Recovery::Restored(layout.binary.clone())
    );
    release.join().unwrap();
    assert_eq!(contents(&layout), before);
    assert!(!stage.exists() && !cleanup.exists());
    // Also sweep if a crash left a stage but never wrote a journal.
    fs::create_dir(&stage).unwrap();
    assert_eq!(
        recover_install_at(&layout, RECOVERY_WAIT, false).unwrap(),
        Recovery::Unchanged
    );
    assert!(!stage.exists());
}

#[test]
fn recover_current_install_uses_actual_executable_and_journal_paths() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let before = contents(&layout);
    interrupt(&layout, 5, true);
    let output = Command::new(&layout.binary)
        .args([
            "--ignored",
            "--exact",
            "update::installer::tests::recovery_subprocess",
            "--nocapture",
        ])
        .env("HOME", &temp)
        .env("XDG_DATA_HOME", temp.join("changed-data"))
        .env("REX_RECOVERY_TEST", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("restored running binary"));
    assert_eq!(contents(&layout), before);
}

#[test]
#[ignore = "invoked only in an isolated HOME by recover_current_install test"]
fn recovery_subprocess() {
    if std::env::var_os("REX_RECOVERY_TEST").is_none() {
        return;
    }
    let binary = std::env::current_exe().unwrap();
    assert_eq!(
        recover_current_install().unwrap(),
        Recovery::Restored(binary)
    );
    println!("restored running binary");
}

#[test]
fn binary_version_has_deadline_and_glibc_is_checked_before_install() {
    let (_temp, temp) = temp_dir();
    let binary = temp.join("hang");
    fake_tool::write(&binary, "#!/bin/sh\nwhile :; do :; done\n");
    let start = Instant::now();
    let error = binary_version(&binary, Duration::from_millis(60)).unwrap_err();
    assert!(error.to_string().contains("timed out"));
    assert!(start.elapsed() < Duration::from_secs(2));
    if crate::platform::process::glibc_version().is_none() {
        // musl (Alpine): nothing a glibc archive needs is here, whatever it asks for.
        let error = check_glibc("2.0").unwrap_err().to_string();
        assert!(error.contains("package manager"), "{error}");
        return;
    }
    assert!(check_glibc("2.0").is_ok());
    assert!(
        check_glibc("999.0")
            .unwrap_err()
            .to_string()
            .contains("requires glibc 999.0")
    );
}

fn contents(layout: &InstallLayout) -> Vec<Option<Vec<u8>>> {
    layout
        .destinations()
        .iter()
        .map(|p| fs::read(p).ok())
        .collect()
}

#[test]
fn every_replacement_failure_rolls_back_all_files_including_receipt() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for fail_at in 0..6 {
        let (_temp, temp) = temp_dir();
        let layout = layout(&temp);
        // A missing icon must remain missing after rollback, not become an orphan.
        fs::remove_file(&layout.destinations()[1]).unwrap();
        let old = contents(&layout);
        let result = commit(&layout, stage(&layout), |i| {
            ensure!(i != fail_at, "injected rename failure");
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(contents(&layout), old, "failure at {fail_at}");
        assert!(!layout.transaction().exists());
    }
}

#[test]
fn interrupted_transaction_is_recoverable_and_completed_one_is_kept() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let old = contents(&layout);
    let stage = stage(&layout);
    let destinations = layout.destinations();
    for (i, dest) in destinations.iter().enumerate() {
        fs::hard_link(dest, stage.path().join(format!("old-{i}"))).unwrap();
    }
    fs::write(
        stage.path().join("journal.json"),
        serde_json::to_vec(&Journal {
            binary: layout.binary.clone(),
            data: layout.data.clone(),
            existed: vec![true; 6],
            new_inodes: (0..6)
                .map(|i| identity(&stage.path().join(format!("new-{i}"))).unwrap())
                .collect(),
        })
        .unwrap(),
    )
    .unwrap();
    fs::rename(stage.path(), layout.transaction()).unwrap();
    for (i, dest) in destinations.iter().enumerate().take(5) {
        fs::rename(layout.transaction().join(format!("new-{i}")), dest).unwrap();
    }
    // Next launch may have a different XDG_DATA_HOME. Restore the recorded
    // destinations, not whatever the new launch's environment happens to name.
    let changed_environment = InstallLayout {
        data: temp.join("other-data"),
        ..layout.clone()
    };
    recover(&changed_environment).unwrap();
    assert!(!changed_environment.data.exists());
    assert_eq!(contents(&layout), old);
    recover(&layout).unwrap();
    commit(&layout, self::stage(&layout), |_| Ok(())).unwrap();
    assert!(
        contents(&layout)
            .iter()
            .all(|v| v.as_deref() == Some(b"new"))
    );
    // Cleanup after commit never tries to roll back, even if backups are gone.
    fs::create_dir(layout.transaction()).unwrap();
    fs::write(layout.transaction().join("committed"), b"").unwrap();
    recover(&layout).unwrap();
    assert!(
        contents(&layout)
            .iter()
            .all(|v| v.as_deref() == Some(b"new"))
    );
}

#[test]
fn only_a_newer_verified_install_at_the_running_path_offers_restart() {
    let (_tmp, root) = temp_dir();
    let layout = layout(&root);
    let deleted = layout.binary.with_file_name("rex-rune (deleted)");
    let status = |exe: &Path, version| status_at(&layout, Some(exe), version);
    let unmanaged = InstallStatus::Channel(InstallChannel::Unmanaged);
    assert_eq!(
        status(&layout.binary, "0.7.3"),
        InstallStatus::Channel(InstallChannel::Tarball)
    );
    for exe in [&layout.binary, &deleted] {
        assert_eq!(
            status(exe, "0.7.2"),
            InstallStatus::Restart(Installed {
                binary: layout.binary.clone(),
                version: "0.7.3".into()
            })
        );
        assert_eq!(status(exe, "0.7.10"), unmanaged);
    }
    assert_eq!(status(&deleted, "0.7.3"), unmanaged);
    assert_eq!(
        status(&root.join("other/rex-rune (deleted)"), "0.7.2"),
        unmanaged
    );
    fs::write(&layout.binary, b"custom replacement").unwrap();
    assert_eq!(status(&deleted, "0.7.2"), unmanaged);
    assert_eq!(status(&layout.binary, "0.7.3"), unmanaged);
}

#[test]
fn desktop_launch_without_the_custom_bin_setting_can_restart_but_never_write_there() {
    let (_tmp, root) = temp_dir();
    let layout = layout(&root);
    let bin = layout.local.join("custom-bin/rex-rune");
    fs::create_dir(bin.parent().unwrap()).unwrap();
    fs::rename(&layout.binary, &bin).unwrap();
    let mut receipt: InstallReceipt =
        serde_json::from_slice(&fs::read(layout.receipt()).unwrap()).unwrap();
    receipt.path = bin.to_string_lossy().into();
    fs::write(layout.receipt(), serde_json::to_vec(&receipt).unwrap()).unwrap();
    fs::remove_dir(layout.binary.parent().unwrap()).unwrap();

    let deleted = bin.with_file_name("rex-rune (deleted)");
    assert_eq!(
        status_at(&layout, Some(&bin), "0.7.3"),
        InstallStatus::Channel(InstallChannel::ManualTarball)
    );
    assert_eq!(
        status_at(&layout, Some(&deleted), "0.7.2"),
        InstallStatus::Restart(Installed {
            binary: bin,
            version: "0.7.3".into()
        })
    );
}

#[test]
fn stale_click_returns_the_disk_version_before_any_install_work() {
    let (_tmp, root) = temp_dir();
    let layout = layout(&root);
    let deleted = layout.binary.with_file_name("rex-rune (deleted)");
    let config = CheckConfig {
        current_version: "0.7.1".into(),
        manifest_url: "invalid:".into(),
        state_path: root.join("state.json"),
        ..CheckConfig::default()
    };
    let live = status_at(&layout, Some(&deleted), &config.current_version);
    let installed = install_checked(live, &config, "0.7.2", |_| {
        panic!("unexpected install work")
    })
    .unwrap();
    assert_eq!(installed.binary, layout.binary);
    assert_eq!(installed.version, "0.7.3");
    assert!(!config.state_path.exists());
}

#[test]
fn an_appimage_is_never_replaced_in_place() {
    let (_tmp, root) = temp_dir();
    let config = CheckConfig {
        state_path: root.join("update.json"),
        ..CheckConfig::default()
    };
    let error = install_checked(
        InstallStatus::Channel(InstallChannel::AppImage),
        &config,
        "0.7.2",
        |_| panic!("unexpected install work"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("install.sh"), "{error:#}");
    assert!(!config.state_path.exists());
}

#[test]
fn restart_requires_a_valid_version_and_the_exact_receipted_file() {
    let (_tmp, root) = temp_dir();
    let layout = layout(&root);
    let deleted = layout.binary.with_file_name("rex-rune (deleted)");
    let status = || status_at(&layout, Some(&deleted), "0.7.2");
    let unmanaged = InstallStatus::Channel(InstallChannel::Unmanaged);
    let mut receipt: InstallReceipt =
        serde_json::from_slice(&fs::read(layout.receipt()).unwrap()).unwrap();
    receipt.version = "invalid".into();
    fs::write(layout.receipt(), serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert_eq!(status(), unmanaged);
    let other = root.join("other");
    fs::copy(&layout.binary, &other).unwrap();
    receipt.version = "0.7.3".into();
    receipt.path = other.to_string_lossy().into();
    fs::write(layout.receipt(), serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert_eq!(status(), unmanaged);
    fs::remove_file(&layout.binary).unwrap();
    std::os::unix::fs::symlink(other, &layout.binary).unwrap();
    assert_eq!(status(), unmanaged);
}

#[test]
fn receipt_version_hash_and_permissions_guard_installation() {
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    layout.validate_receipt("0.7.3").unwrap();
    assert!(layout.validate_receipt("0.7.2").is_err());
    fs::write(&layout.binary, b"tampered").unwrap();
    assert!(layout.validate_receipt("0.7.3").is_err());
    fs::set_permissions(&layout.binary, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(layout.validate_paths().is_err());
}

/// Real loopback HTTP manifest + test-key Minisign + tarball + desktop-file-utils +
/// atomic install, without changing HOME, production keys, or the user's installation.
#[test]
fn signed_fixture_end_to_end() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = layout(&temp);
    let target = format!("{}-linux-gnu", std::env::consts::ARCH);
    let root = format!("rex-rune-99.0.0-{target}");
    let binary = b"#!/bin/sh\necho 'rex-rune 99.0.0'\n";
    let desktop = include_bytes!("../../../resources/dev.shuv.rex-rune.desktop");
    let mut names = vec![
        format!("{root}/bin/rex-rune"),
        format!("{root}/resources/{DESKTOP}"),
    ];
    for size in [32, 128, 256] {
        names.push(format!(
            "{root}/resources/icons/{size}x{size}/apps/dev.shuv.rex-rune.png"
        ));
    }
    let mut files = vec![
        (
            names[0].as_str(),
            binary.as_slice(),
            tar::EntryType::Regular,
        ),
        (
            names[1].as_str(),
            desktop.as_slice(),
            tar::EntryType::Regular,
        ),
    ];
    let icons: [&[u8]; 3] = [
        include_bytes!("../../../resources/icons/32x32/apps/dev.shuv.rex-rune.png"),
        include_bytes!("../../../resources/icons/128x128/apps/dev.shuv.rex-rune.png"),
        include_bytes!("../../../resources/icons/256x256/apps/dev.shuv.rex-rune.png"),
    ];
    for (name, icon) in names[2..].iter().zip(icons) {
        files.push((name.as_str(), icon, tar::EntryType::Regular));
    }
    let long_path = format!("{root}/docs/{}.txt", "release-notes-".repeat(12));
    files.push((&long_path, b"PAX release notes", tar::EntryType::Regular));
    let tarball = archive(&files);
    let mut manifest: ReleaseManifest = serde_json::from_slice(
        &super::super::tests::sample_manifest_json("99.0.0", "0.7.0"),
    )
    .unwrap();
    let artifact = manifest
        .targets
        .get_mut(&target)
        .unwrap()
        .archive
        .as_mut()
        .unwrap();
    artifact.size = tarball.len() as u64;
    artifact.sha256 = hex_sha256(&tarball);
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let (id, pair, key) = super::super::tests::test_keypair();
    let sig = super::super::tests::sign_minisig(
        &id,
        &pair,
        &bytes,
        "rex-linux v99.0.0 latest.json",
        true,
    );
    let server = serve(vec![bytes, sig.into_bytes(), tarball]);
    let base = server.base.clone();
    let config = CheckConfig {
        current_version: "0.7.3".into(),
        manifest_url: format!("{base}/latest.json"),
        signature_url: format!("{base}/latest.json.minisig"),
        public_keys: vec![key],
        state_path: temp.join("state.json"),
        allow_loopback_http: true,
    };
    let mut phases = Vec::new();
    let before = contents(&layout);
    let installed = install_with(
        &config,
        "99.0.0",
        &layout,
        &mut |p| phases.push(p),
        |artifact, path, progress| {
            // Only transport is substituted. The signed URL and all verification/install code are unchanged.
            assert!(artifact.url.starts_with(REPOSITORY));
            let mut response = ureq::get(format!("{base}/fixture.tar.gz")).call()?;
            copy_download(
                response.body_mut().as_reader(),
                path,
                artifact.size,
                progress,
            )
        },
    );
    if crate::platform::process::glibc_version().is_none() {
        // musl: the glibc archive is refused before it is downloaded, and nothing changes.
        let error = installed.unwrap_err().to_string();
        assert!(error.contains("package manager"), "{error}");
        assert!(server.finish().is_err(), "the tarball was never fetched");
        assert_eq!(contents(&layout), before);
        return;
    }
    installed.unwrap();
    server.finish().unwrap();
    assert_eq!(fs::read(&layout.binary).unwrap(), binary);
    for (path, icon) in layout.destinations()[..3].iter().zip(icons) {
        assert_eq!(fs::read(path).unwrap(), icon);
    }
    layout.validate_receipt("99.0.0").unwrap();
    assert_eq!(
        fs::metadata(layout.receipt()).unwrap().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::metadata(&layout.binary).unwrap().mode() & 0o777, 0o755);
    let installed_desktop = fs::read_to_string(&layout.destinations()[3]).unwrap();
    assert!(installed_desktop.contains(&format!("TryExec={}", layout.binary.display())));
    assert!(
        installed_desktop.contains(&format!("Exec=\"{}\" %u\n", layout.binary.display())),
        "{installed_desktop}"
    );
    assert!(installed_desktop.contains("MimeType=x-scheme-handler/rex;\n"));
    assert!(matches!(phases.last(), Some(Progress::Installing)));
    assert_eq!(
        phases
            .iter()
            .filter(|p| matches!(p, Progress::Verifying))
            .count(),
        2
    );
    assert!(!layout.transaction().exists());
    assert_eq!(
        Command::new(&layout.binary)
            .arg("--version")
            .output()
            .unwrap()
            .stdout,
        b"rex-rune 99.0.0\n"
    );
}

/// An installation as the 0.7.x updater leaves it after installing a renamed release:
/// this binary and everything around it under the `rex-linux` names.
fn legacy_install(temp: &Path) -> (PathBuf, PathBuf) {
    let (bin, data) = (temp.join(".local/bin"), temp.join(".local/share"));
    fs::create_dir_all(&bin).unwrap();
    let binary = bin.join("rex-linux");
    write_standalone_tool(&binary, "#!/bin/sh\necho 'rex-linux 99.0.0'\n");
    let legacy = |path: &str| data.join(path.replace("rex-rune", "rex-linux"));
    for (path, _) in INSTALL_FILES {
        if path.is_empty() {
            continue;
        }
        fs::create_dir_all(legacy(path).parent().unwrap()).unwrap();
        if path.ends_with(".json") {
            let receipt = InstallReceipt {
                schema: 1,
                path: binary.to_string_lossy().into(),
                version: "99.0.0".into(),
                sha256: hash_file(&binary).unwrap(),
            };
            fs::write(legacy(path), serde_json::to_vec(&receipt).unwrap()).unwrap();
        } else {
            fs::write(legacy(path), path.as_bytes()).unwrap();
        }
    }
    (fs::canonicalize(&binary).unwrap(), data)
}

fn assert_migrated(temp: &Path, data: &Path) {
    let bin = fs::canonicalize(temp.join(".local/bin")).unwrap();
    let (old, new) = (bin.join("rex-linux"), bin.join("rex-rune"));
    assert_eq!(fs::read_link(&old).unwrap(), Path::new("rex-rune"));
    assert!(
        fs::symlink_metadata(&new).unwrap().is_file(),
        "the binary itself has the new name"
    );
    assert_eq!(
        Command::new(&old).arg("--version").output().unwrap().stdout,
        b"rex-linux 99.0.0\n",
        "the old name still starts it"
    );
    assert!(verified_install_receipt(&data.join("rex-rune/install.json"), &new).is_some());
    assert_eq!(
        fs::metadata(data.join("rex-rune/install.json"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );
    let launcher = fs::read_to_string(data.join("applications").join(DESKTOP)).unwrap();
    assert!(launcher.contains(&format!("TryExec={}", new.display())));
    assert!(launcher.contains("StartupWMClass=dev.shuv.rex-rune"));
    for (path, _) in INSTALL_FILES {
        if path.is_empty() {
            continue;
        }
        assert!(data.join(path).is_file(), "{path} is installed");
        assert!(
            !data.join(path.replace("rex-rune", "rex-linux")).exists(),
            "{path} has no old-name twin: one launcher, one set of icons"
        );
        if path.ends_with(".png") {
            assert_eq!(fs::read(data.join(path)).unwrap(), path.as_bytes());
        }
    }
    assert!(!data.join("rex-linux").exists());
    // Nothing is left to do, so a second start changes nothing.
    assert_eq!(migrate_legacy_install_at(&new, data).unwrap(), None);
}

#[test]
fn an_installation_made_by_the_old_updater_takes_the_new_names() {
    let (_temp, temp) = temp_dir();
    let (binary, data) = legacy_install(&temp);
    let new = binary.with_file_name("rex-rune");
    assert_eq!(
        migrate_legacy_install_at(&binary, &data).unwrap(),
        Some(new)
    );
    assert_migrated(&temp, &data);
}

#[test]
fn a_move_cut_short_after_the_rename_finishes_at_the_next_start() {
    let (_temp, temp) = temp_dir();
    let (binary, data) = legacy_install(&temp);
    // The earlier start got as far as renaming the binary, then stopped.
    let new = binary.with_file_name("rex-rune");
    fs::rename(&binary, &new).unwrap();
    assert_eq!(
        migrate_legacy_install_at(&new, &data).unwrap(),
        Some(new.clone())
    );
    assert_migrated(&temp, &data);
}

#[test]
fn only_a_verified_old_installation_is_moved() {
    // No receipt: a source build or a package, whatever it is called.
    let (_temp, temp) = temp_dir();
    let (binary, data) = legacy_install(&temp);
    let receipt = data.join("rex-linux/install.json");
    let saved = fs::read(&receipt).unwrap();
    fs::remove_file(&receipt).unwrap();
    assert_eq!(migrate_legacy_install_at(&binary, &data).unwrap(), None);

    // A receipt for other bytes: not the binary install.sh or the updater put there.
    fs::write(&receipt, &saved).unwrap();
    fs::write(&binary, b"#!/bin/sh\necho changed\n").unwrap();
    assert_eq!(migrate_legacy_install_at(&binary, &data).unwrap(), None);

    // A `rex-rune` already beside it: left for the user to sort out.
    let (_temp, temp) = temp_dir();
    let (binary, data) = legacy_install(&temp);
    fs::write(binary.with_file_name("rex-rune"), b"other").unwrap();
    assert_eq!(migrate_legacy_install_at(&binary, &data).unwrap(), None);

    // An update in progress keeps the installation to itself.
    let (_temp, temp) = temp_dir();
    let (binary, data) = legacy_install(&temp);
    let lock = FileLock::try_acquire(&binary.with_file_name(".rex-update.lock")).unwrap();
    assert_eq!(migrate_legacy_install_at(&binary, &data).unwrap(), None);
    drop(lock);

    // Refused each time, it was left exactly as the old updater made it.
    assert!(binary.is_file() && !binary.is_symlink());
    assert!(data.join("rex-linux/install.json").is_file());
    assert!(!data.join("applications").join(DESKTOP).exists());
}

/// 0.7.5 journals the files it is replacing under their `rex-linux` names. If it is cut off
/// after replacing the binary, the next start is this client's, under that name, and it has
/// to undo the update by those names: the journal format itself did not change.
#[test]
fn an_update_from_the_old_client_cut_off_midway_is_rolled_back_by_its_old_names() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let layout = InstallLayout {
        local: temp.join(".local"),
        binary: temp.join(".local/bin/rex-linux"),
        data: temp.join(".local/share"),
    };
    let destinations = layout.destinations();
    assert_eq!(destinations.len(), 6);
    for (path, (name, _)) in destinations.iter().zip(INSTALL_FILES) {
        let name = name.replace("rex-rune", "rex-linux");
        assert!(path.ends_with(if name.is_empty() {
            "bin/rex-linux"
        } else {
            name.as_str()
        }));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"old").unwrap();
    }
    let old = contents(&layout);
    // Icons, launcher and binary replaced with the receipt still to go, then all six
    // replaced with the commit not yet marked: the two points at which this client, not
    // the old one, is the binary that starts next.
    for replaced in [5, 6] {
        interrupt(&layout, replaced, false);
        assert_ne!(contents(&layout), old);
        assert_eq!(
            recover_install_at(&layout, Duration::from_secs(2), false).unwrap(),
            Recovery::Restored(layout.binary.clone()),
            "the old client's binary is back, to be started again"
        );
        assert_eq!(contents(&layout), old);
        assert!(!layout.transaction().exists());
    }
    // Nothing was looked for, or left, under the new names.
    assert!(!layout.data.join("rex-rune").exists());
    assert!(!layout.data.join("applications").join(DESKTOP).exists());

    // A commit that was marked is finished, not undone: only its journal goes.
    interrupt(&layout, 6, false);
    fs::write(layout.transaction().join("committed"), b"").unwrap();
    let new = contents(&layout);
    assert_eq!(recover(&layout).unwrap(), Recovery::Unchanged);
    assert_eq!(contents(&layout), new);
    assert!(!layout.transaction().exists());
}

/// An update from 0.7.x is cut off, and then `install.sh` replaces the installation with
/// `rex-rune` and a `rex-linux` link. The journal still names `rex-linux`. The client clears
/// it as superseded instead of refusing it at every start and blocking every later update.
#[test]
fn an_old_clients_journal_left_behind_a_reinstall_is_cleared_as_superseded() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_temp, temp) = temp_dir();
    let old_layout = InstallLayout {
        local: temp.join(".local"),
        binary: temp.join(".local/bin/rex-linux"),
        data: temp.join(".local/share"),
    };
    for path in old_layout.destinations() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"old").unwrap();
    }
    interrupt(&old_layout, 5, false);
    // install.sh: the new names, the old ones removed, the old command a link.
    let layout = layout(&temp);
    for path in old_layout.destinations() {
        fs::remove_file(path).unwrap();
    }
    std::os::unix::fs::symlink("rex-rune", &old_layout.binary).unwrap();
    let installed = contents(&layout);
    assert_eq!(layout.transaction(), old_layout.transaction());
    assert_eq!(recover(&layout).unwrap(), Recovery::Superseded);
    assert!(!layout.transaction().exists());
    assert_eq!(contents(&layout), installed);
    assert_eq!(recover(&layout).unwrap(), Recovery::Unchanged);
    layout.validate_receipt("0.7.3").unwrap();
}

/// The launcher hands Rex Rune the `rex://session` link a desktop opens it with (`%u`), and a
/// `%` in the install path stays a percent sign, not a field code.
#[test]
fn the_launcher_passes_links_and_keeps_a_percent_in_its_path() {
    if Command::new("desktop-file-install")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let (_temp, temp) = temp_dir();
    let binary = temp.join("100% $rex").join("rex-rune");
    let applications = temp.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join(DESKTOP);
    let desktop = render_launcher(&template, &binary, &applications).unwrap();
    let text = fs::read_to_string(desktop).unwrap();
    // `\$` for the Exec quoting, written `\\$` by the key file's own escaping.
    let escaped = binary
        .display()
        .to_string()
        .replace('$', "\\\\$")
        .replace('%', "%%");
    assert!(
        text.contains(&format!("\nExec=\"{escaped}\" %u\n")),
        "{text}"
    );
    assert!(
        text.contains(&format!("\nTryExec={}\n", binary.display())),
        "{text}"
    );
    assert!(
        text.contains("\nMimeType=x-scheme-handler/rex;\n"),
        "{text}"
    );
    assert!(text.contains("\nX-TerminalArgExec=-e\n"), "{text}");
}
