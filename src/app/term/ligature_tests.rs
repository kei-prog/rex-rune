use super::*;
use rex_rune::{connection::TerminalSender, terminal::Renderer};
use rune::text::{FontConfig, RichLayoutOptions, TextSystem};
use rune::{Cx, Env, Runtime};

struct Row {
    font: Typography,
    cells: Vec<Cell>,
}

fn view(s: &Row, _: &mut Cx<Row>) -> El {
    let marks = Marks {
        cursor: Some(2),
        selection: Some((4, 5)),
        search: &[(8, 9, false)],
        ..Default::default()
    };
    let metrics = metrics_for(16., &s.font);
    el().size(400., 40.).child(row_pass(
        &s.cells,
        0.,
        RowBg { frame: 0, body: 0 },
        &marks,
        &metrics,
        RowPass::All,
        &TermColors::default(),
    ))
}

fn runs(rt: &Runtime<Row>) -> Vec<(String, f32)> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text.map(|text| (text, e.rect[0])))
        .collect()
}

fn bundled_fonts(mono: &str) -> TextSystem {
    TextSystem::with_config(
        FontConfig::new()
            .fonts(rune_theme_opencode::FONTS)
            .families("Inter", mono)
            .system_fonts(false),
    )
}

#[test]
fn ligature_runs_stop_at_styles_cursor_selection_and_search_and_restore_the_plain_frame() {
    let cells = "A->B=>C!=D<=>E"
        .chars()
        .enumerate()
        .map(|(col, ch)| Cell {
            text: ch.to_string(),
            spacer_tail: false,
            explicit_bg: false,
            fg: if col == 12 { 0xffcc33 } else { 0xffffff },
            bg: 0,
            underline_color: None,
            style: Default::default(),
            link: None,
        })
        .collect();
    let mut rt = Runtime::with_text(
        Row {
            font: Typography::default(),
            cells,
        },
        view,
        (400., 40.),
        Env::new(true, 1.),
        bundled_fonts("IBM Plex Mono"),
    );
    rt.frame(1. / 60.);
    assert_eq!(runs(&rt), [("A->B=>C!=D<=>E".to_owned(), 0.)]);
    let original_frame = format!("{:?}", rt.instances);

    rt.update(|s, _| s.font.ligatures = true);
    rt.frame(1. / 60.);
    let cell = rune::text::lend(&mut rt.text, || {
        metrics_for(16., &Typography::default()).cell.0
    });
    let expected = [
        ("A-", 0),
        (">", 2),
        ("B", 3),
        ("=>", 4),
        ("C!", 6),
        ("=D", 8),
        ("<=", 10),
        (">", 12),
        ("E", 13),
    ];
    let actual = runs(&rt);
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for ((text, x), (expected, col)) in actual.iter().zip(expected) {
        assert_eq!(text, expected);
        assert!((x - col as f32 * cell).abs() <= 0.51, "{text} at {x}");
    }

    rt.update(|s, _| s.font.spacing = 1);
    rt.frame(1. / 60.);
    assert_eq!(runs(&rt).len(), 1, "spacing suspends the saved preference");
    let spaced_frame = format!("{:?}", rt.instances);
    rt.update(|s, _| s.font.ligatures = false);
    rt.frame(1. / 60.);
    assert_eq!(format!("{:?}", rt.instances), spaced_frame);

    rt.update(|s, _| s.font.spacing = 0);
    rt.frame(1. / 60.);
    assert_eq!(format!("{:?}", rt.instances), original_frame);
}

struct Grid {
    font: Typography,
    term: Term,
}

fn grid_view(s: &Grid, _: &mut Cx<Grid>) -> El {
    grid(
        "test-grid",
        &s.term,
        &metrics_for(16., &s.font),
        GridLook {
            cursor: Some(CursorLook::Hollow),
            cursor_force: None,
            blink_off: false,
            ime: None,
            colors: TermColors::default(),
        },
    )
}

fn grid_runtime(frame: Frame, ligatures: bool) -> Runtime<Grid> {
    let mut term = Term::new(Connection {
        model: Default::default(),
        commands: TerminalSender::new(flume::unbounded().0, "s".into(), "b".into()),
        wake: flume::unbounded().1,
    });
    term.rect = [0., 0., 400., 80.];
    term.frame = Some(Arc::new(frame));
    Runtime::with_text(
        Grid {
            font: Typography {
                ligatures,
                ..Default::default()
            },
            term,
        },
        grid_view,
        (400., 80.),
        Env::new(true, 1.),
        bundled_fonts("IBM Plex Mono"),
    )
}

fn row_runs(rt: &Runtime<Grid>, row: usize) -> (u64, Vec<String>) {
    let key = format!("test-grid/r{row}:All");
    let mut version = None;
    let mut runs = Vec::new();
    for element in rt.elements() {
        if let Some((memo, hash)) = element.memo
            && memo == key
            && !element.exiting
            && let Some(text) = element.text
        {
            version = Some(hash);
            runs.push(text);
        }
    }
    (version.expect("memoized terminal row"), runs)
}

fn two_row_terminal() -> ghostty_vt::Terminal {
    ghostty_vt::Terminal::new(ghostty_vt::TerminalOptions {
        cols: 8,
        rows: 2,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn a_new_osc8_boundary_rebuilds_the_grid_row_only_when_ligatures_are_on() {
    let mut terminal = two_row_terminal();
    let mut renderer = Renderer::new().unwrap();
    terminal.vt_write(b"\x1b[?25l->\r\n->");
    let first = renderer.frame(&terminal).unwrap();
    let mut plain = grid_runtime(first.clone(), false);
    plain.frame(1. / 60.);
    let plain_row = row_runs(&plain, 0);
    let mut rt = grid_runtime(first, true);
    rt.frame(1. / 60.);
    let first = row_runs(&rt, 0);
    let untouched = row_runs(&rt, 1);
    assert_eq!(first.1, ["->"]);

    terminal.vt_write(b"\x1b[1;2H\x1b]8;;https://example.test\x1b\\>\x1b]8;;\x1b\\");
    let next = renderer.frame(&terminal).unwrap();
    assert_eq!(
        next.cells[0][1].link.as_deref(),
        Some("https://example.test")
    );
    let next = Arc::new(next);
    plain.update(|s, _| s.term.frame = Some(Arc::clone(&next)));
    plain.frame(1. / 60.);
    assert_eq!(row_runs(&plain, 0), plain_row);

    rt.update(|s, _| s.term.frame = Some(next));
    rt.frame(1. / 60.);
    let rebuilt = row_runs(&rt, 0);
    assert_ne!(rebuilt.0, first.0);
    assert_eq!(rebuilt.1, ["-", ">"]);
    assert_eq!(row_runs(&rt, 1), untouched);
}

#[test]
fn toggling_ligatures_and_moving_the_cursor_rebuilds_both_affected_grid_rows() {
    let mut terminal = two_row_terminal();
    let mut renderer = Renderer::new().unwrap();
    terminal.vt_write(b"->\r\n->\x1b[1;2H");
    let mut rt = grid_runtime(renderer.frame(&terminal).unwrap(), false);
    rt.frame(1. / 60.);
    let before = [row_runs(&rt, 0), row_runs(&rt, 1)];
    assert_eq!(before[0].1, ["->"]);
    assert_eq!(before[1].1, ["->"]);

    rt.update(|s, _| s.font.ligatures = true);
    rt.frame(1. / 60.);
    let enabled = [row_runs(&rt, 0), row_runs(&rt, 1)];
    assert_ne!(enabled[0].0, before[0].0);
    assert_ne!(enabled[1].0, before[1].0);
    assert_eq!(enabled[0].1, ["-", ">"]);
    assert_eq!(enabled[1].1, ["->"]);

    terminal.vt_write(b"\x1b[2;2H");
    let moved = renderer.frame(&terminal).unwrap();
    rt.update(|s, _| s.term.frame = Some(Arc::new(moved)));
    rt.frame(1. / 60.);
    let after = [row_runs(&rt, 0), row_runs(&rt, 1)];
    assert_ne!(after[0].0, enabled[0].0);
    assert_ne!(after[1].0, enabled[1].0);
    assert_eq!(after[0].1, ["->"]);
    assert_eq!(after[1].1, ["-", ">"]);
}

#[test]
fn a_css_monospace_alias_uses_the_ascii_coverage_of_its_resolved_face() {
    let mut fonts = bundled_fonts("monospace, IBM Plex Mono");
    assert_eq!(
        fonts.resolved_family(rune::Family::Mono).as_deref(),
        Some("IBM Plex Mono")
    );
    let (generic, named) = rune::text::lend(&mut fonts, || {
        let style = metrics_for(16., &Typography::default()).style;
        let covers = crate::app::fonts::primary_covers_ascii;
        (
            covers(Some("monospace"), style),
            covers(Some("IBM Plex Mono"), style),
        )
    });
    assert!(named);
    assert_eq!(generic, named);
}

#[test]
#[ignore = "requires REX_TEST_LIGATURE_FONT pointing to a real programming ligature font"]
fn real_ligature_font_shapes_at_exact_cell_advances() {
    let path = std::env::var_os("REX_TEST_LIGATURE_FONT").expect("private font path");
    let family =
        std::env::var("REX_TEST_LIGATURE_FAMILY").unwrap_or_else(|_| "JetBrains Mono".into());
    let mut fonts = TextSystem::with_config(
        FontConfig::new()
            .with_font(std::fs::read(path).unwrap())
            .families("Inter", family)
            .system_fonts(false),
    );
    let config = Typography {
        ligatures: true,
        ..Default::default()
    };
    let size = 11. * crate::app::platform::fonts::PT_TO_PX;
    let m = rune::text::lend(&mut fonts, || metrics_for(size, &config));
    assert!(m.ligatures);
    let mut changed = 0;
    let long = format!("{}->", "M".repeat(399));
    for sample in ["->", "=>", "!=", "===", "www", "<=>", "M->M", "M!=M", &long] {
        let mut ink = Span::new(0, sample.len());
        ink.color = Some(rgb(0xffffff));
        let spans = &[ink];
        let features = rune::text::lend(&mut fonts, || ligature_span(sample, spans, &m))
            .expect("the same cell advance with ligatures on");
        let off = fonts.layout_rich(sample, spans, m.style, 1., None);
        let on = fonts.layout_rich_styled(
            sample,
            spans,
            &[features],
            m.style,
            1.,
            None,
            RichLayoutOptions::default(),
        );
        assert!(
            (on.full_width() - off.full_width()).abs() < 0.002,
            "{sample}"
        );
        if sample != long {
            assert!(
                (on.full_width() - sample.len() as f32 * m.cell.0).abs() < 0.01,
                "{sample}"
            );
        }
        let [off, on] = [off, on].map(|layout| {
            let mut ids = Vec::new();
            for line in layout.lines() {
                for run in line.runs() {
                    for cluster in run.visual_clusters() {
                        ids.extend(cluster.glyphs().map(|glyph| glyph.id));
                    }
                }
            }
            ids
        });
        if sample == long {
            assert_ne!(
                &off[399..],
                &on[399..],
                "the arrow at the end still ligates"
            );
        }
        changed += usize::from(off != on);
    }
    assert!(
        changed >= 3,
        "the installed test font must actually shape ligatures"
    );
}
