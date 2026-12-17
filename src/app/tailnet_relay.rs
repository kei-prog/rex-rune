//! Connecting to saved tailnet hosts through this computer's Rex server (#432).
//!
//! Only one host may offer the relay: the saved host on this user's own socket
//! ([`Workspace::home_index`]: exactly `platform::local::default_socket_endpoint()`, never
//! `REX_SERVER`, a shared-list row, an `ssh://` forward or any other Unix socket). It offers it
//! while it is connected on API 32 or newer with a fresh Tailscale report that says running
//! with `outbound` on. Every other state withdraws it at once, and so does that host leaving
//! the workspace or being replaced. Only hosts the person saved dial through it or offer it: a
//! host named for this launch alone with `--endpoint` or `REX_SERVER` never does.
use super::workspace::{HostId, Workspace};
use rex_rune::{
    connection::{
        HostModel,
        tailscale::{self, Phase},
    },
    transport::{self, DialContext, RelayBoard, TailnetRelay},
};

/// The published relay and the host it came from.
#[derive(Debug, Default)]
pub struct Relay {
    board: RelayBoard,
    owner: Option<HostId>,
    /// Endpoints named only for this launch and not saved.
    launch_only: Vec<String>,
}

impl Relay {
    pub fn new(launch_only: Vec<String>) -> Self {
        Self {
            launch_only,
            ..Default::default()
        }
    }

    /// The dial context for a saved host's worker.
    pub fn dial_for(&self, endpoint: &str) -> DialContext {
        self.board.context(!self.launch_only(endpoint))
    }

    /// Whether `endpoint` was named only for this launch.
    fn launch_only(&self, endpoint: &str) -> bool {
        self.launch_only.iter().any(|named| named == endpoint)
    }

    /// Host `id` is leaving: withdraw the relay at once if it offered it.
    pub fn forget(&mut self, id: HostId) {
        if self.owner == Some(id) {
            self.owner = None;
            self.board.publish(None);
        }
    }

    /// The relay offered now.
    #[cfg(test)]
    pub fn current(&self) -> Option<TailnetRelay> {
        self.board.current()
    }

    /// The host offering it.
    #[cfg(test)]
    pub fn owner(&self) -> Option<HostId> {
        self.owner
    }
}

/// The relay `model`, saved at `endpoint`, offers now, if any.
pub fn offered(model: &HostModel, endpoint: &str) -> Option<TailnetRelay> {
    if !rex_rune::platform::local::TAILNET_RELAY || !model.connected {
        return None;
    }
    let path = endpoint.strip_prefix("unix://")?;
    let api_revision = model
        .protocol
        .api_revision
        .filter(|&r| r >= transport::tailnet::MIN_API_REVISION)?;
    if model.server_info.tailscale_stale {
        return None;
    }
    let reported = tailscale::reported(&model.server_info)?;
    (Phase::of(reported) == Phase::Running && reported.outbound == Some(true)).then(|| {
        TailnetRelay {
            socket_path: path.into(),
            api_revision,
            epoch: model.connection_epoch,
        }
    })
}

impl Workspace {
    /// The saved host on this user's own socket that may offer the relay: never one named only
    /// for this launch, and none where the relay is not available.
    pub(super) fn relay_home(&self) -> Option<usize> {
        if !rex_rune::platform::local::TAILNET_RELAY {
            return None;
        }
        self.home_index().filter(|&index| {
            self.settings
                .hosts
                .get(index)
                .is_some_and(|host| !self.tailnet_relay.launch_only(&host.endpoint))
        })
    }

    /// Publish what the host on this user's own socket offers now, or withdraw it.
    pub(super) fn publish_tailnet_relay(&mut self) {
        let offer = self
            .relay_home()
            // Mid-removal the lists may not line up; offer nothing until they do.
            .filter(|_| self.hosts.len() == self.settings.hosts.len())
            .and_then(|index| {
                let host = self.hosts.get(index)?;
                let relay = offered(&host.model, &self.settings.hosts[index].endpoint)?;
                Some((host.id, relay))
            });
        self.tailnet_relay.owner = offer.as_ref().map(|(id, _)| *id);
        self.tailnet_relay
            .board
            .publish(offer.map(|(_, relay)| relay));
    }
}
