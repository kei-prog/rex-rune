//! The font picker of Settings → Terminal: the installed families, searched as you
//! type, as Monospaced or All fonts. It chooses the terminal font, where the current family
//! is checked, and adds fallback fonts, where the families already used are.
//!
//! The picker is a list panel (`PanelKind::Fonts`) so the list keys, Enter and Escape work as
//! in every other list, but it draws itself: a machine can have thousands of families, so its
//! rows are built for the part of the list on screen only (`El::virtual_rows`).
use super::{
    fonts::{self, Family},
    input::list_key,
    keycaps::keycap,
    matching,
    panel::{Entry, Intent, PanelKind},
    popups, settings_kit, settings_view,
    theme::*,
    widgets::{Row, list_row},
    workspace::Workspace,
};
use rex_rune::{
    connection::Options,
    settings::{Settings, normalize_font_preferences},
};
use rune::{Cursor, El, GrowthSpec, Key, KeyEvent, ScrollSpec, Shadow, Tx, col, el, row, text};
use rune_kit::TextInput;

/// What a font chosen in the picker is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontPurpose {
    /// The terminal font (`Settings::font_family`).
    Terminal,
    /// One more of the fallback fonts (`Settings::font_fallbacks`).
    Fallback,
}

/// An open font picker: what it chooses, and whether it lists monospaced families only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontPick {
    pub purpose: FontPurpose,
    pub mono: bool,
}

/// What the font settings keep beside the saved preferences.
pub struct FontState {
    /// The terminal family terminals are asked to draw in: `--font` for this launch, else
    /// the saved family, until a family is chosen in Settings, which it then is.
    pub requested: String,
    /// `requested` as this machine names it, or None when it isn't installed.
    pub terminal: Option<&'static str>,
    /// The platform's monospaced family the grid uses instead when that is None
    /// (`fonts::Fonts::stand_in`); None as well leaves bundled IBM Plex Mono.
    pub stand_in: Option<&'static str>,
    /// The weights of the family the grid is drawn in, lightest first; empty when the
    /// platform does not say.
    pub weights: &'static [u16],
    /// Finds the families of a stack on this machine: [`fonts::load`], and in tests the
    /// bundled faces and the test catalog.
    pub load: fn(&str, &[String]) -> fonts::Fonts,
    /// The families a picker lists: read on the `rex-fonts` thread; None until then.
    pub catalog: Option<Vec<Family>>,
    /// The catalog's families the open picker lists, in order: those of its scope that
    /// match its search.
    shown: Vec<usize>,
    /// Last laid-out height of this picker's virtual list.
    list_height: f32,
    /// The fallback fonts `--font-fallback` gave this launch, which it uses in place of the
    /// saved list until that list is changed in Settings.
    pub launch_fallbacks: Option<Vec<String>>,
}
impl FontState {
    pub fn new(options: &Options, settings: &Settings) -> Self {
        Self {
            requested: options.fonts(settings).0.to_owned(),
            terminal: None,
            stand_in: None,
            weights: fonts::PLEX_WEIGHTS,
            #[cfg(not(test))]
            load: fonts::load,
            #[cfg(test)]
            load: test_load,
            catalog: None,
            shown: Vec::new(),
            list_height: 0.,
            launch_fallbacks: (!options.font_fallback.is_empty())
                .then(|| options.font_fallback.clone()),
        }
    }

    /// Terminals are drawn in `fonts` from now on: what Settings names and which weights it
    /// lists follow the stack the grid uses.
    pub fn drawn_in(&mut self, fonts: &fonts::Fonts) {
        self.terminal = fonts.terminal;
        self.stand_in = fonts.stand_in;
        self.weights = fonts.weights;
    }

    /// The family the grid is drawn in; None is bundled IBM Plex Mono.
    pub fn drawn(&self) -> Option<&'static str> {
        self.terminal.or(self.stand_in)
    }

    /// Whether `family` is installed (or bundled), once the catalog has been read.
    pub fn installed(&self, family: &str) -> Option<bool> {
        let lower = family.to_lowercase();
        if ["monospace", "sans-serif", "serif"].contains(&lower.as_str()) {
            return None;
        }
        self.catalog
            .as_ref()
            .map(|catalog| catalog.iter().any(|f| f.lower == lower))
    }
}

/// The families the headless tests list in place of this machine's, as the platform lists
/// faces (family, fixed-pitch) for `fonts::catalog`.
#[cfg(test)]
pub const TEST_FAMILIES: &[(&str, bool)] = &[
    ("Noto Sans", false),
    ("Hack Nerd Font Mono", true),
    ("Noto Color Emoji", false),
    ("JetBrainsMono Nerd Font", true),
    ("Noto Sans CJK JP", false),
    ("DejaVu Sans Mono", true),
    ("Symbols Nerd Font", false),
    ("Hack Nerd Font Mono", true),
];

/// The weights the headless tests give the families of [`TEST_FAMILIES`]: one with Regular
/// and Bold only, one with a single face, one with static faces between the hundreds, and
/// a variable font's hundreds. A family not named here has Regular and Bold.
#[cfg(test)]
pub const TEST_WEIGHTS: &[(&str, &[u16])] = &[
    ("JetBrainsMono Nerd Font", &[400, 700]),
    ("DejaVu Sans Mono", &[400]),
    ("Hack Nerd Font Mono", &[200, 300, 350, 400, 600, 700]),
    ("Noto Sans", fonts::EVERY_HUNDRED),
];

/// [`fonts::load`] for the headless tests: the bundled families are themselves, and a
/// family of [`TEST_FAMILIES`] is installed by name but drawn in bundled IBM Plex Mono, so
/// a test measures the same cells on every machine.
#[cfg(test)]
pub fn test_load(terminal_family: &str, fallbacks: &[String]) -> fonts::Fonts {
    fonts::load_with(terminal_family, fallbacks, |family| {
        fonts::found_bundled(family).or_else(|| {
            let (name, _) = TEST_FAMILIES
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(family))?;
            Some(fonts::Found {
                name,
                stack: rune_theme_opencode::FAMILIES.1,
                weights: TEST_WEIGHTS
                    .iter()
                    .find(|(listed, _)| listed == name)
                    .map_or(&[400, 700], |(_, weights)| weights),
            })
        })
    })
}

/// The picker's width, and the height of one of its rows with the gap under it.
const WIDTH: f32 = 320.;
const ROW: f32 = 29.;
/// At most this many rows show at once; the rest scroll.
const ROWS: f32 = 10.;
const FIELD: f32 = 34.;
const SCOPE: f32 = 26.;
const SAMPLE: f32 = 52.;

impl Workspace {
    /// Start loading the families off-thread at launch, or return them once ready.
    /// An open picker lists them when they arrive.
    pub fn font_catalog(&mut self) -> Option<&[Family]> {
        if self.fonts.catalog.is_none() {
            #[cfg(not(test))]
            {
                let handle = self.handle.clone();
                let ready = move || handle.update(|s, _| s.font_catalog_read());
                self.fonts.catalog = fonts::installed(ready).map(<[Family]>::to_vec);
            }
            // Tests list the same families on every machine, at once.
            #[cfg(test)]
            {
                self.fonts.catalog = Some(fonts::catalog(TEST_FAMILIES.iter().copied()));
            }
        }
        self.fonts.catalog.as_deref()
    }

    /// The installed families have been read: list them in the open picker. A terminal
    /// picker opened before they arrived could not know the saved family is proportional, so
    /// it moves to All fonts now if it is.
    pub(super) fn font_catalog_read(&mut self) {
        if self.font_catalog().is_none() {
            return;
        }
        let Some(pick) = self.font_pick() else { return };
        if pick.purpose == FontPurpose::Terminal && pick.mono && self.saved_is_proportional() {
            self.set_font_scope(false);
        } else {
            self.list_fonts();
        }
    }

    /// Whether the saved terminal family is installed and isn't monospaced, once the
    /// installed families are known.
    fn saved_is_proportional(&mut self) -> bool {
        let saved = self.settings.font_family.to_lowercase();
        self.font_catalog()
            .unwrap_or_default()
            .iter()
            .any(|f| f.lower == saved && !f.mono)
    }

    fn font_pick(&self) -> Option<FontPick> {
        match self.panel.as_ref()?.kind {
            PanelKind::Fonts(pick) => Some(pick),
            _ => None,
        }
    }

    /// Whether the picker marks `family`: the terminal font, or a fallback already added.
    fn font_marked(&self, purpose: FontPurpose, family: &str) -> bool {
        match purpose {
            FontPurpose::Terminal => self.settings.font_family.eq_ignore_ascii_case(family),
            FontPurpose::Fallback => self
                .settings
                .font_fallbacks
                .iter()
                .any(|f| f.eq_ignore_ascii_case(family)),
        }
    }

    /// Open the picker for `purpose`. The terminal font's opens on Monospaced, unless the
    /// saved family is installed and isn't one, so the font in use is always in the list it
    /// opens on; a fallback's opens on All fonts, since fallbacks are mostly symbol, emoji
    /// and other scripts' fonts.
    pub(super) fn open_fonts(&mut self, purpose: FontPurpose) {
        let proportional = self.saved_is_proportional();
        let pick = FontPick {
            purpose,
            mono: purpose == FontPurpose::Terminal && !proportional,
        };
        let title = match purpose {
            FontPurpose::Terminal => "Terminal font",
            FontPurpose::Fallback => "Add fallback font",
        };
        self.fonts.list_height = 0.;
        self.open_panel(PanelKind::Fonts(pick), title, &[("", "Search fonts", "")]);
        self.list_fonts();
    }

    /// Work out what the open picker lists, and put its selection on the marked family, or
    /// on the first one it can choose.
    fn list_fonts(&mut self) {
        let Some(pick) = self.font_pick() else { return };
        let query = self.query();
        let catalog = self.fonts.catalog.as_deref().unwrap_or_default();
        // Alphabetical; while something is typed, the names that start with it, still
        // alphabetical, then the best of the rest first.
        let mut shown: Vec<(usize, matching::Key)> = catalog
            .iter()
            .enumerate()
            .filter(|(_, f)| !pick.mono || f.mono)
            .filter_map(|(index, f)| Some((index, matching::find(&query, &f.name)?.0)))
            .collect();
        shown.sort_by_key(|(_, key)| *key);
        self.fonts.shown = shown.into_iter().map(|(index, _)| index).collect();
        let entries = self.font_entries(pick);
        let selected = entries
            .iter()
            .position(|e| e.current)
            .filter(|_| pick.purpose == FontPurpose::Terminal)
            .or_else(|| entries.iter().position(|e| e.enabled))
            .unwrap_or(0);
        if let Some(panel) = &mut self.panel {
            panel.selected = selected;
            panel.error = None;
            panel.reveal = true;
        }
    }

    /// The picker's rows, as every list panel has them. A fallback's picker can't choose
    /// the terminal font or a family that is a fallback already, and says why.
    pub(super) fn font_entries(&self, pick: FontPick) -> Vec<Entry> {
        let catalog = self.fonts.catalog.as_deref().unwrap_or_default();
        self.fonts
            .shown
            .iter()
            .filter_map(|index| catalog.get(*index))
            .map(|family| {
                let mut entry = Entry::new(
                    family.name.clone(),
                    "",
                    "",
                    Intent::Font(family.name.clone()),
                );
                entry.current = self.font_marked(pick.purpose, &family.name);
                if pick.purpose == FontPurpose::Fallback {
                    if entry.current {
                        entry.detail = "Added".into();
                        entry.enabled = false;
                    } else if self.settings.font_family.eq_ignore_ascii_case(&family.name) {
                        entry.detail = "Terminal font".into();
                        entry.enabled = false;
                    }
                }
                entry
            })
            .collect()
    }

    /// List monospaced families only, or every family.
    pub fn set_font_scope(&mut self, mono: bool) {
        if let Some(panel) = &mut self.panel
            && let PanelKind::Fonts(pick) = &mut panel.kind
            && pick.mono != mono
        {
            pick.mono = mono;
            self.list_fonts();
        }
    }

    /// The picker's search changed.
    pub fn font_query_changed(&mut self) {
        self.list_fonts();
    }

    /// The fallback fonts terminals use: `--font-fallback`'s for this launch, else the saved
    /// list.
    pub fn fallbacks_in_use(&self) -> &[String] {
        self.fonts
            .launch_fallbacks
            .as_deref()
            .unwrap_or(&self.settings.font_fallbacks)
    }

    /// Draw every terminal, and the code-like values of the chrome, in the terminal family
    /// and fallbacks in use now, as a launch with them would: the stack is found again on
    /// this machine and put behind Rune's mono slot. The cell can change with the family,
    /// so every terminal this client sizes is told its rows and columns; one it doesn't
    /// size is only redrawn.
    pub(super) fn apply_fonts(&mut self, tx: &mut Tx) {
        let cell = self.metrics().cell;
        let found = (self.fonts.load)(&self.fonts.requested, self.fallbacks_in_use());
        self.fonts.drawn_in(&found);
        tx.set_font_families(found.families.0, found.families.1);
        // The slot changes when this handler returns. Measure the new cell in the new
        // families now, so the size a terminal is told is the one its next frame has.
        let _families = rune::text::with_families(found.families.0, found.families.1);
        if self.metrics().cell != cell {
            self.resize_terminals();
        }
    }

    /// Take `family` from the open picker: the terminal font from now on, or one more
    /// fallback. Either is saved and drawn at once; the picker closes, back to the
    /// Settings page it was opened from.
    pub(super) fn pick_font(&mut self, family: String, tx: &mut Tx) {
        let Some(pick) = self.font_pick() else { return };
        let mut fallbacks = self.settings.font_fallbacks.clone();
        let primary = match pick.purpose {
            FontPurpose::Terminal => family.clone(),
            FontPurpose::Fallback => {
                fallbacks.push(family.clone());
                self.settings.font_family.clone()
            }
        };
        // The same rules as a settings file: one family per name, a fallback once, and
        // never the terminal font again.
        let (primary, fallbacks) = match normalize_font_preferences(&primary, &fallbacks) {
            Ok(fonts) => fonts,
            Err(error) => {
                self.notify(format!("{error:#}"));
                return;
            }
        };
        // A choice made here is the one to draw: it ends this launch's `--font` or
        // `--font-fallback`, which stood in for what was saved.
        match pick.purpose {
            FontPurpose::Terminal => self.fonts.requested.clone_from(&primary),
            FontPurpose::Fallback => self.fonts.launch_fallbacks = None,
        }
        self.settings.font_family = primary;
        self.settings.font_fallbacks = fallbacks;
        self.apply_fonts(tx);
        self.save();
        match self.settings_back() {
            Some(back) => self.panel = Some(back),
            None => self.close_panel(tx),
        }
    }
}

/// Keys the picker's search field takes: Tab switches between Monospaced and All fonts,
/// Page Up and Page Down move a screenful, and the rest are a list's.
fn picker_key(s: &mut Workspace, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Tab => {
            if let Some(pick) = s.font_pick() {
                s.set_font_scope(!pick.mono);
            }
            true
        }
        Key::PageUp | Key::PageDown => {
            let step = if ev.key == Key::PageUp { -10 } else { 10 };
            let last = s.fonts.shown.len().saturating_sub(1) as isize;
            if let Some(panel) = &mut s.panel {
                panel.selected = (panel.selected as isize + step).clamp(0, last) as usize;
                panel.reveal = true;
            }
            tx.instant();
            true
        }
        _ => list_key(s, ev, tx),
    }
}

/// Monospaced | All fonts. Not a Tab stop: the search field keeps the keyboard, and Tab
/// switches between the two.
fn scope_switch(mono: bool, width: f32) -> El {
    let palette = palette();
    let k = palette.kit();
    let c = &k.c;
    let each = width / 2.;
    let hairline = |color| Shadow {
        spread: 0.5,
        color,
        ..Default::default()
    };
    let mut switch = row()
        .key("font-scope")
        .role("radiogroup")
        .label("Fonts listed")
        .help("Tab switches between Monospaced and All fonts")
        .w(width)
        .h(SCOPE)
        .mb(4.)
        .radius(k.radius.sm)
        .fill(c.layer_01)
        .box_shadow(hairline(c.border_base))
        .child(
            el().key("indicator")
                .absolute(if mono { 0. } else { each }, 0.)
                .size(each, SCOPE)
                .radius(k.radius.sm)
                .fill(c.bg_base)
                .box_shadow(hairline(c.border_strong))
                .motion(k.motion.control),
        );
    for (label, key, scope) in [
        ("Monospaced", "font-scope:mono", true),
        ("All fonts", "font-scope:all", false),
    ] {
        let on = scope == mono;
        let mut segment = row()
            .key(key)
            .role("radio")
            .label(label)
            .checked(on)
            .w(each)
            .h(SCOPE)
            .center()
            .radius(k.radius.sm)
            .tab_index(-1)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut Workspace| s.set_font_scope(scope))
            .child(
                text(label)
                    .font(if on { medium(12.5) } else { ui(12.5) })
                    .color(if on { c.text_base } else { c.text_muted }),
            );
        if !on {
            segment = segment
                .cursor(Cursor::Pointer)
                .hover(c.hover)
                .press(c.pressed);
        }
        switch = switch.child(segment);
    }
    switch
}

/// Row `index` of the open picker. Built only while it is on screen or near it.
fn font_row(s: &Workspace, index: usize) -> El {
    let (Some(panel), Some(pick)) = (s.panel.as_ref(), s.font_pick()) else {
        return el();
    };
    let catalog = s.fonts.catalog.as_deref().unwrap_or_default();
    let Some(family) = s.fonts.shown.get(index).and_then(|i| catalog.get(*i)) else {
        return el();
    };
    let marked = s.font_marked(pick.purpose, &family.name);
    let primary = s.settings.font_family.eq_ignore_ascii_case(&family.name);
    let (detail, enabled) = match pick.purpose {
        FontPurpose::Terminal => ("", true),
        FontPurpose::Fallback if marked => ("Added", false),
        FontPurpose::Fallback if primary => ("Terminal font", false),
        FontPurpose::Fallback => ("", true),
    };
    let name = family.name.clone();
    // Worked out for the rows on screen only, as the list is drawn.
    let highlights = matching::find(&s.query(), &family.name)
        .map(|(_, lit)| lit)
        .unwrap_or_default();
    // The gap between rows is the row's own, so every row is the height the list counts on.
    el().w_full().h(ROW).child(list_row(
        Row {
            key: format!("font:{index}"),
            surface: "fonts",
            search_focused: panel.inputs.first().is_some_and(|input| input.focused),
            activity: None,
            program: None,
            leading: None,
            icon: None,
            subtitle: None,
            label: &family.name,
            highlights: &highlights,
            detail,
            detail_max_w: None,
            tone: None,
            keys: &[],
            height: ROW - 1.,
            check: Some(marked),
            chevron: None,
            enabled,
            danger: false,
            selected: index == panel.selected && enabled,
            actions: None,
            columns: None,
            hover_select: None,
            actions_width: 0.,
        },
        index,
        move |s: &mut Workspace, tx: &mut Tx| s.perform(Intent::Font(name.clone()), tx),
    ))
}

/// The picker, against the control it was opened from and over the Settings page, which
/// stays where it was and takes no input until the picker closes.
pub fn popup(s: &Workspace, viewport: [f32; 2]) -> El {
    let palette = palette();
    let k = palette.kit();
    let panel = s.panel.as_ref().expect("font picker");
    let PanelKind::Fonts(pick) = panel.kind else {
        return popups::overlay();
    };
    let [vw, vh] = viewport;
    let width = WIDTH.min(vw - 16.);
    let inner = width - 10.;
    // Where the window shows the control now, however far its page has scrolled.
    let control = panel
        .anchor_to
        .as_deref()
        .and_then(rune::memo::window_layout);
    // Outer padding (10), the three inter-child gaps and both bottom margins.
    let head = FIELD + 3. + SCOPE + 4. + 13. + SAMPLE;
    // Over Settings the picker stays under the dialog's header, so the page's title and
    // Close are never behind it.
    let ceiling = settings_kit::under(panel)
        .and_then(|_| rune::memo::window_layout("settings-header"))
        .map_or(8., |[_, y, _, h]| y + h);
    // A programmatic open or window resize can leave the button beyond
    // the page clip. Measure and place against the same onscreen anchor.
    let control =
        control.map(|[x, y, w, h]| [x, y.clamp(ceiling, (vh - 8. - h).max(ceiling)), w, h]);
    let room = control.map(|[_, y, _, h]| {
        (
            vh - (y + h + popups::CONTROL_GAP) - 8.,
            y - popups::CONTROL_GAP - ceiling,
        )
    });
    let count = s.fonts.shown.len();
    let content = count as f32 * ROW;
    // Under its control wherever the whole list or six rows of it fit there, as every other
    // list opens; over it only where that side has more room. If neither side has
    // four whole rows, overlap the inert button rather than slicing the selection.
    let wanted = content.clamp(48., ROWS * ROW).min(6. * ROW);
    let over = room.is_some_and(|(below, above)| below - head < wanted && above > below);
    let available = match room {
        Some((_, above)) if over => above - head,
        Some((below, _)) => below - head,
        None => vh - 76. - head - 16.,
    };
    let capacity = (vh - 8. - ceiling - head).clamp(ROW, ROWS * ROW);
    let rows = (available.clamp(capacity.min(4. * ROW), capacity) / ROW).floor();
    let list_max = rows * ROW;
    let view_h = content.min(list_max);
    let overflow = content > list_max + 1.;

    let frame = col()
        .key("menu-surface")
        .role("menu")
        .label(panel.title.clone())
        .w(width);
    let mut surface = col()
        .key("menu-content")
        .child(
            row()
                .w_full()
                .h(FIELD)
                .mb(3.)
                .px(2.)
                .center_y()
                .radius(8.)
                .continuous_corners()
                .fill(tint(0.045))
                .border(
                    if panel.inputs[0].focused { 1.5 } else { 1. },
                    if panel.inputs[0].focused {
                        rgb(palette.focus_border)
                    } else {
                        border_strong()
                    },
                )
                .child(
                    TextInput::new(&panel.inputs[0])
                        .placeholder("Search fonts")
                        .active_descendant(Some(format!("entry:{}", panel.selected)))
                        .leading_icon(&SEARCH)
                        .leading_icon_size(14.)
                        .text_style(ui(13.))
                        .height(FIELD - 2.)
                        .plain()
                        .trailing(keycap("Esc", false))
                        .on_edit(|s: &mut Workspace| s.edit_input(0))
                        .on_change(|s: &mut Workspace, _: &mut Tx| s.font_query_changed())
                        .on_key(picker_key)
                        .width(None)
                        .build(k)
                        .key("popup-search")
                        .w_full(),
                ),
        )
        .child(scope_switch(pick.mono, inner));

    if count == 0 {
        let none = match (pick.mono, s.query().is_empty()) {
            _ if s.fonts.catalog.is_none() => "Reading installed fonts…",
            (true, false) => "No monospaced fonts match. Tab lists all fonts.",
            (true, true) => "No monospaced fonts are installed. Tab lists all fonts.",
            (false, _) => "No fonts match.",
        };
        surface = surface.child(
            col().w_full().px(12.).py(14.).child(
                text(none)
                    .key("font-none")
                    .font(ui(13.))
                    .color(rgb(muted_on_popover()))
                    .wrap(),
            ),
        );
    } else {
        let mut scroller = col()
            .key("results-scroll")
            .on_layout_tx(|s: &mut Workspace, [_, _, _, h], tx| {
                // Shrinking by one point can hide a whole row. Leave manual scrolling alone.
                if let Some(panel) = &s.panel
                    && matches!(panel.kind, PanelKind::Fonts(_))
                    && h < std::mem::replace(&mut s.fonts.list_height, h)
                {
                    tx.scroll_into_view(panel.entry_key(panel.selected, None));
                }
            })
            .w_full()
            .h(view_h)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(10.)
            .child(
                col()
                    .key("results")
                    .w_full()
                    .pr(4.)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        count,
                        ROW,
                        |_: &Workspace, index| format!("entry:{index}").into(),
                        font_row,
                    ),
            );
        let mut results = el().w_full();
        if overflow {
            scroller =
                scroller.on_scroll_offset(s.switcher_fx.watch(inner, view_h, |_, _| String::new()));
            results = results.child(scroller).child(s.switcher_fx.thumb_el());
        } else {
            results = results.child(scroller);
        }
        surface = surface.child(results);
    }

    let mut footer = col()
        .key("font-sample")
        .w_full()
        .h(SAMPLE)
        .px(12.)
        .py(5.)
        .fill(tint(0.03))
        .clip_rounded(0.)
        .child(
            el().key("font-sample-rule")
                .pin(Some(0.), Some(0.), Some(0.), None)
                .h(1.)
                .fill(border_subtle()),
        );
    if let Some(family) = s
        .fonts
        .shown
        .get(panel.selected)
        .and_then(|index| s.fonts.catalog.as_ref()?.get(*index))
    {
        // Only the highlighted family is shaped, not every installed file or list row.
        // Rune resolves Named families lazily through the platform font collection.
        footer = footer
            .child(
                text("Requested face · unavailable glyphs may fall back")
                    .font(ui(10.5))
                    .color(rgb(muted_on_card_inset()))
                    .truncate(),
            )
            .child(
                text(format!("{}  Aa 0O 1il", family.name))
                    .key("font-family-sample")
                    .font(rune::TextStyle::new(16., 400.).family(fonts::named(&family.name)))
                    .color(rgb(ink()))
                    .nowrap(),
            );
    }
    let mut surface = popups::popup_frame(frame, surface.child(footer));

    let mut layer = match settings_kit::under(panel) {
        Some(_) => settings_view::settings_under(s, viewport),
        None => popups::overlay(),
    }
    .child(popups::dismiss_layer());
    // The page under the picker is inert, so its control lost focus when the picker opened.
    // The picker holds the keyboard as a modal, and this empty marker, removed with it,
    // hands focus back to the control.
    if let Some(key) = panel.anchor_to.as_ref().filter(|_| control.is_some()) {
        surface = surface.modal(true, |s: &mut Workspace| s.cancel_panel_quiet());
        layer = layer.child(
            el().key("list-focus-return")
                .absolute(0., 0.)
                .size(0., 0.)
                .focus_return(key.clone()),
        );
    }
    let estimated = head + if count == 0 { 62. } else { view_h };
    let Some([cx, cy, cw, ch]) = control else {
        let x = ((vw - width) / 2.).max(8.);
        return layer
            .child(surface.absolute(x, 76_f32.clamp(ceiling, (vh - estimated - 8.).max(ceiling))));
    };
    // Its trailing edge on the control's; pinned by the edge that touches the control, so
    // the gap holds whatever the list's height turns out to be.
    let x = (cx + cw - width).clamp(8., (vw - width - 8.).max(8.));
    layer.child(if over {
        let bottom = (vh - cy + popups::CONTROL_GAP).clamp(8., (vh - ceiling - estimated).max(8.));
        surface.pin(Some(x), None, None, Some(bottom))
    } else {
        surface.absolute(
            x,
            (cy + ch + popups::CONTROL_GAP).clamp(ceiling, (vh - estimated - 8.).max(ceiling)),
        )
    })
}
