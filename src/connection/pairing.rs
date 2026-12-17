//! Owner-local device pairing. Writes belong to one connection and are never replayed.
use super::{Shared, server_info};
use crate::transport::Client;
use rexrs::api::{Method, server};
use serde_json::{Value, json};
use std::{
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub const MIN_API_REVISION: u32 = 30;
const OPEN_TIMEOUT: Duration = Duration::from_secs(35);
const WRITE_TIMEOUT: Duration = Duration::from_secs(8);

/// The only in-memory copy the app retains. Clones share its zeroable storage.
#[derive(Clone, Default)]
pub struct PairingLink(Arc<Mutex<Vec<u8>>>);

impl fmt::Debug for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}
impl PairingLink {
    fn new(link: Vec<u8>) -> Self {
        Self(Arc::new(Mutex::new(link)))
    }
    pub fn with_bytes<T>(&self, f: impl FnOnce(&[u8]) -> T) -> T {
        f(&self.0.lock().expect("pairing link"))
    }
    pub fn clear(&self) {
        let mut bytes = self.0.lock().expect("pairing link");
        bytes.fill(0);
        bytes.clear();
    }
}
pub fn remaining(until: &str, now: std::time::SystemTime) -> Option<Duration> {
    crate::connection::activity::time::timestamp(until)?
        .duration_since(now)
        .ok()
}
impl Drop for PairingLink {
    fn drop(&mut self) {
        if Arc::strong_count(&self.0) == 1 {
            self.clear();
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Open,
    Close,
    Confirm(String),
    Reject(String),
    Remove(String),
}
impl Action {
    fn method(&self) -> &'static str {
        match self {
            Self::Open => server::PairingOpen::NAME,
            Self::Close => server::PairingClose::NAME,
            Self::Confirm(_) => server::PairingConfirm::NAME,
            Self::Reject(_) => server::PairingReject::NAME,
            Self::Remove(_) => server::PairingRemove::NAME,
        }
    }
    fn payload(&self) -> Value {
        match self {
            Self::Open => json!({}),
            Self::Close => json!({}),
            Self::Confirm(id) | Self::Reject(id) | Self::Remove(id) => json!({"device_id":id}),
        }
    }
}
pub fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("nodekey:")
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
struct InFlight {
    action: Action,
    reply: oneshot::Receiver<String>,
    deadline: Instant,
}
#[derive(Default)]
pub(super) struct Writer {
    in_flight: Option<InFlight>,
    watch: bool,
    next_poll: Option<Instant>,
    reread: bool,
    discard_link: bool,
}
impl Writer {
    pub fn in_flight(&self) -> bool {
        self.in_flight.is_some()
    }
    pub fn watch(&mut self, enabled: bool) {
        self.watch = enabled;
        self.next_poll = Some(Instant::now());
    }
    pub fn forget(&mut self, shared: &Shared) {
        self.discard_link = true;
        clear_link(shared);
    }
    pub async fn start(
        &mut self,
        control: &mut Client,
        reads: &mut server_info::Reader,
        shared: &Shared,
        epoch: u64,
        action: Action,
        owner_local: bool,
    ) -> rexrs::Result<()> {
        let allowed = {
            let m = shared.model.lock().expect("host model");
            owner_local
                && m.connection_epoch == epoch
                && m.protocol.api_revision_at_least(MIN_API_REVISION)
                && m.server_info
                    .process
                    .reported()
                    .and_then(|p| p.pairing.as_ref())
                    .is_some()
        };
        let id_allowed = match &action {
            Action::Confirm(id) | Action::Reject(id) => {
                valid_id(id)
                    && shared
                        .model
                        .lock()
                        .expect("host model")
                        .server_info
                        .process
                        .reported()
                        .and_then(|p| p.pairing.as_ref())
                        .and_then(|p| p.request.as_ref())
                        .is_some_and(|r| {
                            r.device_id == *id
                                && (!matches!(action, Action::Confirm(_)) || valid_code(&r.code))
                        })
            }
            Action::Remove(id) => {
                valid_id(id)
                    && shared
                        .model
                        .lock()
                        .expect("host model")
                        .server_info
                        .process
                        .reported()
                        .and_then(|p| p.pairing.as_ref())
                        .is_some_and(|p| p.devices.iter().any(|d| d.id == *id))
            }
            _ => true,
        };
        if !allowed || !id_allowed || self.in_flight.is_some() {
            reject_stale_action(shared, epoch);
            return Ok(());
        }
        if matches!(action, Action::Open | Action::Close | Action::Confirm(_)) {
            clear_link(shared);
        }
        if matches!(action, Action::Open) {
            self.discard_link = false;
        }
        reads.cancel_status();
        let reply = control
            .transport()
            .detach(action.method(), action.payload())
            .await?;
        let timeout = if matches!(action, Action::Open) {
            OPEN_TIMEOUT
        } else {
            WRITE_TIMEOUT
        };
        self.in_flight = Some(InFlight {
            action,
            reply,
            deadline: Instant::now() + timeout,
        });
        shared.update(|m| {
            m.pairing_in_flight = true;
            m.pairing_result = None;
        });
        Ok(())
    }
    pub async fn finished(&mut self) -> (Action, Option<String>) {
        let Some(p) = &mut self.in_flight else {
            return std::future::pending().await;
        };
        let response =
            tokio::time::timeout_at(tokio::time::Instant::from_std(p.deadline), &mut p.reply)
                .await
                .ok()
                .and_then(Result::ok);
        (self.in_flight.take().unwrap().action, response)
    }
    pub fn settle(&mut self, shared: &Shared, (action, response): (Action, Option<String>)) {
        let answered = response.is_some();
        let mut raw = response.map(String::into_bytes);
        let mut parsed: Option<Value> = raw.as_deref().and_then(|s| serde_json::from_slice(s).ok());
        if let Some(raw) = &mut raw {
            raw.fill(0);
        }
        let code = parsed.as_ref().and_then(|v| v["error"]["code"].as_str());
        let not_supported = code == Some("not_supported");
        let not_found = code == Some("not_found");
        let forbidden = parsed.as_ref().and_then(|v| v["error"]["status"].as_u64()) == Some(403);
        let pairing: Option<server::Pairing> = parsed
            .as_ref()
            .filter(|v| v["error"].is_null())
            .and_then(|v| serde_json::from_value(v["payload"]["pairing"].clone()).ok());
        let mut link_bytes = parsed
            .as_mut()
            .and_then(|v| match v["payload"]["link"].take() {
                Value::String(s) => Some(s.into_bytes()),
                _ => None,
            });
        let link = if matches!(action, Action::Open)
            && pairing
                .as_ref()
                .and_then(|p| p.open_until.as_deref())
                .and_then(|t| remaining(t, std::time::SystemTime::now()))
                .is_some()
        {
            link_bytes.take().and_then(|mut bytes| {
                if valid_link(&bytes) {
                    Some(PairingLink::new(bytes))
                } else {
                    bytes.fill(0);
                    None
                }
            })
        } else {
            None
        };
        let link = if self.discard_link {
            if let Some(link) = &link {
                link.clear();
            }
            None
        } else {
            link
        };
        if let Some(mut bytes) = link_bytes {
            bytes.fill(0);
        }
        let result = if pairing.is_some() {
            match action {
                Action::Open if self.discard_link => {
                    "Pairing window open. Its link was cleared when the sheet closed."
                }
                Action::Open if link.is_none() => {
                    "Pairing opened, but its link could not be shown."
                }
                Action::Open => "Pairing link ready.",
                Action::Close => "Pairing window closed.",
                Action::Confirm(_) => "Device paired.",
                Action::Reject(_) => "Pairing request rejected.",
                Action::Remove(_) => "Paired device removed.",
            }
        } else if forbidden || not_supported {
            "Pairing is unavailable over this connection."
        } else if not_found {
            "The device request changed. Refreshing pairing status."
        } else if !answered {
            "Pairing did not answer in time or the connection dropped. Check status before retrying."
        } else {
            "Pairing was not changed. Check the server status before retrying."
        };
        shared.update(|m| {
            m.pairing_in_flight = false;
            m.pairing_result = Some(result.into());
            if let Some(pairing) = pairing {
                if pairing.open_until.is_none() {
                    if let Some(link) = &m.pairing_link {
                        link.clear();
                    }
                    m.pairing_link = None;
                    m.pairing_symbol = None;
                }
                m.server_info.pairing_changed(pairing);
            }
            if let Some(link) = link {
                m.pairing_symbol = link.with_bytes(crate::qr::encode).ok();
                m.pairing_link = Some(link);
            }
        });
        self.reread = true;
        self.next_poll = Some(Instant::now());
    }
    pub async fn poll(
        &mut self,
        control: &mut Client,
        reads: &mut server_info::Reader,
        shared: &Shared,
    ) -> rexrs::Result<()> {
        let open = shared
            .model
            .lock()
            .expect("host model")
            .server_info
            .process
            .reported()
            .and_then(|p| p.pairing.as_ref())
            .is_some_and(|p| {
                p.open_until
                    .as_deref()
                    .and_then(|t| remaining(t, std::time::SystemTime::now()))
                    .is_some()
            });
        if !open && self.in_flight.is_none() {
            self.watch = false;
            let has_link = shared
                .model
                .lock()
                .expect("host model")
                .pairing_link
                .is_some();
            if has_link {
                clear_link(shared);
            }
        }
        if self.in_flight.is_none()
            && (self.watch || self.reread)
            && !reads.status_in_flight()
            && self.next_poll.is_none_or(|t| Instant::now() >= t)
        {
            reads.pairing_status(control).await?;
            self.reread = false;
            self.next_poll = Some(Instant::now() + Duration::from_secs(1));
        }
        Ok(())
    }
}
fn valid_link(bytes: &[u8]) -> bool {
    bytes.starts_with(b"rex://pair?")
        && bytes.len() <= 4096
        && std::str::from_utf8(bytes).is_ok_and(|link| {
            !link.chars().any(|c| {
                c.is_control() || c.is_whitespace()
                    || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
            })
        })
}
fn reject_stale_action(shared: &Shared, epoch: u64) {
    shared.update(|m| {
        if epoch == m.connection_epoch {
            m.pairing_result = Some(
                "Pairing action not sent. Check the current server state and try again.".into(),
            );
        }
    });
}
pub(super) fn clear_link(shared: &Shared) {
    shared.update(|m| {
        if let Some(link) = &m.pairing_link {
            link.clear();
        }
        m.pairing_link = None;
        m.pairing_symbol = None;
    });
}
pub(super) fn connection_lost(shared: &Shared) {
    clear_link(shared);
    shared.update(|m| {
        m.pairing_in_flight = false;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_strict_and_methods_are_one_shot_shapes() {
        let id = format!("nodekey:{}", "a".repeat(64));
        assert!(valid_id(&id));
        assert!(valid_code("123456"));
        assert!(!valid_code("12 456"));
        assert!(!valid_code("12345é"));
        for bad in ["nodekey:abc", "nodekey:", "nodekey:zz", "other:123"] {
            assert!(!valid_id(bad));
        }
        assert_eq!(Action::Open.method(), "server.pairing.open");
        assert_eq!(Action::Open.payload(), json!({}));
        assert_eq!(
            Action::Confirm(id.clone()).method(),
            "server.pairing.confirm"
        );
        assert_eq!(Action::Reject(id.clone()).method(), "server.pairing.reject");
        assert_eq!(Action::Remove(id.clone()).method(), "server.pairing.remove");
        assert_eq!(
            Action::Confirm(id.clone()).payload(),
            json!({"device_id":id})
        );
    }

    #[test]
    fn pairing_links_refuse_hidden_or_invalid_text() {
        assert!(valid_link(b"rex://pair?token=abc"));
        for bad in [
            "rex://pair?token=a b",
            "rex://pair?token=a\n",
            "rex://pair?token=a\u{200b}b",
            "rex://pair?token=a\u{202e}b",
        ] {
            assert!(!valid_link(bad.as_bytes()));
        }
        assert!(!valid_link(b"rex://pair?token=\xff"));
    }

    #[test]
    fn old_epoch_refusal_does_not_replace_live_result() {
        let (wake, _) = flume::bounded(1);
        let shared = Shared {
            dial: Default::default(),
            model: Arc::default(),
            wake: crate::connection::title_wake::HostWake::new(wake),
        };
        shared.update(|m| {
            m.connection_epoch = 2;
            m.pairing_result = Some("Current result".into());
        });
        reject_stale_action(&shared, 1);
        assert_eq!(
            shared.model.lock().unwrap().pairing_result.as_deref(),
            Some("Current result")
        );
        reject_stale_action(&shared, 2);
        assert_ne!(
            shared.model.lock().unwrap().pairing_result.as_deref(),
            Some("Current result")
        );
    }

    #[test]
    fn cloned_link_is_redacted_and_clear_zeroes_every_view() {
        let link = PairingLink::new(b"rex://pair?a=host&t=secret".to_vec());
        let copy = link.clone();
        assert_eq!(format!("{link:?}"), "<redacted>");
        link.clear();
        assert!(copy.with_bytes(|b| b.is_empty()));
    }
}
