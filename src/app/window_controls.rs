//! The window's own buttons in the toolbar, where Rex draws the window's frame
//! (`platform::chrome::OWN_FRAME`): Minimize, Maximize and Close as the desktop's button
//! layout names them (`platform::chrome::buttons`), at the toolbar's left end, its right end
//! or both, set off from the toolbar's own controls by a divider.
//!
//! They are drawn as the toolbar's other buttons are, not as the desktop's own, and the end
//! button's hit area runs to the window's corner. A button the window system says this
//! window cannot use is left out, as GTK leaves it out of a header bar: a tiling compositor
//! that never minimizes or maximizes shows Close alone.
use super::{
    platform::chrome::buttons::{Button, Side},
    theme::*,
    toolbar::{ButtonTone, GAP, MARGIN, bar_button, split_fits},
    toolbar_reveal,
    workspace::Workspace,
};
use rune::{Cx, El, Tx, el, row};

/// A button's width in the bar. The end one is `MARGIN` wider, to reach the window's edge.
const WIDTH: f32 = 36.;

/// The left end's divider with its margin from the buttons before it.
const DIVIDER: f32 = 6. + 1.;

/// What the window system says of the window (`Cx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowState {
    pub maximized: bool,
    /// Whether the window can minimize and maximize; a window system that does not say
    /// counts as yes.
    pub minimize: bool,
    pub maximize: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            maximized: false,
            minimize: true,
            maximize: true,
        }
    }
}

impl WindowState {
    pub fn of<S>(cx: &Cx<S>, maximized: bool) -> Self {
        let actions = cx.window_actions();
        Self {
            maximized,
            minimize: actions.minimize != Some(false),
            maximize: actions.maximize != Some(false),
        }
    }
}

/// The buttons the toolbar draws at one end, left to right: none where the system frames the
/// window, nor in the title row of a window whose toolbar is its title bar.
fn shown(s: &Workspace, side: &Side) -> Vec<Button> {
    let window = s.window_state.get();
    side.iter()
        .filter(|button| {
            s.own_frame
                && !s.unified_title
                && match button {
                    Button::Minimize => window.minimize,
                    Button::Maximize => window.maximize,
                    Button::Close => true,
                }
        })
        .collect()
}

/// Whether the toolbar's left end holds window buttons.
pub fn at_left(s: &Workspace) -> bool {
    !shown(s, &s.window_buttons.left).is_empty()
}

/// Whether the toolbar's right end holds window buttons.
pub fn at_right(s: &Workspace) -> bool {
    !shown(s, &s.window_buttons.right).is_empty()
}

/// Whether the window's top-left and top-right corners are under a window button now, and
/// so are the button's instead of a resize band's: only while the toolbar is drawn, in its
/// row or floating. A toolbar that is hidden, or waits for the pointer, leaves both corners
/// to resizing.
pub fn corners(s: &Workspace) -> [bool; 2] {
    let drawn = toolbar_reveal::placement(s) != toolbar_reveal::Placement::None;
    [drawn && at_left(s), drawn && at_right(s)]
}

/// Where the toolbar's own controls start, from the window's edge: past its margin, or past
/// the left end's buttons, their divider and the bar's gap.
pub fn left_width(s: &Workspace) -> f32 {
    match shown(s, &s.window_buttons.left).len() {
        0 => MARGIN,
        n => MARGIN + WIDTH * n as f32 + GAP + divider_width(s),
    }
}

/// What follows the last toolbar control to the window's edge.
pub fn right_width(s: &Workspace, split: bool) -> f32 {
    match shown(s, &s.window_buttons.right).len() {
        0 => MARGIN,
        n => right_spacing(s, split) + WIDTH * n as f32 + MARGIN,
    }
}

fn divider_width(s: &Workspace) -> f32 {
    if s.settings.interface.hide_toolbar_buttons {
        0.
    } else {
        DIVIDER
    }
}

fn right_divider(s: &Workspace, split: bool) -> bool {
    !s.settings.interface.hide_toolbar_buttons || split
}

fn right_spacing(s: &Workspace, split: bool) -> f32 {
    if right_divider(s, split) {
        6. + DIVIDER
    } else {
        GAP
    }
}

/// What the two ends take, in whole points: the active tab is revealed again when either
/// changes, as the strip between them gets another width.
pub fn widths(s: &Workspace) -> [i32; 2] {
    let split = s.settings.interface.hide_toolbar_buttons && at_right(s) && split_fits(s);
    [left_width(s), right_width(s, split)].map(|w| w.round() as i32)
}

/// The points the window buttons take of the toolbar beyond Close alone at the right, which
/// is what the bar's width thresholds were set for. The bar sizes its chips and its tabs
/// for a bar that much narrower (`Workspace::bar_room`).
pub fn reserve(s: &Workspace) -> f32 {
    // Split workspace and its divider are app chrome. The toolbar's floors count them.
    let close_alone = MARGIN + right_spacing(s, false) + WIDTH + MARGIN;
    (left_width(s) + right_width(s, false) - close_alone).max(0.)
}

fn divider(key: &'static str) -> El {
    el().key(key).w(1.).h(14.).fill(border_subtle())
}

fn button(s: &Workspace, button: Button, width: f32, at_left: bool) -> El {
    let maximized = s.window_state.get().maximized;
    let (key, icon, label, help) = match button {
        Button::Minimize => (
            "minimize-app",
            &WINDOW_MINIMIZE,
            "Minimize",
            "Minimize window",
        ),
        Button::Maximize if maximized => {
            ("maximize-app", &WINDOW_RESTORE, "Restore", "Restore window")
        }
        Button::Maximize => (
            "maximize-app",
            &WINDOW_MAXIMIZE,
            "Maximize",
            "Maximize window",
        ),
        Button::Close => (
            "close-app",
            &CLOSE,
            "Close app",
            "Close app · server programs keep running",
        ),
    };
    let e = bar_button(
        key,
        icon,
        label,
        help,
        width,
        if button == Button::Close {
            ButtonTone::Close
        } else {
            ButtonTone::Plain
        },
        move |s, tx| s.window_control(button, tx),
    );
    // The bar's buttons keep their spare width on the right; at the left end it is on the
    // left, so the first one reaches the window's corner.
    if at_left { e.pr(0.).pl(width - 34.) } else { e }
}

/// The left end's buttons, then the divider: the toolbar's first child, flush with the
/// window's edge.
pub fn left(s: &Workspace) -> Option<El> {
    let buttons = shown(s, &s.window_buttons.left);
    if buttons.is_empty() {
        return None;
    }
    Some(
        row()
            .key("window-buttons-left")
            .center_y()
            .children(buttons.iter().enumerate().map(|(i, &b)| {
                let width = if i == 0 { WIDTH + MARGIN } else { WIDTH };
                button(s, b, width, true)
            }))
            .children(
                (!s.settings.interface.hide_toolbar_buttons)
                    .then(|| divider("toolbar-divider-left").ml(6.)),
            ),
    )
}

/// The divider, then the right end's buttons, the last one flush with the window's edge.
pub fn right(s: &Workspace, split: bool) -> Vec<El> {
    let buttons = shown(s, &s.window_buttons.right);
    let last = buttons.len().saturating_sub(1);
    let mut out = Vec::with_capacity(buttons.len() + 1);
    if !buttons.is_empty() && right_divider(s, split) {
        out.push(divider("toolbar-divider").mx(6.));
    }
    out.extend(buttons.iter().enumerate().map(|(i, &b)| {
        let width = if i == last { WIDTH + MARGIN } else { WIDTH };
        button(s, b, width, false)
    }));
    out
}

impl Workspace {
    /// The toolbar's width for sizing what shares it with the window buttons: the window's
    /// width divided by interface zoom, less what the window buttons take beyond Close alone.
    pub fn bar_room(&self) -> f32 {
        self.viewport[0] / self.ui_scale() - reserve(self)
    }

    /// A press on one of the window's own buttons.
    pub fn window_control(&mut self, button: Button, tx: &mut Tx) {
        #[cfg(test)]
        self.window_presses.push(button);
        match button {
            Button::Minimize => tx.minimize(),
            Button::Maximize => tx.toggle_maximized(),
            Button::Close => tx.close_window(),
        }
    }
}
