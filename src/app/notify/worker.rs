//! Decisions shared by every desktop backend and the headless outbox. Failed commands
//! are consumed once; only a later command can establish another connection.
use super::{Kind, Note, NoteTarget};

/// Notifications remembered for replacing, closing and clicking. Past this the oldest is
/// forgotten (left on the desktop, no longer ours to close), so a daemon that never says
/// a notification closed cannot grow the list.
pub(super) const REMEMBERED: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Send(Note),
    Seen(NoteTarget),
    Check,
    Test,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Service {
    #[default]
    Unchecked,
    Available,
    /// Only the freedesktop service reports this: its name has no owner.
    #[allow(dead_code)]
    NotFound,
    Unreachable(String),
    /// The service answered and refused the request: it is there, and reachable.
    Rejected,
    /// Nothing here can post notifications, and why: a platform without a desktop
    /// service, or macOS withholding permission (or nobody having answered it yet).
    #[allow(dead_code)]
    Unavailable(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum TestResult {
    #[default]
    None,
    Sending,
    Sent,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    pub service: Service,
    pub test: TestResult,
}

impl Service {
    pub fn reason(&self) -> &str {
        match self {
            Self::NotFound => "No notification service",
            Self::Unreachable(reason) => reason,
            Self::Rejected => "Service rejected the request",
            Self::Unavailable(reason) => reason,
            _ => "",
        }
    }
}

/// What the desktop reports without being asked. Each platform's backend constructs the
/// ones it has; the activation token, for one, exists only on the freedesktop service.
#[allow(dead_code)]
pub(crate) enum Event {
    /// Some desktops send a token just before a click, so the window may take focus.
    ActivationToken(u32, String),
    /// The default action: show the note's tab.
    Click(u32),
    /// Gone: dismissed by the person, or withdrawn. The id is no longer ours.
    Closed(u32),
    /// The service went away. Not every platform can report this.
    Lost(String),
}

pub(crate) trait Backend {
    /// A successful answer, plus the bus/daemon identity that owns notification ids.
    async fn ready(&mut self) -> Result<String, Service>;
    async fn send(&mut self, note: &Note, replaces: u32) -> Result<u32, Service>;
    async fn close(&mut self, id: u32) -> Result<(), Service>;
}

/// A backend that also reports what the desktop does with the notes it was given.
pub(crate) trait Session: Backend {
    /// The identity that owns ids right now, if anything does. A change means ids from
    /// before it must not be reused or closed.
    fn identity(&self) -> Option<String>;
    /// The next thing the desktop reports. Pends while there is nothing to wait for, so
    /// commands still run.
    async fn event(&mut self) -> Event;
}

#[derive(Default)]
pub struct Ledger {
    pub(super) coord: rex_rune::notify_coord::Coordinator,
    owner: Option<String>,
    pub health: Health,
    /// Oldest first.
    live: Vec<(u32, Note)>,
    /// Notifications whose click was already followed.
    clicked: Vec<u32>,
    pub(super) retry_at: Option<tokio::time::Instant>,
    retries: u8,
}

impl Ledger {
    pub(super) fn new(coord: rex_rune::notify_coord::Coordinator) -> Self {
        Self {
            coord,
            ..Default::default()
        }
    }

    pub fn closed(&mut self, id: u32) {
        if let Some(generation) = self
            .live
            .iter()
            .find(|(live, _)| *live == id)
            .and_then(|(_, n)| n.note_gen)
        {
            let _ = self.coord.reconcile(&[], &[generation]);
        }
        self.live.retain(|(live, _)| *live != id);
        self.clicked.retain(|clicked| *clicked != id);
    }

    /// Where a clicked notification leads: once, however often its action is reported.
    /// The id stays remembered until seeing the tab closes it.
    pub fn click(&mut self, id: u32) -> Option<NoteTarget> {
        let target = self.target(id)?;
        if self.clicked.contains(&id) {
            return None;
        }
        self.clicked.push(id);
        Some(target)
    }

    pub fn target(&self, id: u32) -> Option<NoteTarget> {
        let (_, note) = self.live.iter().find(|(live, _)| *live == id)?;
        note.target.clone()
    }

    #[cfg(test)]
    pub fn remembered(&self) -> usize {
        self.live.len()
    }

    fn replaces(&self, note: &Note) -> u32 {
        if !matches!(note.kind, Kind::Activity(_)) || note.target.is_none() {
            return 0;
        }
        self.live
            .iter()
            .find_map(|(id, old)| {
                (matches!(old.kind, Kind::Activity(_)) && old.target == note.target).then_some(*id)
            })
            .unwrap_or(0)
    }

    pub(super) async fn execute(&mut self, command: Command, bus: &mut impl Backend) {
        if let Command::Seen(target) = &command
            && !self
                .live
                .iter()
                .any(|(_, note)| note.target.as_ref() == Some(target))
        {
            return;
        }
        let test = matches!(command, Command::Test);
        let mut previous = match &command {
            Command::Check | Command::Test => None,
            Command::Send(_) | Command::Seen(_) => Some(self.generations()),
        };
        if let Command::Send(note) = &command
            && let Some(ids) = &mut previous
        {
            ids.extend(note.note_gen);
        }
        let result = self.apply(command, bus).await;
        if let Some(ids) = previous {
            // Includes a send that just completed, even if the wake came before
            // its id was known. Failed sends and replaced ids are retired here too.
            self.dismiss(bus, &ids).await;
        }
        if let Err(error) = &result {
            self.health.service = error.clone();
        }
        if test {
            self.health.test = match result {
                Ok(()) => TestResult::Sent,
                Err(error) => TestResult::Failed(error.reason().into()),
            };
        }
    }

    pub(super) fn coordinated(&self) -> bool {
        self.live.iter().any(|(_, n)| n.note_gen.is_some())
    }

    fn generations(&self) -> Vec<u64> {
        self.live.iter().filter_map(|(_, n)| n.note_gen).collect()
    }

    pub(super) async fn dismiss(&mut self, bus: &mut impl Backend, previous: &[u64]) {
        self.retry_at = None;
        let Some(close) = self.coord.reconcile(&self.generations(), previous) else {
            // The datagram has already been consumed. Retry only the shared
            // read, never a desktop close or an unsuccessful send.
            if self.coordinated() && self.retries < 3 {
                self.retries += 1;
                self.retry_at =
                    Some(tokio::time::Instant::now() + std::time::Duration::from_millis(250));
            } else {
                self.retries = 0;
            }
            return;
        };
        self.retries = 0;
        if close.is_empty() {
            return;
        }
        // Match exact generations: a queued wake must never close a replacement,
        // even if it has the very same desktop id.
        if let Err(e) = self.ready(bus).await {
            self.health.service = e;
            return;
        }
        let ids = self
            .live
            .iter()
            .filter_map(|(id, n)| n.note_gen.filter(|g| close.contains(g)).map(|_| *id))
            .collect();
        if let Err(e) = self.close(ids, bus).await {
            self.health.service = e;
        }
    }

    async fn ready(&mut self, bus: &mut impl Backend) -> Result<(), Service> {
        let owner = bus.ready().await?;
        if self.owner.as_ref() != Some(&owner) {
            self.live.clear();
            self.clicked.clear();
            self.owner = Some(owner);
        }
        self.health.service = Service::Available;
        Ok(())
    }

    async fn apply(&mut self, command: Command, bus: &mut impl Backend) -> Result<(), Service> {
        self.ready(bus).await?;
        match command {
            Command::Send(note) => self.send(note, bus).await?,
            Command::Test => self.send(Note::test(), bus).await?,
            Command::Check => {}
            Command::Seen(target) => {
                let ids: Vec<_> = self
                    .live
                    .iter()
                    .filter_map(|(id, note)| (note.target.as_ref() == Some(&target)).then_some(*id))
                    .collect();
                self.close(ids, bus).await?;
            }
        }
        Ok(())
    }

    async fn close(&mut self, ids: Vec<u32>, bus: &mut impl Backend) -> Result<(), Service> {
        // Remove before calling: seeing the tab again never replays failed closes.
        self.live.retain(|(id, _)| !ids.contains(id));
        self.clicked.retain(|id| !ids.contains(id));
        for id in ids {
            // A refusal means the daemon no longer has it, which is what was wanted.
            // Anything else ends the attempt: a daemon that does not answer is
            // not asked again for each remaining notification.
            if let Err(error) = bus.close(id).await
                && error != Service::Rejected
            {
                return Err(error);
            }
        }
        Ok(())
    }

    async fn send(&mut self, note: Note, bus: &mut impl Backend) -> Result<(), Service> {
        let replaces = self.replaces(&note);
        let id = bus.send(&note, replaces).await?;
        self.live
            .retain(|(live, _)| *live != replaces && *live != id);
        // A replacement can reuse a clicked notification's id; it is a new notification.
        self.clicked
            .retain(|clicked| *clicked != replaces && *clicked != id);
        // Test notifications have no navigation or tab lifecycle.
        if note.target.is_some() {
            self.live.push((id, note));
            if self.live.len() > REMEMBERED {
                let (forgotten, _) = self.live.remove(0);
                self.clicked.retain(|clicked| *clicked != forgotten);
            }
        }
        Ok(())
    }
}

/// Headless UI's existing notes plus the actual worker's replacement/close decisions.
#[cfg(test)]
#[derive(Default)]
pub struct Outbox {
    pub(super) during_send: Option<Box<dyn FnOnce() + Send>>,
    pub ledger: Ledger,
    pub commands: Vec<Command>,
    pub sent: Vec<(Note, u32, u32)>,
    pub closed: Vec<u32>,
    pub failure: Option<Service>,
    pub send_failure: Option<Service>,
    pub close_failure: Option<Service>,
    pub attempts: Vec<Note>,
    pub owner: Option<String>,
    pub(super) next_id: u32,
}

#[cfg(test)]
impl Backend for Outbox {
    async fn ready(&mut self) -> Result<String, Service> {
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        Ok(self
            .owner
            .clone()
            .unwrap_or_else(|| "private-test-daemon".into()))
    }
    async fn send(&mut self, note: &Note, replaces: u32) -> Result<u32, Service> {
        self.attempts.push(note.clone());
        if let Some(callback) = self.during_send.take() {
            callback();
        }
        if let Some(error) = self.send_failure.take() {
            return Err(error);
        }
        let id = if replaces == 0 {
            self.next_id += 1;
            self.next_id
        } else {
            replaces
        };
        self.sent.push((note.clone(), replaces, id));
        Ok(id)
    }
    async fn close(&mut self, id: u32) -> Result<(), Service> {
        self.closed.push(id);
        self.close_failure.take().map_or(Ok(()), Err)
    }
}

#[cfg(test)]
impl Outbox {
    pub fn wake(&mut self) {
        use futures_util::FutureExt;
        let mut ledger = std::mem::take(&mut self.ledger);
        ledger
            .dismiss(self, &[])
            .now_or_never()
            .expect("synchronous outbox");
        self.ledger = ledger;
    }

    pub fn execute(&mut self, command: Command) -> Health {
        self.commands.push(command.clone());
        let mut ledger = std::mem::take(&mut self.ledger);
        // These fake backend futures complete immediately; no desktop or runtime is used.
        use futures_util::FutureExt;
        ledger
            .execute(command, self)
            .now_or_never()
            .expect("synchronous outbox");
        let health = ledger.health.clone();
        self.ledger = ledger;
        health
    }
}
