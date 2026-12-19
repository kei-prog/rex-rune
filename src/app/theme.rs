//! The chrome palette's tokens, the kit pinned to them, shared surfaces (chips, glass,
//! cards) and the app's icons.
use rex_rune::chrome_theme::{BUILTINS, PaletteSpec, ResolvedTheme};
use rex_rune::settings::{ChromeTheme, interface::AnimationStyle};
use rune::{Color, El, Icon, Shadow, Spring, SpringPair, TextStyle, Transition};
use rune_kit::{Kit, PaletteFocus, PaletteSeed, SwitchLook};
use std::{
    cell::{Cell, RefCell},
    sync::{Arc, LazyLock, OnceLock},
};

/// sRGB `0xRRGGBB` → linear `Color`.
pub fn rgb(value: u32) -> Color {
    let channel = |shift: u32| rune::color::srgb_decode(((value >> shift) & 0xff) as f32 / 255.);
    Color {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.,
    }
}

/// `a` over `b` at opacity `t`, mixed in sRGB.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    rex_rune::color::over(a, b, t)
}

pub fn tint(a: f32) -> Color {
    palette().tint(a)
}
pub fn scrim() -> Color {
    palette().scrim()
}
pub fn drop_shadow(a: f32) -> Color {
    Color::BLACK.alpha(if palette().dark { a } else { a * 0.235 })
}
pub fn shadow(x: f32, y: f32, blur: f32, color: Color) -> Shadow {
    Shadow {
        x,
        y,
        blur,
        spread: 0.,
        color,
        inset: false,
    }
}

/// One chrome palette: the colour tokens, and the kit pinned to them, built once.
pub struct Palette {
    spec: PaletteSpec,
    kit: OnceLock<Kit>,
    selection_strength: f32,
    pub card_inset: u32,
    pub muted_on_card_inset: u32,
    pub warning_on_tint: u32,
    pub danger_on_tint: u32,
    /// Matching letters use a legible accent at rest and bold INK on the selected row.
    pub match_ink: u32,
    pub match_ink_selected: u32,
    /// The same on a destructive row: `DANGER` on the popover, and `INK` on its selected
    /// tint, as the selected row's label is.
    pub match_danger: u32,
    pub match_danger_selected: u32,
    /// `MUTED` for a sidebar row's second line: nudged toward `INK` where it misses 4.5:1 on
    /// the sidebar, on a hovered row or on the selected row's fill.
    pub muted_on_rail: u32,
    pub surface_rail: u32,
    pub stale_on_rail: u32,
    pub accent_on_list: u32,
    /// Precompute the eight endpoint colours once per surface and palette.
    host_colors: [(u32, [u32; 8]); 8],
    pub surface_track: u32,
    pub surface_active_tab: u32,
    pub surface_header: [u32; 2],
    pub muted_on_track: u32,
    pub muted_on_slot_tab: u32,
    pub warning_on_chip: u32,
    pub danger_on_chip: u32,
    /// The accent as text ("Done") on tab tracks and slot headers.
    pub accent_on_chip: u32,
    pub focus_border: u32,
    pub header_muted_faded: u32,
    pub header_icon_rest: u32,
    pub floating_rim: u32,
    /// `MUTED` for a word on a resting popover row: nudged toward `INK` where it misses 4.5:1
    /// on `POPOVER`.
    pub muted_on_popover: u32,
    /// `MUTED` for a word on a keyboard-selected popover row: nudged toward `INK` where it
    /// misses 4.5:1 on the `SELECTION` fill.
    pub muted_on_selected: u32,
    /// `ACCENT` for the sidebar's active host filter: nudged toward `INK` where it misses
    /// 3:1 as an icon on the filter button's resting or hovered neutral tint.
    pub filter_ink: u32,
}
impl std::ops::Deref for Palette {
    type Target = PaletteSpec;
    fn deref(&self) -> &PaletteSpec {
        &self.spec
    }
}
static PALETTES: LazyLock<Vec<Arc<Palette>>> = LazyLock::new(|| {
    BUILTINS
        .iter()
        .map(|b| Arc::new(Palette::new(b.palette)))
        .collect()
});
pub static MIDNIGHT: LazyLock<Arc<Palette>> = LazyLock::new(|| palette_of(&ChromeTheme::Midnight));
pub(super) fn palette_of(chrome: &ChromeTheme) -> Arc<Palette> {
    let index = BUILTINS
        .iter()
        .position(|b| &b.chrome == chrome)
        .expect("validated built-in chrome ID");
    PALETTES[index].clone()
}
pub fn resolved_palette(id: &ChromeTheme, theme: &ResolvedTheme) -> Arc<Palette> {
    if id.builtin_preset().is_some() {
        palette_of(id)
    } else {
        Arc::new(Palette::new(theme.palette))
    }
}

impl Palette {
    fn new(spec: PaletteSpec) -> Self {
        use rex_rune::color::{over, readable};
        let selection_strength = selection_strength(&spec);
        let selected = over(
            spec.accent,
            spec.popover,
            SELECTION_FILL * selection_strength,
        );
        let overlay = rail_tint(&spec);
        // Every rail is flush. Palettes without a distinct sidebar get a faint tint.
        let rail = if spec.sidebar == spec.ground {
            over(overlay, spec.ground, 0.03)
        } else {
            spec.sidebar
        };
        // The selected row's fill is the weakest ground in light and dark palettes alike.
        let rail_rows = [rail, over(overlay, rail, 0.11)];
        let muted_on_rail = readable_on_all(spec.muted, &rail_rows, spec.ink, overlay, 4.5);
        // Current rows keep muted_on_rail. Stale rows need only rest and hover.
        let stale_on_rail =
            rex_rune::color::soften(muted_on_rail, &[rail, over(overlay, rail, 0.05)], 0.35, 4.5);
        let list_surfaces = [
            rail,
            rail_rows[1],
            over(spec.accent, rail, 0.10),
            spec.popover,
            selected,
        ];
        // A toolbar pill sits inside `chip()`'s track, docked over `ground` or floating over
        // `popover`, at rest, hovered (`0.05`) or active (`0.11`).
        let docked_track = spec
            .surface_raised
            .unwrap_or_else(|| over(overlay, spec.ground, 0.055));
        let float_track = spec
            .surface_raised
            .unwrap_or_else(|| over(overlay, spec.popover, 0.055));
        let surface_track = over(overlay, spec.ground, if spec.dark { 0.04 } else { 0.045 });
        let surface_active_tab = over(overlay, surface_track, 0.10);
        let surface_header = [0.02, 0.045].map(|a| over(overlay, spec.card, a));
        let track = [
            surface_track,
            over(overlay, surface_track, 0.09),
            surface_active_tab,
            spec.ground,
            spec.popover,
            docked_track,
            float_track,
            over(overlay, docked_track, 0.08),
            over(overlay, float_track, 0.08),
        ];
        let headers = [
            surface_header[0],
            surface_header[1],
            over(overlay, surface_header[0], 0.08),
            over(overlay, surface_header[1], 0.08),
            surface_active_tab,
        ];
        // A floating header lets a little of the terminal through. Check the
        // brightest possible backdrop on dark chrome and the darkest on light.
        let pane_surfaces = [
            spec.card,
            spec.popover,
            spec.ground,
            surface_header[0],
            surface_header[1],
            over(
                spec.popover,
                if spec.dark { 0xffffff } else { 0 },
                if spec.dark { 0.96 } else { 0.98 },
            ),
        ];
        let on_header =
            |color, floor| readable_on_all(color, &pane_surfaces, spec.ink, overlay, floor);
        let readable_chip = |tone| {
            let mut surfaces = track.to_vec();
            surfaces.extend(headers);
            surfaces.extend(list_surfaces);
            for bg in pane_surfaces {
                let rest = over(tone, bg, 0.12);
                surfaces.extend([rest, over(tone, bg, 0.18), over(tone, rest, 0.08)]);
            }
            rex_rune::color::readable_tone(tone, &surfaces, spec.dark, 4.55)
        };
        let accent_on_chip = {
            let mut surfaces = track.to_vec();
            surfaces.extend(headers);
            rex_rune::color::readable_tone(spec.accent, &surfaces, spec.dark, 4.55)
        };
        let card_inset = over(overlay, spec.popover, if spec.dark { 0.04 } else { 0.045 });
        // Status chips and buttons share their ink. Include the hover and pressed fills
        // and the extra layer of a Settings card, not just the bare popover.
        let on_tint = |tone| {
            let backgrounds = [spec.card, spec.popover, card_inset];
            let fills = backgrounds.map(|bg| {
                [
                    bg,
                    over(tone, bg, 0.12),
                    over(tone, bg, 0.16),
                    over(tone, bg, 0.18),
                    over(tone, bg, 0.20),
                ]
            });
            rex_rune::color::readable_tone(tone, fills.as_flattened(), spec.dark, 4.55)
        };
        let muted_on_popover = readable(spec.muted, spec.popover, spec.ink, 4.5);
        let muted_on_selected = readable(spec.muted, selected, spec.ink, 4.5);
        // The filter button's active neutral tint sits on the rail (resting 10%, hover 11%);
        // an icon needs 3:1 on both.
        let filter_surfaces = [over(overlay, rail, 0.10), over(overlay, rail, 0.11)];
        let filter_ink = readable_on_all(spec.accent, &filter_surfaces, spec.ink, overlay, 3.);
        Self {
            selection_strength,
            card_inset,
            muted_on_card_inset: readable_on_all(
                spec.muted,
                // Downloads and prompt input wells use 4.5% even on dark palettes.
                &[spec.popover, card_inset, over(overlay, spec.popover, 0.045)],
                spec.ink,
                overlay,
                4.55,
            ),
            warning_on_tint: on_tint(spec.warning),
            danger_on_tint: on_tint(spec.danger),
            muted_on_rail,
            surface_rail: rail,
            stale_on_rail,
            accent_on_list: readable_on_all(spec.accent, &list_surfaces, spec.ink, overlay, 4.55),
            host_colors: [
                rail,
                surface_track,
                spec.ground,
                spec.popover,
                surface_active_tab,
                surface_header[0],
                surface_header[1],
                selected,
            ]
            .map(|bg| (bg, rex_rune::color::host_glyph_colors(bg, spec.dark))),
            surface_track,
            surface_active_tab,
            surface_header,
            muted_on_track: readable_on_all(spec.muted, &track, spec.ink, overlay, 4.55),
            muted_on_slot_tab: readable_on_all(spec.muted, &headers, spec.ink, overlay, 4.55),
            warning_on_chip: readable_chip(spec.warning),
            danger_on_chip: readable_chip(spec.danger),
            accent_on_chip,
            focus_border: {
                let mut surfaces = pane_surfaces.to_vec();
                surfaces.extend([card_inset, over(overlay, spec.popover, 0.10)]);
                readable_on_all(spec.accent, &surfaces, spec.ink, overlay, 3.05)
            },
            header_muted_faded: on_header(over(spec.muted, spec.card, 0.85), 4.55),
            header_icon_rest: on_header(over(spec.muted, spec.card, 0.70), 3.1),
            floating_rim: on_header(
                spec.border_strong
                    .unwrap_or_else(|| over(overlay, spec.card, 0.16)),
                3.05,
            ),
            muted_on_popover,
            muted_on_selected,
            filter_ink,
            match_ink: readable(spec.accent, spec.popover, spec.ink, 4.55),
            match_ink_selected: spec.ink,
            match_danger: readable(spec.danger, spec.popover, spec.ink, 4.55),
            match_danger_selected: spec.ink,
            spec,
            kit: OnceLock::new(),
        }
    }
}
thread_local! {
    static ACTIVE: RefCell<Arc<Palette>> = RefCell::new(MIDNIGHT.clone());
    static ANIMATION: Cell<AnimationStyle> = const { Cell::new(AnimationStyle::Snappy) };
    static SEE_THROUGH: Cell<bool> = const { Cell::new(false) };
}
/// Whether the window's background is drawn translucent (Background opacity), as the view
/// last set it, for surfaces drawn with no `Workspace` at hand ([`chip`]).
pub fn set_see_through(on: bool) {
    SEE_THROUGH.set(on);
}
/// An opaque surface's `fill` under a translucent window: an inert child that replaces the
/// colour beneath and keeps its opacity (`SrcAtop`), so the surface is exactly as see-through
/// as the window, with no second fill stacked on the first. Add it before the element's other
/// children, which then draw over it as usual. `inset` keeps it inside a border of that
/// width, which stays opaque.
pub fn see_through(fill: u32, radius: f32, inset: f32) -> El {
    rune::el()
        .pin(Some(inset), Some(inset), Some(inset), Some(inset))
        .radius((radius - inset).max(0.))
        .continuous_corners()
        .fill(rgb(fill))
        .blend_mode(rune::BlendMode::SrcAtop)
        .inert()
}
pub fn palette() -> Arc<Palette> {
    ACTIVE.with_borrow(Arc::clone)
}
pub fn set_palette(p: Arc<Palette>) {
    ACTIVE.replace(p);
}
pub fn native_scheme(follow_system: bool, palette: &PaletteSpec) -> rune::ColorScheme {
    if follow_system {
        rune::ColorScheme::System
    } else if palette.dark {
        rune::ColorScheme::Dark
    } else {
        rune::ColorScheme::Light
    }
}
pub fn ground() -> u32 {
    palette().ground
}
pub fn card() -> u32 {
    palette().card
}
pub fn popover() -> u32 {
    palette().popover
}
pub fn ink() -> u32 {
    palette().ink
}
pub fn muted() -> u32 {
    palette().muted
}
pub fn muted_on_rail() -> u32 {
    palette().muted_on_rail
}
pub fn muted_on_popover() -> u32 {
    palette().muted_on_popover
}

/// Destructive labels and validation errors share the match ink on a bare popover.
pub fn danger_on_popover() -> u32 {
    palette().match_danger
}
pub fn muted_on_card_inset() -> u32 {
    palette().muted_on_card_inset
}
pub fn warning_on_tint() -> u32 {
    palette().warning_on_tint
}
pub fn danger_on_tint() -> u32 {
    palette().danger_on_tint
}
pub fn muted_on_selected() -> u32 {
    palette().muted_on_selected
}
pub fn filter_ink() -> u32 {
    palette().filter_ink
}

fn readable_on_all(ink: u32, surfaces: &[u32], toward: u32, extreme: u32, floor: f32) -> u32 {
    let meets = |c: u32| {
        surfaces
            .iter()
            .all(|&bg| rex_rune::color::contrast(c, bg) >= floor)
    };
    (0..=32)
        .map(|i| rex_rune::color::blend(ink, toward, i as f32 / 32.))
        .find(|&c| meets(c))
        .or_else(|| {
            (1..=32)
                .map(|i| rex_rune::color::blend(toward, extreme, i as f32 / 32.))
                .find(|&c| meets(c))
        })
        .unwrap_or(extreme)
}
pub fn accent() -> u32 {
    palette().accent
}
pub fn accent2() -> u32 {
    palette().accent2
}
pub fn warning() -> u32 {
    palette().warning
}
pub fn danger() -> u32 {
    palette().danger
}
pub fn on_accent() -> u32 {
    palette().on_accent
}

/// How much of its tone the `SELECTION` fill is.
pub const SELECTION_FILL: f32 = 0.16;

/// Keep small text readable even on a keycap stacked over the selected row.
/// Compute this once per palette, keeping the normal wash wherever it fits.
fn selection_strength(p: &PaletteSpec) -> f32 {
    use rex_rune::color::{contrast, over};
    let overlay = if p.dark { 0xffffff } else { p.ink };
    (0..=20)
        .rev()
        .map(|n| n as f32 / 20.)
        .find(|&a| {
            [p.accent, p.danger].into_iter().all(|tone| {
                contrast(
                    p.ink,
                    over(
                        overlay,
                        over(tone, p.popover, SELECTION_FILL * a),
                        KEYCAP_LIT * a,
                    ),
                ) >= 4.55
            })
        })
        .unwrap_or(0.)
}

/// `SELECTION`, the keyboard-selected row of a list, as (fill, outline): a tint of `ACCENT`
/// under a 1 pt outline in it, so selection is never fill alone and never reads as a hover. A
/// destructive row tints in `DANGER` instead. Text on it is `INK`.
pub fn selection(destructive: bool) -> (Color, Color) {
    let tone = rgb(if destructive { danger() } else { accent() });
    (
        tone.alpha(SELECTION_FILL * palette().selection_strength),
        tone,
    )
}

/// Terminal search marks, drawn over the cells as the selection is: every match is a tint of
/// `ACCENT` at `SEARCH_MATCH` under a 1 pt outline in it at `SEARCH_OUTLINE`, and the selected
/// one is `ACCENT` at `SEARCH_CURRENT` with its text in `ON_ACCENT`. The tint is light because
/// a match keeps the terminal's own text colour, dim ones included: the outline is what marks
/// it.
pub const SEARCH_MATCH: f32 = 0.18;
pub const SEARCH_OUTLINE: f32 = 1.;
pub const SEARCH_CURRENT: f32 = 1.;
pub const SEARCH_RADIUS: f32 = 2.5;

/// Resting keycap opacity and the maximum opacity on a selected row.
pub const KEYCAP_FILL: f32 = 0.07;
const KEYCAP_LIT: f32 = 0.12;
pub fn keycap_alpha(lit: bool) -> f32 {
    if lit {
        KEYCAP_LIT * palette().selection_strength
    } else {
        KEYCAP_FILL
    }
}

/// A keycap's text: halfway from `MUTED` to `INK`, so that 10.5 pt keys meet 4.5:1 on their
/// chip in every palette. `MUTED` alone does not on the lighter popovers.
pub fn keycap_ink() -> u32 {
    mix(ink(), muted(), 0.5)
}

pub const TOOLBAR: f32 = 40.;
pub const GUTTER: f32 = 6.;
pub const PANE_MARGIN: f32 = 6.;
pub const MARGIN: f32 = 10.;
pub const CARD_RADIUS: f32 = 12.;
pub const CARD_HEADER: f32 = 28.;
pub const TILE_HEADER: f32 = 26.;

/// Set alongside the palette on each view build. Rune handles Off and desktop reduced
/// motion for the entire window, including controls with their own springs.
pub fn set_animation(style: AnimationStyle) {
    ANIMATION.set(style);
}

pub fn chrome_motion() -> Spring {
    match ANIMATION.get() {
        AnimationStyle::Natural => Spring {
            duration: 0.30,
            bounce: 0.,
        },
        AnimationStyle::Snappy | AnimationStyle::Off => Spring {
            duration: 0.22,
            bounce: 0.,
        },
    }
}

pub fn chrome_pair() -> SpringPair {
    let spring = chrome_motion();
    SpringPair::new(spring, spring)
}

pub fn pop_motion() -> Spring {
    match ANIMATION.get() {
        AnimationStyle::Natural => Spring {
            duration: 0.34,
            bounce: 0.10,
        },
        AnimationStyle::Snappy | AnimationStyle::Off => Spring {
            duration: 0.26,
            bounce: 0.08,
        },
    }
}

/// For things that must not move (terminal content). Only `Spring::NONE` lands at once.
pub const STILL: Spring = Spring::NONE;

/// A sliding highlight's own entrance and exit: none, so one highlight shows even when its
/// matched partner isn't mounted (Reduce Motion, a row scrolled in).
pub fn no_presence() -> Transition {
    Transition::none()
}

/// Reveal controls in place. On dismissal the space is immediately reused by a pane.
pub fn fade_in() -> Transition {
    Transition::opacity().springs(SpringPair::new(chrome_motion(), STILL))
}

/// A popover's entrance from its anchor: a little scale and a fade on a gentle spring.
pub fn pop_in() -> Transition {
    Transition::scale(0.97).springs(SpringPair::new(
        pop_motion(),
        Spring {
            duration: 0.18,
            bounce: 0.,
        },
    ))
}

/// The colour `tint` lays over a surface: white on dark chrome, `INK` on light.
fn rail_tint(spec: &PaletteSpec) -> u32 {
    if spec.dark { 0xffffff } else { spec.ink }
}

impl Palette {
    fn tint(&self, a: f32) -> Color {
        (if self.dark {
            Color::WHITE
        } else {
            rgb(self.ink)
        })
        .alpha(a)
    }
    fn strong_border(&self) -> Color {
        self.border_strong
            .map_or_else(|| self.tint(if self.dark { 0.13 } else { 0.18 }), rgb)
    }
    fn scrim(&self) -> Color {
        Color::BLACK.alpha(if self.dark { 0.5 } else { 0.32 })
    }
    /// This palette's kit, pinned once and shared by every view.
    pub fn kit(&self) -> &Kit {
        let p = self;
        p.kit.get_or_init(|| {
            let mut k = Kit::from_palette_focus(
                PaletteSeed {
                    bg: rgb(p.ground),
                    fg: rgb(p.ink),
                    accent: rgb(p.accent),
                },
                PaletteFocus::Custom(rgb(p.focus_border)),
            );
            k.dark = p.dark;
            let c = &mut k.c;
            (c.page, c.bg_base, c.surface_base) = (rgb(p.ground), rgb(p.ground), rgb(p.ground));
            c.bg_deep = rgb(p.card);
            for slot in [
                &mut c.layer_01,
                &mut c.layer_02,
                &mut c.surface_raised,
                &mut c.surface_raised_base,
                &mut c.surface_float,
            ] {
                *slot = rgb(p.popover);
            }
            (c.hover, c.surface_hover, c.surface_raised_hover) =
                (p.tint(0.07), p.tint(0.07), p.tint(0.07));
            c.pressed = p.tint(0.11);
            (c.border_base, c.border_muted, c.border_weak) =
                (p.tint(0.12), p.tint(0.08), p.tint(0.06));
            (c.border_strong, c.border_hover) = (p.tint(0.2), p.tint(0.2));
            c.border_focus = rgb(p.focus_border);
            c.bg_accent = rgb(p.accent);
            c.layer_03 = p.tint(if p.dark { 0.10 } else { 0.09 });
            c.layer_04 = rgb(mix(
                rail_tint(p),
                p.popover,
                if p.dark { 0.16 } else { 0.14 },
            ));
            c.knob = if p.dark { rgb(p.ink) } else { Color::WHITE };
            c.knob_on = rgb(p.on_accent);
            k.metrics.switch_look = Some(SwitchLook {
                sheen: false,
                knob_depth: false,
                track_border: 1.,
                track_border_off: p.strong_border(),
                track_border_on: c.bg_accent,
            });
            (c.text_base, c.text_strong, c.icon_base) = (rgb(p.ink), rgb(p.ink), rgb(p.ink));
            for slot in [
                &mut c.text_muted,
                &mut c.text_faint,
                &mut c.text_weak,
                &mut c.icon_muted,
                &mut c.icon_faint,
                &mut c.icon_weaker,
            ] {
                *slot = rgb(p.muted);
            }
            (c.text_accent, c.icon_accent) = (rgb(p.accent), rgb(p.accent));
            c.success.fg = rgb(p.live);
            c.warning.fg = rgb(p.warning);
            c.danger.fg = rgb(p.danger);
            c.scrim = p.scrim();
            c.submit_fg = rgb(p.on_accent);
            c.submit_icon = rgb(p.on_accent);
            k.radius.sm = 8.;
            k.radius.md = 10.;
            k
        })
    }
}

pub fn ui(size: f32) -> TextStyle {
    TextStyle::new(size, 450.)
}
pub fn medium(size: f32) -> TextStyle {
    TextStyle::new(size, 560.)
}
pub fn strong(size: f32) -> TextStyle {
    TextStyle::new(size, 620.)
}
/// Small capitals for group labels.
pub fn label_caps() -> TextStyle {
    TextStyle::new(10.5, 650.).tracking(0.6)
}
/// Code-like values in chrome (paths, commits, endpoints, ids, commands): the terminal's font
/// stack, which ends in the bundled IBM Plex Mono.
pub fn mono(size: f32) -> TextStyle {
    TextStyle::new(size, 450.).mono()
}

/// A glassy pill every control in the bar sits on. A theme's opaque raised colour gives way
/// to the glass tint under a translucent window, so the chip is as see-through as its bar.
pub fn chip(e: El) -> El {
    let p = palette();
    let raised = p.surface_raised.filter(|_| !SEE_THROUGH.get());
    e.fill(raised.map_or_else(|| tint(0.055), rgb))
        .border(1., p.border_strong.map_or_else(|| tint(0.13), rgb))
        .radius(8.)
        .continuous_corners()
}

pub fn border_subtle() -> Color {
    let p = palette();
    p.border_subtle
        .map_or_else(|| p.tint(if p.dark { 0.08 } else { 0.11 }), rgb)
}

pub fn border_strong() -> Color {
    palette().strong_border()
}

pub fn chip_ink(tone: u32) -> u32 {
    let p = palette();
    if tone == p.warning {
        p.warning_on_chip
    } else if tone == p.danger {
        p.danger_on_chip
    } else if tone == p.accent {
        p.accent_on_chip
    } else {
        tone
    }
}

/// Activity words share their semantic colour on the rail and in the two lists.
pub fn activity_ink(tone: u32, secondary: u32) -> u32 {
    if tone == muted() {
        secondary
    } else if tone == accent() {
        palette().accent_on_list
    } else {
        chip_ink(tone)
    }
}

/// The shape distinguishes a local socket from a remote server. Hue distinguishes
/// machines even when two endpoints hash to the same colour.
pub fn host_glyph(
    s: &super::workspace::Workspace,
    key: String,
    endpoint: &str,
    surface: u32,
) -> El {
    let p = palette();
    let hosts = &s.settings.hosts;
    let color = if hosts.len() < 2 {
        p.muted_on_track
    } else {
        let index =
            rex_rune::color::host_glyph_index(endpoint, hosts.iter().map(|h| h.endpoint.as_str()));
        p.host_colors
            .iter()
            .find(|(bg, _)| *bg == surface)
            .map_or(p.muted_on_track, |(_, colors)| colors[index])
    };
    let icon = if endpoint.starts_with("unix://") {
        &MONITOR
    } else {
        &SERVER
    };
    super::widgets::glyph(icon, 13., rgb(color))
        .key(key)
        .inert()
}

/// The outline of a workspace drop zone: the accent where it keeps 3:1 on everything the
/// zone is drawn over (a slot's card, its own 12% accent fill, the window's ground), ink
/// where it does not.
pub fn drop_cue_border() -> u32 {
    use rex_rune::color::{contrast, over};
    let p = palette();
    let surfaces = [p.card, over(p.accent, p.card, 0.12), p.ground];
    if surfaces.iter().all(|&s| contrast(p.accent, s) >= 3.) {
        p.accent
    } else {
        p.ink
    }
}

/// The canvas and accent preview shared by the picker and its Settings control.
pub fn swatch(p: &PaletteSpec) -> El {
    swatch_pair(p.ground, p.accent)
}

pub(super) fn swatch_pair(background: u32, accent: u32) -> El {
    rune::row()
        .key("theme-swatch")
        .size(24., 14.)
        .clip_rounded(4.)
        .child(rune::el().size(12., 14.).fill(rgb(background)))
        .child(rune::el().size(12., 14.).fill(rgb(accent)))
        .child(
            rune::el()
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .radius(4.)
                .border(1., tint(0.26)),
        )
}

pub fn glass(e: El, radius: f32, blur: bool) -> El {
    let p = palette();
    let e = e
        .fill(rgb(p.popover).alpha(if p.dark { 0.97 } else { 0.99 }))
        .border(1., p.strong_border())
        .radius(radius)
        .continuous_corners()
        .box_shadow(shadow(
            0.,
            10.,
            26.,
            Color::BLACK.alpha(if p.dark { 0.42 } else { 0.14 }),
        ));
    if blur { e.backdrop_blur(22.) } else { e }
}

macro_rules! icon {
    ($name:ident, $id:literal, $($el:literal),+) => {
        pub static $name: Icon = Icon {
            name: $id,
            view: 20.0,
            body: concat!($("<", $el, r#" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#),+),
        };
    };
}
icon!(
    TERMINAL,
    "rex-terminal",
    r#"path d="m4 6 4 4-4 4""#,
    r#"path d="M10.5 14.5h5.5""#
);
icon!(
    WAITING,
    "rex-waiting",
    r#"path d="M8.6 3.6a1.6 1.6 0 0 1 2.8 0l6.4 11.2a1.6 1.6 0 0 1-1.4 2.4H3.6a1.6 1.6 0 0 1-1.4-2.4Z""#,
    r#"path d="M10 7.4v4m0 2.5v.1""#
);
icon!(
    ERROR,
    "rex-error",
    r#"circle cx="10" cy="10" r="8""#,
    r#"path d="M10 5.8v5.3m0 2.8v.1""#
);
icon!(CHEVRON, "rex-chevron", r#"path d="m6 8.25 4 4 4-4""#);
// The find bar's steps sit beside the close cross.
icon!(STEP_UP, "rex-step-up", r#"path d="m6 12 4-4 4 4""#);
icon!(STEP_DOWN, "rex-step-down", r#"path d="m6 8 4 4 4-4""#);
icon!(RIGHT, "rex-right", r#"path d="m8.5 6.5 3.5 3.5-3.5 3.5""#);
icon!(LEFT, "rex-left", r#"path d="m11.5 6.5-3.5 3.5 3.5 3.5""#);
icon!(CHECK, "rex-check", r#"path d="m5.5 10.5 3 3 6-7""#);
icon!(
    PLUS,
    "rex-plus",
    r#"path d="M10 4.5v11""#,
    r#"path d="M4.5 10h11""#
);
icon!(
    CLOSE,
    "rex-close",
    r#"path d="m5.75 5.75 8.5 8.5""#,
    r#"path d="m14.25 5.75-8.5 8.5""#
);
// Inside a slot the pane's Close needs a different silhouette from Close slot.
icon!(
    CLOSE_PANE,
    "rex-close-pane",
    r#"rect x="3" y="4" width="14" height="12" rx="2""#,
    r#"path d="m7.75 7.75 4.5 4.5m0-4.5-4.5 4.5""#
);
// The window's own buttons, beside Close where the desktop's layout names them.
icon!(
    WINDOW_MINIMIZE,
    "rex-window-minimize",
    r#"path d="M5.75 14.25h8.5""#
);
icon!(
    WINDOW_MAXIMIZE,
    "rex-window-maximize",
    r#"rect x="5.75" y="5.75" width="8.5" height="8.5" rx="1.25""#
);
// A maximized window's: the window in front and the edge of the one behind it.
icon!(
    WINDOW_RESTORE,
    "rex-window-restore",
    r#"rect x="5.75" y="8.25" width="6" height="6" rx="1.25""#,
    r#"path d="M8.25 6.25A1.25 1.25 0 0 1 9.5 5.75H13A1.25 1.25 0 0 1 14.25 7v3.5a1.25 1.25 0 0 1-.5 1""#
);
icon!(
    PENCIL,
    "rex-pencil",
    r#"path d="M12.5 5.5 14.5 7.5 8 14l-2.75.75L6 12z""#
);
icon!(
    SEARCH,
    "rex-search",
    r#"circle cx="9" cy="9" r="5""#,
    r#"path d="m13 13 3.5 3.5""#
);
icon!(
    EYE,
    "rex-eye",
    r#"path d="M2.25 10Q10 2.5 17.75 10Q10 17.5 2.25 10Z""#,
    r#"circle cx="10" cy="10" r="2.5""#
);
// A funnel: the sidebar's host filter, narrowing the list.
icon!(
    FILTER,
    "rex-filter",
    r#"path d="M4 6h12""#,
    r#"path d="M6.5 10h7""#,
    r#"path d="M8.5 14h3""#
);
// Insert path's field: a path on the terminal's machine, not a search.
icon!(
    FOLDER,
    "rex-folder",
    r#"path d="M3.5 6.5A1.5 1.5 0 0 1 5 5h3l1.75 2H15a1.5 1.5 0 0 1 1.5 1.5V14a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 14z""#
);
icon!(
    COMMAND,
    "rex-command",
    r#"path d="M12.5 5v10a2.5 2.5 0 1 0 2.5-2.5H5a2.5 2.5 0 1 0 2.5 2.5V5a2.5 2.5 0 1 0-2.5 2.5h10a2.5 2.5 0 1 0-2.5-2.5""#
);
// A gear: eight teeth around a hub. Sliders read as view options, not Settings.
icon!(
    SETTINGS,
    "rex-settings",
    r#"path d="M8.69 4.55L9.02 2.56A7.5 7.5 0 0 1 10.98 2.56L11.31 4.55A5.6 5.6 0 0 1 12.93 5.23L14.57 4.05A7.5 7.5 0 0 1 15.95 5.43L14.77 7.07A5.6 5.6 0 0 1 15.45 8.69L17.44 9.02A7.5 7.5 0 0 1 17.44 10.98L15.45 11.31A5.6 5.6 0 0 1 14.77 12.93L15.95 14.57A7.5 7.5 0 0 1 14.57 15.95L12.93 14.77A5.6 5.6 0 0 1 11.31 15.45L10.98 17.44A7.5 7.5 0 0 1 9.02 17.44L8.69 15.45A5.6 5.6 0 0 1 7.07 14.77L5.43 15.95A7.5 7.5 0 0 1 4.05 14.57L5.23 12.93A5.6 5.6 0 0 1 4.55 11.31L2.56 10.98A7.5 7.5 0 0 1 2.56 9.02L4.55 8.69A5.6 5.6 0 0 1 5.23 7.07L4.05 5.43A7.5 7.5 0 0 1 5.43 4.05L7.07 5.23A5.6 5.6 0 0 1 8.69 4.55Z""#,
    r#"circle cx="10" cy="10" r="2.4""#
);
icon!(
    MONITOR,
    "rex-monitor",
    r#"rect x="3" y="4" width="14" height="9.5" rx="2""#,
    r#"path d="M10 13.5v3""#,
    r#"path d="M7 16.5h6""#
);
icon!(
    SERVER,
    "rex-server",
    r#"rect x="3.5" y="4" width="13" height="5" rx="1.5""#,
    r#"rect x="3.5" y="11" width="13" height="5" rx="1.5""#,
    r#"path d="M6.5 6.5h.01""#,
    r#"path d="M6.5 13.5h.01""#
);
// Add host's groups: the machines of a tailnet, and the ones that are away.
icon!(
    NETWORK,
    "rex-network",
    r#"circle cx="10" cy="5" r="2""#,
    r#"circle cx="4.75" cy="14.5" r="2""#,
    r#"circle cx="15.25" cy="14.5" r="2""#,
    r#"path d="m9 6.75-3.25 6""#,
    r#"path d="m11 6.75 3.25 6""#,
    r#"path d="M6.75 14.5h6.5""#
);
icon!(
    MOON,
    "rex-moon",
    r#"path d="M16 11.75A6.5 6.5 0 1 1 8.25 4 5.25 5.25 0 0 0 16 11.75Z""#
);
icon!(
    SIDEBAR,
    "rex-sidebar",
    r#"rect x="3" y="4" width="14" height="12" rx="3""#,
    r#"path d="M8 4v12""#
);
// The pane header's actions: a pane cut in two side by side, cut in two one over the other,
// floated over another pane, grown to its tab's corners, and brought back from them.
icon!(
    SPLIT_RIGHT,
    "rex-split-right",
    r#"rect x="3" y="4.5" width="14" height="11" rx="2""#,
    r#"path d="M10 4.5v11""#
);
icon!(
    SPLIT_DOWN,
    "rex-split-down",
    r#"rect x="3" y="4.5" width="14" height="11" rx="2""#,
    r#"path d="M3 10h14""#
);
icon!(
    FLOAT_PANE,
    "rex-float-pane",
    r#"path d="M6.5 12.5h-2a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2v1.5""#,
    r#"rect x="6.5" y="7.5" width="11" height="8.5" rx="2""#
);
icon!(
    ZOOM,
    "rex-zoom",
    r#"path d="M8.5 4.5h-4v4""#,
    r#"path d="m4.5 4.5 4.25 4.25""#,
    r#"path d="M11.5 15.5h4v-4""#,
    r#"path d="m15.5 15.5-4.25-4.25""#
);
icon!(
    RESTORE,
    "rex-restore",
    r#"path d="M7.75 3.75v4h-4""#,
    r#"path d="m7.75 7.75-4-4""#,
    r#"path d="M12.25 16.25v-4h4""#,
    r#"path d="m12.25 12.25 4 4""#
);
icon!(
    WORKSPACE_GRID,
    "rex-workspace-grid",
    r#"rect x="3" y="4" width="14" height="12" rx="2.5""#,
    r#"path d="M9.5 4v12M9.5 10H17""#
);
icon!(
    MORE,
    "rex-more",
    r#"circle cx="4.5" cy="10" r="0.7""#,
    r#"circle cx="10" cy="10" r="0.7""#,
    r#"circle cx="15.5" cy="10" r="0.7""#
);
icon!(MINUS, "rex-minus", r#"path d="M6 10h8""#);
// A popup button's badge: the value opens a list.
icon!(
    UPDOWN,
    "rex-updown",
    r#"path d="m7 8 3-3 3 3""#,
    r#"path d="m7 12 3 3 3-3""#
);
// Pane density: cards with gaps, or panes that share their borders.
icon!(
    PANES_APART,
    "rex-panes-apart",
    r#"rect x="3.5" y="4.5" width="5.5" height="11" rx="1.5""#,
    r#"rect x="11" y="4.5" width="5.5" height="11" rx="1.5""#
);
icon!(
    PANES_JOINED,
    "rex-panes-joined",
    r#"rect x="3.5" y="4.5" width="13" height="11" rx="1.5""#,
    r#"path d="M10 4.5v11""#
);
// Tab position: a strip along the top (the sidebar position uses `SIDEBAR`).
icon!(
    TABS_TOP,
    "rex-tabs-top",
    r#"rect x="3" y="4" width="14" height="12" rx="3""#,
    r#"path d="M3 8h14""#
);
icon!(
    BY_STATE,
    "rex-by-state",
    r#"path d="M4 5.5h12""#,
    r#"path d="M4 10h8""#,
    r#"path d="M4 14.5h4""#
);
// A muted tab: a bell with a stroke through it.
icon!(
    BELL_OFF,
    "rex-bell-off",
    r#"path d="M7.6 5.2A4 4 0 0 1 14 8.5c0 1.6.3 2.8.8 3.7""#,
    r#"path d="M6.2 7.2A4 4 0 0 0 6 8.5c0 2.6-.9 3.9-1.75 4.75h9.25""#,
    r#"path d="M8.75 16h2.5""#,
    r#"path d="m4 4 12 12""#
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_keeps_its_token_values() {
        let p = &MIDNIGHT;
        assert_eq!(
            [
                p.ground,
                p.card,
                p.popover,
                p.ink,
                p.muted,
                p.accent,
                p.accent2,
                p.live,
                p.warning,
                p.danger,
                p.on_accent,
                p.terminal_selection,
            ],
            [
                0x001528, 0x001528, 0x0d1524, 0xe8eef6, 0x93a3b8, 0x7cc4ff, 0xa78bfa, 0x5eead4,
                0xf5d48a, 0xff8a8a, 0x061220, 0x2f4a6e,
            ]
        );
        assert_eq!(palette().kit().c.page, rgb(0x001528));
        assert_eq!(palette().kit().c.text_muted, rgb(0x93a3b8));
    }

    use rex_rune::color::{contrast, over};

    /// Hue in degrees.
    fn hue(c: u32) -> f64 {
        let [r, g, b] = [16, 8, 0].map(|shift| ((c >> shift) & 0xff) as f64 / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d == 0. {
            0.
        } else if max == r {
            ((g - b) / d).rem_euclid(6.)
        } else if max == g {
            (b - r) / d + 2.
        } else {
            (r - g) / d + 4.
        };
        h * 60.
    }

    #[test]
    fn raw_light_warning_ink_and_colliding_host_hues_need_correction() {
        use rex_rune::color::host_glyph_index;
        assert!(contrast(0xa45b09, 0xe6dfd8) < 4.5);
        assert!(contrast(0xa45b09, 0xe6e8ee) < 4.5);
        let hosts: Vec<_> = (0..)
            .map(|n| format!("ssh://host-{n}"))
            .filter(|h| host_glyph_index(h, std::iter::empty()) == 1)
            .take(8)
            .collect();
        let indices: std::collections::HashSet<_> = hosts
            .iter()
            .map(|h| host_glyph_index(h, hosts.iter().map(String::as_str)))
            .collect();
        assert_eq!(indices.len(), 8);
    }

    fn assert_settings(p: &Palette, name: &str) {
        for fg in [p.muted_on_popover, p.match_danger] {
            assert!(
                contrast(fg, p.popover) >= 4.5,
                "{name}: popover text {fg:06x}"
            );
        }
        let overlay = if p.dark { 0xffffff } else { p.ink };
        let inset = over(overlay, p.popover, if p.dark { 0.04 } else { 0.045 });
        assert_eq!(p.card_inset, inset);
        assert_eq!(p.match_ink_selected, p.ink);
        let selected = over(p.accent, p.popover, 0.16 * p.selection_strength);
        assert!(
            contrast(p.muted_on_selected, selected) >= 4.5,
            "{name}: selected"
        );
        for bg in [
            p.popover,
            inset,
            over(overlay, p.popover, 0.04),
            over(overlay, p.popover, 0.045),
        ] {
            assert!(
                contrast(p.muted_on_card_inset, bg) >= 4.5,
                "{name}: card text"
            );
        }
        for bg in [
            p.ground,
            p.card,
            p.popover,
            inset,
            over(overlay, p.popover, 0.10),
        ] {
            assert!(contrast(p.focus_border, bg) >= 3., "{name}: focus ring");
        }
        for bg in [p.card, p.popover, inset] {
            for alpha in [0., 0.12, 0.16, 0.18, 0.20] {
                for (tone, fg) in [(p.warning, p.warning_on_tint), (p.danger, p.danger_on_tint)] {
                    assert!(
                        contrast(fg, over(tone, bg, alpha)) >= 4.5,
                        "{name}: {fg:06x} on {tone:06x} at {alpha}"
                    );
                }
            }
        }
        let k = p.kit();
        let look = k.metrics.switch_look.unwrap();
        assert!(!look.sheen && !look.knob_depth);
        assert_eq!(look.track_border, 1.);
        assert_eq!(look.track_border_off, p.strong_border());
        assert_eq!(
            k.c.layer_04,
            rgb(over(overlay, p.popover, if p.dark { 0.16 } else { 0.14 }))
        );
        assert_eq!(k.c.knob, if p.dark { rgb(p.ink) } else { Color::WHITE });
        assert_eq!(k.c.knob_on, rgb(p.on_accent));
        assert_eq!(k.c.bg_accent, rgb(p.accent));
        assert_eq!(k.c.border_focus, rgb(p.focus_border));
    }

    #[test]
    fn settings_controls_follow_ghostty_colours() {
        use rex_rune::chrome_theme::derive::derive_from_terminal;
        for id in ["s2-dark", "catppuccin_latte"] {
            let terminal = ChromeTheme::from_id(id).preset().theme();
            let spec = derive_from_terminal(&terminal, &Default::default());
            assert_settings(&Palette::new(spec), id);
        }
    }

    #[test]
    fn rail_and_activity_ink_read_on_builtin_and_ghostty_surfaces() {
        let check = |p: &Palette| {
            let rail = p.surface_rail;
            let neutral = rail_tint(p);
            let selected = over(p.accent, p.popover, SELECTION_FILL * p.selection_strength);
            let readable = |fg, bg| {
                assert!(contrast(fg, bg) >= 4.5, "{fg:06x} on {bg:06x}");
            };
            readable(p.muted_on_popover, p.popover);
            readable(p.muted_on_selected, selected);
            for alpha in [0.0, 0.05, 0.10, 0.11] {
                let bg = over(neutral, rail, alpha);
                readable(p.muted_on_rail, bg);
                if alpha <= 0.05 {
                    readable(p.stale_on_rail, bg);
                    assert!(contrast(p.stale_on_rail, bg) <= contrast(p.muted_on_rail, bg));
                }
                assert!(contrast(p.filter_ink, bg) >= 3.);
                for fg in [p.warning_on_chip, p.danger_on_chip, p.accent_on_list] {
                    readable(fg, bg);
                    readable(fg, p.popover);
                    readable(fg, selected);
                }
            }
            for (tint, fg) in [(p.warning, p.warning_on_chip), (p.danger, p.danger_on_chip)] {
                for bg in [p.card, p.popover] {
                    readable(fg, over(tint, bg, 0.12));
                    readable(fg, over(tint, bg, 0.18));
                }
            }
        };
        for chrome in ChromeTheme::all() {
            check(&palette_of(&chrome));
        }
        for (bg, fg, accent) in [
            (0x101824, 0xbfcbd6, 0x7cc4ff),
            (0xf2efe8, 0x45454c, 0x203cbc),
        ] {
            let terminal = rex_rune::terminal_theme::TerminalTheme::parse(
                "Sample",
                &format!(
                    "background = #{bg:06x}\nforeground = #{fg:06x}\npalette = 4=#{accent:06x}"
                ),
            )
            .unwrap();
            check(&Palette::new(
                rex_rune::chrome_theme::derive::derive_from_terminal(
                    &terminal,
                    &Default::default(),
                ),
            ));
        }
        // The old translucent secondary line and raw warning both fail on Latte.
        let p = palette_of(&ChromeTheme::from_id("catppuccin_latte"));
        assert_ne!(p.stale_on_rail, p.muted_on_rail);
        let selected = over(p.accent, p.popover, SELECTION_FILL * p.selection_strength);
        assert!(contrast(over(p.ink, selected, 0.75), selected) < 4.5);
        assert!(contrast(p.warning, over(p.warning, p.popover, 0.12)) < 4.5);
    }

    #[test]
    fn raw_fade_opacity_would_fail_the_header_contrast_floors() {
        let latte = ChromeTheme::all()
            .find(|c| c.id() == "catppuccin_latte")
            .unwrap();
        let p = palette_of(&latte);
        assert!(contrast(over(p.muted, p.card, 0.85), p.card) < 4.5);
        assert!(contrast(over(p.muted, p.card, 0.7 * 0.85), p.card) < 3.);
        assert!(contrast(over(p.accent, p.ground, 0.5), p.ground) < 3.);
    }

    fn assert_header_contrast(p: &Palette, name: &str) {
        for bg in [
            p.card,
            p.popover,
            p.ground,
            p.surface_header[0],
            p.surface_header[1],
            over(
                p.popover,
                if p.dark { 0xffffff } else { 0 },
                if p.dark { 0.96 } else { 0.98 },
            ),
        ] {
            assert!(
                contrast(p.header_muted_faded, bg) >= 4.5,
                "{name}: faded name"
            );
            assert!(contrast(p.header_icon_rest, bg) >= 3., "{name}: actions");
            assert!(contrast(p.floating_rim, bg) >= 3., "{name}: floating rim");
            assert!(contrast(p.focus_border, bg) >= 3., "{name}: floating focus");
            for alpha in [0.12, 0.18] {
                assert!(
                    contrast(p.warning_on_chip, over(p.warning, bg, alpha)) >= 4.5,
                    "{name}: retry at {alpha}"
                );
            }
        }
    }

    #[test]
    fn headers_preserve_contrast_with_ghostty_colours() {
        use rex_rune::{chrome_theme::derive::derive_from_terminal, terminal_theme::TerminalTheme};
        for (background, foreground) in [(0x101418, 0x777777), (0xfdf6e3, 0x989898)] {
            let seed = TerminalTheme {
                background: Some(background),
                foreground: Some(foreground),
                palette: vec![(3, background), (4, background)],
                ..Default::default()
            };
            let p = Palette::new(derive_from_terminal(&seed, &Default::default()));
            assert_header_contrast(&p, "Ghostty");
        }
    }

    #[test]
    fn every_palette_is_legible_and_pairs_with_its_terminal_theme() {
        assert!((contrast(0xffffff, 0x000000) - 21.).abs() < 1e-5);
        assert_eq!(BUILTINS.len(), 50);
        assert_eq!(BUILTINS.iter().filter(|b| b.palette.dark).count(), 35);
        for chrome in ChromeTheme::all() {
            let p = palette_of(&chrome);
            set_palette(p.clone());
            let name = chrome.name();
            assert_eq!(p.kit().dark, p.dark);
            assert_settings(&p, name);
            assert!(
                contrast(p.on_accent, over(p.accent, p.ground, SEARCH_CURRENT)) >= 4.5,
                "{name}: current search match"
            );
            assert!(contrast(p.on_accent, p.accent) >= 4.5, "{name}: button ink");
            let overlay = if p.dark { 0xffffff } else { p.ink };
            assert_header_contrast(&p, name);
            assert!(contrast(p.muted, p.card) >= 4.5, "{name}: muted on card");
            assert!(contrast(p.ink, p.popover) >= 4.5, "{name}: ink on popover");
            let keys = keycap_ink();
            let rail = if p.sidebar == p.ground {
                over(overlay, p.sidebar, 0.03)
            } else {
                p.sidebar
            };
            // A sidebar row's second line still reads on the rail, under the pointer and on
            // the selected row's fill; `MUTED` itself stays where it already reads.
            let (hover, selected) = (over(overlay, rail, 0.05), over(overlay, rail, 0.11));
            for under in [rail, hover, selected] {
                assert!(contrast(p.muted_on_rail, under) >= 4.5, "{name}: line 2");
            }
            for under in [rail, hover] {
                assert!(contrast(p.stale_on_rail, under) >= 4.5, "{name}: stale row");
            }
            assert!(
                contrast(p.muted, selected) < 4.5 || p.muted_on_rail == p.muted,
                "{name}: MUTED itself where it reads"
            );
            // The active host filter is an icon, not a word: 3:1 on both its resting
            // (10%) and hovered (11%) neutral tints.
            for alpha in [0.10, 0.11] {
                assert!(
                    contrast(p.filter_ink, over(overlay, rail, alpha)) >= 3.,
                    "{name}: host filter icon at {alpha}"
                );
            }
            // A word on a toolbar pill reads on every docked and floating pill surface:
            // resting, hovered and active inside `chip()`'s track.
            let docked_track = p
                .surface_raised
                .unwrap_or_else(|| over(overlay, p.ground, 0.055));
            let float_track = p
                .surface_raised
                .unwrap_or_else(|| over(overlay, p.popover, 0.055));
            // A muted activity word on a popover row reads at rest and on `SELECTION`.
            let popover_selected = over(p.accent, p.popover, selection(false).0.a);
            assert!(
                contrast(p.muted_on_popover, p.popover) >= 4.5,
                "{name}: popover muted word"
            );
            assert!(
                contrast(p.muted, p.popover) < 4.5 || p.muted_on_popover == p.muted,
                "{name}: popover MUTED itself where it reads"
            );
            assert!(
                contrast(p.muted_on_selected, popover_selected) >= 4.5,
                "{name}: selected popover muted word"
            );
            assert!(
                contrast(p.muted, popover_selected) < 4.5 || p.muted_on_selected == p.muted,
                "{name}: selected popover MUTED itself where it reads"
            );
            let field = p
                .surface_raised
                .unwrap_or_else(|| over(overlay, rail, 0.055));
            for (surface, under) in [("popover", p.popover), ("sidebar field", field)] {
                let chip = over(overlay, under, KEYCAP_FILL);
                assert!(
                    contrast(keys, chip) >= 4.5,
                    "{name}: keycaps on the {surface}"
                );
            }
            // A selected row keeps its label and its keycaps in ink on either tint, and its
            // outline stands clear of the popover around it.
            for (kind, tone) in [("selection", p.accent), ("destructive selection", p.danger)] {
                let fill = over(tone, p.popover, selection(tone == p.danger).0.a);
                assert!(contrast(p.ink, fill) >= 4.5, "{name}: ink on the {kind}");
                let chip = over(overlay, fill, keycap_alpha(true));
                assert!(
                    contrast(p.ink, chip) >= 4.5,
                    "{name}: keycaps on the {kind}"
                );
                assert!(contrast(tone, p.popover) >= 3., "{name}: {kind} outline");
            }
            // The letters a search matched, on a resting and on a selected row.
            let lit = over(p.accent, p.popover, selection(false).0.a);
            let lit_danger = over(p.danger, p.popover, selection(true).0.a);
            for (what, ink, under) in [
                ("match", p.match_ink, p.popover),
                ("selected match", p.match_ink_selected, lit),
                ("destructive match", p.match_danger, p.popover),
                (
                    "selected destructive match",
                    p.match_danger_selected,
                    lit_danger,
                ),
            ] {
                assert!(contrast(ink, under) >= 4.5, "{name}: {what}");
            }
            // Trouble always carries a word; Gruvbox's brightest red is 4.3:1 on its ground.
            for (word, color) in [("warning", p.warning), ("danger", p.danger)] {
                for surface in [p.card, p.popover] {
                    assert!(contrast(color, surface) >= 3., "{name}: {word}");
                }
            }
            // A workspace drop zone's outline stands clear of the slot card under it and of
            // its own 12% accent fill.
            for surface in [p.card, over(p.accent, p.card, 0.12), p.ground] {
                assert!(
                    contrast(drop_cue_border(), surface) >= 3.,
                    "{name}: drop cue border on {surface:06x}"
                );
            }
            let track = over(overlay, p.ground, if p.dark { 0.04 } else { 0.045 });
            assert_eq!(p.surface_track, track);
            let header = [0.02, 0.045].map(|a| over(overlay, p.card, a));
            assert_eq!(p.surface_header, header);
            for surface in [p.ground, p.card, header[1]] {
                assert!(contrast(p.focus_border, surface) >= 3., "{name}: focus");
            }
            for surface in [
                track,
                over(overlay, track, 0.09),
                p.surface_active_tab,
                p.popover,
                p.ground,
            ] {
                assert!(contrast(p.muted_on_track, surface) >= 4.5, "{name}: track");
            }
            for surface in header {
                for bg in [surface, over(overlay, surface, 0.08), p.surface_active_tab] {
                    assert!(contrast(p.muted_on_slot_tab, bg) >= 4.5, "{name}: slot");
                }
            }
            // "Done" is accent text on every tab surface, resting and hovered.
            for bg in [
                track,
                over(overlay, track, 0.09),
                header[0],
                header[1],
                over(overlay, header[0], 0.08),
                over(overlay, header[1], 0.08),
                p.surface_active_tab,
                p.ground,
                p.popover,
                docked_track,
                float_track,
                over(overlay, docked_track, 0.08),
                over(overlay, float_track, 0.08),
            ] {
                assert!(
                    contrast(p.accent_on_chip, bg) >= 4.55,
                    "{name}: Done {:06x} on {bg:06x}",
                    p.accent_on_chip
                );
            }
            if p.accent >> 8 != p.accent & 0xffff {
                let [_, a, b] = rex_rune::color::oklab(p.accent);
                let [_, x, y] = rex_rune::color::oklab(p.accent_on_chip);
                let drift = (a * y - b * x).atan2(a * x + b * y).to_degrees().abs();
                assert!(drift <= 15., "{name}: Done hue changed by {drift} degrees");
            }
            for (color, tone) in [(p.warning_on_chip, p.warning), (p.danger_on_chip, p.danger)] {
                let [_, a, b] = rex_rune::color::oklab(tone);
                let [_, x, y] = rex_rune::color::oklab(color);
                // Neutral greys have no hue. Check the packed channels rather
                // than the angle of OKLab conversion noise around zero.
                if tone >> 8 == tone & 0xffff {
                    assert_eq!(color >> 8, color & 0xffff, "{name}: neutral chip");
                } else {
                    let drift = (a * y - b * x).atan2(a * x + b * y).to_degrees().abs();
                    assert!(drift <= 15., "{name}: chip hue changed by {drift} degrees");
                }
                if !p.dark {
                    assert!(
                        x.hypot(y) >= a.hypot(b).min(0.08) - 0.002,
                        "{name}: chip chroma"
                    );
                }
                for bg in [
                    track,
                    over(overlay, track, 0.09),
                    header[0],
                    header[1],
                    over(overlay, header[0], 0.08),
                    over(overlay, header[1], 0.08),
                    p.surface_active_tab,
                    p.ground,
                    p.popover,
                    docked_track,
                    float_track,
                    over(overlay, docked_track, 0.08),
                    over(overlay, float_track, 0.08),
                    over(tone, p.card, 0.12),
                    over(tone, p.card, 0.18),
                    over(tone, over(tone, p.card, 0.12), 0.08),
                    over(tone, p.popover, 0.12),
                    over(tone, p.popover, 0.18),
                    over(tone, over(tone, p.popover, 0.12), 0.08),
                ] {
                    assert!(
                        contrast(color, bg) >= 4.55,
                        "{name}: chip {color:06x} on {bg:06x}"
                    );
                }
            }
            for surface in [
                track,
                p.ground,
                p.popover,
                rail,
                p.surface_active_tab,
                header[0],
                header[1],
                popover_selected,
            ] {
                let glyphs = p
                    .host_colors
                    .iter()
                    .find(|(bg, _)| *bg == surface)
                    .unwrap()
                    .1;
                assert_eq!(
                    glyphs
                        .into_iter()
                        .collect::<std::collections::HashSet<_>>()
                        .len(),
                    8,
                    "{name}"
                );
                for glyph in glyphs {
                    assert!(
                        (4.5..=7.).contains(&contrast(glyph, surface)),
                        "{name}: glyph {glyph:06x} on {surface:06x}"
                    );
                }
            }
            let gap = (hue(p.warning) - hue(p.danger)).abs();
            assert!(
                matches!(chrome.id(), "silver-point-dark" | "silver-point-light")
                    || gap.min(360. - gap) >= 30.,
                "{name}: warning and danger differ in hue"
            );
            assert_eq!(p.card, p.ground, "{name}: one surface");
            let paired = rex_rune::terminal_theme::paired(&chrome);
            assert_eq!(
                paired.theme().background,
                Some(p.ground),
                "{name}: the paired theme sits on the ground"
            );
            set_palette(p.clone());
            assert_eq!(palette().kit().c.page, rgb(p.ground), "{name}: its own kit");
            assert_eq!(palette().kit().c.text_base, rgb(p.ink));
        }
        set_palette(MIDNIGHT.clone());
        assert_eq!(
            palette().kit().c.page,
            rgb(0x001528),
            "Midnight's kit is unchanged"
        );
    }
}
