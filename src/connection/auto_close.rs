//! Auto-close a disposable `-e`/`--exec` session when its launched command exits and the
//! session has no blocks or windows left (#454). Only the session this connection created
//! for the launch is tracked; reconnect forgets it, and the one close request goes to the
//! UI, which sends it through `Workspace::send_close`. The close is only for that empty,
//! windowless session, so nothing is lost, and asks for no undo hold: Rex's session.destroy
//! contract holds undo only for a session with a window. The UI rechecks the view revision
//! from the empty inventory right before sending; the API has no conditional destroy, so
//! another client can still create a block or window between that check and the server
//! applying the close.
use super::{
    Client, Shared,
    session_close::{self, Blocks},
};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use rexrs::api::{Method, session};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// How long the one `session.list_blocks` read waits before giving up without closing.
pub const TIMEOUT: Duration = Duration::from_secs(3);

/// The close the worker asks the UI to send through `Workspace::send_close`. It is valid
/// only on `epoch` and while the session's view is still `view_revision` with no windows;
/// taken once and never retried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseRequest {
    pub epoch: u64,
    pub session: String,
    pub view_revision: u64,
}

#[derive(Default)]
pub(super) struct Tracker {
    target: Option<Target>,
    reads: FuturesUnordered<BoxFuture<'static, Reply>>,
}

struct Target {
    epoch: u64,
    session: String,
    launched: HashSet<String>,
    checking: bool,
}

pub(super) struct Reply {
    epoch: u64,
    session: String,
    blocks: Blocks,
}

impl Tracker {
    /// Remember the disposable session this connection just created, with the block IDs
    /// its launched terminal started in.
    pub(super) fn begin(&mut self, epoch: u64, session: String, launched: Vec<String>) {
        if launched.is_empty() {
            return;
        }
        self.target = Some(Target {
            epoch,
            session,
            launched: launched.into_iter().collect(),
            checking: false,
        });
    }

    pub(super) fn in_flight(&self) -> bool {
        !self.reads.is_empty()
    }

    /// Read the session's full block inventory once its launched block is gone from its
    /// view and it has no windows left. Never closes while anything remains, and abandons
    /// the session as soon as another tab or block is known.
    pub(super) async fn start(
        &mut self,
        control: &mut Client,
        shared: &Shared,
    ) -> anyhow::Result<()> {
        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };
        if target.checking {
            return Ok(());
        }
        let epoch = target.epoch;
        let session_id = target.session.clone();
        let launched = target.launched.clone();
        enum Decision {
            Wait,
            Abandon,
            Check,
        }
        let decision = {
            let model = shared.model.lock().expect("host model");
            if model.connection_epoch != epoch
                || !model.sessions.iter().any(|s| s.session_id == session_id)
            {
                Decision::Abandon
            } else {
                match model.views.get(&session_id) {
                    None => Decision::Wait,
                    Some(view) => {
                        let launched_here = view
                            .windows
                            .iter()
                            .flat_map(|window| &window.layers)
                            .flat_map(|layer| &layer.blocks)
                            .filter_map(|block| block.block_id.as_deref())
                            .any(|block| launched.contains(block));
                        if launched_here {
                            Decision::Wait
                        } else if !view.windows.is_empty() {
                            // The launched command's block is gone but tabs or blocks
                            // remain: this session is no longer disposable.
                            Decision::Abandon
                        } else {
                            Decision::Check
                        }
                    }
                }
            }
        };
        if matches!(decision, Decision::Abandon) {
            self.target = None;
            return Ok(());
        }
        if !matches!(decision, Decision::Check) {
            return Ok(());
        }
        let target = self.target.as_mut().expect("target");
        target.checking = true;
        let deadline = tokio::time::Instant::from_std(Instant::now() + TIMEOUT);
        let request = control.transport().detach(
            session::ListBlocks::NAME,
            session::ListBlocks::new(&session_id),
        );
        let receiver = match tokio::time::timeout_at(deadline, request).await {
            Ok(Ok(receiver)) => receiver,
            Ok(Err(error @ (rexrs::Error::Transport(_) | rexrs::Error::Closed { .. }))) => {
                return Err(error.into());
            }
            _ => {
                // Could not ask: never close on an unread inventory, and never retry.
                self.target = None;
                return Ok(());
            }
        };
        self.reads.push(Box::pin(async move {
            let blocks = match tokio::time::timeout_at(deadline, receiver).await {
                Ok(Ok(text)) => session_close::classify(&text),
                _ => Blocks::Unknown,
            };
            Reply {
                epoch,
                session: session_id,
                blocks,
            }
        }));
        Ok(())
    }

    pub(super) async fn finished(&mut self) -> Reply {
        self.reads
            .next()
            .await
            .expect("in-flight disposable session inventory")
    }

    /// Record the one inventory read. Empty and still empty on this connection requests a
    /// single close; anything else abandons the session without a second attempt.
    pub(super) fn record(&mut self, shared: &Shared, reply: Reply) {
        let Some(target) = self.target.take() else {
            return;
        };
        if target.epoch != reply.epoch
            || target.session != reply.session
            || reply.blocks != Blocks::Empty
        {
            return;
        }
        shared.update(|m| {
            let revision = m
                .views
                .get(&reply.session)
                .filter(|view| view.windows.is_empty())
                .map(|view| view.revision);
            if let Some(view_revision) = revision
                && m.connected
                && m.connection_epoch == reply.epoch
                && m.sessions.iter().any(|s| s.session_id == reply.session)
            {
                m.auto_close = Some(CloseRequest {
                    epoch: reply.epoch,
                    session: reply.session,
                    view_revision,
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_without_a_launched_block_is_not_tracked() {
        let mut tracker = Tracker::default();
        tracker.begin(1, "s".into(), Vec::new());
        assert!(!tracker.in_flight());
        assert!(tracker.target.is_none());
    }
}
