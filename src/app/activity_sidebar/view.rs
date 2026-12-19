//! Sidebar Activity rows: 44 pt rows on the rail, no status dots, using DESIGN.md's state
//! words, program glyphs and current-row fill.
use super::{Process, Workspace, pane_key, sanitize_text};
use crate::app::{
    activity::blocked_word,
    activity_list::elapsed,
    panel::Intent,
    sidebar::{self, host_header},
    tab_icons,
    tabs::{TabAction, muted_mark, target_ring},
    terminal_list,
    theme::*,
    widgets::glyph,
};
use rex_rune::{connection::activity::ProgramState, settings::ActivityView};
use rune::{Cursor, El, PointerButton, Tx, col, row, text};
use std::{borrow::Cow, time::Instant};

const ROW_HEIGHT: f32 = 44.;
const GAP: f32 = 2.;
const BETWEEN: f32 = 12.;

impl Process {
    fn state_word(&self, by_session: bool) -> Option<(Cow<'static, str>, u32)> {
        match self.state {
            ProgramState::Blocked => Some((Cow::Borrowed(blocked_word(self.kind)), warning())),
            ProgramState::Error => Some((Cow::Borrowed("Error"), danger())),
            ProgramState::Done if self.unread => Some((Cow::Borrowed("Done"), accent())),
            ProgramState::Done if by_session => Some((Cow::Borrowed("Done"), muted_on_rail())),
            ProgramState::Working if by_session => {
                Some((Cow::Borrowed("Working"), muted_on_rail()))
            }
            ProgramState::Idle if by_session => Some((Cow::Borrowed("Idle"), muted_on_rail())),
            _ => None,
        }
    }

    fn spoken_state(&self) -> &'static str {
        match self.state {
            ProgramState::Blocked => blocked_word(self.kind),
            ProgramState::Error => "Error",
            ProgramState::Done => "Done",
            ProgramState::Working => "Working",
            ProgramState::Idle => "Idle",
        }
    }

    fn second_line(&self, s: &Workspace, by_session: bool) -> String {
        let host = sanitize_text(&s.settings.hosts[self.host].label, 160);
        let mut parts: Vec<&str> = Vec::new();
        if let Some(tab) = self.tab_name.as_deref() {
            parts.push(tab);
        }
        if !by_session {
            let matches_tab = self.tab_name.as_deref() == Some(self.session.as_str());
            if !matches_tab && self.session != self.name {
                parts.push(&self.session);
            }
            parts.push(&host);
        }
        if let Some(msg) = self.message.as_deref() {
            parts.push(msg);
        }
        if parts.is_empty() {
            self.program.icon().name.to_owned()
        } else {
            parts.join(" · ")
        }
    }

    fn item(&self, s: &Workspace, now: Instant, place: [usize; 3], viewport: [f32; 4]) -> El {
        let by_session = s.settings.interface.activity_grouping == ActivityView::Session;
        let key = pane_key(self.target.tab.host, self.target.epoch, &self.target.block);
        let active = self.focused;
        let bright = active
            || matches!(self.state, ProgramState::Blocked | ProgramState::Error)
            || (self.state == ProgramState::Done && self.unread);
        let count = s.settings.interface.tab_icon_count.min(1);
        let icons = tab_icons::icons_of(std::slice::from_ref(&self.program), count);
        let indent = tab_icons::leading_width(icons.len());
        let word = (!self.muted).then(|| self.state_word(by_session)).flatten();

        let mut first = tab_icons::append(
            row().h(16.).gap(8.).center_y(),
            &format!("{key}:icon"),
            &icons,
            active,
            &s.settings.interface,
            1.,
        )
        .child(
            text(self.name.clone())
                .key(format!("{key}:name"))
                .font(if active { medium(12.5) } else { ui(12.5) })
                .color(rgb(if bright { ink() } else { muted_on_rail() }))
                .truncate()
                .help_when_truncated(self.name.clone())
                .grow(1.)
                .min_w(0.),
        );
        if let Some((word, tone)) = &word {
            first = first.child(
                text(word.to_string())
                    .key(format!("{key}:word"))
                    .font(medium(10.5))
                    .color(rgb(activity_ink(*tone, muted_on_rail()))),
            );
        }
        if self.muted
            && let Some(window) = self.target.tab.window.as_deref()
        {
            first = first.child(muted_mark(window).key(format!("{key}:muted")));
        }

        let line = self.second_line(s, by_session);
        let mut second = row().h(13.).pl(indent).gap(8.).center_y().child(
            text(line.clone())
                .font(ui(11.))
                .color(rgb(muted_on_rail()))
                .truncate()
                .help_when_truncated(line.clone())
                .grow(1.)
                .min_w(0.),
        );
        if let Some(age) = self.age {
            let time = elapsed(age, self.state, now);
            second = second.child(
                text(time.text)
                    .help(time.label)
                    .font(ui(11.))
                    .color(rgb(muted_on_rail())),
            );
        }

        let host = sanitize_text(&s.settings.hosts[self.host].label, 160);
        let label = format!(
            "{} · {} · {host} · {}",
            self.name,
            self.session,
            if self.muted {
                "Muted"
            } else {
                self.spoken_state()
            }
        );
        let target = self.target.clone();
        let rename = target.clone();
        let menu = target.clone();
        let mut item = col()
            .key(key.clone())
            .role("tab")
            .focus_selected(active)
            .label(label.clone())
            .help(label)
            .h(ROW_HEIGHT)
            .px(10.)
            .pt(6.)
            .gap(3.)
            .radius(8.)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .preserve_focus_on_press(true)
            .tab_index(-1)
            .pointer_buttons([PointerButton::Middle])
            .motion(STILL)
            .frame_motion(STILL)
            .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                if tx.button() == PointerButton::Middle {
                    if let Some(host) = s.reporting_window(&target)
                        && let Some(window) = target.tab.window.as_deref()
                        && let Some(tab) = s.tab_target(host, &target.tab.session, window)
                    {
                        s.perform(Intent::Window(tab, TabAction::Close), tx);
                    }
                } else {
                    s.choose_activity_pane(target.clone(), tx);
                    tx.blur();
                }
            })
            .on_double_press(move |s: &mut Workspace, tx: &mut Tx| {
                if let Some(host) = s.reporting_window(&rename)
                    && let Some(window) = rename.tab.window.as_deref()
                    && let Some(tab) = s.tab_target(host, &rename.tab.session, window)
                {
                    s.perform(Intent::Window(tab, TabAction::Rename), tx);
                }
            })
            .on_secondary_press(move |s: &mut Workspace, p, _| {
                if let Some(host) = s.reporting_window(&menu)
                    && let Some(window) = menu.tab.window.as_deref()
                {
                    s.tab_menu(host, &menu.tab.session, window, (p.x, p.y));
                }
            });
        if let Some(window) = self.target.tab.window.as_deref()
            && s.tab_targeted(self.host, window)
        {
            item = item.child(target_ring(window, 8.).key(format!("{key}:target")));
        } else if active {
            item = item.child(sidebar::current_fill("sidebar-current"));
            // An ordinary scroll changes the rect but leaves the row's place alone.
            // Follow a regroup only when the person could see the row before it moved.
            let row_key = key.clone();
            item = item.on_layout_tx(move |s: &mut Workspace, [_, y, _, h], tx| {
                let top = viewport[1];
                let visible = y + h > top && y < top + viewport[3];
                let previous = s
                    .followed_activity
                    .replace((row_key.clone(), place, visible));
                if !visible
                    && previous
                        .is_some_and(|(prev, old, seen)| seen && prev == row_key && old != place)
                {
                    tx.scroll_into_view(row_key.clone());
                } else {
                    tx.live_only();
                }
            });
        } else {
            item = item.hover(tint(0.06));
        }
        item.child(first).child(second)
    }
}

fn session_header(s: &Workspace, section: &[Process]) -> El {
    let p = &section[0];
    let label = if s.hosts.len() > 1 {
        format!(
            "{} · {}",
            p.session,
            sanitize_text(&s.settings.hosts[p.host].label, 160)
        )
    } else {
        p.session.clone()
    };
    let mut line = row()
        .h(28.)
        .pt(1.)
        .px(10.)
        .gap(6.)
        .center_y()
        .child(glyph(s.host_icon(p.host), 13., rgb(muted_on_rail())))
        .child(
            text(label.clone())
                .font(medium(11.5))
                .color(rgb(muted_on_rail()))
                .truncate()
                .help_when_truncated(label)
                .grow(1.)
                .min_w(0.)
                .shrink(),
        )
        .child(
            text(section.len().to_string())
                .font(medium(10.5))
                .color(rgb(muted_on_rail())),
        );
    line = line.motion(STILL);
    line
}

pub(in crate::app) fn list(s: &Workspace, mut list: El, viewport: [f32; 4]) -> (El, usize, usize) {
    let prefs = &s.settings.interface;
    let rows = s.activity_processes();
    let by_session = prefs.activity_grouping == ActivityView::Session;
    let hidden = (0..s.hosts.len())
        .filter(|&i| !s.host_visible_in_sidebar(i))
        .count();
    let now = Instant::now();
    list = list.instant_changes();
    if rows.is_empty() && s.activity_coverage().is_empty() {
        list = list.child(
            text(if prefs.hide_idle_activity {
                "No activity to show. Idle tabs are hidden."
            } else {
                "No panes are reporting activity."
            })
            .key("activity-empty")
            .mx(10.)
            .mt(8.)
            .mb(BETWEEN)
            .font(ui(12.))
            .color(rgb(muted_on_rail()))
            .wrap(),
        );
    }
    for (i, section) in rows
        .chunk_by(|a, b| {
            if by_session {
                a.same_session(b)
            } else {
                a.section() == b.section()
            }
        })
        .enumerate()
    {
        let p = &section[0];
        let (group_key, heading) = if by_session {
            (
                format!(
                    "activity-session:{}:{}",
                    p.target.tab.host.0, p.target.tab.session
                ),
                session_header(s, section),
            )
        } else {
            let label = p.section().label();
            (
                format!("activity-section:{label}"),
                terminal_list::header(label, Some(section.len())),
            )
        };
        let mut group = col().key(group_key).gap(GAP).child(heading);
        for (index, process) in section.iter().enumerate() {
            let place = [i, index, process.section() as usize];
            group = group.child(process.item(s, now, place, viewport));
        }
        list = list.child(group.pb(BETWEEN));
    }
    // Disconnected hosts have no cached activity rows to supply a Retry control.
    let offline: Vec<usize> = (0..s.hosts.len())
        .filter(|&i| !s.hosts[i].model.connected && s.host_visible_in_sidebar(i) && !s.first_run())
        .collect();
    if !offline.is_empty() {
        let mut machines = col()
            .key("machines")
            .gap(2.)
            .child(terminal_list::header("Machines", None));
        for index in offline {
            machines = machines.child(host_header(s, index, None));
        }
        list = list.child(machines.pb(BETWEEN));
    }
    (list, hidden, rows.len())
}
