//! Reload config and Copy config file path, for the server of the session on screen and,
//! while this computer's Rex config is layered over that session's host, for this
//! computer's server too (#379). Every row and notice names whose config it acts on.
//!
//! Reload sends the one `server.config_reload` Reload config has always sent, on that
//! server's own connection, once: a server reloads its `init.lua` and restarts nothing.
//! Copy copies only the path a server reported with its current keymap; the file itself is
//! never read or opened. Nothing here starts, stops, probes or connects to a server.
use super::workspace::{HostId, Workspace};
use rex_rune::connection::{ConfigReload, HostCommand};
use rune::Tx;

/// What a Reload or Copy row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Reload,
    CopyPath,
}

impl Verb {
    /// The action a key runs for the host on screen's row.
    pub fn action(self) -> &'static str {
        match self {
            Verb::Reload => "client.config.reload",
            Verb::CopyPath => "client.config.copy_path",
        }
    }
}

/// One Reload or Copy row and the server it names: the host and the connection the list
/// was drawn for. It runs only while that is still so, and is refused otherwise.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigRow {
    pub verb: Verb,
    pub host: HostId,
    pub epoch: u64,
    /// This computer's row; otherwise the host on screen's.
    pub home: bool,
}

impl Workspace {
    /// Whose Rex config host `index`'s server reads, as a possessive: "this computer's" for
    /// the saved host on this user's own socket, the host's name otherwise. A host whose
    /// name could pass for this computer's is named in quotes.
    pub(super) fn config_owner(&self, index: usize) -> String {
        if self.home_index() == Some(index) {
            return "this computer's".into();
        }
        let label = self.settings.hosts[index].label.trim();
        let label = if label.is_empty() { "host" } else { label };
        if rex_rune::fuzzy::fold(label).contains("this computer") {
            format!("“{label}”'s")
        } else {
            format!("{label}'s")
        }
    }

    /// [`Workspace::config_owner`] at the start of a sentence.
    fn config_owner_first(&self, index: usize) -> String {
        let owner = self.config_owner(index);
        match owner.strip_prefix("this computer's") {
            Some(rest) => format!("This computer's{rest}"),
            None => owner,
        }
    }

    /// This computer's saved server, while its config is to be layered over the host on
    /// screen: the switch is on, the host on screen is another one, and it does not run as
    /// the same machine and account (which reads the same files). Its Reload and Copy rows
    /// are offered then, whether or not its server is running.
    pub(super) fn home_config_index(&self) -> Option<usize> {
        let home = self.home_index()?;
        (self.settings.local_rex_config
            && home != self.active
            && home < self.hosts.len()
            && !self.same_machine(self.active, home))
        .then_some(home)
    }

    /// The config file path host `index`'s server reported with its current keymap.
    pub(super) fn reported_config_path(&self, index: usize) -> Option<&str> {
        let model = &self.hosts.get(index)?.model;
        let keymap = model.keymap.as_deref()?;
        (model.connected && keymap.generation == self.keymap_generation)
            .then_some(keymap.reply.config.path.as_str())
    }

    /// The row for `verb` on host `index`'s server, as the list draws it now.
    pub(super) fn config_row(&self, verb: Verb, index: usize, home: bool) -> ConfigRow {
        let host = &self.hosts[index];
        ConfigRow {
            verb,
            host: host.id,
            epoch: host.model.connection_epoch,
            home,
        }
    }

    /// Run a Reload or Copy row from Commands, on the server it named, only while the host
    /// and connection it was drawn for are still the ones it would act on. Anything else is
    /// refused, never sent to another server.
    pub(super) fn run_config_row(&mut self, row: ConfigRow, tx: &mut Tx) {
        let index = self.host_index(row.host);
        let current = index.filter(|&index| {
            self.hosts[index].model.connection_epoch == row.epoch
                && if row.home {
                    self.home_index() == Some(index)
                } else {
                    index == self.active
                }
        });
        let Some(index) = current else {
            let owner = index.map_or_else(|| "that host's".into(), |i| self.config_owner(i));
            let did = match row.verb {
                Verb::Reload => format!("Did not reload {owner} Rex config"),
                Verb::CopyPath => format!("Did not copy {owner} config file path"),
            };
            self.notify(format!(
                "{did}: the host on screen or its connection changed after Commands listed it. Nothing was sent."
            ));
            return;
        };
        match row.verb {
            // The host on screen's row does what its action does.
            Verb::Reload if !row.home => {
                self.reload_shortcuts();
                self.bindings.clear_modes();
                self.reload_rex_config(index);
            }
            Verb::Reload => self.reload_rex_config(index),
            Verb::CopyPath => self.copy_rex_config_path(index, tx),
        }
    }

    /// Ask host `index`'s server to reload its Rex config: one request on the connection
    /// on screen now, never retried; the outcome comes back as a notice naming the server.
    pub(super) fn reload_rex_config(&mut self, index: usize) {
        let owner = self.config_owner(index);
        let model = &self.hosts[index].model;
        if !model.connected {
            self.notify(format!(
                "Did not reload {owner} Rex config: its server is not connected."
            ));
            return;
        }
        let epoch = model.connection_epoch;
        self.send(index, HostCommand::ReloadConfig { epoch });
    }

    /// Copy the config file path host `index`'s server reported, and say whose it is.
    pub(super) fn copy_rex_config_path(&mut self, index: usize, tx: &mut Tx) {
        let owner = self.config_owner(index);
        match self.reported_config_path(index) {
            Some(path) => {
                tx.copy(path.to_owned());
                self.inform(format!("Copied {owner} config file path."));
            }
            None => self.notify(format!(
                "Not copied: the path of {owner} Rex config is known once its keymap arrives."
            )),
        }
    }

    /// Host `index`'s worker says how a Reload config ended.
    pub(super) fn config_reload_ended(&mut self, index: usize, outcome: ConfigReload) {
        let owner = self.config_owner(index);
        match outcome {
            ConfigReload::Reloaded {
                errors,
                warnings,
                count,
            } => {
                let first = errors.first().or(warnings.first());
                let more = match count.saturating_sub(1) {
                    0 => String::new(),
                    1 => ", and 1 more".into(),
                    n => format!(", and {n} more"),
                };
                match first {
                    None => self.inform(format!("Reloaded {owner} Rex config.")),
                    Some(first) if !errors.is_empty() => self.notify(format!(
                        "{} Rex config has errors ({first}{more}). Rex skipped what they affect; if the file did not load, the previous config is still in use.",
                        self.config_owner_first(index)
                    )),
                    Some(first) => self.warn(format!(
                        "Reloaded {owner} Rex config with warnings ({first}{more})."
                    )),
                }
            }
            ConfigReload::Refused(why) => {
                self.notify(format!("Could not reload {owner} Rex config: {why}"))
            }
            ConfigReload::NotSent => self.notify(format!(
                "Did not reload {owner} Rex config: its connection changed first. Nothing was retried."
            )),
            ConfigReload::Lost => self.notify(format!(
                "Could not confirm the reload of {owner} Rex config: the connection dropped before Rex answered. Nothing was retried."
            )),
        }
    }
}
