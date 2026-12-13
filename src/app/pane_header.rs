//! When a pane has a header and what its trailing buttons do: Split right, Split down, Zoom
//! and Close, each on the pane the header belongs to, focused or not.
//!
//! Settings → Interface → Pane headers decides where the header is. Auto follows the density
//! (a row in Comfortable, merged into the slot when it fits, none in Compact).
//! Always puts one on every pane, On hover floats it over the top
//! of the pane the pointer rests on, and Hidden draws none. A header that floats never moves the terminal
//! under it: the grid keeps its rows, so nothing is resized on the server.
use super::{
    panel::{Intent, PaneAction},
    slots::SlotCtx,
    splits::SplitWay,
    theme::*,
    widgets::glyph,
    workspace::Workspace,
};
use rex_rune::{
    layers, layout,
    settings::{PaneDensity, PaneHeader},
};
use rexrs::api::session::Window;
use rune::{Cursor, El, Icon, SpringPair, Transition, Tx, el, row, text};
use serde_json::{Value, json};
use std::time::Duration;

/// Floats the header on every pane that has no row, until it is run again.
pub const TOGGLE: &str = "client.pane_headers.toggle";

/// A header button's square, and the icon in it.
pub const BUTTON: f32 = 24.;
const ICON: f32 = 14.;
/// The band along a pane's top edge where the pointer brings an On hover header out.
pub const REVEAL: f32 = 36.;
/// How long the pointer rests in the band before the header shows, and how long after it left
/// the header stays. A pass on the way to the toolbar shows nothing.
const REVEAL_AFTER: Duration = Duration::from_millis(90);
const HIDE_AFTER: Duration = Duration::from_millis(220);
/// An action that cannot run now keeps its place at this opacity.
pub const UNAVAILABLE: f32 = 0.35;
/// A header row's leading and trailing pads and the gap between its children, which `panes`
/// lays it out with: [`glyph_fits`] counts the same numbers.
pub const HEADER_LEAD: f32 = 12.;
pub const HEADER_TAIL: f32 = 8.;
pub const HEADER_GAP: f32 = 8.;
/// A program glyph's slot in a header.
const GLYPH: f32 = 15.;
/// The first letters of the name, which a header keeps beside the glyph: a glyph with no room
/// for them beside it is not worth pushing the name out for.
const NAME_ROOM: f32 = 36.;
const BUTTON_GAP: f32 = 2.;
/// Below [`ROOMY`] a header keeps Zoom and Close only; the pane menu has the splits.
const ROOMY: f32 = 200.;

pub const fn action_width(count: usize) -> f32 {
    (BUTTON + BUTTON_GAP) * count as f32 - BUTTON_GAP
}

/// How many trailing buttons a header `width` wide draws: Split right and Split down join Zoom
/// and Close from [`ROOMY`] up.
pub fn buttons(width: f32) -> usize {
    if width >= ROOMY { 4 } else { 2 }
}

/// Keep both tight gaps around the spacer and all the action buttons.
pub fn retry_below(width: f32, lead: f32, extras: f32) -> bool {
    width < lead + action_width(buttons(width)) + HEADER_TAIL + extras + 4.
}

/// The Retry button just before the action cluster.
pub fn retry_width() -> f32 {
    20. + rune::text::measure("Retry", &[], medium(11.5), None).0
}

/// Include the extra gap before each status. The strip can shed its detail
/// but never its Retry button.
pub fn extras(word: Option<&str>, zoom: bool, retry: bool, width: f32) -> f32 {
    let measure = |label: &str, size| rune::text::measure(label, &[], medium(size), None).0;
    let mut extra = word.map_or(0., |word| HEADER_GAP + measure(word, 11.5));
    if zoom {
        extra += HEADER_GAP + 14. + measure("Zoomed", 10.5);
    }
    if retry {
        extra += HEADER_GAP + retry_width();
        if width >= 260. {
            extra += 8. + measure("Offline", 11.5);
        }
    }
    extra
}

/// Whether a header `width` wide can keep its glyph: `lead` is its leading pad, `buttons` how
/// many it draws and `extras` what else is in the row. False where the glyph would push the
/// buttons or anything beside them past the room the row has without it.
pub fn glyph_fits(width: f32, lead: f32, buttons: usize, extras: f32) -> bool {
    width
        >= lead + GLYPH + NAME_ROOM + action_width(buttons) + HEADER_TAIL + HEADER_GAP * 3. + extras
}

/// A header's leading pad: clear of a card's 12 pt corner, or lined up with the terminal's text
/// under a header drawn edge to edge.
pub fn lead(s: &Workspace, full_bleed: bool) -> f32 {
    if full_bleed {
        s.settings.padding().0.max(8.)
    } else {
        HEADER_LEAD
    }
}

/// Fades combine once. Text and controls use opaque, contrast-tested ink,
/// never opacity on a parent shared with a status word or progress bar.
pub fn header_fades(s: &Workspace, focused: bool, faded: bool) -> bool {
    let i = &s.settings.interface;
    faded
        || (i.fade_inactive_pane_headers && !focused)
        || (i.fade_pane_headers_in_inactive_window && !s.window_focused)
}

/// Headers brought out without a setting change. Never saved.
#[derive(Default)]
pub struct Reveal {
    /// The pane whose top edge the pointer rests on, in On hover.
    pub hover: Option<(super::workspace::HostId, String)>,
    /// Reveal pane headers is on: every pane without a header row floats one.
    pub pinned: bool,
    // Separate from the delayed top-edge reveal. Only the header itself
    // discloses controls, even when the same block ID occurs on two hosts.
    actions: Option<(
        Option<rex_rune::slots::SlotId>,
        super::workspace::HostId,
        String,
    )>,
}

pub fn watch(header: El, cx: SlotCtx<'_>, block: &str) -> El {
    let key = (cx.id, cx.host_id, block.to_owned());
    header.on_hover_change(move |s: &mut Workspace, inside, _| {
        let current = &mut s.header_reveal.actions;
        if inside {
            *current = Some(key.clone());
        } else if current.as_ref() == Some(&key) {
            *current = None;
        }
    })
}

/// How a pane's header is drawn now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    None,
    /// A row above the terminal.
    Row,
    /// Over the terminal's top edge.
    Floating,
    /// In the window's title row ([`in_title`]): the pane draws none of its own.
    Title,
    /// The slot carries the pane controls, status and Retry.
    Slot,
}

/// One pane and nothing zoomed.
fn single(window: &Window) -> bool {
    !layout::any_zoomed(window) && layout::placements(window, None).0.len() == 1
}

/// Whether Zoom has anything to do in this tab: it zooms one pane of several, or restores
/// the zoomed one. The only pane of a tab already has the whole of it. The header's button,
/// the pane menu and Commands all follow this.
pub fn can_zoom(window: &Window) -> bool {
    !single(window)
}

/// Whether `window` holds the last pane of the session on screen: one tab, with one pane.
/// Its header's Close is not offered, as in Rex for macOS; the pane menu, Commands and the
/// tab's own menu still close it.
fn last_pane(cx: super::slots::SlotCtx<'_>, window: &Window) -> bool {
    single(window)
        && cx
            .session
            .and_then(|id| cx.model.views.get(id))
            .is_some_and(|v| v.windows.len() == 1)
}

/// Reserve the full controls and the longest activity and Retry combination
/// even while idle. A status change must never move the grid. Below this
/// width a dedicated row leaves the slot's picker and tab rail usable.
pub fn merged_block<'a>(s: &Workspace, cx: SlotCtx<'a>) -> Option<&'a str> {
    if cx.id.is_none()
        || !cx.model.connected
        || cx.area[2] < 480.
        || s.settings.pane_header != PaneHeader::Auto
        || s.settings.pane_density != PaneDensity::Comfortable
    {
        return None;
    }
    let window = cx.window?;
    let [layer] = window.layers.as_slice() else {
        return None;
    };
    if layers::floating(layer) || !tiled_full_bleed(s, window) {
        return None;
    }
    let block = layer.layout.as_ref()?.block_id.as_deref()?;
    (window.focused_block_id.as_deref() == Some(block)).then_some(block)
}

fn rows(s: &Workspace) -> bool {
    match s.settings.pane_header {
        PaneHeader::Always => true,
        PaneHeader::Auto => s.settings.pane_density == PaneDensity::Comfortable,
        PaneHeader::OnHover | PaneHeader::Hidden => false,
    }
}

/// Whether the lone pane of `window` has its header in the window's title row, as in Rex for
/// macOS: where the toolbar is the title bar and has its row, or the title strip stands in
/// for it, and the pane would have a header row of its own. Its name is the window's title
/// and its buttons end the row.
pub fn in_title(s: &Workspace, window: &Window) -> bool {
    use super::toolbar_reveal::{Placement, placement, shows_title_strip};
    s.unified_title
        && !s.slots.in_workspace()
        && single(window)
        && (placement(s) == Placement::Row || shows_title_strip(s))
        && rows(s)
}

/// A tab with one pane, not zoomed, draws it edge to edge: no card or margin. Its header, if
/// it has one, is a row across the top of it, or the window's title row. With headers always
/// shown it is otherwise a card like any other.
pub fn full_bleed(s: &Workspace, window: &Window) -> bool {
    single(window) && (s.settings.pane_header != PaneHeader::Always || in_title(s, window))
}

/// A floating layer does not take the edge-to-edge layout away from a sole tiled pane.
pub fn tiled_full_bleed(s: &Workspace, window: &Window) -> bool {
    !layout::any_zoomed(window)
        && layers::tiled(window).is_some_and(|layer| {
            layer.blocks.len() == 1
                && layer
                    .layout
                    .as_ref()
                    .is_some_and(|root| root.block_id.is_some())
        })
        && s.settings.pane_header != PaneHeader::Always
}

/// A pane can fill the area on its own or occupy it beneath floating cards.
pub fn placement_full_bleed(s: &Workspace, window: &Window, placement: &layout::Placement) -> bool {
    full_bleed(s, window)
        || (window
            .layers
            .get(placement.layer_index)
            .is_some_and(|layer| !layers::floating(layer))
            && tiled_full_bleed(s, window))
}

/// Room kept above the header, a row or a floating one, of a pane whose top is the top of
/// the window: `rect` is the pane's, within the pane area. That happens only while the
/// toolbar has no row of its own, for a lone pane and for the top panes of a Compact tab.
/// The toolbar's reveal edge (and the window's resize edge within it) must stay clear of the
/// header's buttons: a pointer resting on Close would otherwise bring the toolbar out over
/// it, with Close app where Close pane was. A card gets credit for its outer margin.
pub fn clearance_in(area: [f32; 4], rect: [f32; 4]) -> f32 {
    // The area alone decides, with no look at the Toolbar setting: the pane's rectangle
    // comes from the same area, so both change in the same commit when the setting does,
    // and the terminal is resized once, not twice.
    (super::toolbar_reveal::EDGE - (area[1] + rect[1])).max(0.)
}

pub fn placement_in(
    s: &Workspace,
    cx: super::slots::SlotCtx<'_>,
    window: &Window,
    block: &str,
) -> Placement {
    if in_title(s, window) {
        Placement::Title
    } else if merged_block(s, cx) == Some(block) {
        Placement::Slot
    } else if rows(s) {
        Placement::Row
    } else if s.header_reveal.pinned
        || cx.focused
            && (s.grabbed_header() == Some(block) || s.rearrange.held_pane() == Some(block))
        || s.settings.pane_header == PaneHeader::OnHover
            && s.header_reveal.hover.as_ref() == Some(&cx.key(block))
    {
        Placement::Floating
    } else {
        Placement::None
    }
}

/// A split can reveal the other panes' actions even with permanent rows.
pub fn can_reveal(s: &Workspace) -> bool {
    !rows(s) || s.slots.in_workspace() || s.model().window().is_some_and(can_zoom)
}

impl Workspace {
    /// Reveal pane headers, and the same again to put them back.
    pub fn toggle_pane_headers(&mut self) {
        self.header_reveal.pinned = !self.header_reveal.pinned && can_reveal(self);
    }
}

fn zoomed(window: &Window, block: &str) -> bool {
    layout::is_zoomed(window, block)
}

/// The quiet word beside the name of a pane that fills its tab while the others wait.
pub fn zoomed_chip(cx: SlotCtx<'_>, window: &Window, block: &str) -> Option<El> {
    zoomed(window, block).then(|| {
        let help = if layout::tiled_zoom(window) == Some(block) {
            "The other tiled panes of this tab are hidden behind this one until it is restored."
        } else {
            "The other panes of this tab are hidden until this one is restored."
        };
        let slot = cx.id;
        let target = block.to_owned();
        el().key(format!("pane-zoomed:{block}"))
            .role("button")
            .label("Restore pane")
            .cursor(Cursor::Pointer)
            .preserve_focus_on_press(true)
            .tab_index(-1)
            .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                run(s, slot, &target, PaneAction::Zoom, tx);
            })
            .h(18.)
            .px(7.)
            .center()
            .radius(6.)
            .fill(tint(KEYCAP_FILL))
            .help(format!("Restore pane · {help}"))
            .child(text("Zoomed").font(medium(10.5)).color(rgb(keycap_ink())))
    })
}

pub(super) fn run(
    s: &mut Workspace,
    slot: Option<rex_rune::slots::SlotId>,
    block: &str,
    action: PaneAction,
    tx: &mut Tx,
) {
    if let Some(slot) = slot {
        s.focus_slot(slot, tx);
    }
    if let Some(target) = s.target(block) {
        s.perform(Intent::Pane(target, action), tx);
    }
    tx.blur();
}

/// A header button: no fill at rest, a rounded one under the pointer, which also lights the
/// icon. It never keeps Rune focus, so the next key still reaches the terminal. With no
/// `action` it cannot run now: it stays in its place, dim, and says why.
fn button(
    key: String,
    icon: &'static Icon,
    label: &str,
    help: String,
    rest: rune::Color,
    destructive: bool,
    action: Option<(Option<rex_rune::slots::SlotId>, String, PaneAction)>,
) -> El {
    let b = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .size(BUTTON, BUTTON)
        .center()
        .radius(6.)
        .continuous_corners()
        .help(help);
    let Some((slot, block, action)) = action else {
        return b.child(glyph(icon, ICON, rgb(muted())).opacity(UNAVAILABLE));
    };
    let hover = if destructive {
        rgb(danger()).alpha(0.22)
    } else {
        tint(0.09)
    };
    b.cursor(Cursor::Pointer)
        .hover_group()
        .press_scale(0.96)
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .on_press(move |s: &mut Workspace, tx: &mut Tx| {
            run(s, slot, &block, action, tx);
        })
        .child(
            el().size(22., 22.)
                .radius(6.)
                .center()
                .group_fill(hover)
                .child(glyph(icon, ICON, rest).group_color(rgb(ink()))),
        )
}

/// The buttons at a header's trailing end. `lit` is the focused pane's header.
pub fn actions(s: &Workspace, window: &Window, block: &str, width: f32, lit: bool) -> El {
    actions_in(
        s,
        s.slot_ctx(None).expect("active slot"),
        window,
        block,
        width,
        // The title row's pane is its tab's only one, which never fades.
        (lit, false),
    )
}

pub fn revealed(s: &Workspace, cx: super::slots::SlotCtx<'_>, block: &str, merged: bool) -> bool {
    s.header_reveal.pinned
        || (merged && s.slots.hovered_header == cx.id)
        || s.header_reveal
            .actions
            .as_ref()
            .is_some_and(|(slot, host, id)| *slot == cx.id && *host == cx.host_id && id == block)
}

/// `look` is whether the header is the focused pane's (lit) and whether Fade inactive panes
/// dims its pane.
pub fn actions_in(
    s: &Workspace,
    cx: super::slots::SlotCtx<'_>,
    window: &Window,
    block: &str,
    width: f32,
    (lit, faded): (bool, bool),
) -> El {
    let merged = merged_block(s, cx) == Some(block);
    let count = if merged { 3 } else { buttons(width) };
    let cluster = row()
        .key(format!("pane-actions:{block}"))
        .gap(BUTTON_GAP)
        .center_y()
        .size(action_width(count), BUTTON)
        .instant_changes()
        .motion(STILL)
        .transition(no_presence());
    if !lit && !revealed(s, cx, block, merged) {
        return cluster.inert();
    }
    let rest = rgb(if header_fades(s, lit, faded) || !s.window_focused {
        palette().header_icon_rest
    } else {
        muted()
    });
    let hint = |label: &str, action: &str, args: Value| {
        let keys = s.shortcut_detail(action, &args);
        if keys.is_empty() {
            label.to_owned()
        } else {
            format!("{label} · {keys}")
        }
    };
    let on = |action: PaneAction| Some((cx.id, block.to_owned(), action));
    let mut cluster = cluster;
    if count >= 3 {
        cluster = cluster
            .child(button(
                format!("pane-split-right:{block}"),
                &SPLIT_RIGHT,
                "Split right",
                hint("Split right", "pane.split", json!({"direction": "right"})),
                rest,
                false,
                on(PaneAction::Split(SplitWay::Right)),
            ))
            .child(button(
                format!("pane-split-down:{block}"),
                &SPLIT_DOWN,
                "Split down",
                hint("Split down", "pane.split", json!({"direction": "down"})),
                rest,
                false,
                on(PaneAction::Split(SplitWay::Down)),
            ));
    }
    if merged {
        // Distinguish ending a pane from removing its slot. Like Close pane
        // in the menu, this goes through the usual human close policy.
        return cluster.child(button(
            format!("pane-close:{block}"),
            &CLOSE_PANE,
            "Close pane",
            hint("Close pane…", "pane.close", Value::Null),
            rest,
            true,
            on(PaneAction::Close),
        ));
    }
    let zoom = if zoomed(window, block) {
        button(
            format!("pane-zoom:{block}"),
            &RESTORE,
            "Restore pane",
            hint("Restore pane", "pane.zoom", Value::Null),
            rest,
            false,
            on(PaneAction::Zoom),
        )
    } else if !can_zoom(window) {
        // The only pane already has the whole tab.
        button(
            format!("pane-zoom:{block}"),
            &ZOOM,
            "Zoom pane",
            "Zoom pane · this tab has one pane".into(),
            rest,
            false,
            None,
        )
    } else {
        button(
            format!("pane-zoom:{block}"),
            &ZOOM,
            "Zoom pane",
            hint("Zoom pane", "pane.zoom", Value::Null),
            rest,
            false,
            on(PaneAction::Zoom),
        )
    };
    let close = if last_pane(cx, window) {
        button(
            format!("pane-close:{block}"),
            &CLOSE,
            "Close pane",
            "Close pane · the session's only pane".into(),
            rest,
            true,
            None,
        )
    } else {
        button(
            format!("pane-close:{block}"),
            &CLOSE,
            "Close pane",
            hint("Close pane…", "pane.close", Value::Null),
            rest,
            true,
            on(PaneAction::Close),
        )
    };
    cluster.child(zoom).child(close)
}

/// A floating header's surface: the popover colour over the terminal, with a hairline below
/// it. Inside a card it sits within the border and follows the card's top corners. On a
/// pane with no card its row sits `top` down inside the surface (see [`clearance`]).
pub fn floating(header: El, card_radius: f32, top: f32) -> El {
    let (edge, radius) = if card_radius > 0. {
        (1., card_radius - 1.)
    } else {
        (0., 0.)
    };
    el().key("pane-header-float")
        .pin(Some(edge), Some(edge), Some(edge), None)
        // The surface still starts at the pane's edge; only what is in it moves down.
        .pt(top)
        .corners([radius, radius, 0., 0.])
        .continuous_corners()
        .fill(rgb(popover()).alpha(if palette().dark { 0.96 } else { 0.98 }))
        .box_shadow(shadow(0., 6., 18., drop_shadow(0.4)))
        .transition(Transition::opacity().springs(SpringPair::new(SNAPPY, SNAPPY)))
        .child(
            el().pin(Some(0.), None, Some(0.), Some(0.))
                .h(1.)
                .fill(border_strong()),
        )
        .child(header)
}

/// Observe the completed tap on the underlying grid or its padding. The
/// hover band itself never receives a press or claims a finger.
pub fn touch_reveal(s: &mut Workspace, tx: &Tx, top: f32, inset: f32) {
    if tx.touch_tap() && tx.press_point().is_some_and(|p| p.y + inset < REVEAL + top) {
        s.toggle_pane_headers();
    }
}

/// The band along a pane's top edge that brings its On hover header out and keeps it while
/// the pointer is on it. It takes no presses: until the header shows, the terminal under the
/// band works as everywhere else. `top` is how far down the header floats, so the band
/// still reaches under all of it.
pub fn reveal_band(id: (super::workspace::HostId, String), top: f32) -> El {
    let block = &id.1;
    el().key(format!("pane-header-band:{block}"))
        .pin(Some(0.), Some(0.), Some(0.), None)
        .h(REVEAL + top)
        .on_hover_change(move |s: &mut Workspace, inside: bool, _: &mut Tx| {
            if inside {
                s.header_reveal.hover = Some(id.clone());
            } else if s.header_reveal.hover.as_ref() == Some(&id) {
                s.header_reveal.hover = None;
            }
        })
        .hover_delays(REVEAL_AFTER, HIDE_AFTER)
}
