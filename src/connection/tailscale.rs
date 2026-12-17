//! Built-in Tailscale changes a person asks for on Settings -> Server: turning it on or off,
//! choosing whether tailnet members may connect, whether the server's machine may connect out
//! through it (API 32 `outbound`), asking for a sign-in link and signing out.
//!
//! Each change is one detached request on the connection it was asked on. It is never sent on
//! another connection epoch, never retried, and a host has at most one in flight. The reply's
//! Tailscale status replaces the cached one at once, and `server.status` is read again so the
//! listeners follow. A refusal is reported and leaves the control connection up. Rex accepts
//! these methods only over its own Unix socket (directly or through an SSH forward of it); the
//! front end offers them only there.
use super::server_info::{self, ServerInfo};
use crate::transport::Client;
use rexrs::api::{
    Method,
    server::{Tailscale, TailscaleDisable, TailscaleEnable, TailscaleLogin, TailscaleLogout},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// The first API revision whose `server.tailscale.enable` takes `outbound`.
pub const OUTBOUND_API_REVISION: u32 = 32;
/// `server.tailscale.login` and `server.tailscale.logout` wait up to 10 seconds for Tailscale.
pub const TIMEOUT: Duration = Duration::from_secs(12);
/// Longest server-supplied text shown, in characters.
const MAX_TEXT: usize = 240;
const MAX_AUTH_URL: usize = 2048;

/// One change to built-in Tailscale. Turning it on and changing member access are both
/// `server.tailscale.enable` on the wire, which has no state precondition, so they stay apart
/// until they are sent: the worker sends a member change only on a fresh report that says
/// Tailscale is on and untagged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TailscaleAction {
    /// Turn it on with this member access. `outbound` is left out, so Rex uses its own
    /// default: the API does not report `outbound` while Tailscale is off.
    Enable { allow_tailnet_members: bool },
    /// While it is on and untagged, change only who may connect, without restarting it. The
    /// worker sends it only if its latest report still says so, echoing that report's
    /// `outbound`.
    SetMemberAccess { allow_tailnet_members: bool },
    /// While it is on, on API 32 or newer, choose whether programs on the server's machine may
    /// connect out through it, keeping the reported member access. Tagged devices may change
    /// it too.
    SetOutbound { outbound: bool },
    /// Turn it off, keeping its sign-in.
    Disable,
    /// Ask Tailscale for a sign-in link.
    Login,
    /// Sign out, which also turns it off.
    Logout,
}

impl TailscaleAction {
    pub fn method(&self) -> &'static str {
        match self {
            Self::Enable { .. } | Self::SetMemberAccess { .. } | Self::SetOutbound { .. } => {
                TailscaleEnable::NAME
            }
            Self::Disable => TailscaleDisable::NAME,
            Self::Login => TailscaleLogin::NAME,
            Self::Logout => TailscaleLogout::NAME,
        }
    }

    /// The request's payload, as the generated types serialize it. `latest` is the status
    /// the worker holds when it sends.
    pub fn payload(&self, latest: &Tailscale) -> Value {
        match self {
            Self::Enable {
                allow_tailnet_members,
            } => json!(TailscaleEnable::new(*allow_tailnet_members)),
            Self::SetMemberAccess {
                allow_tailnet_members,
            } => {
                let mut enable = TailscaleEnable::new(*allow_tailnet_members);
                if let Some(outbound) = latest.outbound {
                    enable = enable.outbound(outbound);
                }
                json!(enable)
            }
            Self::SetOutbound { outbound } => {
                json!(TailscaleEnable::new(latest.allow_tailnet_members).outbound(*outbound))
            }
            Self::Disable => json!(TailscaleDisable::new()),
            Self::Login => json!(TailscaleLogin::new()),
            Self::Logout => json!(TailscaleLogout::new()),
        }
    }

    /// Why `latest` means this change is not sent now, if it does. `stale` says Rex reported
    /// a change since `latest` and the status read for it has not answered; `revision` is the
    /// connection's API revision.
    fn skipped_by(&self, latest: &Tailscale, stale: bool, revision: u32) -> Option<Skip> {
        match self {
            Self::SetOutbound { .. } if revision < OUTBOUND_API_REVISION => Some(Skip::Refused(
                "Not sent: this Rex server is older than API 32, so its Tailscale cannot connect out for its machine.",
            )),
            Self::SetOutbound { .. } if stale => Some(Skip::Refused(
                "Not sent: Rex reported a built-in Tailscale change that has not been read yet. Try again once the new status shows.",
            )),
            Self::SetOutbound { .. } if !Phase::of(latest).is_on() => Some(Skip::Refused(
                "Not sent: built-in Tailscale is off now, and connecting through it is only changed while it is on.",
            )),
            Self::SetOutbound { outbound: true } if latest.outbound == Some(true) => {
                Some(Skip::Satisfied(
                    "Connecting through this server's Tailscale is already on. Nothing was sent.",
                ))
            }
            Self::SetOutbound { outbound: false } if latest.outbound != Some(true) => {
                Some(Skip::Satisfied(
                    "Connecting through this server's Tailscale is already off. Nothing was sent.",
                ))
            }
            Self::SetMemberAccess { .. } if stale => Some(Skip::Refused(
                "Not sent: Rex reported a built-in Tailscale change that has not been read yet. Try again once the new status shows.",
            )),
            Self::SetMemberAccess { .. } if !Phase::of(latest).is_on() => Some(Skip::Refused(
                "Not sent: built-in Tailscale is off now, and a member access change is only sent while it is on.",
            )),
            Self::SetMemberAccess { .. } if !latest.tags.is_empty() => Some(Skip::Refused(
                "Not sent: this device is tagged now, so it keeps tailnet member access.",
            )),
            Self::Enable { .. } if Phase::of(latest).is_on() => Some(Skip::Satisfied(
                "Built-in Tailscale is already on. Nothing was sent.",
            )),
            _ => None,
        }
    }

    /// What failed, as the start of a sentence.
    fn failed(&self) -> &'static str {
        match self {
            Self::Enable { .. } => "Could not turn on built-in Tailscale",
            Self::SetMemberAccess { .. } => "Could not change tailnet member access",
            Self::SetOutbound { .. } => {
                "Could not change connecting through this server's Tailscale"
            }
            Self::Disable => "Could not turn off built-in Tailscale",
            Self::Login => "Could not get a Tailscale sign-in link",
            Self::Logout => "Could not sign out of Tailscale",
        }
    }
}

/// A change the worker does not send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skip {
    /// It cannot be sent now; the person is told why.
    Refused(&'static str),
    /// Rex is already where the change would put it.
    Satisfied(&'static str),
}

/// Built-in Tailscale's state, as `Tailscale::state` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// `disabled`, or `off` from older servers.
    Off,
    /// `starting`, and any state this client does not know, as the API asks.
    Starting,
    NeedsLogin,
    NeedsApproval,
    Running,
}

impl Phase {
    pub fn of(tailscale: &Tailscale) -> Self {
        match tailscale.state.as_str() {
            "disabled" | "off" => Self::Off,
            "needs_login" => Self::NeedsLogin,
            "needs_machine_approval" => Self::NeedsApproval,
            "running" => Self::Running,
            _ => Self::Starting,
        }
    }

    pub fn is_on(self) -> bool {
        self != Self::Off
    }
}

/// `text` with control and invisible formatting characters removed, whitespace collapsed and
/// its length bounded, for showing server-supplied words.
pub fn display(text: &str) -> String {
    super::perform::sanitize_text(text, MAX_TEXT)
}

/// Characters that could hide or reorder what a link shows.
fn hidden(c: char) -> bool {
    c.is_control()
        || c.is_whitespace()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// A sign-in link fit to open or copy: `https`, with a host, no credentials and nothing hidden.
pub fn auth_url(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_AUTH_URL || raw.chars().any(hidden) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    // What the parser had to repair (`https:///a` names host `a`) is not what Rex sent.
    let repaired = url.as_str() != raw && url.as_str() != format!("{raw}/");
    (!repaired
        && url.scheme() == "https"
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

/// The sign-in link to offer: only while Tailscale needs a sign-in, and only a valid one.
pub fn sign_in_link(tailscale: &Tailscale) -> Option<String> {
    (Phase::of(tailscale) == Phase::NeedsLogin)
        .then_some(tailscale.auth_url.as_deref())
        .flatten()
        .and_then(auth_url)
}

/// What `server.status` says about built-in Tailscale, when it says anything.
pub fn reported(info: &ServerInfo) -> Option<&Tailscale> {
    info.process.reported()?.tailscale.as_ref()
}

/// A finished change.
#[derive(Debug)]
pub enum Reply {
    /// The raw response.
    Answered(String),
    TimedOut,
    /// The connection went away first.
    Lost,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Applied(Tailscale),
    Refused { code: String, message: String },
    Unreadable,
}

fn outcome(text: &str) -> Outcome {
    let Ok(mut response) = serde_json::from_str::<Value>(text) else {
        return Outcome::Unreadable;
    };
    let error = &response["error"];
    if !error.is_null() {
        // Rex refuses these over TCP and Tailscale with status 403, whatever the code says.
        let code = match error["code"].as_str() {
            _ if error["status"].as_u64() == Some(403) => "forbidden".into(),
            Some(code) if !code.trim().is_empty() => display(code),
            _ => "error".into(),
        };
        return Outcome::Refused {
            code,
            message: display(error["message"].as_str().unwrap_or_default()),
        };
    }
    serde_json::from_value(response["payload"]["tailscale"].take())
        .map_or(Outcome::Unreadable, Outcome::Applied)
}

/// Why the server said no, in words a person can act on.
fn refusal(code: &str, message: &str) -> String {
    let explained = match code {
        "forbidden" => Some(
            "Rex accepts built-in Tailscale changes only over its own Unix socket, on its machine or over SSH",
        ),
        "not_supported" => Some("this Rex server cannot run built-in Tailscale"),
        _ => None,
    };
    match (explained, message.is_empty()) {
        (Some(explained), _) => explained.into(),
        (None, true) => format!("Rex returned {code}"),
        (None, false) => format!("{code}: {}", message.trim_end_matches('.')),
    }
}

/// The calm line Settings shows after a change went through.
fn applied(tailscale: &Tailscale) -> String {
    let now = match Phase::of(tailscale) {
        Phase::Off => "off",
        Phase::Starting => "starting",
        Phase::NeedsLogin if sign_in_link(tailscale).is_some() => {
            "waiting for you to sign in; open the sign-in link to continue"
        }
        Phase::NeedsLogin => "waiting for a sign-in link",
        Phase::NeedsApproval => "waiting for a tailnet admin to approve this device",
        Phase::Running => "running",
    };
    let members = if tailscale.allow_tailnet_members {
        "Tailnet members may connect."
    } else {
        "Only the signed-in account may connect."
    };
    let outbound = match tailscale.outbound {
        Some(true) => " Its machine may connect out through it.",
        _ => "",
    };
    format!("Done. Built-in Tailscale is {now}. {members}{outbound}")
}

struct InFlight {
    action: TailscaleAction,
    reply: oneshot::Receiver<String>,
    deadline: Instant,
}

/// The change in flight on one connection. A new connection starts with a new one.
pub(super) struct Writer {
    in_flight: Option<InFlight>,
    timeout: Duration,
    /// A change finished and `server.status` has yet to be read again.
    reread_due: bool,
}

impl Default for Writer {
    fn default() -> Self {
        Self::with_timeout(TIMEOUT)
    }
}

impl Writer {
    /// A writer that gives up on a reply after `timeout`; tests shorten it.
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            in_flight: None,
            timeout,
            reread_due: false,
        }
    }

    pub fn in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Send `action` if it was asked on this connection, nothing else is in flight and the
    /// latest report still allows it. Only a failed send is an error.
    pub async fn start(
        &mut self,
        control: &mut Client,
        shared: &super::Shared,
        epoch: u64,
        action: TailscaleAction,
    ) -> rexrs::Result<()> {
        let (live, latest, stale, revision) = {
            let m = shared.model.lock().expect("host model");
            (
                m.connection_epoch,
                reported(&m.server_info).cloned(),
                m.server_info.tailscale_stale,
                m.protocol.api_revision.unwrap_or(0),
            )
        };
        let skip = if epoch != live {
            Some(Skip::Refused(
                "Not sent: the connection changed. Review built-in Tailscale again.",
            ))
        } else if self.in_flight.is_some() {
            Some(Skip::Refused(
                "Not sent: another built-in Tailscale change is still waiting for Rex.",
            ))
        } else {
            match &latest {
                None => Some(Skip::Refused(
                    "Not sent: this server does not report built-in Tailscale.",
                )),
                Some(latest) => action.skipped_by(latest, stale, revision),
            }
        };
        let Some(latest) = latest.filter(|_| skip.is_none()) else {
            let (line, notice) = match skip.expect("a reason") {
                Skip::Refused(line) => (line, true),
                Skip::Satisfied(line) => (line, false),
            };
            shared.update(|m| {
                if notice {
                    m.notice = Some(line.into());
                }
                if epoch == m.connection_epoch {
                    m.tailscale_result = Some(line.into());
                }
            });
            return Ok(());
        };
        let reply = control
            .transport()
            .detach(action.method(), action.payload(&latest))
            .await?;
        self.in_flight = Some(InFlight {
            action,
            reply,
            deadline: Instant::now() + self.timeout,
        });
        shared.update(|m| {
            m.tailscale_in_flight = true;
            m.tailscale_result = None;
        });
        Ok(())
    }

    /// Wait for the change in flight to answer or time out. Cancel-safe: dropping this leaves
    /// it in flight.
    pub async fn finished(&mut self) -> (TailscaleAction, Reply) {
        let Some(change) = &mut self.in_flight else {
            return std::future::pending().await;
        };
        let deadline = tokio::time::Instant::from_std(change.deadline);
        let reply = match tokio::time::timeout_at(deadline, &mut change.reply).await {
            Ok(Ok(text)) => Reply::Answered(text),
            Ok(Err(_)) => Reply::Lost,
            Err(_) => Reply::TimedOut,
        };
        let change = self.in_flight.take().expect("change in flight");
        (change.action, reply)
    }

    /// Record a finished change: apply the status it returned, or say why it did not go
    /// through. Either way `server.status` is due to be read again, since Rex may have moved
    /// on; [`Writer::reread`] sends that read once the control connection is free.
    pub fn settle(&mut self, shared: &super::Shared, (action, reply): (TailscaleAction, Reply)) {
        let failed = action.failed();
        let (result, notice, status) = match reply {
            Reply::Answered(text) => match outcome(&text) {
                Outcome::Applied(tailscale) => (applied(&tailscale), None, Some(tailscale)),
                Outcome::Refused { code, message } => {
                    let line = format!(
                        "{failed}: {}. Nothing was retried.",
                        refusal(&code, &message)
                    );
                    (line.clone(), Some(line), None)
                }
                Outcome::Unreadable => {
                    let line = format!(
                        "{failed}: Rex answered in a form this client cannot read. Check Settings before trying again."
                    );
                    (line.clone(), Some(line), None)
                }
            },
            Reply::TimedOut => {
                let line = format!(
                    "{failed}: Rex did not answer within {} seconds. It may still finish; check Settings before trying again. Nothing was retried.",
                    self.timeout.as_secs().max(1)
                );
                (line.clone(), Some(line), None)
            }
            Reply::Lost => {
                let line = format!("{failed}: the connection dropped first. Nothing was retried.");
                (line.clone(), Some(line), None)
            }
        };
        shared.update(|m| {
            m.tailscale_in_flight = false;
            m.tailscale_result = Some(result);
            if let Some(notice) = notice {
                m.notice = Some(notice);
            }
            if let Some(tailscale) = status {
                m.server_info.tailscale_changed(tailscale);
            }
        });
        self.reread_due = true;
    }

    pub fn reread_due(&self) -> bool {
        self.reread_due
    }

    /// Read `server.status` again after a finished change.
    pub async fn reread(
        &mut self,
        control: &mut Client,
        reads: &mut server_info::Reader,
    ) -> rexrs::Result<()> {
        self.reread_due = false;
        reads.reread_status(control).await
    }
}

/// A change asked for while the host has no connection is never queued for the next one.
pub(super) fn reject(shared: &super::Shared, in_backoff: bool) {
    let line = if in_backoff {
        "Built-in Tailscale change not sent while disconnected. Try again after reconnecting."
    } else {
        "Built-in Tailscale change not sent: the connection dropped first. Nothing was retried."
    };
    shared.update(|m| {
        m.notice = Some(line.into());
        m.tailscale_result = Some(line.into());
        m.tailscale_in_flight = false;
    });
}

/// The connection ended with a change still in flight: its outcome is unknown.
pub(super) fn connection_lost(shared: &super::Shared) {
    shared.update(|m| {
        if m.tailscale_in_flight {
            let line = "Built-in Tailscale change not confirmed: the connection dropped first. Check Settings after reconnecting. Nothing was retried.";
            m.tailscale_in_flight = false;
            m.tailscale_result = Some(line.into());
            m.notice = Some(line.into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tailscale(state: &str) -> Tailscale {
        Tailscale {
            state: state.into(),
            ..Default::default()
        }
    }

    #[test]
    fn turning_on_leaves_outbound_to_rex_and_a_member_change_echoes_the_report() {
        let mut running = tailscale("running");
        running.outbound = Some(true);
        let enable = TailscaleAction::Enable {
            allow_tailnet_members: true,
        };
        assert_eq!(enable.method(), "server.tailscale.enable");
        assert_eq!(
            enable.payload(&running),
            json!({"allow_tailnet_members": true}),
            "outbound is left to Rex's default"
        );
        assert_eq!(enable.skipped_by(&tailscale("disabled"), false, 41), None);
        assert!(matches!(
            enable.skipped_by(&running, false, 41),
            Some(Skip::Satisfied(_))
        ));
        let members = TailscaleAction::SetMemberAccess {
            allow_tailnet_members: false,
        };
        assert_eq!(members.method(), "server.tailscale.enable");
        assert_eq!(
            members.payload(&running),
            json!({"allow_tailnet_members": false, "outbound": true})
        );
        assert_eq!(
            members.payload(&tailscale("running")),
            json!({"allow_tailnet_members": false})
        );
        assert_eq!(members.skipped_by(&running, false, 41), None);
        let refused = |latest: &Tailscale, stale: bool| match members.skipped_by(latest, stale, 41)
        {
            Some(Skip::Refused(line)) => line,
            other => panic!("{other:?}"),
        };
        assert!(refused(&tailscale("disabled"), false).contains("only sent while it is on"));
        assert!(refused(&running, true).contains("has not been read yet"));
        let mut tagged = tailscale("running");
        tagged.tags = vec!["tag:rex".into()];
        assert!(refused(&tagged, false).contains("tagged"));
        for (action, method) in [
            (TailscaleAction::Disable, "server.tailscale.disable"),
            (TailscaleAction::Login, "server.tailscale.login"),
            (TailscaleAction::Logout, "server.tailscale.logout"),
        ] {
            assert_eq!(action.method(), method);
            assert_eq!(action.payload(&running), json!({}));
            assert_eq!(action.skipped_by(&running, true, 41), None);
        }
    }

    #[test]
    fn connecting_out_keeps_member_access_and_is_sent_only_while_on_from_api_32() {
        let mut running = tailscale("running");
        running.allow_tailnet_members = true;
        let on = TailscaleAction::SetOutbound { outbound: true };
        let off = TailscaleAction::SetOutbound { outbound: false };
        assert_eq!(on.method(), "server.tailscale.enable");
        assert_eq!(
            on.payload(&running),
            json!({"allow_tailnet_members": true, "outbound": true})
        );
        running.allow_tailnet_members = false;
        assert_eq!(
            off.payload(&running),
            json!({"allow_tailnet_members": false, "outbound": false})
        );
        let skip = |action: &TailscaleAction, latest: &Tailscale, stale, revision| {
            action.skipped_by(latest, stale, revision)
        };
        // Omitted `outbound` reads as off: turning it on is sent, turning it off is not.
        assert_eq!(skip(&on, &running, false, 32), None);
        assert!(matches!(
            skip(&off, &running, false, 32),
            Some(Skip::Satisfied(_))
        ));
        let mut out = running.clone();
        out.outbound = Some(true);
        assert!(matches!(
            skip(&on, &out, false, 41),
            Some(Skip::Satisfied(_))
        ));
        assert_eq!(skip(&off, &out, false, 41), None);
        // A tagged device may change it too.
        let mut tagged = running.clone();
        tagged.tags = vec!["tag:rex".into()];
        assert_eq!(skip(&on, &tagged, false, 34), None);
        let refused = |latest: &Tailscale, stale, revision| match skip(&on, latest, stale, revision)
        {
            Some(Skip::Refused(line)) => line,
            other => panic!("{other:?}"),
        };
        assert!(refused(&running, false, 31).contains("older than API 32"));
        assert!(refused(&running, true, 41).contains("has not been read yet"));
        assert!(refused(&tailscale("disabled"), false, 41).contains("only changed while it is on"));
        assert_eq!(skip(&on, &tailscale("needs_login"), false, 41), None);
        assert_eq!(
            applied(&out),
            "Done. Built-in Tailscale is running. Only the signed-in account may connect. Its machine may connect out through it."
        );
    }

    #[test]
    fn phases_follow_the_api_and_unknown_states_count_as_starting() {
        for (state, phase) in [
            ("disabled", Phase::Off),
            ("off", Phase::Off),
            ("starting", Phase::Starting),
            ("needs_login", Phase::NeedsLogin),
            ("needs_machine_approval", Phase::NeedsApproval),
            ("running", Phase::Running),
            ("future", Phase::Starting),
            ("", Phase::Starting),
        ] {
            assert_eq!(Phase::of(&tailscale(state)), phase, "{state}");
            assert_eq!(phase.is_on(), phase != Phase::Off);
        }
    }

    #[test]
    fn only_plain_https_sign_in_links_are_offered() {
        assert_eq!(
            auth_url("https://login.tailscale.com/a/1a2b3c").as_deref(),
            Some("https://login.tailscale.com/a/1a2b3c")
        );
        assert_eq!(
            auth_url("https://headscale.example.org/register/abc?x=1").as_deref(),
            Some("https://headscale.example.org/register/abc?x=1")
        );
        for bad in [
            "",
            "http://login.tailscale.com/a/1",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "https://user@login.tailscale.com/a/1",
            "https://user:pass@login.tailscale.com/a/1",
            "https://:pass@login.tailscale.com/a/1",
            "https:///a/1",
            "https://login.tailscale.com/a/1\n",
            "https://login.tailscale.com/a/\u{7}1",
            "https://login.tailscale.com/a/\u{202e}1",
            "https://login.tailscale.com/a/\u{200b}1",
            " https://login.tailscale.com/a/1",
            "https://login.tailscale.com/a/ 1",
            "login.tailscale.com/a/1",
        ] {
            assert_eq!(auth_url(bad), None, "{bad:?}");
        }
        assert_eq!(
            auth_url(&format!("https://login.tailscale.com/{}", "a".repeat(3000))),
            None
        );
        // Offered only while a sign-in is needed.
        let mut t = tailscale("running");
        t.auth_url = Some("https://login.tailscale.com/a/1".into());
        assert_eq!(sign_in_link(&t), None);
        t.state = "needs_login".into();
        assert_eq!(
            sign_in_link(&t).as_deref(),
            Some("https://login.tailscale.com/a/1")
        );
        t.auth_url = Some("http://login.tailscale.com/a/1".into());
        assert_eq!(sign_in_link(&t), None);
        t.auth_url = None;
        assert_eq!(sign_in_link(&t), None);
    }

    #[test]
    fn server_words_are_stripped_and_bounded() {
        assert_eq!(
            display("listener\u{1b}[31m failed\n\u{202e}here"),
            "listener[31m failed here"
        );
        assert!(display(&"x".repeat(1000)).chars().count() <= MAX_TEXT);
    }

    #[test]
    fn replies_become_status_or_explained_refusals() {
        let ok = json!({"type":"response","id":"detached:1","payload":{"tailscale":
            {"state":"running","allow_tailnet_members":true,"tags":["tag:rex"]}}});
        let Outcome::Applied(t) = outcome(&ok.to_string()) else {
            panic!("applied");
        };
        assert_eq!(
            (t.state.as_str(), t.allow_tailnet_members),
            ("running", true)
        );
        assert_eq!(
            applied(&t),
            "Done. Built-in Tailscale is running. Tailnet members may connect."
        );
        for (error, code, words) in [
            (
                json!({"code":"forbidden","status":403,"message":"nope"}),
                "forbidden",
                "only over its own Unix socket",
            ),
            (
                json!({"status":403,"message":"nope"}),
                "forbidden",
                "only over its own Unix socket",
            ),
            (
                json!({"code":"not_supported","status":400,"message":"x"}),
                "not_supported",
                "cannot run built-in Tailscale",
            ),
            (
                json!({"code":"conflict","status":409,"message":"shutting\u{1b} down."}),
                "conflict",
                "conflict: shutting down",
            ),
            (
                json!({"code":"bad_request","status":400,"message":""}),
                "bad_request",
                "Rex returned bad_request",
            ),
        ] {
            let response = json!({"type":"response","id":"detached:1","error":error});
            let Outcome::Refused { code: got, message } = outcome(&response.to_string()) else {
                panic!("refused");
            };
            assert_eq!(got, code);
            let line = refusal(&got, &message);
            assert!(line.contains(words), "{line}");
            assert!(!line.chars().any(char::is_control));
        }
        assert_eq!(outcome("not json"), Outcome::Unreadable);
        assert_eq!(
            outcome(&json!({"type":"response","payload":{}}).to_string()),
            Outcome::Unreadable
        );
    }
}
