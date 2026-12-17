//! Settings -> Server's built-in Tailscale card: what the server reports, and, over the
//! server's own Unix socket (on its machine or over SSH), turning built-in Tailscale on or
//! off, tailnet member access, connecting out through it (API 32 `outbound`), signing in and
//! signing out.
//!
//! Every change is one a person makes here, for the host and connection on screen. Turning
//! it off and signing out are confirmed first, and checked again before anything is sent. A
//! sign-in link is opened only when the person presses Open, never when it arrives.
use super::{
    server_page::{address_row, endpoint_is_local_or_ssh, fact, last_state, pair_row},
    settings_kit::{self as kit, ChipTone, button, card, footnote, state_chip},
    theme::*,
    widgets::Pill,
    workspace::{HostId, Workspace},
};
use rex_rune::connection::{
    HostCommand, HostModel,
    tailscale::{self, Phase, TailscaleAction},
};
use rexrs::api::server::Tailscale;
use rune::{El, row};
use rune_kit::Switch;

/// The confirmations' methods, so the dialog and its answer know them.
pub const DISABLE: &str = "server.tailscale.disable";
pub const LOGOUT: &str = "server.tailscale.logout";
const BUSY: &str = "Waiting for Rex to finish the last built-in Tailscale change.";
const CHANGED: &str = "Not sent: the host or connection changed. Review built-in Tailscale on Settings > Server again.";

/// The host, connection and endpoint a confirmation was opened for, and its change.
#[derive(Clone, Debug)]
pub struct TailscaleTarget {
    host: HostId,
    epoch: u64,
    endpoint: String,
    action: TailscaleAction,
}

/// Why built-in Tailscale can't be changed from this client now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmanaged {
    Disconnected,
    /// Rex refuses these changes over TCP and Tailscale HTTPS with status 403.
    Endpoint,
    /// The server has not said it can run built-in Tailscale.
    NotReported,
}

impl Unmanaged {
    pub fn why(self) -> &'static str {
        match self {
            Self::Disconnected => {
                "Available while this host is connected over its Unix socket or SSH."
            }
            Self::Endpoint => {
                "Rex accepts built-in Tailscale changes only over its own Unix socket, on its machine or over SSH."
            }
            Self::NotReported => "Needs built-in Tailscale reported by this server.",
        }
    }
}

/// The Tailscale status this client may change for a host, or why it may not.
pub fn manageable<'a>(model: &'a HostModel, endpoint: &str) -> Result<&'a Tailscale, Unmanaged> {
    if !endpoint_is_local_or_ssh(endpoint) {
        return Err(Unmanaged::Endpoint);
    }
    if !model.connected {
        return Err(Unmanaged::Disconnected);
    }
    tailscale::reported(&model.server_info).ok_or(Unmanaged::NotReported)
}

/// A reported state in a word or two. `off` is what servers before `disabled` said.
pub fn state_label(tailscale: &Tailscale) -> &'static str {
    match tailscale.state.as_str() {
        "disabled" | "off" => "Disabled",
        "starting" => "Starting",
        "needs_login" => "Needs sign-in",
        "needs_machine_approval" => "Needs machine approval",
        "running" => "Running",
        _ => "Unknown (starting)",
    }
}

impl Workspace {
    fn tailscale_here(&self) -> Result<&Tailscale, Unmanaged> {
        match (
            self.hosts.get(self.active),
            self.settings.hosts.get(self.active),
        ) {
            (Some(host), Some(saved)) => manageable(&host.model, &saved.endpoint),
            _ => Err(Unmanaged::Disconnected),
        }
    }

    fn tailscale_busy(&self) -> bool {
        self.hosts
            .get(self.active)
            .is_some_and(|h| h.model.tailscale_in_flight)
    }

    fn send_tailscale(&mut self, action: TailscaleAction) {
        if self.tailscale_busy() {
            self.inform(BUSY);
            return;
        }
        let epoch = self.hosts[self.active].model.connection_epoch;
        self.send(self.active, HostCommand::Tailscale { epoch, action });
    }

    /// The Built-in Tailscale switch: on at once, keeping the reported member access and
    /// leaving outbound to Rex's default (the API does not report it while off); off only
    /// after a confirmation.
    pub fn toggle_tailscale(&mut self) {
        let Ok(reported) = self.tailscale_here() else {
            return;
        };
        if self.tailscale_busy() {
            self.inform(BUSY);
            return;
        }
        if Phase::of(reported).is_on() {
            self.ask_tailscale(TailscaleAction::Disable);
        } else {
            let action = TailscaleAction::Enable {
                allow_tailnet_members: reported.allow_tailnet_members,
            };
            self.send_tailscale(action);
        }
    }

    /// While built-in Tailscale is on, change only who may connect, without restarting it or
    /// dropping connections. A tagged device has no owner, so it keeps member access; while
    /// it is off nothing is sent. The host worker sends it only on a fresh report that says
    /// on and untagged, and echoes that report's `outbound`.
    pub fn toggle_tailnet_members(&mut self) {
        let Ok(reported) = self.tailscale_here() else {
            return;
        };
        if !Phase::of(reported).is_on() || !reported.tags.is_empty() {
            return;
        }
        let action = TailscaleAction::SetMemberAccess {
            allow_tailnet_members: !reported.allow_tailnet_members,
        };
        self.send_tailscale(action);
    }

    /// While built-in Tailscale is on, on API 32 or newer, choose whether programs on the
    /// server's machine may connect out through it. Sent at once, keeping member access; a
    /// report without `outbound` counts as off. Tagged devices may change it too. The host
    /// worker checks its latest report again before sending.
    pub fn toggle_tailscale_outbound(&mut self) {
        let Ok(reported) = self.tailscale_here() else {
            return;
        };
        let model = &self.hosts[self.active].model;
        if !outbound_supported(model)
            || !Phase::of(reported).is_on()
            || model.server_info.tailscale_stale
        {
            return;
        }
        let action = TailscaleAction::SetOutbound {
            outbound: reported.outbound != Some(true),
        };
        self.send_tailscale(action);
    }

    /// Ask for a sign-in link when Tailscale needs a sign-in and has not offered one.
    pub fn request_tailscale_sign_in(&mut self) {
        let Ok(reported) = self.tailscale_here() else {
            return;
        };
        if Phase::of(reported) == Phase::NeedsLogin && tailscale::sign_in_link(reported).is_none() {
            self.send_tailscale(TailscaleAction::Login);
        }
    }

    /// The sign-in link the active host reports now, if it is one to offer.
    fn tailscale_sign_in_link(&self) -> Option<String> {
        let model = &self.hosts.get(self.active)?.model;
        if !model.connected {
            return None;
        }
        tailscale::sign_in_link(tailscale::reported(&model.server_info)?)
    }

    /// Open the sign-in link the person pressed Open for, read again now. The link carries a
    /// sign-in token, so no failure names it: only the action and the kind of error.
    pub fn open_tailscale_sign_in(&mut self) {
        use super::platform::open;
        let Some(url) = self
            .tailscale_sign_in_link()
            .and_then(|link| url::Url::parse(&link).ok())
        else {
            return;
        };
        #[cfg(test)]
        let launch = self.url_opener_result.map_or_else(
            || {
                self.opened_links.push(url.to_string());
                Ok(())
            },
            |result| result(),
        );
        #[cfg(not(test))]
        let launch = open::launch_url(&url);
        match launch {
            Ok(()) => {}
            Err(open::LaunchUrlError::Busy) => self.notify(
                "Couldn't open the Tailscale sign-in link: too many browser openers are still running. Use Copy, or try again shortly.",
            ),
            Err(open::LaunchUrlError::Io(error)) => self.notify(format!(
                "Couldn't open the Tailscale sign-in link in a browser ({}). Use Copy instead.",
                error.kind()
            )),
        }
    }

    pub fn sign_out_tailscale(&mut self) {
        let Ok(reported) = self.tailscale_here() else {
            return;
        };
        if !Phase::of(reported).is_on() {
            return;
        }
        if self.tailscale_busy() {
            self.inform(BUSY);
            return;
        }
        self.ask_tailscale(TailscaleAction::Logout);
    }

    fn ask_tailscale(&mut self, action: TailscaleAction) {
        let host = &self.hosts[self.active];
        let saved = &self.settings.hosts[self.active];
        let label = saved.label.clone();
        let target = TailscaleTarget {
            host: host.id,
            epoch: host.model.connection_epoch,
            endpoint: saved.endpoint.clone(),
            action: action.clone(),
        };
        let (title, method, description) = match action {
            TailscaleAction::Logout => (
                "Sign out of Tailscale?",
                LOGOUT,
                format!(
                    "Sign the server on {label} out of Tailscale? Built-in Tailscale turns off, and every connection that came in over the tailnet closes. Sessions keep running. Turning it on again will need a new sign-in."
                ),
            ),
            _ => (
                "Turn off built-in Tailscale?",
                DISABLE,
                format!(
                    "Turn off built-in Tailscale on {label}? Every connection that came in over the tailnet closes, and its Tailscale address stops answering. Sessions keep running. The sign-in is kept, so turning it on again reconnects without signing in."
                ),
            ),
        };
        self.confirm(title, method, serde_json::json!({}), &description);
        self.panel.as_mut().unwrap().tailscale = Some(target);
    }

    /// The confirmation's answer: sent only for the same host, connection and endpoint, while
    /// built-in Tailscale is still on and can still be changed from here.
    pub(super) fn confirmed_tailscale(&mut self, target: TailscaleTarget) {
        let current = self
            .tailscale_here()
            .is_ok_and(|reported| Phase::of(reported).is_on())
            && self.hosts[self.active].id == target.host
            && self.hosts[self.active].model.connection_epoch == target.epoch
            && self.settings.hosts[self.active].endpoint == target.endpoint;
        if !current {
            self.inform(CHANGED);
            return;
        }
        self.send_tailscale(target.action);
    }
}

fn members_row(reported: &Tailscale, manageable: bool, busy: bool, host: &str) -> El {
    let on = Phase::of(reported).is_on();
    let allowed = reported.allow_tailnet_members;
    let (detail, interactive) = if !manageable {
        ("Who on the tailnet may connect, as last reported.", false)
    } else if !on {
        (
            "Applies while built-in Tailscale is on. Turning it on keeps this choice.",
            false,
        )
    } else if !reported.tags.is_empty() {
        (
            "This device is tagged, so it has no owner and needs tailnet member access.",
            false,
        )
    } else if allowed {
        (
            "Anyone your tailnet's access rules allow may connect.",
            true,
        )
    } else {
        (
            "Only the Tailscale account that signed this device in may connect.",
            true,
        )
    };
    kit::setting(
        "Allow tailnet members",
        detail,
        Switch::new(allowed)
            .flat()
            .label(format!("Allow tailnet members for {host}"))
            .hide_label()
            .disabled(!interactive || busy)
            .on_toggle(|s: &mut Workspace| s.toggle_tailnet_members())
            .build(palette().kit())
            .key("server-tailscale-members"),
    )
}

/// Whether the connection is new enough for `outbound`.
fn outbound_supported(model: &HostModel) -> bool {
    model
        .protocol
        .api_revision
        .is_some_and(|r| r >= tailscale::OUTBOUND_API_REVISION)
}

/// What connecting out through this server's Tailscale means, for the host on screen.
fn outbound_meaning(s: &Workspace, endpoint: &str) -> &'static str {
    if endpoint.starts_with("ssh://") {
        "Programs on that server's machine can reach its saved tailnet hosts with this device's Tailscale identity, without the Tailscale app. It applies on that machine and does not carry this client's connections."
    } else if s.relay_home() == Some(s.active) {
        "Programs on this computer, Rex Rune included, can reach saved tailnet hosts with this device's Tailscale identity, without the Tailscale app. Rex Rune then connects to its saved tailnet hosts through it, so each must also be in this server's host list."
    } else {
        "Programs on this server's machine can reach its saved tailnet hosts with this device's Tailscale identity, without the Tailscale app."
    }
}

fn outbound_row(
    s: &Workspace,
    model: &HostModel,
    reported: &Tailscale,
    manageable: bool,
    busy: bool,
    host: &str,
    endpoint: &str,
) -> El {
    let on = reported.outbound == Some(true);
    let (detail, interactive) = if !manageable {
        (
            "Whether programs on this server's machine connect out through it, as last reported.",
            false,
        )
    } else if !outbound_supported(model) {
        ("Needs Rex API 32 or newer on this server.", false)
    } else if !Phase::of(reported).is_on() {
        (
            "Applies while built-in Tailscale is on. Turning it on leaves this to Rex's default.",
            false,
        )
    } else if model.server_info.tailscale_stale {
        (
            "Waiting for Rex to report the latest built-in Tailscale change.",
            false,
        )
    } else {
        (outbound_meaning(s, endpoint), true)
    };
    kit::setting(
        "Connect through this server's Tailscale",
        detail,
        Switch::new(on)
            .flat()
            .label(format!(
                "Connect through this server's Tailscale for {host}"
            ))
            .hide_label()
            .disabled(!interactive || busy)
            .on_toggle(|s: &mut Workspace| s.toggle_tailscale_outbound())
            .build(palette().kit())
            .key("server-tailscale-outbound-switch"),
    )
}

fn sign_in_row(s: &Workspace, manageable: bool, busy: bool) -> El {
    const LABEL: &str = "Sign in to Tailscale";
    if s.tailscale_sign_in_link().is_some() {
        let mut controls = row().gap(6.);
        if super::platform::open::URL_SUPPORTED {
            controls = controls.child(
                button(
                    "server-tailscale-open-sign-in",
                    "Open sign-in link",
                    Pill::Primary,
                    |s, _| s.open_tailscale_sign_in(),
                )
                .help("Open Tailscale's sign-in page in your browser"),
            );
        }
        let copy = button(
            "server-tailscale-copy-sign-in",
            "Copy",
            Pill::Neutral,
            |s, tx| {
                if let Some(link) = s.tailscale_sign_in_link() {
                    tx.copy(link);
                    s.inform("Copied the Tailscale sign-in link to the clipboard.");
                }
            },
        )
        .help("Copy the sign-in link");
        return kit::setting(
            LABEL,
            "Signs this server's device in. Nothing opens until you choose to.",
            controls.child(copy),
        );
    }
    if !manageable {
        return kit::setting(
            LABEL,
            "Waiting for this server to offer a sign-in link.",
            rune::el(),
        );
    }
    kit::setting(
        LABEL,
        "Asks Tailscale for a sign-in link for this server.",
        if busy {
            kit::unavailable("server-tailscale-login", "Get sign-in link", BUSY)
        } else {
            button(
                "server-tailscale-login",
                "Get sign-in link",
                Pill::Neutral,
                |s, _| s.request_tailscale_sign_in(),
            )
        },
    )
}

/// The card, as reported, with the controls this host allows.
pub fn section(
    s: &Workspace,
    model: &HostModel,
    host: &str,
    endpoint: &str,
    missing: &'static str,
) -> El {
    let reported = tailscale::reported(&model.server_info);
    let manage = manageable(model, endpoint);
    let busy = model.tailscale_in_flight;
    let state = reported.map_or(missing, state_label);
    let https = reported.and_then(|t| t.https.as_ref());
    let https_state = https.map_or(missing, |h| {
        if h.state == "available" {
            "Available"
        } else {
            "Pending"
        }
    });
    let remote = super::server_page::tailscale_address(model);
    let switch = manage.ok().map(|t| {
        Switch::new(Phase::of(t).is_on())
            .flat()
            .label(format!("Built-in Tailscale for {host}"))
            .hide_label()
            .disabled(busy)
            .on_toggle(|s: &mut Workspace| s.toggle_tailscale())
            .build(palette().kit())
            .key("server-tailscale-switch")
    });
    let status = |label, key, state, control: Option<El>| {
        let tone = match state {
            "Running" | "Available" if model.connected => ChipTone::Good,
            "Needs sign-in" | "Needs machine approval" if model.connected => ChipTone::Attention,
            _ => ChipTone::Off,
        };
        kit::setting_wide(
            label,
            "",
            row()
                .gap(8.)
                .center_y()
                .child(state_chip(
                    key,
                    &last_state(state, model.connected),
                    tone,
                    "",
                ))
                .children(control),
        )
    };
    let mut rows = vec![
        status(
            "Built-in Tailscale",
            "server-tailscale-state",
            state,
            switch,
        ),
        status("Tailscale HTTPS", "server-https-state", https_state, None),
        address_row(
            "server-copy-tailnet",
            "Tailscale address",
            remote.clone(),
            missing,
        ),
        pair_row(model.connected && remote.is_some(), remote.is_some()),
    ];
    if let Some(reported) = reported {
        let phase = Phase::of(reported);
        rows.push(members_row(reported, manage.is_ok(), busy, host));
        rows.push(outbound_row(
            s,
            model,
            reported,
            manage.is_ok(),
            busy,
            host,
            endpoint,
        ));
        if phase == Phase::NeedsLogin && model.connected {
            rows.push(sign_in_row(s, manage.is_ok(), busy));
        }
        // Rex reports why built-in Tailscale turned itself off; the next enable clears it.
        if let Some(error) = reported
            .error
            .as_deref()
            .filter(|_| phase == Phase::Off)
            .map(tailscale::display)
            .filter(|e| !e.is_empty())
        {
            rows.push(fact("Last Tailscale error", error, None));
        }
        if manage.is_ok() && phase.is_on() {
            rows.push(kit::setting(
                "Sign out of Tailscale…",
                "Turns built-in Tailscale off. Turning it on again needs a new sign-in.",
                if busy {
                    kit::unavailable("server-tailscale-sign-out", "Sign out…", BUSY)
                } else {
                    button(
                        "server-tailscale-sign-out",
                        "Sign out…",
                        Pill::Danger,
                        |s, _| s.sign_out_tailscale(),
                    )
                },
            ));
        }
    }
    if let Err(why) = manage {
        rows.push(kit::setting(
            "Manage built-in Tailscale",
            why.why(),
            rune::el(),
        ));
    }
    let mut contents = vec![
        card(rows),
        footnote(
            "Last reported by this Rex server, not this client's local Tailscale. Missing data does not mean disabled.",
        ),
    ];
    if manage.is_ok_and(|t| !Phase::of(t).is_on()) {
        contents.push(
            footnote("Turning built-in Tailscale on uses Rex's default outbound setting.")
                .key("server-tailscale-outbound"),
        );
    }
    if busy {
        contents.push(footnote(BUSY).key("server-tailscale-busy"));
    }
    if let Some(result) = &model.tailscale_result {
        contents.push(
            footnote(format!("Last Tailscale request: {result}")).key("server-tailscale-result"),
        );
    }
    kit::section("Server built-in Tailscale", contents)
}
