//! The pane area: server-placed terminals as floating cards in 8pt gutters, each with a header
//! (its program's glyph, label, activity, exception pill and the pane's buttons), drag handles
//! in the gutters, and empty states. A tab with a single pane draws it edge to edge instead.
//! Compact density removes card decorations and gaps from every placement. Where a header is,
//! and whether it is a row or floats over the terminal, is `pane_header`'s to say.
//! Cards spring when the layout changes; the terminal grid inside never animates.
use super::{
    activity::{PaneProgram, pane_activity, progress_bar, tab_progress, tab_word},
    drag, find, floating_drag, pane_focus,
    pane_header::{self, Placement, full_bleed},
    panel::{Form, Intent, PanelKind},
    slots::{SLOT_HEADER, SlotCtx, SlotDrag, SlotState},
    tab_icons,
    term::{self, CursorLook, GridLook, Metrics, MouseGesture},
    theme::*,
    widgets::{Pill, glyph, pill},
    workspace::{DividerDrag, Workspace},
};
use rex_rune::{
    connection::Command,
    layers, layout,
    settings::{PaneDensity, PaneHeader},
    terminal::selection::Phase as SelectionPhase,
};
use rexrs::api::session::Window;
use rune::{Cursor, El, Phase, PointerButton, PointerEvent, Tx, WheelEvent, col, el, row, text};
use std::borrow::Cow;

/// The area cards are laid out in, in the pane area's own points.
pub(super) fn inner(s: &Workspace) -> [f32; 4] {
    inner_in(s, s.area)
}

fn inner_in(s: &Workspace, area: [f32; 4]) -> [f32; 4] {
    let [_, _, aw, ah] = area;
    if s.settings.pane_density == PaneDensity::Compact {
        return [0., 0., aw, ah];
    }
    [
        MARGIN,
        super::toolbar_reveal::top_margin(s),
        (aw - 2. * MARGIN).max(0.),
        (ah - MARGIN - super::toolbar_reveal::top_margin(s)).max(0.),
    ]
}

/// A placement's card rect: its share of the inner area, inset by half a gutter wherever it
/// meets another card.
pub fn card_rect(s: &Workspace, rect: [f64; 4]) -> [f32; 4] {
    card_rect_in(s, s.area, rect)
}

fn card_rect_in(s: &Workspace, area: [f32; 4], rect: [f64; 4]) -> [f32; 4] {
    let [ix, iy, iw, ih] = inner_in(s, area);
    let [x, y, w, h] = rect;
    let half = if s.settings.pane_density == PaneDensity::Compact {
        0.
    } else {
        GUTTER / 2.
    };
    let (l, t) = (x > 1e-6, y > 1e-6);
    let (r, b) = (x + w < 1. - 1e-6, y + h < 1. - 1e-6);
    let mut c = [
        ix + x as f32 * iw,
        iy + y as f32 * ih,
        w as f32 * iw,
        h as f32 * ih,
    ];
    if l {
        c[0] += half;
        c[2] -= half;
    }
    if t {
        c[1] += half;
        c[3] -= half;
    }
    if r {
        c[2] -= half;
    }
    if b {
        c[3] -= half;
    }
    c[2] = c[2].max(0.);
    c[3] = c[3].max(0.);
    c
}

enum CardState {
    Focused,
    Target,
    Plain,
}

#[allow(clippy::too_many_arguments)]
fn header(
    s: &Workspace,
    cx: SlotCtx<'_>,
    window: &Window,
    block: &str,
    width: f32,
    (focused, faded): (bool, bool),
    m: &Metrics,
    lead: f32,
) -> El {
    let label = pane_name_in(s, cx, window, block);
    let activity = pane_activity(cx.model, block);
    let word = pane_word_of(s, cx.model, block);
    let chip = pane_header::zoomed_chip(window, block);
    let id = block.to_owned();
    let menu_id = block.to_owned();
    let fade = pane_header::header_opacity_in(s, &cx.key(block), faded);
    let slot = cx.id;
    let key = cx.key(block);
    let h = row()
        .key(format!("pane-header:{block}"))
        .hover_group()
        .w_full()
        .h(CARD_HEADER)
        // On a card the glyph clears the corner; edge to edge it lines up with the
        // terminal's text under it, and the name follows it.
        .pl(lead)
        // The trailing buttons stay clear of the card's 12 pt corner, where a hover fill
        // 4 pt from the edge all but touched the curve of the border.
        .pr(pane_header::HEADER_TAIL)
        .gap(pane_header::HEADER_GAP)
        .center_y()
        .preserve_focus_on_press(true);
    let h = if cx.focused
        && let Some((host_id, layer_id)) = floating_drag::draggable_header(s, window, block)
    {
        // Clicks under the drag slop still focus the pane on release; drags send only
        // `ResizeLayer` and never fire an accidental focus press on a horizontal move.
        floating_drag::attach_drag(h, host_id, layer_id, id, layers::Grip::Move)
    } else {
        let h = if cx.focused
            && drag::tiled_split(window)
            && layers::layer_of(window, block).is_some_and(|layer| layer.kind == "tiled")
            && let Some(window) = &window.window_id
        {
            let item = drag::Item::Pane(cx.host_id, window.clone(), id.clone());
            let h = if s.rearrange.dimmed(&item) {
                h.opacity(0.85)
            } else {
                h
            };
            drag::attach(h, item)
        } else {
            h
        };
        h.on_press(move |s: &mut Workspace, tx: &mut Tx| {
            if let Some(slot) = slot {
                s.focus_slot(slot, tx);
            }
            s.clear_focus_history_walk();
            if s.focused_key().as_ref() != Some(&key) {
                s.exit_copy_mode();
                if let Some(t) = s.terminals.get(&key) {
                    let _ = t.connection.commands.focus();
                }
            }
            tx.blur();
        })
    }
    .on_secondary_press(move |s: &mut Workspace, p, tx| {
        if let Some(slot) = slot {
            s.focus_slot(slot, tx);
        }
        s.pane_menu(menu_id.clone(), Some((p.x, p.y)))
    });
    // The pane's own program before its name, as the title row draws the lone pane's: the
    // tab glyph rule, lit with its pane, and faded with the name where headers fade. The
    // glyph is decided from the room the row will have: its pads and gaps, the buttons it
    // draws, and the word, chip and reconnecting strip beside the name. A header too narrow
    // for all of them keeps its name and buttons instead, where the glyph would push Close out
    // of the pane or Retry over the buttons.
    let strip = strip_in(s, cx, block, width, m);
    let extras = pane_header::extras(
        word.as_ref().map(|(word, _)| word.as_ref()),
        chip.is_some(),
        strip.as_ref().map(|_| label.as_str()),
    );
    let h = if pane_header::glyph_fits(width, lead, pane_header::buttons(width), extras) {
        let icons = tab_icons::icons_of(
            &[PaneProgram::of(cx.model, block)],
            s.settings.interface.tab_icon_count.min(1),
        );
        tab_icons::append_restoring(
            h,
            &format!("pane-icon:{block}"),
            &icons,
            focused,
            s.settings.interface.tab_icon_color,
            fade,
        )
    } else {
        h
    }
    .child(
        text(label.clone())
            .key(format!("pane-name:{block}"))
            .font(medium(11.5))
            .color(rgb(if focused { ink() } else { muted() }).alpha(fade))
            .group_color(rgb(if focused { ink() } else { muted() }))
            .truncate()
            .help_when_truncated(label)
            .shrink(),
    );
    let h = match chip {
        Some(chip) => h.child(chip),
        None => h,
    };
    // The label truncates first; the word always stays whole.
    let h = match &word {
        Some(word) => h.child(pane_word_el(cx.model, block, word, 11.)),
        None => h,
    }
    .child(el().grow(1.));
    let h = match strip {
        Some(strip) => h.child(strip),
        None => h,
    };
    let h = match tab_progress(&activity).filter(|_| s.settings.notifications.show_in_tabs) {
        Some(progress) => h.child(progress_bar(
            format!("pane-progress:{block}"),
            progress,
            14.,
        )),
        None => h,
    };
    h.child(pane_header::actions_in(
        s,
        cx,
        window,
        block,
        width,
        (focused, faded),
    ))
}

fn pane_name_in(s: &Workspace, cx: SlotCtx<'_>, window: &Window, block: &str) -> String {
    if cx.id.is_none() {
        return s.pane_name(block);
    }
    window
        .layers
        .iter()
        .flat_map(|l| &l.blocks)
        .find(|b| b.block_id.as_deref() == Some(block))
        .map_or_else(
            || "Terminal".into(),
            |b| super::activity::pane_name(cx.model, b, s.generated_titles()),
        )
}

/// The tab's words for this pane alone, at `size`; Done and Bell stay with the tab, which
/// they latch.
pub(super) fn pane_word(s: &Workspace, block: &str, size: f32) -> Option<El> {
    let word = pane_word_of(s, s.model(), block)?;
    Some(pane_word_el(s.model(), block, &word, size))
}

/// The word this pane's header draws beside its name, with its colour, when **Show activity in
/// tabs** shows words at all.
fn pane_word_of(
    s: &Workspace,
    model: &rex_rune::connection::HostModel,
    block: &str,
) -> Option<(Cow<'static, str>, u32)> {
    tab_word(&pane_activity(model, block), false, false)
        .filter(|_| s.settings.notifications.show_in_tabs)
}

/// That word as an element, with the program's message as its tooltip.
fn pane_word_el(
    model: &rex_rune::connection::HostModel,
    block: &str,
    (word, colour): &(Cow<'static, str>, u32),
    size: f32,
) -> El {
    let w = text(word.clone())
        .key(format!("pane-word:{block}"))
        .font(medium(size))
        .color(rgb(*colour));
    match pane_activity(model, block).msg.clone() {
        Some(msg) => w.help(msg),
        None => w,
    }
}

/// The exception strip for a pane that is reconnecting, with its Retry action.
pub(super) fn strip(s: &Workspace, block: &str, width: f32, m: &Metrics) -> Option<El> {
    strip_in(s, s.slot_ctx(None)?, block, width, m)
}

fn strip_in(s: &Workspace, cx: SlotCtx<'_>, block: &str, width: f32, m: &Metrics) -> Option<El> {
    let key = cx.key(block);
    let slot = cx.id;
    let t = s.terminals.get(&key);
    let status = t.map(|t| t.status());
    let pill_label = status.as_ref().and_then(|st| {
        let hidden = t.map_or(0, |t| t.hidden_rows(m.cell));
        let rows = if hidden > 0 {
            format!(
                " · {hidden} row{} hidden",
                if hidden == 1 { "" } else { "s" }
            )
        } else {
            String::new()
        };
        (!st.live).then(|| (format!("Reconnecting · input paused{rows}"), "Retry"))
    });
    pill_label.map(|(msg, action)| {
        let target = key.clone();
        let status_text = status.map(|s| s.status).unwrap_or_default();
        let mut p = row()
            .key("strip")
            .h(22.)
            .pl(10.)
            .pr(3.)
            .gap(8.)
            .center_y()
            .radius(11.)
            .fill(rgb(mix(warning(), card(), 0.1)))
            .border(1., rgb(warning()).alpha(0.35))
            .shrink()
            .min_w(0.);
        if width >= 360. {
            p = p.child(
                text(msg)
                    .font(medium(11.))
                    .color(rgb(warning()))
                    .truncate()
                    .shrink()
                    .help(status_text),
            );
        }
        p.child(
            pill(
                &format!("strip-action:{block}"),
                action,
                Pill::Warning,
                18.,
                move |s: &mut Workspace, tx: &mut Tx| {
                    if let Some(slot) = slot {
                        s.focus_slot(slot, tx);
                    }
                    s.terminal_command(&target, Command::Reconnect);
                    tx.blur();
                },
            )
            .focusable(false)
            .preserve_focus_on_press(true)
            .tab_index(-1),
        )
    })
}

pub(super) fn outlines(s: &Workspace, window: &Window, flat: bool) -> bool {
    s.settings.highlights_active_pane() && (!flat || layout::placements(window, None).0.len() > 1)
}

/// `card_bleed` fills the pane area. Compact density also draws flat, at its own bounds.
/// `faded` is whether Fade inactive panes dims this pane, decided once for its slot.
#[allow(clippy::too_many_arguments)]
fn pane_card(
    s: &Workspace,
    cx: SlotCtx<'_>,
    window: &Window,
    block: &str,
    rect: [f32; 4],
    m: &Metrics,
    state: CardState,
    input: bool,
    card_bleed: bool,
    faded: bool,
) -> El {
    let bleed = card_bleed || s.settings.pane_density == PaneDensity::Compact;
    let lead = pane_header::lead(s, card_bleed);
    let key = cx.key(block);
    let slot = cx.id;
    // The search field has the terminal's top-right corner, so nothing floats over it.
    let searching = cx.focused && s.terminals.get(&key).is_some_and(|t| t.search.is_some());
    let placement = match pane_header::placement_in(s, cx, window, block) {
        Placement::Floating if searching && (!cx.focused || s.grabbed_header() != Some(block)) => {
            Placement::None
        }
        placement => placement,
    };
    let headed = placement == Placement::Row;
    let id = block.to_owned();
    let (drop_id, hover_id) = (block.to_owned(), key.clone());
    let focused = matches!(state, CardState::Focused);
    let mut c = col()
        .key(format!("pane:{block}"))
        .absolute(rect[0], rect[1])
        .size(rect[2], rect[3])
        .fill(rgb(card()))
        .motion(SNAPPY)
        // Cards appear and leave at once (a tab or session switch never crossfades terminals);
        // only a card that stays springs to its new place.
        .transition(no_presence())
        .on_secondary_press(move |s: &mut Workspace, p, tx| {
            if let Some(slot) = slot {
                s.focus_slot(slot, tx);
            }
            s.pane_menu(id.clone(), Some((p.x, p.y)))
        })
        .on_drop_hover(move |s: &mut Workspace, inside, _| {
            if inside && !s.in_copy_mode() {
                s.drop_hover = Some(hover_id.clone());
            } else if s.drop_hover.as_ref() == Some(&hover_id) {
                s.drop_hover = None;
            }
        })
        .on_drop_files(move |s: &mut Workspace, paths, tx| {
            if let Some(slot) = slot {
                s.focus_slot(slot, tx);
            }
            s.drop_hover = None;
            s.drop_files(&drop_id, paths);
        });
    // Only the slot with the keyboard follows the pointer; another slot's panes wait for a
    // click, which focuses their slot first.
    if cx.focused {
        c = pane_focus::follow(s, c, key.clone());
    }
    // A flat single pane has no neighbour to distinguish; cards (including zoomed
    // cards) retain the existing density-following cue unless explicitly overridden.
    let outlined = focused && outlines(s, window, bleed);
    let ring = bleed && (outlined || s.drop_hover.as_ref() == Some(&key));
    if !bleed {
        c = c
            .radius(CARD_RADIUS)
            .continuous_corners()
            .clip_rounded(CARD_RADIUS);
        c = match state {
            CardState::Focused if outlined => c
                .border_gradient(1., rgb(accent()).alpha(0.85), rgb(accent()).alpha(0.5))
                .box_shadow(shadow(0., 0., 24., rgb(accent()).alpha(0.2)))
                .box_shadow(shadow(0., 14., 40., drop_shadow(0.55))),
            CardState::Target => c.border(1., rgb(accent()).alpha(0.85)).box_shadow(shadow(
                0.,
                10.,
                30.,
                drop_shadow(0.45),
            )),
            CardState::Focused | CardState::Plain => c
                .border_gradient(1., tint(0.10), tint(0.035))
                .box_shadow(shadow(0., 10., 30., drop_shadow(0.45))),
        };
    }
    let clear = if headed {
        pane_header::clearance_in(cx.area, rect)
    } else {
        0.
    };
    if headed {
        if clear > 0. {
            c = c.child(el().key("pane-header-clear").w_full().h(clear));
        }
        c = c.child(header(
            s,
            cx,
            window,
            block,
            rect[2],
            (focused, faded),
            m,
            lead,
        ));
    }
    let c = match s.terminals.get(&key) {
        Some(t) => {
            let keyboard =
                input && s.window_focused && !t.search.as_ref().is_some_and(|edit| edit.focused);
            let cursor = if keyboard {
                CursorLook::Block
            } else {
                CursorLook::Hollow
            };
            let colors = s.term_colors();
            let look = GridLook {
                cursor: Some(cursor),
                cursor_force: s
                    .settings
                    .terminal
                    .cursor_force
                    .then(|| s.settings.terminal.cursor_style.shape()),
                ime: (keyboard && !s.copy_mode_on(&key) && !s.link_hints_on(&key))
                    .then(|| s.terminal_option_as_alt()),
                colors,
            };
            let (k1, k2, k3) = (key.clone(), key.clone(), key.clone());
            let (k4, k5, k6) = (key.clone(), key.clone(), key.clone());
            let menu_block = block.to_owned();
            let mut grid = el()
                .key(format!("grid:{block}"))
                .label({
                    // An untitled pane is already called "Terminal".
                    let name = pane_name_in(s, cx, window, block);
                    if name == "Terminal" {
                        name
                    } else {
                        format!("Terminal {name}")
                    }
                })
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                // A program that tracks the mouse owns the pointer, as in Ghostty; a link under
                // Ctrl is the exception.
                .cursor(if t.link.is_some() {
                    Cursor::Pointer
                } else if t.tracking() {
                    Cursor::Default
                } else {
                    Cursor::Text
                });
            // Middle presses go to mouse-reporting programs, or opt-in PRIMARY paste.
            if t.tracking() || s.primary_selection() {
                grid = grid.pointer_buttons([PointerButton::Middle]);
            }
            let grid = grid
                // The terminal never animates: not its cells, colours or place, even while the
                // card around it springs. The card clips it.
                .instant_changes()
                .motion(STILL)
                .on_layout_tx(move |s: &mut Workspace, r, tx| {
                    let cell = s.metrics().cell;
                    let Some(t) = s.terminals.get_mut(&k1) else {
                        return;
                    };
                    // Moving the origin or changing unused cell slack needs no second
                    // view pass. Repeated padding steps otherwise consume Rune's layout
                    // feedback budget before the next whole row/column changes.
                    let old_grid = ((t.rect[2] / cell.0).floor(), t.visible_rows(cell));
                    let old_corner = t.find.corner;
                    t.rect = r;
                    t.resize_if_owner(cell);
                    let same_grid = old_grid == ((r[2] / cell.0).floor(), t.visible_rows(cell));
                    s.place_find(&k1);
                    if same_grid && s.terminals[&k1].find.corner == old_corner {
                        tx.live_only();
                    }
                })
                .on_drag(move |s: &mut Workspace, d, tx| {
                    if d.phase == Phase::Down
                        && let Some(slot) = slot
                    {
                        s.focus_slot(slot, tx);
                    }
                    let cell = s.metrics().cell;
                    let focused = s.focused_key().as_ref() == Some(&k2);
                    let copies = s.settings.terminal.copy_on_selection || s.primary_selection();
                    let button = match tx.button() {
                        PointerButton::Primary => "left",
                        PointerButton::Middle => "middle",
                        _ => return,
                    };
                    if d.phase == Phase::Down {
                        s.clear_focus_history_walk();
                        if s.in_link_hints() {
                            s.exit_link_hints();
                        }
                    }
                    if s.in_copy_mode() {
                        if button == "middle" {
                            if let Some(t) = s.terminals.get_mut(&k2) {
                                t.primary_press = None;
                                t.mouse = None;
                            }
                            return;
                        }
                        if d.phase == Phase::Down {
                            let same_pane = s.copy_mode_on(&k2);
                            s.exit_copy_mode();
                            if let Some(t) = s.terminals.get_mut(&k2) {
                                if !same_pane && !focused {
                                    let _ = t.connection.commands.focus();
                                }
                                t.mouse = None;
                                t.mouse_cell = Some(t.cell_at(d.x, d.y, cell));
                                t.pressed_link = None;
                                t.primary_press = None;
                                t.selecting = false;
                            }
                        }
                        return;
                    }
                    let mods = tx.mods();
                    let ctrl_target = (d.phase == Phase::Down
                        && button == "left"
                        && super::platform::keys::primary(mods))
                    .then(|| s.terminal_target_at(&k2, d.x, d.y, cell))
                    .flatten();
                    let Some(at) = s.terminals.get(&k2).map(|t| t.cell_at(d.x, d.y, cell)) else {
                        return;
                    };
                    if d.phase == Phase::Down {
                        let Some(t) = s.terminals.get_mut(&k2) else {
                            return;
                        };
                        t.primary_press =
                            (button == "middle" && !t.tracking()).then_some((d.x, d.y));
                        if !focused {
                            let _ = t.connection.commands.focus();
                        }
                        // Ctrl+click opens a link or file path, even over a program that tracks the mouse.
                        t.pressed_link = None;
                        if let Some((_, link, target)) = ctrl_target {
                            t.clear_selection();
                            t.mouse = None;
                            t.pressed_link = Some((link.uri, target));
                            return;
                        }
                        // Shift keeps local selection, as Ghostty and xterm do.
                        if t.tracking() && !mods.shift && t.status().live {
                            t.clear_selection();
                            t.mouse = Some(MouseGesture { button });
                            t.send_mouse("press", Some(button), at, mods);
                            return;
                        }
                        t.mouse = None;
                    }
                    // A Ctrl+press on a link/path opens it if released over the same target.
                    let pressed_uri = s
                        .terminals
                        .get(&k2)
                        .and_then(|t| t.pressed_link.as_ref().map(|(uri, _)| uri.clone()));
                    if let Some(uri) = pressed_uri {
                        if d.phase != Phase::Up {
                            tx.live_only();
                            return;
                        }
                        let same = s
                            .terminal_target_at(&k2, d.x, d.y, cell)
                            .is_some_and(|(_, l, _)| l.uri == uri);
                        let target = s
                            .terminals
                            .get_mut(&k2)
                            .and_then(|t| t.pressed_link.take())
                            .filter(|_| same)
                            .map(|(_, target)| target);
                        if let Some(target) = target {
                            s.open_clicked_target(k2.clone(), target, tx);
                        }
                        return;
                    }
                    let Some(t) = s.terminals.get_mut(&k2) else {
                        return;
                    };
                    if let Some(gesture) = t.mouse {
                        match d.phase {
                            Phase::Move => {
                                // The view reads nothing a forwarded drag changes.
                                tx.live_only();
                                if t.mouse_cell != Some(at) {
                                    t.send_mouse("motion", Some(gesture.button), at, mods)
                                }
                            }
                            Phase::Up => {
                                t.mouse = None;
                                t.send_mouse("release", Some(gesture.button), at, mods);
                            }
                            _ => {}
                        }
                        return;
                    }
                    if button != "left" {
                        if let Some((x, y)) = t.primary_press
                            && (d.x - x).hypot(d.y - y) > 3.
                        {
                            t.primary_press = None;
                        }
                        if d.phase == Phase::Up {
                            let paste = t.primary_press.take().is_some() && !t.tracking();
                            if paste {
                                s.paste_primary(&k2.1);
                            }
                        }
                        return;
                    }
                    // Focus loss cancels the gesture, including later motion and release.
                    if d.phase != Phase::Down && !t.selecting {
                        return;
                    }
                    let i = t.index(d.x, d.y, cell);
                    let phase = match d.phase {
                        Phase::Down => {
                            t.begin_selection(i, d.clicks);
                            SelectionPhase::Down(d.clicks)
                        }
                        Phase::Move => {
                            t.extend_selection(i);
                            SelectionPhase::Move
                        }
                        Phase::Up => SelectionPhase::Up,
                    };
                    t.selection_event(phase, d.x, d.y, cell);
                    if copies && d.phase == Phase::Up {
                        t.want_selected_text();
                    }
                })
                // Pointer motion with no button held: Ctrl shows the link under it, and programs
                // that track every move (1003) hear it (the server drops it for the others).
                // Only the focused pane reports it.
                .on_pointer_move_local(move |s: &mut Workspace, p: PointerEvent, tx: &mut Tx| {
                    if s.terminals.get(&k4).is_none_or(|t| t.selecting) {
                        tx.live_only();
                        return;
                    }
                    let cell = s.metrics().cell;
                    let focused = s.focused_key().as_ref() == Some(&k4);
                    let in_copy = s.copy_mode_on(&k4);
                    // Holding Ctrl shows the link or file path a click would open.
                    let hovered = if super::platform::keys::primary(tx.mods()) {
                        s.terminal_target_at(&k4, p.x, p.y, cell)
                            .map(|(index, link, _)| (index, link))
                    } else {
                        None
                    };
                    let Some(t) = s.terminals.get_mut(&k4) else {
                        tx.live_only();
                        return;
                    };
                    let same = hovered.as_ref().map(|(_, l)| l) == t.link.as_ref().map(|(_, l)| l);
                    t.link = hovered;
                    if same {
                        tx.live_only();
                    }
                    let at = t.cell_at(p.x, p.y, cell);
                    if in_copy
                        || tx.mods().shift
                        || !focused
                        || t.mouse.is_some()
                        || !t.tracking()
                        || !t.status().live
                    {
                        if in_copy {
                            t.mouse_cell = Some(at);
                        }
                        return;
                    }
                    if t.mouse_cell != Some(at) {
                        t.send_mouse("motion", None, at, tx.mods());
                    }
                })
                .on_hover_change(move |s: &mut Workspace, inside: bool, _: &mut Tx| {
                    if !inside && let Some(t) = s.terminals.get_mut(&k6) {
                        t.link = None;
                    }
                })
                // Right-click opens the pane menu, even over a program that tracks the mouse;
                // Shift+right-click goes to such a program (sent on release, when Rune reports
                // it).
                .on_secondary_press_local(move |s: &mut Workspace, p: PointerEvent, tx: &mut Tx| {
                    if let Some(slot) = slot {
                        s.focus_slot(slot, tx);
                    }
                    s.clear_focus_history_walk();
                    let cell = s.metrics().cell;
                    let mods = tx.mods();
                    let focused = s.focused_key().as_ref() == Some(&k5);
                    if s.copy_mode_on(&k5) && mods.shift {
                        return;
                    }
                    if let Some(t) = s.terminals.get_mut(&k5)
                        && t.tracking()
                        && mods.shift
                        && t.status().live
                    {
                        if !focused {
                            s.exit_copy_mode();
                            if let Some(t) = s.terminals.get_mut(&k5) {
                                let _ = t.connection.commands.focus();
                            }
                        }
                        if let Some(t) = s.terminals.get_mut(&k5) {
                            let at = t.cell_at(p.x, p.y, cell);
                            t.clear_selection();
                            t.send_mouse("press", Some("right"), at, mods);
                            t.send_mouse("release", Some("right"), at, mods);
                        }
                        return;
                    }
                    let w = p.window();
                    s.pane_menu(menu_block.clone(), Some((w.x, w.y)));
                })
                .on_wheel(move |s: &mut Workspace, e: WheelEvent, tx| {
                    let scale = if e.precise { s.ui_scale() } else { 1. };
                    let cell = s.metrics().cell;
                    let in_copy = s.copy_mode_on(&k3);
                    let lines = {
                        let Some(t) = s.terminals.get_mut(&k3) else {
                            return false;
                        };
                        t.scroll -= e.dy / (cell.1 * scale);
                        let lines = t.scroll.trunc();
                        if lines != 0. {
                            t.scroll -= lines;
                        }
                        lines
                    };
                    // Whether this turn changed what the view draws. A turn that only
                    // accumulates a sub-line delta, or forwards to the program, draws
                    // nothing new: its frame arrives with the program's output.
                    let mut visible = in_copy && lines != 0.;
                    if lines != 0. {
                        s.clear_focus_history_walk();
                        if s.in_link_hints() {
                            s.exit_link_hints();
                        }
                        if in_copy {
                            s.copy_mode_scroll(lines as i32);
                        } else if let Some(t) = s.terminals.get_mut(&k3) {
                            let at = t.cell_at(e.x, e.y, cell);
                            let notice = t.notice.clone();
                            t.scroll_wheel(at, lines as i32, e.mods.shift);
                            visible = t.notice != notice;
                        }
                    }
                    if !visible {
                        tx.live_only();
                    }
                    true
                })
                .child(term::grid(&format!("g{block}"), t, m, look));
            let (pad_x, pad_y) = s.settings.padding();
            // The card draws a background of its own colour, edge included; any other sits
            // inside the card's border, never over it.
            let fill = t.body(&colors);
            // Keep each inset distinct: the find bar and its apron share the grid's
            // origin and available size, including a differently coloured body's border.
            let (edge, radius) = if bleed {
                (0., 0.)
            } else {
                (1., CARD_RADIUS - 1.)
            };
            // Under a header row the fill starts square, at the row; with none it has the
            // card's top corners too and stays inside the top border.
            let (above, crown) = if headed { (0., 0.) } else { (edge, radius) };
            // An inactive pane's veil covers the terminal's fill and nothing of the card's
            // border: the fill's own box, or the card's inside where the card is the fill.
            let veil = faded.then(|| {
                let inset = if fill == card() {
                    [edge, above, edge, edge]
                } else {
                    [0.; 4]
                };
                pane_focus::veil(block, fill, inset, [crown, crown, radius, radius])
            });
            let (body, top, side, lead, foot) = if fill == card() {
                (col().w_full().px(pad_x).pb(pad_y), pad_y, pad_x, 0., pad_y)
            } else {
                (
                    col()
                        .self_stretch()
                        .mx(edge)
                        .mb(edge)
                        .mt(above)
                        .px((pad_x - edge).max(0.))
                        .pb((pad_y - edge).max(0.))
                        .corners([crown, crown, radius, radius])
                        .continuous_corners()
                        .fill(rgb(fill)),
                    (pad_y - above).max(0.),
                    edge + (pad_x - edge).max(0.),
                    above,
                    edge + (pad_y - edge).max(0.),
                )
            };
            // The grid and Find share one layout box, but the bar is not a child
            // of the grid's pointer target and cannot send mouse input to a program.
            let content = el().grow(1.).w_full().min_h(0.).child(grid);
            let content = match s
                .link_hints
                .as_ref()
                .filter(|session| cx.focused && session.key == key)
            {
                Some(session) => content.child(super::hints::overlay(
                    session,
                    m.cell,
                    t.display_row(m.cell),
                    t.visible_rows(m.cell),
                )),
                None => content,
            };
            let content = match t.search.as_ref().filter(|_| cx.focused) {
                Some(edit) => {
                    let above = if headed { CARD_HEADER + clear } else { 0. } + lead + top;
                    let pane = find::Pane {
                        size: (
                            (rect[2] - 2. * side).max(0.),
                            (rect[3] - above - foot).max(0.),
                        ),
                        cell: m.cell,
                        lowered: find::lowered_in(s, cx, window, block, t),
                    };
                    content
                        .child(find::apron(block, t, pane, fill))
                        .child(find::bar(s, block, &key, edit, t, pane))
                }
                None => content,
            };
            c.child(
                body.grow(1.)
                    .min_h(0.)
                    .pt(top)
                    .instant_changes()
                    .motion(STILL)
                    .child(content)
                    .children(veil),
            )
        }
        None => c.child(
            col().grow(1.).center().child(
                text(if cx.model.connected {
                    "Opening terminal…"
                } else {
                    "Waiting for host…"
                })
                .font(ui(13.))
                .color(rgb(muted())),
            ),
        ),
    };
    // Flat terminal backgrounds cover the card's own paint. Draw the cue over
    // them without adding an inset or changing the grid when focus moves.
    let c = if ring {
        c.child(
            el().key(format!("pane-outline:{block}"))
                .absolute(0., 0.)
                .size(rect[2], rect[3])
                .border(1., rgb(accent()).alpha(0.85))
                .inert()
                .motion(STILL),
        )
    } else {
        c
    };
    // With no header to hold it, the strip floats over the pane's top-right corner.
    let c = match strip_in(s, cx, block, rect[2], m).filter(|_| placement == Placement::None) {
        Some(strip) => c.child(strip.pin(None, Some(8.), Some(12.), None)),
        None => c,
    };
    let top = pane_header::clearance_in(cx.area, rect);
    let floating = (placement == Placement::Floating).then(|| {
        pane_header::floating(
            header(s, cx, window, block, rect[2], (focused, faded), m, lead),
            !bleed,
            top,
        )
    });
    if !headed && !searching && s.settings.pane_header == PaneHeader::OnHover {
        // A hover band only sees its own target or descendants. The floating
        // header stays inside it so showing it does not report a hover leave.
        c.child(pane_header::reveal_band(key, top).children(floating))
    } else {
        c.children(floating)
    }
}

fn empty_in(s: &Workspace, cx: SlotCtx<'_>) -> El {
    if let Some(slot) = cx.id {
        let host = cx.host;
        let close = (Intent::CloseSlot(slot), "Close slot");
        let choose = (Intent::SlotPicker(slot), "Choose a session");
        let (title, detail, (action, label), second) =
            match s.slot_state(slot).unwrap_or(SlotState::Vacant) {
                SlotState::Offline => (
                    "Host unavailable",
                    cx.model.status.clone(),
                    (Intent::RetryHost(host), "Retry connection"),
                    None,
                ),
                SlotState::Vacant => (
                    "Choose a session",
                    "Or drag one here from the sidebar.".to_owned(),
                    choose,
                    None,
                ),
                SlotState::Missing => {
                    let label = s
                        .slots
                        .get(slot)
                        .and_then(|slot| slot.saved.as_ref())
                        .map(|saved| {
                            if saved.label.is_empty() {
                                saved.session.clone()
                            } else {
                                saved.label.clone()
                            }
                        })
                        .unwrap_or_default();
                    (
                        "Session not found",
                        format!(
                            "\"{label}\" is no longer on {}.",
                            s.settings.hosts[host].label
                        ),
                        choose,
                        Some(close),
                    )
                }
                SlotState::Opening => ("Opening session…", String::new(), choose, None),
                SlotState::NoTabs | SlotState::Bound => (
                    "This session has no tabs",
                    String::new(),
                    (Intent::NewWindow, "New tab"),
                    None,
                ),
            };
        let setup = if s.can_start_ssh(host) {
            Some(("Start personal server…", Intent::StartSsh(host)))
        } else if s.can_install_ssh(host) {
            Some(("Install Rex on this host…", Intent::InstallSsh(host)))
        } else if s.can_check_key(host).is_some() {
            Some(("Check host key…", Intent::HostKey(host)))
        } else {
            None
        };
        return col()
            .key(format!("slot-empty:{}", slot.0))
            .w_full()
            .h_full()
            .center()
            .gap(6.)
            .child(
                text(title)
                    .font(medium(13.))
                    .color(rgb(ink()))
                    .truncate()
                    .max_w((cx.area[2] - 12.).max(0.)),
            )
            .children((!detail.is_empty() && cx.area[3] >= 100.).then(|| {
                text(detail.clone())
                    .font(ui(11.))
                    .color(rgb(muted()))
                    .truncate()
                    .max_w((cx.area[2] - 16.).max(0.))
                    .help(detail)
            }))
            .child(slot_button(
                "slot-empty-action".into(),
                label,
                move |s, tx| {
                    if matches!(action, Intent::NewWindow) {
                        s.focus_slot(slot, tx);
                    }
                    s.perform(action.clone(), tx);
                },
            ))
            .children(second.map(|(action, label)| {
                slot_button("slot-empty-close".into(), label, move |s, tx| {
                    s.perform(action.clone(), tx)
                })
            }))
            .children(setup.map(|(label, action)| {
                slot_button("slot-empty-ssh".into(), label, move |s, tx| {
                    s.perform(action.clone(), tx)
                })
            }));
    }
    let model = s.model();
    let (title, detail, label, intent) = if !model.connected {
        (
            "Host unavailable",
            model.status.clone(),
            "Retry connection",
            Intent::Retry,
        )
    } else if model.selected.is_some() {
        (
            "This session has no tabs",
            "Create a tab to start a terminal.".into(),
            "New tab",
            Intent::NewWindow,
        )
    } else if model.sessions.is_empty() {
        (
            "Your workspace starts here",
            "Create a session on this host to begin.".into(),
            "New session",
            Intent::NewSession,
        )
    } else {
        let (title, what) = if s.by_state() {
            ("Choose a terminal", "a terminal")
        } else {
            ("Choose a session", "a session")
        };
        (
            title,
            match s.shortcut_detail("session.switch", &serde_json::Value::Null) {
                keys if keys.is_empty() => format!("Select {what} in the sidebar."),
                keys => format!("Select {what} in the sidebar or press {keys}."),
            },
            "New session",
            Intent::NewSession,
        )
    };
    let setup = if s.can_start_ssh(s.active) {
        let host = s.active;
        pill(
            "offer-ssh-start",
            "Start personal server…",
            Pill::Neutral,
            32.,
            move |s, tx| s.perform(Intent::StartSsh(host), tx),
        )
    } else if s.can_install_ssh(s.active) {
        let host = s.active;
        pill(
            "offer-ssh-install",
            "Install Rex on this host…",
            Pill::Neutral,
            32.,
            move |s, tx| s.perform(Intent::InstallSsh(host), tx),
        )
    } else if s.can_check_key(s.active).is_some() {
        let host = s.active;
        pill(
            "offer-ssh-key",
            "Check host key…",
            Pill::Neutral,
            32.,
            move |s, tx| s.perform(Intent::HostKey(host), tx),
        )
    } else {
        el()
    };
    col().key("empty").w_full().h_full().center().child(
        glass(
            col()
                .w_frac(0.94)
                .max_w(420.)
                .padding(28.)
                .gap(12.)
                .items_center(),
            16.,
            false,
        )
        .child(super::widgets::app_logo(s, 44.))
        .child(text(title).font(strong(18.)).color(rgb(ink())))
        .child(
            text(detail)
                .font(ui(13.))
                .color(rgb(muted()))
                .wrap()
                .max_w(360.)
                .align(rune::Align::Center),
        )
        .child(el().h(4.))
        .child(
            row()
                .gap(8.)
                .child(
                    pill(
                        "empty-action",
                        label,
                        Pill::Primary,
                        32.,
                        move |s: &mut Workspace, tx: &mut Tx| {
                            s.perform(intent.clone(), tx);
                            tx.blur();
                        },
                    )
                    .preserve_focus_on_press(true),
                )
                .children((model.connected && model.selected.is_some()).then(|| {
                    pill(
                        "empty-close-session",
                        "Close session",
                        Pill::Neutral,
                        32.,
                        Workspace::close_session_on_screen,
                    )
                    .preserve_focus_on_press(true)
                })),
        )
        .child(setup),
    )
}

/// An open workspace with nothing in it yet: its name, how to fill it, and the ways to.
fn workspace_empty(s: &Workspace) -> El {
    let name = s
        .open_workspace()
        .map_or_else(|| "Workspace".to_owned(), |ws| ws.name.clone());
    let [_, _, w, h] = s.slots.area;
    let sidebar = s.sidebar.is_open();
    let id = s.slots.focused;
    let hint = if sidebar {
        "Drag a session or tab here from the sidebar, or choose one."
    } else {
        "Open the sidebar and drag a session here, or choose one."
    };
    let mut actions = row().gap(8.).child(pill(
        "workspace-empty-choose",
        "Choose a session…",
        Pill::Primary,
        30.,
        move |s, tx| s.perform(Intent::SlotPicker(id), tx),
    ));
    actions = if sidebar {
        actions.child(pill(
            "workspace-empty-rename",
            "Rename",
            Pill::Neutral,
            30.,
            |s, tx| {
                s.perform(
                    Intent::ClientAction(super::slots::workspaces::RENAME, serde_json::Value::Null),
                    tx,
                )
            },
        ))
    } else {
        actions.child(pill(
            "workspace-empty-sidebar",
            "Show sidebar",
            Pill::Neutral,
            30.,
            |s, tx| s.perform(Intent::Sidebar, tx),
        ))
    };
    col()
        .key("workspace-empty")
        .w_full()
        .h_full()
        .center()
        .gap(10.)
        .px(16.)
        .child(
            text(format!("{name} is empty"))
                .key("workspace-empty-title")
                .font(strong(15.))
                .color(rgb(ink()))
                .truncate()
                .max_w((w - 32.).max(0.)),
        )
        .child(
            text(hint)
                .key("workspace-empty-hint")
                .font(ui(12.5))
                .color(rgb(muted()))
                .wrap()
                .align(rune::Align::Center)
                .max_w((w - 32.).clamp(0., 360.)),
        )
        .child(actions)
        .children((h >= 220. && w >= 260.).then(|| {
            text("Tip: right-click any session and choose Open in split.")
                .key("workspace-empty-tip")
                .font(ui(11.5))
                .color(rgb(muted()))
                .wrap()
                .align(rune::Align::Center)
                .max_w((w - 32.).clamp(0., 360.))
        }))
}

/// The block a pane-specific panel targets, if one is open.
fn target_block(s: &Workspace) -> Option<String> {
    let panel = s.panel.as_ref()?;
    matches!(
        panel.kind,
        PanelKind::Pane
            | PanelKind::Layer
            | PanelKind::Form(Form::RenamePane(_))
            | PanelKind::Confirm { .. }
    )
    .then(|| panel.target.as_ref().map(|t| t.block.clone()))
    .flatten()
}

/// `px` is device pixels per point, for drawing terminal box drawing on whole pixels.
pub fn area(s: &Workspace, px: f32) -> El {
    let m = Metrics { px, ..s.metrics() };
    let area = el()
        .key("panes")
        .grow(1.)
        .h_full()
        .min_w(0.)
        .on_layout(|s: &mut Workspace, r| s.on_workspace_layout(r));
    let area = s.rearrange.measure_canvas(area);
    if !s.multi_server_enabled() || !s.slots.in_workspace() {
        return slot_area(s, s.slot_ctx(None).expect("active slot"), area, &m);
    }
    if s.slots.is_empty_canvas() {
        return area.child(workspace_empty(s));
    }
    let mut area = area;
    for (id, rect) in s.slot_rects() {
        let Some(cx) = s.slot_ctx(Some(id)) else {
            continue;
        };
        let body = el()
            .key(format!("slot-body:{}:{}", id.0, cx.host_id.0))
            .absolute(0., SLOT_HEADER)
            .size(cx.area[2], cx.area[3])
            .clip_rounded(0.);
        // Over the terminal, so a body that fills its slot never paints over the edge.
        let outline = el()
            .key(format!("slot-outline:{}", id.0))
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .radius(CARD_RADIUS)
            .continuous_corners()
            .inert()
            .motion(STILL);
        let outline = if cx.focused {
            outline.border(1.5, rgb(accent()).alpha(0.5))
        } else {
            outline.border(1., tint(0.10))
        };
        let card = el()
            .key(format!("slot:{}", id.0))
            .absolute(rect[0], rect[1])
            .size(rect[2], rect[3])
            .instant_changes()
            .motion(STILL)
            .radius(CARD_RADIUS)
            .continuous_corners()
            .clip_rounded(CARD_RADIUS)
            .fill(rgb(card()))
            .on_press(move |s: &mut Workspace, tx: &mut Tx| s.focus_slot(id, tx))
            .child(slot_area(s, cx, body, &m))
            .child(slot_header(s, cx))
            .child(outline);
        area = area.child(s.rearrange.measure_slot(card, id));
    }
    for d in s.slot_dividers() {
        let [x, y, w, h] = d.rect;
        let across = d.axis.dimension() == 0;
        let dragging = s.slot_drag.is_some_and(|drag| drag.id == d.id);
        let (lw, lh) = if across { (1., h) } else { (w, 1.) };
        area = area.child(
            el().key(format!("slot-divider:{}", d.id))
                .absolute(x, y)
                .size(w, h)
                .center()
                .cursor(if across {
                    Cursor::ResizeColumn
                } else {
                    Cursor::ResizeRow
                })
                .help("Drag to resize · Double-click to equalize")
                .hover_group()
                .preserve_focus_on_press(true)
                .motion(STILL)
                .child(
                    el().size(lw, lh)
                        .fill(if dragging { rgb(accent()) } else { tint(0.14) })
                        .inert(),
                )
                // The hover cue gives way to the drag's accent line while it is held.
                .children((!dragging).then(|| {
                    el().absolute(
                        if across { (w - lw) / 2. } else { 0. },
                        if across { 0. } else { (h - lh) / 2. },
                    )
                    .size(lw, lh)
                    .fill(tint(0.30))
                    .group_opacity(0., 1.)
                    .inert()
                }))
                .on_drag(move |s: &mut Workspace, g, tx| {
                    if g.phase == Phase::Down {
                        s.cancel_slot_drag();
                        s.cancel_rearrange();
                        s.cancel_layer_drag();
                        s.drag = None;
                        s.clear_focus_history_walk();
                        s.slot_drag = Some(SlotDrag {
                            id: d.id,
                            start: d.ratio,
                            moved: false,
                        });
                    }
                    let Some(drag) = s.slot_drag.filter(|drag| drag.id == d.id) else {
                        return;
                    };
                    if g.cancelled() {
                        s.cancel_slot_drag();
                    } else {
                        let delta = if across { g.dx } else { g.dy };
                        // A click that does not move leaves the ratio for a double-click;
                        // once moved, coming back to where it started restores the start.
                        if g.phase != Phase::Down && (drag.moved || delta != 0.) {
                            if let Some(held) = &mut s.slot_drag {
                                held.moved = true;
                            }
                            s.slots.tree.set_ratio(
                                d.id,
                                drag.start + delta / (d.span.max(1.) * s.ui_scale()),
                            );
                            s.place_slots();
                        }
                        if g.phase == Phase::Up {
                            s.slot_drag = None;
                            if drag.moved || delta != 0. {
                                s.commit_canvas();
                            }
                        }
                    }
                    tx.instant();
                })
                .on_double_press(move |s: &mut Workspace, tx: &mut Tx| {
                    s.equalize_slot_divider(d.id, tx)
                }),
        );
    }
    area
}

fn slot_button(key: String, label: &str, action: impl Fn(&mut Workspace, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .h(22.)
        .px(6.)
        .shrink()
        .min_w(0.)
        .center_y()
        .radius(5.)
        .hover(tint(0.09))
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .on_press(action)
        .child(
            text(label.to_owned())
                .font(medium(11.))
                .color(rgb(ink()))
                .truncate()
                .shrink(),
        )
}

/// A 22 pt square button in a slot header.
fn slot_icon(
    key: String,
    icon: &'static rune::Icon,
    label: &str,
    help: &str,
    action: impl Fn(&mut Workspace, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .help(help.to_owned())
        .size(22., 22.)
        .center()
        .radius(6.)
        .continuous_corners()
        .hover(tint(0.09))
        .press(tint(0.13))
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .on_press(action)
        .child(glyph(icon, 13., rgb(muted())))
}

/// `[● host · session ▾] [tabs] [⇄] [×]`. The focused slot's picker is tinted in `ACCENT`;
/// the others' are quieter. A session with one tab shows no pill for it: the picker and the
/// toolbar already name it.
fn slot_header(s: &Workspace, cx: SlotCtx<'_>) -> El {
    let id = cx.id.expect("split slot");
    let host = &s.settings.hosts[cx.host].label;
    let session = cx
        .session
        .and_then(|id| cx.model.sessions.iter().find(|sess| sess.session_id == id));
    let identity = session.map_or_else(|| host.clone(), |sess| format!("{host} · {}", sess.label));
    let (fill, border, hover, words) = if cx.focused {
        (
            rgb(accent()).alpha(0.14),
            rgb(accent()).alpha(0.28),
            rgb(accent()).alpha(0.20),
            rgb(ink()),
        )
    } else {
        (tint(0.05), tint(0.), tint(0.09), rgb(muted()))
    };
    // The dot keeps 3:1 on the picker's fill at rest and under the pointer alike.
    let surfaces = slot_picker_surfaces(cx.focused);
    let picker = row()
        .key(format!("slot-picker:{}", id.0))
        .role("button")
        .label(format!("{identity} · Switch host or session"))
        .help("Switch host or session")
        .h(22.)
        .px(7.)
        .gap(5.)
        .shrink()
        .min_w(0.)
        .max_w((cx.area[2] * 0.5).max(48.))
        .center_y()
        .radius(6.)
        .continuous_corners()
        .fill(fill)
        .border(1., border)
        .hover(hover)
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut Workspace| s.open_slot_picker(id))
        .child(host_dot_on(
            format!("slot-dot:{}", id.0),
            &s.settings.hosts[cx.host].endpoint,
            &surfaces,
            7.,
        ))
        .child(
            text(identity)
                .font(medium(11.))
                .color(words)
                .truncate()
                .shrink(),
        )
        .child(glyph(&CHEVRON, 12., words));
    let mut tabs = row()
        .key(format!("slot-tabs:{}", id.0))
        .gap(2.)
        .grow(1.)
        .min_w(0.)
        .scroll_x()
        .clip_rounded(0.);
    if cx.model.connected
        && let Some(session_id) = cx.session
        && let Some(view) = cx.model.views.get(session_id)
    {
        let named = |w: &rexrs::api::session::Window| {
            super::activity::tab_name(cx.model, w, s.generated_titles())
        };
        let shown = view.windows.len() > 1
            || !cx.focused
                && view
                    .windows
                    .first()
                    .is_some_and(|w| session.is_some_and(|sess| sess.label != named(w)));
        for w in view.windows.iter().filter(|_| shown) {
            let Some(window) = &w.window_id else {
                continue;
            };
            let selected = cx.window.and_then(|w| w.window_id.as_ref()) == Some(window);
            let label = named(w);
            let visit = super::navigation::Visit {
                host: cx.host_id,
                session: session_id.into(),
                window: Some(window.clone()),
            };
            let color = if !cx.focused {
                rgb(muted()).alpha(0.8)
            } else if selected {
                rgb(ink())
            } else {
                rgb(muted())
            };
            tabs = tabs.child(
                row()
                    .key(format!("slot-tab:{}:{window}", id.0))
                    .role("button")
                    .label(label.clone())
                    .help(label.clone())
                    .h(22.)
                    .px(7.)
                    .max_w(130.)
                    .shrink()
                    .min_w(0.)
                    .center_y()
                    .radius(6.)
                    .continuous_corners()
                    .fill(if selected { tint(0.10) } else { tint(0.) })
                    .hover(tint(0.07))
                    .cursor(Cursor::Pointer)
                    .preserve_focus_on_press(true)
                    .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                        s.choose_slot(id, visit.clone(), tx)
                    })
                    .child(
                        text(label)
                            .font(medium(11.))
                            .color(color)
                            .truncate()
                            .shrink(),
                    ),
            );
        }
    }
    row()
        .key(format!("slot-header:{}", id.0))
        .absolute(0., 0.)
        .w_full()
        .h(SLOT_HEADER)
        .px(5.)
        .gap(4.)
        .center_y()
        .child(picker)
        .child(tabs)
        .children((!cx.model.connected).then(|| {
            text("Reconnecting")
                .font(medium(10.))
                .color(rgb(warning()))
                .truncate()
                .max_w((cx.area[2] * 0.34).max(24.))
        }))
        .children(s.slots.has_siblings().then(|| {
            slot_icon(
                format!("slot-swap:{}", id.0),
                &SWAP_SLOTS,
                "Swap workspace slots",
                "Swap workspace slots",
                move |s, tx| s.swap_workspace_slots(id, tx),
            )
        }))
        .child(slot_icon(
            format!("slot-close:{}", id.0),
            &CLOSE,
            "Close slot",
            "Close slot (server panes stay running)",
            move |s, tx| s.perform(Intent::CloseSlot(id), tx),
        ))
        .child(
            el().pin(Some(0.), None, Some(0.), Some(0.))
                .h(1.)
                .fill(tint(0.06))
                .inert(),
        )
}

fn slot_area(s: &Workspace, cx: SlotCtx<'_>, mut area: El, m: &Metrics) -> El {
    let Some(current) = cx.window.filter(|_| cx.id.is_none() || cx.model.connected) else {
        return area.child(empty_in(s, cx));
    };
    let focused = cx.focused.then(|| cx.model.focused()).flatten();
    let target = cx.focused.then(|| target_block(s)).flatten();
    let preview = s
        .drag
        .as_ref()
        .filter(|_| cx.focused)
        .map(|d| (d.divider.key(), d.ratio));
    let (panes, dividers) =
        layout::placements(current, preview.as_ref().map(|(k, r)| (k.as_str(), *r)));
    let bleed = full_bleed(s, current);
    let [ix, iy, iw, ih] = inner_in(s, cx.area);
    // Whether inactive panes fade here, from the placements just made: once for the slot.
    let fading = pane_focus::fading(s, panes.len());
    if cx.focused {
        area = pane_focus::watch(s, area);
    }

    let emit_card = |placement: &layout::Placement| {
        let card_bleed = pane_header::placement_full_bleed(s, current, placement);
        let rect = if card_bleed {
            [0., 0., cx.area[2], cx.area[3]]
        } else {
            card_rect_in(s, cx.area, placement.rect)
        };
        let is_focus = focused == Some(placement.block.as_str());
        let state = if target.as_deref() == Some(placement.block.as_str())
            || s.drop_hover.as_ref() == Some(&cx.key(&placement.block))
        {
            CardState::Target
        } else if is_focus && s.panel.is_none() {
            CardState::Focused
        } else {
            CardState::Plain
        };
        let card = pane_card(
            s,
            cx,
            current,
            &placement.block,
            rect,
            m,
            state,
            is_focus && s.panel.is_none(),
            card_bleed,
            pane_focus::fades(fading, cx, current, &placement.block),
        );
        let card = if cx.focused
            && drag::tiled_split(current)
            && let Some(window) = &current.window_id
        {
            s.rearrange.measure_item(
                card,
                drag::Item::Pane(cx.host_id, window.clone(), placement.block.clone()),
            )
        } else {
            card
        };
        if cx.focused
            && matches!(&s.rearrange.cue, Some(drag::Cue::Swap(block)) if block == &placement.block)
        {
            let radius = if card_bleed || s.settings.pane_density == PaneDensity::Compact {
                0.
            } else {
                CARD_RADIUS
            };
            card.child(
                el().key(format!("pane-drop-target:{}", placement.block))
                    .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                    .radius(radius)
                    .continuous_corners()
                    .border(2., rgb(accent()))
                    .fill(rgb(accent()).alpha(0.10))
                    .inert()
                    .motion(STILL),
            )
        } else {
            card
        }
    };

    let emit_divider = |divider: &layout::Divider| {
        let [x, y, w, h] = divider.rect;
        let horizontal = divider.horizontal;
        let dragging = s
            .drag
            .as_ref()
            .is_some_and(|d| d.divider.key() == divider.key());
        let handle = if horizontal {
            el().absolute(
                ix + (x + w * divider.ratio) as f32 * iw - 5.,
                iy + y as f32 * ih,
            )
            .w(10.)
            .h(h as f32 * ih)
        } else {
            el().absolute(
                ix + x as f32 * iw,
                iy + (y + h * divider.ratio) as f32 * ih - 5.,
            )
            .h(10.)
            .w(w as f32 * iw)
        };
        let d = divider.clone();
        let handle = divider_handle(
            handle.key(format!("divider:{}", divider.key())),
            horizontal,
            dragging,
            s.settings.pane_density == PaneDensity::Compact,
        );
        if !cx.focused {
            return handle.inert();
        }
        handle.on_drag(move |s: &mut Workspace, g, tx| {
            let Some(session) = s.model().selected.clone() else {
                return;
            };
            if g.phase == Phase::Down {
                s.cancel_slot_drag();
                s.clear_focus_history_walk();
                s.cancel_rearrange();
                s.layer_drag = None;
                s.drag = Some(DividerDrag {
                    host: s.active,
                    session,
                    divider: d.clone(),
                    start: d.ratio,
                    ratio: d.ratio,
                });
            } else if s.drag.is_none() {
                // Cancelled (Escape, a host or session change): later motion never re-arms it.
                return;
            }
            let [_, _, iw, ih] = inner(s);
            let scale = s.ui_scale() as f64;
            if let Some(drag) = &mut s.drag {
                let [_, _, w, h] = drag.divider.rect;
                let (delta, span) = if drag.divider.horizontal {
                    (g.dx, iw as f64 * w * scale)
                } else {
                    (g.dy, ih as f64 * h * scale)
                };
                if let Some(ratio) = dragged_ratio(drag.start, delta as f64, span) {
                    drag.ratio = ratio;
                }
            }
            tx.instant();
            if g.phase == Phase::Up {
                if g.cancelled() {
                    s.drag = None;
                } else {
                    s.finish_drag();
                }
            }
        })
    };

    if layout::full_window_zoom(current).is_some() {
        for placement in &panes {
            area = area.child(emit_card(placement));
        }
    } else {
        // Emit layer by layer back to front: that layer's cards, then its own split dividers,
        // then (for floating layers on API >= 13 drawn at their bounds) its outer resize grips.
        // A tiled divider behind a floating card never steals pointer input through the card.
        for (layer_index, layer) in current.layers.iter().enumerate() {
            if layers::minimized(layer) {
                continue;
            }
            for placement in panes.iter().filter(|p| p.layer_index == layer_index) {
                area = area.child(emit_card(placement));
            }
            for divider in dividers.iter().filter(|d| d.layer_index == layer_index) {
                area = area.child(emit_divider(divider));
            }
            if cx.focused && !bleed && layers::floating(layer) {
                for grip in floating_drag::grips(s, layer) {
                    area = area.child(grip);
                }
            }
        }
    }
    if cx.focused
        && let Some(ghost) = floating_drag::ghost(s)
    {
        area = area.child(ghost);
    }
    area
}

/// A divider's ratio after a drag of `delta` points across a split `span` points long, kept
/// between 0.1 and 0.9; `None` while the span is empty or not finite, so no `NaN` reaches it.
fn dragged_ratio(start: f64, delta: f64, span: f64) -> Option<f64> {
    if !(start.is_finite() && span.is_finite() && span > 0.) {
        return None;
    }
    let moved = delta / span;
    moved.is_finite().then(|| (start + moved).clamp(0.1, 0.9))
}

/// A drag target with a permanent straight separator in Compact density, otherwise a hover line.
pub fn divider_handle(e: El, vertical_line: bool, dragging: bool, compact: bool) -> El {
    let (offset, inset, thickness) = if compact { (5., 0., 1.) } else { (4., 8., 2.) };
    let line = if vertical_line {
        el().pin(Some(offset), Some(inset), None, Some(inset))
            .w(thickness)
    } else {
        el().pin(Some(inset), Some(offset), Some(inset), None)
            .h(thickness)
    };
    let line = line.key("divider-line");
    let line = if compact {
        line.fill(if dragging { rgb(accent()) } else { tint(0.18) })
    } else if dragging {
        line.radius(1.).fill(rgb(accent())).box_shadow(shadow(
            0.,
            0.,
            10.,
            rgb(accent()).alpha(0.5),
        ))
    } else {
        line.radius(1.).fill(tint(0.18)).group_opacity(0., 1.)
    };
    e.cursor(if vertical_line {
        Cursor::ResizeColumn
    } else {
        Cursor::ResizeRow
    })
    .hover_group()
    .preserve_focus_on_press(true)
    .child(line)
}

#[cfg(test)]
#[test]
fn a_divider_drag_never_takes_a_ratio_from_an_empty_or_broken_span() {
    assert_eq!(dragged_ratio(0.5, 100., 1000.), Some(0.6));
    assert_eq!(dragged_ratio(0.5, -1000., 1000.), Some(0.1));
    assert_eq!(dragged_ratio(0.5, 1000., 1000.), Some(0.9));
    // The span is the area's width or height times the divider's share times the UI scale:
    // an empty area or split, or a zero, negative or broken scale, leaves the ratio alone.
    for (iw, w, scale) in [
        (0., 0.5, 1.),
        (800., 0., 1.),
        (800., 0.5, 0.),
        (800., 0.5, -2.),
        (800., 0.5, f64::NAN),
        (800., 0.5, f64::INFINITY),
        (f64::INFINITY, 0.5, 1.),
    ] {
        for delta in [0., 40., -40.] {
            assert_eq!(
                dragged_ratio(0.5, delta, iw * w * scale),
                None,
                "{iw} * {w} * {scale}, moved {delta}"
            );
        }
    }
    assert_eq!(dragged_ratio(0.5, f64::NAN, 1000.), None);
    assert_eq!(dragged_ratio(f64::NAN, 100., 1000.), None);
    assert_eq!(
        dragged_ratio(0.5, 40., f64::MIN_POSITIVE),
        None,
        "moved overflows"
    );
}
