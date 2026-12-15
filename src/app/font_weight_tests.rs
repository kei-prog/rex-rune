//! Font weight, Italic and Bold weight in Settings → Terminal, and a font change reaching
//! open panes at once (#358). The headless tests find families through
//! `font_picker::test_load`: the bundled faces are themselves, and a family of the test
//! catalog is installed by name with the weights of `font_picker::TEST_WEIGHTS`.
use super::font_settings_tests::{
    Place, TERMINAL, choose, choose_family, element, on_settings, settings_on, settle, tap,
};
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::panel::SettingsSection;
use rex_rune::{connection::Command, settings::typography::FontStyle};

/// The choices the list of `control` offers, top to bottom; the list is closed again.
fn options(rt: &mut Runtime<Workspace>, control: &str) -> Vec<String> {
    tap(rt, control);
    let mut rows: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.role == "menuitem")
        .map(|e| (e.rect[1], e.label.unwrap_or_default()))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    press(rt, Key::Escape);
    settle(rt);
    rows.into_iter().map(|(_, label)| label).collect()
}

/// Choose `family` as the terminal font from the picker's All fonts list.
fn choose_font(rt: &mut Runtime<Workspace>, family: &str) {
    tap(rt, "font-choose");
    rt.update(|s, _| s.set_font_scope(false));
    settle(rt);
    choose_family(rt, family);
    assert_eq!(rt.state.settings.font_family, family);
}

/// The saved `terminal.font` object, as the file has it.
fn saved_font(rt: &Runtime<Workspace>) -> serde_json::Value {
    let file = std::fs::read(&rt.state.settings_path).expect("saved settings");
    serde_json::from_slice::<serde_json::Value>(&file).unwrap()["terminal"]["font"].clone()
}

#[test]
fn the_weight_list_names_the_weights_of_the_family_terminals_are_drawn_in() {
    // The saved family isn't installed here, so terminals are in bundled IBM Plex Mono,
    // which is Regular and Medium.
    let mut rt = settings_on(TERMINAL, |_| {});
    assert!(rt.state.fonts.terminal.is_none());
    assert_eq!(options(&mut rt, "font-weight"), ["Regular", "Medium"]);
    assert!(shown(&rt, "The weight ordinary text is drawn in."));

    // Regular and Bold alone, as most terminal families are.
    choose_font(&mut rt, "JetBrainsMono Nerd Font");
    assert_eq!(options(&mut rt, "font-weight"), ["Regular", "Bold"]);
    // One face.
    choose_font(&mut rt, "DejaVu Sans Mono");
    assert_eq!(options(&mut rt, "font-weight"), ["Regular"]);
    // Static faces between the hundreds keep their number.
    choose_font(&mut rt, "Hack Nerd Font Mono");
    assert_eq!(
        options(&mut rt, "font-weight"),
        ["ExtraLight", "Light", "350", "Regular", "SemiBold", "Bold"]
    );
    // A variable font: every hundred of its range.
    choose_font(&mut rt, "Noto Sans");
    let hundreds = [
        "Thin",
        "ExtraLight",
        "Light",
        "Regular",
        "Medium",
        "SemiBold",
        "Bold",
        "ExtraBold",
        "Black",
    ];
    assert_eq!(options(&mut rt, "font-weight"), hundreds);
    // The bundled variable Inter, found as a launch finds it.
    choose_font(&mut rt, "Inter");
    assert_eq!(rt.state.fonts.weights, crate::app::fonts::EVERY_HUNDRED);

    // A family the platform doesn't list the weights of (a generic one): every hundred is
    // offered, and the row says the closest the font can draw is used.
    rt.update(|s, _| s.fonts.weights = &[]);
    settle(&mut rt);
    assert_eq!(options(&mut rt, "font-weight"), hundreds);
    assert!(shown(
        &rt,
        "This font's weights aren't listed, so the closest it can draw to the one chosen is used."
    ));

    // A family that isn't installed: the weights are the stand-in's.
    rt.update(|s, tx| {
        s.settings.font_family = "Gone Mono".into();
        s.fonts.requested = "Gone Mono".into();
        s.apply_fonts(tx);
    });
    settle(&mut rt);
    assert!(shown(
        &rt,
        "Gone Mono isn't installed, so terminals use IBM Plex Mono (bundled)."
    ));
    assert_eq!(options(&mut rt, "font-weight"), ["Regular", "Medium"]);
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_weight_and_italic_save_beside_the_style_and_apply_at_once() {
    let mut rt = settings_on(TERMINAL, |ws| {
        ws.fonts.weights = &[200, 300, 350, 400, 600, 700];
    });
    choose(&mut rt, "font-weight", "350");
    assert!(on_settings(&rt));
    let font = rt.state.settings.terminal.font.clone();
    assert_eq!((font.style, font.weight), (FontStyle::Regular, Some(350)));
    assert_eq!(rt.state.metrics().style.weight, 350.);
    // The preview is set in it at once.
    let preview = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("typography-preview"))
        .find_map(|e| e.text_style.filter(|_| e.text.is_some()))
        .expect("the preview's text");
    assert_eq!(preview.weight, 350.);

    // Italic is a switch on the Advanced font settings page.
    tap(&mut rt, "open-advanced-font");
    tap(&mut rt, "font-italic");
    let font = rt.state.settings.terminal.font.clone();
    assert_eq!((font.style, font.weight), (FontStyle::Italic, Some(350)));
    let style = rt.state.metrics().style;
    assert_eq!((style.weight, style.italic), (350., true));
    // What a version without weights reads is Italic.
    assert_eq!(saved_font(&rt)["style"], "italic");
    assert_eq!(saved_font(&rt)["weight"], 350);

    // The Terminal page's row names it, being away from its default.
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Italic"))
    );

    // Bold is the style it always was, and Regular the default: no key of their own.
    choose(&mut rt, "font-weight", "Bold");
    assert_eq!(saved_font(&rt)["style"], "bold_italic");
    assert!(saved_font(&rt).get("weight").is_none());
    rt.update(|s, _| s.edit_typography(|font| font.set_italic(false)));
    settle(&mut rt);
    choose(&mut rt, "font-weight", "Regular");
    assert_eq!(saved_font(&rt)["style"], "regular");
    assert!(
        saved_font(&rt).get("weight").is_none() && saved_font(&rt).get("bold_weight").is_none()
    );
    assert_eq!(
        rt.state.settings.terminal.font,
        rex_rune::settings::typography::Typography::default()
    );

    // Both rows are found by Settings search.
    for (query, label) in [("font weight", "Font weight"), ("italic", "Italic")] {
        rt.update(|s, _| {
            s.settings_nav.search.text = query.into();
            s.settings_search_changed();
        });
        assert!(
            rt.state
                .settings_nav
                .hits()
                .iter()
                .any(|h| h.label == label),
            "{query} finds {label}"
        );
    }
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_saved_weight_the_family_lacks_stays_listed_and_is_asked_for_as_saved() {
    let mut rt = settings_on(TERMINAL, |ws| {
        ws.fonts.weights = &[400, 700];
        ws.settings.terminal.font.set_weight(500);
    });
    assert_eq!(
        options(&mut rt, "font-weight"),
        ["Regular", "Medium (not listed)", "Bold"]
    );
    assert_eq!(
        element(&rt, "font-weight").label.as_deref(),
        Some("Medium (not listed)")
    );
    assert!(shown(
        &rt,
        "This font doesn't list the chosen weight, so the closest it can draw is used."
    ));
    // The request is the saved one: the text system draws the nearest face it finds.
    assert_eq!(rt.state.metrics().style.weight, 500.);
    // Once another is chosen the list is the family's again.
    choose(&mut rt, "font-weight", "Bold");
    assert_eq!(options(&mut rt, "font-weight"), ["Regular", "Bold"]);
    assert!(shown(&rt, "The weight ordinary text is drawn in."));
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn bold_weight_is_automatic_until_one_of_the_family_is_chosen() {
    let mut rt = settings_on(Place::AdvancedFont, |ws| {
        ws.fonts.weights = &[200, 300, 350, 400, 600, 700];
    });
    // What the row says Automatic does now.
    let helper = |rt: &Runtime<Workspace>| {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text)
            .find(|t| t.contains("Automatic"))
    };
    assert_eq!(
        element(&rt, "bold-weight").label.as_deref(),
        Some("Automatic")
    );
    assert_eq!(
        helper(&rt).as_deref(),
        Some("Automatic draws Bold, 300 heavier than ordinary text.")
    );
    assert_eq!(rt.state.metrics().bold_weight, 700.);
    assert_eq!(
        options(&mut rt, "bold-weight"),
        [
            "Automatic",
            "ExtraLight",
            "Light",
            "350",
            "Regular",
            "SemiBold",
            "Bold"
        ]
    );

    // Automatic follows the ordinary weight: 350 and 300 is 650, between SemiBold and
    // Bold, and of two as near the heavier is drawn. From 300 it is SemiBold exactly.
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(350)));
    settle(&mut rt);
    assert_eq!(rt.state.metrics().bold_weight, 700.);
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(300)));
    settle(&mut rt);
    assert_eq!(rt.state.metrics().bold_weight, 600.);
    assert_eq!(
        helper(&rt).as_deref(),
        Some("Automatic draws SemiBold, 300 heavier than ordinary text.")
    );
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(200)));
    settle(&mut rt);
    assert_eq!(rt.state.metrics().bold_weight, 600.);
    assert_eq!(
        helper(&rt).as_deref(),
        Some("Automatic draws SemiBold, this font's nearest to 300 heavier than ordinary text.")
    );
    // In a family with one weight nothing heavier exists: 300 more is asked for, and
    // the row says the font has nothing to draw it in.
    rt.update(|s, _| s.fonts.weights = &[400]);
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(400)));
    settle(&mut rt);
    assert_eq!(rt.state.metrics().bold_weight, 700.);
    assert_eq!(
        helper(&rt).as_deref(),
        Some("This font has no heavier weight for Automatic to draw.")
    );
    // A family whose weights the platform doesn't list: the request is named as one,
    // and from Bold up, where 900 is less than 300 heavier, it claims no more than that.
    rt.update(|s, _| s.fonts.weights = &[]);
    settle(&mut rt);
    assert_eq!(
        helper(&rt).as_deref(),
        Some("Automatic asks for Bold, 300 heavier than ordinary text.")
    );
    for ordinary in [700, 800, 900] {
        rt.update(|s, _| s.edit_typography(|font| font.set_weight(ordinary)));
        settle(&mut rt);
        assert_eq!(rt.state.metrics().bold_weight, 900.);
        assert_eq!(helper(&rt).as_deref(), Some("Automatic asks for Black."));
    }
    // Black in a family that has Black: nothing heavier, though 900 is one of its weights.
    rt.update(|s, _| s.fonts.weights = crate::app::fonts::EVERY_HUNDRED);
    settle(&mut rt);
    assert_eq!(rt.state.metrics().bold_weight, 900.);
    assert_eq!(
        helper(&rt).as_deref(),
        Some("This font has no heavier weight for Automatic to draw.")
    );
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(400)));
    rt.update(|s, _| s.fonts.weights = &[200, 300, 350, 400, 600, 700]);
    settle(&mut rt);

    // A chosen weight is used as given, lighter than ordinary text's included.
    choose(&mut rt, "bold-weight", "Light");
    assert!(on_settings(&rt));
    assert_eq!(rt.state.settings.terminal.font.bold_weight, Some(300));
    assert_eq!(rt.state.metrics().bold_weight, 300.);
    assert_eq!(saved_font(&rt)["bold_weight"], 300);
    assert!(shown(&rt, "The weight of text a program marks bold."));
    assert!(helper(&rt).is_none());
    // The family changes to one without it: it stays listed and says so.
    rt.update(|s, _| s.fonts.weights = &[400, 700]);
    settle(&mut rt);
    assert_eq!(
        options(&mut rt, "bold-weight"),
        ["Automatic", "Light (not listed)", "Regular", "Bold"]
    );
    assert_eq!(rt.state.metrics().bold_weight, 300.);
    // The Terminal page's row says what is away from its default.
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!(shown(&rt, "Bold weight Light"));
    tap(&mut rt, "open-advanced-font");

    // Automatic again: the key leaves the file.
    choose(&mut rt, "bold-weight", "Automatic");
    assert_eq!(rt.state.settings.terminal.font.bold_weight, None);
    assert!(saved_font(&rt).get("bold_weight").is_none());
    assert_eq!(rt.state.metrics().bold_weight, 700.);
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// A size a pane's worker was told: (columns, rows, cell width, cell height).
type Size = (u16, u16, u16, u16);

/// Everything the panes' workers were sent, in order, by pane: the size of a resize, and
/// None for anything else (a key, a paste, a mouse report: input a program would see).
fn terminal_commands(sent: &flume::Receiver<HostCommand>) -> Vec<(String, Option<Size>)> {
    sent.try_iter()
        .filter_map(|c| match c {
            HostCommand::Terminal { block, command, .. } => Some((
                block,
                match command {
                    Command::Resize(cols, rows, w, h) => Some((cols, rows, w, h)),
                    _ => None,
                },
            )),
            _ => None,
        })
        .collect()
}

/// The split tab on screen with Settings → Terminal over it: this client sizes `block:b`
/// and another client sizes `block:c`. Terminals start in bundled IBM Plex Mono, by the
/// road a font change takes. A pane this client sizes shows nothing until its server
/// answers at the size it was told, which this fixture's server never does, so what is
/// drawn is read from `block:c` and what is told from `block:b`.
fn split_under_settings() -> (
    Runtime<Workspace>,
    flume::Receiver<HostCommand>,
    flume::Receiver<HostCommand>,
) {
    let (mut ws, host) = tabbed_workspace("split");
    let (sender, sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:b", &sender, b"$ hello");
    framed_terminal(&mut ws, "block:c", &sender, b"$ hello");
    let owned = ws.term_key("block:b");
    ws.terminals[&owned].connection.model.lock().unwrap().owner = true;
    ws.settings.font_family = "IBM Plex Mono".into();
    ws.fonts.requested = "IBM Plex Mono".into();
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Terminal);
    let mut rt = runtime_at(ws, (1440., 1000.));
    rt.update(|s, tx| s.apply_fonts(tx));
    settle(&mut rt);
    assert_eq!(rt.state.fonts.terminal, Some("IBM Plex Mono"));
    terminal_commands(&sent);
    host.try_iter().count();
    (rt, sent, host)
}

/// The size an owner tells its server for a pane's rectangle and a cell.
fn told(pane: [f32; 4], (cw, ch): (f32, f32)) -> Option<Size> {
    Some((
        (pane[2] / cw).floor() as u16,
        (pane[3] / ch).floor() as u16,
        cw.ceil() as u16,
        ch.ceil() as u16,
    ))
}

/// The text style of the pane's row of text, as it is drawn.
fn row_style(rt: &Runtime<Workspace>, block: &str) -> rune::ResolvedTextStyle {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains(&format!("g{block}")))
        // One run in a fixed-pitch family; a character an element in a proportional one.
        .find_map(|e| {
            e.text_style
                .filter(|_| e.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
        })
        .unwrap_or_else(|| panic!("{block} draws its text"))
}

#[test]
fn a_family_chosen_in_settings_reaches_open_panes_at_once_and_only_an_owner_is_resized() {
    let (mut rt, sent, host) = split_under_settings();
    let (owned, other) = (rt.state.term_key("block:b"), rt.state.term_key("block:c"));
    let unowned = rt.state.terminals[&other].rect;
    let plex = rt.state.metrics().cell;
    // Layout places on 1/64 pt.
    let cursor = |rt: &Runtime<Workspace>| rect(rt, "gblock:c/cursor")[2];
    assert!(
        (cursor(&rt) - plex.0).abs() < 0.02,
        "{} of {plex:?}",
        cursor(&rt)
    );
    let family = |rt: &Runtime<Workspace>| row_style(rt, "block:c").family;
    assert_eq!(family(&rt).as_deref(), Some("IBM Plex Mono"));

    // Inter is bundled and proportional: another advance, so another cell.
    choose_font(&mut rt, "Inter");
    let inter = rt.state.metrics().cell;
    assert!(
        (inter.0 - plex.0).abs() > 0.5,
        "a different cell: {plex:?} then {inter:?}"
    );
    assert_eq!(inter.1, plex.1, "the rows follow the size alone");
    // The pane this client sizes is told its new columns once, with the cell the window
    // measures now; the other is told nothing; and nothing is typed into either.
    assert_eq!(
        terminal_commands(&sent),
        [(
            "block:b".to_owned(),
            told(rt.state.terminals[&owned].rect, inter)
        )]
    );
    assert!(host.try_iter().next().is_none(), "nothing is asked of Rex");
    // The pane another client sizes is drawn in the new family on the new grid, without
    // a relaunch, in the rectangle it had.
    assert_eq!(family(&rt).as_deref(), Some("Inter"));
    assert!(
        (cursor(&rt) - inter.0).abs() < 0.02,
        "{} of {inter:?}",
        cursor(&rt)
    );
    assert_eq!(rt.state.terminals[&other].rect, unowned);
    // The picker closed onto Settings with no notice to reopen anything.
    assert!(on_settings(&rt) && rt.state.notices.is_empty());

    // Back again: the owner is told the size it had.
    choose_font(&mut rt, "IBM Plex Mono");
    assert_eq!(rt.state.metrics().cell, plex);
    assert_eq!(
        terminal_commands(&sent),
        [(
            "block:b".to_owned(),
            told(rt.state.terminals[&owned].rect, plex)
        )]
    );
    assert!(host.try_iter().next().is_none());
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_weight_change_redraws_open_panes_and_tells_no_one_a_size_when_the_cell_is_the_same() {
    let (mut rt, sent, host) = split_under_settings();
    let cell = rt.state.metrics().cell;
    assert_eq!(options(&mut rt, "font-weight"), ["Regular", "Medium"]);
    assert_eq!(row_style(&rt, "block:c").weight, 400.);
    choose(&mut rt, "font-weight", "Medium");
    tap(&mut rt, "open-advanced-font");
    tap(&mut rt, "font-italic");
    let style = row_style(&rt, "block:c");
    assert_eq!((style.weight, style.italic), (500., true));
    // IBM Plex Mono's Medium is as wide as its Regular: the grid is the same, so no
    // terminal is told a size, owned or not, and nothing is typed.
    assert_eq!(rt.state.metrics().cell, cell);
    assert!(terminal_commands(&sent).is_empty());
    assert!(host.try_iter().next().is_none(), "nothing is asked of Rex");
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_fallback_list_change_reaches_the_window_at_once_and_never_resizes() {
    let (mut rt, sent, host) = split_under_settings();
    let cell = rt.state.metrics().cell;
    rt.update(|s, tx| s.open_advanced_fonts(tx));
    settle(&mut rt);
    tap(&mut rt, "fallback-add");
    choose_family(&mut rt, "Inter");
    assert_eq!(rt.state.settings.font_fallbacks, ["Inter"]);
    assert_eq!(
        rt.font_families().1,
        "'IBM Plex Mono', 'Inter', 'Symbols Nerd Font'"
    );
    // A fallback only supplies glyphs the primary lacks: the cell is the primary's.
    assert_eq!(rt.state.metrics().cell, cell);
    tap(&mut rt, "fallback-remove:Inter");
    assert_eq!(rt.font_families().1, "'IBM Plex Mono', 'Symbols Nerd Font'");
    assert!(terminal_commands(&sent).is_empty());
    assert!(host.try_iter().next().is_none(), "nothing is asked of Rex");
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// Real fonts: the Typography card and a pane before and after a weight change, and after a
/// family change, in a family with several weights. The pane is one another client sizes,
/// since a fixture's server never answers a size this client tells it. Run alone with `REX_TEST_SNAP_DIR`
/// (`REX_358_MINIMUM=1` for 640×480; `REX_358_FAMILY` names another family).
#[test]
#[ignore = "real-font capture; run alone with REX_TEST_SNAP_DIR and CaskaydiaMono Nerd Font Mono"]
fn font_weights_draw() {
    let size = if std::env::var_os("REX_358_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let family = std::env::var("REX_358_FAMILY")
        .unwrap_or_else(|_| "CaskaydiaMono Nerd Font Mono".to_owned());
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let (mut ws, _host) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(
        &mut ws,
        "block:a",
        &sender,
        "~/rex main $ cargo test\r\n\
         \u{1b}[1mrunning 12 tests\u{1b}[0m  \u{1b}[3mitalic\u{1b}[0m  \u{1b}[1;3mbold italic\u{1b}[0m\r\n\
         ┌──┐ ██ \u{e0b0} \u{f07b} 世界\r\n\
         └──┘ ██ \u{1b}[1mwarning\u{1b}[0m: unused"
            .as_bytes(),
    );
    let fonts = crate::app::fonts::load(&family, &[]);
    assert_eq!(
        fonts.terminal,
        Some(family.as_str()),
        "{family} is installed"
    );
    assert!(fonts.weights.len() > 2, "{:?}", fonts.weights);
    ws.settings.font_family.clone_from(&family);
    ws.fonts.requested.clone_from(&family);
    ws.fonts.load = crate::app::fonts::load;
    ws.fonts.drawn_in(&fonts);
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 2.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    rt.on_key = Some(crate::app::input::on_key);
    rt.poll = Some(crate::app::poll);
    settle(&mut rt);
    let name = |state: &str| format!("font-weights-{state}-{}x{}", size.0, size.1);
    let regular = camera.snap(&mut rt, &name("pane-regular"));

    // A lighter ordinary weight, and bold 300 heavier than it.
    let light = fonts.weights[0];
    rt.update(|s, _| s.edit_typography(|font| font.set_weight(light)));
    settle(&mut rt);
    let lighter = camera.snap(&mut rt, &name("pane-light"));
    assert!(
        lighter != regular,
        "the open pane is redrawn in the new weight"
    );
    rt.update(|s, _| s.edit_typography(|font| font.set_bold_weight(Some(light))));
    settle(&mut rt);
    let flat = camera.snap(&mut rt, &name("pane-light-bold-light"));
    assert!(flat != lighter, "bold text follows the bold weight");
    rt.update(|s, _| {
        s.edit_typography(|font| {
            font.set_bold_weight(None);
            font.set_weight(400);
        })
    });
    settle(&mut rt);
    assert!(
        camera.snap(&mut rt, &name("pane-regular-again")) == regular,
        "the first pixels return"
    );

    // Another installed family, live: the pane is redrawn on that family's grid.
    rt.update(|s, tx| {
        s.settings.font_family = "DejaVu Sans Mono".into();
        s.fonts.requested = "DejaVu Sans Mono".into();
        s.apply_fonts(tx);
    });
    settle(&mut rt);
    if rt.state.fonts.terminal == Some("DejaVu Sans Mono") {
        let changed = camera.snap(&mut rt, &name("pane-family-changed"));
        assert!(changed != regular);
        rt.update(|s, tx| {
            s.settings.font_family.clone_from(&family);
            s.fonts.requested.clone_from(&family);
            s.apply_fonts(tx);
        });
        settle(&mut rt);
        assert!(
            camera.snap(&mut rt, &name("pane-family-back")) == regular,
            "the first family's pixels return"
        );
    }

    // The Typography card and the Advanced page with the family's weights.
    rt.update(|s, tx| {
        s.edit_typography(|font| font.set_weight(light));
        s.perform(Intent::Settings, tx);
        s.open_section(SettingsSection::Terminal);
    });
    settle(&mut rt);
    camera.snap(&mut rt, &name("settings-card"));
    tap(&mut rt, "font-weight");
    camera.snap(&mut rt, &name("settings-weight-list"));
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    rt.update(|s, tx| s.open_advanced_fonts(tx));
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_center("bold-weight"));
    settle(&mut rt);
    camera.snap(&mut rt, &name("settings-advanced"));
    tap(&mut rt, "bold-weight");
    camera.snap(&mut rt, &name("settings-bold-weight-list"));
}
