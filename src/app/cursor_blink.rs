//! The cursor's blink (Settings → Terminal → Blink speed, off by default). One clock serves
//! the one cursor that blinks: the cursor of the pane that has the keyboard, or the Cursor
//! preview while Settings → Terminal is open. Every other cursor stays as it was: an
//! inactive pane's and an unfocused window's hollow block, copy mode's cursor, a cursor the
//! program hid, and a cursor the program asked to keep steady (DECSCUSR 2, 4 or 6, or a mode
//! 12 reset) unless Force style overrules the program.
//!
//! The poll hook owns the phase, on Rune's clock, and keeps one keyed wake at the next phase
//! change: a new cycle replaces it and a cursor that stops blinking cancels it, so a steady
//! cursor costs no timer and no frame. The cursor is drawn again
//! at once when something is typed into its pane, when it moves or when its row changes, and
//! blinks again half a cycle later. A blink is the cursor element there or not there in one
//! frame; it never fades.
use super::{
    panel::{PanelKind, SettingsSection},
    workspace::{HostId, Workspace},
};
use rune::{Tx, WakeKey};
use std::cell::Cell;

/// The blink's one wake: re-armed in place, never accumulated.
const WAKE: WakeKey = WakeKey::new(0x0062_6c69_6e6b);

#[derive(Default)]
pub struct CursorBlink {
    /// The pane whose cursor blinks; none while the Settings preview does, or nothing.
    pane: Option<(HostId, String)>,
    /// When the cycle began on Rune's clock, in seconds; none begins one at the next poll.
    since: Option<f64>,
    /// Whether a cursor blinks now. The timer is armed only while it does.
    running: bool,
    /// The half of a cycle the cursor is not drawn in. Never set unless `running`.
    hidden: bool,
    /// Whether the system asked for reduced motion when the view last ran.
    pub reduced_motion: Cell<bool>,
    /// Whether the Cursor preview of Settings → Terminal is on screen, as Rune last said.
    pub preview_shown: bool,
}

impl CursorBlink {
    /// Whether the pane `key` leaves its cursor out of this frame.
    pub fn hides(&self, key: &(HostId, String)) -> bool {
        self.hidden && self.pane.as_ref() == Some(key)
    }

    /// Whether the Settings preview leaves its cursor out of this frame.
    pub fn hides_preview(&self) -> bool {
        self.hidden && self.pane.is_none()
    }

    /// Draw the cursor now and begin a new cycle at the next poll.
    fn restart(&mut self) {
        self.hidden = false;
        self.since = None;
    }

    /// Something was typed into the pane with the keyboard: its cursor is drawn now and for
    /// the next half cycle.
    pub fn typed(&mut self) {
        if self.running && self.pane.is_some() {
            self.restart();
        }
    }

    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running
    }
}

/// The half of a `cycle` the cursor is drawn in, in milliseconds: the first, and the longer
/// one when the cycle is odd.
fn shown_ms(cycle: u64) -> u64 {
    cycle.div_ceil(2)
}

impl Workspace {
    /// The length of a blink in milliseconds and the pane whose cursor blinks (none: the
    /// Settings preview), or none when no cursor blinks now. A cursor blinks only in a
    /// focused window that is on screen, without the system's reduced motion, and only
    /// where the keyboard goes: an open panel leaves every pane's cursor hollow and steady.
    fn blink_target(&self, tx: &Tx) -> Option<(u64, Option<(HostId, String)>)> {
        let cycle = u64::from(self.settings.terminal.blink_cycle_ms()?);
        if !self.window_focused || self.cursor_blink.reduced_motion.get() || !tx.window_visible() {
            return None;
        }
        let Some(panel) = &self.panel else {
            let key = self.focused_key()?;
            let term = self.terminals.get(&key)?;
            let (forced, cell) = (self.settings.terminal.cursor_force, self.metrics().cell);
            return term
                .cursor_may_blink(forced, cell)
                .then_some((cycle, Some(key)));
        };
        (matches!(panel.kind, PanelKind::Settings) && self.cursor_blink.preview_shown)
            .then_some((cycle, None))
    }

    /// Whether Settings → Terminal is mounted, under a list or form of its own included.
    fn terminal_page_mounted(&self) -> bool {
        self.settings_page() == SettingsSection::Terminal
            && self.panel.as_ref().is_some_and(|panel| {
                matches!(panel.kind, PanelKind::Settings)
                    || super::settings_kit::has_settings_ancestor(panel)
            })
    }

    /// Steps the blink to `clock` (seconds) and asks to be woken at the next phase change.
    /// True when a cursor has to be drawn or left out, so the view runs again.
    pub(super) fn poll_cursor_blink(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let was = self.cursor_blink.hidden;
        // A preview that is gone reports nothing more: the next one says when it shows.
        if self.cursor_blink.preview_shown && !self.terminal_page_mounted() {
            self.cursor_blink.preview_shown = false;
        }
        let Some((cycle, pane)) = self.blink_target(tx) else {
            let blink = &mut self.cursor_blink;
            if blink.running {
                tx.cancel_wake(WAKE);
            }
            (blink.pane, blink.since, blink.running, blink.hidden) = (None, None, false, false);
            return was;
        };
        let blink = &mut self.cursor_blink;
        if !blink.running || blink.pane != pane {
            // A cursor that starts to blink, or takes the keyboard, starts drawn.
            blink.restart();
        }
        (blink.pane, blink.running) = (pane, true);
        let since = *blink.since.get_or_insert(clock);
        let run = ((clock - since).max(0.) * 1000.).round() as u64;
        let (elapsed, shown) = (run % cycle, shown_ms(cycle));
        blink.hidden = elapsed >= shown;
        // The same deadline for a whole phase, so asking again on every poll changes nothing.
        let next = run - elapsed + if blink.hidden { cycle } else { shown };
        tx.wake_at_key(WAKE, since + next as f64 / 1000.);
        blink.hidden != was
    }

    /// The cursor of `key`'s pane moved or its row changed: it is drawn now and for the next
    /// half cycle.
    pub(super) fn cursor_touched(&mut self, key: &(HostId, String)) {
        if self.cursor_blink.running && self.cursor_blink.pane.as_ref() == Some(key) {
            self.cursor_blink.restart();
        }
    }
}
