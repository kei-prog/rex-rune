//! A host's resolved keymap, split back into layers that this computer's Rex server can
//! resolve its own config above (#379). The server stays the only resolver: the client
//! names the layers and reads the reply, and never interprets a config file.
//!
//! Three things stay separate for every binding: who defined it (its [`Origin`]), who runs
//! it, and which pane it acts on. Only the first is decided here.
use super::{RECORDED, canonical_keys};
use rexrs::api::client::{Binding, KeymapDefault, KeymapResponse, Mode, Removal};

/// The layer a host's own config is sent as. A layer name has no colon and a config
/// source (`init.lua:12`) always has one, so no file can report this as its source.
pub const HOST_LAYER: &str = "host";

/// The layers this client declares itself: the built-in defaults, the user's file and what
/// was recorded in Settings.
const CLIENT_LAYERS: [&str; 3] = ["linux", "settings", RECORDED];

/// Who defined a binding of a layered keymap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// This client: a built-in default, `shortcuts.json` or a recording.
    Client,
    /// This computer's Rex config.
    Home,
    /// The config of the host that owns the session.
    Host,
}

/// The origin of a binding in a reply from this computer's server, by its `source`. A host's
/// bindings were sent as [`HOST_LAYER`], so the server stamps them with that name whatever
/// the host called them. A binding with no source is never taken for this computer's.
pub fn origin(source: Option<&str>) -> Origin {
    match source {
        Some(source) if CLIENT_LAYERS.contains(&source) => Origin::Client,
        Some(HOST_LAYER) | None => Origin::Host,
        Some(_) => Origin::Home,
    }
}

fn same(a: &Binding, b: &Binding) -> bool {
    a.action == b.action
        && a.args == b.args
        && a.mode == b.mode
        && canonical_keys(&a.keys) == canonical_keys(&b.keys)
}

/// A host's keymap as layers for another server to resolve under its own config.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// The `defaults` to send: the built-in defaults the host's config left in place, then
    /// the host's config as [`HOST_LAYER`].
    pub defaults: Vec<KeymapDefault>,
    /// The host layer's bindings as the host reported them, with where its config defined
    /// each. For display only.
    pub host_sources: Vec<Binding>,
    /// The modes the host's reply declared.
    pub modes: Vec<Mode>,
    empty: bool,
}

impl Chain {
    /// Whether the host's config adds nothing: nothing bound, removed, blocked or declared.
    /// This computer's own keymap is then the layered map, and no request is needed.
    pub fn is_empty(&self) -> bool {
        self.empty
    }

    /// Where the host's config defined `binding`, a binding of the host layer.
    pub fn source(&self, binding: &Binding) -> Option<&str> {
        self.host_sources
            .iter()
            .find(|held| same(held, binding))
            .and_then(|held| held.source.as_deref())
    }
}

/// Split `reply`, a host's answer to this client's own request with `sent_defaults` and
/// `overrides`, back into layers.
///
/// A binding is this client's only when its source names a layer the client sent and that
/// layer holds it. Everything else is the host's, whatever its source says, and is sent as
/// [`HOST_LAYER`]: a host cannot name a binding into another layer. The client's override
/// layers are left out, because the chained request declares them again.
pub fn split(
    reply: &KeymapResponse,
    sent_defaults: &[KeymapDefault],
    overrides: &[KeymapDefault],
) -> Chain {
    let ours = |binding: &Binding| {
        sent_defaults.iter().chain(overrides).any(|layer| {
            binding.source.as_deref() == Some(layer.name.as_str())
                && layer.bindings.iter().any(|sent| same(sent, binding))
        })
    };
    // A default one of the client's own removals took out is still the host's to keep:
    // the chained request removes it again, and finds it there to remove.
    let removed_here = |binding: &Binding| {
        let keys = canonical_keys(&binding.keys);
        overrides.iter().flat_map(|layer| &layer.removals).any(|r| {
            r.mode == binding.mode
                && canonical_keys(&r.keys) == keys
                && r.action.as_ref().is_none_or(|a| *a == binding.action)
        })
    };
    let mut kept_all = true;
    let mut defaults: Vec<KeymapDefault> = sent_defaults
        .iter()
        .map(|layer| {
            let mut layer = layer.clone();
            layer.bindings.retain(|sent| {
                let kept = removed_here(sent)
                    || reply.bindings.iter().any(|held| {
                        held.source.as_deref() == Some(layer.name.as_str()) && same(held, sent)
                    });
                kept_all &= kept;
                kept
            });
            layer
        })
        .collect();
    // The reply lists bindings in the order to try them; a layer lists them lowest first.
    let host_sources: Vec<Binding> = reply
        .bindings
        .iter()
        .rev()
        .filter(|binding| !ours(binding))
        .cloned()
        .collect();
    let mut host = KeymapDefault::new(HOST_LAYER);
    host.bindings = host_sources
        .iter()
        .cloned()
        .map(|mut binding| {
            binding.source = None;
            binding
        })
        .collect();
    for mode in &reply.modes {
        for keys in mode.blocked.iter().flatten() {
            let mut removal = Removal::new(keys.clone());
            removal.mode = Some(mode.name.clone());
            host.removals.push(removal);
        }
    }
    let empty =
        kept_all && host.bindings.is_empty() && host.removals.is_empty() && reply.modes.is_empty();
    defaults.push(host);
    Chain {
        defaults,
        host_sources,
        modes: reply.modes.clone(),
        empty,
    }
}

/// Give `merged`, this computer's reply to a chained request, the exclusive modes only the
/// host declares: a layer cannot declare a mode, so the server reports those as ordinary.
/// The host's declaration holds while the merged map still has something of the host's in
/// that mode, a binding or a blocked key.
pub fn merge_modes(merged: &mut KeymapResponse, host_modes: &[Mode]) {
    for host in host_modes.iter().filter(|mode| mode.exclusive) {
        let position = merged.modes.iter().position(|mode| mode.name == host.name);
        let blocks = position.is_some_and(|index| {
            let mut blocked = merged.modes[index].blocked.iter().flatten();
            blocked.any(|keys| host.blocked.iter().flatten().any(|held| held == keys))
        });
        let binds = merged.bindings.iter().any(|binding| {
            binding.mode.as_deref() == Some(host.name.as_str())
                && origin(binding.source.as_deref()) == Origin::Host
        });
        if !blocks && !binds {
            continue;
        }
        match position {
            Some(index) => merged.modes[index].exclusive = true,
            None => {
                merged.modes.push(Mode {
                    name: host.name.clone(),
                    exclusive: true,
                    blocked: Vec::new(),
                });
                merged.modes.sort_by(|a, b| a.name.cmp(&b.name));
            }
        }
    }
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
