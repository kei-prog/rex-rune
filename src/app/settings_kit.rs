//! What every Settings page is built from, so pages share one rhythm and one set of controls.
//!
//! - [`page`] stacks [`section`]s. A section is a heading, one or more [`card`]s and, when a
//!   group needs explaining, a [`footnote`] under them.
//! - A [`card`] holds rows and draws the divider between each pair itself: a page never
//!   places a divider.
//! - Rows: [`setting`] (a label, at most one sentence of help, and a control in the trailing
//!   slot), [`select_row`] (a setting whose control is a [`value_popup`]), [`disclosure`]
//!   (the whole row is a button that opens a form or a sub-page) and [`row_frame`] for a row
//!   with its own content.
//! - Controls: [`segmented_fixed`], [`value_popup`], [`stepper`],
//!   [`button`], and the [`value`], [`mono_value`] and [`state_chip`] read-outs.
//!
//! A popup opened from a [`value_popup`] is a list panel drawn over Settings and placed
//! against the control (`Panel::anchor_to`, read by `popups::list_popup`).
use super::{
    panel::{Choice, Intent, Panel, PanelKind},
    theme::*,
    widgets::{Pill, glyph, pill},
    workspace::Workspace,
};
use rune::{Cursor, El, Icon, Key, KeyEvent, Shadow, Tx, col, el, row, text};
use rune_kit::IconButton;

/// The Settings dialog, clamped to the window by `settings_view::settings`.
pub const PANEL_WIDTH: f32 = 816.;
pub const PANEL_HEIGHT: f32 = 680.;
/// The section list beside the page.
pub const NAV_WIDTH: f32 = 204.;
/// A row's inset from its card's edges; also the inset of a card's dividers, and of the
/// headings and footnotes outside it.
pub const INSET: f32 = 12.;
/// A row with a label only, and one with a helper line under it.
pub const ROW: f32 = 40.;
pub const ROW_WITH_HELPER: f32 = 48.;
/// Buttons and popup buttons in a row's trailing slot. Steppers use 28 pt targets.
pub const CONTROL: f32 = 26.;
const SEGMENT_HEIGHT: f32 = 28.;

/// A page's sections, top to bottom.
pub fn page(sections: impl IntoIterator<Item = El>) -> El {
    col().w_full().gap(22.).children(sections)
}

/// A group of cards under a heading; `""` for a group that needs no name. Cards, a row of
/// actions and a [`footnote`] are all children.
pub fn section(title: &str, children: impl IntoIterator<Item = El>) -> El {
    section_with_action(title, None, children)
}

/// A section whose action applies to the whole group, above the per-row controls.
pub fn section_with_action(
    title: &str,
    action: Option<El>,
    children: impl IntoIterator<Item = El>,
) -> El {
    let mut body = col().w_full().gap(8.);
    if !title.is_empty() {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .px(INSET)
                .child(
                    text(title.to_owned())
                        .role("heading")
                        .font(medium(13.))
                        .color(rgb(ink()))
                        .grow(1.),
                )
                .children(action),
        );
    }
    let body = body.children(children);
    super::settings_nav::heading(title);
    body
}

/// Rows on one inset surface, with a hairline between each pair.
pub fn card(rows: impl IntoIterator<Item = El>) -> El {
    let mut card = col()
        .w_full()
        .radius(CARD_RADIUS)
        .continuous_corners()
        .fill(rgb(palette().card_inset))
        .border(1., border_subtle());
    for (index, row_el) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(
                row()
                    .w_full()
                    .px(INSET)
                    .child(el().role("separator").grow(1.).h(1.).fill(border_subtle())),
            );
        }
        card = card.child(row_el);
    }
    card
}

/// Small print under a card: what the group above does, in a sentence or two.
pub fn footnote(words: impl Into<String>) -> El {
    text(words.into())
        .font(ui(11.5))
        .color(rgb(muted_on_card_inset()))
        .wrap()
        .px(INSET)
}

/// Search Settings' field surface, with the same focus cue as the page controls.
pub fn search_box(key: &str, height: f32, input: El) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .h(height)
        .center_y()
        .radius(8.)
        .continuous_corners()
        .fill(tint(0.055))
        .focus_within_ring(1.5, 0., rgb(palette().focus_border))
        .child(input.w_full())
}

/// [`footnote`] for a path, a command or another value to copy.
pub fn mono_footnote(words: impl Into<String>) -> El {
    text(words.into())
        .font(mono(11.))
        .color(rgb(muted_on_card_inset()))
        .wrap()
        .selectable(true)
        .px(INSET)
}

/// A steady terminal sample inset inside a card. Wide samples clip at the well's edge;
/// the height follows the terminal font, without changing its metrics.
pub fn preview_well(key: &str, label: &str, ground: u32, height: f32, content: El) -> El {
    row().w_full().padding(6.).child(
        row()
            .key(key.to_owned())
            .role("img")
            .label(label.to_owned())
            .w_full()
            .h(height + 12.)
            .px(10.)
            .center_y()
            .radius(8.)
            .clip_rounded(8.)
            .fill(rgb(ground))
            .border(1., border_subtle())
            .child(content),
    )
}

/// The frame every card row shares: full width, the card's inset, content centred on the
/// row. `helper` says whether the row carries a second line.
pub fn row_frame(helper: bool) -> El {
    row()
        .w_full()
        .min_h(if helper { ROW_WITH_HELPER } else { ROW })
        .px(INSET)
        .py(6.)
        .gap(16.)
        .center_y()
}

/// A row's words: its label and, when the label alone doesn't say it, one helper sentence.
/// The words give way to the trailing slot: a label too long for what is left (a host's
/// name, an endpoint) is cut short with its whole text as a tooltip, and never runs under
/// the control.
pub fn words(label: &str, detail: &str) -> El {
    let mut words = col().grow(1.).shrink().min_w(0.).gap(1.).child(
        text(label.to_owned())
            .font(ui(13.))
            .color(rgb(ink()))
            .truncate()
            .help_when_truncated(label.to_owned()),
    );
    if !detail.is_empty() {
        words = words.child(
            text(detail.to_owned())
                .font(ui(11.5))
                .color(rgb(if super::settings_nav::will_mark(label) {
                    ink()
                } else {
                    muted_on_card_inset()
                }))
                .wrap(),
        );
    }
    words
}

/// A labelled setting: its words on the left and its control in the trailing slot, which
/// ends at the card's inset on every row.
pub fn setting(label: &str, detail: &str, control: El) -> El {
    // Resolve the words before the registry consumes this match. The mark paints behind them.
    let words = words(label, detail);
    super::settings_nav::row(label, detail, row_frame(!detail.is_empty()))
        .child(words)
        .child(control)
}

/// Let a wide control drop below the words when they would get less than
/// 160 pt. Both layouts keep the control on the card's trailing inset.
pub fn setting_wide(label: &str, detail: &str, control: El) -> El {
    let words = words(label, detail).w(160.).min_w(160.);
    let frame = row_frame(!detail.is_empty()).flex_wrap().gaps(4.5, 16.);
    super::settings_nav::row(label, detail, frame)
        .child(words)
        .child(row().grow(1.).justify_end().py(3.5).child(control))
}

/// A compact read-only fact. Only the label goes in the search index. Truncation
/// leaves the entire original value available for selection and in the tooltip.
pub fn fact_inline(label: &str, value: impl Into<String>, control: Option<El>) -> El {
    fact_inline_keyed(label, value, control, "fact-value")
}

pub fn fact_inline_keyed(
    label: &str,
    value: impl Into<String>,
    control: Option<El>,
    key: &'static str,
) -> El {
    let value = value.into();
    let ink_color = if super::settings_nav::will_mark(label) {
        ink()
    } else {
        muted_on_card_inset()
    };
    super::settings_nav::row(
        label,
        "",
        row().w_full().h(36.).px(INSET).gap(12.).center_y(),
    )
    .child(text(label.to_owned()).font(ui(13.)).color(rgb(ink())))
    .child(
        row().grow(1.).shrink().min_w(0.).justify_end().child(
            text(value.clone())
                .key(key)
                .font(mono(12.5))
                .color(rgb(ink_color))
                .selectable(true)
                .shrink()
                .min_w(0.)
                .truncate_middle()
                .help_when_truncated(value),
        ),
    )
    .children(control)
}

/// A read-only value in a row's trailing slot.
pub fn value(value: impl Into<String>) -> El {
    text(value.into())
        .font(ui(13.))
        .color(rgb(muted_on_card_inset()))
        .selectable(true)
}

/// [`value`] for a commit, a path, an id or a command.
pub fn mono_value(value: impl Into<String>) -> El {
    text(value.into())
        .font(mono(12.))
        .color(rgb(muted_on_card_inset()))
        .selectable(true)
}

/// How a [`state_chip`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    /// In place and as it should be: a check and plain words.
    Good,
    /// Not there, with nothing wrong: an outline and `MUTED` words.
    Off,
    /// Needs the user: `WARNING`, always with the word.
    Attention,
}

/// What something is now, in a word or two on a small rounded rectangle. A read-out and
/// never a button, which is why it isn't a capsule; `why` is its tooltip, for a word that
/// needs a sentence.
pub fn state_chip(key: &str, label: &str, tone: ChipTone, why: &str) -> El {
    let (ink_color, chip) = match tone {
        ChipTone::Good => (rgb(ink()), row().fill(tint(0.07))),
        ChipTone::Off => (rgb(muted_on_card_inset()), row().border(1., tint(0.1))),
        ChipTone::Attention => (
            rgb(warning_on_tint()),
            row()
                .fill(rgb(warning()).alpha(0.12))
                .border(1., rgb(warning()).alpha(0.35)),
        ),
    };
    let mut chip = chip
        .key(key.to_owned())
        .role("status")
        .label(label.to_owned())
        .h(20.)
        .px(7.)
        .gap(3.)
        .center()
        .radius(6.)
        .continuous_corners();
    if !why.is_empty() {
        chip = chip.help(why.to_owned());
    }
    if tone == ChipTone::Good {
        chip = chip.child(
            el().ml(-3.)
                .child(glyph(&CHECK, 13., rgb(palette().focus_border))),
        );
    }
    chip.child(text(label.to_owned()).font(medium(11.5)).color(ink_color))
}

/// Return presses a focused control as Space does: Settings has no default button to take it.
pub(super) fn on_return(e: El, action: impl Fn(&mut Workspace, &mut Tx) + 'static) -> El {
    e.on_key(move |s: &mut Workspace, event: &KeyEvent, tx: &mut Tx| {
        (event.key == Key::Enter).then(|| action(s, tx)).is_some()
    })
}

/// A button in a row's trailing slot, or in a row of actions under a card.
pub fn button(
    key: &str,
    label: &str,
    kind: Pill,
    action: impl Fn(&mut Workspace, &mut Tx) + Clone + 'static,
) -> El {
    on_return(pill(key, label, kind, CONTROL, action.clone()), action)
}

/// A button that can't be used now: drawn dimmed, out of the Tab order, with the reason as
/// its tooltip.
pub fn unavailable(key: &str, label: &str, why: &str) -> El {
    let e = pill(key, label, Pill::Neutral, CONTROL, |_, _| {})
        .opacity(0.35)
        .focusable(false)
        .disabled(true);
    if why.is_empty() {
        e.inert()
    } else {
        e.help(why.to_owned())
    }
}

/// A stepper: − value +, the value in a fixed slot so the buttons don't move as it changes.
pub fn stepper(
    key: &str,
    value: String,
    down: impl Fn(&mut Workspace, &mut Tx) + Clone + 'static,
    up: impl Fn(&mut Workspace, &mut Tx) + Clone + 'static,
) -> El {
    let palette = palette();
    let k = palette.kit();
    row()
        .gap(8.)
        .center_y()
        .child(on_return(
            IconButton::new(&MINUS)
                .label("Smaller")
                .on_press({
                    let down = down.clone();
                    move |s: &mut Workspace, tx: &mut Tx| down(s, tx)
                })
                .build(k)
                .size(28., 28.)
                .key(format!("{key}-smaller")),
            down,
        ))
        .child(
            row()
                .w(52.)
                .center()
                .child(text(value).font(medium(13.)).color(rgb(ink()))),
        )
        .child(on_return(
            IconButton::new(&PLUS)
                .label("Larger")
                .on_press({
                    let up = up.clone();
                    move |s: &mut Workspace, tx: &mut Tx| up(s, tx)
                })
                .build(k)
                .size(28., 28.)
                .key(format!("{key}-larger")),
            up,
        ))
}

/// One choice of a [`segmented_fixed`] control: a word, and a glyph before it when a picture says
/// it faster.
#[derive(Clone, Copy)]
pub struct Segment<'a> {
    label: &'a str,
    icon: Option<&'static Icon>,
    description: Option<&'a str>,
}

impl<'a> Segment<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            description: None,
        }
    }
    pub fn described(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }
    pub fn icon(mut self, icon: &'static Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// Size a group of aligned controls for its widest label, including the glyph and gap.
pub fn segment_width<'a>(segments: impl Iterator<Item = &'a Segment<'a>>) -> f32 {
    segments
        .map(|segment| {
            let glyph = if segment.icon.is_some() { 15. + 6. } else { 0. };
            rune::text::measure(segment.label, &[], medium(13.), None)
                .0
                .ceil()
                + glyph
                + 24.
        })
        .fold(84., f32::max)
        .min(112.)
}

/// A segmented control at a width of the caller's choosing, divided equally. It draws in the kit's
/// tokens, as its `SegmentedControl` does, and adds what that one lacks: a leading glyph.
/// Left and Right move between segments; Tab visits the selected one.
pub fn segmented_fixed(
    key: &str,
    width: f32,
    segments: &[Segment<'_>],
    selected: Option<usize>,
    pick: impl Fn(&mut Workspace, usize, &mut Tx) + Clone + 'static,
) -> El {
    let palette = palette();
    let k = palette.kit();
    let c = &k.c;
    let each = width / segments.len().max(1) as f32;
    let hairline = |color| Shadow {
        spread: 0.5,
        color,
        ..Default::default()
    };
    let mut root = row()
        .key(key.to_owned())
        .role("radiogroup")
        .focus_group()
        .w(width)
        .h(SEGMENT_HEIGHT)
        .center_y()
        .radius(k.radius.sm)
        .fill(c.layer_01)
        .box_shadow(hairline(c.border_base));
    if let Some(index) = selected {
        root = root.child(
            el().key("indicator")
                .absolute(each * index as f32, 0.)
                .size(each, SEGMENT_HEIGHT)
                .radius(k.radius.sm)
                .fill(c.bg_base)
                .box_shadow(hairline(c.border_strong))
                .motion(k.motion.control),
        );
    }
    for (index, segment) in segments.iter().enumerate() {
        let on = selected == Some(index);
        let ink = if on {
            c.text_base
        } else {
            rgb(muted_on_popover())
        };
        let mut label = text(segment.label.to_owned())
            .key("label")
            .font(if on { medium(13.) } else { ui(13.) })
            .color(ink)
            .truncate();
        let mut picture = segment.icon.map(|icon| glyph(icon, 15., ink));
        if !on {
            label = label.group_color(c.text_base);
            picture = picture.map(|p| p.group_color(c.text_base));
        }
        let pick = pick.clone();
        let mut cell = row()
            .key(format!("segment{index}"))
            .role("radio")
            .label(segment.description.unwrap_or(segment.label).to_owned())
            .focusable(true)
            .focus_selected(on)
            .focus_ring(2., 2., c.border_focus)
            .w(each)
            .h(SEGMENT_HEIGHT)
            .px(5.)
            .gap(6.)
            .center()
            .radius(k.radius.sm)
            .hover_group()
            .on_press(move |s: &mut Workspace, tx: &mut Tx| pick(s, index, tx))
            .children(picture)
            .child(label);
        if !on {
            cell = cell.cursor(Cursor::Pointer).hover(c.hover).press(c.pressed);
        }
        root = root.child(cell);
    }
    root
}

/// A popup button: the current value and a round badge with an up-and-down chevron. Pressing
/// it performs `open`, which must open a list panel; the list is drawn over Settings against
/// this control, and focus comes back here when it closes. `key` names the control and is
/// what the list is placed by.
pub fn value_popup(key: &str, value: &str, open: Intent) -> El {
    value_popup_with(key, value, open, None)
}

pub fn theme_popup(
    key: &str,
    theme: &rex_rune::chrome_theme::ResolvedTheme,
    slot: super::appearance::ChromeSlot,
) -> El {
    value_popup_with(
        key,
        &theme.name,
        Intent::ChooseChromeSlot(slot),
        Some(swatch(&theme.palette)),
    )
}

fn value_popup_with(key: &str, value: &str, open: Intent, sample: Option<El>) -> El {
    let control = key.to_owned();
    let press = move |s: &mut Workspace, tx: &mut Tx| s.open_anchored(&control, open.clone(), tx);
    popup_button(key, value, sample, press)
}

fn popup_button(
    key: &str,
    value: &str,
    leading: Option<El>,
    press: impl Fn(&mut Workspace, &mut Tx) + Clone + 'static,
) -> El {
    // Keep room for the setting's label at the layout floor, even with a long theme name.
    let value_width = if leading.is_some() { 150. } else { 240. };
    on_return(
        row()
            .key(key.to_owned())
            .role("combobox")
            .label(value.to_owned())
            .h(CONTROL)
            .pl(10.)
            .pr(3.)
            .gap(7.)
            .center_y()
            .radius(6.)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .hover(tint(0.07))
            .press(tint(0.11))
            .focusable(true)
            .focus_ring(2., 2., rgb(palette().focus_border))
            .on_press(press.clone())
            .children(leading)
            .child(
                text(value.to_owned())
                    .font(medium(13.))
                    .color(rgb(ink()))
                    .truncate()
                    .help_when_truncated(value.to_owned())
                    .max_w(value_width),
            )
            .child(
                el().size(20., 20.)
                    .radius(10.)
                    .fill(tint(0.09))
                    .center()
                    .child(glyph(&UPDOWN, 15., rgb(muted_on_card_inset()))),
            ),
        press,
    )
}

/// A setting chosen from a short list of named values: [`setting`] with a [`value_popup`]
/// that lists `options` with `current` checked. `apply` gets the chosen index once the popup
/// has closed; it is a plain function, so the popup's state stays `Clone` and `Debug`.
pub fn select_row(
    key: &str,
    label: &str,
    detail: &str,
    options: &[&str],
    current: usize,
    apply: fn(&mut Workspace, usize, &mut Tx),
) -> El {
    select_row_with_notes(key, label, detail, options, &[], current, apply)
}

pub fn select_row_with_notes(
    key: &str,
    label: &str,
    detail: &str,
    options: &[&str],
    notes: &'static [Option<&'static str>],
    current: usize,
    apply: fn(&mut Workspace, usize, &mut Tx),
) -> El {
    let (control, title) = (key.to_owned(), label.to_owned());
    let list: Vec<String> = options.iter().map(|o| (*o).to_owned()).collect();
    let press = move |s: &mut Workspace, _: &mut Tx| {
        s.open_choice(
            &control,
            &title,
            Choice {
                options: list.clone(),
                current: Some(current),
                notes,
                apply,
            },
        )
    };
    setting(
        label,
        detail,
        popup_button(
            key,
            options.get(current).copied().unwrap_or_default(),
            None,
            press,
        ),
    )
}

/// A row that is one button: its words, what it is set to now, and a chevron. For a setting
/// edited in a form or on a page of its own.
pub fn disclosure(
    s: &Workspace,
    key: &str,
    label: &str,
    detail: &str,
    current: &str,
    open: impl Fn(&mut Workspace, &mut Tx) + Clone + 'static,
) -> El {
    let words = words(label, detail);
    let mut e = super::settings_nav::row(label, detail, row_frame(!detail.is_empty()))
        .key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .cursor(Cursor::Pointer)
        .radius(CARD_RADIUS - 2.)
        .hover(tint(0.04))
        .press(tint(0.07))
        .focusable(true)
        .focus_ring(2., -2., rgb(palette().focus_border))
        // A search result can open a form by pointer without taking focus
        // from the query. The modal then restores the field on return.
        .preserve_focus_on_press(s.settings_nav.search.focused)
        .on_press(open.clone())
        .child(words);
    if !current.is_empty() {
        e = e.child(
            text(current.to_owned())
                .font(ui(13.))
                .color(rgb(muted_on_card_inset()))
                .truncate()
                .max_w(260.),
        );
    }
    on_return(
        e.child(
            el().ml(-8.)
                .mr(-4.)
                .child(glyph(&RIGHT, 16., rgb(muted_on_card_inset()))),
        ),
        open,
    )
}

impl Workspace {
    /// Perform `open` (an intent that opens a list panel) for the control keyed `control`,
    /// so the list is placed against it.
    pub fn open_anchored(&mut self, control: &str, open: Intent, tx: &mut Tx) {
        self.perform(open, tx);
        if let Some(panel) = self.panel.as_mut().filter(|p| p.is_list()) {
            panel.anchor_to = Some(control.to_owned());
        }
    }

    /// Open the list of a [`select_row`] against its control.
    pub fn open_choice(&mut self, control: &str, title: &str, choice: Choice) {
        let current = choice.current;
        self.open_panel(PanelKind::Choice(choice), title, &[]);
        let panel = self.panel.as_mut().expect("the choice just opened");
        panel.anchor_to = Some(control.to_owned());
        if let Some(current) = current {
            panel.selected = current;
        }
    }

    /// Take the chosen option of an open [`select_row`] list: close the list, back to the
    /// panel it was opened from, then apply.
    pub(super) fn choose(&mut self, index: usize, tx: &mut Tx) {
        let Some(PanelKind::Choice(choice)) = self.panel.as_ref().map(|p| p.kind.clone()) else {
            return;
        };
        match self.panel.as_mut().and_then(|p| p.back.take()) {
            Some(back) => self.panel = Some(*back),
            None => self.close_panel(tx),
        }
        if index < choice.options.len() {
            (choice.apply)(self, index, tx);
        }
    }
}

/// A second form can be reached through the SSH agent or Add host list.
/// Follow only the saved panel chain, never the last section the user visited.
pub fn has_settings_ancestor(panel: &Panel) -> bool {
    std::iter::successors(panel.back.as_deref(), |p| p.back.as_deref())
        .any(|p| matches!(p.kind, PanelKind::Settings))
}

/// The panel a list is drawn over, when it was opened from a control in Settings.
pub fn under(panel: &Panel) -> Option<&Panel> {
    panel.anchor_to.as_ref()?;
    panel
        .back
        .as_deref()
        .filter(|back| matches!(back.kind, PanelKind::Settings))
}
