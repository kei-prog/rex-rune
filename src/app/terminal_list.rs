//! By state: a sorted rail and a global finder over the same terminal rows.
use super::{
    activity::tab_programs,
    activity_list::{Presentation, elapsed},
    matching,
    panel::{Entry, Intent, PanelKind},
    sidebar::{self, host_header},
    tab_icons,
    tabs::{TabAction, muted_mark, number_digits, number_width, tab_number, target_ring},
    terminals::{Run, Section, Terminal},
    theme::*,
    workspace::Workspace,
};
use rex_rune::connection::perform::sanitize_text;
use rune::{Cursor, El, PointerButton, Tx, col, row, text};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct List {
    expanded: bool,
    deadline: Option<Instant>,
}

impl Workspace {
    /// One wake while visible: the next hold to end, or a minute for elapsed labels.
    pub(super) fn poll_terminal_list(&mut self, now: Instant) -> (bool, Option<Duration>) {
        let finding = self
            .panel
            .as_ref()
            .is_some_and(|p| matches!(p.kind, PanelKind::Terminals));
        let activity = self.activity_sidebar();
        let terminals = finding || (self.by_state() && !activity);
        if !terminals && !activity {
            self.terminal_list.deadline = None;
            return (false, None);
        }
        let deadline = &mut self.terminal_list.deadline;
        let redraw = deadline.is_some_and(|end| end <= now);
        let minute = now + Duration::from_secs(60);
        let mut next = deadline.filter(|end| *end > now).unwrap_or(minute);
        if terminals {
            for t in self.activity_times.values() {
                if let Run::Until(end) = t.run
                    && end > now
                {
                    next = next.min(end);
                }
            }
        }
        *deadline = Some(next);
        if finding && redraw {
            // A hold expiring can move a row without any host wake.
            self.restore_row_selection();
        }
        (redraw, Some(next - now))
    }

    pub fn switch_session_help(&self) -> String {
        if self.by_state() {
            "Switch session".into()
        } else {
            self.shortcut_help("Switch session", "session.switch")
        }
    }

    /// The sidebar's search chip, the effective session.switch key and its Commands row.
    pub fn switch_or_find(&mut self) {
        if !self.by_state() {
            self.picker(true);
            return;
        }
        self.open_panel(
            PanelKind::Terminals,
            "Find a terminal",
            &[("", "Find a terminal…", "")],
        );
    }

    /// Search even folded terminals and hosts hidden by the sidebar filter.
    pub fn terminal_entries(&self, query: &str) -> Vec<Entry> {
        let now = Instant::now();
        let rows = self
            .terminals_by_state(now)
            .into_iter()
            .filter_map(|t| {
                let place = second_line(self, &t);
                let id = t.key();
                let action = Intent::ActivityTab(t.target());
                let (word, tone) = t.word.unzip();
                let mut entry =
                    Entry::new(t.name, word.unwrap_or_default(), t.section.label(), action);
                let rank = matching::label_or_fields(query, &mut entry, &place)?;
                entry.id = Some(id.into());
                entry.current = t.focused;
                entry.activity = Some(Presentation {
                    icon: t.icon,
                    place,
                    tone: tone.unwrap_or_else(muted),
                    elapsed: t.age.map(|age| elapsed(age, t.state, now)),
                });
                Some((entry, rank))
            })
            .collect();
        matching::rank_in_groups(rows)
    }
}

const HEADER: f32 = 28.;
const TERMINAL: f32 = 44.;
const GAP: f32 = 2.;
const BETWEEN: f32 = 12.;

fn filtered_rows(s: &Workspace, now: Instant) -> (Vec<Terminal<'_>>, usize) {
    let mut rows = s.terminals_by_state(now);
    let total = rows.len();
    rows.retain(|t| s.host_visible_in_sidebar(t.tab.host));
    if s.settings.interface.hide_idle_tabs {
        rows.retain(|t| t.section != Section::Idle || t.focused);
    }
    let footer_total = if s.settings.interface.hide_idle_tabs {
        rows.len()
    } else {
        total
    };
    (rows, footer_total)
}

/// Only the rows currently exposed by the filter and the Running section count
/// as explicit destinations in a session the user has never opened.
pub(super) fn listed_tabs(s: &Workspace) -> std::collections::HashSet<(usize, &str, &str)> {
    let (rows, _) = filtered_rows(s, Instant::now());
    let mut tabs = std::collections::HashSet::new();
    for section in rows.chunk_by(|a, b| a.section == b.section) {
        for (i, t) in section.iter().enumerate() {
            if s.terminal_list.expanded || !t.folded(i) {
                tabs.insert((t.tab.host, t.tab.session.session_id.as_str(), t.tab.id));
            }
        }
    }
    tabs
}

/// Append to the existing scroller after Workspaces. Counts include folded rows.
pub fn list(s: &Workspace, mut list: El) -> (El, usize, usize) {
    let now = Instant::now();
    let (rows, total) = filtered_rows(s, now);
    let mut counts = vec![0; s.hosts.len()];
    for section in rows.chunk_by(|a, b| a.section == b.section) {
        let label = section[0].section.label();
        let mut group = col()
            .key(format!("terminal-section:{label}"))
            .gap(GAP)
            .child(header(label, Some(section.len())));
        let mut foldable = false;
        for (i, t) in section.iter().enumerate() {
            counts[t.tab.host] += 1;
            if t.folded(i) {
                foldable = true;
                if !s.terminal_list.expanded {
                    continue;
                }
            }
            group = group.child(terminal_row(s, t, now));
        }
        if foldable {
            group = group.child(show_all(s.terminal_list.expanded));
        }
        list = list.child(group.pb(BETWEEN));
    }
    let mut machines = col()
        .key("machines")
        .gap(2.)
        .child(header("Machines", None));
    let mut hidden = 0;
    for (index, count) in counts.into_iter().enumerate() {
        if s.host_visible_in_sidebar(index) {
            machines = machines.child(host_header(s, index, Some(count)));
        } else {
            hidden += 1;
        }
    }
    (list.child(machines.pb(BETWEEN)), hidden, total)
}

pub(super) fn header(label: &'static str, count: Option<usize>) -> El {
    row()
        .h(HEADER)
        .pt(1.)
        .px(10.)
        .gap(8.)
        .center_y()
        .child(
            text(label)
                .font(label_caps())
                .text_case(rune::TextCase::Uppercase)
                .color(rgb(muted_on_rail()))
                .truncate()
                .grow(1.)
                .shrink(),
        )
        .children(count.map(|n| {
            text(n.to_string())
                .font(medium(10.5))
                .color(rgb(muted_on_rail()))
        }))
}

fn show_all(expanded: bool) -> El {
    let label = if expanded { "Show less" } else { "Show all" };
    row()
        .key("terminals-show-all")
        .role("button")
        .label(if expanded {
            "Show fewer running"
        } else {
            "Show all running"
        })
        .h(HEADER)
        .px(10.)
        .center_y()
        .radius(8.)
        .continuous_corners()
        .hover(tint(0.05))
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .on_press(|s: &mut Workspace, tx: &mut Tx| {
            s.terminal_list.expanded = !s.terminal_list.expanded;
            tx.blur();
        })
        .child(text(label).font(ui(12.)).color(rgb(muted_on_rail())))
}

/// The same line is displayed and searched. A multiline report contributes
/// only the part the user can see.
fn second_line(s: &Workspace, t: &Terminal<'_>) -> String {
    let machine = sanitize_text(&s.settings.hosts[t.tab.host].label, 160);
    let session = sanitize_text(&t.tab.session.label, 160);
    let mut line = if session == t.name {
        machine
    } else {
        format!("{session} · {machine}")
    };
    if let Some(message) = t
        .message
        .as_deref()
        .and_then(|m| m.lines().next())
        .map(|m| sanitize_text(m, 160))
        .filter(|m| !m.is_empty())
    {
        line.push_str(" · ");
        line.push_str(&message);
    }
    line
}

fn terminal_row(s: &Workspace, t: &Terminal<'_>, now: Instant) -> El {
    let key = t.key();
    let host = t.tab.host;
    let window = t.tab.id;
    let model = &s.hosts[host].model;
    let active = t.focused;
    let bright = active || !matches!(t.section, Section::Running | Section::Done);
    let mut first = row().h(16.).gap(8.).center_y();
    let mut indent = 0.;
    if s.settings.interface.tab_numbers {
        let digits = number_digits(model.views[&t.tab.session.session_id].windows.len());
        first = first.child(tab_number(
            format!("{key}:number"),
            t.tab.position,
            Some(digits),
        ));
        indent = number_width(digits) + 8.;
    }
    // At the rail's minimum width give up extra icons before the word or the name.
    let mark = if let Some((word, _)) = &t.word {
        rune::text::measure(word, &[], medium(10.5), None).0 + 8.
    } else if t.muted {
        22.
    } else {
        0.
    };
    let room = sidebar::width(s) - 16. - 20. - indent - mark - 40.;
    let count = s
        .settings
        .interface
        .tab_icon_count
        .min((room / tab_icons::leading_width(1)) as u8);
    let icons = tab_icons::icons_of(&tab_programs(model, t.tab.window), count);
    indent += tab_icons::leading_width(icons.len());
    first = tab_icons::append(
        first,
        &format!("{key}:icon"),
        &icons,
        active,
        &s.settings.interface,
        1.,
    )
    .child(
        text(t.name.clone())
            .key(format!("{key}:name"))
            .font(if active { medium(12.5) } else { ui(12.5) })
            .color(rgb(if bright { ink() } else { muted_on_rail() }))
            .truncate()
            .help_when_truncated(t.name.clone())
            .grow(1.)
            .min_w(0.),
    );
    if let Some((word, tone)) = &t.word {
        first = first.child(
            text(word.to_string())
                .font(medium(10.5))
                .color(rgb(activity_ink(*tone, muted_on_rail()))),
        );
    }
    if t.muted {
        first = first.child(muted_mark(window));
    }
    let line = second_line(s, t);
    let mut second = row().h(13.).pl(indent).gap(8.).center_y().child(
        text(line.clone())
            .font(ui(11.))
            .color(rgb(muted_on_rail()))
            .truncate()
            .help_when_truncated(line.clone())
            .grow(1.)
            .min_w(0.),
    );
    if let Some(age) = t.age {
        let time = elapsed(age, t.state, now);
        // The tooltip distinguishes a read-back age without crowding the machine out.
        second = second.child(
            text(time.text.trim_start_matches("reported ").to_owned())
                .help(time.label)
                .font(ui(11.))
                .color(rgb(muted_on_rail())),
        );
    }
    let label = format!("{} · {line}", t.name);
    let label = match &t.word {
        Some((word, _)) => format!("{label} · {word}"),
        None if t.muted => format!("{label} · Muted"),
        None => label,
    };
    let target = t.target();
    let rename = target.clone();
    let menu = target.clone();
    let mut row = col()
        .key(key)
        .role("tab")
        .focus_selected(active)
        .label(label)
        .h(TERMINAL)
        .px(10.)
        .pt(6.)
        .gap(3.)
        .radius(8.)
        .continuous_corners()
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .pointer_buttons([PointerButton::Middle])
        .on_press(move |s: &mut Workspace, tx: &mut Tx| {
            if tx.button() == PointerButton::Middle {
                if let Some(tab) = s.known_terminal_target(&target) {
                    s.perform(Intent::Window(tab, TabAction::Close), tx);
                }
            } else {
                s.choose_activity(target.clone(), tx);
                tx.blur();
            }
        })
        .on_double_press(move |s: &mut Workspace, tx: &mut Tx| {
            if let Some(tab) = s.known_terminal_target(&rename) {
                s.perform(Intent::Window(tab, TabAction::Rename), tx);
            }
        })
        .on_secondary_press(move |s: &mut Workspace, p, _| {
            if let Some(tab) = s.known_terminal_target(&menu) {
                s.tab_menu(tab.host, &tab.session, &tab.window, (p.x, p.y));
            }
        });
    if s.tab_targeted(host, window) {
        row = row.child(target_ring(window, 8.));
    } else if active {
        row = row.child(sidebar::current_fill("sidebar-current"));
    } else {
        row = row.hover(tint(0.06));
    }
    row.child(first).child(second)
}

impl Workspace {
    fn known_terminal_target(
        &self,
        target: &super::notify::NoteTarget,
    ) -> Option<super::tabs::TabTarget> {
        let host = self.host_index(target.host)?;
        if !self.hosts[host].model.connected {
            return None;
        }
        self.tab_target(host, &target.session, target.window.as_deref()?)
    }
}
