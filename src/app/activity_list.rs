//! A read-only index of already-known tab activity. No queries or subscriptions.
use super::{
    activity::{TabActivity, blocked_word, tab_activity},
    notify::NoteTarget,
    panel::{Entry, Intent, PanelKind},
    program_icons::ProgramIcon,
    terminals::Run,
    theme::{accent, danger, muted, warning},
    workspace::Workspace,
};
use rex_rune::connection::{
    HostModel,
    activity::{ProgramState, time::Age},
};
use rex_rune::settings::ActivityView;
use rune::Tx;
use std::time::{Duration, Instant};

pub const ACTION: &str = "client.activity";
pub const COVERAGE: &str = "Reading activity…";
pub const INCOMPLETE: &str = "Some activity could not be read.";

pub struct Presentation {
    pub icon: &'static ProgramIcon,
    pub place: String,
    pub tone: u32,
    pub elapsed: Option<Elapsed>,
}

pub struct TabTime {
    pub(super) epoch: u64,
    state: ProgramState,
    age: Option<Age>,
    pub(super) run: Run,
}

/// One cached window, with the position it occupies in its own session.
pub(super) struct KnownTab<'a> {
    pub host: usize,
    pub session: &'a rexrs::api::session::Session,
    pub window: &'a rexrs::api::session::Window,
    pub id: &'a str,
    pub position: usize,
}

pub struct Elapsed {
    pub text: String,
    pub label: String,
}

pub(super) fn elapsed(age: Age, state: ProgramState, now: Instant) -> Elapsed {
    let seconds = age.elapsed(now).as_secs();
    let (short, long) = if seconds < 60 {
        ("now".into(), "less than a minute".into())
    } else {
        let (n, unit, suffix) = if seconds < 3600 {
            (seconds / 60, "minute", "m")
        } else if seconds < 86400 {
            (seconds / 3600, "hour", "h")
        } else {
            (seconds / 86400, "day", "d")
        };
        (
            format!("{n}{suffix}"),
            format!("{n} {unit}{}", if n == 1 { "" } else { "s" }),
        )
    };
    let state = match state {
        ProgramState::Blocked => "waiting",
        ProgramState::Error => "in error",
        ProgramState::Working => "working",
        ProgramState::Done => "done",
        ProgramState::Idle => "idle",
    };
    if age.reported {
        Elapsed {
            text: format!("reported {short}"),
            label: format!("Known {state} from a report {long} ago; state may have begun earlier"),
        }
    } else {
        Elapsed {
            text: short,
            label: format!("Observed {state} for {long}"),
        }
    }
}

/// Oldest known current record in the winning group, or none when any record in that
/// group has no known age: an exact-looking time from one pane must not stand for a tab
/// whose other pane has been in the state for an unknown, perhaps longer, time. A
/// completion latch without a matching Done record has no timestamp. Never let a progress
/// change choose a new age.
fn tab_age(
    model: &HostModel,
    session: &str,
    id: &str,
    state: ProgramState,
    now: Instant,
) -> Option<Age> {
    let window = model
        .views
        .get(session)?
        .windows
        .iter()
        .find(|w| w.window_id.as_deref() == Some(id))?;
    window
        .layers
        .iter()
        .flat_map(|l| &l.blocks)
        .filter_map(|b| model.activity.get(b.block_id.as_deref()?))
        .flat_map(|r| r.values())
        .filter(|r| r.state == state)
        .map(|r| r.age)
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max_by_key(|a| a.elapsed(now))
}

impl Workspace {
    /// Follow the folded tab state even while the popup is closed. Otherwise an old
    /// Working pane re-exposed by a blocked sibling finishing would look as though the
    /// tab had been in Working throughout. This cache has no notification policy.
    pub(super) fn track_activity_times_at(&mut self, index: usize, now: Instant) {
        let host = &self.hosts[index];
        let id = host.id;
        let model = &host.model;
        let mut next = Vec::new();
        if model.connected {
            for (session, view) in &model.views {
                for window in &view.windows {
                    let Some(window_id) = window.window_id.as_deref() else {
                        continue;
                    };
                    let activity = tab_activity(model, window);
                    let state = activity.state;
                    let candidate = tab_age(model, session, window_id, state, now);
                    let key = (id, window_id.to_owned());
                    let previous = self
                        .activity_times
                        .get(&key)
                        .filter(|t| t.epoch == model.activity_epoch);
                    let age = match previous {
                        // The tab's own clock, unless its records say something younger:
                        // model wakes coalesce, so a tab can leave a state and return to
                        // it between two of them, and the records then know better. With
                        // no known record age there is nothing to show.
                        Some(p) if p.state == state => match (p.age, candidate) {
                            (Some(kept), Some(record)) => {
                                Some(if record.elapsed(now) < kept.elapsed(now) {
                                    record
                                } else {
                                    kept
                                })
                            }
                            (_, record) => record,
                        },
                        Some(_) => candidate.map(|a| if a.reported { a } else { Age::live(now) }),
                        None => candidate,
                    };
                    let run = Run::update(
                        previous.map(|p| p.run),
                        &activity,
                        self.unseen_bells.contains(&key),
                        now,
                    );
                    next.push((
                        key,
                        TabTime {
                            epoch: model.activity_epoch,
                            state,
                            age,
                            run,
                        },
                    ));
                }
            }
        }
        self.activity_times
            .retain(|(h, _), _| *h != id && self.hosts.iter().any(|host| host.id == *h));
        self.activity_times.extend(next);
    }

    /// Returns a redraw and its next wake delay. No activity tracking, selection reveal,
    /// host command or scroll command belongs on this path.
    pub(super) fn refresh_activity_at(&mut self, now: Instant) -> (bool, Option<Duration>) {
        let Some(panel) = self
            .panel
            .as_mut()
            .filter(|p| matches!(p.kind, PanelKind::Activity))
        else {
            return (false, None);
        };
        let deadline = panel
            .activity_refresh
            .get_or_insert(now + Duration::from_secs(60));
        let changed = now >= *deadline;
        if changed {
            *deadline = now + Duration::from_secs(60);
        }
        (changed, Some(deadline.saturating_duration_since(now)))
    }

    pub fn show_activity(&mut self) {
        self.open_panel(
            PanelKind::Activity,
            "Activity",
            &[("", "Filter activity…", "")],
        );
    }

    /// Only ordering and a local preference change. The filter and selected identity survive.
    pub fn set_activity_view(&mut self, view: ActivityView) {
        if self.settings.activity_view == view {
            return;
        }
        let selected = self.activity_selection();
        self.settings.activity_view = view;
        self.restore_activity_selection(selected);
        // Regrouping changes row heights even when the same tab keeps its index.
        if let Some(panel) = &mut self.panel
            && matches!(panel.kind, PanelKind::Activity)
        {
            panel.reveal = true;
        }
        self.save();
    }

    pub fn toggle_activity_view(&mut self) {
        self.set_activity_view(if self.settings.activity_view.is_priority() {
            ActivityView::Session
        } else {
            ActivityView::Priority
        });
    }

    /// Opened from the toolbar chip, which counts tabs other than the one on screen: start
    /// on the first row that is one of them, not on the tab already in front.
    pub fn show_activity_elsewhere(&mut self) {
        self.show_activity();
        let elsewhere = self.entries().iter().position(|e| match &e.action {
            Intent::ActivityTab(t) => !self.host_index(t.host).is_some_and(|host| {
                t.window
                    .as_deref()
                    .is_some_and(|window| self.tab_in_front(host, &t.session, window))
            }),
            _ => false,
        });
        if let (Some(panel), Some(index)) = (&mut self.panel, elsewhere) {
            panel.selected = index;
            panel.reveal = true;
        }
    }

    /// The list's one quiet line: what it cannot know. A host that is not connected (offline,
    /// still connecting or reconnecting) is named first, so an empty list beside a host that
    /// is down does not read as all clear.
    pub fn activity_coverage(&self) -> String {
        let mut parts = Vec::new();
        match self.hosts.iter().filter(|h| !h.model.connected).count() {
            0 => {}
            1 => parts.push("1 host is not connected.".into()),
            n => parts.push(format!("{n} hosts are not connected.")),
        }
        let connected = || self.hosts.iter().filter(|h| h.model.connected);
        if connected().any(|h| h.model.activity_reading) {
            parts.push(COVERAGE.into());
        } else if connected().any(|h| h.model.activity_incomplete) {
            parts.push(INCOMPLETE.into());
        }
        parts.join(" ")
    }

    pub(super) fn tab_clock(
        &self,
        index: usize,
        session: &str,
        id: &str,
        state: ProgramState,
        now: Instant,
    ) -> Option<Age> {
        let host = &self.hosts[index];
        self.activity_times
            .get(&(host.id, id.to_owned()))
            .filter(|t| t.epoch == host.model.activity_epoch && t.state == state)
            .map(|t| t.age)
            .unwrap_or_else(|| tab_age(&host.model, session, id, state, now))
    }

    /// Saved host then server session/window order, including the sweep's background
    /// views. Callers decide what to do with muted tabs. Nothing is fetched or seen.
    pub(super) fn known_tabs(&self) -> impl Iterator<Item = KnownTab<'_>> {
        self.hosts
            .iter()
            .enumerate()
            .filter(|(_, h)| h.model.connected)
            .flat_map(|(host, h)| {
                h.model
                    .sessions
                    .iter()
                    .filter_map(move |session| {
                        Some((session, h.model.views.get(&session.session_id)?))
                    })
                    .flat_map(move |(session, view)| {
                        view.windows
                            .iter()
                            .enumerate()
                            .filter_map(move |(i, window)| {
                                Some(KnownTab {
                                    host,
                                    session,
                                    window,
                                    id: window.window_id.as_deref()?,
                                    position: i + 1,
                                })
                            })
                    })
            })
    }

    /// The list and its toolbar entry point share this unmuted inventory.
    pub fn activity_tabs(&self) -> impl Iterator<Item = (usize, &str, &str, TabActivity)> {
        self.known_tabs()
            .filter(|t| !self.tab_muted(t.host, t.id))
            .map(|t| {
                (
                    t.host,
                    t.session.session_id.as_str(),
                    t.id,
                    tab_activity(&self.hosts[t.host].model, t.window),
                )
            })
    }

    pub fn activity_entries(&self, lower: &str) -> Vec<Entry> {
        self.activity_entries_at(lower, Instant::now())
    }

    pub(super) fn activity_entries_at(&self, lower: &str, now: Instant) -> Vec<Entry> {
        let by_session = self.settings.activity_view == ActivityView::Session;
        let mut entries = Vec::new();
        let mut sessions = std::collections::HashMap::new();
        for (index, session, id, activity) in self.activity_tabs() {
            let (rank, group, word, tone) = match activity.state {
                ProgramState::Blocked => (0, "Needs you", blocked_word(activity.kind), warning()),
                ProgramState::Error => (1, "Error", "Error", danger()),
                ProgramState::Working => (3, "Working", "Working", muted()),
                _ if self.unseen_on(index, id) => (2, "Done", "Done", accent()),
                _ => continue,
            };
            let (title, place) = self.describe_tab(index, session, Some(id));
            // The state is searchable too: "error", "needs", "working".
            if !format!("{title} {place} {word} {group}")
                .to_lowercase()
                .contains(lower)
            {
                continue;
            }
            let mut entry = Entry::new(
                title,
                word,
                group,
                Intent::ActivityTab(NoteTarget {
                    host: self.hosts[index].id,
                    session: session.to_owned(),
                    window: Some(id.to_owned()),
                }),
            );
            // Names are presentation, not identity: even identically named sessions
            // on identically named hosts must keep separate headings.
            let session_order = if by_session {
                let order = self.hosts[index]
                    .model
                    .sessions
                    .iter()
                    .position(|s| s.session_id == session)
                    .expect("activity inventory session");
                sessions
                    .entry((index, order))
                    .and_modify(|best: &mut u8| *best = (*best).min(rank))
                    .or_insert(rank);
                entry.group_icon = Some(self.host_icon(index));
                entry.group = place.clone();
                entry.group_name = Some(place.clone());
                entry.group_key = Some(format!("activity:{index}:{session}"));
                order
            } else {
                0
            };
            entry.activity = Some(Presentation {
                icon: activity.icon(),
                // The heading already supplies both parts; don't repeat them on every row.
                place: if by_session { String::new() } else { place },
                tone,
                elapsed: {
                    let state = if rank == 2 {
                        ProgramState::Done
                    } else {
                        activity.state
                    };
                    self.tab_clock(index, session, id, state, now)
                        .map(|age| elapsed(age, state, now))
                },
            });
            entries.push((rank, index, session_order, entry));
        }
        // Stable sort keeps server tab order among equal priorities.
        if by_session {
            entries.sort_by_key(|(rank, host, session, _)| {
                (sessions[&(*host, *session)], *host, *session, *rank)
            });
        } else {
            entries.sort_by_key(|(rank, _, _, _)| *rank);
        }
        entries.into_iter().map(|(_, _, _, entry)| entry).collect()
    }

    pub fn activity_selection(&self) -> Option<NoteTarget> {
        let panel = self
            .panel
            .as_ref()
            .filter(|p| matches!(p.kind, PanelKind::Activity))?;
        match &self.entries().get(panel.selected)?.action {
            Intent::ActivityTab(target) => Some(target.clone()),
            _ => None,
        }
    }

    pub fn restore_activity_selection(&mut self, target: Option<NoteTarget>) {
        if !self
            .panel
            .as_ref()
            .is_some_and(|p| matches!(p.kind, PanelKind::Activity))
        {
            return;
        }
        let entries = self.entries();
        let panel = self.panel.as_mut().unwrap();
        let selected = entries
            .iter()
            .position(|e| matches!(&e.action, Intent::ActivityTab(t) if Some(t) == target.as_ref()))
            .unwrap_or(panel.selected.min(entries.len().saturating_sub(1)));
        panel.reveal |= selected != panel.selected;
        panel.selected = selected;
    }

    pub fn choose_activity(&mut self, target: NoteTarget, tx: &mut Tx) {
        let valid = self.host_index(target.host).is_some_and(|index| {
            let model = &self.hosts[index].model;
            model.connected
                && model
                    .views
                    .get(&target.session)
                    .is_some_and(|v| v.windows.iter().any(|w| w.window_id == target.window))
        });
        if valid {
            // The notification path owns navigation and notification closing, without
            // asking the desktop to raise a window that is already in front. Done/Bell
            // clear only after the selected view is acknowledged, through track_activity.
            self.show_noted_tab(target, tx);
        } else {
            self.inform("That tab is no longer available.");
        }
    }
}
