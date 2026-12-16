//! Share delivery decisions between windows, never their activity or unread state.
//! A short-lived occurrence is consumed once *per window*, not once per fingerprint:
//! two identical messages in a row are two messages even if one client gets both first.
use crate::{
    connection::{
        HostModel,
        activity::{DesktopNotice, ProgramState},
    },
    hosts::canonical_endpoint,
    platform::{dirs, notifications::*},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const VERSION: u32 = 1;
const MATCH_MS: u64 = 3000;
const MAX_OCCURRENCES: usize = 128;
const MAX_NOTES: usize = 64;

fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// The endpoint (which may contain credentials) and program text never go on disk.
pub struct Server(String);

impl Server {
    pub fn new(model: &HostModel, endpoint: &str) -> Self {
        Self(
            match model
                .server_info
                .process
                .reported()
                .and_then(|p| p.instance_id.as_deref())
            {
                Some(id) => format!("instance:{id}"),
                None => format!("endpoint:{}", canonical_endpoint(endpoint)),
            },
        )
    }

    fn key(&self, session: &str, id: &str) -> String {
        digest(&[&self.0, session, id])
    }

    pub fn activity(&self, session: &str, window: &str, state: ProgramState) -> Event {
        let tab = self.key(session, window);
        Event {
            fingerprint: digest(&["act", &tab, &format!("{state:?}")]),
            target: Target {
                tab: Some(tab),
                block: None,
            },
        }
    }

    pub fn program(&self, notice: &DesktopNotice, window: Option<&str>) -> Event {
        Event {
            fingerprint: digest(&[
                "prog",
                &self.0,
                &notice.session,
                &notice.block,
                &notice.title,
                &notice.body,
            ]),
            target: Target {
                tab: window.map(|w| self.key(&notice.session, w)),
                block: Some(self.key(&notice.session, &notice.block)),
            },
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenSnapshot {
    seen_tabs: Vec<String>,
    seen_blocks: Vec<String>,
}

impl SeenSnapshot {
    pub fn add<'a>(
        &mut self,
        server: &Server,
        session: &str,
        window: &str,
        blocks: impl Iterator<Item = &'a str>,
    ) {
        self.seen_tabs.push(server.key(session, window));
        self.seen_blocks
            .extend(blocks.map(|b| server.key(session, b)));
    }

    fn contains(&self, target: &Target) -> bool {
        target
            .tab
            .as_ref()
            .is_some_and(|t| self.seen_tabs.contains(t))
            || target
                .block
                .as_ref()
                .is_some_and(|b| self.seen_blocks.contains(b))
    }
}

pub struct Event {
    fingerprint: String,
    target: Target,
}

pub struct Request {
    pub event: Event,
    pub seen: bool,
    pub desktop: bool,
    pub sound: bool,
}

#[derive(Serialize, Deserialize)]
struct Target {
    tab: Option<String>,
    /// Present only for a program message, even when the tab isn't known yet.
    block: Option<String>,
}

#[derive(Default, Debug)]
pub struct Claim {
    pub desktop: bool,
    pub sound: bool,
    pub note_gen: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Identity {
    pid: u32,
    started: u64,
    instance: u32,
}

impl Identity {
    fn socket(self) -> String {
        format!("w-{}-{}.sock", self.pid, self.instance)
    }
}

#[derive(Serialize, Deserialize)]
struct Presence {
    #[serde(flatten)]
    owner: Identity,
    updated_ms: u64,
    wake_socket: Option<String>,
    #[serde(flatten)]
    seen: SeenSnapshot,
}

#[derive(Serialize, Deserialize)]
struct Occurrence {
    id: u64,
    fingerprint: String,
    created_at_ms: u64,
    desktop_claimed: bool,
    sound_claimed: bool,
}

#[derive(Serialize, Deserialize)]
struct ActiveNote {
    note_gen: u64,
    #[serde(flatten)]
    target: Target,
    owner: Identity,
    dismissed: bool,
    created_at_ms: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    version: u32,
    next_occurrence_id: u64,
    next_note_gen: u64,
    last_sound_ms: u64,
    windows: Vec<Presence>,
    occurrences: Vec<Occurrence>,
    active_notes: Vec<ActiveNote>,
    #[serde(skip)]
    wake: HashSet<Identity>,
}

impl State {
    fn sweep(&mut self, now: u64, dir: &Path) {
        self.windows.retain(|p| {
            let alive = process_alive(p.owner.pid, p.owner.started).unwrap_or_else(|| {
                now.checked_sub(p.updated_ms)
                    .is_some_and(|age| age < 60_000)
            });
            if !alive && p.wake_socket.is_some() {
                let _ = fs::remove_file(dir.join(p.owner.socket()));
            }
            alive
        });
        self.active_notes
            .retain(|n| self.windows.iter().any(|p| p.owner == n.owner));
        self.occurrences.retain(|o| {
            now.checked_sub(o.created_at_ms)
                .is_some_and(|age| age < MATCH_MS)
        });
    }

    fn dismiss(&mut self, matches: impl Fn(&ActiveNote) -> bool) {
        for note in &mut self.active_notes {
            if !note.dismissed && matches(note) {
                note.dismissed = true;
                self.wake.insert(note.owner);
            }
        }
    }

    fn post(&mut self, target: Target, owner: Identity, now: u64) -> u64 {
        self.next_note_gen += 1;
        if self.active_notes.len() >= MAX_NOTES {
            self.active_notes.remove(0);
        }
        self.active_notes.push(ActiveNote {
            note_gen: self.next_note_gen,
            target,
            owner,
            dismissed: false,
            created_at_ms: now,
        });
        self.next_note_gen
    }
}

#[derive(Default)]
struct Cursor {
    seen: SeenSnapshot,
    wake_socket: Option<String>,
    min_next_note_gen: u64,
    min_occurrence_id: u64,
    consumed: HashSet<u64>,
    unregistered: bool,
}

struct Shared {
    dir: PathBuf,
    owner: Identity,
    cursor: Mutex<Cursor>,
}

/// Clones belong to the same window, including its sound and notification workers.
#[derive(Clone, Default)]
pub struct Coordinator(Option<Arc<Shared>>);

impl Coordinator {
    pub fn isolated() -> Self {
        Self(None)
    }

    pub fn runtime() -> Self {
        Self::in_dir(&dirs::runtime())
    }

    pub fn in_dir(runtime: &Path) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let this = Self(Some(Arc::new(Shared {
            dir: runtime.join("notifications-v1"),
            owner: Identity {
                pid: std::process::id(),
                started: process_start_time(),
                instance: NEXT.fetch_add(1, Ordering::Relaxed),
            },
            cursor: Mutex::default(),
        })));
        // Register even an unfocused window before it can receive the first report.
        this.publish(&SeenSnapshot::default());
        this
    }

    fn update<T>(&self, change: impl FnOnce(&mut State, &Shared, u64) -> T) -> Option<T> {
        self.0.as_ref()?.transaction(change).ok()
    }

    pub fn publish(&self, seen: &SeenSnapshot) -> bool {
        self.update(|s, this, _| {
            this.cursor.lock().unwrap().seen = seen.clone();
            s.windows
                .iter_mut()
                .find(|p| p.owner == this.owner)
                .unwrap()
                .seen = seen.clone();
            s.dismiss(|n| seen.contains(&n.target));
        })
        .is_some()
    }

    pub fn dismiss(&self, seen: &SeenSnapshot) {
        self.update(|s, _, _| s.dismiss(|n| seen.contains(&n.target)));
    }

    pub fn claim_activity(&self, event: Event, desktop: bool, sound: bool) -> Claim {
        self.claim_batch(vec![Request {
            event,
            seen: false,
            desktop,
            sound,
        }])
        .pop()
        .unwrap()
    }

    pub fn claim_program(&self, event: Event) -> Claim {
        self.claim_activity(event, true, false)
    }

    /// One lock budget per batch, including reports this window only observes.
    /// Skipping a muted report would put its next identical report one behind.
    pub fn claim_batch(&self, requests: Vec<Request>) -> Vec<Claim> {
        if requests.is_empty() {
            return Vec::new();
        }
        let local: Vec<_> = requests
            .iter()
            .map(|r| Claim {
                desktop: r.desktop && !r.seen,
                sound: r.sound && !r.seen,
                note_gen: None,
            })
            .collect();
        self.update(|s, this, now| {
            let mut cursor = this.cursor.lock().unwrap();
            requests
                .into_iter()
                .map(
                    |Request {
                         event,
                         desktop,
                         sound,
                         seen,
                     }| {
                        let suppress =
                            seen || s.windows.iter().any(|p| p.seen.contains(&event.target));
                        let existing = s.occurrences.iter_mut().find(|o| {
                            o.fingerprint == event.fingerprint
                                && o.id >= cursor.min_occurrence_id
                                && !cursor.consumed.contains(&o.id)
                        });
                        let occurrence = match existing {
                            Some(o) => o,
                            None => {
                                if s.occurrences.len() >= MAX_OCCURRENCES {
                                    s.occurrences.remove(0);
                                }
                                s.occurrences.push(Occurrence {
                                    id: s.next_occurrence_id,
                                    fingerprint: event.fingerprint,
                                    created_at_ms: now,
                                    desktop_claimed: false,
                                    sound_claimed: false,
                                });
                                s.next_occurrence_id += 1;
                                s.occurrences.last_mut().unwrap()
                            }
                        };
                        cursor.consumed.insert(occurrence.id);
                        let won_desktop = desktop && !suppress && !occurrence.desktop_claimed;
                        let won_sound = sound && !suppress && !occurrence.sound_claimed;
                        occurrence.desktop_claimed |= desktop || suppress;
                        occurrence.sound_claimed |= sound || suppress;
                        Claim {
                            desktop: won_desktop,
                            sound: won_sound,
                            note_gen: won_desktop.then(|| {
                                let generation = s.post(event.target, this.owner, now);
                                cursor.min_next_note_gen = generation + 1;
                                generation
                            }),
                        }
                    },
                )
                .collect()
        })
        .unwrap_or(local)
    }

    pub fn claim_sound_playback(&self, interval: Duration) -> bool {
        self.update(|s, _, now| {
            if s.last_sound_ms != 0
                && now
                    .checked_sub(s.last_sound_ms)
                    .is_some_and(|ms| Duration::from_millis(ms) < interval)
            {
                return false;
            }
            s.last_sound_ms = now;
            true
        })
        .unwrap_or(true)
    }

    /// Retire forgotten generations and take dismissals for live ids only. A wake
    /// that beats Send to the worker must leave its dismissal there for Send.
    pub fn reconcile(&self, live: &[u64], retired: &[u64]) -> Option<Vec<u64>> {
        if live.is_empty() && retired.is_empty() {
            return Some(vec![]);
        }
        self.update(|s, this, _| {
            let mut close = Vec::new();
            let mut replacements = Vec::new();
            s.active_notes.retain(|n| {
                if n.owner != this.owner {
                    return true;
                }
                if live.contains(&n.note_gen) {
                    if n.dismissed || s.windows.iter().any(|p| p.seen.contains(&n.target)) {
                        close.push(n.note_gen);
                        return false;
                    }
                    // Only ids accepted by the desktop enter the sender's live
                    // ledger. A failed or still pending send replaces nothing.
                    if n.target.block.is_none() {
                        replacements.push((n.target.tab.clone(), n.note_gen));
                    }
                    return true;
                }
                !retired.contains(&n.note_gen)
            });
            s.dismiss(|n| {
                n.owner != this.owner
                    && n.target.block.is_none()
                    && replacements
                        .iter()
                        .any(|(tab, generation)| n.target.tab == *tab && n.note_gen < *generation)
            });
            close
        })
    }

    pub fn listen(&self) -> Option<Doorbell> {
        let this = self.0.as_ref()?;
        let name = this.owner.socket();
        let path = this.dir.join(&name);
        let _ = fs::remove_file(&path);
        let bell = Doorbell {
            socket: Socket::bind(&path).ok()?,
            path,
            shared: this.clone(),
        };
        self.update(|s, this, _| {
            this.cursor.lock().unwrap().wake_socket = Some(name.clone());
            s.windows
                .iter_mut()
                .find(|p| p.owner == this.owner)
                .unwrap()
                .wake_socket = Some(name);
        })?;
        Some(bell)
    }

    pub fn unregister(&self) {
        let Some(this) = &self.0 else { return };
        let _ = fs::remove_file(this.dir.join(this.owner.socket()));
        self.update(|s, this, _| {
            s.windows.retain(|p| p.owner != this.owner);
            s.active_notes.retain(|n| n.owner != this.owner);
        });
        // Also stop late worker updates when the exit transaction timed out.
        *this.cursor.lock().unwrap() = Cursor {
            unregistered: true,
            ..Default::default()
        };
    }
}

pub struct Doorbell {
    socket: Socket,
    path: PathBuf,
    shared: Arc<Shared>,
}

impl Doorbell {
    pub async fn recv(&self) {
        self.socket.recv().await;
    }
}

impl Drop for Doorbell {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        self.shared.cursor.lock().unwrap().wake_socket = None;
    }
}

fn regular_or_absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(io::ErrorKind::PermissionDenied.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

impl Shared {
    fn lock(&self) -> io::Result<File> {
        prepare_runtime_dir(self.dir.parent().unwrap())?;
        prepare_runtime_dir(&self.dir)?;
        let path = self.dir.join("state.lock");
        regular_or_absent(&path)?;
        // A permanent inode beside the atomically replaced record.
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let deadline = Instant::now() + Duration::from_millis(50);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn transaction<T>(&self, change: impl FnOnce(&mut State, &Self, u64) -> T) -> io::Result<T> {
        let lock = self.lock()?;
        let path = self.dir.join("state.json");
        regular_or_absent(&path)?;
        let mut state = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<State>(&bytes)
                .ok()
                .filter(|s| s.version == VERSION),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        }
        .unwrap_or_else(|| State {
            version: VERSION,
            ..Default::default()
        });
        let now = monotonic_ms();
        state.sweep(now, &self.dir);
        {
            let mut cursor = self.cursor.lock().unwrap();
            if cursor.unregistered {
                return Err(io::ErrorKind::NotConnected.into());
            }
            if let Some(p) = state.windows.iter_mut().find(|p| p.owner == self.owner) {
                p.updated_ms = now;
                p.wake_socket.clone_from(&cursor.wake_socket);
                cursor
                    .consumed
                    .retain(|id| state.occurrences.iter().any(|o| o.id == *id));
            } else {
                // A reset or expired presence must not orphan an existing
                // listener, forget focus or reuse a still-live generation.
                state.next_note_gen = state.next_note_gen.max(cursor.min_next_note_gen);
                cursor.min_occurrence_id = state.next_occurrence_id;
                cursor.consumed.clear();
                state.windows.push(Presence {
                    owner: self.owner,
                    updated_ms: now,
                    wake_socket: cursor.wake_socket.clone(),
                    seen: cursor.seen.clone(),
                });
            }
        }
        let result = change(&mut state, self, now);
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(&serde_json::to_vec(&state)?)?;
        temp.persist(path)?;
        drop(lock);
        for p in state.windows {
            if state.wake.contains(&p.owner) && p.wake_socket.is_some() {
                let _ = wake_peer(&self.dir.join(p.owner.socket()));
            }
        }
        Ok(result)
    }
}
