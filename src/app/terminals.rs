//! The rail and finder are two views of the same connected, cached terminals.
//! One terminal is one Rex tab, even when its panes report different things.
use super::{
    activity::{TabActivity, focused_pane_label, tab_activity, tab_name_or, tab_word},
    activity_list::KnownTab,
    notify::NoteTarget,
    workspace::{HostId, Workspace},
};
use rex_rune::connection::activity::{ProgramState, TerminalProgress, time::Age};
use rex_rune::connection::perform::sanitize_text;
use std::{
    borrow::Cow,
    cmp::Ordering,
    time::{Duration, Instant},
};

const RUNNING_HOLD: Duration = Duration::from_secs(2);
const RUNNING_SHOWN: usize = 3;

/// In display order. Classification has a different order: a pause outranks a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    NeedsYou,
    Idle,
    Running,
    Paused,
    Done,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Idle => "Idle",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Done => "Done",
        }
    }

    fn reported(activity: &TabActivity) -> Self {
        use TerminalProgress::{Error, Indeterminate, Paused, Set};
        match (activity.state, activity.progress) {
            (ProgramState::Blocked | ProgramState::Error, _) | (_, Some(Error(_))) => {
                Self::NeedsYou
            }
            (_, Some(Paused(_))) => Self::Paused,
            (ProgramState::Working, _) | (_, Some(Set(_) | Indeterminate)) => Self::Running,
            (ProgramState::Done, _) => Self::Done,
            (ProgramState::Idle, _) => Self::Idle,
        }
    }

    // A bell, progress from another pane or a held state can put the tab in
    // a different section. Only credit the reporter for its own state.
    fn decided_by(self, state: ProgramState, unseen_done: bool) -> bool {
        match self {
            Self::NeedsYou => matches!(state, ProgramState::Blocked | ProgramState::Error),
            Self::Paused => false,
            Self::Running => state == ProgramState::Working && !unseen_done,
            Self::Done => state == ProgramState::Done,
            Self::Idle => state == ProgramState::Idle,
        }
    }
}

fn name_hint(raw: &str) -> Option<String> {
    let hint = sanitize_text(raw, 48);
    (!hint.is_empty()).then_some(hint)
}

/// A short gap between jobs shouldn't move the row away and back. Keep this on
/// the tab's existing epoch-scoped clock, independent of its Activity age.
#[derive(Clone, Copy)]
pub enum Run {
    Active,
    Until(Instant),
    Inactive,
}

impl Run {
    pub fn update(
        previous: Option<Self>,
        activity: &TabActivity,
        bell: bool,
        now: Instant,
    ) -> Self {
        if bell {
            return Self::Inactive;
        }
        match Section::reported(activity) {
            Section::Running => Self::Active,
            Section::NeedsYou | Section::Paused => Self::Inactive,
            Section::Idle | Section::Done => match previous {
                Some(Self::Active) => Self::Until(now + RUNNING_HOLD),
                Some(Self::Until(end)) if now < end => Self::Until(end),
                _ => Self::Inactive,
            },
        }
    }
}

pub struct Terminal<'a> {
    pub(super) tab: KnownTab<'a>,
    pub host_id: HostId,
    pub name: String,
    pub section: Section,
    pub focused: bool,
    pub muted: bool,
    pub word: Option<(Cow<'static, str>, u32)>,
    pub message: Option<String>,
    pub state: ProgramState,
    pub age: Option<Age>,
    pub icon: &'static super::program_icons::ProgramIcon,
}

pub(super) fn terminal_key(host: HostId, session: &str, window: &str) -> String {
    format!("terminal:{}:{}:{session}:{window}", host.0, session.len())
}

impl Terminal<'_> {
    pub fn target(&self) -> NoteTarget {
        NoteTarget {
            host: self.host_id,
            session: self.tab.session.session_id.clone(),
            window: Some(self.tab.id.to_owned()),
        }
    }

    pub fn key(&self) -> String {
        terminal_key(self.host_id, &self.tab.session.session_id, self.tab.id)
    }

    /// Never fold away the terminal with the keyboard.
    pub fn folded(&self, position: usize) -> bool {
        self.section == Section::Running && position >= RUNNING_SHOWN && !self.focused
    }

    fn order(&self, other: &Self) -> Ordering {
        self.section
            .cmp(&other.section)
            .then_with(|| match (self.age, other.age) {
                (Some(a), Some(b)) => b.cmp_start(a),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
    }
}

impl Workspace {
    pub(super) fn tab_has_focus(&self, host: usize, session: &str, id: &str) -> bool {
        if self.slots.in_workspace() {
            self.slot_ctx(Some(self.slots.focused)).is_some_and(|cx| {
                cx.host == host
                    && cx.session == Some(session)
                    && cx.window.and_then(|w| w.window_id.as_deref()) == Some(id)
            })
        } else {
            self.tab_in_front(host, session, id)
        }
    }

    fn terminal<'a>(&self, tab: KnownTab<'a>, now: Instant) -> Terminal<'a> {
        let host = &self.hosts[tab.host];
        let model = &host.model;
        let session = &tab.session.session_id;
        let id = tab.id;
        let activity = tab_activity(model, tab.window);
        let muted = self.tab_muted(tab.host, id);
        let shown = self.settings.notifications.show_in_tabs && !muted;
        let unseen = self.unseen_on(tab.host, id);
        let bell = self.bell_on(tab.host, id);
        let held = self
            .activity_times
            .get(&(host.id, id.to_owned()))
            .is_some_and(|t| {
                t.epoch == model.activity_epoch && matches!(t.run, Run::Until(end) if now < end)
            });
        let section = match Section::reported(&activity) {
            _ if !shown => Section::Idle,
            _ if bell => Section::NeedsYou,
            Section::Idle | Section::Done if held => Section::Running,
            Section::Idle if unseen => Section::Done,
            section => section,
        };
        // No clock for a latched completion whose program removed its record.
        let state = if unseen && activity.state == ProgramState::Idle {
            ProgramState::Done
        } else {
            activity.state
        };
        let age = shown
            .then(|| self.tab_clock(tab.host, session, id, state, now))
            .flatten();
        let word = match (section, activity.progress) {
            _ if !shown => None,
            // The heading already says Paused.
            (Section::Paused, Some(TerminalProgress::Paused(percent))) => {
                percent.map(|n| (Cow::Owned(format!("{n}%")), super::theme::warning()))
            }
            _ => tab_word(&activity, unseen, bell),
        };
        let name = tab_name_or(model, tab.window, self.generated_titles(), || {
            // Keep the location searchable even when several panes report the same app.
            let location = format!("{} tab {}", tab.session.label, tab.position);
            let hint = focused_pane_label(tab.window)
                .and_then(name_hint)
                .or_else(|| {
                    if !shown || !section.decided_by(activity.state, unseen) {
                        return None;
                    }
                    activity
                        .source
                        .as_deref()
                        .filter(|app| !app.contains(['/', '\\']))
                        .and_then(name_hint)
                        .filter(|app| !app.eq_ignore_ascii_case("shell"))
                });
            match hint {
                Some(hint) => format!("{hint} · {location}"),
                None => location,
            }
        });
        let focused = self.tab_has_focus(tab.host, session, id);
        Terminal {
            tab,
            host_id: host.id,
            name,
            section,
            focused,
            muted,
            word,
            state,
            age,
            icon: activity.icon(),
            message: activity.msg.filter(|_| shown),
        }
    }

    /// Stable sort keeps host, session and tab order for ties and unknown ages.
    pub fn terminals_by_state(&self, now: Instant) -> Vec<Terminal<'_>> {
        let mut rows: Vec<_> = self.known_tabs().map(|t| self.terminal(t, now)).collect();
        rows.sort_by(Terminal::order);
        rows
    }
}
