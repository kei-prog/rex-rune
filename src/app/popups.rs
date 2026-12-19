//! List popups: the session switcher, the host step, Commands and the pane and tab menus. No scrim;
//! an outside press dismisses and is consumed.
use super::{
    commands::Run,
    drag,
    input::{list_key, rename_key},
    keycaps::keycap,
    panel::{Intent, PaneAction, PanelKind},
    theme::*,
    widgets::{
        CHEVRON_COLUMN, Row, SEPARATOR, actions_room, glyph, list_row, row_action, separator,
    },
    workspace::Workspace,
};
use rex_rune::slots::SplitAxis;
use rune::{El, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::TextInput;

const HEADER: f32 = 26.;
/// Commands shows about this many rows and scrolls to the rest, whatever the window's height.
const COMMAND_ROWS: f32 = 13.;

#[derive(Clone)]
enum Hidden {
    Session,
    Offline(String),
    /// A command under its group's heading: the group's name, and where the bottom of that
    /// heading is in the list.
    Command(String, f32),
    Other,
}

/// What Commands says is below the fold, whose bottom edge is `bottom` in the list: the
/// groups still to come, in order. A group whose heading is already on screen (or above) is
/// not below, though its last rows may be: it is named only when nothing else is.
fn groups_below(hidden: &[&Hidden], bottom: f32) -> String {
    let mut groups: Vec<&str> = Vec::new();
    let mut started = None;
    for row in hidden {
        let Hidden::Command(group, heading) = row else {
            continue;
        };
        if *heading <= bottom + 1. {
            started = Some(group.as_str());
        } else if groups.last() != Some(&group.as_str()) {
            groups.push(group);
        }
    }
    match (groups.is_empty(), started) {
        (false, _) => format!("More below: {}", groups.join(" · ")),
        (true, Some(group)) => format!("More {group} commands below"),
        (true, None) => "More results below".into(),
    }
}

/// A group's heading: its words in small capitals, and `name`, the part of it someone chose
/// (a host, a session, a tab), in the case they gave it. The name gives way first.
fn heading_words(group: &str, name: Option<&str>) -> El {
    let caps = |words: &str| {
        text(words.to_owned())
            .font(label_caps())
            .text_case(rune::TextCase::Uppercase)
            .color(rgb(muted_on_popover()))
    };
    let words = row()
        .role("heading")
        .label(group.to_owned())
        .gap(4.)
        .center_y()
        .grow(1.)
        .shrink()
        .min_w(0.);
    let Some((at, name)) = name
        .filter(|name| !name.is_empty())
        .and_then(|name| Some((group.find(name)?, name)))
    else {
        return words.child(caps(group).truncate().shrink());
    };
    let (before, after) = (
        group[..at].trim_end(),
        group[at + name.len()..].trim_start(),
    );
    words
        .children((!before.is_empty()).then(|| caps(before)))
        .child(
            text(name.to_owned())
                .font(medium(11.))
                .color(rgb(muted_on_popover()))
                .truncate()
                .shrink()
                .help_when_truncated(group.to_owned()),
        )
        .children((!after.is_empty()).then(|| caps(after)))
}

/// A transparent full-window layer that eats presses outside the popup and closes it.
/// The window-sized layer menus and dialogs open in, mounted even while empty. A surface that
/// mounts with the layer rides the layer's fade, which composites offscreen, so its backdrop
/// blur would see an empty layer until the fade fully settled, and then snap on.
pub fn overlay() -> El {
    el().key("overlay")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
}

pub(super) fn dismiss_layer() -> El {
    el().key("popup-dismiss")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .preserve_focus_on_press(true)
        .on_press(|s: &mut Workspace, tx: &mut Tx| dismiss(s, tx))
        .on_secondary_press(|s: &mut Workspace, _, tx| dismiss(s, tx))
}

/// Measure in both row styles so moving selection never clips an option.
fn row_text_width(label: &str) -> f32 {
    rune::text::measure(label, &[], medium(13.), None)
        .0
        .max(rune::text::measure(label, &[], ui(13.), None).0)
}

// Surface insets, scrollbar and row padding.
const LIST_ROW_CHROME: f32 = 10. + 4. + 18.;
/// A little room past the measured text, so rounding never cuts the last character.
const LIST_LABEL_ROOM: f32 = 2.;

fn hairline() -> El {
    el().h(1.).mx(9.).fill(border_subtle())
}

/// Rune's rounded clip also masks the element's shadow. Keep the shadow and
/// focus on the outer frame, the padding and clip on its contents.
pub(super) fn popup_frame(frame: El, content: El) -> El {
    glass(frame.preserve_focus_on_press(true), 12., true)
        .transition(pop_in())
        .child(
            content
                .w_full()
                .padding(5.)
                .gap(1.)
                .radius(12.)
                .continuous_corners()
                .clip_rounded(12.),
        )
}

fn submenu(action: &Intent) -> bool {
    matches!(action, Intent::LayerMenu(_) | Intent::AddToWorkspaceMenu(_))
}

/// A press outside a list closes it; one opened from a Settings control goes back to Settings.
fn dismiss(s: &mut Workspace, tx: &mut Tx) {
    if s.panel
        .as_ref()
        .is_some_and(|p| super::settings_kit::under(p).is_some())
    {
        s.cancel_panel(tx)
    } else {
        s.close_panel(tx)
    }
}

/// How far a list opened from a control sits from it.
pub(super) const CONTROL_GAP: f32 = 4.;

/// The captured pane's outline, in window points, above any scrim and below the panel.
pub fn target_outline(s: &Workspace) -> Option<El> {
    let panel = s.panel.as_ref()?;
    // A session's menu, rename or confirm outlines its sidebar row instead.
    if panel.session.is_some() {
        return None;
    }
    if !matches!(
        panel.kind,
        PanelKind::Pane
            | PanelKind::Layer
            | PanelKind::Form(super::panel::Form::RenamePane(_))
            | PanelKind::Download(_)
            | PanelKind::Directory(_)
            | PanelKind::Confirm { .. }
    ) {
        return None;
    }
    let target = panel.target.as_ref()?;
    let current = s.model().window()?;
    let placement = rex_rune::layout::placements(current, None)
        .0
        .into_iter()
        .find(|p| p.block == target.block)?;
    let [ax, ay, aw, ah] = s.area;
    let bleed = super::pane_header::placement_full_bleed(s, current, &placement);
    let [x, y, w, h] = if bleed {
        [0., 0., aw, ah]
    } else {
        super::panes::placement_rect(s, s.area, current, &placement)
    };
    let radius = if rex_rune::layers::floating(&current.layers[placement.layer_index]) {
        super::floating_drag::radius(s)
    } else if bleed
        || super::panes::flush(s, current, placement.layer_index)
        || s.settings.pane_density == rex_rune::settings::PaneDensity::Compact
    {
        0.
    } else {
        CARD_RADIUS
    };
    Some(
        el().key("target-outline")
            .absolute(ax + x, ay + y)
            .size(w, h)
            .radius(radius)
            .continuous_corners()
            .border(1.5, rgb(accent())),
    )
}

/// The Activity list's grouping, as two small text choices: the current one marked, the
/// other a press away. Tab switches them from the filter, and a press never takes its focus.
fn activity_view(s: &Workspace) -> El {
    use rex_rune::settings::ActivityView;
    let view = s.settings.activity_view;
    let choice = |key: &str, label: &str, target: ActivityView| {
        let on = view == target;
        let mut cell = row()
            .key(key.to_owned())
            .role("radio")
            .label(label.to_owned())
            .help(format!("{label} · Tab"))
            .focus_selected(on)
            .h(28.)
            .px(7.)
            .center()
            .radius(6.)
            .continuous_corners()
            .hover_group()
            .preserve_focus_on_press(true)
            .tab_index(-1)
            .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                s.set_activity_view(target);
                tx.instant();
            });
        let mut word = text(label.to_owned())
            .font(if on { medium(11.) } else { ui(11.) })
            .color(rgb(if on { ink() } else { muted_on_popover() }));
        if on {
            cell = cell.fill(tint(0.09));
        } else {
            word = word.group_color(rgb(ink()));
            cell = cell.cursor(rune::Cursor::Pointer).hover(tint(0.05));
        }
        cell.child(word)
    };
    row()
        .key("activity-view")
        .role("radiogroup")
        .label("Group activity")
        .center_y()
        .gap(2.)
        .child(
            el().key("activity-view-divider")
                .size(1., 16.)
                .mx(5.)
                .fill(border_strong())
                .inert(),
        )
        .mr(4.)
        .child(choice(
            "activity-view-priority",
            "By priority",
            ActivityView::Priority,
        ))
        .child(choice(
            "activity-view-session",
            "By session",
            ActivityView::Session,
        ))
}

fn terminal_swatch(s: &Workspace, choice: &rex_rune::settings::TerminalThemeChoice) -> El {
    use rex_rune::settings::TerminalThemeChoice::*;
    match choice {
        FollowChrome => swatch(&s.chrome.active_theme(&s.settings).palette),
        Named(id) => {
            if let Some(builtin) = rex_rune::terminal_theme::builtin(id) {
                swatch(&builtin.palette)
            } else if let Some(&[bg, accent]) = s.theme_swatches.get(id) {
                swatch_pair(bg, accent)
            } else {
                el().size(24., 14.)
            }
        }
        // The server's colours are unknown. Keep the labels aligned.
        RexDefault => el().size(24., 14.),
        // A remote server's actual colours are unknown. Reserve the same column.
        FollowServer => el().size(24., 14.),
    }
}

pub fn list_popup(s: &Workspace, viewport: [f32; 2]) -> El {
    let palette = palette();
    let k = palette.kit();
    let panel = s.panel.as_ref().expect("list panel");
    let sessions = matches!(panel.kind, PanelKind::Picker(true) | PanelKind::Hosts(_));
    let pane = panel.is_context_menu();
    let entries = s.entries();
    let nested = pane && entries.iter().any(|entry| submenu(&entry.action));
    let commands = matches!(panel.kind, PanelKind::Picker(false));
    let moving = matches!(panel.kind, PanelKind::MovePane);
    let host_picker = matches!(panel.kind, PanelKind::SwitchHost | PanelKind::Hosts(_));
    let search_focused = panel.inputs.first().is_some_and(|input| input.focused);
    let host_filter = matches!(panel.kind, PanelKind::HostFilter);
    let activity = matches!(panel.kind, PanelKind::Activity);
    let terminals = matches!(panel.kind, PanelKind::Terminals);
    let coverage = (activity || terminals)
        .then(|| s.activity_coverage())
        .filter(|line| !line.is_empty());
    let ports = matches!(panel.kind, PanelKind::Ports(_)).then(|| s.ports_coverage());
    let resume = s
        .program_resume_target()
        .map(|target| s.program_resume_coverage(target));
    let inspector = ports.is_some() || resume.is_some();
    // The values of one setting: a short list with the current one checked.
    let themes = matches!(panel.kind, PanelKind::Chromes(_) | PanelKind::Themes);
    let values = themes || matches!(panel.kind, PanelKind::Choice(_));
    // Lists that mark the current value keep the check's column on every row, so names align.
    let checks = values || matches!(panel.kind, PanelKind::SshAgents);
    let [vw, vh] = viewport;
    // The control a Settings popup button opened this list from, `[x, y, w, h]` where layout
    // put it: the list goes right under it, or right above when there is more room there.
    // Include the page's scroll so choices stay beside a row reached by scrolling/search.
    let control = panel
        .anchor_to
        .as_deref()
        .and_then(rune::memo::window_layout);
    let room = control.map(|[_, y, _, h]| {
        let below = vh - (y + h + CONTROL_GAP) - 8.;
        let above = y - CONTROL_GAP - 8.;
        (below, above)
    });
    // Add host: machines in columns, each name whole.
    let discover = matches!(panel.kind, PanelKind::Discover);
    let width = (if themes {
        288.
    } else if let PanelKind::Choice(choice) = &panel.kind {
        // Keep ordinary short lists at 220 pt; only widen for a long option.
        let widest = choice
            .options
            .iter()
            .map(|option| row_text_width(option))
            .chain(
                choice
                    .notes
                    .iter()
                    .flatten()
                    .map(|note| rune::text::measure(note, &[], ui(11.), None).0),
            )
            .fold(0., f32::max);
        let max_width = if choice.notes.is_empty() { 340. } else { 380. };
        // All choices have a check column and its gap.
        (widest.ceil() + LIST_ROW_CHROME + 22. + LIST_LABEL_ROOM).clamp(220., max_width)
    } else if matches!(panel.kind, PanelKind::SlotTarget(_)) {
        360.
    } else if host_filter {
        // The filter keeps its label room even on a 200 pt rail.
        if control.is_some() {
            super::sidebar::width(s).clamp(236., 260.)
        } else {
            260.
        }
    } else if commands {
        420.
    } else if pane {
        // Hints align down the menu, before the submenu column when present.
        let arrows = if nested { CHEVRON_COLUMN + 8. } else { 0. };
        let title = rune::text::measure(&panel.title, &[], medium(11.5), None).0 + 30.;
        entries
            .iter()
            .map(|entry| {
                let hint = if entry.keys.is_empty() {
                    rune::text::measure(&entry.detail, &[], ui(11.), None).0
                } else {
                    super::keycaps::width(&entry.keys)
                };
                let hint = if hint > 0. { hint + 8. } else { 0. };
                row_text_width(&entry.label) + hint + arrows + LIST_ROW_CHROME + LIST_LABEL_ROOM
            })
            .fold(title, f32::max)
            .ceil()
            .clamp(200., 260.)
    } else if matches!(panel.kind, PanelKind::ShortcutMenu) {
        280.
    } else if sessions && s.multi_server_enabled() {
        // Room for the two Open in split buttons beside Rename and Close.
        380.
    } else if sessions || matches!(panel.kind, PanelKind::SshAgents) {
        340.
    } else if discover {
        super::discover::LIST_WIDTH
    } else {
        460.
    })
    .min(vw - 16.);
    let top = if sessions || pane {
        super::toolbar_reveal::bar_height(s) - 4.
    } else if ports.is_some() && vh <= 520. {
        // Leave room for the title gap without pushing a fourth port behind the scroll hint.
        56.
    } else if vh < 750. {
        60.
    } else {
        76.
    };
    let (ax, ay) = panel.anchor.unwrap_or((
        if sessions && s.settings.interface.hide_toolbar_buttons {
            (vw - width) / 2.
        } else if sessions && s.unified_title {
            // Only a drawn title row has a session button to open under.
            if super::toolbar_reveal::placement(s) == super::toolbar_reveal::Placement::None {
                vw - width - MARGIN
            } else {
                s.title_session[0] + s.title_session[2] - width
            }
        } else if sessions {
            // Follow the measured identity chip through desktop layout changes.
            s.title_session[0]
        } else if pane && !matches!(panel.kind, PanelKind::AddToWorkspace(_)) {
            vw - 450.
        } else {
            (vw - width) / 2.
        },
        top,
    ));
    let follows_row = terminals || matches!(panel.kind, PanelKind::SlotTarget(_));
    let selected = if follows_row {
        s.highlighted_row(&entries)
    } else {
        Some(panel.selected)
    };
    // A machine already added carries a chip, in a column every row of the list keeps.
    let added_column = discover && entries.iter().any(|e| e.current);
    let name_limit = super::discover::name_limit(width, added_column);
    let short_pane = matches!(panel.kind, PanelKind::Pane) && vh <= 520.;
    let row_height = if short_pane {
        26.
    } else if activity && !s.settings.activity_view.is_priority() {
        36.
    } else if activity || terminals || inspector {
        44.
    } else {
        28.
    };
    let footer_count = entries.iter().filter(|e| e.footer).count();
    // A list under its control needs no title: the control's row names it.
    let titled = control.is_none() || !panel.inputs.is_empty();
    let input_height = if !titled {
        0.
    } else if panel.inputs.is_empty() {
        32.
    } else {
        40.
    };
    let directory_extra = if let PanelKind::Directory(browser) = &panel.kind {
        32. + if browser.truncated { 30. } else { 0. }
    } else if moving {
        32.
    } else {
        0.
    };
    let ports_extra = ports.as_ref().map_or(0., |p| {
        34. + 24.
            * [p.remote.is_some(), p.partial, p.limits.is_some(), p.api15]
                .into_iter()
                .filter(|show| *show)
                .count() as f32
            + if p.locality.is_some() { 29. } else { 0. }
    });
    let resume_extra = resume.as_ref().map_or(0., |_| 32. + 44.);
    let mut list_max = match room {
        Some((below, above)) => {
            (below.max(above) - input_height - 42. - footer_count as f32 * 29.).clamp(60., 360.)
        }
        None => (vh
            - top
            - 16.
            - input_height
            - directory_extra
            - ports_extra
            - resume_extra
            - if activity || coverage.is_some() {
                28.
            } else {
                0.
            }
            - footer_count as f32 * 29.
            - if inspector { 0. } else { 56. })
        .max(60.),
    };
    // Commands under their headings, rather than the one list a search shows.
    let headed = commands && s.query().is_empty();
    if commands {
        list_max = list_max.min(
            COMMAND_ROWS * (row_height + 1.) - 1. + if headed { HEADER - 4. + 1. } else { 0. },
        );
    }

    // Rows, with their content spans for the overflow hint.
    let mut list = col().key("results").w_full().pr(4.).gap(1.);
    let mut footer = col().w_full().gap(1.);
    let surface_id = match panel.kind {
        PanelKind::Activity => "activity",
        PanelKind::Terminals => "terminals",
        PanelKind::Ports(_) => "ports",
        PanelKind::ProgramResume(_) => "program-resume",
        PanelKind::Picker(true) => "switcher",
        PanelKind::Picker(false) => "commands",
        PanelKind::Hosts(_) => "hosts",
        PanelKind::SwitchHost => "switch-host",
        PanelKind::MovePane => "move-pane",
        PanelKind::Themes => "themes",
        PanelKind::Chromes(_) => "chromes",
        PanelKind::SshAgents => "ssh-agents",
        PanelKind::Choice(_) => "choice",
        PanelKind::Discover => "discover",
        PanelKind::Session => "session-menu",
        PanelKind::Host(_) => "host-menu",
        PanelKind::HostFilter => "host-filter",
        PanelKind::Window => "tab-menu",
        PanelKind::Pinned(_) => "pinned-tab-menu",
        PanelKind::SlotTarget(_) => "slot-target",
        PanelKind::SlotMenu(_) => "slot-menu",
        PanelKind::WorkspaceSplitMenu => "workspace-split-menu",
        PanelKind::WorkspaceRow(_) => "workspace-row-menu",
        PanelKind::AddToWorkspace(_) => "add-to-workspace",
        PanelKind::ShortcutMenu => "shortcut-menu",
        _ => "pane-menu",
    };
    let mut spans: Vec<(f32, f32, Hidden)> = Vec::new();
    let mut y = 0.;
    let mut group_key = String::new();
    // Where the heading of the group being listed ends.
    let mut heading_bottom = 0.;
    let mut list_rows = 0;
    // The menu group of the row above, under the same header. A filtered list is flat: its
    // rows are matches, not a menu.
    let mut section = None;
    let grouped = s.query().is_empty();
    for (i, entry) in entries.iter().enumerate() {
        if i == 1 && matches!(panel.kind, PanelKind::Directory(_)) {
            list = list.child(hairline().key("typed-path-rule"));
            y += 2.;
        }
        // The server chooses the last restorable close. There is no preview of its target.
        let undo =
            (commands && entry.enabled && entry.id.as_deref() == Some(super::actions::UNDO_CLOSE))
                .then(|| {
                    format!(
                        "Last restorable close on {}",
                        s.settings.hosts[s.active].label
                    )
                });
        let subtitle = match &panel.kind {
            _ if !entry.keys.is_empty() && undo.is_some() => undo.as_deref(),
            PanelKind::Choice(choice) => choice.notes.get(i).copied().flatten(),
            _ => None,
        };
        let height = if entry.footer && !short_pane {
            28.
        } else if subtitle.is_some() {
            40.
        } else {
            row_height
        };
        let key = entry.group_key.as_ref().unwrap_or(&entry.group);
        if !entry.footer && *key != group_key {
            section = None;
            let group = entry.group.clone();
            group_key = key.clone();
            if !group.is_empty() {
                let first = y == 0.;
                list = list.child(
                    row()
                        .w_full()
                        .h(HEADER - if first { 4. } else { 0. })
                        .pt(if first { 0. } else { 6. })
                        .px(10.)
                        .gap(7.)
                        .center_y()
                        .children(
                            entry
                                .group_icon
                                .map(|i| glyph(i, 13., rgb(muted_on_popover()))),
                        )
                        .child(
                            heading_words(&group, entry.group_name.as_deref())
                                .key(format!("group-heading:{i}")),
                        )
                        .children(entry.group_create.clone().map(|(action, help)| {
                            el().key(format!("group-create:{i}"))
                                .role("button")
                                .label(help.clone())
                                .help(help)
                                .size(22., 22.)
                                .mr(-4.)
                                .center()
                                .radius(6.)
                                .hover(tint(0.08))
                                .press(tint(0.12))
                                .cursor(rune::Cursor::Pointer)
                                .preserve_focus_on_press(true)
                                .tab_index(-1)
                                .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                                    s.perform(action.clone(), tx)
                                })
                                .child(glyph(&PLUS, 13., rgb(muted())))
                        })),
                );
                y += HEADER - if first { 4. } else { 0. } + 1.;
                heading_bottom = y;
            }
        }
        if !entry.footer {
            if grouped && section.is_some_and(|above| above != entry.section) {
                list = list.child(separator());
                y += SEPARATOR + 1.;
            }
            section = Some(entry.section);
        }
        let action = entry.action.clone();
        let enabled = entry.enabled;
        // Switcher sessions are renamed in place and closed from the row itself.
        let switcher_session = match (&panel.kind, &entry.action) {
            (PanelKind::Picker(true), Intent::Select(host, session)) => {
                Some((*host, session.clone()))
            }
            _ => None,
        };
        let renaming = switcher_session.as_ref().and_then(|(host, session)| {
            panel
                .rename
                .as_ref()
                .filter(|(t, _)| t.host == *host && &t.session == session)
        });
        let inspector_selected = || {
            panel
                .row
                .as_ref()
                .is_some_and(|(_, id)| entry.id.as_deref() == Some(id))
        };
        let r = if let Some(port) = &entry.port {
            super::ports::port_row(entry, port, i, inspector_selected(), search_focused)
        } else if let Some(summary) = &entry.program_resume {
            super::program_resume::resume_row(
                entry,
                summary,
                i,
                inspector_selected(),
                search_focused,
            )
        } else if let Some((_, edit)) = renaming {
            rename_row(edit, row_height, entry.current, surface_id)
        } else {
            let splits = s.multi_server_enabled() && s.slots.can_split();
            let split_actions = |host: usize| splits && s.hosts[host].model.connected;
            let actions_width = actions_room(match &switcher_session {
                Some((host, _)) if split_actions(*host) => 4,
                Some(_) => 2,
                None => 0,
            });
            let actions = switcher_session.clone().map(|(host, session)| {
                // Keep the word and label in place while the handle loses its buttons.
                if s.rearrange.holding() {
                    return el().w(actions_width).inert();
                }
                let close = session.clone();
                let visit = super::navigation::Visit {
                    host: s.hosts[host].id,
                    session: session.clone(),
                    window: None,
                };
                let primary = super::platform::keys::primary_name();
                row()
                    .transition(no_presence())
                    .gap(2.)
                    .mr(-4.)
                    .children(
                        split_actions(host)
                            .then(|| {
                                [
                                    (SplitAxis::Horizontal, "right", &SPLIT_RIGHT, ""),
                                    (SplitAxis::Vertical, "down", &SPLIT_DOWN, " Shift"),
                                ]
                                .map(|(axis, way, icon, shift)| {
                                    let visit = visit.clone();
                                    row_action(
                                        format!("split-{way}:{i}"),
                                        icon,
                                        &format!("Open in split {way} · {primary}{shift} Enter"),
                                        move |s: &mut Workspace, tx: &mut Tx| {
                                            s.perform(Intent::OpenInSplit(visit.clone(), axis), tx)
                                        },
                                    )
                                })
                            })
                            .into_iter()
                            .flatten(),
                    )
                    .child(row_action(
                        format!("rename:{i}"),
                        &PENCIL,
                        "Rename",
                        move |s: &mut Workspace, _: &mut Tx| s.start_rename(host, session.clone()),
                    ))
                    .child(row_action(
                        format!("close:{i}"),
                        &CLOSE,
                        "Close session",
                        move |s: &mut Workspace, tx: &mut Tx| {
                            s.close_from_switcher(host, &close, tx)
                        },
                    ))
            });
            let selected_row = enabled && selected == Some(i);
            let host = match entry.action {
                Intent::SwitchHost(i) | Intent::CreateOn(i, _) if host_picker => Some(i),
                _ => None,
            };
            let cascade = submenu(&entry.action);
            let mut r = list_row(
                Row {
                    key: panel.entry_key(i, entry.id.as_deref()),
                    surface: surface_id,
                    search_focused,
                    activity: entry.activity.as_ref(),
                    program: entry.program,
                    icon: host.map(|i| s.host_icon(i)),
                    leading: match &entry.action {
                        Intent::Theme(choice) => Some(terminal_swatch(s, choice)),
                        Intent::CreateOn(..) | Intent::AddHostManually if entry.footer => {
                            Some(glyph(&PLUS, 14., rgb(muted_on_popover())))
                        }
                        Intent::ChooseHost(_) if entry.footer => {
                            Some(glyph(&SERVER, 14., rgb(muted_on_popover())))
                        }
                        Intent::AddHost if entry.footer => {
                            Some(glyph(&NETWORK, 14., rgb(muted_on_popover())))
                        }
                        Intent::Chrome(chrome) => {
                            Some(swatch(&s.chrome.library.resolve(chrome).1.palette))
                        }
                        Intent::HostFilterSolo(host) if host_filter => {
                            let selected_count = match &s.settings.sidebar_host_filter {
                                rex_rune::settings::HostFilter::Selected(set) => Some(set.len()),
                                _ => None,
                            };
                            Some(host_filter_checkbox(
                                *host,
                                entry.current,
                                selected_count,
                                &entry.label,
                                selected_row,
                            ))
                        }
                        Intent::Select(..) | Intent::SlotTarget(..)
                            if s.multi_server_enabled()
                                && matches!(
                                    panel.kind,
                                    PanelKind::Picker(true) | PanelKind::SlotTarget(_)
                                ) =>
                        {
                            match &entry.action {
                                Intent::Select(host, _) => Some(*host),
                                Intent::SlotTarget(_, visit) => s.host_index(visit.host),
                                _ => None,
                            }
                            .map(|host| {
                                host_glyph(
                                    s,
                                    format!("switcher-host:{i}"),
                                    &s.settings.hosts[host].endpoint,
                                    if selected_row {
                                        mix(accent(), popover(), selection(false).0.a)
                                    } else {
                                        popover()
                                    },
                                )
                            })
                        }
                        _ => None,
                    },
                    subtitle,
                    label: if cascade {
                        entry.label.trim_end_matches('…')
                    } else {
                        &entry.label
                    },
                    highlights: &entry.highlights,
                    detail: undo.as_deref().unwrap_or(&entry.detail),
                    detail_max_w: match &entry.action {
                        _ if host_picker => Some(150.),
                        _ if undo.is_some() => Some(228.),
                        Intent::Pane(_, PaneAction::ProgramResume) => Some(100.),
                        Intent::ClientAction(super::program_resume::ACTION, _) if !enabled => {
                            Some(230.)
                        }
                        _ => None,
                    },
                    tone: if host.is_some_and(|i| !s.hosts[i].model.connected) {
                        Some(chip_ink(warning()))
                    } else {
                        entry.tone
                    },
                    keys: &entry.keys,
                    height,
                    // The Add host list marks an added machine with its chip instead. The host
                    // filter's options keep the check column; its host rows use a
                    // checkbox of their own, so their column would only shift them.
                    check: if entry.footer {
                        None
                    } else if host_filter {
                        matches!(
                            entry.action,
                            Intent::HostFilterAll
                                | Intent::HostFilterOnline
                                | Intent::SidebarFilter(_)
                        )
                        .then_some(entry.current)
                    } else {
                        (matches!(panel.kind, PanelKind::Picker(true) | PanelKind::SwitchHost)
                            || checks
                            || (entry.current && !discover))
                            .then_some(entry.current)
                    },
                    // Routing also counts dialogs as follow-ups. Only submenus need an arrow.
                    chevron: if pane {
                        nested.then_some(cascade)
                    } else if commands || entry.footer {
                        Some(cascade)
                    } else if values
                        || host_picker
                        || host_filter
                        || activity
                        || terminals
                        || moving
                    {
                        None
                    } else {
                        Some(entry.followup)
                    },
                    enabled,
                    danger: entry.danger,
                    selected: selected_row,
                    actions,
                    actions_width,
                    columns: discover
                        .then(|| {
                            s.machine_columns(
                                &entry.action,
                                i == panel.selected && enabled,
                                added_column,
                            )
                        })
                        .flatten()
                        .map(|columns| (columns, name_limit)),
                    // A Reload or Copy row names its server: the pointer selects it by
                    // its identity too, so Enter never runs another server's row (#379).
                    hover_select: (follows_row
                        || matches!(entry.action, Intent::Command(Run::Config(_))))
                    .then_some(Workspace::select_row),
                },
                i,
                move |s: &mut Workspace, tx: &mut Tx| s.perform(action.clone(), tx),
            );
            if let Some((host, session)) = switcher_session {
                let item = drag::Item::Switcher(s.hosts[host].id, session.clone());
                r = r.on_secondary_press(move |s: &mut Workspace, _, _| {
                    s.start_rename(host, session.clone())
                });
                // Dragged like its sidebar row: the same handle, slop, cues and request.
                // Only while the list is the order to drag in; otherwise the row is as it
                // was, with no handler to take a gesture it would refuse.
                if s.switcher_drags(host) {
                    if s.rearrange.dimmed(&item) {
                        r = r.opacity(drag::DIM);
                    }
                    r = drag::attach(s.rearrange.measure_item(r, item.clone()), item);
                }
            }
            r
        };
        if entry.footer {
            footer = footer.child(r);
        } else {
            let h = height + 1.;
            spans.push((
                y,
                y + h,
                match &entry.action {
                    Intent::Select(..) => Hidden::Session,
                    Intent::RetryHost(host) => {
                        Hidden::Offline(s.settings.hosts[*host].label.clone())
                    }
                    // The heading's first words: "Tab" of "Tab · shell".
                    _ if headed => Hidden::Command(
                        entry.group.split(" · ").next().unwrap_or_default().into(),
                        heading_bottom,
                    ),
                    _ => Hidden::Other,
                },
            ));
            y += h;
            list = list.child(r);
            list_rows += 1;
        }
    }
    if list_rows == 0 && !(terminals && coverage.is_some()) {
        let empty = match panel.kind {
            PanelKind::Activity if s.query().is_empty() && coverage.is_some() => {
                "No activity reported yet.".into()
            }
            PanelKind::Activity if s.query().is_empty() => "Nothing needs you.".into(),
            PanelKind::Activity => "No matching activity.".into(),
            PanelKind::Terminals if s.query().is_empty() => {
                "No terminals on connected machines.".into()
            }
            PanelKind::Terminals => "No matching terminals.".into(),
            PanelKind::Ports(_) => ports.as_ref().unwrap().empty.into(),
            PanelKind::ProgramResume(_) => resume.as_ref().unwrap().empty.clone(),
            PanelKind::Directory(_) => panel
                .error
                .clone()
                .unwrap_or_else(|| "Reading folder…".into()),
            PanelKind::Themes | PanelKind::Chromes(_) => "No matching themes.".to_owned(),
            PanelKind::Discover => s.discovery_empty_message(),
            _ => "No matches. Try another name or create a session.".to_owned(),
        };
        let message = if matches!(panel.kind, PanelKind::Directory(_)) && panel.error.is_some() {
            let tone = rgb(chip_ink(warning()));
            row()
                .key("directory-warning")
                .gap(8.)
                .center_y()
                .child(glyph(&super::dialogs::ALERT, 14., tone))
                .child(
                    col()
                        .shrink()
                        .child(
                            text(empty.clone())
                                .font(medium(12.))
                                .color(tone)
                                .truncate()
                                .help_when_truncated(empty),
                        )
                        .child(
                            text("Check the path or choose another folder.")
                                .font(ui(11.5))
                                .color(rgb(muted_on_popover())),
                        ),
                )
        } else {
            row().center_y().child(
                text(empty)
                    .font(ui(13.))
                    .color(rgb(muted_on_popover()))
                    .truncate(),
            )
        };
        list = list.child(message.px(12.).h(52.));
        y += 52.;
    }
    // The margin protects a revealed row at either fade. A short tail
    // also leaves that clearance for the very last result.
    let clearance = if (activity || terminals) && y > list_max {
        12.
    } else {
        0.
    };
    list = list.pb(clearance);
    let content = y + clearance;
    // Let a short inspector list use the available space. Reserve the overflow hint only
    // when rows actually scroll, so it doesn't displace a row that already fits.
    if inspector && content > list_max + 1. {
        list_max = (list_max - 24.).max(60.);
    }
    let overflow = content > list_max + 1.;
    let view_h = content.min(list_max);
    let fx = &s.switcher_fx;
    let mut scroller = col()
        .key("results-scroll")
        .w_full()
        .max_h(list_max)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        // Rows leave under a short fade, not a hard cut above the hint.
        .scroll_edge_fade(10.)
        .scroll_margin(clearance)
        .child(list);
    let switcher = matches!(panel.kind, PanelKind::Picker(true));
    if switcher {
        scroller = s.rearrange.measure_rail(scroller, drag::Rail::Switcher);
    }
    if overflow {
        scroller = scroller.on_scroll_offset(fx.watch(width - 6., view_h, move |offset, max| {
            if offset >= max - 1. {
                return if sessions {
                    "Earlier sessions above"
                } else {
                    "Earlier results above"
                }
                .into();
            }
            let bottom = offset + view_h;
            let hidden: Vec<&Hidden> = spans
                .iter()
                .filter(|(_, b, _)| *b > bottom + 1.)
                .map(|(_, _, h)| h)
                .collect();
            if !switcher {
                return if sessions {
                    "More sessions below".into()
                } else {
                    groups_below(&hidden, bottom)
                };
            }
            let sessions_below = hidden
                .iter()
                .filter(|h| matches!(h, Hidden::Session))
                .count();
            let offline: Vec<&String> = hidden
                .iter()
                .filter_map(|h| {
                    if let Hidden::Offline(l) = h {
                        Some(l)
                    } else {
                        None
                    }
                })
                .collect();
            let mut parts = Vec::new();
            if sessions_below > 0 {
                parts.push(format!(
                    "{sessions_below} more session{}",
                    if sessions_below == 1 { "" } else { "s" }
                ));
            }
            match offline.len() {
                0 => {}
                1 => parts.push(format!("{} offline", offline[0])),
                n => parts.push(format!("{n} offline hosts below")),
            }
            if parts.is_empty() {
                "More sessions below".into()
            } else {
                parts.join(" · ")
            }
        }));
    }
    let frame = col()
        .key("menu-surface")
        .role("menu")
        .w(width)
        .max_h(vh - 16.);
    let mut surface = col().key("menu-content").max_h(vh - 16.);
    if inspector
        || moving
        || matches!(panel.kind, PanelKind::Directory(_))
        || (titled && panel.inputs.is_empty())
    {
        let title = match &panel.target {
            Some(pane) if moving => format!("Move {} to tab", pane.name),
            _ => panel.title.clone(),
        };
        surface = surface
            .child(
                row().key("menu-title").h(26.).px(10.).center_y().child(
                    text(title.clone())
                        .font(medium(11.5))
                        .color(rgb(muted_on_popover()))
                        .truncate()
                        .help_when_truncated(title),
                ),
            )
            .child(
                hairline()
                    .key("menu-title-rule")
                    .mb(if panel.inputs.is_empty() { 0. } else { 3. }),
            );
    }
    if titled && !panel.inputs.is_empty() {
        let active_descendant = if inspector {
            panel
                .row
                .as_ref()
                .and_then(|(_, id)| entries.iter().position(|e| e.id.as_deref() == Some(id)))
        } else {
            selected
        };
        let placeholder = panel
            .fields
            .first()
            .map(|f| f.1.clone())
            .unwrap_or_default();
        let mut input = TextInput::new(&panel.inputs[0])
            .placeholder(placeholder)
            .active_descendant(
                active_descendant
                    .map(|i| panel.entry_key(i, entries.get(i).and_then(|e| e.id.as_deref()))),
            )
            .leading_icon(if matches!(panel.kind, PanelKind::Directory(_)) {
                &FOLDER
            } else {
                &SEARCH
            })
            .leading_icon_size(14.)
            .text_style(ui(13.))
            .height(32.)
            .plain();
        if !activity || width >= 420. {
            input = input.trailing(keycap("Esc", false));
        }
        surface = surface.child(
            super::dialogs::input_well(row().key("popup-search-well").mb(3.).px(2.).center_y())
                .child(
                    input
                        .on_edit(|s: &mut Workspace| s.edit_input(0))
                        .on_change(|s: &mut Workspace, _: &mut Tx| s.query_changed())
                        .on_key(list_key)
                        .width(None)
                        .build(k)
                        .key("popup-search")
                        .grow(1.)
                        .shrink()
                        .min_w(0.),
                )
                // Activity's grouping sits at the end of its filter row, so the coverage
                // line under it keeps the whole width for what it has to say.
                .children(activity.then(|| activity_view(s))),
        );
    }
    if let Some(coverage) = coverage {
        surface = surface.child(
            row().h(28.).px(10.).center_y().child(
                text(coverage)
                    .font(ui(11.))
                    .color(rgb(muted_on_popover()))
                    .truncate(),
            ),
        );
    }
    if let Some(ports) = &ports {
        surface = surface
            .children(
                ports
                    .remote
                    .as_deref()
                    .map(|label| super::ports::remote_line(s, label)),
            )
            .children(ports.partial.then(super::ports::partial_line))
            .children(ports.limits.map(super::ports::coverage_line))
            .child(hairline().key("ports-preamble-rule"));
    }
    let mut results = el().w_full().min_h(0.).child(scroller);
    if overflow {
        results = results.child(fx.thumb_el());
    }
    surface = surface.child(results);
    if let PanelKind::Directory(browser) = &panel.kind
        && browser.truncated
    {
        surface = surface
            .child(hairline().key("directory-truncation-rule"))
            .child(
                row().px(10.).py(6.).child(
                    text("Some entries aren't shown. Type more of the name.")
                        .font(ui(11.5))
                        .color(rgb(muted_on_popover())),
                ),
            );
    }
    if overflow {
        surface = surface.child(fx.hint_el().w_full());
    }
    if footer_count > 0 {
        surface = surface
            .child(el().h(1.).mx(8.).my(3.).fill(tint(0.07)))
            .child(footer.px(0.).py(0.));
    }
    if let Some(ports) = &ports {
        let selected = panel.row.as_ref().and_then(|(_, id)| {
            entries
                .iter()
                .find(|e| e.id.as_deref() == Some(id))
                .and_then(|e| e.port.as_ref())
        });
        surface = surface.child(super::ports::ports_footer(ports, selected));
    }
    if let Some(resume) = &resume {
        surface = surface
            .child(hairline().key("resume-footer-rule"))
            .child(super::program_resume::resume_footer(resume));
    }
    let mut surface = popup_frame(frame, surface);
    // Keep the whole surface on screen: an estimate of its height bounds the anchor.
    let estimated = input_height
        + directory_extra
        + ports_extra
        + resume_extra
        + view_h
        + if pane { 24. } else { 0. }
        + footer_count as f32 * 29.
        + 18.
        + if overflow { 24. } else { 0. };
    let x = ax.clamp(8., (vw - width - 8.).max(8.));
    let y = ay.clamp(8., (vh - estimated - 8.).max(8.));
    // Over Settings when opened from one of its controls: the page stays where it was, inert.
    let mut layer = if super::settings_kit::has_settings_ancestor(panel) {
        super::settings_view::settings_under(s, viewport)
    } else {
        overlay()
    }
    .child(dismiss_layer());
    // The page under the list is inert, so the control lost focus when the list opened. The
    // list holds the keyboard as a modal (its field, or the surface itself when it has none),
    // and this empty marker, removed with the list, hands focus back to the control: Rune
    // returns focus that was inside the marker's parent.
    // The sidebar anchor only positions the switcher. Like the toolbar switcher,
    // it needs window hover outside the list during a session drag.
    if let Some(control) = panel
        .anchor_to
        .as_ref()
        .filter(|_| control.is_some() && !switcher)
    {
        surface = surface.modal(true, |s: &mut Workspace| s.cancel_panel_quiet());
        // With a field, the field has the keys; without one the surface takes them itself.
        if panel.inputs.is_empty() {
            surface = surface.focusable(true).no_focus_ring().on_key(list_key);
        }
        layer = layer.child(
            el().key("list-focus-return")
                .absolute(0., 0.)
                .size(0., 0.)
                .focus_return(control.clone()),
        );
    }
    if let Some(outline) = target_outline(s) {
        layer = layer.child(outline);
    }
    let Some(([cx, cy, cw, ch], (below, above))) = control.zip(room) else {
        return layer.child(surface.absolute(x, y));
    };
    // Its trailing edge on the control's; pinned by the edge that touches the control, so
    // the gap holds whatever the list's height turns out to be.
    let x = if host_filter {
        // The button is inset 8 pt from the rail's trailing edge.
        (cx + cw + 8. - width).max(0.)
    } else if sessions {
        cx.clamp(8., (vw - width - 8.).max(8.))
    } else {
        (cx + cw - width).clamp(8., (vw - width - 8.).max(8.))
    };
    layer.child(if estimated > below && above > below {
        surface.pin(Some(x), None, None, Some(vh - (cy - CONTROL_GAP)))
    } else {
        surface.absolute(x, cy + ch + CONTROL_GAP)
    })
}

/// A saved host's checkbox in the sidebar's filter list: pressed on its own, it toggles the
/// host and leaves the list open; the row around it selects the host alone.
fn host_filter_checkbox(
    host: usize,
    checked: bool,
    selected_count: Option<usize>,
    label: &str,
    selected: bool,
) -> El {
    let help = match (checked, selected_count) {
        (true, Some(1)) => format!("Clear {label} filter to show all hosts"),
        (true, _) => format!("Remove {label} from host filter"),
        (false, Some(_)) => format!("Add {label} to host filter"),
        (false, None) => format!("Filter sidebar to {label}"),
    };
    let hit = el()
        .key(format!("host-filter-check:{host}"))
        .role("checkbox")
        .label(help.clone())
        .help(help)
        .focus_selected(checked)
        .size(28., 28.)
        .center()
        .radius(6.)
        .hover(tint(0.06))
        .cursor(rune::Cursor::Pointer)
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .on_press(move |s: &mut Workspace, tx: &mut Tx| {
            s.perform(Intent::HostFilterToggle(host), tx);
            tx.instant();
        });
    let check = el()
        .key(format!("host-filter-box:{host}"))
        .size(18., 18.)
        .radius(5.)
        .continuous_corners()
        .center()
        .inert();
    hit.child(if checked {
        check
            .fill(rgb(accent()))
            .border(1., rgb(accent()))
            .child(glyph(&CHECK, 13., rgb(on_accent())))
    } else {
        // The box reads on a resting row and on the keyboard's selection alike.
        let edge = if selected {
            muted_on_selected()
        } else {
            muted_on_popover()
        };
        check.fill(tint(0.05)).border(1.5, rgb(edge))
    })
}

/// A switcher row renamed in place: its name becomes a field, Enter saves and Esc goes back to
/// browsing.
fn rename_row(edit: &TextEdit, height: f32, current: bool, surface: &str) -> El {
    row()
        .key(format!("{surface}-rename"))
        .w_full()
        .h(height)
        .pl(9.)
        .pr(4.)
        .gap(8.)
        .center_y()
        .radius(8.)
        .continuous_corners()
        .fill(tint(0.05))
        .border(1.5, rgb(palette().focus_border))
        .child(el().w(14.).center().child(if current {
            glyph(&CHECK, 14., rgb(accent()))
        } else {
            el()
        }))
        .child(
            TextInput::new(edit)
                .text_style(medium(13.))
                .height(height - 2.)
                .plain()
                .trailing(keycap("Enter", false))
                .on_edit(|s: &mut Workspace| s.rename_input())
                .on_key(rename_key)
                .width(None)
                .build(palette().kit())
                .key("session-rename")
                // The field's own inset, so the name stays where the row's label was.
                .ml(-8.)
                .grow(1.)
                .shrink(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_names_only_groups_whose_heading_is_still_below() {
        let row = |group: &str, heading: f32| Hidden::Command(group.into(), heading);
        // The list's bottom edge is at 600 pt. Tab's heading ended at 180 pt, so its hidden
        // rows are not a group below; Pane's and Host's headings are further down.
        let rows = [
            row("Tab", 180.),
            row("Tab", 180.),
            row("Pane", 660.),
            row("Pane", 660.),
            row("Host", 1400.),
        ];
        let hidden: Vec<&Hidden> = rows.iter().collect();
        assert_eq!(groups_below(&hidden, 600.), "More below: Pane · Host");
        // Only the rest of a group whose heading is on screen: it is named as that.
        assert_eq!(groups_below(&hidden[..2], 600.), "More Tab commands below");
        // A heading the fold cuts through is not on screen yet.
        assert_eq!(groups_below(&hidden[2..4], 650.), "More below: Pane");
        assert_eq!(groups_below(&[&Hidden::Other], 600.), "More results below");
    }
}
