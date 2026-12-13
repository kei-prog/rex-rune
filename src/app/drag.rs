//! Pointer-only rearrangement. Cues are local; order and geometry are always Rex's.
//! Sessions reorder from the sidebar and from the switcher with the same request.
//! With multi-server workspaces on, a sidebar session or tab, or a toolbar tab, carried past
//! its own list onto the window's canvas goes into a workspace instead: that is local only and
//! sends nothing to any server.
use super::{
    navigation::Visit,
    panel::PanelKind,
    theme::{CARD_RADIUS, STILL, accent, drop_cue_border, ink, medium, popover, rgb},
    workspace::{HostId, Workspace},
};
use rex_rune::{
    connection::{HostCommand, LayoutDrop, TRANSFER_WINDOW_MIN_API_REVISION},
    layout,
    slots::{Direction, DropZone, SlotId, drop_zone, half_toward},
};
use rexrs::api::session;
use rune::{El, Live, Phase, PointerButton, Tx, el, row, text};
use std::{cell::RefCell, collections::HashMap};

const SLOP: f32 = 4.;
pub(super) const DIM: f32 = 0.55;
/// Along the canvas's left and top edges, beside the sidebar and under the toolbar, where a
/// row carried just past its own list reorders nothing and drops nothing either.
const DEAD_STRIP: f32 = 24.;
/// A drop zone narrower than this names itself to assistive technology only.
const LABEL_ROOM: f32 = 96.;
type Rect = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Rail {
    Toolbar,
    Slot(SlotId),
    Sidebar,
    /// The session switcher's list, under the toolbar's identity chip.
    Switcher,
}

impl Rail {
    fn axis(self) -> usize {
        usize::from(matches!(self, Self::Sidebar | Self::Switcher))
    }

    /// The space between two neighbouring rows, in points.
    fn gap(self) -> f32 {
        if self == Self::Switcher { 1. } else { 2. }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Item {
    Session(HostId, String),
    /// A session's row in the switcher: the same session, measured where that list draws it.
    Switcher(HostId, String),
    Tab(Rail, HostId, String, String),
    Pane(HostId, String, String),
}

impl Item {
    fn host(&self) -> HostId {
        match *self {
            Self::Session(host, _)
            | Self::Switcher(host, _)
            | Self::Tab(_, host, ..)
            | Self::Pane(host, ..) => host,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Measure {
    Item(Item),
    Rail(Rail),
    /// The pane area.
    Canvas,
    /// A workspace slot's card.
    Slot(SlotId),
    Header(SlotId),
    FloatingStatus,
}

/// Where a drop on the canvas puts the carried session or tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropTarget {
    /// Into an empty workspace or a slot with nothing in it.
    Fill(SlotId),
    /// In a new slot on this side of a slot.
    Split(SlotId, Direction),
    /// In place of what a slot shows.
    Replace(SlotId),
    /// A slot already shows it: that slot is focused.
    Focus(SlotId),
    /// From one server's view: a new workspace with it on this side.
    NewWorkspace(Direction),
}

impl DropTarget {
    pub(super) fn label(self) -> String {
        match self {
            Self::Fill(_) => "Add to workspace".to_owned(),
            Self::Split(_, way) => format!("Split {}", way.word()),
            Self::Replace(_) => "Replace".to_owned(),
            Self::Focus(_) => "Already in this workspace".to_owned(),
            Self::NewWorkspace(way) => format!("New workspace, split {}", way.word()),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    // Rune writes these in window points as drawn, including scroll, springs and UI zoom.
    // Keep only elements mounted by the latest view, without committing on every scroll.
    rects: RefCell<HashMap<Measure, (Live<Rect>, bool)>>,
    pub(super) gesture: Option<Gesture>,
    pub(super) cue: Option<Cue>,
}

pub(super) struct Gesture {
    item: Item,
    epoch: u64,
    // The foreground context is independent of the source: sidebar rows may be off-session.
    foreground: (HostId, Option<String>, Option<String>),
    point: Option<[f32; 2]>,
    // The press came from a pointer that hovers (a mouse). Only such a pointer can leave the
    // window while it holds; a finger hovers nothing from the start.
    hovers: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum Cue {
    Insert {
        before: Option<String>,
        bar: Rect,
    },
    Transfer {
        host: HostId,
        session: String,
    },
    Swap(String),
    /// A drop on the canvas, and the part of it that is lit.
    Canvas {
        target: DropTarget,
        zone: Rect,
    },
}

impl State {
    fn measure(&self, e: El, key: Measure) -> El {
        let mut rects = self.rects.borrow_mut();
        let (rect, mounted) = rects
            .entry(key)
            .or_insert_with(|| (Live::new([0.; 4]), false));
        *mounted = true;
        e.drawn_rect_into(rect)
    }

    pub(super) fn measure_rail(&self, e: El, rail: Rail) -> El {
        self.measure(e, Measure::Rail(rail))
    }

    pub(super) fn measure_item(&self, e: El, item: Item) -> El {
        self.measure(e, Measure::Item(item))
    }

    pub(super) fn measure_canvas(&self, e: El) -> El {
        self.measure(e, Measure::Canvas)
    }

    pub(super) fn measure_slot(&self, e: El, id: SlotId) -> El {
        self.measure(e, Measure::Slot(id))
    }

    pub(super) fn measure_status(&self, e: El) -> El {
        self.measure(e, Measure::FloatingStatus)
    }

    pub(super) fn measure_header(&self, e: El, id: SlotId) -> El {
        self.measure(e, Measure::Header(id))
    }

    pub(super) fn finish_view(&self) {
        self.rects
            .borrow_mut()
            .retain(|_, (_, mounted)| std::mem::take(mounted));
    }

    fn rect(&self, key: Measure) -> Option<Rect> {
        let r = self.rects.borrow().get(&key)?.0.get();
        (r[2] > 0. && r[3] > 0.).then_some(r)
    }

    fn item_rect(&self, item: Item) -> Option<Rect> {
        self.rect(Measure::Item(item))
    }

    pub(super) fn dimmed(&self, item: &Item) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| &g.item == item && g.point.is_some())
    }

    pub(super) fn held_pane(&self) -> Option<&str> {
        match &self.gesture.as_ref()?.item {
            Item::Pane(_, _, block) => Some(block),
            _ => None,
        }
    }

    pub(super) fn holding_toolbar(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| matches!(g.item, Item::Tab(Rail::Toolbar, ..)))
    }

    /// The pointer is down on something it can carry, so a list's highlight waits for it.
    /// From the press, not the slop: one fast move can cross the slop and a row together.
    pub(super) fn holding(&self) -> bool {
        self.gesture.is_some()
    }

    /// The mouse carrying a switcher row is no longer over the window.
    fn left_window(&self, tx: &Tx) -> bool {
        self.gesture.as_ref().is_some_and(|g| {
            matches!(g.item, Item::Switcher(..)) && g.hovers && !pointer_in_window(tx)
        })
    }

    /// The switcher is a popup: its insertion bar is drawn over it, not under.
    pub(super) fn in_switcher(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| matches!(g.item, Item::Switcher(..)))
    }

    pub(super) fn bar(&self, scale: f32) -> Option<El> {
        let Some(Cue::Insert { bar, .. }) = self.cue else {
            return None;
        };
        let [x, y, w, h] = bar.map(|v| v / scale);
        Some(
            el().key("drag-insertion")
                .absolute(x, y)
                .size(w, h)
                .fill(rgb(accent()))
                .children(
                    (w > h)
                        .then(|| {
                            [0., w - 4.].map(|left| {
                                el().absolute(left, -1.)
                                    .size(4., 4.)
                                    .radius(2.)
                                    .fill(rgb(accent()))
                                    .inert()
                            })
                        })
                        .into_iter()
                        .flatten(),
                )
                .inert()
                .motion(STILL),
        )
    }
}

impl State {
    /// The lit drop zone on the canvas, with what a release there does.
    pub(super) fn drop_cue(&self, scale: f32) -> Option<El> {
        let Some(Cue::Canvas { target, zone }) = self.cue else {
            return None;
        };
        let [x, y, w, h] = zone.map(|v| v / scale);
        let label = target.label();
        Some(
            el().key("workspace-drop-zone")
                .label(label.clone())
                .absolute(x, y)
                .size(w, h)
                .center()
                .radius(CARD_RADIUS)
                .continuous_corners()
                .fill(rgb(accent()).alpha(0.12))
                .border(2., rgb(drop_cue_border()))
                .inert()
                .motion(STILL)
                .children((w >= LABEL_ROOM).then(|| {
                    row()
                        .key("workspace-drop-label")
                        .h(24.)
                        .px(10.)
                        .center_y()
                        .radius(12.)
                        .fill(rgb(popover()))
                        .inert()
                        .motion(STILL)
                        .child(
                            text(label)
                                .font(medium(11.5))
                                .color(rgb(ink()))
                                .truncate()
                                .max_w((w - 24.).max(0.)),
                        )
                })),
        )
    }
}

fn contains([x, y, w, h]: Rect, [px, py]: [f32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let w = (a[0] + a[2]).min(b[0] + b[2]) - x;
    let h = (a[1] + a[3]).min(b[1] + b[3]) - y;
    (w > 0. && h > 0.).then_some([x, y, w, h])
}

/// In model order, each midpoint separates the gap before that row from the gap after it.
/// Before the source and immediately after it are the same slot, including at the end.
pub(super) fn insertion(
    rows: &[(&str, Rect)],
    source: &str,
    rail: Rail,
    clip: Rect,
    point: [f32; 2],
    scale: f32,
    end: Option<f32>,
) -> Option<Cue> {
    let axis = rail.axis();
    let across = 1 - axis;
    let source_slot = rows.iter().position(|(id, _)| *id == source)?;
    let first = rows.first()?.1;
    let last = rows.last()?.1;
    let end = end.unwrap_or(last[axis] + last[axis + 2]);
    // One point of space for the bar just outside the first and last row.
    let mut strip = first;
    strip[axis] -= scale;
    strip[axis + 2] = end + scale - strip[axis];
    let visible = intersect(strip, clip)?;
    if !contains(visible, point) {
        return None;
    }
    let slot = rows.partition_point(|(_, r)| point[axis] >= r[axis] + r[axis + 2] / 2.);
    if slot == source_slot || slot == source_slot + 1 {
        return None;
    }
    let next = rows.get(slot);
    // The bar sits in the gap above the next row. Sessions can also have tabs between
    // rows, so draw just above the next session, never halfway through its predecessor's tabs.
    let edge = next.map_or(end, |(_, next)| {
        next[axis]
            - if slot == 0 {
                0.
            } else {
                scale * rail.gap() / 2.
            }
    });
    let mut bar = visible;
    let thickness = (2. * scale).min(visible[axis + 2]);
    bar[axis] = (edge - thickness / 2.).clamp(
        visible[axis],
        visible[axis] + (visible[axis + 2] - thickness),
    );
    bar[axis + 2] = thickness;
    bar[across] += 2. * scale;
    bar[across + 2] = (bar[across + 2] - 4. * scale).max(0.);
    Some(Cue::Insert {
        before: next.map(|(id, _)| (*id).to_owned()),
        bar,
    })
}

pub(super) fn tiled_split(window: &session::Window) -> bool {
    !layout::any_zoomed(window)
        && rex_rune::layers::tiled(window).is_some_and(|l| {
            !rex_rune::layers::minimized(l)
                && l.layout
                    .as_ref()
                    .and_then(|r| r.split.as_ref())
                    .is_some_and(|split| split.before.is_some() && split.after.is_some())
        })
}

impl Workspace {
    fn drag_context(&self) -> (HostId, Option<String>, Option<String>) {
        (
            self.hosts[self.active].id,
            self.model().selected.clone(),
            self.model().window().and_then(|w| w.window_id.clone()),
        )
    }

    /// The switcher lists every session of a host in the server's order only while nothing
    /// filters it, and a row being renamed is a field, not a handle.
    fn switcher_in_order(&self) -> bool {
        self.panel.as_ref().is_some_and(|p| {
            matches!(p.kind, PanelKind::Picker(true))
                && p.rename.is_none()
                && p.inputs.first().is_none_or(|i| i.text.trim().is_empty())
        })
    }

    fn validate_drag(&self, g: &Gesture) -> Option<usize> {
        // A panel takes the pointer from what is under it. Only the switcher's own rows move
        // while it is open, and only they need it open.
        let panel = match g.item {
            Item::Switcher(..) => self.switcher_in_order(),
            _ => self.panel.is_none(),
        };
        if !panel || self.in_copy_mode() || self.drag_context() != g.foreground {
            return None;
        }
        let host = self.host_index(g.item.host())?;
        let model = &self.hosts[host].model;
        if !model.connected || g.epoch != model.connection_epoch {
            return None;
        }
        let sidebar = self.sidebar.is_open()
            && !self.settings.hosts[host].collapsed
            && self.host_visible_in_sidebar(host);
        let session_exists = |id: &str| model.sessions.iter().any(|s| s.session_id == id);
        let valid = match &g.item {
            Item::Tab(rail, _, session, id) => {
                let shown = match rail {
                    Rail::Toolbar => {
                        !self.slots.in_workspace()
                            && host == self.active
                            && !self.sidebar_tabs()
                            && model.selected.as_ref() == Some(session)
                    }
                    Rail::Slot(slot) => {
                        self.slots.in_workspace()
                            && self.slots.get(*slot).is_some_and(|slot| {
                                slot.host == g.item.host() && slot.session.as_ref() == Some(session)
                            })
                    }
                    Rail::Sidebar => sidebar && self.sidebar_tabs(),
                    // The switcher lists sessions, never tabs.
                    Rail::Switcher => false,
                };
                shown
                    && session_exists(session)
                    && model
                        .views
                        .get(session)
                        .is_some_and(|v| v.windows.iter().any(|w| w.window_id.as_ref() == Some(id)))
            }
            Item::Session(_, id) => sidebar && session_exists(id),
            Item::Switcher(_, id) => session_exists(id),
            Item::Pane(_, window, id) => {
                host == self.active
                    && model.window().is_some_and(|w| {
                        w.window_id.as_ref() == Some(window)
                            && tiled_split(w)
                            && layout::placements(w, None)
                                .0
                                .iter()
                                .any(|p| &p.block == id && w.layers[p.layer_index].kind == "tiled")
                    })
            }
        };
        valid.then_some(host)
    }

    /// Reordering and transfers within the lists first; past them, the canvas.
    fn destination(&self, g: &Gesture, host: usize, point: [f32; 2]) -> Option<Cue> {
        // The switcher is above both the toolbar and the workspace.
        if matches!(g.item, Item::Switcher(..)) {
            return self.rail_destination(g, host, point);
        }
        // Neither a revealed toolbar nor floating chips may pass a drop
        // through to the slot rail or canvas beneath them.
        if self.slots.in_workspace()
            && (point[1] < super::toolbar_reveal::shown_height(self) * self.ui_scale()
                || self
                    .rearrange
                    .rect(Measure::FloatingStatus)
                    .is_some_and(|r| contains(r, point)))
        {
            return None;
        }
        // Slot rails live *inside* the canvas. Even a no-op insertion or an
        // invalid transfer must consume the drop over the header.
        if self.slots.in_workspace()
            && let Some(slot) = self.slots.leaves.iter().find(|slot| {
                self.rearrange
                    .rect(Measure::Header(slot.id))
                    .is_some_and(|r| contains(r, point))
            })
        {
            return match &g.item {
                Item::Tab(Rail::Slot(id), ..) if *id == slot.id => {
                    self.rail_destination(g, host, point)
                }
                _ => None,
            };
        }
        self.rail_destination(g, host, point)
            .or_else(|| self.canvas_destination(g, point))
    }

    /// What a session or tab carried onto the canvas would do there: none over the dead
    /// strips, a gap between slots, or where it is already on screen in one server's view.
    fn canvas_destination(&self, g: &Gesture, point: [f32; 2]) -> Option<Cue> {
        if !self.multi_server_enabled() {
            return None;
        }
        let visit = match &g.item {
            Item::Session(host, session) => Visit {
                host: *host,
                session: session.clone(),
                window: None,
            },
            Item::Tab(Rail::Sidebar | Rail::Toolbar | Rail::Slot(_), host, session, window) => {
                Visit {
                    host: *host,
                    session: session.clone(),
                    window: Some(window.clone()),
                }
            }
            _ => return None,
        };
        let state = &self.rearrange;
        let scale = self.ui_scale();
        let canvas = state.rect(Measure::Canvas)?;
        let dead = DEAD_STRIP * scale;
        // A toolbar that floats over the canvas (shown on hover or revealed) is not canvas.
        let top = canvas[1].max(super::toolbar_reveal::shown_height(self) * scale);
        if !contains(canvas, point) || point[0] < canvas[0] + dead || point[1] < top + dead {
            return None;
        }
        let visit = self.resolve_visit(&visit);
        let (target, zone) = if !self.slots.in_workspace() {
            if self.server_visit().map(|v| self.resolve_visit(&v)) == Some(visit) {
                return None;
            }
            match drop_zone(canvas, point, scale, true)? {
                DropZone::Edge(way) => (DropTarget::NewWorkspace(way), half_toward(canvas, way)),
                DropZone::Center => return None,
            }
        } else if self.slots.is_empty_canvas() {
            (DropTarget::Fill(self.slots.focused), canvas)
        } else {
            // The slot under the pointer first: a gap between slots is no drop, even for a
            // tab another slot shows.
            let (slot, rect) = self.slots.leaves.iter().find_map(|slot| {
                state
                    .rect(Measure::Slot(slot.id))
                    .filter(|r| contains(*r, point))
                    .map(|r| (slot, r))
            })?;
            if let Some(shown) = self
                .slots
                .leaves
                .iter()
                .find(|slot| self.slot_visit(slot.id).as_ref() == Some(&visit))
            {
                let zone = state.rect(Measure::Slot(shown.id)).unwrap_or(rect);
                (DropTarget::Focus(shown.id), zone)
            } else if slot.session.is_none() {
                (DropTarget::Fill(slot.id), rect)
            } else {
                // The header has its own gestures. Start the top split band
                // immediately below it, even on a minimum-height card. Paint
                // the cue over the whole half that the new slot will occupy.
                let [x, y, width, height] = rect;
                let [_, header_y, _, h] = state.rect(Measure::Header(slot.id))?;
                let start = (header_y + h).max(top + dead);
                let body = [x, start, width, (y + height - start).max(0.)];
                match drop_zone(body, point, scale, self.slots.can_split())? {
                    DropZone::Edge(way) => {
                        (DropTarget::Split(slot.id, way), half_toward(rect, way))
                    }
                    DropZone::Center => (DropTarget::Replace(slot.id), rect),
                }
            }
        };
        Some(Cue::Canvas { target, zone })
    }

    /// A drop on the canvas: into, beside or in place of a slot, or a new workspace. Nothing
    /// goes to any server.
    fn drop_on_canvas(&mut self, visit: Visit, target: DropTarget, tx: &mut Tx) {
        match target {
            DropTarget::Focus(slot) => self.focus_slot(slot, tx),
            DropTarget::Fill(slot) | DropTarget::Replace(slot) => self.choose_slot(slot, visit, tx),
            DropTarget::Split(slot, way) => self.open_beside(visit, way, Some(slot), tx),
            DropTarget::NewWorkspace(way) => self.open_beside(visit, way, None, tx),
        }
    }

    fn rail_destination(&self, g: &Gesture, host: usize, point: [f32; 2]) -> Option<Cue> {
        let state = &self.rearrange;
        let model = &self.hosts[host].model;
        let host_id = g.item.host();
        let scale = self.ui_scale();
        let sidebar = state.rect(Measure::Rail(Rail::Sidebar)).filter(|_| {
            self.sidebar.is_open()
                && !self.settings.hosts[host].collapsed
                && self.host_visible_in_sidebar(host)
                && point[1] >= super::toolbar_reveal::shown_height(self) * scale
        });
        match &g.item {
            Item::Tab(rail, _, session, id) => {
                if sidebar.is_some_and(|r| contains(r, point))
                    && model
                        .protocol
                        .api_revision_at_least(TRANSFER_WINDOW_MIN_API_REVISION)
                    && let Some(to) = model.sessions.iter().find(|to| {
                        &to.session_id != session
                            && state
                                .item_rect(Item::Session(host_id, to.session_id.clone()))
                                .is_some_and(|r| contains(r, point))
                    })
                {
                    return Some(Cue::Transfer {
                        host: host_id,
                        session: to.session_id.clone(),
                    });
                }
                let clip = match rail {
                    Rail::Toolbar | Rail::Slot(_) => state.rect(Measure::Rail(*rail))?,
                    Rail::Sidebar => sidebar?,
                    Rail::Switcher => return None,
                };
                let windows = &model.views.get(session)?.windows;
                let rows = windows
                    .iter()
                    .filter_map(|w| w.window_id.as_deref())
                    .filter(|id| {
                        *rail != Rail::Toolbar || self.shown_pin_index(host, session, id).is_none()
                    })
                    .map(|id| {
                        Some((
                            id,
                            state.item_rect(Item::Tab(
                                *rail,
                                host_id,
                                session.clone(),
                                id.to_owned(),
                            ))?,
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let mut cue = insertion(&rows, id, *rail, clip, point, scale, None)?;
                if *rail == Rail::Toolbar
                    && let Cue::Insert { before, .. } = &mut cue
                    && before.is_none()
                    && let Some((last, _)) = rows.last()
                {
                    // Dropping after the last regular pill is still before any trailing
                    // pinned tabs in server order.
                    *before = windows
                        .iter()
                        .filter_map(|w| w.window_id.as_deref())
                        .skip_while(|window| window != last)
                        .nth(1)
                        .map(str::to_owned);
                }
                Some(cue)
            }
            Item::Session(_, id) => {
                let rows = model
                    .sessions
                    .iter()
                    .map(|s| {
                        let id = s.session_id.as_str();
                        Some((id, state.item_rect(Item::Session(host_id, id.to_owned()))?))
                    })
                    .collect::<Option<Vec<_>>>()?;
                // In vertical-tabs mode, a session and its tabs move as a group.
                // The final slot is below the last tab, not between its session and tabs.
                let mut end = None;
                if self.sidebar_tabs()
                    && let Some((session, _)) = rows.last()
                    && let Some(tab) = model
                        .views
                        .get(*session)
                        .and_then(|v| v.windows.iter().rev().find_map(|w| w.window_id.as_ref()))
                    && let Some(tail) = state.item_rect(Item::Tab(
                        Rail::Sidebar,
                        host_id,
                        (*session).to_owned(),
                        tab.clone(),
                    ))
                {
                    end = Some(tail[1] + tail[3]);
                }
                insertion(&rows, id, Rail::Sidebar, sidebar?, point, scale, end)
            }
            Item::Switcher(_, id) => {
                let rows = model
                    .sessions
                    .iter()
                    .map(|s| {
                        let id = s.session_id.as_str();
                        Some((id, state.item_rect(Item::Switcher(host_id, id.to_owned()))?))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let clip = state.rect(Measure::Rail(Rail::Switcher))?;
                insertion(&rows, id, Rail::Switcher, clip, point, scale, None)
            }
            Item::Pane(_, window, id) => {
                if point[1] < super::toolbar_reveal::shown_height(self) * scale {
                    return None;
                }
                let w = model.window()?;
                // Frontmost card wins, including a floating card that occludes a tiled one.
                let pane = layout::placements(w, None).0.into_iter().rev().find(|p| {
                    state
                        .item_rect(Item::Pane(host_id, window.clone(), p.block.clone()))
                        .is_some_and(|r| contains(r, point))
                })?;
                (w.layers[pane.layer_index].kind == "tiled" && &pane.block != id)
                    .then_some(Cue::Swap(pane.block))
            }
        }
    }

    /// The switcher's highlight follows the pointer, but stays on the held row for as long
    /// as a drag lasts: lit rows under a carried row would read as drop targets beside the
    /// insertion bar. At the release it is the pointer's again: whichever enabled row is
    /// under it, a footer row as much as a session, so Enter runs the row it was let go on.
    fn rehover_switcher(&mut self, tx: &Tx) {
        let row = self
            .entries()
            .iter()
            .enumerate()
            .position(|(i, e)| e.enabled && tx.is_hovered(&format!("entry:{i}")));
        if let (Some(row), Some(panel)) = (row, &mut self.panel) {
            panel.selected = row;
            panel.row = None;
        }
    }

    /// Whether host `host`'s switcher rows are handles now: the list is the server's whole
    /// order and the host can be asked. A row that is not one takes no drag handler at all,
    /// so nothing about it changes for a press, a wheel or a finger.
    pub(super) fn switcher_drags(&self, host: usize) -> bool {
        self.switcher_in_order() && self.hosts[host].model.connected
    }

    /// A switcher drag ends when the pointer leaves the window: the platform may report no
    /// motion after that, and a release would otherwise drop at the last gap it saw inside.
    pub(super) fn end_switcher_drag_outside(&mut self, tx: &Tx) -> bool {
        if !self.rearrange.left_window(tx) {
            return false;
        }
        self.cancel_rearrange();
        true
    }

    pub(super) fn cancel_rearrange(&mut self) {
        self.rearrange.gesture = None;
        self.rearrange.cue = None;
    }

    /// Revalidate on host and view changes and follow scrolling under a stationary pointer.
    pub(super) fn sync_rearrange(&mut self) -> bool {
        let Some(g) = &self.rearrange.gesture else {
            return false;
        };
        let Some(host) = self.validate_drag(g) else {
            self.cancel_rearrange();
            return true;
        };
        let cue = g.point.and_then(|point| self.destination(g, host, point));
        if self.rearrange.cue == cue {
            return false;
        }
        self.rearrange.cue = cue;
        true
    }

    fn finish_rearrange(&mut self, point: [f32; 2], tx: &mut Tx) {
        self.rearrange.cue = None;
        let Some(g) = self.rearrange.gesture.take().filter(|g| g.point.is_some()) else {
            return;
        };
        let Some(host) = self.validate_drag(&g) else {
            return;
        };
        let Some(target) = self.destination(&g, host, point) else {
            return;
        };
        if let Cue::Canvas { target, .. } = target {
            let visit = match g.item {
                Item::Session(host, session) => Visit {
                    host,
                    session,
                    window: None,
                },
                Item::Tab(_, host, session, window) => Visit {
                    host,
                    session,
                    window: Some(window),
                },
                _ => return,
            };
            self.drop_on_canvas(visit, target, tx);
            return;
        }
        let operation = match (g.item, target) {
            (Item::Tab(_, _, session, id), Cue::Insert { before, .. }) => {
                let mut p = session::MoveWindow::new(session, id);
                p.before_window_id = before;
                LayoutDrop::MoveWindow(p)
            }
            (Item::Tab(_, _, session, id), Cue::Transfer { session: to, .. }) => {
                LayoutDrop::TransferWindow(session::TransferWindow::new(session, id, to))
            }
            (Item::Session(_, id) | Item::Switcher(_, id), Cue::Insert { before, .. }) => {
                let mut p = session::Move::new(id);
                p.before_session_id = before;
                LayoutDrop::MoveSession(p)
            }
            (Item::Pane(.., id), Cue::Swap(to)) => {
                let Some(session) = g.foreground.1 else {
                    return;
                };
                LayoutDrop::SwapBlocks(session::SwapBlocks::new(session, id, to))
            }
            _ => return,
        };
        self.send(
            host,
            HostCommand::LayoutDrop {
                epoch: g.epoch,
                operation,
            },
        );
    }
}

/// The pointer is over the window: outside it, driven by touch or before its first move,
/// nothing is hovered.
fn pointer_in_window(tx: &Tx) -> bool {
    tx.is_hovered(super::input::TERMINAL_FOCUS)
}

/// Rune suppresses primary press and double-press past the same slop. Leave those handlers
/// in place for short clicks and keyboard activation; middle and secondary stay independent.
pub(super) fn attach(e: El, item: Item) -> El {
    e.on_drag(move |s: &mut Workspace, d, tx| {
        if tx.button() != PointerButton::Primary {
            return;
        }
        match d.phase {
            Phase::Down => {
                s.cancel_rearrange();
                let Some(host) = s.host_index(item.host()) else {
                    return;
                };
                let gesture = Gesture {
                    item: item.clone(),
                    epoch: s.hosts[host].model.connection_epoch,
                    foreground: s.drag_context(),
                    point: None,
                    hovers: pointer_in_window(tx),
                };
                if s.validate_drag(&gesture).is_some() {
                    s.clear_focus_history_walk();
                    s.rearrange.gesture = Some(gesture);
                }
            }
            Phase::Move => {
                let Some(g) = &mut s.rearrange.gesture else {
                    return;
                };
                // A list keyed by position (the switcher) redrew another row in the pressed
                // element: the drag is over now, as at the release, not a cue left standing.
                if g.item != item {
                    s.cancel_rearrange();
                    tx.instant();
                    return;
                }
                // Match Rune's per-axis click slop, so a release can't be both a click and a drop.
                if g.point.is_none() && d.dx.abs().max(d.dy.abs()) <= SLOP {
                    return;
                }
                g.point = Some(d.window_point());
                s.sync_rearrange();
                tx.instant();
            }
            Phase::Up => {
                let Some(g) = &s.rearrange.gesture else {
                    return;
                };
                // A list that is keyed by position (the switcher) can redraw another row in
                // the pressed element. The press is over all the same, and drops nothing.
                if g.item != item {
                    s.cancel_rearrange();
                    tx.instant();
                    return;
                }
                let was_armed = g.point.is_some();
                let switcher = matches!(item, Item::Switcher(..));
                // A release Rune reports at the last point it saw inside is not a drop there.
                if d.cancelled() || s.rearrange.left_window(tx) {
                    s.cancel_rearrange();
                } else {
                    s.finish_rearrange(d.window_point(), tx);
                }
                if was_armed {
                    if switcher {
                        s.rehover_switcher(tx);
                    }
                    tx.instant();
                }
            }
        }
    })
}
