//! Ordinary horizontal tabs. The toolbar and each workspace slot own their own
//! scroller, but share presentation, input, and drag handling.
use super::{
    activity::{
        progress_bar, tab_activity, tab_name, tab_programs, tab_progress, tab_word_with_working,
    },
    drag::{self, Item, Rail},
    navigation::Visit,
    panel::Intent,
    slots::SlotCtx,
    tab_icons,
    tabs::{TabAction, muted_mark, number_digits, number_width, tab_number, target_ring},
    theme::*,
    widgets::{chrome_button_in, glyph},
    workspace::{TabStrip, Workspace},
};
use rex_rune::slots::SlotId;
use rune::{Cursor, El, PointerButton, ScrollPos, Tx, el, row, text};

fn tab_key(slot: Option<SlotId>, part: &str, id: &str) -> String {
    match slot {
        Some(slot) => format!("slot-{part}:{}:{id}", slot.0),
        None => format!("{part}:{id}"),
    }
}

/// Claim the press on the exact tab the user saw. In particular, neither a context
/// menu nor a middle click on a background slot needs to change the foreground.
fn handle(s: &Workspace, cx: SlotCtx<'_>, session: &str, id: &str, tab: El) -> El {
    let slot = cx.id;
    let host = cx.host_id;
    let epoch = cx.model.connection_epoch;
    let visit = Visit {
        host,
        session: session.into(),
        window: Some(id.into()),
    };
    let menu = visit.clone();
    let rename = visit.clone();
    let item = Item::Tab(
        slot.map_or(Rail::Toolbar, Rail::Slot),
        host,
        session.into(),
        id.into(),
    );
    let resolve = move |s: &Workspace, v: &Visit| {
        let index = s.host_index(host)?;
        let cx = s.slot_ctx(slot)?;
        (cx.host_id == host && cx.session == Some(&v.session) && cx.model.connection_epoch == epoch)
            .then_some(index)
    };
    let mut tab = tab
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .pointer_buttons([PointerButton::Middle])
        .on_press(move |s: &mut Workspace, tx: &mut Tx| {
            let Some(index) = resolve(s, &visit) else {
                return;
            };
            let Some(target) = visit
                .window
                .as_ref()
                .and_then(|id| s.tab_target(index, &visit.session, id))
            else {
                return;
            };
            if tx.button() == PointerButton::Middle {
                s.perform(Intent::Window(target, TabAction::Close), tx);
            } else {
                if let Some(slot) = slot {
                    s.perform(Intent::SlotTarget(slot, visit.clone()), tx);
                } else {
                    s.perform(Intent::Tab(target.window), tx);
                }
                tx.blur();
            }
        })
        .on_double_press(move |s: &mut Workspace, tx: &mut Tx| {
            if let Some(host) = resolve(s, &rename)
                && let Some(id) = &rename.window
                && let Some(target) = s.tab_target(host, &rename.session, id)
            {
                s.perform(Intent::Window(target, TabAction::Rename), tx);
            }
        })
        .on_secondary_press(move |s: &mut Workspace, p, _| {
            if let Some(host) = resolve(s, &menu)
                && let Some(id) = &menu.window
            {
                s.tab_menu(host, &menu.session, id, (p.x, p.y));
            }
        });
    if s.rearrange.dimmed(&item) {
        tab = tab.opacity(drag::DIM);
    }
    let tab = drag::attach(s.rearrange.measure_item(tab, item.clone()), item);
    if let Some(slot) = slot.and_then(|id| s.slots.get(id))
        && slot.rail.overflows()
        && slot.rail.room < SLOT_PAGING_WIDTH
    {
        // Without paging buttons, a sideways swipe must pan the strip. A
        // vertical touch drag can still carry a tab out onto the canvas.
        tab.touch_drag_axis(false)
    } else {
        tab
    }
}

/// Pins and regular tabs share the toolbar highlight. Each slot has its own.
pub(super) fn selection(s: &Workspace, slot: Option<SlotId>) -> El {
    let radius = if slot.is_some() { 6. } else { 8. };
    let id = slot.map_or_else(
        || "tab-pill".to_owned(),
        |id| format!("slot-tab-pill:{}", id.0),
    );
    selection_fill(s, radius)
        .key(id.clone())
        .matched(id)
        .matched_in_place()
        .motion(chrome_motion())
}

pub(super) fn selection_fill(s: &Workspace, radius: f32) -> El {
    let pill = el()
        .inert()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .radius(radius)
        .continuous_corners()
        .border(1., border_strong())
        .transition(no_presence());
    let fill = palette().surface_active_tab;
    // Under a translucent window the pill keeps the window's opacity inside its
    // border, which stays opaque.
    if s.background_opacity() < 1. {
        pill.child(see_through(fill, radius, 1.))
    } else {
        pill.fill(rgb(fill))
    }
}

/// Append a session's tabs, returning the width to reserve before distributing
/// spare space. In a workspace a pin is a global shortcut and its tab still has a
/// local handle. On a single server the pin itself takes the tab's place.
pub(super) fn append(s: &Workspace, cx: SlotCtx<'_>, names: El) -> (El, f32) {
    let (names, floors, _) = append_tabs(s, cx, names);
    (names, floors)
}

// A lone tab has no paging controls. Let the picker give up room for the
// tab's status before truncating either the word or the session name.
fn append_tabs(s: &Workspace, cx: SlotCtx<'_>, mut names: El) -> (El, f32, f32) {
    let mut reserved = 0.;
    let model = cx.model;
    let Some(session) = cx.session else {
        return (names, 0., 0.);
    };
    let Some(view) = model.views.get(session) else {
        return (names, 0., 0.);
    };
    let slot = cx.id;
    let local = slot.is_some();
    let single = view.windows.len() == 1;
    // A lone local tab has no page buttons. Its contents must fit all the
    // way to the trailing status, even when Fill is on or the sidebar is wide.
    let room = slot
        .filter(|_| single)
        .and_then(|id| s.slots.get(id))
        .map(|slot| slot.rail.room)
        .filter(|room| *room > 0.)
        .unwrap_or(f32::INFINITY);
    let interface = &s.settings.interface;
    let digits = interface
        .tab_numbers
        .then(|| number_digits(view.windows.len()));
    let p = palette();
    let secondary = if local {
        p.muted_on_slot_tab
    } else {
        p.muted_on_track
    };
    let mut floors = 0.;
    for (position, tab) in view.windows.iter().enumerate() {
        let Some(id) = tab.window_id.as_deref() else {
            continue;
        };
        if !local && s.shown_pin_index(cx.host, session, id).is_some() {
            continue;
        }
        let active = cx.window.and_then(|w| w.window_id.as_deref()) == Some(id);
        let label = tab_name(model, tab, s.generated_titles());
        let activity = tab_activity(model, tab);
        let mut icons = tab_icons::icons_of(&tab_programs(model, tab), interface.tab_icon_count);
        let shown = s.tab_activity_shown(cx.host, id);
        let quiet = s.tab_muted(cx.host, id);
        let working = shown && model.connected && s.settings.notifications.show_working_in_tabs;
        // The merged header already carries pane status and progress. Bell,
        // Done and Working are still specific to the tab.
        let merged = active && super::pane_header::merged_block(s, cx).is_some();
        let word = tab_word_with_working(
            &activity,
            s.unseen_on(cx.host, id),
            s.bell_on(cx.host, id),
            working,
        )
        .filter(|_| shown)
        .filter(|word| {
            !merged || Some(word) != super::activity::tab_word(&activity, false, false).as_ref()
        });
        let progress = tab_progress(&activity).filter(|_| shown && !merged);
        let duplicate = local
            && single
            && model
                .sessions
                .iter()
                .any(|s| s.session_id == session && s.label == label);
        let key = |part| tab_key(slot, part, id);
        let radius = if local { 6. } else { 8. };
        let (pad, gap) = if room < 80. || (room < 106. && digits.is_some()) {
            (2., 2.)
        } else if local && single {
            (4., 3.)
        } else if local {
            (6., 4.)
        } else {
            (14., 8.)
        };
        let inner = (room - 2. * pad).max(0.);
        let word_width = word.as_ref().map_or(0., |(word, _)| {
            if local && single {
                let measured = rune::text::measure(word, &[], medium(11.5), None).0.ceil();
                // One handle or a short, truncated title plus the whole word.
                reserved = measured + 27. + if digits.is_some() { 10. } else { 0. };
                measured
            } else {
                word.chars().count() as f32 * 7.
            }
        });
        let word_limit = (inner - gap - 15.).max(0.);
        let status = if word.is_some() {
            gap + word_width.min(word_limit)
        } else if quiet {
            gap + 14.
        } else {
            0.
        };
        let spare = inner - status;
        let digits = digits.filter(|&n| spare >= 15. + number_width(n) + gap);
        let number = digits.map_or(0., |n| gap + number_width(n));
        if room.is_finite() {
            let icon_room = spare - number + if duplicate { gap } else { -32. };
            icons.truncate((icon_room / (15. + gap)) as usize);
        }
        let mut e = row()
            .key(key("tab"))
            .role("tab")
            .focus_selected(active)
            .label(match &word {
                Some((word, _)) => format!("{label} · {word}"),
                None if quiet => format!("{label} · Muted"),
                None if duplicate => format!("Tab: {label}"),
                None => label.clone(),
            })
            .h_full()
            .px(pad)
            .gap(gap)
            .center_y()
            .radius(radius)
            .continuous_corners();
        // Allow room for the whole mark, including when five icons precede it.
        let marks = (15. + gap) * icons.len() as f32 + number + status;
        if interface.tabs_fill_available_space {
            let floor = (2. * pad + marks + 40.)
                .max(if local { 64. } else { 96. })
                .min(room);
            floors += floor + 2.;
            e = e.grow(1.).min_w(floor).justify_center();
        } else if local {
            e = e
                .min_w(room.min(if progress.is_some() { 34. } else { 28. }))
                .max_w((marks + 2. * pad + 16.).max(160.).min(room));
        } else {
            e = e
                .min_w(if single { 64. } else { 96. })
                .max_w((marks + 2. * pad + 16.).max(228.));
        }
        if room.is_finite() && interface.tabs_fill_available_space {
            e = e.max_w(room);
        }
        if active && !(local && single) {
            e = e.child(selection(s, slot));
        } else {
            e = e.hover(tint(0.07));
        }
        if digits.is_some() {
            e = e.child(tab_number(key("tab-number"), position + 1, None).color(rgb(secondary)));
        }
        e = tab_icons::append(e, &key("tab-icon"), &icons, active, interface, 1.);
        if duplicate {
            if icons.is_empty() {
                e = e.child(glyph(&TABS_TOP, 15., rgb(secondary)));
            }
            e = e.help(format!("{label} · Right-click for tab menu, double-click to rename, middle-click to close, drag to move"));
        } else {
            let size = if local { 11.5 } else { 12.5 };
            e = e.child(
                text(label.clone())
                    .key(key("tab-name"))
                    .font(if active { medium(size) } else { ui(size) })
                    .color(rgb(if active { ink() } else { secondary }))
                    .truncate()
                    .help_when_truncated(label)
                    .shrink(),
            );
        }
        if s.unified_title
            && !local
            && single
            && let Some(block) = s.focused_block()
            && let Some(dir) = model.directory_of(&block)
            && !super::title_row::ends_in_path(&s.pane_name(&block), dir.trim_start_matches("…/"))
        {
            e = e.child(
                text(dir)
                    .key("title-directory")
                    .font(ui(11.5))
                    .color(rgb(secondary))
                    .truncate()
                    .shrink(),
            );
        }
        if let Some((word, tone)) = word {
            let done = word == "Done";
            let tone = if tone == muted() {
                secondary
            } else {
                chip_ink(tone)
            };
            let mut mark = text(word)
                .key(key("tab-word"))
                .font(medium(11.5))
                .color(rgb(tone));
            if room.is_finite() {
                // Truncation enables flex shrink in Rune. Reserve the word's
                // measured advance so only the preceding title yields first.
                mark = mark
                    .truncate()
                    .min_w(word_width.min(word_limit))
                    .max_w(word_limit);
            }
            if let Some(msg) = activity.msg.clone().filter(|_| !done) {
                mark = mark.help(msg);
            }
            e = e.child(mark);
        }
        if quiet {
            e = e.child(muted_mark(id).key(key("tab-muted")));
        }
        if let Some(progress) = progress {
            e = e.child(progress_bar(key("tab-progress"), progress, pad).pin(
                Some(pad),
                None,
                Some(pad),
                Some(1.),
            ));
        }
        if s.tab_targeted(cx.host, id) {
            e = e.child(target_ring(id, radius).key(key("tab-target")));
        }
        if active {
            e = follow_selected(e, slot, key("tab"));
        }
        names = names.child(handle(s, cx, session, id, e));
    }
    (names, floors, reserved)
}

/// Where [`follow_selected`] last saw the selected tab of a strip.
#[derive(Clone, Debug)]
pub struct Followed {
    key: String,
    /// Its edges in the strip's content, and how far the strip was scrolled then.
    edges: [f32; 2],
    offset: f32,
}

/// Keep a visible selection in view when a title or status changes the layout: reveal it
/// when it moved in the strip's content, was in view where it stood and is clipped now.
/// Both places are judged at the current scroll offset, so paging away still works. Where
/// it stood is judged in the viewport as wide as it was before this change, which can both
/// move the tab and resize the strip (a status word that also changes the Activity chip).
/// The widths are the scroller's own (`TabStrip::told`): the one `on_layout` stores can be
/// out of date once Rune stops answering layout feedback. A strip that only changes width
/// over a tab that keeps its place is not answered here: `poll` and `reveal_slot_tabs`
/// reveal after a resize or a bar change.
/// The place is remembered with the element it belongs to: two elements that both read as
/// selected in one strip (a pin and its tab, over a stale cached view) would otherwise take
/// each other's edges for their own and scroll the strip back and forth without end.
pub(super) fn follow_selected(tab: El, slot: Option<SlotId>, key: String) -> El {
    // Paint the moving fill beneath every tab's label, in either direction.
    let tab = tab.paint_order(-1);
    tab.on_layout_tx(move |s: &mut Workspace, [x, _, width, _], tx| {
        let Some(rail) = rail_mut(s, slot) else {
            return;
        };
        // The scroller told this frame's width after the one before it; with no word from it
        // since the last report here, the width has not changed.
        let (offset, [before, room]) = (rail.pos.get()[0], rail.told.get());
        rail.told.set([room; 2]);
        let left = x - rail.viewport[0] + offset;
        let edges = [left, left + width];
        // A narrow strip can show only part of a wide tab.
        let visible = |[start, end]: [f32; 2], room: f32| {
            end.min(offset + room) - start.max(offset) >= (end - start).min(room) - 0.5
        };
        let was = match &mut rail.followed {
            Some(last) if last.key == key => {
                let moved = (0..2).any(|edge| (last.edges[edge] - edges[edge]).abs() > 0.5);
                let was = moved && visible(last.edges, before);
                (last.edges, last.offset) = (edges, offset);
                was
            }
            other => {
                let key = key.clone();
                *other = Some(Followed { key, edges, offset });
                false
            }
        };
        if was && !visible(edges, room) {
            tx.scroll_into_view(key.clone());
        } else {
            tx.live_only();
        }
    })
}

fn rail_mut(s: &mut Workspace, slot: Option<SlotId>) -> Option<&mut TabStrip> {
    match slot {
        Some(id) => s.slots.get_mut(id).map(|slot| &mut slot.rail),
        None => Some(&mut s.tab_strip),
    }
}

/// The row of tabs took a new width. A title that shrinks can pull the strip's scroll end in
/// under the selected tab: the tab stays where it is in the window, so its own layout report
/// never runs, yet it is somewhere else in the content, by as much as the scroll moved. When
/// the tab moved as well, its own report follows this one and decides.
pub(super) fn content_resized(s: &mut Workspace, slot: Option<SlotId>, width: f32) {
    let Some(rail) = rail_mut(s, slot) else {
        return;
    };
    if std::mem::replace(&mut rail.content, width) == width {
        return;
    }
    let offset = rail.pos.get()[0];
    if let Some(last) = &mut rail.followed {
        let pulled = offset - std::mem::replace(&mut last.offset, offset);
        last.edges = last.edges.map(|edge| edge + pulled);
    }
}

impl TabStrip {
    pub fn overflows(&self) -> bool {
        self.content > self.room + 1.
    }

    pub fn scroller(&self, strip: El, overflow: bool) -> El {
        let (fade, pos, told) = (self.fade.clone(), self.pos.clone(), self.told.clone());
        strip
            .scroll_x()
            .scroll_edge_fade(if overflow { 12. } else { 0. })
            .on_scroll_offset(move |p: ScrollPos| {
                pos.set([p.offset[0], p.max[0]]);
                told.set([told.get()[1], p.viewport[0]]);
                fade[0].set(if p.offset[0] > 0.5 { 1. } else { 0.35 });
                fade[1].set(if p.offset[0] < p.max[0] - 0.5 {
                    1.
                } else {
                    0.35
                });
            })
    }

    pub fn step(&self, key: &str, direction: i32, tx: &mut Tx) {
        let width = self.viewport[2];
        let step = (width * 0.6).max(80.).min(width);
        let [offset, max] = self.pos.get();
        tx.scroll_to_x(key, (offset + step * direction as f32).clamp(0., max));
    }
}

const SLOT_PAGING_WIDTH: f32 = 72.;

pub(super) fn slot_tabs(s: &Workspace, cx: SlotCtx<'_>, id: SlotId) -> (El, f32) {
    let rail = &s.slots.get(id).expect("slot header").rail;
    let key = format!("slot-tabs:{}", id.0);
    let multi = cx.model.connected
        && cx
            .session
            .and_then(|session| cx.model.views.get(session))
            .is_some_and(|v| v.windows.len() > 1);
    // In a very small slot, preserve the tab handle and wheel/touch scrolling.
    let arrows = multi && rail.overflows() && rail.room >= SLOT_PAGING_WIDTH;
    let arrow = |next: bool| {
        let (name, icon, help, direction) = if next {
            ("next", &RIGHT, "Scroll next tabs", 1)
        } else {
            ("previous", &LEFT, "Scroll previous tabs", -1)
        };
        let key = key.clone();
        chrome_button_in(
            format!("slot-{name}-tabs:{}", id.0),
            icon,
            help,
            help,
            20.,
            rgb(ink()),
            move |s, tx| {
                s.clear_focus_history_walk();
                if let Some(slot) = s.slots.get(id) {
                    slot.rail.step(&key, direction, tx);
                }
            },
        )
        .live_opacity(&rail.fade[usize::from(next)])
    };
    let mut strip = rail
        .scroller(
            row().key(key.clone()).w(0.).grow(1.).min_w(0.).h(22.),
            multi && rail.overflows(),
        )
        .on_layout(move |s: &mut Workspace, r| {
            if let Some(slot) = s.slots.get_mut(id) {
                slot.rail.viewport = r;
            }
        });
    let mut minimum = if cx.area[2] < super::slots::FLOOR {
        0.
    } else {
        18.
    };
    if cx.model.connected {
        let (mut names, floors, reserved) = append_tabs(
            s,
            cx,
            row()
                .key(format!("slot-names:{}", id.0))
                .gap(2.)
                .h_full()
                .on_layout(move |s: &mut Workspace, r| content_resized(s, Some(id), r[2])),
        );
        if cx.area[2] >= 136. && reserved > 0. {
            // Leave the picker 38 pt on tight rows and 46 pt otherwise,
            // plus the two 24 pt slot actions and their surrounding gaps.
            let others = if tight_picker(cx.area[2], reserved) {
                98.
            } else {
                114.
            };
            minimum = reserved.min(cx.area[2] - others);
        }
        if s.settings.interface.tabs_fill_available_space {
            let width = (floors - 2.).max(0.);
            names = names.grow(1.).w(width).min_w(width);
        }
        strip = strip.child(names);
    }
    let track = row()
        .key(format!("slot-track:{}", id.0))
        .w(0.)
        .grow(1.)
        .min_w(minimum)
        .h(22.)
        .center_y()
        .on_layout(move |s: &mut Workspace, r| {
            if let Some(slot) = s.slots.get_mut(id) {
                slot.rail.room = r[2];
            }
        })
        .children(arrows.then(|| arrow(false)))
        .child(s.rearrange.measure_rail(strip, Rail::Slot(id)))
        .children(arrows.then(|| arrow(true)));
    (track, minimum)
}

/// Two actions, gaps and insets take 68 pt. The full picker needs
/// another 90 for its glyph, session, chevron and padding.
pub(super) fn tight_picker(width: f32, reserved: f32) -> bool {
    width < 220. || width - reserved < 158.
}
