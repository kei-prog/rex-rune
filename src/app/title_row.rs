//! The toolbar as the window's title bar (`platform::chrome::UNIFIED`, macOS), laid out as
//! Rex for macOS lays out its title row: the traffic lights, the sidebar toggle, then what is
//! on screen, drag space, the session, Commands, New tab and Settings, and at the far end a
//! lone pane's own buttons.
//!
//! What is on screen is the session's tabs while they are in the
//! toolbar, and otherwise the focused pane's program, name and directory (`sq ~`). A tab with
//! one pane has no header row of its own: its header is this row (`pane_header::in_title`).
//! Split panes keep theirs, which name each pane and mark the focused one.
//!
//! The row moves the window, except on its controls, and a double-click on its empty space
//! does what the system's setting for title bars says.
use super::{
    activity::{PaneProgram, pane_activity, tab_progress},
    pane_header,
    panel::Intent,
    panes, tab_icons,
    theme::*,
    toolbar::{self, tab_track},
    toolbar_reveal::bar_height,
    widgets::{chrome_button, chrome_button_in},
    workspace::Workspace,
};
use rune::{El, el, row, text};

/// A control's square in the row.
const CONTROL: f32 = 28.;

/// Where the row's own content starts: past the traffic lights, or at the outer margin in
/// full screen, where the system hides them.
pub(super) fn leading(s: &Workspace) -> f32 {
    if s.title_inset > 0. {
        s.title_inset / s.ui_scale() + 8.
    } else {
        toolbar::MARGIN
    }
}

pub(super) fn merged(s: &Workspace) -> bool {
    s.model()
        .window()
        .is_some_and(|w| pane_header::in_title(s, w))
        && s.focused_block().is_some()
}

pub(super) fn has_strip(s: &Workspace) -> bool {
    s.focused_key()
        .and_then(|key| s.terminals.get(&key))
        .is_some_and(|t| !t.status().live)
}

/// Whether `title` ends with the whole of `path`, not only its last letters.
pub(super) fn ends_in_path(title: &str, path: &str) -> bool {
    title
        .strip_suffix(path)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with(['/', ' ', ':']))
}

/// The name and directory can yield to a status word, but its gap and
/// the optional program glyph still occupy space.
pub(super) fn title_floor(s: &Workspace, merged: bool) -> f32 {
    if merged
        && let Some(block) = s.focused_block()
        && let Some((word, _)) = panes::pane_word_of(s, s.model(), &block)
    {
        let icons = s.settings.interface.tab_icon_count.min(1);
        return rune::text::measure(&word, &[], medium(11.5), None).0.ceil()
            + 8.
            + tab_icons::leading_width(usize::from(icons));
    }
    28.
}

/// The focused pane as the window's title: its program's glyph, its name, and the directory
/// its program is in where the name doesn't already say. `merged` is the lone pane whose
/// header this row is, which also shows its activity word and progress here.
fn title(s: &Workspace, merged: bool, shortfall: f32) -> Option<El> {
    let model = s.model();
    let block = s.focused_block().filter(|_| model.window().is_some())?;
    let name = s.pane_name(&block);
    // A shell's title usually ends in the directory already, perhaps more of it than the
    // shortened one.
    let dir = model
        .directory_of(&block)
        .filter(|dir| !ends_in_path(&name, dir.trim_start_matches("…/")));
    let icons = tab_icons::icons_of(
        &[PaneProgram::of(model, &block)],
        s.settings.interface.tab_icon_count.min(1),
    );
    let lit = s.window_focused;
    let menu_id = block.clone();
    let mut t = row()
        .key("title")
        .min_w((title_floor(s, merged) - shortfall).max(28.))
        .shrink()
        .h(CONTROL)
        .gap(8.)
        .center_y()
        .on_secondary_press(move |s: &mut Workspace, p, _| {
            s.pane_menu(menu_id.clone(), Some((p.x, p.y)))
        });
    if merged
        && s.settings.notifications.show_in_tabs
        && let Some(progress) = tab_progress(&pane_activity(model, &block))
    {
        t = t.child(super::activity::progress_bar(
            format!("pane-progress:{block}"),
            progress,
            if shortfall > 0. { 4. } else { 14. },
        ));
    }
    if shortfall > 0.
        && merged
        && let Some(word) = panes::pane_word(s, &block, 11.5)
    {
        return Some(
            t.label(name.clone())
                .help(name)
                .child(word.truncate().shrink()),
        );
    }
    t = tab_icons::append(
        t,
        "title-icon",
        &icons,
        lit,
        s.settings.interface.tab_icon_color,
        1.,
    );
    let mut words = row().min_w(0.).shrink().gap(6.).center_y().child(
        text(name.clone())
            .key("title-name")
            .font(medium(12.5))
            .color(rgb(if lit { ink() } else { muted() }))
            .truncate()
            .help_when_truncated(name)
            .shrink(),
    );
    if let Some(dir) = dir {
        words = words.child(
            text(dir)
                .key("title-directory")
                .font(ui(12.5))
                .color(rgb(muted()))
                .truncate()
                .shrink(),
        );
    }
    t = t.child(words);
    if merged {
        t = t.children(panes::pane_word(s, &block, 11.5));
    }
    Some(t)
}

/// The row's start: past the traffic lights, the sidebar toggle.
fn start(s: &Workspace) -> El {
    row()
        .key("toolbar")
        .w_full()
        .h(bar_height(s))
        .pl(leading(s))
        .pr(8.)
        .gap(6.)
        .center_y()
        .window_drag()
        .children((!s.settings.interface.hide_toolbar_buttons).then(|| {
            chrome_button(
                "toggle-sidebar",
                &SIDEBAR,
                &s.shortcut_help("Toggle sidebar", "client.sidebar.toggle"),
                CONTROL,
                |s, tx| s.perform(Intent::Sidebar, tx),
            )
        }))
}

/// The title row where the toolbar has its row (or floats it over the title strip).
pub fn title_row(s: &Workspace) -> El {
    let tabs = toolbar::has_tab_track(s);
    let fill = tabs && s.settings.interface.tabs_fill_available_space;
    let hide_buttons = s.settings.interface.hide_toolbar_buttons;
    let budget = toolbar::shortfall(s);
    let split = workspace_split(s);
    let divider = !hide_buttons || split.is_some();
    let bar = start(s)
        .gap(budget.title_gap)
        .children((s.slots.in_workspace() && !hide_buttons).then(|| toolbar::identity(s, &budget)))
        .children(if tabs {
            Some(tab_track(s, 26., 24.))
        } else if s.slots.in_workspace() {
            None
        } else {
            // Keep the status word a full gap away from the first live chip.
            title(s, merged(s), budget.title_shortfall)
                .map(|title| title.mr(toolbar::GAP - budget.title_gap))
        })
        .children(toolbar::live_chips(s, &budget))
        // Always some window to drag, outside the tabs.
        .child(
            el().key("title-drag")
                .grow(if fill { 0. } else { 1. })
                .min_w(48.)
                .h_full(),
        )
        .children((!hide_buttons && !s.slots.in_workspace()).then(|| toolbar::identity(s, &budget)))
        .children(split);
    let bar = if hide_buttons {
        bar
    } else {
        app_buttons(s, bar)
    };
    pane_end(s, bar, divider, budget.compact_actions)
}

fn workspace_split(s: &Workspace) -> Option<El> {
    toolbar::split_fits(s).then(|| {
        chrome_button_in(
            "workspace-split",
            &WORKSPACE_GRID,
            "Split workspace",
            &super::toolbar::workspace_split_help(s),
            CONTROL,
            rgb(muted()),
            super::toolbar::workspace_split_press,
        )
        .fill(tint(if s.slots.in_workspace() { 0.06 } else { 0. }))
        .on_secondary_press(|s: &mut Workspace, _, _| s.open_workspace_split_menu())
    })
}

fn app_buttons(s: &Workspace, bar: El) -> El {
    bar.child(chrome_button(
        "commands",
        &COMMAND,
        &s.shortcut_help("Commands, sessions and tabs", "client.palette.toggle"),
        CONTROL,
        |s, _| s.picker(false),
    ))
    .child(toolbar::new_tab_button(s))
    .child(chrome_button(
        "settings",
        &SETTINGS,
        &s.shortcut_help("Settings", "client.settings"),
        CONTROL,
        |s, tx| s.perform(Intent::Settings, tx),
    ))
}

/// A congested title row leaves Retry over the terminal. Find must then
/// clear that same strip just as it does when a pane header is hidden.
pub(super) fn retry_floats(s: &Workspace) -> bool {
    super::toolbar_reveal::placement(s) != super::toolbar_reveal::Placement::None
        && toolbar::shortfall(s).compact_actions
}

/// The lone pane's own buttons at the row's far end, when its header is this row, set off
/// from the window's controls by a `divider`.
fn pane_end(s: &Workspace, bar: El, divider: bool, compact: bool) -> El {
    let model = s.model();
    let (Some(window), Some(block)) = (
        model.window().filter(|w| pane_header::in_title(s, w)),
        s.focused_block(),
    ) else {
        return bar;
    };
    let width = s.viewport[0] / s.ui_scale();
    // The compact cluster leaves Retry on the terminal, in the same floating
    // position it uses with a hidden pane header.
    bar.children(
        (!compact)
            .then(|| panes::strip(s, &block, width, &s.metrics()))
            .flatten(),
    )
    .children((divider && !compact).then(|| {
        el().key("title-divider")
            .w(1.)
            .h(14.)
            .mx(3.)
            .fill(border_subtle())
    }))
    .child(pane_header::actions(
        s,
        window,
        &block,
        if compact { 0. } else { width },
        true,
    ))
}

/// The title strip while the toolbar has no row of its own: the traffic lights, the sidebar
/// toggle and the focused pane's title, so the window can still be moved and named, the live
/// status chips that float elsewhere, and a lone pane's buttons, as in the title row.
pub fn title_strip(s: &Workspace) -> El {
    let bar = start(s)
        .key("title-strip")
        .children(title(s, merged(s), 0.))
        .children(toolbar::floating_status(s))
        .child(el().key("title-drag").grow(1.).min_w(48.).h_full());
    pane_end(s, bar, false, false)
}
