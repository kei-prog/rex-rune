//! The frame around a Settings page: the sidebar (Search Settings over the section list, or
//! over what a search found) and the header (Back, Forward, the title and Close). The state
//! behind both is `settings_nav`.
use super::{
    keycaps::{keycap, spell},
    panel::SettingsSection,
    settings_kit::{INSET, on_return, search_box},
    settings_nav::{PAGE_INSET, header_height},
    theme::*,
    widgets::{glyph, list_highlight, match_spans},
    workspace::Workspace,
};
use rune::{Cursor, El, Icon, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{IconButton, TextInput};

/// Keys the search field takes: the arrows walk the hits and Enter opens the selected one;
/// Escape ends a search (and closes Settings when there is none). With nothing typed, Down
/// moves to the section list.
fn search_key(s: &mut Workspace, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.settings_key(ev, tx) || super::input::global_key(s, ev, tx) {
        return true;
    }
    let searching = !s.settings_nav.query().is_empty();
    match ev.key {
        Key::Down | Key::Up if searching => {
            let direction = if ev.key == Key::Down { 1 } else { -1 };
            if let Some(lit) = s.settings_nav.step_selected(direction) {
                tx.scroll_into_view(format!("settings-hit:{lit}"));
                tx.instant();
            }
        }
        Key::Down => tx.focus(
            format!("settings-section:{}", s.settings_section.key()),
            true,
        ),
        Key::Enter if searching => s.open_settings_hit(s.settings_nav.selected(), tx),
        Key::Escape if !s.settings_nav.search.text.is_empty() => s.clear_settings_search(),
        _ => return false,
    }
    true
}

/// A letter typed while the section list has focus starts a search with it.
fn type_ahead(s: &mut Workspace, ev: &KeyEvent, _: &mut Tx) -> bool {
    let Key::Text(typed) = &ev.key else {
        return false;
    };
    if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || typed.trim().is_empty() {
        return false;
    }
    s.settings_nav.search = TextEdit::new(typed.clone());
    s.settings_nav.search.focused = true;
    s.settings_search_changed();
    true
}

macro_rules! icon {
    ($name:ident, $id:literal, $($el:literal),+) => {
        static $name: Icon = Icon {
            name: $id,
            view: 20.0,
            body: concat!($("<", $el, r#" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#),+),
        };
    };
}
// The window: its toolbar across the top and the sidebar under it.
icon!(
    INTERFACE,
    "rex-settings-interface",
    r#"rect x="3" y="4" width="14" height="12" rx="3""#,
    r#"path d="M3 8h14""#,
    r#"path d="M8 8v8""#
);
// A keyboard: three keys over the space bar.
icon!(
    SHORTCUTS,
    "rex-settings-shortcuts",
    r#"rect x="2.5" y="5.5" width="15" height="9" rx="2""#,
    r#"path d="M6 8.75h.01""#,
    r#"path d="M10 8.75h.01""#,
    r#"path d="M14 8.75h.01""#,
    r#"path d="M7 11.5h6""#
);
// A plug.
icon!(
    INTEGRATIONS,
    "rex-settings-integrations",
    r#"path d="M7.5 3.5V7""#,
    r#"path d="M12.5 3.5V7""#,
    r#"path d="M5.5 7h9v2.5a4.5 4.5 0 0 1-9 0Z""#,
    r#"path d="M10 14v2.5""#
);
icon!(
    NOTIFICATIONS,
    "rex-settings-notifications",
    r#"path d="M14 8.5a4 4 0 0 0-8 0c0 2.6-.9 3.9-1.75 4.75h11.5C14.9 12.4 14 11.1 14 8.5Z""#,
    r#"path d="M8.75 16h2.5""#
);
// An arrow down onto a line.
icon!(
    UPDATES,
    "rex-settings-updates",
    r#"path d="M10 3.5V12""#,
    r#"path d="m6.5 8.5 3.5 3.5 3.5-3.5""#,
    r#"path d="M4.5 15.5h11""#
);
icon!(
    ABOUT,
    "rex-settings-about",
    r#"circle cx="10" cy="10" r="6.5""#,
    r#"path d="M10 9.5v3.75""#,
    r#"path d="M10 6.75h.01""#
);
// A flask with a line of liquid in it.
icon!(
    EXPERIMENTAL,
    "rex-settings-experimental",
    r#"path d="M7.5 3.5h5""#,
    r#"path d="M8.5 3.5v4.2L4.75 14.2A1.75 1.75 0 0 0 6.25 16.5h7.5a1.75 1.75 0 0 0 1.5-2.3L11.5 7.7V3.5""#,
    r#"path d="M6.75 12h6.5""#
);

icon!(
    HOSTS,
    "rex-settings-hosts",
    r#"circle cx="10" cy="10" r="7.25""#,
    r#"ellipse cx="10" cy="10" rx="3.25" ry="7.25""#,
    r#"path d="M3 10h14""#
);

pub(super) fn section_icon(section: SettingsSection) -> &'static Icon {
    match section {
        SettingsSection::Interface => &INTERFACE,
        SettingsSection::Terminal => &TERMINAL,
        SettingsSection::Shortcuts => &SHORTCUTS,
        SettingsSection::Integrations => &INTEGRATIONS,
        SettingsSection::Notifications => &NOTIFICATIONS,
        SettingsSection::Server => &SERVER,
        SettingsSection::Hosts => &HOSTS,
        SettingsSection::Updates => &UPDATES,
        SettingsSection::About => &ABOUT,
        SettingsSection::Experimental => &EXPERIMENTAL,
    }
}

fn tile(section: SettingsSection, on: bool) -> El {
    el().key("settings-section-tile")
        .size(24., 24.)
        .radius(6.)
        .continuous_corners()
        .fill(tint(0.07))
        .center()
        .child(glyph(
            section_icon(section),
            16.,
            rgb(if on { ink() } else { muted_on_card_inset() }),
        ))
}

/// The first section of each sidebar group after the first: the window and its colours;
/// what runs in it and reaches it; the app itself; previews that may change.
fn starts_group(section: SettingsSection) -> bool {
    matches!(
        section,
        SettingsSection::Interface
            | SettingsSection::Terminal
            | SettingsSection::Updates
            | SettingsSection::Experimental
    )
}

fn search_field(s: &Workspace) -> El {
    let nav = &s.settings_nav;
    let searching = !nav.query().is_empty();
    let mut input = TextInput::new(&nav.search)
        .placeholder("Search Settings")
        .label("Search Settings")
        .leading_icon(&SEARCH)
        .leading_icon_size(14.)
        .text_style(ui(13.))
        .height(30.)
        .plain()
        .on_edit(|s: &mut Workspace| &mut s.settings_nav.search)
        .on_change(|s: &mut Workspace, _: &mut Tx| s.settings_search_changed())
        .on_key(search_key)
        .width(None);
    if searching {
        input = input
            .active_descendant(Some(format!("settings-hit:{}", nav.selected())))
            .trailing(keycap("Esc", false));
    }
    search_box(
        "settings-search-box",
        30.,
        input.build(palette().kit()).key("settings-search"),
    )
}

/// The section list, in gapped groups, each section behind its tile.
fn sections(s: &Workspace, height: f32) -> El {
    let mut list = col()
        .key("settings-sections")
        .role("tablist")
        .focus_group()
        .on_key(type_ahead)
        .gap(2.);
    for section in SettingsSection::ALL {
        let selected = s.settings_section == section;
        let mut item = row()
            .key(format!("settings-section:{}", section.key()))
            .role("tab")
            .label(section.title())
            .w_full()
            .h(32.)
            .px(6.)
            .gap(9.)
            .center_y()
            .radius(8.)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .focusable(true)
            .focus_selected(selected)
            .focus_ring(2., 0., rgb(palette().focus_border))
            .on_press(move |s: &mut Workspace| s.navigate(section))
            .child(tile(section, selected))
            .child(
                text(section.title())
                    .font(if selected { medium(13.) } else { ui(13.) })
                    .color(rgb(if selected { ink() } else { muted_on_popover() })),
            );
        if selected {
            // Settings opens with the keyboard here, not in the search field before it.
            item = item.autofocus();
        }
        if starts_group(section) {
            item = item.mt(if height < 560. { 4. } else { 12. });
        }
        item = if selected {
            item.fill(tint(0.10)).border(1., border_strong()).px(5.)
        } else {
            item.hover(tint(0.05))
        };
        list = list.child(item);
    }
    list
}

/// What the search found, in place of the section list: a page, or a row with where it is.
fn results(s: &Workspace) -> El {
    let nav = &s.settings_nav;
    if nav.hits().is_empty() {
        return text("No settings match.")
            .key("settings-no-hits")
            .font(ui(12.5))
            .color(rgb(muted_on_popover()))
            .px(6.)
            .pt(6.);
    }
    let mut list = col()
        .key("settings-hits")
        .role("listbox")
        .label("Search results")
        .w_full()
        .gap(2.);
    for (index, hit) in nav.hits().iter().enumerate() {
        let selected = index == nav.selected();
        let label = text(hit.label.clone())
            .font(if selected { medium(13.) } else { ui(13.) })
            .color(rgb(ink()))
            .spans(match_spans(
                &hit.label,
                &hit.highlights,
                true,
                false,
                selected,
            ));
        let mut words = col().grow(1.).shrink().min_w(0.).child(if hit.row {
            label.max_lines(2)
        } else {
            label.truncate().help_when_truncated(hit.label.clone())
        });
        if !hit.place.is_empty() {
            words = words.child(
                text(hit.place.clone())
                    .font(ui(11.5))
                    .color(if selected {
                        rgb(muted_on_selected())
                    } else {
                        rgb(muted_on_popover())
                    })
                    .truncate(),
            );
        }
        let full = if hit.place.is_empty() {
            hit.label.clone()
        } else {
            format!("{} · {}", hit.label, hit.place)
        };
        let item = row()
            .key(format!("settings-hit:{index}"))
            .role("option")
            .label(full.clone())
            .help_when_truncated(full)
            .w_full()
            .min_h(if hit.place.is_empty() { 32. } else { 42. })
            .px(6.)
            .py(4.)
            .gap(9.)
            .center_y()
            .radius(8.)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .preserve_focus_on_press(true)
            .tab_index(-1)
            .on_hover(move |s: &mut Workspace| s.settings_nav.select(index))
            .on_press(move |s: &mut Workspace, tx: &mut Tx| s.open_settings_hit(index, tx))
            // The selection's slot is always there, so the row's content never moves.
            .child(if selected {
                // The search field owns focus; hits are its active descendants.
                list_highlight("sel:settings-hits", false, true)
            } else {
                el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
            })
            .children((!hit.row).then(|| tile(hit.page.section(), false)))
            .child(words)
            .children((!hit.row).then(|| {
                glyph(
                    &RIGHT,
                    14.,
                    rgb(if selected {
                        muted_on_selected()
                    } else {
                        muted_on_popover()
                    }),
                )
            }));
        list = list.child(item);
    }
    list
}

/// The sidebar keeps one scrollbar for the section list and its search replacement.
/// It lives in the trailing gutter, outside the rows' hit boxes.
pub fn sidebar(s: &Workspace, width: f32, height: f32) -> El {
    let (key, list) = if s.settings_nav.query().is_empty() {
        ("settings-sections-scroll", sections(s, height))
    } else {
        ("settings-hits-scroll", results(s))
    };
    let fx = &s.settings_nav.rail;
    let scroll = col()
        .key(key)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(10.)
        .on_scroll_offset(fx.auto_thumb(-6., 3.))
        .child(list);
    col()
        .key("settings-sidebar")
        .w(width)
        .h_full()
        .px(10.)
        .pt((header_height(height) - 30.) / 2.)
        .pb(10.)
        .gap(13.)
        .child(search_field(s))
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .child(scroll)
                .child(fx.thumb_el().key("settings-rail-thumb").radius(4.)),
        )
}

/// Back or Forward in the header: dimmed and out of reach while there is nowhere to go.
fn history_button(s: &Workspace, direction: isize) -> El {
    let (key, icon, label, arrow) = if direction < 0 {
        ("settings-back", &LEFT, "Back", "Left")
    } else {
        ("settings-forward", &RIGHT, "Forward", "Right")
    };
    let alt = super::platform::keys::alt_name();
    let keys = spell(&[vec![alt.to_owned(), arrow.to_owned()]]);
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .size(30., 28.)
        .center()
        .radius(9.)
        .continuous_corners()
        .child(glyph(icon, 16., rgb(ink())));
    if !s.settings_can_go(direction) {
        return button.opacity(0.32).disabled(true).focusable(false);
    }
    on_return(
        button
            .cursor(Cursor::Pointer)
            .hover(tint(0.08))
            .press(tint(0.12))
            .focusable(true)
            .focus_ring(2., 0., rgb(palette().focus_border))
            .help(format!("{label} · {keys}"))
            .on_press(move |s: &mut Workspace, tx: &mut Tx| {
                s.settings_history(direction, tx);
            }),
        move |s, tx| {
            s.settings_history(direction, tx);
        },
    )
}

/// The current section's title.
fn title(page: super::settings_nav::Page) -> El {
    row().grow(1.).min_w(0.).child(
        text(page.title())
            .key("settings-title")
            .font(strong(17.))
            .color(rgb(ink()))
            .truncate()
            .shrink()
            .help_when_truncated(page.title()),
    )
}

/// The header over the page: Back and Forward, the title, and Close.
pub fn header(
    s: &Workspace,
    page: super::settings_nav::Page,
    height: f32,
    line: &rune::Live<f32>,
) -> El {
    row()
        .key("settings-header")
        .h(header_height(height))
        .child(
            el().pin(Some(0.), None, Some(0.), Some(0.))
                .h(1.)
                .fill(border_subtle())
                .live_opacity(line),
        )
        .px(PAGE_INSET)
        .gap(INSET)
        .center_y()
        .child(
            chip(row())
                .key("settings-history")
                .h(28.)
                .center_y()
                .child(history_button(s, -1))
                .child(el().w(1.).h(14.).fill(tint(0.09)))
                .child(history_button(s, 1)),
        )
        .child(title(page))
        .child(
            IconButton::new(&CLOSE)
                .label("Close")
                .on_press(|s: &mut Workspace, tx: &mut Tx| s.close_panel(tx))
                .build(palette().kit())
                .key("close-settings"),
        )
}
