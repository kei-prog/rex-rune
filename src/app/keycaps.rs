//! One spelling for every shortcut hint: menu rows, Commands, the switcher, the sidebar's search
//! chip and tooltips. Hints are read from the effective keymap, never written out by hand, so a
//! rebind shows everywhere at once and an unbound action has no hint.
use super::{actions, compatibility, theme::*, workspace::Workspace};
use rex_rune::{connection::keymap::Snapshot, keymap::Resolved};
use rune::{El, el, row, text};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

/// A binding's chords in order, each as its keycaps: `[["Ctrl", "B"], ["C"]]` for `ctrl+b>c`.
pub type Chords = Vec<Vec<String>>;

/// A keycap's height in a 28 pt row.
const CAP: f32 = 17.;

/// Whether these arguments are what a row asks for when a command is run without them.
/// `client.focus_history.reverse` names its own scope, and that scope is the default.
fn empty_args(action: &str, args: &Value) -> bool {
    args.is_null()
        || args.as_object().is_some_and(|a| {
            a.is_empty()
                || (action == actions::FOCUS_HISTORY_REVERSE
                    && a.len() == 1
                    && a.get("scope").and_then(Value::as_str) == Some("any"))
        })
}

/// Everything a hint depends on besides the action asked for. Any change rebuilds.
#[derive(Clone, PartialEq)]
pub(super) struct Key {
    pub host: super::workspace::HostId,
    pub connected: bool,
    pub generation: u64,
    pub revision: u64,
    pub resolved: u64,
    pub layer: super::home::Layer,
    pub snapshot: usize,
}

/// One effective binding as a hint: its keycaps, spelled once, and the arguments it
/// was bound with. `alias` marks a spelling this client recognizes for another name.
struct Hint {
    chords: Chords,
    spelled: String,
    args: Value,
    alias: bool,
    /// Whether the key runs this computer's custom action rather than the host's.
    home: bool,
}

/// Every effective binding's hints, keyed by the action name they answer to, plus the
/// order `actions::effective` chose them in. Built once per keymap identity so a
/// frame's hint lookups are map reads instead of a scan and a format.
pub(super) struct Cache {
    key: Key,
    /// Indices into the cached keymap's `bindings`, highest first, as effective chose.
    /// Only tests read the order itself; hints come from `by_action`.
    #[cfg(test)]
    effective: Vec<usize>,
    by_action: HashMap<String, Vec<Hint>>,
    /// Keeps the pointer in `key.snapshot` live, so a new snapshot cannot reuse it.
    _snapshot: Option<Arc<Snapshot>>,
}

impl Cache {
    pub(super) fn new(
        key: Key,
        map: &Resolved,
        scope: actions::Scope<'_>,
        snapshot: Option<Arc<Snapshot>>,
    ) -> Self {
        let effective = actions::effective_indices_in(map, scope);
        let mut by_action: HashMap<String, Vec<Hint>> = HashMap::new();
        // Direct spellings outrank a compatibility alias, as `shortcut_chords` always did:
        // build every direct hint first, then every alias hint.
        for alias in [false, true] {
            for &index in &effective {
                let row = &map.bindings[index];
                if row.binding.mode.is_some() {
                    continue;
                }
                let Some(chords) = row.chords.as_ref() else {
                    continue;
                };
                let (name, args) = if alias {
                    let Some((name, args)) = compatibility::alias(&row.binding.action) else {
                        continue;
                    };
                    (name.to_owned(), args)
                } else {
                    (
                        row.binding.action.clone(),
                        row.binding.args.clone().unwrap_or(Value::Null),
                    )
                };
                let chords: Chords = chords.iter().map(|chord| chord.keycaps()).collect();
                let home = matches!(
                    actions::classify_in(&row.binding, scope),
                    actions::Kind::Home { .. }
                );
                by_action.entry(name).or_default().push(Hint {
                    spelled: spell(&chords),
                    chords,
                    args,
                    alias,
                    home,
                });
            }
        }
        Self {
            key,
            #[cfg(test)]
            effective,
            by_action,
            _snapshot: snapshot,
        }
    }

    pub(super) fn key(&self) -> &Key {
        &self.key
    }

    /// [`actions::effective`]'s choices as indices into this keymap's bindings.
    #[cfg(test)]
    pub(super) fn effective(&self) -> &[usize] {
        &self.effective
    }

    /// `home` picks the keys that run this computer's action (true) or the host's (false)
    /// when both define `action`; None takes either.
    fn find(&self, action: &str, args: &Value, home: Option<bool>) -> Option<&Hint> {
        let hints = self.by_action.get(action)?;
        let empty = empty_args(action, args);
        for alias in [false, true] {
            let wanted = |hint: &&Hint| hint.alias == alias && home.is_none_or(|h| hint.home == h);
            for hint in hints.iter().filter(wanted) {
                if &hint.args == args || (empty && empty_args(action, &hint.args)) {
                    return Some(hint);
                }
            }
        }
        None
    }

    fn chords(&self, action: &str, args: &Value, home: Option<bool>) -> Chords {
        self.find(action, args, home)
            .map(|hint| hint.chords.clone())
            .unwrap_or_default()
    }

    fn detail(&self, action: &str, args: &Value) -> String {
        self.find(action, args, None)
            .map(|hint| hint.spelled.clone())
            .unwrap_or_default()
    }
}

impl Workspace {
    /// The highest effective binding of `action` with `args`, or nothing when it is unbound
    /// (or bound only to a key this client cannot read).
    pub fn shortcut_chords(&self, action: &str, args: &Value) -> Chords {
        self.shortcut_hints().chords(action, args, None)
    }

    /// [`Workspace::shortcut_chords`] of a named server action: the keys that run this
    /// computer's action (`home`) or the host's own, never the other's of the same name.
    pub fn server_action_chords(&self, action: &str, home: bool) -> Chords {
        self.shortcut_hints()
            .chords(action, &Value::Null, Some(home))
    }

    /// [`Workspace::shortcut_chords`] spelled for a control: `Ctrl Shift D`.
    pub fn shortcut_detail(&self, action: &str, args: &Value) -> String {
        self.shortcut_hints().detail(action, args)
    }

    /// A tooltip for a control that runs `action`: its label, then the action's shortcut while
    /// it has one (`New tab · Ctrl Shift T`).
    pub fn shortcut_help(&self, label: &str, action: &str) -> String {
        let keys = self.shortcut_detail(action, &Value::Null);
        if keys.is_empty() {
            label.to_owned()
        } else {
            format!("{label} · {keys}")
        }
    }
}

/// The hint as text, for tooltips, accessible names and filtering: `Ctrl Shift D`, and
/// `Ctrl B, C` for a sequence.
pub fn spell(chords: &[Vec<String>]) -> String {
    chords
        .iter()
        .map(|caps| caps.join(" "))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One key on a chip. `lit` is for a selected row, where the hint is read next.
pub fn keycap(label: &str, lit: bool) -> El {
    el().h(CAP)
        .min_w(CAP)
        .px(4.)
        .center()
        .radius(4.)
        .continuous_corners()
        .fill(tint(keycap_alpha(lit)))
        .border(1., tint(0.06))
        .child(text(label.to_owned()).font(medium(10.5)).color(rgb(if lit {
            ink()
        } else {
            keycap_ink()
        })))
}

/// How wide [`keycaps`] draws `chords`, for a caller that has to decide whether the hint
/// fits. Measured with the same fonts and padding the chips use.
pub fn width(chords: &[Vec<String>]) -> f32 {
    let mut total = 0.;
    for (i, chord) in chords.iter().enumerate() {
        if i > 0 {
            // `then` has mx(2) (+4) plus the row's gap(2) on both sides (+4).
            total += rune::text::measure("then", &[], ui(10.5), None).0 + 8.;
        }
        for (j, cap) in chord.iter().enumerate() {
            if j > 0 {
                total += 2.;
            }
            total += rune::text::measure(cap, &[], medium(10.5), None).0.max(CAP) + 8.;
        }
    }
    total
}

/// The hint as keycaps, a chip a key; the chords of a sequence are joined by a quiet "then".
pub fn keycaps(chords: &[Vec<String>], lit: bool) -> El {
    let mut caps = row().gap(2.).center_y();
    for (i, chord) in chords.iter().enumerate() {
        if i > 0 {
            let color = if lit {
                muted_on_selected()
            } else {
                muted_on_popover()
            };
            caps = caps.child(text("then").font(ui(10.5)).color(rgb(color)).mx(2.));
        }
        for cap in chord {
            caps = caps.child(keycap(cap, lit));
        }
    }
    caps
}
