//! How terminals set their text: the weight and slant ordinary text is drawn in, the weight
//! of text a program marks bold, the row height, the space between characters and whether
//! bold and italic are drawn. All of it is local and applies at once, as do the family and
//! its fallbacks (`Settings::font_family` and `Settings::font_fallbacks`).
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The face of the terminal family that ordinary text is drawn in, as every version has
/// saved it: whether it slants, and Regular (400) or Bold (700) unless
/// [`Typography::weight`] names another weight. A value this version doesn't know reads as
/// Regular.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontStyle {
    Italic,
    Bold,
    BoldItalic,
    #[default]
    #[serde(other)]
    Regular,
}
impl FontStyle {
    /// In the order the control lists them.
    pub const ALL: [FontStyle; 4] = [
        FontStyle::Regular,
        FontStyle::Italic,
        FontStyle::Bold,
        FontStyle::BoldItalic,
    ];
    pub fn name(self) -> &'static str {
        match self {
            FontStyle::Regular => "Regular",
            FontStyle::Italic => "Italic",
            FontStyle::Bold => "Bold",
            FontStyle::BoldItalic => "Bold Italic",
        }
    }
    pub fn bold(self) -> bool {
        matches!(self, FontStyle::Bold | FontStyle::BoldItalic)
    }
    pub fn italic(self) -> bool {
        matches!(self, FontStyle::Italic | FontStyle::BoldItalic)
    }
    fn of(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => FontStyle::Regular,
            (false, true) => FontStyle::Italic,
            (true, false) => FontStyle::Bold,
            (true, true) => FontStyle::BoldItalic,
        }
    }
}

/// The weights a file may name, as OpenType counts them. A number outside reads as unset.
pub const WEIGHT_RANGE: (u16, u16) = (1, 1000);
/// The heaviest weight Automatic asks for: font catalogs list weights from 100 to 900.
pub const HEAVIEST: u16 = 900;
/// How much heavier than ordinary text Automatic draws text a program marks bold.
pub const BOLDER: u16 = 300;

fn valid_weight(weight: Option<u16>) -> Option<u16> {
    weight.filter(|w| (WEIGHT_RANGE.0..=WEIGHT_RANGE.1).contains(w))
}

/// The weight Automatic draws bold text in for ordinary text of weight `regular`, in a
/// family that has the weights `available`: the family's weight nearest `regular` + 300
/// (at most 900) among those heavier than `regular`, and the heavier of two equally near.
/// A family with nothing heavier, or whose weights are not known (an empty list), gets
/// `regular` + 300 itself, never more than 900: the text system then draws the nearest
/// face it finds, thickening one that is more than 200 lighter, as it always has for Bold
/// in a Regular-only family.
pub fn automatic_bold(regular: u16, available: &[u16]) -> u16 {
    let target = regular.saturating_add(BOLDER).min(HEAVIEST);
    available
        .iter()
        .copied()
        .filter(|weight| *weight > regular)
        // Nearest first; of two as near, the heavier.
        .min_by_key(|weight| (weight.abs_diff(target), std::cmp::Reverse(*weight)))
        .unwrap_or(target)
}

/// Which of the bold and italic attributes programs set are drawn. One that isn't drawn
/// shows in the family's ordinary face. A value this version doesn't know reads as Both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoldItalic {
    BoldOnly,
    ItalicOnly,
    Neither,
    #[default]
    #[serde(other)]
    Both,
}
impl BoldItalic {
    /// In the order the control lists them.
    pub const ALL: [BoldItalic; 4] = [
        BoldItalic::Both,
        BoldItalic::BoldOnly,
        BoldItalic::ItalicOnly,
        BoldItalic::Neither,
    ];
    pub fn name(self) -> &'static str {
        match self {
            BoldItalic::Both => "Both",
            BoldItalic::BoldOnly => "Bold only",
            BoldItalic::ItalicOnly => "Italic only",
            BoldItalic::Neither => "Neither",
        }
    }
    pub fn bold(self) -> bool {
        matches!(self, BoldItalic::Both | BoldItalic::BoldOnly)
    }
    pub fn italic(self) -> bool {
        matches!(self, BoldItalic::Both | BoldItalic::ItalicOnly)
    }
}

/// What a character spacing is counted in. A value this version doesn't know reads as
/// points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpacingUnit {
    /// Hundredths of the font's own character width.
    Percent,
    /// Points: a pixel at 100% zoom on an ordinary display.
    #[default]
    #[serde(other)]
    Px,
}
impl SpacingUnit {
    /// In the order the control lists them.
    pub const ALL: [SpacingUnit; 2] = [SpacingUnit::Px, SpacingUnit::Percent];
    /// As the Spacing unit list names it. Points are saved as `"px"`, the name the value
    /// had before it was called what it is.
    pub fn name(self) -> &'static str {
        match self {
            SpacingUnit::Px => "Points",
            SpacingUnit::Percent => "Percent",
        }
    }
    /// What follows a spacing counted in it: `+2 pt`, `+10%`.
    pub fn suffix(self) -> &'static str {
        match self {
            SpacingUnit::Px => " pt",
            SpacingUnit::Percent => "%",
        }
    }
    /// The least and the most spacing in this unit, and one step of its control.
    pub fn range(self) -> (i16, i16, i16) {
        match self {
            SpacingUnit::Px => (-3, 12, 1),
            SpacingUnit::Percent => (-30, 100, 5),
        }
    }
}

/// The least and the most a row's height may be adjusted, in percent, and one step.
pub const LINE_HEIGHT: (i16, i16, i16) = (-20, 100, 5);

/// `terminal.font` of a settings file, as a save sees it.
pub(super) fn saved_font(settings: &Map<String, Value>) -> Option<&Value> {
    settings.get("terminal")?.get("font")
}

/// The ordinary face is two choices in two keys that share one: the weight is `weight` and
/// the boldness of `style`, and the slant is the rest of `style`. A merged save that wrote
/// only the key this window changed could keep another window's `weight` beside this
/// window's Bold, or lose its slant. So whichever of the two this window changed is written
/// whole from `next`, and the other is kept as the file had it (`before`, the file's font
/// ahead of this merge).
pub(super) fn merge_face(
    disk: &mut Map<String, Value>,
    before: Option<&Value>,
    base: &Map<String, Value>,
    next: &Map<String, Value>,
) {
    // ((bold, the weight key), italic)
    let face = |font: Option<&Value>| {
        let style = font
            .and_then(|font| font.get("style"))
            .and_then(|style| serde_json::from_value::<FontStyle>(style.clone()).ok())
            .unwrap_or_default();
        let weight = font.and_then(|font| font.get("weight")).cloned();
        ((style.bold(), weight), style.italic())
    };
    let ((base_weight, base_slant), (weight, slant)) =
        (face(saved_font(base)), face(saved_font(next)));
    if base_weight == weight && base_slant == slant {
        return;
    }
    let (disk_weight, disk_slant) = face(before);
    let (bold, number) = if base_weight == weight {
        disk_weight
    } else {
        weight
    };
    let italic = if base_slant == slant {
        disk_slant
    } else {
        slant
    };
    let object = |value: &mut Value| {
        if !value.is_object() {
            *value = Value::Object(Map::new());
        }
    };
    let terminal = disk.entry("terminal").or_insert(Value::Null);
    object(terminal);
    let font = &mut terminal["font"];
    object(font);
    if let (Some(font), Ok(style)) = (
        font.as_object_mut(),
        serde_json::to_value(FontStyle::of(bold, italic)),
    ) {
        font.insert("style".to_owned(), style);
        match number {
            Some(number) => font.insert("weight".to_owned(), number),
            None => font.remove("weight"),
        };
    }
}

/// The typography settings of Settings → Terminal and its Advanced font settings page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    pub style: FontStyle,
    /// The weight of ordinary text when it is neither Regular (400) nor Bold (700), which
    /// `style` says by itself as it always has; so a file an older version reads keeps the
    /// nearest of the two.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    /// The weight of text a program marks bold. None is Automatic ([`automatic_bold`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold_weight: Option<u16>,
    /// Percent added to the row height the font size gives; 0 is that height.
    pub line_height: i16,
    /// Space added to (or, negative, taken from) every character's width, in `spacing_unit`.
    pub spacing: i16,
    pub spacing_unit: SpacingUnit,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ligatures: bool,
    pub bold_italic: BoldItalic,
}
impl Typography {
    /// The weight ordinary text is drawn in: the saved number, else what the style says.
    pub fn weight(&self) -> u16 {
        valid_weight(self.weight).unwrap_or(if self.style.bold() { 700 } else { 400 })
    }

    /// Draw ordinary text in `weight`. Regular and Bold are saved as the style alone, as
    /// they always were; any other weight is saved beside a style that keeps the slant.
    pub fn set_weight(&mut self, weight: u16) {
        let weight = weight.clamp(WEIGHT_RANGE.0, WEIGHT_RANGE.1);
        self.style = FontStyle::of(weight == 700, self.style.italic());
        self.weight = (!matches!(weight, 400 | 700)).then_some(weight);
    }

    pub fn italic(&self) -> bool {
        self.style.italic()
    }

    /// Slant ordinary text or not, at the weight it has.
    pub fn set_italic(&mut self, italic: bool) {
        self.style = FontStyle::of(self.style.bold(), italic);
    }

    /// The weight chosen for text a program marks bold; None is Automatic.
    pub fn bold_choice(&self) -> Option<u16> {
        valid_weight(self.bold_weight)
    }

    pub fn set_bold_weight(&mut self, weight: Option<u16>) {
        self.bold_weight = weight.map(|w| w.clamp(WEIGHT_RANGE.0, WEIGHT_RANGE.1));
    }

    /// The weight text a program marks bold is drawn in, in a family that has the weights
    /// `available`: the chosen one, else [`automatic_bold`] of the ordinary weight.
    pub fn bold_weight_in(&self, available: &[u16]) -> u16 {
        self.bold_choice()
            .unwrap_or_else(|| automatic_bold(self.weight(), available))
    }

    pub fn ligatures_available(&self) -> bool {
        self.spacing() == 0
    }

    pub fn ligatures_effective(&self) -> bool {
        self.ligatures && self.ligatures_available()
    }

    /// The row height adjustment, within its range whatever the file said.
    pub fn line_height(&self) -> i16 {
        self.line_height.clamp(LINE_HEIGHT.0, LINE_HEIGHT.1)
    }

    /// The character spacing, within its unit's range whatever the file said.
    pub fn spacing(&self) -> i16 {
        let (least, most, _) = self.spacing_unit.range();
        self.spacing.clamp(least, most)
    }

    /// One step of the row height's control, staying in range.
    pub fn step_line_height(&mut self, direction: i16) {
        self.line_height = (self.line_height() + direction.signum() * LINE_HEIGHT.2)
            .clamp(LINE_HEIGHT.0, LINE_HEIGHT.1);
    }

    /// One step of the character spacing's control, staying in its unit's range.
    pub fn step_spacing(&mut self, direction: i16) {
        let (least, most, step) = self.spacing_unit.range();
        self.spacing = (self.spacing() + direction.signum() * step).clamp(least, most);
    }

    /// Count the spacing in `unit` from now on. The number is kept where the new unit
    /// allows it, so a change of unit made by mistake is undone by changing it back.
    pub fn set_spacing_unit(&mut self, unit: SpacingUnit) {
        self.spacing_unit = unit;
        self.spacing = self.spacing();
    }

    /// The spacing in points for a font whose characters are `advance` points wide.
    pub fn spacing_points(&self, advance: f32) -> f32 {
        match self.spacing_unit {
            SpacingUnit::Px => f32::from(self.spacing()),
            SpacingUnit::Percent => advance * f32::from(self.spacing()) / 100.,
        }
    }

    /// What multiplies the row height the font size gives.
    pub fn line_scale(&self) -> f32 {
        1. + f32::from(self.line_height()) / 100.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_file_from_before_these_settings_loads_with_their_defaults() {
        let old: Settings =
            serde_json::from_str(r#"{"font_family": "Hack", "terminal": {"cursor_style": "bar"}}"#)
                .unwrap();
        let font = old.terminal.font;
        assert_eq!(font, Typography::default());
        assert_eq!(font.style, FontStyle::Regular);
        assert_eq!((font.weight, font.bold_weight), (None, None));
        assert_eq!((font.weight(), font.bold_weight_in(&[])), (400, 700));
        assert_eq!((font.line_height, font.spacing), (0, 0));
        assert_eq!(font.spacing_unit, SpacingUnit::Px);
        assert_eq!(font.bold_italic, BoldItalic::Both);
        assert_eq!(font.line_scale(), 1.);
        assert_eq!(font.spacing_points(9.), 0.);
    }

    #[test]
    fn a_partial_font_group_preserves_cursor_selection_and_top_level_keys() {
        let settings: Settings = serde_json::from_str(
            r#"{
            "font_family":"Joe's Mono", "font_fallbacks":["Fallback One","Fallback Two"],
            "font_size":17, "generated_titles":true,
            "terminal":{"font":{"line_height":20}, "cursor_style":"bar",
                "cursor_force":true, "primary_selection":true, "copy_on_selection":true}
        }"#,
        )
        .unwrap();
        let font = &settings.terminal.font;
        assert_eq!(font.line_height, 20);
        assert_eq!(font.style, FontStyle::Regular);
        assert_eq!(font.bold_italic, BoldItalic::Both);
        assert_eq!(font.spacing, 0);
        assert!(
            settings.terminal.cursor_force
                && settings.terminal.primary_selection
                && settings.terminal.copy_on_selection
        );
        let value = serde_json::to_value(settings).unwrap();
        assert_eq!(value["font_family"], "Joe's Mono");
        assert_eq!(
            value["font_fallbacks"],
            serde_json::json!(["Fallback One", "Fallback Two"])
        );
        assert_eq!(value["font_size"], 17.);
        assert_eq!(value["generated_titles"], true);
        assert!(value["terminal"].get("font_family").is_none());
    }

    #[test]
    fn unknown_values_and_numbers_out_of_range_still_load() {
        let newer: Settings = serde_json::from_str(
            r#"{"terminal": {"font": {"style": "condensed", "bold_italic": "underline",
                "weight": 0, "bold_weight": 1001,
                "spacing_unit": "em", "line_height": 900, "spacing": -40}}}"#,
        )
        .unwrap();
        let font = newer.terminal.font;
        assert_eq!(font.style, FontStyle::Regular);
        assert_eq!(font.bold_italic, BoldItalic::Both);
        assert_eq!(font.spacing_unit, SpacingUnit::Px);
        // The file's numbers are kept as written and read within range.
        assert_eq!((font.line_height(), font.spacing()), (100, -3));
        assert_eq!(font.line_scale(), 2.);
        // A weight no font can have reads as unset.
        assert_eq!((font.weight(), font.bold_choice()), (400, None));
    }

    #[test]
    fn the_four_saved_styles_mean_what_they_always_did() {
        for (saved, weight, italic) in [
            ("regular", 400, false),
            ("italic", 400, true),
            ("bold", 700, false),
            ("bold_italic", 700, true),
        ] {
            let json = format!(r#"{{"terminal": {{"font": {{"style": "{saved}"}}}}}}"#);
            let font = serde_json::from_str::<Settings>(&json)
                .unwrap()
                .terminal
                .font;
            assert_eq!((font.weight(), font.italic()), (weight, italic), "{saved}");
            // Nothing a file of that version lacked is written back.
            let value = serde_json::to_value(&font).unwrap();
            assert_eq!(value["style"], saved);
            assert!(value.get("weight").is_none() && value.get("bold_weight").is_none());
        }
    }

    #[test]
    fn regular_and_bold_stay_in_the_style_and_other_weights_get_a_key_of_their_own() {
        let mut font = Typography::default();
        font.set_italic(true);
        font.set_weight(700);
        assert_eq!((font.style, font.weight), (FontStyle::BoldItalic, None));
        font.set_weight(500);
        assert_eq!((font.style, font.weight), (FontStyle::Italic, Some(500)));
        assert_eq!((font.weight(), font.italic()), (500, true));
        let value = serde_json::to_value(&font).unwrap();
        // What a version without weights reads: the slant, at Regular.
        assert_eq!(value["style"], "italic");
        assert_eq!(value["weight"], 500);
        font.set_italic(false);
        assert_eq!((font.weight(), font.italic()), (500, false));
        font.set_weight(400);
        assert_eq!(font, Typography::default());
        // A number beside a bold style, as a hand-edited file can have: the number wins.
        let edited: Typography =
            serde_json::from_str(r#"{"style": "bold_italic", "weight": 300}"#).unwrap();
        assert_eq!((edited.weight(), edited.italic()), (300, true));
    }

    /// Two windows on one file, both loaded from `start`: `first` saves its change, then
    /// `second` saves its own. What a relaunch reads.
    fn two_windows(
        start: &str,
        first: impl FnOnce(&mut Typography),
        second: impl FnOnce(&mut Typography),
    ) -> (Typography, serde_json::Value) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        std::fs::write(&path, start).unwrap();
        let (mut a, mut b) = (
            Settings::load(&path).unwrap(),
            Settings::load(&path).unwrap(),
        );
        first(&mut a.terminal.font);
        a.save_merged(&path).unwrap();
        second(&mut b.terminal.font);
        b.save_merged(&path).unwrap();
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        (
            Settings::load(&path).unwrap().terminal.font,
            disk["terminal"]["font"].clone(),
        )
    }

    #[test]
    fn a_second_window_s_bold_or_regular_is_not_overridden_by_the_first_one_s_weight() {
        const REGULAR: &str = r#"{"terminal": {"font": {"style": "regular", "future": 42}}}"#;
        // A chooses Medium; B, which never saw it, chooses Bold: Bold it is.
        let (font, disk) = two_windows(REGULAR, |a| a.set_weight(500), |b| b.set_weight(700));
        assert_eq!((font.weight(), font.italic()), (700, false));
        assert_eq!(disk["style"], "bold");
        assert!(disk.get("weight").is_none(), "{disk}");
        assert_eq!(disk["future"], 42, "keys this version doesn't know stay");
        // The same from Bold back to Regular, and from one number to another.
        let bold = r#"{"terminal": {"font": {"style": "bold"}}}"#;
        let (font, disk) = two_windows(bold, |a| a.set_weight(300), |b| b.set_weight(400));
        assert_eq!((font.weight(), disk.get("weight")), (400, None));
        let (font, _) = two_windows(REGULAR, |a| a.set_weight(500), |b| b.set_weight(600));
        assert_eq!(font.weight(), 600);

        // The slant is its own choice: a window that changes only the weight keeps the
        // other's Italic, and one that changes only the slant keeps the other's weight.
        let (font, disk) = two_windows(REGULAR, |a| a.set_italic(true), |b| b.set_weight(500));
        assert_eq!((font.weight(), font.italic()), (500, true), "{disk}");
        let (font, disk) = two_windows(REGULAR, |a| a.set_italic(true), |b| b.set_weight(700));
        assert_eq!((font.weight(), font.italic()), (700, true));
        assert_eq!(disk["style"], "bold_italic");
        let (font, disk) = two_windows(REGULAR, |a| a.set_weight(500), |b| b.set_italic(true));
        assert_eq!((font.weight(), font.italic()), (500, true), "{disk}");
        let (font, _) = two_windows(REGULAR, |a| a.set_weight(700), |b| b.set_italic(true));
        assert_eq!((font.weight(), font.italic()), (700, true));
        let italic = r#"{"terminal": {"font": {"style": "bold_italic", "weight": 300}}}"#;
        let (font, _) = two_windows(italic, |a| a.set_weight(400), |b| b.set_italic(false));
        assert_eq!((font.weight(), font.italic()), (400, false));

        // A window that changes neither leaves both as the file has them, and the other
        // settings of the group merge as they always did.
        let (font, _) = two_windows(REGULAR, |a| a.set_weight(500), |b| b.step_line_height(1));
        assert_eq!((font.weight(), font.line_height), (500, 5));
        let (font, _) = two_windows(
            REGULAR,
            |a| a.set_bold_weight(Some(600)),
            |b| b.set_weight(700),
        );
        assert_eq!((font.weight(), font.bold_weight), (700, Some(600)));
    }

    #[test]
    fn automatic_bold_is_300_heavier_at_the_nearest_heavier_weight_the_family_has() {
        // Regular and Bold only, as most terminal families are.
        assert_eq!(automatic_bold(400, &[400, 700]), 700);
        // Every hundred, as a variable font lists them.
        let variable: Vec<u16> = (1..=9).map(|n| n * 100).collect();
        for (regular, bold) in [(100, 400), (300, 600), (400, 700), (500, 800), (600, 900)] {
            assert_eq!(automatic_bold(regular, &variable), bold);
        }
        // Past the heaviest weight there is: the heaviest.
        assert_eq!(automatic_bold(700, &variable), 900);
        assert_eq!(automatic_bold(700, &[400, 700, 800]), 800);
        // The nearest the family has, lighter or heavier than +300.
        assert_eq!(automatic_bold(400, &[200, 300, 350, 400, 600, 700]), 700);
        assert_eq!(automatic_bold(300, &[200, 300, 350, 400, 600, 700]), 600);
        assert_eq!(automatic_bold(400, &[400, 500]), 500);
        assert_eq!(automatic_bold(400, &[400, 600, 900]), 600);
        // Two as near: the heavier.
        assert_eq!(automatic_bold(300, &[300, 500, 700]), 700);
        // Never the ordinary weight or a lighter one while a heavier one exists.
        assert_eq!(automatic_bold(500, &[100, 500, 600]), 600);
        // Nothing heavier, or weights not known: the request itself, at most 900, for
        // the text system to draw as near as it can.
        assert_eq!(automatic_bold(400, &[400]), 700);
        assert_eq!(automatic_bold(400, &[]), 700);
        assert_eq!(automatic_bold(700, &[400, 700]), 900);
        assert_eq!(automatic_bold(900, &variable), 900);
        // Never past 900, whatever a file's ordinary weight is.
        assert_eq!(automatic_bold(1000, &[]), 900);
        assert_eq!(automatic_bold(950, &variable), 900);
    }

    #[test]
    fn automatic_bold_is_heavier_than_ordinary_text_and_in_the_family_whenever_it_can_be() {
        // Every list of the hundred steps, against every ordinary weight.
        for mask in 0u16..512 {
            let available: Vec<u16> = (0..9)
                .filter(|bit| mask & (1 << bit) != 0)
                .map(|bit| (bit + 1) * 100)
                .collect();
            for regular in (100..=900).step_by(50) {
                let bold = automatic_bold(regular, &available);
                let target = (regular + 300).min(900);
                let heavier: Vec<u16> =
                    available.iter().copied().filter(|w| *w > regular).collect();
                if heavier.is_empty() {
                    assert_eq!(bold, target);
                    continue;
                }
                assert!(
                    heavier.contains(&bold),
                    "{regular} in {available:?}: {bold}"
                );
                let nearest = heavier.iter().map(|w| w.abs_diff(target)).min().unwrap();
                assert_eq!(bold.abs_diff(target), nearest);
                // The heavier of two as near.
                assert!(!heavier.contains(&(target + nearest)) || bold == target + nearest);
            }
        }
    }

    #[test]
    fn a_chosen_bold_weight_is_used_as_given_and_automatic_follows_the_ordinary_weight() {
        let mut font = Typography::default();
        font.set_weight(500);
        assert_eq!(font.bold_weight_in(&[400, 500, 600, 700, 800]), 800);
        font.set_bold_weight(Some(600));
        assert_eq!(font.bold_weight_in(&[400, 500, 600, 700, 800]), 600);
        // Chosen for a family that had it: still asked for in one that doesn't.
        assert_eq!(font.bold_weight_in(&[400, 700]), 600);
        assert_eq!(serde_json::to_value(&font).unwrap()["bold_weight"], 600);
        font.set_bold_weight(None);
        assert!(
            serde_json::to_value(&font)
                .unwrap()
                .get("bold_weight")
                .is_none()
        );
        // A saved Bold style is ordinary text at 700, so its bold is heavier still.
        let bold = Typography {
            style: FontStyle::Bold,
            ..Default::default()
        };
        assert_eq!(bold.bold_weight_in(&[400, 700, 800, 900]), 900);
        assert_eq!(bold.bold_weight_in(&[400, 700]), 900);
    }

    #[test]
    fn steps_stay_in_range_and_a_unit_change_keeps_the_number_it_can() {
        let mut font = Typography::default();
        for _ in 0..4 {
            font.step_line_height(1);
        }
        assert_eq!(font.line_height, 20);
        for _ in 0..40 {
            font.step_line_height(1);
        }
        assert_eq!(font.line_height, 100);
        for _ in 0..40 {
            font.step_line_height(-1);
        }
        assert_eq!(font.line_height, -20);

        font.step_spacing(1);
        font.step_spacing(1);
        assert_eq!((font.spacing, font.spacing_unit), (2, SpacingUnit::Px));
        assert_eq!(font.spacing_points(9.), 2.);
        font.set_spacing_unit(SpacingUnit::Percent);
        assert_eq!(font.spacing, 2);
        font.step_spacing(1);
        assert_eq!(font.spacing, 7);
        assert!((font.spacing_points(10.) - 0.7).abs() < 1e-6);
        font.spacing = 60;
        font.set_spacing_unit(SpacingUnit::Px);
        assert_eq!(font.spacing, 12, "the most the unit allows");
        for _ in 0..40 {
            font.step_spacing(-1);
        }
        assert_eq!(font.spacing, -3);
    }

    #[test]
    fn ligatures_require_both_the_preference_and_zero_spacing_in_either_unit() {
        for spacing_unit in SpacingUnit::ALL {
            for ligatures in [true, false] {
                for spacing in [-1, 0, 1] {
                    let font = Typography {
                        ligatures,
                        spacing,
                        spacing_unit,
                        ..Default::default()
                    };
                    assert_eq!(font.ligatures_effective(), ligatures && spacing == 0);
                }
            }
        }
    }

    #[test]
    fn every_choice_round_trips_through_a_saved_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-typography.json");
        for style in FontStyle::ALL {
            for bold_italic in BoldItalic::ALL {
                for spacing_unit in SpacingUnit::ALL {
                    let font = Typography {
                        style,
                        weight: (!style.bold()).then_some(350),
                        bold_weight: style.italic().then_some(800),
                        line_height: 20,
                        spacing: -2,
                        spacing_unit,
                        ligatures: true,
                        bold_italic,
                    };
                    let mut settings = Settings::default();
                    settings.terminal.font = font.clone();
                    settings.save(&path).unwrap();
                    assert_eq!(Settings::load(&path).unwrap().terminal.font, font);
                }
            }
        }
    }
}
