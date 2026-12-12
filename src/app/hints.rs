//! Keyboard link & code hints overlay and input controller on the focused terminal pane.
use super::{
    theme::{STILL, accent, accent2, mix, on_accent, rgb},
    workspace::{HostId, Workspace},
};
use rex_rune::{
    hints::{
        HINT_ALPHABET, HintScope, HintTarget, LinkHint, collect_hints_in_viewport,
        format_copy_toast_preview,
    },
    layers,
    ports::HostLocality,
    terminal::Frame,
};
use rune::{El, Key, KeyEvent, TextStyle, Tx, el, row, text};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Registered workspace action that activates keyboard link/code hints on the focused pane.
pub const ACTION: &str = "pane.hints";

/// Active keyboard hint session tied to one focused pane and captured terminal frame/viewport.
#[derive(Clone)]
pub struct Session {
    pub key: (HostId, String),
    pub session: String,
    pub window: String,
    pub epoch: u64,
    pub frame: Arc<Frame>,
    pub display_row: u32,
    pub visible_rows: u32,
    pub visible_cols: u16,
    pub copy_only: bool,
    pub typed: String,
    pub hints: Vec<LinkHint>,
}

impl Session {
    /// Compact label for the toolbar mode chip (`hints · open`, `hints · copy · a`, etc.).
    pub fn chip_label(&self) -> String {
        let mode = if self.copy_only { "copy" } else { "open" };
        if self.typed.is_empty() {
            format!("hints · {mode}")
        } else {
            format!("hints · {mode} · {}", self.typed)
        }
    }
}

/// Validates and parses `pane.hints` action arguments (`null`, `{}`, `{"action": "open"|"copy"}`,
/// optional `"scope"` / `"target"`: `"links"|"code"|"all"`).
pub fn parse_args(args: &Value) -> Option<(bool, HintScope)> {
    if args.is_null() {
        return Some((false, HintScope::Links));
    }
    let obj = args.as_object()?;
    if !obj
        .keys()
        .all(|k| matches!(k.as_str(), "action" | "scope" | "target"))
    {
        return None;
    }
    if obj.contains_key("scope") && obj.contains_key("target") {
        return None;
    }
    let mut copy = match obj.get("action") {
        None => false,
        Some(v) => match v.as_str()? {
            "open" => false,
            "copy" => true,
            _ => return None,
        },
    };
    let scope_val = obj.get("target").or_else(|| obj.get("scope"));
    let scope = match scope_val {
        None => {
            if copy {
                HintScope::All
            } else {
                HintScope::Links
            }
        }
        Some(v) => match v.as_str()? {
            "links" => HintScope::Links,
            "code" => {
                copy = true;
                HintScope::Code
            }
            "all" => HintScope::All,
            _ => return None,
        },
    };
    Some((copy, scope))
}

fn plain_hint_char(ev: &KeyEvent) -> Option<char> {
    if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || ev.mods.logo {
        return None;
    }
    let Key::Text(s) = &ev.key else {
        return None;
    };
    let mut chars = s.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let lower = ch.to_ascii_lowercase();
    (lower.is_ascii_lowercase() && HINT_ALPHABET.contains(&(lower as u8))).then_some(lower)
}

impl Workspace {
    /// Whether keyboard link hints are currently active on any pane.
    pub fn in_link_hints(&self) -> bool {
        self.link_hints.is_some()
    }

    /// Whether keyboard link hints are currently active on `key`.
    pub fn link_hints_on(&self, key: &(HostId, String)) -> bool {
        self.link_hints.as_ref().is_some_and(|s| &s.key == key)
    }

    /// Label for the toolbar mode chip when link hints are active.
    pub fn link_hints_chip_label(&self) -> Option<String> {
        self.link_hints.as_ref().map(Session::chip_label)
    }

    /// Whether the focused pane can currently enter link hints mode.
    pub fn can_enter_link_hints(&self) -> bool {
        let model = self.model();
        if !model.connected {
            return false;
        }
        let Some(block) = self.focused_block() else {
            return false;
        };
        let Some(window) = model.window() else {
            return false;
        };
        if layers::layer_of(window, &block).is_some_and(layers::minimized) {
            return false;
        }
        let key = self.term_key(&block);
        self.terminals
            .get(&key)
            .is_some_and(|t| t.status().live && t.frame.is_some())
    }

    /// Activates keyboard link/code hints on the focused terminal pane.
    pub fn enter_link_hints(&mut self, args: &Value, tx: &mut Tx) {
        let Some((copy_only, scope)) = parse_args(args) else {
            return;
        };
        self.clear_focus_history_walk();
        let model = self.model();
        if !model.connected {
            self.inform("Link hints require a connected terminal.");
            return;
        }
        let Some(session_id) = model.selected.clone() else {
            self.inform("Link hints require a focused terminal.");
            return;
        };
        let Some(window) = model.window() else {
            self.inform("Link hints require a focused terminal.");
            return;
        };
        let Some(window_id) = window.window_id.clone() else {
            self.inform("Link hints require a focused terminal.");
            return;
        };
        let Some(block) = self.focused_block() else {
            self.inform("Link hints require a focused terminal.");
            return;
        };
        if layers::layer_of(window, &block).is_some_and(layers::minimized) {
            self.inform("Link hints require a visible terminal.");
            return;
        }
        let key = self.term_key(&block);
        let cell = self.metrics().cell;
        let Some((frame, display_row, visible_rows, visible_cols)) = self
            .terminals
            .get(&key)
            .filter(|t| t.status().live)
            .and_then(|t| {
                let frame = t.frame.clone()?;
                let display_row = t.display_row(cell) as u32;
                let visible_rows = t.visible_rows(cell) as u32;
                let visible_cols = (t.visible_cols(cell) as u16).min(frame.cols);
                Some((frame, display_row, visible_rows, visible_cols))
            })
        else {
            self.inform("Link hints require a connected terminal with content.");
            return;
        };

        let is_local = HostLocality::from_endpoint(&self.settings.hosts[self.active].endpoint)
            == HostLocality::Local;
        let place = model.places.get(&block);
        let cwd: Option<PathBuf> = place.and_then(|p| p.cwd.as_deref()).map(PathBuf::from);
        let home: Option<PathBuf> = place
            .and_then(|p| p.home.as_deref())
            .map(PathBuf::from)
            .or_else(|| {
                is_local
                    .then(|| std::env::var_os("HOME").map(PathBuf::from))
                    .flatten()
            });
        let epoch = model.connection_epoch;

        let row_end = display_row.saturating_add(visible_rows);
        let rendered_body_bg = self.term_colors().body(frame.bg, frame.bg_from_program);
        let hints = collect_hints_in_viewport(
            &frame,
            scope,
            is_local,
            cwd.as_deref(),
            home.as_deref(),
            display_row..row_end,
            visible_cols,
            Some(rendered_body_bg),
        );
        if hints.is_empty() {
            let msg = match scope {
                HintScope::Links => "No URL or file path is visible in this pane.",
                HintScope::Code => "No code block or command is visible in this pane.",
                HintScope::All => "No URL, file path, or code snippet is visible in this pane.",
            };
            self.inform(msg);
            return;
        }

        self.exit_copy_mode();
        self.exit_link_hints();
        self.cancel_layer_drag();
        self.cancel_rearrange();
        self.drop_hover = None;
        self.bindings.clear_modes();
        self.bindings.sequence.clear();
        tx.blur();
        if let Some(term) = self.terminals.get_mut(&key) {
            term.preedit.clear();
            if let Some(edit) = &mut term.search {
                edit.focused = false;
            }
        }

        self.link_hints = Some(Session {
            key,
            session: session_id,
            window: window_id,
            epoch,
            frame,
            display_row,
            visible_rows,
            visible_cols,
            copy_only,
            typed: String::new(),
            hints,
        });
        tx.instant();
    }

    /// Leaves link hints mode if active.
    pub fn exit_link_hints(&mut self) {
        self.link_hints = None;
    }

    /// Drops an active hint session if the focused pane, tab, session, host connection,
    /// displayed terminal frame, or visible viewport changed.
    pub fn reconcile_link_hints(&mut self) {
        let Some(session) = &self.link_hints else {
            return;
        };
        let model = self.model();
        let active_key = self.focused_block().map(|b| self.term_key(&b));
        let same_host = self.hosts[self.active].id == session.key.0;
        let same_pane = active_key.as_ref() == Some(&session.key);
        let same_session = model.selected.as_deref() == Some(session.session.as_str());
        let same_window = model
            .window()
            .and_then(|w| w.window_id.as_deref())
            .is_some_and(|w| w == session.window);
        let same_epoch = model.connected && model.connection_epoch == session.epoch;
        let cell = self.metrics().cell;
        let same_frame_and_viewport = self
            .terminals
            .get(&session.key)
            .filter(|t| t.status().live)
            .is_some_and(|t| {
                t.frame
                    .as_ref()
                    .is_some_and(|f| Arc::ptr_eq(f, &session.frame))
                    && t.display_row(cell) as u32 == session.display_row
                    && t.visible_rows(cell) as u32 == session.visible_rows
                    && (t.visible_cols(cell) as u16).min(session.frame.cols) == session.visible_cols
            });
        if !(same_host
            && same_pane
            && same_session
            && same_window
            && same_epoch
            && same_frame_and_viewport)
        {
            self.link_hints = None;
        }
    }

    /// Handles a key press while link hints are shown. Returns `true` when consumed.
    pub fn link_hints_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.link_hints.is_none() {
            return false;
        }
        self.reconcile_link_hints();
        let Some(session) = self.link_hints.as_mut() else {
            // Hints were invalidated by a terminal redraw/resize; swallow this key so a stale
            // label press does not leak into the underlying shell.
            tx.instant();
            return true;
        };
        match ev.key {
            Key::Escape => {
                self.exit_link_hints();
                tx.instant();
                return true;
            }
            Key::Backspace => {
                session.typed.pop();
                tx.instant();
                return true;
            }
            _ => {}
        }

        let Some(ch) = plain_hint_char(ev) else {
            // Swallow non-label keys so nothing leaks into the focused PTY while hints are open.
            return true;
        };

        session.typed.push(ch);
        let typed = session.typed.clone();
        let chosen = session
            .hints
            .iter()
            .find(|h| h.label == typed)
            .map(|h| h.target.clone());
        let still_possible = session.hints.iter().any(|h| h.label.starts_with(&typed));
        let copy_only = session.copy_only;
        let pane_key = session.key.clone();

        if let Some(target) = chosen {
            self.exit_link_hints();
            self.activate_hint_target(pane_key, target, copy_only, tx);
        } else if !still_possible {
            self.exit_link_hints();
        }
        tx.instant();
        true
    }

    fn activate_hint_target(
        &mut self,
        _pane_key: (HostId, String),
        target: HintTarget,
        copy_only: bool,
        tx: &mut Tx,
    ) {
        if copy_only {
            let text = target.copyable_string();
            let preview = format_copy_toast_preview(&text);
            tx.copy(text);
            self.inform(format!("Copied: {preview}"));
            return;
        }
        match target {
            HintTarget::CopyText(text) => {
                let preview = format_copy_toast_preview(&text);
                tx.copy(text);
                self.inform(format!("Copied: {preview}"));
            }
            HintTarget::Url(url) => {
                self.open_link(url);
            }
            HintTarget::LocalFile {
                resolved_path,
                display_path,
                ..
            } => {
                self.open_local_hint_path(&resolved_path, &display_path);
            }
            HintTarget::RemoteFile { remote_path, .. } => {
                tx.copy(remote_path.clone());
                self.inform(format!("Copied remote path: {remote_path}"));
            }
        }
    }

    fn open_local_hint_path(&mut self, resolved_path: &Path, display_path: &str) {
        #[cfg(test)]
        {
            let _ = display_path;
            self.opened_links.push(resolved_path.display().to_string());
        }
        #[cfg(not(test))]
        {
            use super::platform::open;
            let Some(cmd) = open::path_command(resolved_path) else {
                self.notify(format!(
                    "Couldn't open {display_path}: not an absolute path"
                ));
                return;
            };
            let display = display_path.to_owned();
            let handle = self.handle.clone();
            if let Err(error) = std::thread::Builder::new()
                .name("rex-open-hint-file".into())
                .spawn(move || {
                    if let Err(error) = open::run(cmd) {
                        handle.update(move |s, _| {
                            s.notify(format!("Couldn't open {display}: {error}"))
                        });
                    }
                })
            {
                self.notify(format!("Couldn't open {display_path}: {error}"));
            }
        }
    }
}

/// Renders the link/code hint badges and subtle target underlines over the terminal grid.
pub fn overlay(session: &Session, cell: (f32, f32), display_row: usize, visible_rows: usize) -> El {
    let cell_w = cell.0.max(1.);
    let cell_h = cell.1.max(1.);
    let typed_len = session.typed.len();
    let row_start = display_row as u32;
    let row_end = row_start.saturating_add(visible_rows as u32);
    let badge_bg = if session.copy_only {
        accent2()
    } else {
        accent()
    };
    let badge_fg = on_accent();
    let typed_fg = mix(badge_fg, badge_bg, 0.55);

    let mut layer = el()
        .key("link-hints-overlay")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .inert()
        .instant_changes()
        .motion(STILL);

    for (hint_idx, hint) in session.hints.iter().enumerate() {
        if !hint.label.starts_with(&session.typed) {
            continue;
        }
        // Subtle underline across every visible cell span covered by this hint.
        for (span_idx, span) in hint.spans.iter().enumerate() {
            if span.row < row_start || span.row >= row_end {
                continue;
            }
            let width = f32::from(span.end_col.saturating_sub(span.start_col)) * cell_w;
            if width <= 0. {
                continue;
            }
            let x = f32::from(span.start_col) * cell_w;
            let y = ((span.row - row_start) as f32 + 1.) * cell_h - 1.5;
            layer = layer.child(
                el().key(format!("hint-u:{hint_idx}:{span_idx}"))
                    .absolute(x, y)
                    .size(width, 1.5)
                    .fill(rgb(badge_bg).alpha(0.75))
                    .inert()
                    .motion(STILL),
            );
        }

        let Some(first) = hint
            .spans
            .iter()
            .find(|s| s.row >= row_start && s.row < row_end)
        else {
            continue;
        };
        let x = (f32::from(first.start_col) * cell_w - 2.).max(0.);
        let y = (first.row - row_start) as f32 * cell_h;
        let mut badge = row()
            .key(format!("hint-badge:{}", hint.label))
            .absolute(x, y)
            .h(cell_h.max(16.))
            .px(4.)
            .radius(4.)
            .fill(rgb(badge_bg))
            .center_y()
            .inert()
            .motion(STILL);

        for (i, ch) in hint.label.chars().enumerate() {
            let color = if i < typed_len { typed_fg } else { badge_fg };
            badge = badge.child(
                text(ch.to_ascii_uppercase().to_string())
                    .font(TextStyle::new(12., 700.).mono())
                    .color(rgb(color)),
            );
        }
        layer = layer.child(badge);
    }

    layer
}
