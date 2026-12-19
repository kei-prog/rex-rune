//! In By state, the sidebar eye switches from All Tabs to Activity: one row per pane with a
//! cached Rex program status, with no extra polling or server requests.
mod view;
pub(super) use view::list;

use super::{
    activity::{
        PaneProgram, blocks, deciding, default_pane_label, default_title, focused_block,
        tab_name_or,
    },
    activity_list::KnownTab,
    notify::NoteTarget,
    workspace::{HostId, Workspace},
};
use rex_rune::connection::{
    HostCommand, HostModel, PaneFocus,
    activity::{BlockedKind, ProgramState, StatusRecord, time::Age},
    perform::sanitize_text,
};
use rex_rune::settings::ActivityView;
use rexrs::api::session::{LayerBlock, Window};
use rune::Tx;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

fn report<'a>(model: &'a HostModel, block: &str) -> Option<&'a StatusRecord> {
    deciding(model.activity.get(block)?.values())
}

/// Priority sections in `DESIGN.md` order: Needs you, Error, Done, Working, Idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PrioritySection {
    NeedsYou,
    Error,
    Done,
    Working,
    Idle,
}

impl PrioritySection {
    pub(super) fn of(state: ProgramState) -> Self {
        match state {
            ProgramState::Blocked => Self::NeedsYou,
            ProgramState::Error => Self::Error,
            ProgramState::Done => Self::Done,
            ProgramState::Working => Self::Working,
            ProgramState::Idle => Self::Idle,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Error => "Error",
            Self::Done => "Done",
            Self::Working => "Working",
            Self::Idle => "Idle",
        }
    }
}

/// A split tab can have two independent completions; visiting one split must not acknowledge
/// its neighbour. Read-back baselines never mark a completion unread on their own.
#[derive(Default)]
pub(super) struct Results {
    epoch: u64,
    // Block -> reporter -> unread. A new reporter can finish while a previous reporter on this
    // pane is still Done. Ages are presentation only.
    done: HashMap<String, HashMap<String, bool>>,
}

#[derive(Clone, Debug)]
pub(super) struct Target {
    pub(super) tab: NoteTarget,
    pub(super) block: String,
    pub(super) epoch: u64,
    app: Option<String>,
}

pub(super) struct PendingFocus {
    pub(super) target: Target,
    pub(super) id: u64,
    pub(super) epoch: u64,
    pub(super) deadline: Option<Instant>,
}

pub(super) fn pane_key(host: HostId, epoch: u64, block: &str) -> String {
    format!("activity-pane:{}:{epoch}:{block}", host.0)
}

pub(super) struct Process {
    pub(super) target: Target,
    pub(super) host: usize,
    pub(super) name: String,
    pub(super) tab_name: Option<String>,
    pub(super) session: String,
    pub(super) message: Option<String>,
    pub(super) focused: bool,
    pub(super) muted: bool,
    pub(super) state: ProgramState,
    pub(super) kind: Option<BlockedKind>,
    pub(super) age: Option<Age>,
    pub(super) program: PaneProgram,
    pub(super) unread: bool,
}

impl Process {
    pub(super) fn same_session(&self, other: &Self) -> bool {
        self.host == other.host && self.target.tab.session == other.target.tab.session
    }

    pub(super) fn section(&self) -> PrioritySection {
        PrioritySection::of(self.state)
    }

    fn newest(&self, other: &Self) -> std::cmp::Ordering {
        match (self.age, other.age) {
            (Some(a), Some(b)) => b.cmp_start(a),
            (a, b) => b.is_some().cmp(&a.is_some()),
        }
    }

    fn priority(&self, other: &Self) -> std::cmp::Ordering {
        self.section()
            .cmp(&other.section())
            .then_with(|| self.newest(other))
    }
}

impl Results {
    pub(super) fn new(epoch: u64) -> Self {
        Self {
            epoch,
            ..Default::default()
        }
    }

    pub(super) fn track(
        &mut self,
        previous: &Self,
        model: &HostModel,
        window: &Window,
        seen: bool,
    ) {
        if !model.connected || model.activity.is_empty() {
            return;
        }
        let focused = if seen { focused_block(window) } else { None };
        for block in blocks(window) {
            let Some(records) = model.activity.get(block) else {
                continue;
            };
            let prior = previous
                .done
                .get(block)
                .filter(|_| previous.epoch == self.epoch);
            for (reporter, record) in records {
                if record.state != ProgramState::Done {
                    continue;
                }
                let unread = focused != Some(block)
                    && prior
                        .and_then(|reports| reports.get(reporter))
                        .copied()
                        .unwrap_or(record.live);
                self.done
                    .entry(block.into())
                    .or_default()
                    .insert(reporter.clone(), unread);
            }
        }
    }
}

impl Workspace {
    pub(super) fn visible_report<'a>(
        &self,
        model: &'a HostModel,
        block: &str,
    ) -> Option<&'a StatusRecord> {
        report(model, block).filter(|r| {
            !self.settings.interface.hide_idle_activity || r.state != ProgramState::Idle
        })
    }

    pub(super) fn active_activity_place(&self) -> Option<(String, usize)> {
        let cx = self.slot_ctx(self.slots.in_workspace().then_some(self.slots.focused))?;
        if !cx.model.connected || !self.host_visible_in_sidebar(cx.host) {
            return None;
        }
        let block = focused_block(cx.window?)?;
        self.visible_report(cx.model, block)?;
        Some((pane_key(cx.host_id, cx.model.activity_epoch, block), 0))
    }

    fn activity_titles(
        &self,
        tab: &KnownTab<'_>,
        pane: &LayerBlock,
        block: &str,
        record: &StatusRecord,
        fallback: &str,
        muted: bool,
    ) -> (String, Option<String>) {
        let model = &self.hosts[tab.host].model;
        let session = sanitize_text(&tab.session.label, 160);
        let mut tab_title = tab_name_or(model, tab.window, self.generated_titles(), || {
            format!("{session} tab {}", tab.position)
        });
        if tab_title.is_empty() {
            tab_title = fallback.to_owned();
        }
        // Keep the program's task or terminal title stable across tab renames, and honour an
        // explicit split label on that pane.
        let pane_label = pane.label.as_deref().filter(|_| !default_pane_label(pane));
        let shown = model.shown_title(block, self.generated_titles());
        let candidate = [
            record.title.as_deref().filter(|_| !muted),
            pane_label,
            shown.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(|s| sanitize_text(s, 160))
        .find(|s| !s.is_empty());
        match candidate {
            Some(title) if title != tab_title => {
                let show_tab = !default_title(tab.window) || blocks(tab.window).nth(1).is_some();
                (title, show_tab.then_some(tab_title))
            }
            _ => (tab_title, None),
        }
    }

    pub(super) fn activity_processes(&self) -> Vec<Process> {
        let mut rows = Vec::new();
        for tab in self.known_tabs() {
            if !self.host_visible_in_sidebar(tab.host) {
                continue;
            }
            let host = &self.hosts[tab.host];
            let session = &tab.session.session_id;
            let front = self.tab_has_focus(tab.host, session, tab.id);
            let focused = focused_block(tab.window).filter(|_| front);
            let muted = self.tab_muted(tab.host, tab.id);
            for pane in tab.window.layers.iter().flat_map(|l| &l.blocks) {
                let Some(block) = pane.block_id.as_deref() else {
                    continue;
                };
                let Some(record) = self.visible_report(&host.model, block) else {
                    continue;
                };
                let program = PaneProgram::of(&host.model, block);
                let icon = program.icon();
                let (name, tab_name) =
                    self.activity_titles(&tab, pane, block, record, icon.name, muted);
                let message = (!muted)
                    .then(|| {
                        record
                            .msg
                            .as_deref()?
                            .lines()
                            .next()
                            .map(|m| sanitize_text(m, 160))
                            .filter(|m| !m.is_empty())
                    })
                    .flatten();
                rows.push(Process {
                    target: Target {
                        tab: NoteTarget {
                            host: host.id,
                            session: session.clone(),
                            window: Some(tab.id.into()),
                        },
                        epoch: host.model.activity_epoch,
                        block: block.into(),
                        app: record.app.clone(),
                    },
                    host: tab.host,
                    name,
                    tab_name,
                    session: sanitize_text(&tab.session.label, 160),
                    message,
                    focused: focused == Some(block),
                    muted,
                    state: record.state,
                    kind: record.kind,
                    age: record.age.filter(|_| !muted),
                    program,
                    unread: !muted
                        && record.state == ProgramState::Done
                        && host
                            .pane_results
                            .done
                            .get(block)
                            .is_some_and(|reports| reports.values().any(|&unread| unread)),
                });
            }
        }
        // known_tabs already follows server session order. Sort within each session when
        // grouped by session, preserving server tab/pane order for ties.
        match self.settings.interface.activity_grouping {
            ActivityView::Session => {
                for session in rows.chunk_by_mut(Process::same_session) {
                    session.sort_by(Process::priority);
                }
            }
            ActivityView::Priority => rows.sort_by(Process::priority),
        }
        rows
    }

    fn activity_window(&self, target: &Target) -> Option<(usize, &Window)> {
        let index = self.host_index(target.tab.host)?;
        let model = &self.hosts[index].model;
        if !model.connected || model.activity_epoch != target.epoch {
            return None;
        }
        let window = model
            .views
            .get(&target.tab.session)?
            .windows
            .iter()
            .find(|w| w.window_id == target.tab.window && blocks(w).any(|b| b == target.block))?;
        Some((index, window))
    }

    pub(super) fn choose_activity_pane(&mut self, target: Target, tx: &mut Tx) {
        // A focus request already on the wire cannot be cancelled. A cached view of the old
        // split would falsely confirm a second click on that split.
        if self.navigation.pane_focus.is_some() {
            self.inform("Waiting for pane focus. Select the next pane when it finishes.");
            return;
        }
        if self.reporting_window(&target).is_none() {
            self.inform("That pane is no longer reporting activity.");
            return;
        }
        // A held shortcut or partial sequence belongs to the old pane.
        self.bindings.sequence.clear();
        for held in self.bindings.consumed.values_mut() {
            *held = true;
        }
        // A commit or cancellation during the wait has no terminal to clear.
        if let Some(term) = self.active_terminal_mut() {
            term.preedit.clear();
        }
        self.navigation.selecting_pane = true;
        self.choose_activity(target.tab.clone(), tx);
        self.navigation.selecting_pane = false;
        if let Some(pending) = self.navigation.pending.as_mut() {
            pending.pane = Some(target);
        } else {
            // Already on that tab (or focused in a workspace slot): focus the split directly.
            self.focus_activity_pane(target);
        }
    }

    /// Check the program before dispatch. Once focus is in flight, a program ending in the
    /// target shell does not tell us which split is focused.
    pub(super) fn reporting_window(&self, target: &Target) -> Option<usize> {
        let (index, _) = self.activity_window(target)?;
        (report(&self.hosts[index].model, &target.block)?.app == target.app).then_some(index)
    }

    fn activity_focus(&self, target: &Target) -> Option<(usize, bool)> {
        let (index, window) = self.activity_window(target)?;
        self.tab_has_focus(index, &target.tab.session, target.tab.window.as_deref()?)
            .then(|| {
                (
                    index,
                    window.focused_block_id.as_ref() == Some(&target.block),
                )
            })
    }

    pub(super) fn focus_activity_pane(&mut self, target: Target) {
        if self.reporting_window(&target).is_none() {
            self.inform("That pane is no longer reporting activity.");
            return;
        }
        if let Some((index, focused)) = self.activity_focus(&target) {
            if focused {
                self.track_activity(index);
                return;
            }
            let Some(window) = target.tab.window.clone() else {
                return;
            };
            self.navigation.serial += 1;
            let id = self.navigation.serial;
            let epoch = self.hosts[index].model.connection_epoch;
            let deadline = Instant::now() + Duration::from_secs(5);
            let command = HostCommand::FocusActivityPane(PaneFocus {
                id,
                epoch,
                deadline,
                window,
                session: target.tab.session.clone(),
                block: target.block.clone(),
            });
            if self.hosts[index].connection.commands.send(command).is_ok() {
                self.navigation.pane_focus = Some(PendingFocus {
                    target,
                    id,
                    epoch,
                    deadline: Some(deadline),
                });
            } else {
                self.notify("Host worker stopped. Restart Rex to reconnect.");
            }
        }
    }

    pub(super) fn observe_activity_focus(&mut self) {
        let Some(focus) = &self.navigation.pane_focus else {
            return;
        };
        let model = self
            .host_index(focus.target.tab.host)
            .map(|i| &self.hosts[i].model);
        if let Some(model) = model.filter(|m| m.connected && m.connection_epoch == focus.epoch) {
            // A cached layout, another tab visit or the end of a program cannot acknowledge
            // this command. Only its worker knows whether the call was sent.
            let Some((_, ok)) = model.pane_focus_result.filter(|(id, _)| *id == focus.id) else {
                return;
            };
            if !ok || matches!(self.activity_focus(&focus.target), Some((_, false))) {
                self.inform("Could not confirm pane focus. Check the selected pane before typing.");
            }
        }
        self.navigation.pane_focus = None;
    }
}
