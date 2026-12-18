//! External quick-preview routing (`quick_preview_command`) for terminal URLs and local/remote
//! file paths triggered by keyboard link hints or Ctrl+click.
use super::{
    term::ClickedLink,
    workspace::{HostId, Workspace},
};
use rex_rune::{
    connection::{HostCommand, downloads::Request},
    download::{self, Failure, State as DownloadState, Transfer},
    hints::{HintTarget, detect_target_at},
    links::Link,
    platform::fs::create_private_staging_dir,
    ports::HostLocality,
};
use rune::Tx;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

/// Maximum number of completed remote quick-preview staging directories kept alive so an external
/// preview window can keep reading recent files without unbounded disk growth.
const MAX_RETAINED_STAGED: usize = 16;

struct PendingDownload {
    remote_path: String,
    staging_dir: TempDir,
    line: Option<u32>,
    column: Option<u32>,
}

/// Test-only record of a spawned quick-preview command.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnRecord {
    pub command: Vec<String>,
    pub target: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

#[derive(Default)]
pub struct State {
    pending: HashMap<(HostId, u64), PendingDownload>,
    /// All transfer IDs created for transient quick-preview staging so they stay out of the
    /// user-facing Downloads popover/chip even after completion or staging cleanup.
    owned_transfers: HashSet<(HostId, u64)>,
    /// Completed remote preview directories kept alive until evicted or workspace exit.
    retained: VecDeque<TempDir>,
    #[cfg(test)]
    pub spawned: Vec<SpawnRecord>,
    #[cfg(test)]
    pub fail_spawn: bool,
}

impl State {
    pub fn contains_pending(&self, host_id: HostId, transfer_id: u64) -> bool {
        self.pending.contains_key(&(host_id, transfer_id))
    }

    pub fn owns_transfer(&self, host_id: HostId, transfer_id: u64) -> bool {
        self.owned_transfers.contains(&(host_id, transfer_id))
    }

    fn retain_staged(&mut self, dir: TempDir) {
        while self.retained.len() >= MAX_RETAINED_STAGED {
            self.retained.pop_front();
        }
        self.retained.push_back(dir);
    }
}

/// Whether `uri` is an `http://` or `https://` web URL eligible for quick preview.
pub fn is_web_preview_url(uri: &str) -> bool {
    let trimmed = uri.trim();
    trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

fn resolve_program(program: &str) -> PathBuf {
    if let Some(rest) = program.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
    {
        return home.join(rest);
    }
    PathBuf::from(program)
}

/// Spawns `command` with `[--line N] [--col M] -- <target>` and reaps the child asynchronously.
#[cfg_attr(test, allow(dead_code))]
pub fn spawn_quick_preview_command(
    command: &[String],
    target: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> std::io::Result<()> {
    let program = command
        .first()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "empty quick_preview_command",
            )
        })?;
    let mut cmd = Command::new(resolve_program(program));
    cmd.args(&command[1..]);
    if let Some(line) = line {
        cmd.arg("--line").arg(line.to_string());
    }
    if let Some(col) = col {
        cmd.arg("--col").arg(col.to_string());
    }
    cmd.arg("--").arg(target);
    let mut child = cmd
        .env_remove("ELECTRON_RUN_AS_NODE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let _ = std::thread::Builder::new()
        .name("rex-quick-preview-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

fn session_for_block(model: &rex_rune::connection::HostModel, block: &str) -> Option<String> {
    let has_block = |session: &str| {
        model.views.get(session).is_some_and(|view| {
            view.windows
                .iter()
                .flat_map(|w| &w.layers)
                .flat_map(|l| &l.blocks)
                .any(|b| b.block_id.as_deref() == Some(block))
        })
    };
    if let Some(selected) = model.selected.as_deref()
        && has_block(selected)
    {
        return Some(selected.to_owned());
    }
    if let Some(found) = model.views.keys().find(|session| has_block(session)) {
        return Some(found.clone());
    }
    model.selected.clone()
}

impl Workspace {
    /// Whether a non-empty `quick_preview_command` is configured.
    pub fn has_quick_preview_command(&self) -> bool {
        self.settings.quick_preview_command().is_some()
    }

    /// Resolves the Ctrl+hover / Ctrl+click link under `(x, y)` in terminal `key`.
    /// When `quick_preview_command` is configured, URLs and local/remote file paths
    /// route through quick preview while other links (such as app URIs) fall back to
    /// upstream `link_at`. When unset, upstream `link_at` policy applies.
    pub(super) fn ctrl_link_at(
        &self,
        key: &(HostId, String),
        x: f32,
        y: f32,
        cell: (f32, f32),
        primary: bool,
    ) -> Option<(usize, Link, ClickedLink)> {
        if primary
            && self.has_quick_preview_command()
            && let Some((index, link, target)) = self.terminal_target_at(key, x, y, cell)
        {
            return Some((index, link.clone(), ClickedLink::Preview(link, target)));
        }
        let options = self.link_options(key.0, primary);
        let (index, link) = self.terminals.get(key)?.link_at(x, y, cell, options)?;
        Some((index, link.clone(), ClickedLink::Link(link)))
    }

    /// Detects an openable URL or local/remote file path under `(x, y)` in terminal `key`.
    pub fn terminal_target_at(
        &self,
        key: &(HostId, String),
        x: f32,
        y: f32,
        cell: (f32, f32),
    ) -> Option<(usize, Link, HintTarget)> {
        let term = self.terminals.get(key)?;
        let frame = term.frame.as_ref()?;
        let index = term.index(x, y, cell);
        let host_index = self.host_index(key.0)?;
        let is_local = HostLocality::from_endpoint(&self.settings.hosts[host_index].endpoint)
            == HostLocality::Local;
        let place = self.hosts[host_index].model.places.get(&key.1);
        let cwd = place.and_then(|p| p.cwd.as_deref()).map(Path::new);
        let home_buf: Option<PathBuf> = place
            .and_then(|p| p.home.as_deref())
            .map(PathBuf::from)
            .or_else(|| {
                is_local
                    .then(|| std::env::var_os("HOME").map(PathBuf::from))
                    .flatten()
            });
        let rendered_body_bg = self.term_colors().body(frame.bg, frame.bg_from_program);
        let (link, target) = detect_target_at(
            frame,
            index,
            is_local,
            cwd,
            home_buf.as_deref(),
            Some(rendered_body_bg),
        )?;
        Some((index, link, target))
    }

    /// Activates a Ctrl+clicked URL or local/remote file target.
    pub fn open_clicked_target(
        &mut self,
        pane_key: (HostId, String),
        target: HintTarget,
        tx: &mut Tx,
    ) {
        match target {
            HintTarget::Url(url) => self.open_terminal_link(url),
            HintTarget::LocalFile {
                resolved_path,
                display_path,
                line,
                column,
            } => self.open_terminal_local_file(&resolved_path, &display_path, line, column),
            HintTarget::RemoteFile {
                remote_path,
                line,
                column,
            } => self.open_terminal_remote_file(pane_key, remote_path, line, column, tx),
            HintTarget::CopyText(_) => {}
        }
    }

    /// Tries to launch `quick_preview_command` for `target`. Returns `true` when handled.
    pub fn open_in_quick_preview(
        &mut self,
        target: &str,
        line: Option<u32>,
        col: Option<u32>,
    ) -> bool {
        let Some(command) = self.settings.quick_preview_command().map(ToOwned::to_owned) else {
            return false;
        };
        #[cfg(test)]
        {
            if self.quick_preview.fail_spawn {
                self.notify(format!(
                    "Quick preview failed for {target}: simulated failure"
                ));
                return false;
            }
            self.quick_preview.spawned.push(SpawnRecord {
                command,
                target: target.to_owned(),
                line,
                col,
            });
            true
        }
        #[cfg(not(test))]
        {
            match spawn_quick_preview_command(&command, target, line, col) {
                Ok(()) => true,
                Err(err) => {
                    self.notify(format!("Quick preview failed for {target}: {err}"));
                    false
                }
            }
        }
    }

    /// Opens a terminal-originated URL (link hint or Ctrl+click), preferring `quick_preview_command`
    /// for `http://` / `https://` URLs and falling back to the desktop opener.
    pub fn open_terminal_link(&mut self, uri: String) {
        if is_web_preview_url(&uri) && self.open_in_quick_preview(&uri, None, None) {
            return;
        }
        self.open_link(uri);
    }

    /// Opens a terminal-originated local file path, preferring `quick_preview_command` and
    /// falling back to the desktop opener.
    pub fn open_terminal_local_file(
        &mut self,
        resolved_path: &Path,
        display_path: &str,
        line: Option<u32>,
        col: Option<u32>,
    ) {
        let target = resolved_path.display().to_string();
        if self.open_in_quick_preview(&target, line, col) {
            return;
        }
        #[cfg(test)]
        {
            let _ = display_path;
            self.opened_links.push(target);
        }
        #[cfg(not(test))]
        {
            use super::platform::open;
            let Some(cmd) = open::path_command(resolved_path) else {
                self.notify(format!(
                    "Couldn't open {display_path}: not an absolute path"
                ));
                return;
            };
            let display = display_path.to_owned();
            let handle = self.handle.clone();
            if let Err(error) = std::thread::Builder::new()
                .name("rex-open-hint-file".into())
                .spawn(move || {
                    if let Err(error) = open::run(cmd) {
                        handle.update(move |s, _| {
                            s.notify(format!("Couldn't open {display}: {error}"))
                        });
                    }
                })
            {
                self.notify(format!("Couldn't open {display_path}: {error}"));
            }
        }
    }

    /// Opens a remote file path by downloading it via Rex API 13+ into a staging directory and
    /// handing the saved file to `quick_preview_command`. Falls back to copying the path when
    /// `quick_preview_command` is unset or the server cannot serve downloads.
    pub fn open_terminal_remote_file(
        &mut self,
        pane_key: (HostId, String),
        remote_path: String,
        line: Option<u32>,
        col: Option<u32>,
        tx: &mut Tx,
    ) {
        let Some(host_index) = self.host_index(pane_key.0) else {
            tx.copy(remote_path.clone());
            self.inform(format!("Copied remote path: {remote_path}"));
            return;
        };
        let locality = HostLocality::from_endpoint(&self.settings.hosts[host_index].endpoint);
        let model = &self.hosts[host_index].model;
        let can_download = self.has_quick_preview_command()
            && rex_rune::platform::downloads::available().is_ok()
            && locality != HostLocality::Local
            && model.connected
            && model
                .protocol
                .api_revision_at_least(download::MIN_API_REVISION);
        let session = session_for_block(model, &pane_key.1);

        if !can_download || session.is_none() {
            tx.copy(remote_path.clone());
            self.inform(format!("Copied remote path: {remote_path}"));
            return;
        }
        let session = session.unwrap();
        let transfer_id = download::next_id();
        #[cfg(test)]
        let parent_override = self.settings_path.parent();
        #[cfg(not(test))]
        let parent_override: Option<&Path> = None;
        let staging_dir = match create_private_staging_dir(parent_override) {
            Ok(dir) => dir,
            Err(err) => {
                self.notify(format!(
                    "Couldn't stage quick preview for {remote_path}: {err}"
                ));
                return;
            }
        };
        let staging_path = staging_dir.path().to_path_buf();

        self.quick_preview
            .owned_transfers
            .insert((pane_key.0, transfer_id));
        self.quick_preview.pending.insert(
            (pane_key.0, transfer_id),
            PendingDownload {
                remote_path: remote_path.clone(),
                staging_dir,
                line,
                column: col,
            },
        );
        self.inform(format!("Downloading {remote_path} for quick preview…"));
        self.send(
            host_index,
            HostCommand::Download(Box::new(Request::new(
                transfer_id,
                session,
                pane_key.1,
                remote_path,
                staging_path,
            ))),
        );
    }

    /// Intercepts download state updates for transfers started by [`Self::open_terminal_remote_file`].
    /// Returns `true` if `transfer` belongs to quick preview and was handled here.
    pub fn handle_quick_preview_download(
        &mut self,
        host_index: usize,
        host_id: HostId,
        transfer: &Transfer,
    ) -> bool {
        let key = (host_id, transfer.id);
        if !self.quick_preview.contains_pending(host_id, transfer.id) {
            return false;
        }
        match &transfer.state {
            DownloadState::Saved { path, .. } => {
                let qp = self.quick_preview.pending.remove(&key).unwrap();
                self.downloads.announced.insert(key);
                let saved = path.display().to_string();
                if self.open_in_quick_preview(&saved, qp.line, qp.column) {
                    self.quick_preview.retain_staged(qp.staging_dir);
                } else {
                    // Dropping `qp.staging_dir` removes the downloaded file immediately.
                    drop(qp.staging_dir);
                    self.notify(format!(
                        "Downloaded {} for quick preview, but opener failed.",
                        qp.remote_path
                    ));
                }
            }
            DownloadState::Failed(failure) => {
                let qp = self.quick_preview.pending.remove(&key).unwrap();
                drop(qp.staging_dir);
                self.downloads.announced.insert(key);
                let host = self.settings.hosts[host_index].label.clone();
                let reason = match failure {
                    Failure::ServerTooOld => {
                        format!("Rex on {host} is too old to send files.")
                    }
                    other => other.to_string(),
                };
                self.notify(format!(
                    "Quick preview download failed ({}): {reason}",
                    qp.remote_path
                ));
            }
            DownloadState::Cancelled => {
                self.quick_preview.pending.remove(&key);
                self.downloads.announced.insert(key);
            }
            DownloadState::AwaitingConfirmation(_) => {
                let qp = self.quick_preview.pending.remove(&key).unwrap();
                drop(qp.staging_dir);
                self.downloads.announced.insert(key);
                self.send(host_index, HostCommand::DownloadCancel(transfer.id));
                self.notify(format!(
                    "Quick preview skipped: {} exceeds automatic download confirmation limit.",
                    qp.remote_path
                ));
            }
            DownloadState::Requested | DownloadState::Receiving { .. } => {}
        }
        true
    }
}
