//! Bundled chrome fonts, the terminal family and the user's ordered fallbacks as the
//! platform resolves them, and a bundled symbols font after them; and the installed
//! families, for the font pickers in Settings. Where families are found is
//! [`super::platform::fonts`].
use super::platform::fonts as system;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

pub struct Fonts {
    pub files: &'static [&'static [u8]],
    pub families: (&'static str, &'static str),
    /// The resolved primary family, for Settings; the grid uses the mono slot's full stack.
    pub terminal: Option<&'static str>,
    /// The platform's monospaced family the grid uses when the primary family is not
    /// installed ([`system::STAND_INS`]); None leaves bundled IBM Plex Mono.
    pub stand_in: Option<&'static str>,
    /// The weights of the family the grid is drawn in (the primary, its stand-in or
    /// bundled IBM Plex Mono), lightest first; empty when the platform does not say.
    pub weights: &'static [u16],
}

/// A family as [`load`] found it: the name Settings shows, the name Rune takes in the
/// terminal stack, and the weights it has (empty when they are not known).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: &'static str,
    pub stack: &'static str,
    pub weights: &'static [u16],
}

/// The weights of the faces compiled into the app: Inter is a variable font, IBM Plex Mono
/// is its Regular and Medium, and the symbols font has one face.
pub const PLEX_WEIGHTS: &[u16] = &[400, 500];
pub const EVERY_HUNDRED: &[u16] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

/// Nerd Fonts' symbols (Powerline, Font Awesome, Devicons, Codicons, Material Design and
/// more), so a prompt drawn for a Nerd Font has its glyphs whatever the terminal family.
/// Provenance and licence: `resources/fonts/README.md`.
const SYMBOLS: &[u8] = include_bytes!("../../resources/fonts/SymbolsNerdFont-Regular.ttf");
pub const SYMBOLS_FAMILY: &str = "Symbols Nerd Font";

/// Rune's bundled faces and the symbols font: what the app registers from memory.
fn files() -> &'static [&'static [u8]] {
    static FILES: OnceLock<Vec<&'static [u8]>> = OnceLock::new();
    FILES.get_or_init(|| {
        rune_theme_opencode::FONTS
            .iter()
            .copied()
            .chain([SYMBOLS])
            .collect()
    })
}

/// `value` for the life of the process, kept once however often it is asked for: Rune's
/// styles hold static names, and a stack is built again on every font change in Settings.
fn intern(value: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = names.get(value) {
        return known;
    }
    let name: &'static str = Box::leak(value.to_owned().into_boxed_str());
    names.insert(name);
    name
}

fn css_family(family: &str) -> String {
    if matches!(
        family,
        "ui-monospace" | "monospace" | "sans-serif" | "serif"
    ) {
        return family.to_owned();
    }
    format!("'{}'", family.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn bundled(family: &str) -> Option<&'static str> {
    [
        rune_theme_opencode::FAMILIES.0,
        rune_theme_opencode::FAMILIES.1,
        SYMBOLS_FAMILY,
    ]
    .into_iter()
    .find(|name| name.eq_ignore_ascii_case(family))
}

/// A family compiled into the app, which is drawn from those faces whatever is installed.
pub fn found_bundled(family: &str) -> Option<Found> {
    let name = bundled(family)?;
    let weights = if name == rune_theme_opencode::FAMILIES.0 {
        EVERY_HUNDRED
    } else if name == rune_theme_opencode::FAMILIES.1 {
        PLEX_WEIGHTS
    } else {
        &[400]
    };
    Some(Found {
        name,
        stack: name,
        weights,
    })
}

/// A bundled family, else one the platform has installed.
fn find(family: &str) -> Option<Found> {
    found_bundled(family).or_else(|| {
        system::resolve(family).map(|(name, stack)| Found {
            name,
            stack,
            weights: system::weights(name),
        })
    })
}

fn add_name(names: &mut Vec<String>, name: &str) {
    if !names
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(name))
    {
        names.push(name.to_owned());
    }
}

/// A font family a picker lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    pub name: String,
    /// The name in lower case, which identifies the family.
    pub lower: String,
    /// Every character is one width, or one of two (as CJK terminal fonts are): what a
    /// terminal's grid needs.
    pub mono: bool,
}
impl Family {
    pub fn new(name: &str, mono: bool) -> Self {
        Self {
            name: name.to_owned(),
            lower: name.to_lowercase(),
            mono,
        }
    }
}

/// The families of `listed` (a family or one of its faces, and whether it is fixed-pitch)
/// and the bundled ones, in alphabetical order whatever their case. A family is monospaced
/// only when everything listed of it is; mixed families stay in All fonts. Names the
/// settings can't hold (with a comma or a control character) are left out.
pub fn catalog<'a>(listed: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<Family> {
    // Keyed by the name in lower case, so "Hack" and "hack" from two files are one family.
    let mut families: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let mut add = |name: &str, mono: bool| {
        let Ok(name) = rex_rune::settings::parse_font_family(name) else {
            return;
        };
        let entry = families.entry(name.to_lowercase()).or_insert((name, true));
        entry.1 &= mono;
    };
    for (name, mono) in listed {
        add(name, mono);
    }
    add(rune_theme_opencode::FAMILIES.0, false);
    add(rune_theme_opencode::FAMILIES.1, true);
    add(SYMBOLS_FAMILY, false);
    families
        .into_values()
        .map(|(name, mono)| Family::new(&name, mono))
        .collect()
}

static CATALOG: OnceLock<Vec<Family>> = OnceLock::new();

/// The families installed on this machine and the bundled ones, read once per run. Without
/// the platform's list, only the bundled families are listed.
pub fn read_installed() -> &'static [Family] {
    CATALOG.get_or_init(|| catalog(system::installed()))
}

/// [`read_installed`] once it has been read. The first call starts reading it on a thread of
/// its own, which calls `ready` when it has: a first scan after boot takes a quarter of a
/// second on macOS.
pub fn installed(ready: impl FnOnce() + Send + 'static) -> Option<&'static [Family]> {
    if let Some(catalog) = CATALOG.get() {
        return Some(catalog);
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("rex-fonts".into())
            .spawn(move || {
                read_installed();
                ready();
            });
        if let Err(error) = spawned {
            eprintln!(
                "Could not start reading installed fonts on a thread ({error}); reading them now."
            );
            read_installed();
        }
    });
    CATALOG.get().map(Vec::as_slice)
}

/// `family` for a text style ([`rune::Family::Named`]), which loads an installed family the
/// first time it is drawn: a name can be shown in its own face. A family name has no comma,
/// so Rune reads it as one literal name. Each name is kept for the life of the process, once.
pub fn named(family: &str) -> rune::Family {
    if system::uses_system_mono(family) {
        return rune::Family::SystemMono;
    }
    rune::Family::Named(bundled(family).unwrap_or_else(|| intern(family)))
}

/// What the grid uses when the terminal family is not installed, for Settings.
pub fn stand_in_words() -> String {
    match system::STAND_INS {
        [] => "bundled IBM Plex Mono".into(),
        [first, rest @ ..] => {
            let mut words = (*first).to_owned();
            for name in rest {
                words.push_str(&format!(" or {name}"));
            }
            words + ", else bundled IBM Plex Mono"
        }
    }
}

/// Ligature runs use printable ASCII only. Verify its coverage in the primary family
/// before asking Rune whether the chosen face draws it without a fallback boundary.
pub fn primary_covers_ascii(family: Option<&'static str>, style: rune::TextStyle) -> bool {
    let Some(family) = family else {
        // The bundled IBM Plex Mono is the last primary stand-in and covers ASCII.
        return true;
    };
    if family == "IBM Plex Mono" {
        return true;
    }
    if matches!(family, "monospace" | "sans-serif" | "serif") || system::uses_system_mono(family) {
        // A generic is resolved inside Rune. Measure the live mono slot: Rune only
        // returns ASCII metrics if all printable ASCII shapes in one resolved face.
        return rune::text::ascii_metrics(style).is_some();
    }
    thread_local! {
        static COVERAGE: std::cell::Cell<Option<(&'static str, bool)>> = const { std::cell::Cell::new(None) };
    }
    COVERAGE.with(|cache| {
        if let Some((last, covers)) = cache.get()
            && last == family
        {
            return covers;
        }
        let printable = std::array::from_fn::<_, 95, _>(|n| (b' ' + n as u8) as char);
        let covers = rune::text::family_coverage(family, &printable) == Some(printable.len());
        cache.set(Some((family, covers)));
        covers
    })
}

/// The terminal stack for `terminal_family` and `fallbacks` as this machine has them: at
/// launch, and again whenever Settings changes either.
pub fn load(terminal_family: &str, fallbacks: &[String]) -> Fonts {
    load_with(terminal_family, fallbacks, find)
}

/// [`load`] with the families `resolve` finds, so a test names what is installed.
pub fn load_with(
    terminal_family: &str,
    fallbacks: &[String],
    resolve: impl Fn(&str) -> Option<Found>,
) -> Fonts {
    let mut names = Vec::new();
    let mut terminal = None;
    let mut stand_in = None;
    let mut weights = PLEX_WEIGHTS;
    for (index, family) in std::iter::once(terminal_family)
        .chain(fallbacks.iter().map(String::as_str))
        .enumerate()
    {
        match resolve(family) {
            Some(found) => {
                if index == 0 {
                    terminal = Some(found.name);
                    weights = found.weights;
                }
                add_name(&mut names, found.stack);
            }
            None if index == 0 => {
                let found = system::STAND_INS.iter().find_map(|family| resolve(family));
                let using = match found {
                    Some(found) => {
                        add_name(&mut names, found.stack);
                        stand_in = Some(found.name);
                        weights = found.weights;
                        found.name
                    }
                    None => {
                        add_name(&mut names, "IBM Plex Mono");
                        "IBM Plex Mono"
                    }
                };
                eprintln!("Terminal font {family:?} not found; using {using}.");
            }
            None => eprintln!("Terminal font {family:?} not found; skipping this fallback."),
        }
    }
    add_name(&mut names, "IBM Plex Mono");
    add_name(&mut names, SYMBOLS_FAMILY);
    let mono = names
        .iter()
        .map(|name| css_family(name))
        .collect::<Vec<_>>()
        .join(", ");
    Fonts {
        files: files(),
        families: (rune_theme_opencode::FAMILIES.0, intern(&mono)),
        terminal,
        stand_in,
        weights,
    }
}

/// A non-bundled launch stack must be resolved before the first terminal frame.
/// Scan on the same named worker as the picker, before starting the UI.
pub fn launch(terminal_family: &str, fallbacks: &[String]) -> Fonts {
    if bundled(terminal_family).is_some() && fallbacks.iter().all(|name| bundled(name).is_some()) {
        return load(terminal_family, fallbacks);
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("rex-fonts".into())
            .spawn_scoped(scope, || {
                read_installed();
                load(terminal_family, fallbacks)
            });
        match worker {
            Ok(worker) => worker
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => {
                eprintln!("Could not start the font worker ({error}); reading fonts now.");
                load(terminal_family, fallbacks)
            }
        }
    })
}

#[cfg(test)]
pub const TEST_FAMILIES: (&str, &str) = ("Inter", "ui-monospace");

#[cfg(test)]
pub fn test_runtime<S: 'static>(
    state: S,
    view: fn(&S, &mut rune::Cx<S>) -> rune::El,
    size: (f32, f32),
    env: rune::Env,
) -> rune::Runtime<S> {
    let text = rune::text::TextSystem::new(rune_theme_opencode::FONTS, TEST_FAMILIES);
    rune::Runtime::with_text(state, view, size, env, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_stack_keeps_chrome_separate_and_preserves_fallback_order() {
        let fonts = load("IBM Plex Mono", &["Inter".into(), "ibm plex mono".into()]);
        assert_eq!(fonts.families.0, rune_theme_opencode::FAMILIES.0);
        assert_eq!(
            fonts.families.1,
            "'IBM Plex Mono', 'Inter', 'Symbols Nerd Font'"
        );
        assert_eq!(fonts.terminal, Some("IBM Plex Mono"));
        assert_eq!(fonts.stand_in, None);
        assert_eq!(
            &fonts.files[..fonts.files.len() - 1],
            rune_theme_opencode::FONTS
        );
    }

    #[test]
    fn the_weights_are_those_of_the_family_the_grid_is_drawn_in() {
        // Bundled faces: IBM Plex Mono's Regular and Medium, variable Inter, one symbols
        // face. A fallback's weights are never the grid's.
        assert_eq!(load("ibm plex mono", &["Inter".into()]).weights, [400, 500]);
        assert_eq!(load("Inter", &[]).weights, EVERY_HUNDRED);
        assert_eq!(load(SYMBOLS_FAMILY, &[]).weights, [400]);
        // An installed family's own, a generic family's unknown, and the stand-in's (here
        // bundled IBM Plex Mono's) for one that isn't installed.
        let installed = |family: &str| {
            let (name, weights): (&'static str, &'static [u16]) = match family {
                "Two Weights" | "two weights" => ("Two Weights", &[400, 700]),
                "monospace" => ("monospace", &[]),
                _ => return None,
            };
            Some(Found {
                name,
                stack: name,
                weights,
            })
        };
        let two = load_with("two weights", &[], installed);
        assert_eq!(
            (two.terminal, two.weights),
            (Some("Two Weights"), &[400, 700][..])
        );
        assert!(load_with("monospace", &[], installed).weights.is_empty());
        let missing = load_with("Gone Mono", &["Two Weights".into()], installed);
        assert_eq!((missing.terminal, missing.stand_in), (None, None));
        assert_eq!(missing.weights, PLEX_WEIGHTS);
        assert_eq!(
            missing.families.1,
            "'IBM Plex Mono', 'Two Weights', 'Symbols Nerd Font'"
        );
    }

    #[test]
    fn a_stack_found_again_is_the_same_name_kept_once() {
        let stack = || load("Inter", &["IBM Plex Mono".into()]).families.1;
        let launch = std::thread::spawn(stack).join().unwrap();
        assert!(
            std::ptr::eq(launch, stack()),
            "a font change leaks no second copy"
        );
    }

    #[test]
    fn a_fallback_follows_the_weight_asked_of_the_grid_where_it_has_it() {
        // IBM Plex Mono has no Greek; variable Inter, the fallback here, does.
        let fonts = load("IBM Plex Mono", &["Inter".into()]);
        let _families = rune::text::with_families("Inter", fonts.families.1);
        let mut ts = rune::text::TextSystem::new(fonts.files, fonts.families);
        let mut weight_of = |text: &str, weight: f32| {
            let run = rune::text::Run::new(text);
            let layout = ts.run_layout(&run, rune::TextStyle::new(15., weight).mono(), 1.);
            let line = layout.layout.lines().next().expect("a line");
            let run = line.runs().next().expect("a run");
            let wght = run
                .synthesis()
                .variation_settings()
                .iter()
                .find(|(tag, _)| tag == "wght")
                .map(|(_, value)| *value);
            (run.font().data.as_ref().len(), wght)
        };
        let plex = weight_of("a", 400.).0;
        let (inter, regular) = weight_of("λ", 400.);
        assert_ne!(inter, plex, "the Greek letter comes from the fallback");
        // The variable fallback is set to the weight the grid asks for, ordinary or bold.
        for weight in [300., 500., 700.] {
            let (font, wght) = weight_of("λ", weight);
            assert_eq!(font, inter);
            assert_eq!(wght, Some(weight), "λ at {weight}");
        }
        assert!(regular.is_none() || regular == Some(400.));
    }

    #[test]
    fn the_symbols_font_follows_named_fallbacks_and_plex_once() {
        let fonts = load(
            "IBM Plex Mono",
            &["symbols nerd font".into(), "Inter".into()],
        );
        assert_eq!(
            fonts.families.1, "'IBM Plex Mono', 'Symbols Nerd Font', 'Inter'",
            "a named place is kept; the bundled copy is not added twice"
        );
    }

    #[test]
    fn the_catalog_merges_faces_sorts_names_and_marks_fixed_pitch_families() {
        let listed = [
            ("Zed Mono", true),
            ("Noto Sans", false),
            ("hack", false),
            ("Hack", true),
            ("Noto Sans", false),
            ("Sarasa Term", true),
            ("Odd, Name", true),
            ("Fira Code", false),
            ("Fira Code", true),
            ("Bad\u{7}Name", true),
        ];
        let catalog = catalog(listed);
        let names: Vec<(&str, bool)> = catalog.iter().map(|f| (f.name.as_str(), f.mono)).collect();
        assert_eq!(
            names,
            [
                ("Fira Code", false),
                // One family for both spellings, excluded because one face is proportional.
                ("hack", false),
                ("IBM Plex Mono", true),
                ("Inter", false),
                ("Noto Sans", false),
                ("Sarasa Term", true),
                ("Symbols Nerd Font", false),
                ("Zed Mono", true),
            ]
        );
        assert!(catalog.iter().all(|f| f.lower == f.name.to_lowercase()));
        // With no installed list at all the bundled families are still there to choose.
        let bundled: Vec<String> = super::catalog([]).into_iter().map(|f| f.name).collect();
        assert_eq!(bundled, ["IBM Plex Mono", "Inter", "Symbols Nerd Font"]);
    }

    #[test]
    fn the_installed_families_always_include_the_bundled_ones_in_order() {
        // Whatever this machine has, or with no list of installed fonts at all.
        let catalog = read_installed();
        assert!(catalog.iter().any(|f| f.name == "IBM Plex Mono" && f.mono));
        assert!(catalog.iter().any(|f| f.name == "Inter"));
        assert!(catalog.iter().any(|f| f.name == SYMBOLS_FAMILY));
        assert!(catalog.windows(2).all(|pair| pair[0].lower < pair[1].lower));
        assert!(std::ptr::eq(catalog, read_installed()), "read once");
    }

    #[test]
    fn the_catalog_is_read_off_the_calling_thread_and_says_when() {
        let (done, ready) = std::sync::mpsc::channel();
        let caller = std::thread::current().id();
        let first = installed(move || done.send(std::thread::current().id()).unwrap());
        match ready.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(reader) => assert_ne!(reader, caller, "read on a thread of its own"),
            // Another caller started the read, so this `ready` was dropped unused.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                read_installed();
            }
            Err(error) => panic!("the catalog was not read: {error} ({first:?})"),
        }
        let read = installed(|| unreachable!("started once")).expect("read by now");
        assert!(std::ptr::eq(read, read_installed()));
    }

    #[test]
    fn a_family_name_is_interned_once_as_a_literal_name() {
        let (a, b) = (named("Joe's Mono"), named("Joe's Mono"));
        let rune::Family::Named(first) = a else {
            panic!("a named family")
        };
        let rune::Family::Named(second) = b else {
            panic!("a named family")
        };
        assert_eq!(first, "Joe's Mono");
        assert!(std::ptr::eq(first, second), "kept once");
    }

    #[test]
    fn the_stand_ins_are_named_in_order_before_the_bundled_font() {
        let words = stand_in_words();
        assert!(words.ends_with("bundled IBM Plex Mono"), "{words}");
        let mut at = 0;
        for name in system::STAND_INS {
            at += words[at..].find(name).expect("named in order");
        }
    }

    #[test]
    fn named_family_samples_use_the_requested_bundled_face_not_chrome_fallback() {
        let _families = rune::text::with_families("Inter", "Inter");
        let mut ts =
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
        let sample = rune::text::Run::new("Aa 0O 1il");
        let plex = ts.run_layout(
            &sample,
            rune::TextStyle::new(16., 400.).family(named("IBM Plex Mono")),
            1.,
        );
        let chrome = ts.run_layout(
            &sample,
            rune::TextStyle::new(16., 400.).family(named("Inter")),
            1.,
        );
        let bytes = |layout: &rune::text::RunLayout| {
            layout
                .layout
                .lines()
                .next()
                .unwrap()
                .runs()
                .next()
                .unwrap()
                .font()
                .data
                .as_ref()
                .to_vec()
        };
        assert_ne!(
            bytes(&plex),
            bytes(&chrome),
            "a named sample is not silently the chrome face"
        );
        assert_eq!(
            bytes(&plex),
            include_bytes!("../../vendor/rune/crates/rune/assets/IBMPlexMono-Regular.ttf")
        );
    }

    #[test]
    fn css_names_are_escaped_as_names_not_syntax() {
        assert_eq!(css_family("Joe's Mono"), "'Joe\\'s Mono'");
        assert_eq!(css_family(r"A\B"), r"'A\\B'");
    }

    /// The glyph ids, and the font each came from, that `text` shapes to in `style`.
    fn shaped(
        ts: &mut rune::text::TextSystem,
        text: &str,
        style: rune::TextStyle,
    ) -> Vec<(char, u32, Vec<u8>)> {
        let run = rune::text::Run::new(text);
        let layout = ts.run_layout(&run, style, 1.);
        let mut glyphs = Vec::new();
        for line in layout.layout.lines() {
            for run in line.runs() {
                let font = run.font().data.as_ref().to_vec();
                for cluster in run.visual_clusters() {
                    let ch = text[cluster.text_range()].chars().next().unwrap();
                    for glyph in cluster.glyphs() {
                        glyphs.push((ch, glyph.id, font.clone()));
                    }
                }
            }
        }
        glyphs
    }

    #[test]
    fn nerd_glyphs_come_from_the_bundled_symbols_font_without_changing_ascii_cells() {
        let fonts = load("IBM Plex Mono", &[]);
        let _families = rune::text::with_families("Inter", fonts.families.1);
        let mut ts = rune::text::TextSystem::new(fonts.files, fonts.families);
        let style = rune::TextStyle::new(15., 400.).mono();
        // Branch, Powerline arrow, folder and GitHub: what prompts draw.
        let glyphs = shaped(&mut ts, "\u{e0a0}\u{e0b0}\u{f07b}\u{f113}", style);
        assert_eq!(glyphs.len(), 4);
        for (ch, id, font) in &glyphs {
            assert_ne!(*id, 0, "U+{:04X} has a glyph", *ch as u32);
            assert_eq!(font, SYMBOLS, "U+{:04X} from the symbols font", *ch as u32);
        }
        // ASCII stays on IBM Plex Mono, with its cells.
        let plex = include_bytes!("../../vendor/rune/crates/rune/assets/IBMPlexMono-Regular.ttf");
        assert!(shaped(&mut ts, "M0", style).iter().all(|g| g.2 == plex));
        let mut without =
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, ("Inter", "'IBM Plex Mono'"));
        assert_eq!(
            ts.measure("MMMM 1234", style, 1.),
            without.measure("MMMM 1234", style, 1.)
        );
        let plain = {
            let _plex = rune::text::with_families("Inter", "'IBM Plex Mono'");
            crate::app::term::metrics(15.).cell
        };
        assert_eq!(
            crate::app::term::metrics(15.).cell,
            plain,
            "the grid's cell"
        );
    }

    #[test]
    fn installed_mono_slot_shapes_from_the_system_face() {
        let Some(family) = ["DejaVu Sans Mono", "Menlo", "Consolas"]
            .into_iter()
            .find(|family| system::resolve(family).is_some())
        else {
            return;
        };
        let fonts = load(family, &[]);
        let _families = rune::text::with_families(fonts.families.0, fonts.families.1);
        let mut ts = rune::text::TextSystem::new(fonts.files, fonts.families);
        let style = rune::TextStyle::new(13., 400.).mono();
        let mut plex = rune::text::TextSystem::new(fonts.files, ("Inter", "IBM Plex Mono"));
        assert_ne!(shaped(&mut ts, "M0", style), shaped(&mut plex, "M0", style));
    }

    #[test]
    #[ignore = "requires fontconfig and a CJK font; exercised by the Nix package check"]
    fn fontconfig_cjk_fallback_has_real_glyphs_and_keeps_ascii_metrics() {
        let _families = rune::text::with_families("Inter", "Inter");
        let fonts = load("IBM Plex Mono", &[]);
        let mut ts = rune::text::TextSystem::new(fonts.files, fonts.families);
        let style = rune::TextStyle::new(15., 400.).mono();
        let text = rune::text::Run::new("世界 日本語 한글");
        let shaped = ts.run_layout(&text, style, 1.);
        let mut count = 0;
        for line in shaped.layout.lines() {
            for run in line.runs() {
                for cluster in run.visual_clusters() {
                    for glyph in cluster.glyphs() {
                        assert_ne!(
                            glyph.id,
                            0,
                            "missing CJK glyph in {:?}",
                            cluster.text_range()
                        );
                        count += 1;
                    }
                }
            }
        }
        assert!(count >= 9);
        let mut bundled =
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
        assert_eq!(
            ts.measure("MMMM 1234", style, 1.),
            bundled.measure("MMMM 1234", style, 1.)
        );
    }
}
