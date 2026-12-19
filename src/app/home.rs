//! This computer's Rex config in every session (#379).
//!
//! "Home" is the saved host on this user's own socket, and only while it is already
//! connected with a current keymap: nothing is probed, started or connected for this. While
//! it is, its config is layered over the keymap of every session on another host, lowest
//! first: the built-in defaults, that host's Rex config, this computer's Rex config,
//! `shortcuts.json`, recorded shortcuts.
//!
//! The servers stay the only resolvers. Every host still gets today's `client.keymap`
//! request. [`Workspace::sync_merged`] splits a host's reply back into layers
//! (`rex_rune::keymap::chain`) and asks the home worker to resolve its config above them;
//! [`Workspace::keymap_for`] says which map is in effect for a host, and every reader
//! (dispatch, modes, hints, Commands, Settings) asks it. Nothing of this computer's config
//! is sent to another host.
use super::{
    actions::{self, Scope, Unreachable},
    workspace::{HostId, HostState, Workspace},
};
use rex_rune::connection::{HostModel, keymap::Merged};
use rex_rune::{
    connection::{
        HostCommand,
        keymap::{MergeDeclaration, MergeKey, Snapshot},
        relay,
    },
    keymap::{
        Resolved,
        chain::{self, Origin},
    },
    settings::Settings,
};
use rexrs::api::client::{KeymapResponse, Mode};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

/// The switch's name in Settings, Shortcuts.
pub const SWITCH: &str = "Use this computer's Rex config in every session";

/// Which keymap is in effect for a host's sessions. A pending key sequence and a key mode
/// belong to one of these, and end where it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    /// The host's own keymap, or the client's fallback: as without this feature.
    #[default]
    Own,
    /// This computer's own keymap, for a host whose config adds nothing or that has not
    /// answered: `revision` is the home host's keymap revision.
    Home { revision: u64 },
    /// This computer's config resolved above the host's: one result of the home worker.
    Merged { serial: u64 },
}

/// The keymap in effect for one host's sessions.
#[derive(Clone, Copy)]
pub struct Effective<'a> {
    pub resolved: &'a Resolved,
    /// The reply `resolved` came from; None for the client's fallback.
    pub reply: Option<&'a KeymapResponse>,
    pub scope: Scope<'a>,
    pub layer: Layer,
    /// The host's layers under a merged map, for where its config defined a binding.
    pub chain: Option<&'a chain::Chain>,
}

impl<'a> Effective<'a> {
    pub fn modes(&self) -> &'a [Mode] {
        self.reply.map_or(&[], |reply| reply.modes.as_slice())
    }
}

/// What a host's merge would be made from, and its layers once split.
struct Plan {
    key: MergeKey,
    /// None while the host's config adds nothing: this computer's own map is the answer.
    chain: Option<Arc<chain::Chain>>,
}

pub struct Home {
    /// This user's own socket. Only a saved host with exactly this endpoint is home.
    pub endpoint: String,
    plans: HashMap<HostId, Plan>,
    /// The home host's worker the merges below were declared to.
    worker: Option<HostId>,
    /// What that worker was last asked to merge for each host.
    sent: HashMap<HostId, MergeKey>,
    /// The host on screen and its layer, as last seen: a change ends sequences and modes.
    seen: Option<(HostId, Layer)>,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            endpoint: rex_rune::platform::local::default_socket_endpoint(),
            plans: HashMap::new(),
            worker: None,
            sent: HashMap::new(),
            seen: None,
        }
    }
}

/// Why this computer's config is not applied, for the switch's helper line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No saved host is on this user's own socket.
    NoHost,
    /// That host is not connected, or has not answered with a keymap.
    NotRunning,
}

impl Unavailable {
    pub fn reason(self) -> &'static str {
        match self {
            Self::NoHost => {
                "None of your hosts is this computer's own Rex server, so there is no config to apply."
            }
            Self::NotRunning => {
                "This computer's Rex server is not running, so its config is not applied. Rex Rune never starts it."
            }
        }
    }
}

/// `host`'s merge on the home worker, while it is the one `plan` asks for and was resolved
/// over the home config `base` is from: a reload asks again.
fn merged_for<'a>(
    home: &'a HostModel,
    base: &Snapshot,
    plan: &Plan,
    host: HostId,
) -> Option<&'a Arc<Merged>> {
    home.merged.get(&host.0).filter(|merged| {
        merged.key == plan.key
            && merged.reply.config.instance_id == base.reply.config.instance_id
            && merged.reply.config.hash == base.reply.config.hash
    })
}

fn own(host: &HostState, generation: u64) -> Option<&Arc<Snapshot>> {
    host.model
        .keymap
        .as_ref()
        .filter(|k| host.model.connected && k.generation == generation)
}

/// [`own`], unless the server has said its config changed since: a keymap that is being
/// replaced still runs its host's own keys, but is not layered with another host's.
fn settled(host: &HostState, generation: u64) -> Option<&Arc<Snapshot>> {
    own(host, generation).filter(|_| !host.model.keymap_refreshing)
}

/// The machine and account a host's server said it runs as.
fn machine(host: &HostState) -> Option<&str> {
    let process = host.model.server_info.process.reported()?;
    process.host_id.as_deref()
}

/// The saved host on this user's own socket, if there is one. A row linked from the shared
/// host list is never it, and neither is any `ssh://` or `https://` host.
fn index(settings: &Settings, home: &Home) -> Option<usize> {
    settings
        .hosts
        .iter()
        .position(|host| host.shared.is_none() && host.endpoint == home.endpoint)
}

/// The home host and its current keymap, while the switch is on and that host is connected
/// with a keymap that is not being replaced.
fn ready<'a>(
    hosts: &'a [HostState],
    settings: &Settings,
    home: &Home,
    generation: u64,
) -> Option<(usize, &'a Arc<Snapshot>)> {
    if !settings.local_rex_config {
        return None;
    }
    let index = index(settings, home)?;
    Some((index, settled(hosts.get(index)?, generation)?))
}

/// The keymap in effect for host `index`, from the parts of a workspace it reads, so a
/// caller that holds other parts mutably can still ask.
///
/// | State | Map |
/// | --- | --- |
/// | The host is home, the switch is off, or home is not ready | The host's own, else the client's fallback |
/// | The host runs as the same machine and account as home | The same |
/// | The host's merge is current | The merged map |
/// | The host's merge is pending or failed | The host's own |
/// | The host's config adds nothing, or the host has no keymap | Home's own map |
pub(super) fn effective<'a>(
    hosts: &'a [HostState],
    home: &'a Home,
    settings: &Settings,
    fallback: &'a Resolved,
    generation: u64,
    index: usize,
) -> Effective<'a> {
    let host = &hosts[index];
    let snapshot = own(host, generation);
    let host_actions = snapshot.map_or(&[][..], |k| k.reply.actions.as_slice());
    let today = Effective {
        resolved: snapshot.map_or(fallback, |k| &k.resolved),
        reply: snapshot.map(|k| &k.reply),
        scope: Scope::own(host_actions),
        layer: Layer::Own,
        chain: None,
    };
    let Some((at, base)) = ready(hosts, settings, home, generation).filter(|(at, _)| *at != index)
    else {
        return today;
    };
    let home_model = &hosts[at].model;
    // A host whose own keymap is being replaced keeps it, unlayered, until the new one.
    if host.model.keymap_refreshing
        || machine(host).is_some_and(|id| machine(&hosts[at]) == Some(id))
    {
        return today;
    }
    let layered = |resolved, reply: &'a KeymapResponse, layer, chain| Effective {
        resolved,
        reply: Some(reply),
        scope: Scope {
            host: host_actions,
            home: Some(reply.actions.as_slice()),
        },
        layer,
        chain,
    };
    let homes = Layer::Home {
        revision: home_model.keymap_revision,
    };
    let Some(snapshot) = snapshot else {
        return layered(&base.resolved, &base.reply, homes, None);
    };
    let epoch = host.model.connection_epoch;
    let Some(plan) = home
        .plans
        .get(&host.id)
        .filter(|p| p.key.is(snapshot, epoch))
    else {
        return today;
    };
    if plan.chain.is_none() {
        return layered(&base.resolved, &base.reply, homes, None);
    }
    match merged_for(home_model, base, plan, host.id) {
        Some(merged) => layered(
            &merged.resolved,
            &merged.reply,
            Layer::Merged {
                serial: merged.serial,
            },
            Some(merged.chain.as_ref()),
        ),
        None => today,
    }
}

impl Workspace {
    /// The saved host on this user's own socket, connected or not.
    pub fn home_index(&self) -> Option<usize> {
        index(&self.settings, &self.home)
    }

    /// Whether hosts `a` and `b` said they run as the same machine and account, so their
    /// servers read the same config files.
    pub(super) fn same_machine(&self, a: usize, b: usize) -> bool {
        let (Some(a), Some(b)) = (self.hosts.get(a), self.hosts.get(b)) else {
            return false;
        };
        machine(a).is_some_and(|id| machine(b) == Some(id))
    }

    /// Why this computer's config cannot be applied now, whatever the switch says.
    pub fn home_unavailable(&self) -> Option<Unavailable> {
        let Some(index) = self.home_index() else {
            return Some(Unavailable::NoHost);
        };
        self.hosts
            .get(index)
            .and_then(|host| own(host, self.keymap_generation))
            .is_none()
            .then_some(Unavailable::NotRunning)
    }

    /// The keymap in effect for host `index`'s sessions; see [`effective`].
    pub fn keymap_for(&self, index: usize) -> Effective<'_> {
        effective(
            &self.hosts,
            &self.home,
            &self.settings,
            &self.local_keymap,
            self.keymap_generation,
            index,
        )
    }

    /// Turn the layering on or off. Off takes effect at once: merges are dropped, and a
    /// sequence or mode under a layered map ends.
    pub fn set_local_rex_config(&mut self, on: bool) {
        if self.settings.local_rex_config == on {
            return;
        }
        self.settings.local_rex_config = on;
        self.save();
        self.sync_merged();
    }

    /// Bring the home worker's merges in line with the hosts as they are now, then end a
    /// pending sequence and key modes if the keymap in effect on screen is another one.
    /// Called wherever a host's model, the host list, the keymap generation or the switch
    /// changes. Only this computer's worker is ever sent anything, and only a
    /// `client.keymap` request: no connection, session or server is touched.
    pub(super) fn sync_merged(&mut self) {
        let generation = self.keymap_generation;
        let ready = ready(&self.hosts, &self.settings, &self.home, generation).map(|(at, _)| at);
        let mut plans = HashMap::new();
        for (index, host) in self.hosts.iter().enumerate() {
            let (Some(home), Some(snapshot)) = (ready, settled(host, generation)) else {
                continue;
            };
            if index == home
                || machine(host).is_some_and(|id| machine(&self.hosts[home]) == Some(id))
            {
                continue;
            }
            let epoch = host.model.connection_epoch;
            let plan = match self.home.plans.remove(&host.id) {
                Some(plan) if plan.key.is(snapshot, epoch) => plan,
                _ => {
                    let chain = chain::split(
                        &snapshot.reply,
                        &[rex_rune::keymap::defaults()],
                        &super::recorder::layers(&self.settings),
                    );
                    Plan {
                        key: MergeKey::of(snapshot, epoch),
                        chain: (!chain.is_empty()).then(|| Arc::new(chain)),
                    }
                }
            };
            plans.insert(host.id, plan);
        }
        self.home.plans = plans;
        // A stopped home keeps its declarations for when it comes back; anything else that
        // ends a merge (the switch, the host, its config) drops it at once.
        let wanted = self.settings.local_rex_config;
        let home = self.home_index().filter(|_| wanted);
        // A new worker for the home host has none of the old one's declarations.
        let worker = self
            .home_index()
            .and_then(|at| Some(self.hosts.get(at)?.id));
        if self.home.worker != worker {
            self.home.worker = worker;
            self.home.sent.clear();
        }
        let mut commands = Vec::new();
        if let Some(home) = ready {
            for (id, plan) in &self.home.plans {
                let Some(chain) = &plan.chain else { continue };
                if self.home.sent.get(id) == Some(&plan.key) {
                    continue;
                }
                let base = self.keymap_declaration();
                let mut request = base.request;
                request.defaults = chain.defaults.clone();
                commands.push((
                    home,
                    HostCommand::MergedKeymap(Box::new(MergeDeclaration {
                        for_host: id.0,
                        key: plan.key.clone(),
                        request,
                        overrides: base.overrides,
                        chain: chain.clone(),
                    })),
                ));
                self.home.sent.insert(*id, plan.key.clone());
            }
        }
        // While home is away its worker keeps a declaration only for a host that is still
        // here with the keymap the declaration was made from: anything else it would ask
        // again on reconnect is another host's bindings sent for nothing.
        let (plans, hosts) = (&self.home.plans, &self.hosts);
        let still_current = |id: &HostId, key: &MergeKey| {
            let host = hosts.iter().find(|host| host.id == *id);
            host.is_some_and(|host| {
                settled(host, generation).is_some_and(|k| key.is(k, host.model.connection_epoch))
            })
        };
        let stale: Vec<HostId> = self
            .home
            .sent
            .iter()
            .filter(|(id, key)| match (ready, plans.get(*id)) {
                (Some(_), plan) => plan.is_none_or(|plan| plan.chain.is_none()),
                (None, _) => home.is_none() || !still_current(id, key),
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.home.sent.remove(&id);
            if let Some(home) = self.home_index().filter(|at| *at < self.hosts.len()) {
                commands.push((home, HostCommand::DropMergedKeymap { for_host: id.0 }));
            }
        }
        for (home, command) in commands {
            let _ = self.hosts[home].connection.commands.send(command);
        }
        self.keymap_identity_changed();
    }

    /// Run `action` of this computer's config for the session on screen, on another host:
    /// sent once to that host's worker, which waits behind what was typed there, then runs
    /// it on this computer's server with that host named as `server` (#379). Only a person's
    /// key or Commands choice comes here; a host's request never does. The action is never
    /// retried.
    pub(super) fn run_home_action(&mut self, action: String, args: Option<Value>, origin: &str) {
        // A host's remote request may run client actions, never this computer's.
        if self.remote_dispatch.is_some() || self.input_waits_for_pane() {
            return;
        }
        let index = self.active;
        let effective = self.keymap_for(index);
        let Some(home) = effective.scope.home else {
            self.inform(
                "This computer's Rex config is not applied here now, so its action was not sent.",
            );
            return;
        };
        if !home
            .iter()
            .any(|known| known.name == action && known.kind.as_deref() == Some("lua"))
        {
            self.inform("This computer's Rex config no longer defines that action.");
            return;
        }
        let Some(at) = self.home_index() else {
            return;
        };
        if !self.model().connected {
            self.inform("This computer's action was not sent: the host is not connected.");
            return;
        }
        let Some((session, block)) = self.home_action_target() else {
            self.inform("This computer's action needs a pane on screen.");
            return;
        };
        let label = self.settings.hosts[index].label.trim();
        let name = if label.is_empty() { "host" } else { label }.to_owned();
        let mut request = rexrs::api::client::Action::new(action).origin(origin);
        request.args = args;
        request.session_id = Some(session);
        request.block_id = Some(block);
        let home = &self.hosts[at];
        let command = HostCommand::HomeAction(Box::new(relay::HomeAction {
            generation: self.keymap_generation,
            epoch: self.hosts[index].model.connection_epoch,
            request,
            window: self.focused_action_window(),
            home: relay::HomeHost {
                commands: home.connection.commands.clone(),
                epoch: home.model.connection_epoch,
                name,
            },
        }));
        self.send(index, command);
    }

    /// The session and pane on screen a home action would act on. Both are needed: with
    /// `server` set, Rex does not fill in the focused pane.
    pub(super) fn home_action_target(&self) -> Option<(String, String)> {
        Some((self.model().selected.clone()?, self.input_block()?))
    }

    /// End a pending sequence and key modes where the keymap in effect for the host on
    /// screen becomes another one (this computer's config reloaded, its server went away,
    /// the switch, the host), not at the next key. Nothing typed so far is replayed.
    fn keymap_identity_changed(&mut self) {
        let now = (
            self.hosts[self.active].id,
            self.keymap_for(self.active).layer,
        );
        if self.home.seen.replace(now) != Some(now) {
            self.bindings.sequence.clear();
            self.revalidate_key_modes();
        }
    }

    /// What Settings, Shortcuts says under Problems for the host on screen: the keymap's own
    /// diagnostics and, while this computer's config is layered in, whose config each is
    /// about, the bindings that cannot run there, and a merge the home server refused.
    pub fn keymap_problems(&self) -> Vec<String> {
        let effective = self.keymap_for(self.active);
        let layered = effective.scope.home.is_some();
        let label = &self.settings.hosts[self.active].label;
        let mut lines: Vec<String> = Vec::new();
        let mut line = |words: String| {
            if !lines.contains(&words) {
                lines.push(words);
            }
        };
        for found in &effective.resolved.diagnostics {
            let source = found.source.as_deref();
            line(match source {
                Some(file) if layered && chain::origin(source) == Origin::Home => {
                    format!("This computer's Rex config, {file}: {}", found.message)
                }
                // The layer's name is the client's, not something a person wrote.
                Some(chain::HOST_LAYER) if layered => {
                    format!("{label}'s Rex config: {}", found.message)
                }
                _ => format!("{}: {}", source.unwrap_or("keymap"), found.message),
            });
        }
        // The merged reply does not repeat what the host's server said of its own file.
        let host = own(&self.hosts[self.active], self.keymap_generation).filter(|_| layered);
        for found in host.into_iter().flat_map(|k| k.reply.diagnostics.iter()) {
            if let Some(file) = found
                .source
                .as_deref()
                .filter(|source| chain::origin(Some(*source)) == Origin::Home)
            {
                line(format!("{label}'s Rex config, {file}: {}", found.message));
            }
        }
        let functions: Vec<String> = effective
            .resolved
            .bindings
            .iter()
            .filter(|row| {
                actions::unreachable(&row.binding, effective.scope) == Some(Unreachable::Function)
            })
            .map(|row| rex_rune::keymap::display(&row.binding.keys))
            .collect();
        if let Some(words) = unreachable_words(&functions) {
            line(words);
        }
        if let Some(error) = self.merge_error() {
            line(error);
        }
        lines
    }

    /// Whether host `index` is waiting for this computer's config to be layered over its
    /// keymap: a merge was asked for and neither its result nor its refusal is in, or one is
    /// about to be asked for because either server's keymap is on its way (just connected,
    /// reloading, or answering a new generation). Until then the host's own reply is in
    /// effect, and what it says of `shortcuts.json` may not hold for long.
    pub(super) fn merge_pending(&self, index: usize) -> bool {
        let generation = self.keymap_generation;
        let home = self.home_index().filter(|home| *home != index);
        let Some(home) = home.filter(|_| self.settings.local_rex_config) else {
            return false;
        };
        let (Some(host), Some(at)) = (self.hosts.get(index), self.hosts.get(home)) else {
            return false;
        };
        if !at.model.connected || machine(host).is_some_and(|id| machine(at) == Some(id)) {
            return false;
        }
        let Some(base) = settled(at, generation) else {
            // A keymap this computer's server refused will not arrive.
            return at.model.keymap_error.is_none();
        };
        if host.model.keymap_refreshing {
            return true;
        }
        let id = host.id;
        let Some(plan) = (self.home.plans.get(&id)).filter(|plan| plan.chain.is_some()) else {
            return false;
        };
        let model = &at.model;
        let refused = model.merged_errors.get(&id.0);
        merged_for(model, base, plan, id).is_none()
            && refused.is_none_or(|(key, _)| *key != plan.key)
    }

    /// Why this computer's config is not layered over the host on screen although it could
    /// be: the home server refused the merge, so the host keeps its own keymap.
    fn merge_error(&self) -> Option<String> {
        let home = ready(
            &self.hosts,
            &self.settings,
            &self.home,
            self.keymap_generation,
        )?
        .0;
        let id = self.hosts[self.active].id;
        let plan = self
            .home
            .plans
            .get(&id)
            .filter(|plan| plan.chain.is_some())?;
        // Only the refusal of the merge now asked for: an older one is about a keymap
        // the host no longer has.
        let (_, error) = (self.hosts[home].model.merged_errors.get(&id.0))
            .filter(|(key, _)| *key == plan.key)?;
        Some(format!(
            "This computer's Rex config is not applied to sessions on {}: {error}",
            self.settings.hosts[self.active].label
        ))
    }
}

/// One Problems line for every Lua function binding of this computer's config that cannot
/// run here, naming up to three of their keys.
fn unreachable_words(keys: &[String]) -> Option<String> {
    let named = match keys {
        [] => return None,
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more", rest.len()),
    };
    let (key, is) = if keys.len() == 1 {
        ("the key is", "is")
    } else {
        ("those keys are", "are")
    };
    Some(format!(
        "{named} {is} bound to a Lua function in this computer's Rex config. A function cannot run for a session on another host, so {key} skipped here. Define it with rex.action and bind its name to run it here too."
    ))
}
