//! Best-effort layered keymap registration. Never changes host connectivity.
use super::{Client, Shared};
use crate::keymap::{Overrides, Resolved, chain};
use rexrs::api::client::{Keymap, KeymapResponse};
use std::{collections::HashMap, sync::Arc, time::Duration};

#[derive(Clone)]
pub struct Declaration {
    pub generation: u64,
    pub request: Keymap,
    pub overrides: Overrides,
}
#[derive(Clone)]
pub struct Snapshot {
    pub generation: u64,
    pub reply: KeymapResponse,
    pub resolved: Resolved,
}

/// What a merged keymap was resolved from on the other host's side. A map with another key
/// is stale, and is never used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeKey {
    /// This client's keymap generation.
    pub generation: u64,
    /// The other host's connection epoch.
    pub epoch: u64,
    /// The other host's server process and config, as its own keymap reply named them.
    pub instance: String,
    pub hash: String,
}

impl MergeKey {
    /// The key of a host's own keymap `snapshot`, read on connection `epoch`.
    pub fn of(snapshot: &Snapshot, epoch: u64) -> Self {
        Self {
            generation: snapshot.generation,
            epoch,
            instance: snapshot.reply.config.instance_id.clone(),
            hash: snapshot.reply.config.hash.clone(),
        }
    }

    /// Whether this is the key of `snapshot` on connection `epoch`.
    pub fn is(&self, snapshot: &Snapshot, epoch: u64) -> bool {
        self.generation == snapshot.generation
            && self.epoch == epoch
            && self.instance == snapshot.reply.config.instance_id
            && self.hash == snapshot.reply.config.hash
    }
}

/// Another host's keymap as layers for this computer's server to resolve its own config
/// above (#379). Only the worker of this user's own server is ever sent one.
#[derive(Clone)]
pub struct MergeDeclaration {
    /// The front end's name for the host whose sessions the merged map is for.
    pub for_host: u64,
    pub key: MergeKey,
    /// `client.keymap` with the host's layers as `defaults` and this client's own actions
    /// and overrides, as in its ordinary request.
    pub request: Keymap,
    pub overrides: Overrides,
    pub chain: Arc<chain::Chain>,
}

/// This computer's config resolved above another host's, for that host's sessions.
#[derive(Clone)]
pub struct Merged {
    /// Names this result, unlike every other, for anything that belongs to one keymap.
    pub serial: u64,
    pub key: MergeKey,
    /// The reply, with the modes only the host declares exclusive restored.
    pub reply: KeymapResponse,
    pub resolved: Resolved,
    pub chain: Arc<chain::Chain>,
}

impl Merged {
    /// The result of `declaration`, from this computer's `reply` to it.
    pub fn new(declaration: &MergeDeclaration, mut reply: KeymapResponse) -> Self {
        static SERIALS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        chain::merge_modes(&mut reply, &declaration.chain.modes);
        Self {
            serial: SERIALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            key: declaration.key.clone(),
            resolved: Resolved::from_server(&reply, &declaration.overrides),
            reply,
            chain: declaration.chain.clone(),
        }
    }
}

/// What a front end declared to one worker: its own keymap request, and on this computer's
/// worker the merges for other hosts. Kept across reconnects, and all asked again whenever
/// the server's config may have changed.
#[derive(Default)]
pub(super) struct Declared {
    base: Option<Box<Declaration>>,
    merges: HashMap<u64, Box<MergeDeclaration>>,
}

impl Declared {
    /// A new base declaration. Merges made under another generation are stale: the front
    /// end declares them again once the other hosts have answered the new generation.
    pub(super) fn declare(&mut self, shared: &Shared, new: Box<Declaration>) {
        self.merges
            .retain(|_, merge| merge.key.generation == new.generation);
        let merges = &self.merges;
        shared.update(|m| {
            m.merged.retain(|host, _| merges.contains_key(host));
            m.merged_errors.retain(|host, _| merges.contains_key(host));
        });
        self.base = Some(new);
    }

    /// Keep `new` for this and later connections, replacing the host's earlier merge.
    pub(super) fn merge(&mut self, new: Box<MergeDeclaration>) -> &MergeDeclaration {
        let host = new.for_host;
        self.merges.insert(host, new);
        &self.merges[&host]
    }

    /// Forget `host`'s merge and its result at once.
    pub(super) fn drop_merge(&mut self, shared: &Shared, host: u64) {
        self.merges.remove(&host);
        shared.update(|m| {
            m.merged.remove(&host);
            m.merged_errors.remove(&host);
        });
    }

    /// The server's config changed, or may have. The base keymap stays in effect for this
    /// host's own keys until its replacement arrives, as it always did. What is layered is
    /// stale from this moment: the merges go at once and the base is marked as refreshing,
    /// so no mode or prefix keeps running under a merged map while a reply is awaited.
    /// Wakes the front end. [`refresh`] always follows, and clears the mark.
    pub(super) fn invalidate(&self, shared: &Shared) {
        if self.base.is_some() {
            shared.update(|m| {
                m.keymap_refreshing = true;
                m.merged.clear();
                m.merged_errors.clear();
            });
        }
    }

    /// Ask for the base keymap, then every merge over it. Best effort, like the base.
    pub(super) async fn refresh(&self, control: &mut Client, shared: &Shared) {
        let Some(base) = &self.base else {
            return;
        };
        refresh(control, shared, base).await;
        for merge in self.merges.values() {
            refresh_merged(control, shared, merge).await;
        }
    }

    /// Whether `keymap_changed` names a config other than the one the base map is from.
    pub(super) fn changed(&self, shared: &Shared, event: &serde_json::Value) -> bool {
        let m = shared.model.lock().expect("host model");
        m.connected && changed(m.keymap.as_deref(), event)
    }
}

/// A config load counter alone is not a change. A restarted instance always is.
pub(super) fn changed(snapshot: Option<&Snapshot>, event: &serde_json::Value) -> bool {
    let Some(snapshot) = snapshot else {
        return true;
    };
    event["hash"]
        .as_str()
        .is_none_or(|hash| hash != snapshot.reply.config.hash)
        || event["instance_id"]
            .as_str()
            .is_some_and(|id| id != snapshot.reply.config.instance_id)
}

pub(super) async fn refresh(control: &mut Client, shared: &Shared, declaration: &Declaration) {
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        control.call(declaration.request.clone()),
    )
    .await;
    let result = match result {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match result {
        Ok(reply) => {
            let resolved = Resolved::from_server(&reply, &declaration.overrides);
            shared.update(|m| {
                m.keymap = Some(Arc::new(Snapshot {
                    generation: declaration.generation,
                    reply,
                    resolved,
                }));
                m.keymap_error = None;
                m.keymap_revision += 1;
                m.keymap_refreshing = false;
            });
        }
        Err(error) => {
            let message = format!("client.keymap failed; using local shortcuts: {error}");
            eprintln!("warning: {message}");
            shared.update(|m| {
                m.keymap = None;
                m.keymap_error = Some(message);
                m.keymap_revision += 1;
                m.keymap_refreshing = false;
            });
        }
    }
}

/// One `client.keymap` with another host's layers as `defaults`. A failure leaves that host
/// its own keymap and says why; it never changes this connection.
pub(super) async fn refresh_merged(
    control: &mut Client,
    shared: &Shared,
    declaration: &MergeDeclaration,
) {
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        control.call(declaration.request.clone()),
    )
    .await;
    let result = match result {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    let host = declaration.for_host;
    match result {
        Ok(reply) => {
            let merged = Arc::new(Merged::new(declaration, reply));
            shared.update(|m| {
                m.merged.insert(host, merged);
                m.merged_errors.remove(&host);
            });
        }
        Err(error) => {
            eprintln!("warning: client.keymap for another host's sessions failed: {error}");
            shared.update(|m| {
                m.merged.remove(&host);
                m.merged_errors
                    .insert(host, (declaration.key.clone(), error));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refresh_checks_hash_and_instance_not_load_counter() {
        let mut snapshot = Snapshot {
            generation: 0,
            reply: KeymapResponse::default(),
            resolved: Resolved::default(),
        };
        snapshot.reply.config.hash = "hash".into();
        snapshot.reply.config.instance_id = "instance".into();
        assert!(!changed(
            Some(&snapshot),
            &json!({"hash":"hash","generation":999})
        ));
        assert!(changed(Some(&snapshot), &json!({"hash":"new"})));
        assert!(changed(
            Some(&snapshot),
            &json!({"hash":"hash","instance_id":"new"})
        ));
        assert!(changed(None, &json!({"hash":"hash"})));
    }
}
