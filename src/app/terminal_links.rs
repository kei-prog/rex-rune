//! Confirm a terminal link against the live pane that offered it.
use super::{
    panel::PanelKind,
    platform::open::{PORTAL_SUPPORTED, portal},
    workspace::{HostId, HostState, Workspace},
};
use rex_rune::{
    links::{LinkOptions, Target},
    settings::terminal::AppLinks,
};
use rune::Tx;
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Debug)]
pub struct PendingLink {
    pub target: Target,
    key: (HostId, String),
    terminal: Weak<Mutex<rex_rune::connection::Model>>,
    epochs: (u64, u64, u64),
}

impl Workspace {
    pub(super) fn link_options(&self, id: HostId, primary: bool) -> LinkOptions {
        if !primary || !PORTAL_SUPPORTED {
            return LinkOptions::default();
        }
        LinkOptions {
            files: self.local_file_host(id).is_some(),
            apps: self.settings.terminal.links_open_apps != AppLinks::NeverOpen,
        }
    }

    /// Only the personal default socket. Never assume another endpoint is
    /// local from its label, a path it printed or a reported machine name.
    fn local_file_host(&self, id: HostId) -> Option<&HostState> {
        let host = self.hosts.get(self.home_index()?)?;
        (host.id == id && host.model.connected).then_some(host)
    }

    fn link_epochs(&self, key: &(HostId, String), target: &Target) -> Option<(u64, u64, u64)> {
        let host = match target {
            Target::LocalPath(_) if PORTAL_SUPPORTED => self.local_file_host(key.0)?,
            Target::App(_)
                if PORTAL_SUPPORTED
                    && self.settings.terminal.links_open_apps != AppLinks::NeverOpen =>
            {
                self.hosts.get(self.host_index(key.0)?)?
            }
            _ => return None,
        };
        let host_epoch = host.model.connection_epoch;
        let term = self.terminals.get(key)?;
        // The worker may already have removed or replaced a pane before the UI
        // sees the update. Never hold the host and terminal locks together.
        {
            let worker = host.connection.model.lock().expect("host model");
            if !worker.connected
                || worker.connection_epoch != host_epoch
                || !Arc::ptr_eq(&worker.terminals.get(&key.1)?.model, &term.connection.model)
            {
                return None;
            }
        }
        let model = term.connection.model.lock().expect("terminal model");
        (model.connected
            && model.control_connected
            && term.frame.as_ref()?.stream_epoch == model.stream_epoch)
            .then_some((host_epoch, model.stream_epoch, model.restore_generation))
    }

    pub(super) fn activate_link(&mut self, key: &(HostId, String), target: Target) {
        if let Target::Url(uri) = target {
            self.open_link(uri);
            return;
        }
        if self.panel.is_some() {
            return;
        }
        let Some(epochs) = self.link_epochs(key, &target) else {
            return;
        };
        let title = if matches!(target, Target::App(_)) {
            if self.settings.terminal.links_open_apps == AppLinks::AlwaysOpen {
                self.send_to_portal(target, false);
                return;
            }
            "Open link in an app?"
        } else {
            "Open on this computer?"
        };
        self.open_panel(
            PanelKind::OpenLink(PendingLink {
                target,
                key: key.clone(),
                terminal: Arc::downgrade(&self.terminals[key].connection.model),
                epochs,
            }),
            title,
            &[],
        );
    }

    pub(super) fn confirm_link(&mut self, reveal: bool, tx: &mut Tx) {
        let Some(PanelKind::OpenLink(link)) = self.panel.as_ref().map(|p| &p.kind) else {
            return;
        };
        // Undo or a session move can reuse the block ID and all three counters.
        let current = self.terminals.get(&link.key).is_some_and(|term| {
            link.terminal
                .ptr_eq(&Arc::downgrade(&term.connection.model))
        }) && self.link_epochs(&link.key, &link.target) == Some(link.epochs);
        let target = link.target.clone();
        self.close_panel(tx);
        if !current {
            self.notify("The terminal connection changed. Click the link again.");
            return;
        }
        self.send_to_portal(target, reveal);
    }

    #[cfg(not(test))]
    fn send_to_portal(&mut self, target: Target, reveal: bool) {
        let confirmed = std::time::Instant::now();
        self.on_desktop(
            if reveal {
                "show the file"
            } else {
                "open the link"
            },
            move || portal::request(target, reveal, confirmed).map_err(|e| e.to_string()),
        );
    }

    #[cfg(test)]
    fn send_to_portal(&mut self, target: Target, reveal: bool) {
        match target {
            Target::App(uri) => self.opened_links.push(uri.as_str().to_owned()),
            Target::LocalPath(path) => match portal::prepare(path.as_ref(), reveal) {
                Ok((_, true)) => self.show_in_folder(path.into()),
                Ok((_, false)) => self.opened_links.push(path),
                Err(error) => self.notify(error.to_string()),
            },
            Target::Url(_) => unreachable!(),
        }
    }
}
