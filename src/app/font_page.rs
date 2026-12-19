//! Settings → Terminal → Advanced font settings: the line height, the character spacing,
//! whether ordinary text slants, the weight of bold text, which of bold and italic are drawn,
//! and the ordered fallback fonts; and the Font weight row of the Terminal page. All of it
//! applies to every terminal as it changes, with a preview above the controls.
use super::{
    panel::Intent,
    settings_kit::{
        ChipTone, Segment, button, card, footnote, on_return, page, row_frame, section,
        segmented_fixed, select_row, setting, state_chip, stepper, words,
    },
    settings_nav::SubPage,
    term::{self, Metrics},
    terminal_page::{Inks, preview, typography_sample},
    theme::*,
    widgets::Pill,
    workspace::Workspace,
};
use rex_rune::settings::typography::{BoldItalic, SpacingUnit, Typography};
use rune::{El, Tx, row, text};
use rune_kit::{IconButton, Switch};

/// A number with its sign, as an adjustment reads: `+20`, `0`, `−3` (a real minus sign).
fn signed(value: i16) -> String {
    match value {
        0 => "0".to_owned(),
        v if v > 0 => format!("+{v}"),
        v => format!("\u{2212}{}", v.unsigned_abs()),
    }
}

/// What the Advanced font settings row says is set: the settings away from their defaults,
/// and how many fallback fonts there are. More than two would not fit the row, so they are
/// counted instead. Nothing when everything is as it comes.
pub fn summary(s: &Workspace) -> String {
    let font = &s.settings.terminal.font;
    let mut parts = Vec::new();
    if font.line_height() != 0 {
        parts.push(format!("Line height {}%", signed(font.line_height())));
    }
    if font.spacing() != 0 {
        parts.push(format!(
            "Spacing {}{}",
            signed(font.spacing()),
            font.spacing_unit.suffix()
        ));
    }
    if font.ligatures_effective() {
        parts.push("Ligatures".to_owned());
    }
    if font.italic() {
        parts.push("Italic".to_owned());
    }
    if let Some(bold) = font.bold_choice() {
        parts.push(format!("Bold weight {}", weight_name(bold)));
    }
    if font.bold_italic != BoldItalic::Both {
        parts.push(font.bold_italic.name().to_owned());
    }
    match s.settings.font_fallbacks.len() {
        0 => {}
        1 => parts.push("1 fallback".to_owned()),
        n => parts.push(format!("{n} fallbacks")),
    }
    if parts.len() > 2 {
        format!("{} changes", parts.len())
    } else {
        parts.join(" · ")
    }
}

/// What a weight is called: the usual name of each hundred, and the number of any other.
pub fn weight_name(weight: u16) -> String {
    match weight {
        100 => "Thin",
        200 => "ExtraLight",
        300 => "Light",
        400 => "Regular",
        500 => "Medium",
        600 => "SemiBold",
        700 => "Bold",
        800 => "ExtraBold",
        900 => "Black",
        other => return other.to_string(),
    }
    .to_owned()
}

/// The weights a weight list offers, lightest first: the ones the family terminals are
/// drawn in has, or every hundred when the platform doesn't say which those are, and the
/// saved weight even where the family lacks it, so the list always shows what is set.
fn weight_choices(available: &[u16], saved: Option<u16>) -> Vec<u16> {
    let mut weights = if available.is_empty() {
        super::fonts::EVERY_HUNDRED.to_vec()
    } else {
        available.to_vec()
    };
    weights.extend(saved);
    weights.sort_unstable();
    weights.dedup();
    weights
}

/// A weight as a list names it; one the family's catalog doesn't list says so. That is all
/// that is known of it: a variable font draws a weight between its listed hundreds exactly,
/// and a static family its nearest face.
fn weight_label(weight: u16, available: &[u16]) -> String {
    let name = weight_name(weight);
    if available.is_empty() || available.contains(&weight) {
        name
    } else {
        format!("{name} (not listed)")
    }
}

/// Font weight on the Terminal page: the weights of the family terminals are drawn in.
pub(super) fn weight_row(s: &Workspace) -> El {
    let (font, available) = (&s.settings.terminal.font, s.fonts.weights);
    let current = font.weight();
    let weights = weight_choices(available, Some(current));
    let labels: Vec<String> = weights
        .iter()
        .map(|weight| weight_label(*weight, available))
        .collect();
    let helper = if available.is_empty() {
        "This font's weights aren't listed, so the closest it can draw to the one chosen is used."
    } else if !available.contains(&current) {
        "This font doesn't list the chosen weight, so the closest it can draw is used."
    } else {
        "The weight ordinary text is drawn in."
    };
    select_row(
        "font-weight",
        "Font weight",
        helper,
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        weights.iter().position(|w| *w == current).unwrap_or(0),
        |s, i, _| {
            let font = &s.settings.terminal.font;
            let weights = weight_choices(s.fonts.weights, Some(font.weight()));
            if let Some(weight) = weights.get(i).copied() {
                s.edit_typography(|font| font.set_weight(weight));
            }
        },
    )
}

/// Bold weight: Automatic, or one of the family's weights for text a program marks bold.
fn bold_weight_row(s: &Workspace) -> El {
    let (font, available) = (&s.settings.terminal.font, s.fonts.weights);
    let chosen = font.bold_choice();
    let weights = weight_choices(available, chosen);
    let labels: Vec<String> = std::iter::once("Automatic".to_owned())
        .chain(
            weights
                .iter()
                .map(|weight| weight_label(*weight, available)),
        )
        .collect();
    let helper = match chosen {
        None => {
            let (ordinary, drawn) = (font.weight(), font.bold_weight_in(available));
            let name = weight_name(drawn);
            let exact = drawn == ordinary.saturating_add(300);
            if available.is_empty() && exact {
                format!("Automatic asks for {name}, 300 heavier than ordinary text.")
            } else if available.is_empty() {
                // At most 900, so less than 300 heavier from Bold up.
                format!("Automatic asks for {name}.")
            } else if drawn <= ordinary || !available.contains(&drawn) {
                "This font has no heavier weight for Automatic to draw.".to_owned()
            } else if exact {
                format!("Automatic draws {name}, 300 heavier than ordinary text.")
            } else {
                format!(
                    "Automatic draws {name}, this font's nearest to 300 heavier than ordinary text."
                )
            }
        }
        Some(weight) if !available.is_empty() && !available.contains(&weight) => {
            "This font doesn't list the chosen weight, so the closest it can draw is used."
                .to_owned()
        }
        Some(_) => "The weight of text a program marks bold.".to_owned(),
    };
    select_row(
        "bold-weight",
        "Bold weight",
        &helper,
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        chosen
            .and_then(|weight| weights.iter().position(|w| *w == weight))
            .map_or(0, |index| index + 1),
        |s, i, _| {
            let chosen = s.settings.terminal.font.bold_choice();
            let weights = weight_choices(s.fonts.weights, chosen);
            let weight = i
                .checked_sub(1)
                .and_then(|index| weights.get(index).copied());
            if i == 0 || weight.is_some() {
                s.edit_typography(|font| font.set_bold_weight(weight));
            }
        },
    )
}

fn metrics_card(s: &Workspace, inks: &Inks) -> El {
    let font = &s.settings.terminal.font;
    let unit = font.spacing_unit;
    let ligatures_available = font.ligatures_available();
    let ligatures_help = if ligatures_available {
        "Join character sequences in fonts that support them."
    } else {
        "Ligatures need character spacing set to 0."
    };
    card([
        preview(
            s,
            "advanced-font-preview",
            "Typography preview: regular, bold and italic text as terminals set it.",
            inks,
            &typography_sample(inks),
        ),
        setting(
            "Line height",
            "Added to the height of every row, from \u{2212}20% to +100%.",
            stepper(
                "line-height",
                format!("{}%", signed(font.line_height())),
                |s, _| s.edit_typography(|font| font.step_line_height(-1)),
                |s, _| s.edit_typography(|font| font.step_line_height(1)),
            ),
        ),
        setting(
            "Character spacing",
            match unit {
                SpacingUnit::Px => "Points, from −3 to +12.",
                SpacingUnit::Percent => "A share of the character's width, from −30% to +100%.",
            },
            row()
                .gap(8.)
                .center_y()
                .child(
                    segmented_fixed(
                        "char-spacing-unit",
                        76.,
                        &[
                            Segment::new("pt").described("Points"),
                            Segment::new("%").described("Percent"),
                        ],
                        Some(usize::from(unit == SpacingUnit::Percent)),
                        |s, i, _| {
                            s.edit_typography(|font| font.set_spacing_unit(SpacingUnit::ALL[i]))
                        },
                    )
                    .label("Spacing unit")
                    .help("Spacing unit in points or percent"),
                )
                .child(stepper(
                    "char-spacing",
                    format!("{}{}", signed(font.spacing()), unit.suffix()),
                    |s, _| s.edit_typography(|font| font.step_spacing(-1)),
                    |s, _| s.edit_typography(|font| font.step_spacing(1)),
                )),
        )
        .key("character-spacing"),
        setting(
            "Ligatures",
            ligatures_help,
            Switch::new(font.ligatures)
                .flat()
                .label("Ligatures")
                .hide_label()
                .disabled(!ligatures_available)
                .on_toggle(|s: &mut Workspace| {
                    s.edit_typography(|font| font.ligatures = !font.ligatures)
                })
                .build(palette().kit())
                .append_control_description(ligatures_help)
                .key("ligatures"),
        ),
        setting(
            "Italic",
            "Slant ordinary text.",
            Switch::new(font.italic())
                .flat()
                .label("Italic")
                .hide_label()
                .on_toggle(|s: &mut Workspace| {
                    s.edit_typography(|font| font.set_italic(!font.italic()))
                })
                .build(palette().kit())
                .append_control_description("Slant ordinary text.")
                .key("font-italic"),
        ),
        bold_weight_row(s),
        select_row(
            "bold-italic",
            "Render bold and italic",
            "A style that isn't drawn shows in the ordinary face.",
            &BoldItalic::ALL.map(BoldItalic::name),
            BoldItalic::ALL
                .iter()
                .position(|choice| *choice == font.bold_italic)
                .unwrap_or_default(),
            |s, i, _| {
                s.edit_typography(|font| {
                    font.bold_italic = BoldItalic::ALL[i.min(BoldItalic::ALL.len() - 1)]
                })
            },
        ),
    ])
}

/// One fallback font: its place in the order, its name, and Move up, Move down and Remove.
/// The buttons are keyed by the family, so the keyboard stays on a font as it moves.
fn fallback_row(s: &Workspace, index: usize, family: &str, count: usize) -> El {
    let palette = palette();
    let k = palette.kit();
    type Act = fn(&mut Workspace, &str, &mut Tx);
    let action = |icon, label: &str, key: String, disabled: bool, act: Act| {
        let (name, again) = (family.to_owned(), family.to_owned());
        let button = IconButton::new(icon)
            .label(format!("{label} {family}"))
            .disabled(disabled)
            .on_press(move |s: &mut Workspace, tx: &mut Tx| act(s, &name, tx))
            .build(k)
            .size(28., 28.)
            .key(key);
        if disabled {
            button
        } else {
            on_return(button, move |s, tx| act(s, &again, tx))
        }
    };
    let mut line = row_frame(false)
        .key(format!("fallback:{index}"))
        .child(
            text((index + 1).to_string())
                .font(mono(11.5))
                .color(rgb(muted_on_card_inset()))
                .w(14.),
        )
        .child(words(family, ""));
    if s.fonts.installed(family) == Some(false) {
        line = line.child(state_chip(
            &format!("fallback-missing:{index}"),
            "Not installed",
            ChipTone::Attention,
            &format!("{}, so it is skipped.", super::platform::fonts::NOT_FOUND),
        ));
    }
    line.child(
        row()
            .gap(2.)
            .center_y()
            .child(action(
                &STEP_UP,
                "Move up",
                format!("fallback-up:{family}"),
                index == 0,
                |s, family, tx| s.move_fallback(family, -1, tx),
            ))
            .child(action(
                &STEP_DOWN,
                "Move down",
                format!("fallback-down:{family}"),
                index + 1 == count,
                |s, family, tx| s.move_fallback(family, 1, tx),
            ))
            .child(action(
                &CLOSE,
                "Remove",
                format!("fallback-remove:{family}"),
                false,
                |s, family, tx| s.remove_fallback(family, tx),
            )),
    )
}

fn fallbacks(s: &Workspace) -> El {
    let list = &s.settings.font_fallbacks;
    // The heading names the list; its first row is the way to add to it.
    let rows = std::iter::once(setting(
        "Add a fallback font",
        "Used in order for characters the terminal font doesn't have.",
        button("fallback-add", "Add…", Pill::Neutral, |s, tx| {
            s.open_anchored("fallback-add", Intent::AddFallback, tx)
        }),
    ))
    .chain(
        list.iter()
            .enumerate()
            .map(|(index, family)| fallback_row(s, index, family, list.len())),
    );
    let mut notes = vec![
        footnote(
            "Every terminal follows a change to the list at once. After the list come the bundled IBM Plex Mono and Symbols Nerd Font, then the system's own fallbacks for other scripts and symbols.",
        )
        .key("fallback-note"),
    ];
    if let Some(launch) = &s.fonts.launch_fallbacks {
        notes.push(
            footnote(format!(
                "This launch was started with --font-fallback, so it uses {} in place of the list until the list changes.",
                launch.join(", ")
            ))
            .key("fallback-override"),
        );
    }
    section("Fallback fonts", std::iter::once(card(rows)).chain(notes))
}

/// The Advanced font settings page.
pub fn advanced(s: &Workspace) -> El {
    let inks = Inks::of(s);
    page([
        section(
            "Metrics",
            [
                metrics_card(s, &inks),
                footnote(
                    "Every terminal follows at once, and one this client sizes is told its new rows and columns. Box drawing and block characters fill their cells at any setting.",
                ),
            ],
        ),
        fallbacks(s),
    ])
}

impl Workspace {
    /// The cell and text style terminals are drawn with now: the font size, in
    /// points converted to logical pixels, and the typography settings.
    pub fn metrics(&self) -> Metrics {
        let mut metrics = term::metrics_in(
            self.settings.font_size * super::platform::fonts::PT_TO_PX,
            &self.settings.terminal.font,
            self.fonts.weights,
        );
        metrics.ligatures = metrics.ligatures
            && super::fonts::primary_covers_ascii(self.fonts.drawn(), metrics.style);
        metrics
    }

    /// The cell changed (the font size, the line height or the character spacing): every
    /// terminal this client sizes is told the rows and columns it now has.
    pub fn resize_terminals(&mut self) {
        let cell = self.metrics().cell;
        let keys: Vec<_> = self.terminals.keys().cloned().collect();
        for key in &keys {
            let visible_focused = self.pane_visible_in_focused_window(key);
            if let Some(term) = self.terminals.get_mut(key) {
                term.last_size = None;
                term.resize_if_owner(cell, visible_focused);
            }
        }
        // Find also uses cell boundaries; unowned panes receive no resize reply to wake it.
        for key in keys {
            self.place_find(&key);
        }
    }

    /// Change the typography settings: saved, and every terminal follows at once.
    pub fn edit_typography(&mut self, edit: impl FnOnce(&mut Typography)) {
        let before = self.settings.terminal.font.clone();
        let cell = self.metrics().cell;
        edit(&mut self.settings.terminal.font);
        if self.settings.terminal.font != before {
            if self.metrics().cell != cell {
                self.resize_terminals();
            }
            self.save();
        }
    }

    /// Show the Advanced font settings page, reading the installed families, so a fallback
    /// that isn't installed says so once they are read.
    pub fn open_advanced_fonts(&mut self, tx: &mut Tx) {
        self.font_catalog();
        self.open_sub_page(SubPage::AdvancedFont, tx);
    }

    fn fallback_at(&self, family: &str) -> Option<usize> {
        self.settings
            .font_fallbacks
            .iter()
            .position(|f| f.eq_ignore_ascii_case(family))
    }

    /// Take `family` out of the fallback fonts. The keyboard goes to the family that takes
    /// its place, to the one before it at the end of the list, or to Add… when none is left.
    pub fn remove_fallback(&mut self, family: &str, tx: &mut Tx) {
        let Some(index) = self.fallback_at(family) else {
            return;
        };
        let list = &mut self.settings.font_fallbacks;
        list.remove(index);
        let next = match list.get(index).or(list.last()) {
            Some(family) => format!("fallback-remove:{family}"),
            None => "fallback-add".to_owned(),
        };
        tx.focus(next, tx.focus_visible());
        self.fonts.launch_fallbacks = None;
        self.apply_fonts(tx);
        self.save();
    }

    /// Move `family` one place earlier (`-1`) or later (`1`) among the fallback fonts. At
    /// an end of the list the button that brought it there can't be pressed again, so the
    /// keyboard goes to the one that moves it back.
    pub fn move_fallback(&mut self, family: &str, direction: isize, tx: &mut Tx) {
        let Some(index) = self.fallback_at(family) else {
            return;
        };
        let list = &mut self.settings.font_fallbacks;
        let to = index as isize + direction.signum();
        if to < 0 || to as usize >= list.len() {
            return;
        }
        let to = to as usize;
        list.swap(index, to);
        if to == 0 {
            tx.focus(format!("fallback-down:{family}"), tx.focus_visible());
        } else if to + 1 == list.len() {
            tx.focus(format!("fallback-up:{family}"), tx.focus_visible());
        }
        self.fonts.launch_fallbacks = None;
        self.apply_fonts(tx);
        self.save();
    }
}
