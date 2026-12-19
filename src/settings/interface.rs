//! Local chrome preferences; defaults preserve the original toolbar and pane decoration.
use serde::{Deserialize, Serialize};

/// How the local interface moves. Keep today's timing for older or unknown settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationStyle {
    Natural,
    Off,
    #[default]
    #[serde(other)]
    Snappy,
}

impl AnimationStyle {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Unknown future modes safely keep the toolbar visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolbarBehavior {
    OnHover,
    Hidden,
    #[default]
    #[serde(other)]
    Always,
}

/// Local app artwork. Missing and unknown choices use Shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppIcon {
    Bright,
    Twilight,
    Vibe,
    Spookie,
    #[default]
    #[serde(other)]
    Shell,
}

impl AppIcon {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Which existing program glyphs use colour; unknown future values stay monochrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabIconColor {
    Always,
    ActivePane,
    ActiveTab,
    #[default]
    #[serde(other)]
    Never,
}

/// Whether closing asks first. Unknown future values keep the existing behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseConfirm {
    Never,
    /// Close without asking only when every pane that would end shows its idle shell, held
    /// longer for Undo close; best effort (`connection::quiet_close`).
    IfProgram,
    /// Keep the existing confirmation, including the verified-empty session exception.
    #[default]
    #[serde(other)]
    Always,
}

/// How long Rex holds a closed pane, tab or session, its programs still running, for Undo
/// close. Off ends them at once. A value this version doesn't know reads as one minute, the
/// hold every server gave before the limit could be chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UndoClose {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "30s")]
    Seconds30,
    #[serde(rename = "2m")]
    Minutes2,
    #[serde(rename = "5m")]
    Minutes5,
    #[default]
    #[serde(rename = "1m", other)]
    Minute,
}

impl UndoClose {
    /// In the order the control lists them.
    pub const ALL: [UndoClose; 5] = [
        UndoClose::Off,
        UndoClose::Seconds30,
        UndoClose::Minute,
        UndoClose::Minutes2,
        UndoClose::Minutes5,
    ];
    pub fn name(self) -> &'static str {
        match self {
            UndoClose::Off => "Off",
            UndoClose::Seconds30 => "30 seconds",
            UndoClose::Minute => "1 minute",
            UndoClose::Minutes2 => "2 minutes",
            UndoClose::Minutes5 => "5 minutes",
        }
    }
    /// The hold in seconds; 0 is none.
    pub fn secs(self) -> u32 {
        match self {
            UndoClose::Off => 0,
            UndoClose::Seconds30 => 30,
            UndoClose::Minute => 60,
            UndoClose::Minutes2 => 120,
            UndoClose::Minutes5 => 300,
        }
    }
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Default window and terminal background opacity (`1.0` = opaque).
pub const DEFAULT_BACKGROUND_OPACITY: f32 = 1.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceConfig {
    #[serde(skip_serializing_if = "AppIcon::is_default")]
    pub app_icon: AppIcon,
    pub toolbar: ToolbarBehavior,
    #[serde(skip_serializing_if = "AnimationStyle::is_default")]
    pub animation: AnimationStyle,
    /// Round the corners of a floating window where Rex draws its own frame (Linux).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rounded_window_corners: bool,
    /// Omit app buttons from the toolbar while keeping tabs and status.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub hide_toolbar_buttons: bool,
    /// Window and terminal background opacity (`0.0..=1.0`, default `1.0` = opaque).
    #[serde(
        default = "default_background_opacity",
        skip_serializing_if = "is_opaque",
        deserialize_with = "deserialize_background_opacity"
    )]
    pub background_opacity: f32,
    /// Apply `background_opacity` to terminal cells with explicit background colours too.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub background_opacity_cells: bool,
    /// When closing a tab, pane or session asks first.
    #[serde(skip_serializing_if = "CloseConfirm::is_default")]
    pub close_confirm: CloseConfirm,
    /// Optional list of program names (e.g. `["zaly"]`) that still require close confirmation
    /// even when `close_confirm` is `"never"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub close_confirm_programs: Vec<String>,
    /// The Undo Close time limit.
    #[serde(skip_serializing_if = "UndoClose::is_default")]
    pub undo_close: UndoClose,
    /// Keep the current session's toolbar tabs visible when Tab position is Sidebar or By state.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub keep_tabs_in_toolbar: bool,
    /// Switch the By state sidebar from All Tabs to Activity (one row per reporting pane).
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub sidebar_activity: bool,
    /// Grouping of the By state sidebar's Activity view, independent of the Activity popup.
    #[serde(skip_serializing_if = "super::ActivityView::is_priority")]
    pub activity_grouping: super::ActivityView,
    /// Uncheck Show Idle Tabs in By state's All Tabs view.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub hide_idle_tabs: bool,
    /// Uncheck Show Idle Tabs in By state's Activity view.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub hide_idle_activity: bool,
    /// Share spare toolbar tab-track width; sidebar rows keep their existing layout.
    pub tabs_fill_available_space: bool,
    /// Prefix each tab with its position, the number `client.tab.goto` takes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tab_numbers: bool,
    /// Maximum distinct cached program glyphs per tab (0–5); one preserves legacy behavior.
    pub tab_icon_count: u8,
    pub tab_icon_color: TabIconColor,
    /// Draw coloured tab and pane-header icons using each program's full-colour tile instead of
    /// a tinted monochrome glyph.
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub tab_icon_tiles: bool,
    /// None keeps the legacy `pane_padding` on all four sides. With a value here,
    /// `pane_padding` is horizontal only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane_padding_vertical: Option<f32>,
    /// None follows density: Comfortable cards are outlined, Compact panes are not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_active_pane: Option<bool>,
    /// Local header name and enabled-button fading only; never terminal content.
    pub fade_inactive_pane_headers: bool,
    pub fade_pane_headers_in_inactive_window: bool,
    /// Local veil over the terminals of panes without the keyboard; never a terminal's own
    /// colours or state.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fade_inactive_panes: bool,
    /// Moving the pointer into another pane of the tab on screen focuses it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub focus_follows_mouse: bool,
}

fn lenient_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)? == serde_json::Value::Bool(true))
}

fn default_background_opacity() -> f32 {
    DEFAULT_BACKGROUND_OPACITY
}

fn is_opaque(value: &f32) -> bool {
    normalize_background_opacity(*value) >= DEFAULT_BACKGROUND_OPACITY
}

fn deserialize_background_opacity<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value
        .as_f64()
        .map(|v| normalize_background_opacity(v as f32))
        .unwrap_or(DEFAULT_BACKGROUND_OPACITY))
}

/// Clamp `opacity` into `[0.0, 1.0]`, replacing non-finite values with opaque `1.0`.
pub fn normalize_background_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        DEFAULT_BACKGROUND_OPACITY
    }
}

impl CloseConfirm {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            app_icon: AppIcon::default(),
            toolbar: ToolbarBehavior::default(),
            animation: AnimationStyle::default(),
            rounded_window_corners: false,
            hide_toolbar_buttons: false,
            background_opacity: DEFAULT_BACKGROUND_OPACITY,
            background_opacity_cells: false,
            close_confirm: CloseConfirm::default(),
            close_confirm_programs: Vec::new(),
            undo_close: UndoClose::default(),
            keep_tabs_in_toolbar: false,
            sidebar_activity: false,
            activity_grouping: super::ActivityView::default(),
            hide_idle_tabs: false,
            hide_idle_activity: false,
            tabs_fill_available_space: false,
            tab_numbers: false,
            tab_icon_count: 1,
            tab_icon_color: TabIconColor::default(),
            tab_icon_tiles: false,
            pane_padding_vertical: None,
            highlight_active_pane: None,
            fade_inactive_pane_headers: false,
            fade_pane_headers_in_inactive_window: false,
            fade_inactive_panes: false,
            focus_follows_mouse: false,
        }
    }
}

impl InterfaceConfig {
    pub const MAX_TAB_ICONS: u8 = 5;

    pub(super) fn normalize(&mut self) {
        self.background_opacity = normalize_background_opacity(self.background_opacity);
        self.tab_icon_count = self.tab_icon_count.min(Self::MAX_TAB_ICONS);
        self.pane_padding_vertical = self
            .pane_padding_vertical
            .filter(|padding| padding.is_finite())
            .map(|padding| padding.clamp(0., 32.));
        let mut normalized = Vec::with_capacity(self.close_confirm_programs.len());
        for program in &self.close_confirm_programs {
            let trimmed = program.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !normalized.contains(&trimmed) {
                normalized.push(trimmed);
            }
        }
        self.close_confirm_programs = normalized;
    }
}

impl super::Settings {
    /// Content padding as (horizontal, vertical), including old single-value files.
    pub fn padding(&self) -> (f32, f32) {
        (
            self.pane_padding,
            self.interface
                .pane_padding_vertical
                .unwrap_or(self.pane_padding),
        )
    }

    /// The UI edits one axis without moving the other. Old files still follow the
    /// single value until one of these independent controls is used.
    pub fn step_padding(&mut self, vertical: bool, step: f32) {
        let (horizontal, ends) = self.padding();
        if vertical {
            self.interface.pane_padding_vertical = Some((ends + step).clamp(0., 32.));
        } else {
            self.interface.pane_padding_vertical = Some(ends);
            self.pane_padding = (horizontal + step).clamp(0., 32.);
        }
    }

    pub fn highlights_active_pane(&self) -> bool {
        self.interface
            .highlight_active_pane
            .unwrap_or(self.pane_density == super::PaneDensity::Comfortable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use serde_json::json;

    #[test]
    fn animation_defaults_to_snappy_and_only_saves_overrides() {
        for value in [
            json!({}),
            json!({"animation": "future"}),
            json!({"animation": "Snappy"}),
            json!({"animation": "snappy"}),
        ] {
            let config: InterfaceConfig = serde_json::from_value(value).unwrap();
            assert_eq!(config.animation, AnimationStyle::Snappy);
            assert!(
                serde_json::to_value(config)
                    .unwrap()
                    .get("animation")
                    .is_none()
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for (style, serialized) in [
            (AnimationStyle::Natural, Some("natural")),
            (AnimationStyle::Off, Some("off")),
            (AnimationStyle::Snappy, None),
        ] {
            let mut settings = Settings::default();
            settings.interface.animation = style;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"].get("animation").and_then(|v| v.as_str()),
                serialized
            );
        }
        let mut a = Settings::load(&path).unwrap();
        let mut b = Settings::load(&path).unwrap();
        a.interface.animation = AnimationStyle::Natural;
        a.save_merged(&path).unwrap();
        b.interface.tab_numbers = true;
        b.save_merged(&path).unwrap();
        let merged = Settings::load(&path).unwrap();
        assert_eq!(merged.interface.animation, AnimationStyle::Natural);
        assert!(merged.interface.tab_numbers);
        a.interface.animation = AnimationStyle::Snappy;
        a.save_merged(&path).unwrap();
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(disk["interface"].get("animation").is_none());
    }

    #[test]
    fn old_and_unknown_toolbar_settings_keep_the_original_row() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"toolbar": "left_side"}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.toolbar, ToolbarBehavior::Always);
        }
    }

    #[test]
    fn hide_toolbar_buttons_requires_an_explicit_true() {
        for (interface, hidden) in [
            (json!({}), false),
            (json!({"hide_toolbar_buttons": false}), false),
            (json!({"hide_toolbar_buttons": "future_mode"}), false),
            (json!({"hide_toolbar_buttons": true}), true),
        ] {
            let settings: Settings =
                serde_json::from_value(json!({"interface": interface})).unwrap();
            assert_eq!(settings.interface.hide_toolbar_buttons, hidden);
        }
    }

    #[test]
    fn pane_defaults_legacy_files_roundtrip_and_independent_steps() {
        for value in [
            json!({}),
            json!({"pane_padding": 12, "pane_density": "compact"}),
        ] {
            let mut settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface, InterfaceConfig::default());
            assert_eq!(
                settings.padding(),
                (settings.pane_padding, settings.pane_padding)
            );
            assert_eq!(
                settings.highlights_active_pane(),
                settings.pane_density == crate::settings::PaneDensity::Comfortable
            );
            let encoded = serde_json::to_value(&settings).unwrap();
            assert!(encoded["interface"].get("pane_padding_vertical").is_none());
            assert!(encoded["interface"].get("highlight_active_pane").is_none());
            settings.pane_padding = 10.;
            assert_eq!(
                settings.padding(),
                (10., 10.),
                "legacy changes still move both axes"
            );
            settings.step_padding(false, 1.);
            assert_eq!(settings.padding(), (11., 10.), "UI pins the other axis");
            settings.step_padding(true, -1.);
            assert_eq!(settings.padding(), (11., 9.));
            for choice in [None, Some(false), Some(true)] {
                settings.interface.highlight_active_pane = choice;
                let back: Settings =
                    serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
                assert_eq!(back.interface, settings.interface);
                assert_eq!(back.padding(), (11., 9.));
            }
        }
    }

    #[test]
    fn padding_file_bounds_and_steps_keep_zero_and_thirty_two() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-m27-bounds.json");
        for (value, expected) in [(-5., 0.), (0., 0.), (4.5, 4.5), (32., 32.), (55., 32.)] {
            let mut settings = Settings {
                pane_padding: value,
                ..Settings::default()
            };
            settings.interface.pane_padding_vertical = Some(value);
            settings.save(&path).unwrap();
            let mut back = Settings::load(&path).unwrap();
            assert_eq!(back.padding(), (expected, expected));
            back.step_padding(false, -100.);
            back.step_padding(true, 100.);
            assert_eq!(back.padding(), (0., 32.));
            back.step_padding(false, -1.);
            back.step_padding(true, 1.);
            assert_eq!(back.padding(), (0., 32.));
        }
    }

    #[test]
    fn header_fading_defaults_serde_and_save_load() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({
                "pane_padding": 12, "interface": {"highlight_active_pane": true}
            }),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.fade_inactive_pane_headers);
            assert!(!settings.interface.fade_pane_headers_in_inactive_window);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-header-fade.json");
        for pane in [false, true] {
            for window in [false, true] {
                let mut settings = Settings::default();
                settings.interface.fade_inactive_pane_headers = pane;
                settings.interface.fade_pane_headers_in_inactive_window = window;
                let encoded = serde_json::to_value(&settings).unwrap();
                assert_eq!(encoded["interface"]["fade_inactive_pane_headers"], pane);
                assert_eq!(
                    encoded["interface"]["fade_pane_headers_in_inactive_window"],
                    window
                );
                let back: Settings = serde_json::from_value(encoded).unwrap();
                assert_eq!(back.interface, settings.interface);
                settings.save(&path).unwrap();
                assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            }
        }
    }

    #[test]
    fn pane_fade_and_focus_follows_mouse_default_off_and_are_written_only_when_on() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"fade_inactive_panes": false, "focus_follows_mouse": false}}),
            json!({"interface": {"fade_inactive_pane_headers": true}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.fade_inactive_panes);
            assert!(!settings.interface.focus_follows_mouse);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for fade in [false, true] {
            for follow in [false, true] {
                let mut settings = Settings::default();
                settings.interface.fade_inactive_panes = fade;
                settings.interface.focus_follows_mouse = follow;
                let encoded = serde_json::to_value(&settings).unwrap();
                let back: Settings = serde_json::from_value(encoded).unwrap();
                assert_eq!(back.interface, settings.interface);
                settings.save(&path).unwrap();
                assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
                let disk: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                for (key, on) in [
                    ("fade_inactive_panes", fade),
                    ("focus_follows_mouse", follow),
                ] {
                    assert_eq!(
                        disk["interface"].get(key).and_then(|v| v.as_bool()),
                        on.then_some(true),
                        "{key} is written only when on"
                    );
                }
                // Neither switch turns the header fading ones on.
                assert_eq!(disk["interface"]["fade_inactive_pane_headers"], false);
            }
        }
    }

    #[test]
    fn tab_fill_defaults_serde_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"vertical_tabs": true}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.tabs_fill_available_space);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-tab-fill.json");
        for fill in [true, false] {
            let mut settings = Settings::default();
            settings.interface.tabs_fill_available_space = fill;
            settings.vertical_tabs = true;
            let encoded = serde_json::to_value(&settings).unwrap();
            assert_eq!(encoded["interface"]["tabs_fill_available_space"], fill);
            let back: Settings = serde_json::from_value(encoded).unwrap();
            assert_eq!(back.interface, settings.interface);
            settings.save(&path).unwrap();
            let back = Settings::load(&path).unwrap();
            assert_eq!(back.interface, settings.interface);
            assert!(back.vertical_tabs);
        }
    }

    #[test]
    fn tab_numbers_default_off_and_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"tab_numbers": false}}),
            json!({"interface": {"tabs_fill_available_space": true}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.tab_numbers);
        }
        let mut settings = Settings::default();
        settings.interface.tab_numbers = true;
        let encoded = serde_json::to_value(&settings).unwrap();
        assert_eq!(encoded["interface"]["tab_numbers"], true);
        let back: Settings = serde_json::from_value(encoded).unwrap();
        assert!(back.interface.tab_numbers);
        // Only a changed choice is written: the default leaves no key in the file.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for (on, written) in [(true, Some(true)), (false, None)] {
            let mut settings = Settings::default();
            settings.interface.tab_numbers = on;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"]
                    .get("tab_numbers")
                    .and_then(|v| v.as_bool()),
                written
            );
        }
    }

    #[test]
    fn tab_icon_defaults_partial_files_bounds_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"tabs_fill_available_space": true}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.tab_icon_count, 1);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-tab-icons.json");
        for count in [0, 1, 2, 3, 4, 5, 6, 255] {
            let mut settings = Settings::default();
            settings.interface.tab_icon_count = count;
            settings.interface.tabs_fill_available_space = true;
            settings.save(&path).unwrap();
            let back = Settings::load(&path).unwrap();
            assert_eq!(back.interface.tab_icon_count, count.min(5));
            assert!(back.interface.tabs_fill_available_space);
        }
    }

    #[test]
    fn tab_icon_colour_defaults_unknown_partial_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"tab_icon_count": 5}}),
            json!({"interface": {"tab_icon_color": "future_mode"}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.tab_icon_color, TabIconColor::Never);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-tab-colour.json");
        for (mode, word) in [
            (TabIconColor::Always, "always"),
            (TabIconColor::ActivePane, "active_pane"),
            (TabIconColor::ActiveTab, "active_tab"),
            (TabIconColor::Never, "never"),
        ] {
            let mut settings = Settings::default();
            settings.interface.tab_icon_color = mode;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["interface"]["tab_icon_color"],
                word
            );
        }
    }

    #[test]
    fn tab_icon_tiles_defaults_omits_false_and_roundtrips() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"tab_icon_tiles": false}}),
            json!({"interface": {"tab_icon_tiles": "yes"}}),
            json!({"interface": {"tab_icon_tiles": 1}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.tab_icon_tiles);
        }
        let default_json = serde_json::to_value(Settings::default()).unwrap();
        assert!(default_json["interface"].get("tab_icon_tiles").is_none());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-tab-tiles.json");
        for (on, written) in [(true, Some(true)), (false, None)] {
            let mut settings = Settings::default();
            settings.interface.tab_icon_tiles = on;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface.tab_icon_tiles, on);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"]
                    .get("tab_icon_tiles")
                    .and_then(|v| v.as_bool()),
                written
            );
        }
    }

    #[test]
    fn close_confirm_defaults_unknown_partial_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"close_confirm": "always"}}),
            json!({"interface": {"close_confirm": "future_mode"}}),
            json!({"interface": {"close_confirm": "If_Program"}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.close_confirm, CloseConfirm::Always);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for (mode, serialized) in [
            (CloseConfirm::Never, Some("never")),
            (CloseConfirm::IfProgram, Some("if_program")),
            (CloseConfirm::Always, None),
        ] {
            let mut settings = Settings::default();
            settings.interface.close_confirm = mode;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"]
                    .get("close_confirm")
                    .and_then(|v| v.as_str()),
                serialized
            );
        }
    }

    #[test]
    fn toolbar_modes_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-toolbar-persistence.json");
        for (toolbar, word) in [
            (ToolbarBehavior::Always, "always"),
            (ToolbarBehavior::OnHover, "on_hover"),
            (ToolbarBehavior::Hidden, "hidden"),
        ] {
            let mut settings = Settings::default();
            settings.interface.toolbar = toolbar;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface.toolbar, toolbar);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["interface"]["toolbar"],
                word
            );
        }
    }

    #[test]
    fn close_confirm_programs_normalizes_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut settings = Settings::default();
        settings.interface.close_confirm = CloseConfirm::Never;
        settings.interface.close_confirm_programs = vec![
            "  Zaly ".into(),
            String::new(),
            "zaly".into(),
            "Nvim".into(),
        ];
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded.interface.close_confirm, CloseConfirm::Never);
        assert_eq!(loaded.interface.close_confirm_programs, ["zaly", "nvim"]);
    }

    #[test]
    fn background_opacity_defaults_bounds_invalid_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"background_opacity": "invalid"}}),
            json!({"interface": {"background_opacity": null}}),
            json!({"interface": {"background_opacity": true}}),
            json!({"interface": {"background_opacity_cells": "yes"}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.background_opacity, 1.0);
            assert!(!settings.interface.background_opacity_cells);
        }

        // Default opaque values are omitted from workspace.json.
        let encoded = serde_json::to_value(Settings::default()).unwrap();
        assert!(encoded["interface"].get("background_opacity").is_none());
        assert!(
            encoded["interface"]
                .get("background_opacity_cells")
                .is_none()
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rex-opacity.json");
        for (raw, expected, serialized) in [
            (-0.5_f32, 0.0_f32, true),
            (0.0, 0.0, true),
            (0.85, 0.85, true),
            (1.0, 1.0, false),
            (1.5, 1.0, false),
            (f32::NAN, 1.0, false),
            (f32::INFINITY, 1.0, false),
        ] {
            let mut settings = Settings::default();
            settings.interface.background_opacity = raw;
            settings.interface.background_opacity_cells = serialized;
            settings.save(&path).unwrap();
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"].get("background_opacity").is_some(),
                serialized,
                "raw={raw}"
            );
            assert_eq!(
                disk["interface"].get("background_opacity_cells").is_some(),
                serialized,
                "raw={raw}"
            );
            let loaded = Settings::load(&path).unwrap();
            assert!(
                (loaded.interface.background_opacity - expected).abs() < 1e-6,
                "raw={raw}"
            );
            assert_eq!(loaded.interface.background_opacity_cells, serialized);
        }
    }

    #[test]
    fn app_icon_defaults_unknown_partial_and_disk_roundtrip() {
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({"interface": {"app_icon": "shell"}}),
            json!({"interface": {"app_icon": "future_icon"}}),
            json!({"interface": {"app_icon": "Bright"}}),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.interface.app_icon, AppIcon::Shell);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for (choice, serialized) in [
            (AppIcon::Bright, Some("bright")),
            (AppIcon::Twilight, Some("twilight")),
            (AppIcon::Vibe, Some("vibe")),
            (AppIcon::Spookie, Some("spookie")),
            (AppIcon::Shell, None),
        ] {
            let mut settings = Settings::default();
            settings.interface.app_icon = choice;
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().interface, settings.interface);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                disk["interface"].get("app_icon").and_then(|v| v.as_str()),
                serialized
            );
        }
        // Merged saves preserve another window's app_icon when untouched, and clear the key
        // when returning to Shell.
        let mut a = Settings::load(&path).unwrap();
        let mut b = Settings::load(&path).unwrap();
        a.interface.app_icon = AppIcon::Twilight;
        a.save_merged(&path).unwrap();
        b.interface.tab_numbers = true;
        b.save_merged(&path).unwrap();
        let merged = Settings::load(&path).unwrap();
        assert_eq!(merged.interface.app_icon, AppIcon::Twilight);
        assert!(merged.interface.tab_numbers);
        a.interface.app_icon = AppIcon::Shell;
        a.save_merged(&path).unwrap();
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(disk["interface"].get("app_icon").is_none());
    }

    #[test]
    fn sidebar_activity_and_keep_tabs_in_toolbar_default_off_omit_defaults_and_merge() {
        use crate::settings::{ActivityView, TabPosition};
        for value in [
            json!({}),
            json!({"interface": {}}),
            json!({
                "interface": {
                    "keep_tabs_in_toolbar": false,
                    "sidebar_activity": "yes",
                    "activity_grouping": "future",
                    "hide_idle_tabs": 0,
                    "hide_idle_activity": null
                }
            }),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert!(!settings.interface.keep_tabs_in_toolbar);
            assert!(!settings.interface.sidebar_activity);
            assert_eq!(settings.interface.activity_grouping, ActivityView::Priority);
            assert!(!settings.interface.hide_idle_tabs);
            assert!(!settings.interface.hide_idle_activity);
            let encoded = serde_json::to_value(&settings).unwrap();
            for key in [
                "keep_tabs_in_toolbar",
                "sidebar_activity",
                "activity_grouping",
                "hide_idle_tabs",
                "hide_idle_activity",
            ] {
                assert!(encoded["interface"].get(key).is_none(), "{key}");
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        for toolbar_first in [true, false] {
            Settings::default().save(&path).unwrap();
            let mut a = Settings::load(&path).unwrap();
            let mut b = Settings::load(&path).unwrap();
            a.interface.keep_tabs_in_toolbar = true;
            a.interface.sidebar_activity = true;
            a.interface.activity_grouping = ActivityView::Session;
            a.interface.hide_idle_activity = true;
            b.set_tab_position(TabPosition::ByState);
            b.interface.hide_idle_tabs = true;
            if toolbar_first {
                a.save_merged(&path).unwrap();
                b.save_merged(&path).unwrap();
            } else {
                b.save_merged(&path).unwrap();
                a.save_merged(&path).unwrap();
            }
            let saved = Settings::load(&path).unwrap();
            assert!(saved.interface.keep_tabs_in_toolbar);
            assert!(saved.interface.sidebar_activity);
            assert_eq!(saved.interface.activity_grouping, ActivityView::Session);
            assert!(saved.interface.hide_idle_tabs);
            assert!(saved.interface.hide_idle_activity);
            assert_eq!(saved.tab_position(), TabPosition::ByState);
        }
    }
}
