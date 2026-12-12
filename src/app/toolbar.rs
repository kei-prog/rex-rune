//! The 52pt bar on the window ground: sidebar toggle, identity chip, tab track, drag space,
//! Split workspace (with multi-server workspaces on), Commands, New tab and Settings, a divider,
//! and the window's own buttons where the desktop's layout puts them (`window_controls.rs`).
//! Hide toolbar buttons leaves tabs, status, drag space, window buttons and the workspace menu.
//! Tooltips name each control's shortcut from the effective keymap (`keycaps.rs`), never from a
//! literal.
use super::{
    activity::{
        progress_bar, tab_activity, tab_name, tab_programs, tab_progress, tab_word_with_working,
    },
    panel::Intent,
    tab_icons,
    tabs::{muted_mark, number_digits, number_width, tab_number, target_ring},
    theme::*,
    widgets::{chrome_button, glyph},
    window_controls,
    workspace::Workspace,
};
use rune::{Cursor, El, PointerButton, ScrollPos, Tx, col, el, row, text};

/// The identity chip's width limits.
const IDENTITY_MIN: f32 = 120.;
const IDENTITY_MAX: f32 = 210.;
/// The identity chip with no room left for its words: the host's icon and the chevron.
const IDENTITY_SQUEEZED: f32 = 68.;
/// The least of its words worth drawing: less is a letter cut in half.
const IDENTITY_WORDS: f32 = 28.;

/// The smallest window's width, which the bar's floors fit with Close alone.
pub(super) const SMALLEST_BAR: f32 = 640.;

/// Below this toolbar width (the window's width divided by interface zoom) the bar is narrow:
/// the key-mode chip is only the mode's name, the `mode` word yielding its room to the name it
/// introduces, and the identity chip keeps its floor while a live chip is drawn. The accessible
/// names and tooltips keep everything at every width.
const NARROW_BAR: f32 = 1000.;

/// A live chip never shrinks below this: its name is cut to a word's beginning, with the whole
/// name in the tooltip, rather than the bar's Settings and Close leaving the window.
const MODE_CHIP_FLOOR: f32 = 56.;
const SEQUENCE_CHIP_FLOOR: f32 = 48.;
/// The mode chip's floor once the identity chip has given all it can to window buttons.
const MODE_CHIP_SQUEEZED: f32 = 40.;
/// The most a receiving download's short chip takes (`↓ 100%`), and its full one.
const DOWNLOAD_CHIP_SHORT: f32 = 64.;
const DOWNLOAD_CHIP_FULL: f32 = 190.;
/// The widest the Activity chip's label gets (`12 need you`).
const ACTIVITY_CHIP: f32 = 110.;
/// The bar's gap, and the window that is always left to drag.
pub(super) const GAP: f32 = 8.;
const DRAG_SPACE: f32 = 48.;

/// The tab track's floor while both arrows are drawn: their whole 26 pt hit areas, the track's
/// padding and the gaps between it and the scrolling strip. The arrows must never paint over
/// the live chips that took the rest of the row.
const TAB_TRACK_ARROWS: f32 = 3. * 2. + 26. + 2. + 26. + 2.;

/// A chip's press: consume it (chips never drag the window) and keep the terminal focused.
pub(super) fn chip_press(e: El) -> El {
    e.cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .tab_index(-1)
}

/// The host line under the session's name: trouble always, and otherwise the host only while
/// a second host is connected, when the session's name alone could be either's.
pub(super) fn identity_detail(s: &Workspace) -> Option<(String, u32)> {
    let host = &s.settings.hosts[s.active].label;
    if !s.model().connected {
        Some((format!("{host} · Reconnecting"), warning()))
    } else if s.hosts.iter().filter(|h| h.model.connected).count() > 1 {
        Some((host.clone(), muted()))
    } else {
        None
    }
}

/// The bar's own width: the window's divided by interface zoom, which is what it lays out in,
/// less what window buttons beside Close take of it.
fn narrow_bar(s: &Workspace) -> bool {
    s.bar_room() < NARROW_BAR
}

/// Whether the session's tabs are on a track in the bar.
fn has_tab_track(s: &Workspace) -> bool {
    !s.shown_pins().is_empty()
        || !s.sidebar_tabs()
            && s.model()
                .view()
                .is_some_and(|view| view.windows.iter().any(|tab| tab.window_id.is_some()))
}

/// How far the bar runs past the window with every part at its floor, when the window
/// buttons a desktop's layout adds take more of it than Close alone does, or Split workspace
/// is drawn: their width is reserved first, and the identity chip and then the mode chip give
/// up this much, so no button leaves the window. Nothing where Close is alone and multi-server
/// workspaces are off: the floors fit the smallest window by themselves.
fn shortfall(s: &Workspace) -> f32 {
    if window_controls::reserve(s) <= 0. && !s.multi_server_enabled() {
        return 0.;
    }
    over(s, split_fits(s))
}

/// An absent identity chip has no width to give up.
fn identity_give(s: &Workspace) -> f32 {
    if s.settings.interface.hide_toolbar_buttons {
        0.
    } else {
        IDENTITY_MIN - IDENTITY_SQUEEZED
    }
}

/// Split workspace is drawn while multi-server workspaces are on, unless the window buttons
/// and live chips already take all the bar can give: then it is left to Commands and its
/// shortcut, as no other button leaves the window for it.
pub(super) fn split_fits(s: &Workspace) -> bool {
    s.multi_server_enabled()
        && over(s, true)
            <= identity_give(s)
                + if s.has_mode_chip() {
                    MODE_CHIP_FLOOR - MODE_CHIP_SQUEEZED
                } else {
                    0.
                }
}

/// The bar's floors past the window, with or without Split workspace.
///
/// The parts are `toolbar`'s children in order; an absent one takes neither width nor gap.
fn over(s: &Workspace, split: bool) -> f32 {
    let show_buttons = !s.settings.interface.hide_toolbar_buttons;
    let sequence = s.settings.terminal.key_sequence_hints
        && s.bindings.pending_label(s.effective_keymap()).is_some();
    let download = super::downloads_view::chip_label(s).map(|chip| {
        if chip.compact {
            DOWNLOAD_CHIP_SHORT
        } else {
            DOWNLOAD_CHIP_FULL
        }
    });
    let parts = [
        show_buttons.then_some(30.),
        show_buttons.then_some(IDENTITY_MIN),
        has_tab_track(s).then_some(TAB_TRACK_ARROWS),
        s.has_mode_chip().then_some(MODE_CHIP_FLOOR),
        sequence.then_some(SEQUENCE_CHIP_FLOOR),
        s.has_waiting_prompt().then_some(super::prompts::CHIP_FLOOR),
        s.activity_chip_shown().map(|_| ACTIVITY_CHIP),
        download,
        Some(DRAG_SPACE),
        (!show_buttons && split).then_some(36.),
        show_buttons.then_some(if split { 4. } else { 3. } * 36.),
    ];
    let drawn = parts.iter().flatten();
    let gaps = GAP * (drawn.clone().count() - 1) as f32;
    let floors = window_controls::left_width(s)
        + drawn.sum::<f32>()
        + gaps
        + window_controls::right_width(s, split);
    (floors - s.viewport[0] / s.ui_scale()).max(0.)
}

/// The identity chip's floor: its 120 pt, less what the window buttons leave the bar short,
/// down to its icon and chevron. It drops its words whole once too little of them would
/// show, and the tabs take the difference.
fn identity_floor(s: &Workspace) -> f32 {
    let floor = IDENTITY_MIN - shortfall(s);
    if floor < IDENTITY_SQUEEZED + IDENTITY_WORDS {
        IDENTITY_SQUEEZED
    } else {
        floor
    }
}

/// The mode chip's floor: its own, less what the identity chip could not give.
fn mode_chip_floor(s: &Workspace) -> f32 {
    let left = shortfall(s) - identity_give(s);
    (MODE_CHIP_FLOOR - left.max(0.)).max(MODE_CHIP_SQUEEZED)
}

/// Whether something shares the bar with the identity chip. A mode, a pending sequence and a
/// receiving download each take a chip's worth of the row, so on a narrow bar the identity
/// keeps its floor and lets them, the tabs and the bar's controls fit; otherwise it is as
/// wide as its words. So do the window buttons a desktop's layout adds to Close, once they
/// leave the bar less room than the smallest window has with Close alone.
fn bar_is_shared(s: &Workspace) -> bool {
    !s.shown_pins().is_empty()
        || s.has_mode_chip()
        || s.settings.terminal.key_sequence_hints
            && s.bindings.pending_label(s.effective_keymap()).is_some()
        || s.has_waiting_prompt()
        || super::downloads_view::chip_label(s).is_some()
        || window_controls::reserve(s) > 0. && s.bar_room() < SMALLEST_BAR
        || s.multi_server_enabled() && shortfall(s) > 0.
}

/// In a workspace: its name, and the focused slot's host and session under it.
pub(super) fn workspace_identity(s: &Workspace) -> Option<(String, (String, u32))> {
    let ws = s.open_workspace()?;
    let model = s.model();
    let host = &s.settings.hosts[s.active].label;
    let detail = match model.view().and_then(|v| v.label.clone()) {
        _ if s.slots.is_empty_canvas() => ("Empty workspace".to_owned(), muted()),
        _ if !model.connected => (format!("{host} · Reconnecting"), warning()),
        Some(session) => (format!("{host} · {session}"), muted()),
        None => (host.clone(), muted()),
    };
    Some((ws.name.clone(), detail))
}

fn identity(s: &Workspace) -> El {
    let floor = identity_floor(s);
    let model = s.model();
    let host = &s.settings.hosts[s.active].label;
    let workspace = workspace_identity(s);
    let session = match &workspace {
        Some((name, _)) => name.clone(),
        None => model
            .view()
            .and_then(|v| v.label.clone())
            .unwrap_or_else(|| "Choose session".into()),
    };
    let mut words = col().grow(1.).shrink().min_w(0.).gap(1.).child(
        text(session.clone())
            .font(strong(12.5))
            .color(rgb(ink()))
            .truncate(),
    );
    let detail = match workspace {
        Some((_, detail)) => Some(detail),
        None => identity_detail(s),
    };
    if let Some((detail, tone)) = detail {
        words = words.child(
            text(detail)
                .key("identity-host")
                .font(ui(10.5))
                .color(rgb(tone))
                .truncate(),
        );
    }
    chip_press(chip(
        row()
            .key("identity")
            .role("button")
            .label(format!("{session} · {host} · Switch session"))
            // As wide as its words, between a floor that keeps it a comfortable target and
            // the width a long name truncates at.
            .min_w(floor)
            .max_w(if narrow_bar(s) && bar_is_shared(s) {
                floor
            } else {
                IDENTITY_MAX
            })
            .h(34.)
            .pl(6.)
            .pr(8.)
            .gap(9.)
            .center_y()
            .hover(tint(0.08))
            .help(format!("{session} · {host} · {}", s.switch_session_help()))
            .on_press(|s: &mut Workspace, tx: &mut Tx| {
                s.picker(true);
                tx.blur();
            })
            .on_secondary_press(|s: &mut Workspace, p, _| {
                if s.slots.in_workspace() {
                    s.open_workspace_menu_at("identity");
                } else if let Some(session) = s.model().selected.clone() {
                    s.session_menu(s.active, session, (p.x, p.y));
                }
            })
            .child(el().size(22., 22.).center().child(glyph(
                s.host_icon(s.active),
                16.,
                rgb(muted()),
            )))
            // The words take any room the floor leaves, so the chevron keeps to the edge.
            .child(words)
            .child(glyph(&CHEVRON, 14., rgb(muted()))),
    ))
}

/// The fill-mode floor reserves 40 pt of name, the actual icon strip and padding, the tab
/// number (`digits` of the session's highest one, `None` when tabs are not numbered) and
/// whole activity/mute marks. Status words are short; 7 pt per character is generous.
fn fill_floor(icons: usize, digits: Option<usize>, word: Option<&str>, quiet: bool) -> f32 {
    (28. + tab_icons::leading_width(icons)
        + 40.
        + digits.map_or(0., |digits| 8. + number_width(digits))
        + word.map_or(0., |word| 8. + word.chars().count() as f32 * 7.)
        + if quiet { 8. + 14. } else { 0. })
    .max(96.)
}

/// The session's tabs on their track, `track` tall with `pill` tall tabs. With no tab to show
/// (no session on screen, or one whose view hasn't arrived) there is no track: an empty one
/// would be a sliver of chip.
pub(super) fn tab_track(s: &Workspace, track: f32, pill: f32) -> El {
    let model = s.model();
    let pins = s.shown_pins();
    let session = model.selected.clone().unwrap_or_default();
    let tabs = model
        .view()
        .filter(|_| !s.sidebar_tabs() || pins.is_empty());
    if pins.is_empty()
        && tabs.is_none_or(|view| !view.windows.iter().any(|tab| tab.window_id.is_some()))
    {
        return el();
    }
    let fill = s.settings.interface.tabs_fill_available_space;
    let mut floors = -2.;
    let mut names = row()
        .key("tab-names")
        .h(pill)
        .gap(2.)
        .on_layout(|s: &mut Workspace, r| s.tab_strip.content = r[2]);
    for (index, pin) in pins.iter().enumerate() {
        let (label, state, active) = s.pin_presentation(pin);
        let go = pin.clone();
        let menu = pin.clone();
        let title = state.map_or_else(|| label.clone(), |state| format!("{label} · {state}"));
        let mut item = row()
            .key(format!("pinned-tab:{index}"))
            .role("tab")
            .label(title.clone())
            .focus_selected(active)
            .help(title)
            .radius(8.)
            .h_full()
            .px(9.)
            .min_w(96.)
            .max_w(188.)
            .gap(5.)
            .center_y()
            .cursor(Cursor::Pointer)
            .preserve_focus_on_press(true)
            .hover(tint(0.09))
            .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                s.perform(Intent::GoPinned(index + 1, go.clone()), tx);
                tx.blur();
            })
            .on_secondary_press(move |s: &mut Workspace, p, _| {
                s.pin_menu(menu.clone(), (p.x, p.y));
            })
            .child(host_dot_on(
                format!("pinned-dot:{index}"),
                &pin.endpoint,
                &pinned_pill_surfaces(),
                7.,
            ))
            .child(
                text(label.clone())
                    .key(format!("pinned-label:{index}"))
                    .font(medium(11.5))
                    .color(rgb(if active { ink() } else { muted() }))
                    .truncate()
                    .help_when_truncated(label)
                    .shrink(),
            );
        if active {
            item = item.fill(tint(0.11)).border(1., tint(0.13));
        }
        if let Some(state) = state {
            item = item.child(text(state).font(medium(10.)).color(rgb(warning())));
        }
        if fill {
            floors += 98.;
            item = item.grow(1.);
        }
        names = names.child(item);
    }
    if let Some(view) = tabs {
        if !pins.is_empty()
            && view.windows.iter().any(|w| {
                w.window_id
                    .as_deref()
                    .is_some_and(|id| s.shown_pin_index(s.active, &session, id).is_none())
            })
        {
            names = names.child(
                el().key("pinned-divider")
                    .w(1.)
                    .h(16.)
                    .self_center()
                    .fill(tint(0.13)),
            );
            floors += 3.;
        }
        let numbered = s.settings.interface.tab_numbers;
        // The highest number is the tab count, so every tab reserves room for its digits
        // and the fill floor never squeezes the name when 9 tabs become 10.
        let digits = numbered.then(|| number_digits(view.windows.len()));
        for (position, tab) in view.windows.iter().enumerate() {
            let Some(id) = tab.window_id.clone() else {
                continue;
            };
            if s.shown_pin_index(s.active, &session, &id).is_some() {
                continue;
            }
            let active = if s.slots.in_workspace() {
                model.window().and_then(|w| w.window_id.as_ref()) == Some(&id)
            } else {
                model.is_active_window(&session, &id)
            };
            let label = tab_name(model, tab, s.generated_titles());
            let activity = tab_activity(model, tab);
            let icons = tab_icons::icons_of(
                &tab_programs(model, tab),
                s.settings.interface.tab_icon_count,
            );
            let shown = s.tab_activity_shown(s.active, &id);
            let quiet = s.tab_muted(s.active, &id);
            let working = shown && model.connected && s.settings.notifications.show_working_in_tabs;
            let word =
                tab_word_with_working(&activity, s.unseen(&id), s.bell_on(s.active, &id), working)
                    .filter(|_| shown);
            let (press_id, rename_id, menu_id) = (id.clone(), id.clone(), id.clone());
            let menu_session = session.clone();
            let mut tab_el = row()
                .key(format!("tab:{id}"))
                .role("tab")
                .focus_selected(active)
                .label(match &word {
                    Some((word, _)) => format!("{label} · {word}"),
                    None if quiet => format!("{label} · Muted"),
                    None => label.clone(),
                })
                .h_full()
                .px(14.)
                .gap(8.)
                .center_y()
                .cursor(Cursor::Pointer)
                .preserve_focus_on_press(true)
                .pointer_buttons([PointerButton::Middle])
                .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                    // Middle-click closes, behind the same confirmation as Close tab.
                    if tx.button() == PointerButton::Middle {
                        s.perform(Intent::CloseWindow(press_id.clone()), tx);
                    } else {
                        s.perform(Intent::Tab(press_id.clone()), tx);
                        tx.blur();
                    }
                })
                .on_double_press(move |s: &mut Workspace, tx: &mut Tx| {
                    s.perform(Intent::RenameWindow(rename_id.clone()), tx);
                })
                .on_secondary_press(move |s: &mut Workspace, p, _| {
                    s.tab_menu(s.active, &menu_session, &menu_id, (p.x, p.y))
                });
            tab_el = if fill {
                let floor = fill_floor(
                    icons.len(),
                    digits,
                    word.as_ref().map(|(word, _)| word.as_ref()),
                    quiet,
                );
                floors += floor + 2.;
                tab_el.grow(1.).min_w(floor).justify_center()
            } else {
                tab_el.min_w(96.).max_w(240.)
            };
            if active {
                tab_el = tab_el.child(
                    el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
                        .radius(8.)
                        .continuous_corners()
                        .fill(tint(0.11))
                        .border(1., palette().border_strong.map_or_else(|| tint(0.13), rgb))
                        .matched(format!("tab-pill:{session}"))
                        .transition(no_presence())
                        .motion(SNAPPY),
                );
            } else {
                tab_el = tab_el.radius(8.).hover(tint(0.05));
            }
            if numbered {
                tab_el = tab_el.child(tab_number(format!("tab-number:{id}"), position + 1, None));
            }
            tab_el = tab_icons::append(
                tab_el,
                &format!("tab-icon:{id}"),
                &icons,
                active,
                s.settings.interface.tab_icon_color,
                1.,
            );
            tab_el = tab_el.child(
                text(label.clone())
                    .key(format!("tab-name:{id}"))
                    .font(if active { medium(12.5) } else { ui(12.5) })
                    .color(rgb(if active { ink() } else { muted() }))
                    .truncate()
                    .help_when_truncated(label)
                    .shrink(),
            );
            // The label truncates first; the word always stays whole.
            if let Some((word, tone)) = word {
                let done = word == "Done";
                let tone = if tone == muted() {
                    muted_on_pill()
                } else {
                    tone
                };
                let mut mark = text(word)
                    .key(format!("tab-word:{id}"))
                    .font(medium(11.5))
                    .color(rgb(tone));
                if let Some(msg) = activity.msg.clone().filter(|_| !done) {
                    mark = mark.help(msg);
                }
                tab_el = tab_el.child(mark);
            }
            if quiet {
                tab_el = tab_el.child(muted_mark(&id));
            }
            if shown && let Some(progress) = tab_progress(&activity) {
                tab_el = tab_el.child(progress_bar(format!("tab-progress:{id}"), progress, 14.));
            }
            if s.tab_targeted(s.active, &id) {
                tab_el = tab_el.child(target_ring(&id, 8.));
            }
            let item = super::drag::Item::Tab(
                super::drag::Rail::Toolbar,
                s.hosts[s.active].id,
                session.clone(),
                id,
            );
            if s.rearrange.dimmed(&item) {
                tab_el = tab_el.opacity(super::drag::DIM);
            }
            let tab_el = s.rearrange.measure_item(tab_el, item.clone());
            names = names.child(super::drag::attach(tab_el, item));
        }
    }
    if fill {
        // A width of its own, so the scrolling strip does not size the row from its tabs'
        // names: it takes the strip's width, and never less than the tabs' floors.
        let floors = floors.max(0.);
        names = names.grow(1.).w(floors).min_w(floors);
    }
    let overflow = s.tab_strip.overflows();
    let (fade, pos) = (s.tab_fade.clone(), s.tab_pos.clone());
    let mut strip = row()
        .key("tabs")
        .min_w(0.)
        .shrink()
        .h(pill)
        .scroll_x()
        .scroll_edge_fade(16.)
        .on_layout(|s: &mut Workspace, r| s.tab_strip.viewport = r[2])
        .on_scroll_offset(move |p: ScrollPos| {
            pos.set([p.offset[0], p.max[0]]);
            fade[0].set(if p.offset[0] > 0.5 { 1. } else { 0.35 });
            fade[1].set(if p.offset[0] < p.max[0] - 0.5 {
                1.
            } else {
                0.35
            });
        })
        .child(names);
    strip = s.rearrange.measure_rail(strip, super::drag::Rail::Toolbar);
    let mut track = row()
        .key("tab-track")
        .h(track)
        .px(3.)
        .gap(2.)
        .center_y()
        .min_w(0.)
        .shrink();
    if fill {
        track = track.grow(1.);
        strip = strip.grow(1.);
    }
    if overflow {
        track = track.child(
            chrome_button(
                "previous-tabs",
                &LEFT,
                "Scroll previous tabs",
                26.,
                |s, tx| {
                    s.clear_focus_history_walk();
                    s.scroll_tabs(-1, tx);
                },
            )
            .live_opacity(&s.tab_fade[0]),
        );
    }
    track = track.child(strip);
    if overflow {
        track = track
            .child(
                chrome_button("next-tabs", &RIGHT, "Scroll next tabs", 26., |s, tx| {
                    s.clear_focus_history_walk();
                    s.scroll_tabs(1, tx);
                })
                .live_opacity(&s.tab_fade[1]),
            )
            .min_w(TAB_TRACK_ARROWS);
    }
    chip_press(chip(track).on_press(|_: &mut Workspace| {}))
}

/// A toolbar button at the right end: no fill at rest and a round hover inside, but the hit
/// area takes the bar's whole height (and the last one its right margin), so the corner above
/// Close closes.
pub(super) fn bar_button(
    key: &str,
    i: &'static rune::Icon,
    label: &str,
    help: &str,
    width: f32,
    destructive: bool,
    f: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    bar_button_in(key, i, label, help, width, destructive, rgb(muted()), f)
}

#[allow(clippy::too_many_arguments)]
fn bar_button_in(
    key: &str,
    i: &'static rune::Icon,
    label: &str,
    help: &str,
    width: f32,
    destructive: bool,
    ink: rune::Color,
    f: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    let hover = if destructive {
        rgb(danger()).alpha(0.22)
    } else {
        tint(0.09)
    };
    row()
        .key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .w(width)
        .h(TOOLBAR)
        .pr(width - 34.)
        .center_y()
        .justify_start()
        .cursor(Cursor::Pointer)
        .hover_group()
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .help(help.to_owned())
        .on_press(move |s: &mut Workspace, tx: &mut Tx| {
            f(s, tx);
            tx.blur();
        })
        .child(
            el().size(30., 30.)
                .ml(2.)
                .radius(15.)
                .center()
                .child(
                    el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
                        .radius(15.)
                        .fill(hover)
                        .group_opacity(0., 1.),
                )
                .child(glyph(i, 15., ink)),
        )
}

/// The workspace button's tooltip: what a press opens now.
pub(super) fn workspace_split_help(s: &Workspace) -> String {
    if s.slots.in_workspace() {
        "Workspace layout".to_owned()
    } else {
        "Workspaces".to_owned()
    }
}

/// A press, like a right-click, opens the workspace menu under the button: the workspaces in
/// one server's view, the layout in a workspace.
pub(super) fn workspace_split_press(s: &mut Workspace, _: &mut Tx) {
    s.open_workspace_split_menu();
}

/// The workspace button, while multi-server workspaces are on and the bar has room
/// ([`split_fits`]). Its glyph is lit while a workspace is open.
fn workspace_split(s: &Workspace) -> Option<El> {
    if !split_fits(s) {
        return None;
    }
    let ink = rgb(if s.slots.in_workspace() {
        accent()
    } else {
        muted()
    });
    Some(
        bar_button_in(
            "workspace-split",
            &SPLIT_RIGHT,
            "Split workspace",
            &workspace_split_help(s),
            36.,
            false,
            ink,
            workspace_split_press,
        )
        .on_secondary_press(|s: &mut Workspace, _, _| s.open_workspace_split_menu()),
    )
}

/// One chip while a tab out of sight waits on the person, or failing that has errored:
/// `3 need you`, `1 error`. A press opens the Activity list. It is drawn only in the
/// toolbar, never floated over the terminal: a tab can wait for hours.
pub(super) fn activity_chip(s: &Workspace) -> Option<El> {
    let summary = s.activity_chip_shown()?;
    let label = summary.label();
    Some(chip_press(chip(
        row()
            .key("activity-chip")
            .role("button")
            .label(format!("Activity: {label}"))
            .h(28.)
            .px(8.)
            .center_y()
            .hover(tint(0.08))
            .help(format!(
                "{label} · {}",
                s.shortcut_help("Show activity", super::activity_list::ACTION)
            ))
            // The list's first field takes focus, just as it does from Commands.
            .on_press(|s: &mut Workspace| s.show_activity_elsewhere())
            .child(text(label).font(medium(11.5)).color(rgb(summary.tone()))),
    )))
}

/// One chip while a transfer receives, `↓ build.log 42%` or `↓ 3 files`, and none otherwise,
/// like the pending-sequence chip. When the bar is short of room it is `↓ 42%` (see
/// `downloads_view::chip_label`). A press opens the Downloads popover under the chip.
pub(super) fn download_chip(s: &Workspace) -> Option<El> {
    let text_of = super::downloads_view::chip_label(s)?;
    let super::downloads_view::ChipText {
        label,
        short,
        compact,
        percent,
    } = text_of;
    let spoken = match &percent {
        Some(percent) => format!("{label} {percent}"),
        None => label.clone(),
    };
    let spoken = format!("Downloads: {}", spoken.trim_start_matches("↓ "));
    let shown = if compact { short } else { label };
    Some(chip_press(chip(
        row()
            .key("download-chip")
            .role("button")
            .label(spoken.clone())
            .h(28.)
            .max_w(190.)
            .px(8.)
            .gap(5.)
            .center_y()
            .hover(tint(0.08))
            .help(format!("{spoken} · click for the list"))
            .on_layout(|s: &mut Workspace, r| s.downloads.chip = r)
            .on_press(|s: &mut Workspace, tx: &mut Tx| {
                s.open_downloads_from_chip(tx);
                tx.blur();
            })
            // Cut by width in the middle, so a long name keeps its extension and the percent
            // keeps its place.
            .child(
                text(shown)
                    .font(medium(11.5))
                    .color(rgb(ink()))
                    .truncate_middle()
                    .shrink(),
            )
            .children(percent.map(|p| text(p).font(medium(11.5)).color(rgb(muted())))),
    )))
}

/// The innermost active key mode stays visible for as long as it is active, in the toolbar or
/// floating over the pane, whether or not key sequence hints are on: an exclusive mode swallows
/// the keys it does not bind, so its name is how a person knows why nothing answers. The name
/// truncates, and a narrow bar gives the `mode` word's room to the name. The accessible name
/// and the tooltip keep the whole name at every width.
pub fn mode_chip(s: &Workspace) -> Option<El> {
    mode_chip_at(s, MODE_CHIP_FLOOR)
}

/// The mode chip with `floor` as the least it shrinks to.
fn mode_chip_at(s: &Workspace, floor: f32) -> Option<El> {
    if let Some(hint_label) = s.link_hints_chip_label() {
        let words = row()
            .key("mode-chip")
            .role("status")
            .h(28.)
            .shrink()
            .min_w(floor)
            .max_w(150.)
            .px(8.)
            .gap(5.)
            .center_y()
            .label(format!("Link hints: {hint_label}"))
            .help(format!("Link hints ({hint_label}) · Escape to cancel"));
        return Some(chip(
            words.child(
                text(hint_label)
                    .key("mode-name")
                    .font(medium(11.5))
                    .color(rgb(ink()))
                    .truncate(),
            ),
        ));
    }
    if let Some(copy_label) = s.copy_mode_chip_label() {
        let words = row()
            .key("mode-chip")
            .role("status")
            .h(28.)
            .shrink()
            .min_w(floor)
            .max_w(150.)
            .px(8.)
            .gap(5.)
            .center_y()
            .label(format!("Copy mode: {copy_label}"))
            .help(format!("Copy mode ({copy_label}) · Escape or q to leave"));
        return Some(chip(
            words.child(
                text(copy_label)
                    .key("mode-name")
                    .font(medium(11.5))
                    .color(rgb(ink()))
                    .truncate(),
            ),
        ));
    }
    let name = s.key_mode()?;
    let mut words = row()
        .key("mode-chip")
        .role("status")
        .h(28.)
        .shrink()
        .min_w(floor)
        .max_w(150.)
        .px(8.)
        .gap(5.)
        .center_y()
        .label(format!("Key mode: {name}"))
        .help(format!("Key mode {name} · Escape to leave"));
    if !narrow_bar(s) {
        words = words.child(text("mode").font(ui(10.5)).color(rgb(muted())));
    }
    Some(chip(
        words.child(
            text(name.to_owned())
                .key("mode-name")
                .font(medium(11.5))
                .color(rgb(ink()))
                .truncate(),
        ),
    ))
}

/// A pending key sequence remains visible even without the toolbar row.
pub fn sequence_chip(s: &Workspace) -> Option<El> {
    if !s.settings.terminal.key_sequence_hints {
        return None;
    }
    let label = s.bindings.pending_label(s.effective_keymap())?;
    Some(chip(
        el().key("pending-sequence")
            .h(28.)
            .shrink()
            .min_w(SEQUENCE_CHIP_FLOOR)
            .max_w(170.)
            .px(8.)
            .center_y()
            .label(format!("Key sequence: {label}"))
            .help(format!(
                "{label} — waiting for the next key; Escape cancels"
            ))
            .child(
                text(format!("{label} …"))
                    .font(medium(11.5))
                    .color(rgb(ink()))
                    .truncate(),
            ),
    ))
}

/// One chip while a `rex.ui` question waits for the user, styled in `WARNING`.
pub fn prompt_chip(s: &Workspace) -> Option<El> {
    super::prompts::chip(s, narrow_bar(s))
}

/// Only live status chips float when the toolbar is absent, never invisible bar controls.
pub fn floating_status(s: &Workspace) -> Option<El> {
    let mode = mode_chip(s);
    let sequence = sequence_chip(s);
    let prompt = prompt_chip(s);
    let download = download_chip(s);
    if mode.is_none() && sequence.is_none() && prompt.is_none() && download.is_none() {
        return None;
    }
    Some(
        row()
            .gap(8.)
            .children(mode)
            .children(sequence)
            .children(prompt)
            .children(download),
    )
}

pub fn toolbar(s: &Workspace) -> El {
    let fill = s.settings.interface.tabs_fill_available_space && has_tab_track(s);
    let split = workspace_split(s);
    let window_buttons = window_controls::right(s, split.is_some());
    let at_right = !window_buttons.is_empty();
    let show_buttons = !s.settings.interface.hide_toolbar_buttons;
    let has_end = show_buttons || at_right;
    let (split, end_split) = if has_end {
        (None, split)
    } else {
        (split, None)
    };
    row()
        .key("toolbar")
        .w_full()
        .h(TOOLBAR)
        // Window buttons at the left end reach the window's edge themselves.
        .pl(if window_controls::at_left(s) {
            0.
        } else {
            MARGIN
        })
        .pr(if has_end { 0. } else { MARGIN })
        .gap(GAP)
        .center_y()
        .window_drag()
        .children(window_controls::left(s))
        .children(show_buttons.then(|| {
            chrome_button(
                "toggle-sidebar",
                &SIDEBAR,
                &s.shortcut_help("Toggle sidebar", "client.sidebar.toggle"),
                30.,
                |s, tx| s.perform(Intent::Sidebar, tx),
            )
        }))
        .children(show_buttons.then(|| identity(s)))
        // A part that is absent is no child at all: an empty one would still take a gap.
        .children(has_tab_track(s).then(|| tab_track(s, 34., 28.)))
        .children(mode_chip_at(s, mode_chip_floor(s)))
        .children(sequence_chip(s))
        .children(prompt_chip(s))
        .children(activity_chip(s))
        .children(download_chip(s))
        // Always at least 48pt of window to drag, outside the tabs.
        .child(
            el().key("title-drag")
                .grow(if fill { 0. } else { 1. })
                .min_w(DRAG_SPACE)
                .h_full(),
        )
        .children(split)
        .children(has_end.then(|| {
            let mut end = row().center_y().children(end_split);
            if show_buttons {
                end = end
                    .child(bar_button(
                        "commands",
                        &COMMAND,
                        "Commands",
                        &s.shortcut_help("Commands, sessions and tabs", "client.palette.toggle"),
                        36.,
                        false,
                        |s, _| s.picker(false),
                    ))
                    .child(bar_button(
                        "new-tab",
                        &PLUS,
                        "New tab",
                        &s.shortcut_help("New tab", "client.tab.new"),
                        36.,
                        false,
                        |s, tx| s.perform(Intent::NewWindow, tx),
                    ))
                    .child(bar_button(
                        "settings",
                        &SETTINGS,
                        "Settings",
                        &s.shortcut_help("Settings", "client.settings"),
                        36.,
                        false,
                        |s, tx| s.perform(Intent::Settings, tx),
                    ));
            }
            end.children(window_buttons)
                .pr(if at_right { 0. } else { MARGIN })
        }))
}

impl Workspace {
    pub fn scroll_tabs(&mut self, direction: i32, tx: &mut Tx) {
        let step = (self.tab_strip.viewport * 0.6).max(80.);
        let [offset, max] = self.tab_pos.get();
        tx.scroll_to_x("tabs", (offset + step * direction as f32).clamp(0., max));
    }
}
