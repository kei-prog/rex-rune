//! On-demand listening ports for the current session. Reach decisions belong to the model.
use super::{
    activity::{pane_name, tab_name},
    keycaps::keycap,
    panel::{Entry, Intent, PanelKind},
    theme::*,
    widgets::list_highlight,
    workspace::{HostId, Workspace},
};
use rex_rune::{
    connection::{HostCommand, HostModel, activity::TERMINAL},
    ports::{
        self, AddressScope, HostLocality, PORTS_EVENTS_MIN_API_REVISION, PORTS_MIN_API_REVISION,
        PortAddress, PortForwardState as State, PortsStatus,
    },
};
use rexrs::api::session::{LayerBlock, Window};
use rune::{Cursor, El, Tx, col, el, row, text};

pub const ACTION: &str = "client.ports";
pub const API_15: &str = "This server doesn't report port changes. Reopen to refresh.";
pub const PARTIAL: &str = "Some programs couldn't be inspected, so ports may be missing.";
const CAPPED: &str = "Some ports aren't shown because the client reached its display limit.";
const TRUNCATED: &str = "The server shortened its list, so ports may be missing.";

#[derive(Clone, Debug)]
pub struct Target {
    pub host: HostId,
    pub session: Option<String>,
    first: Option<String>,
}

#[derive(PartialEq, Eq)]
pub struct Watch {
    host: HostId,
    epoch: u64,
    session: String,
}

#[derive(Clone, Debug)]
pub struct PortKey {
    host: HostId,
    block: Option<String>,
    address: PortAddress,
    port: u16,
    managed: bool,
}

impl PortKey {
    fn id(&self) -> String {
        // Length-prefix the block, since a raw address may itself contain delimiters.
        let prefix = if self.managed {
            format!("forward:{}:", self.port)
        } else {
            String::new()
        };
        let Some(block) = &self.block else {
            return prefix;
        };
        format!(
            "{prefix}ports:{}:{}:{}:{}",
            block.len(),
            block,
            self.port,
            self.address
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Open,
    Forward,
}

impl Reach {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Forward => "Copy ssh -L",
        }
    }
}

pub struct Presentation {
    pub process: Option<String>,
    pub reach: Option<Reach>,
    state: Option<State>,
    managed: bool,
}

impl Presentation {
    fn toggle(&self) -> Option<&'static str> {
        match self.state {
            Some(State::Stopping) => None,
            Some(State::Failed { .. }) => Some("Retry"),
            Some(_) => Some("Stop"),
            None => self.managed.then_some("Forward"),
        }
    }
}

fn status(state: State) -> String {
    match state {
        State::Starting => "Starting…".into(),
        State::Active { local } => format!("Forwarded to 127.0.0.1:{local}"),
        State::Reconnecting { attempt, .. } => format!("Reconnecting (attempt {attempt})"),
        State::Failed { reason } => reason.into(),
        State::Stopping => "Stopping…".into(),
    }
}

#[derive(Clone, Copy)]
pub(super) enum PortAction {
    Copy,
    Alternate,
    Reach(Reach),
    Toggle,
    Start,
    Stop,
}

#[derive(Default)]
pub struct Coverage {
    pub remote: Option<String>,
    pub partial: bool,
    pub limits: Option<&'static str>,
    pub api15: bool,
    pub locality: Option<HostLocality>,
    pub empty: &'static str,
}

fn blocks(model: &HostModel) -> impl Iterator<Item = (&Window, &LayerBlock, &str)> {
    model
        .view()
        .into_iter()
        .flat_map(|v| &v.windows)
        .flat_map(|w| {
            w.layers
                .iter()
                .flat_map(|l| &l.blocks)
                .filter_map(move |b| {
                    if b.creator_name.as_deref() == Some(TERMINAL) {
                        Some((w, b, b.block_id.as_deref()?))
                    } else {
                        None
                    }
                })
        })
}

fn supported(model: &HostModel) -> bool {
    model.connected && model.protocol.api_revision_at_least(PORTS_MIN_API_REVISION)
}

fn reach(endpoint: &str, locality: HostLocality, entry: &ports::PortEntry) -> Option<Reach> {
    if ports::open_url(locality, &entry.address, entry.port).is_some() {
        Some(Reach::Open)
    } else if ports::ssh_forward_command(endpoint, &entry.address, entry.port).is_some() {
        Some(Reach::Forward)
    } else {
        None
    }
}

impl Workspace {
    pub fn show_ports(&mut self, first: Option<String>) {
        let model = self.model();
        let session = model.selected.clone();
        let title = session
            .as_ref()
            .and_then(|id| model.sessions.iter().find(|s| &s.session_id == id))
            .map(|s| s.label.as_str())
            .filter(|label| !label.is_empty())
            .map_or_else(
                || "Listening ports".into(),
                |label| format!("Listening ports · {label}"),
            );
        let target = Target {
            host: self.hosts[self.active].id,
            session,
            first,
        };
        self.open_panel(
            PanelKind::Ports(target),
            &title,
            &[("", "Filter ports…", "")],
        );
        // The pane menu's block only sets the initial grouping, not the popup's lifetime.
        self.panel.as_mut().unwrap().target = None;
    }

    pub fn ports_target(&self) -> Option<&Target> {
        match &self.panel.as_ref()?.kind {
            PanelKind::Ports(target) => Some(target),
            _ => None,
        }
    }

    pub fn ports_in_context(&self, target: &Target) -> bool {
        let host = &self.hosts[self.active];
        host.id == target.host && (!host.model.connected || host.model.selected == target.session)
    }

    pub(super) fn refresh_ports_watch(&mut self) {
        let next = self.ports_target().and_then(|target| {
            let model = self.model();
            if self.ports_in_context(target) && supported(model) {
                let session = target.session.as_ref()?;
                if !model.views.contains_key(session) || model.background_views.contains(session) {
                    return None;
                }
                Some(Watch {
                    host: target.host,
                    epoch: model.connection_epoch,
                    session: session.clone(),
                })
            } else {
                None
            }
        });
        if self.ports_watch == next {
            return;
        }
        if let Some(previous) = self.ports_watch.take()
            && let Some(i) = self.host_index(previous.host)
            && self.hosts[i].model.connection_epoch == previous.epoch
            && supported(&self.hosts[i].model)
        {
            self.send(
                i,
                HostCommand::WatchPorts {
                    epoch: previous.epoch,
                    session: None,
                },
            );
        }
        if let Some(watch) = &next {
            self.send(
                self.active,
                HostCommand::WatchPorts {
                    epoch: watch.epoch,
                    session: Some(watch.session.clone()),
                },
            );
        }
        self.ports_watch = next;
    }

    pub fn ports_entries(&self, target: &Target, lower: &str) -> Vec<Entry> {
        let model = self.model();
        if !self.ports_in_context(target) {
            return Vec::new();
        }
        let host = &self.settings.hosts[self.active];
        let locality = HostLocality::from_endpoint(&host.endpoint);
        let mut missing = model.port_forwards.clone();
        let mut ordered: Vec<_> = if supported(model)
            && !target
                .session
                .as_ref()
                .is_some_and(|s| model.background_views.contains(s))
        {
            blocks(model).collect()
        } else {
            Vec::new()
        };
        if let Some(i) = ordered
            .iter()
            .position(|(_, _, id)| Some(*id) == target.first.as_deref())
        {
            ordered[..=i].rotate_right(1);
        }
        let mut entries = Vec::new();
        for (window, block, id) in ordered {
            let Some(snapshot) = model
                .ports
                .get(id)
                .filter(|snapshot| !snapshot.ports.is_empty())
            else {
                continue;
            };
            let tab = tab_name(model, window, self.generated_titles());
            let pane = pane_name(model, block, self.generated_titles());
            let group = format!("{tab} · {pane}");
            let group_search = group.to_lowercase();
            for port in &snapshot.ports {
                let address = port.address.canonical();
                let label = format!(":{}", port.port);
                let process = snapshot.process(port.pid);
                let process_label = process.map(|p| p.basename()).filter(|p| !p.is_empty());
                let managed = rex_rune::platform::local::SSH_AVAILABLE
                    && ports::managed_forward_target(&host.endpoint, port).is_some();
                let state = if managed {
                    missing.remove(&port.port);
                    model.port_forwards.get(&port.port).copied()
                } else {
                    None
                };
                let progress = state.map(status);
                if !lower.is_empty()
                    && !label.contains(lower)
                    && !address.to_lowercase().contains(lower)
                    && !group_search.contains(lower)
                    && !progress
                        .as_ref()
                        .is_some_and(|s| s.to_lowercase().contains(lower))
                    && !process_label.is_some_and(|p| p.to_lowercase().contains(lower))
                {
                    continue;
                }
                let detail = progress.unwrap_or_else(|| match port.address.scope() {
                    AddressScope::Loopback if locality == HostLocality::Local => {
                        "this computer only".into()
                    }
                    AddressScope::Loopback => format!("loopback on {}", host.label),
                    AddressScope::Wildcard => "all interfaces".into(),
                    AddressScope::Specific | AddressScope::LinkLocalZoned => address.clone(),
                    AddressScope::Unparsable => "port only".into(),
                });
                let key = PortKey {
                    host: target.host,
                    block: Some(id.into()),
                    address: port.address.clone(),
                    port: port.port,
                    managed,
                };
                let row_id = key.id();
                let mut entry =
                    Entry::new(label, detail, &group, Intent::Port(key)).group_named(&group);
                entry.id = Some(row_id.into());
                entry.group_key = Some(id.into());
                entry.port = Some(Presentation {
                    process: process_label.map(str::to_owned),
                    reach: if matches!(state, Some(State::Active { .. })) {
                        Some(Reach::Open)
                    } else {
                        reach(&host.endpoint, locality, port)
                    },
                    state,
                    managed,
                });
                entries.push(entry);
            }
        }
        for (port, state) in missing {
            let group = "Managed forwards";
            let label = format!(":{port}");
            let detail = status(state);
            if !label.contains(lower)
                && !detail.to_lowercase().contains(lower)
                && !group.to_lowercase().contains(lower)
                && !"127.0.0.1".contains(lower)
            {
                continue;
            }
            let key = PortKey {
                host: target.host,
                block: None,
                address: PortAddress::parse("127.0.0.1"),
                port,
                managed: true,
            };
            let id = key.id();
            let mut entry = Entry::new(label, detail, group, Intent::Port(key)).group_named(group);
            entry.id = Some(id.into());
            entry.port = Some(Presentation {
                process: None,
                managed: true,
                state: Some(state),
                reach: Some(if matches!(state, State::Active { .. }) {
                    Reach::Open
                } else {
                    Reach::Forward
                }),
            });
            entries.push(entry);
        }
        entries
    }

    pub fn ports_coverage(&self) -> Coverage {
        let model = self.model();
        let host = &self.settings.hosts[self.active];
        let locality = HostLocality::from_endpoint(&host.endpoint);
        let mut coverage = Coverage {
            remote: (locality != HostLocality::Local).then(|| {
                format!(
                    "These ports are open on {}, not on this computer.",
                    host.label
                )
            }),
            ..Coverage::default()
        };
        let has_forwards = !model.port_forwards.is_empty();
        if has_forwards {
            coverage.locality = Some(locality);
            coverage.remote = Some(if model.connected {
                format!("Remote ports on {}", host.label)
            } else {
                format!(
                    "{} is offline. SSH forwards are managed separately.",
                    host.label
                )
            });
        }
        if !supported(model) {
            coverage.empty = if has_forwards {
                "No matching ports."
            } else if !model.connected {
                "Host is disconnected."
            } else {
                "This Rex server can't list ports. Update Rex on the host."
            };
            return coverage;
        }
        coverage.locality = Some(locality);
        coverage.api15 = !model
            .protocol
            .api_revision_at_least(PORTS_EVENTS_MIN_API_REVISION);
        let mut count = 0;
        let mut unsupported = 0;
        let mut reading = false;
        let mut missing = false;
        let mut any_ports = false;
        let mut capped = false;
        let mut truncated = false;
        for (_, _, id) in blocks(model) {
            count += 1;
            reading |= model.ports_reading.contains(id);
            if let Some(snap) = model.ports.get(id) {
                unsupported += usize::from(snap.status == PortsStatus::Unsupported);
                coverage.partial |= snap.status == PortsStatus::Partial;
                truncated |= snap.truncated;
                capped |= snap.capped;
                any_ports |= !snap.ports.is_empty();
            } else {
                missing = true;
            }
        }
        coverage.limits = match (truncated, capped) {
            (true, true) => {
                Some("The server shortened its report, and the client reached its display limit.")
            }
            (true, false) => Some(TRUNCATED),
            (false, true) => Some(CAPPED),
            _ => None,
        };
        coverage.empty = if any_ports || has_forwards {
            "No matching ports."
        } else if reading {
            "Reading ports…"
        } else if count > 0 && unsupported == count {
            "Rex can't list ports for this terminal."
        } else if missing {
            "Some ports could not be read. Reopen to try again."
        } else if coverage.partial || coverage.limits.is_some() || unsupported > 0 {
            "No listening ports reported."
        } else {
            "No listening ports in this session."
        };
        coverage
    }

    pub(super) fn seed_ports_selection(&mut self) {
        if self.ports_target().is_none() {
            return;
        }
        let Some((_, id)) = self.panel.as_ref().and_then(|p| p.row.as_ref()) else {
            self.select_row(0);
            return;
        };
        // Follow a forward between its pane and the host-only group. Never
        // give a removed row's selection to a different remote port.
        if id.starts_with("forward:") {
            let entries = self.entries();
            if !entries.iter().any(|e| e.id.as_deref() == Some(id))
                && let Some(index) = entries.iter().position(|e| {
                    let Intent::Port(key) = &e.action else {
                        return false;
                    };
                    let prefix = format!("forward:{}:", key.port);
                    key.managed && (id == &prefix || key.block.is_none() && id.starts_with(&prefix))
                })
            {
                self.select_row(index);
            }
        }
    }

    pub(super) fn submit_port(&mut self, action: PortAction, tx: &mut Tx) {
        if tx.key_repeat() {
            return;
        }
        let Some((_, id)) = self.panel.as_ref().and_then(|p| p.row.as_ref()) else {
            return;
        };
        self.run_port_action(&id.clone(), action, tx);
    }

    pub(super) fn use_port(&mut self, key: &PortKey, action: PortAction, tx: &mut Tx) {
        if self.hosts[self.active].id == key.host {
            self.run_port_action(&key.id(), action, tx);
        }
    }

    fn run_port_action(&mut self, id: &str, action: PortAction, tx: &mut Tx) {
        if self.remote_dispatch.is_some() || self.ports_target().is_none() {
            return;
        }
        let Some(entry) = self
            .entries()
            .into_iter()
            .find(|e| e.id.as_deref() == Some(id))
        else {
            return;
        };
        let (Intent::Port(key), Some(row)) = (entry.action, entry.port) else {
            return;
        };
        // A button labelled Copy ssh -L must never open the browser.
        if matches!(action, PortAction::Reach(expected) if row.reach != Some(expected)) {
            return;
        }
        let host = &self.settings.hosts[self.active];
        let locality = HostLocality::from_endpoint(&host.endpoint);
        let remote_port = key.port;
        if matches!(action, PortAction::Copy) {
            let address = ports::copy_address(&key.address, remote_port);
            let notice = if locality == HostLocality::Local {
                format!("Copied {address}")
            } else {
                format!("Copied {address} (on {})", host.label)
            };
            tx.copy(address);
            self.inform(notice);
        } else if matches!(
            action,
            PortAction::Start | PortAction::Stop | PortAction::Toggle
        ) {
            if !row.managed || matches!(row.state, Some(State::Stopping)) {
                return;
            }
            let start = matches!(row.state, None | Some(State::Failed { .. }));
            let command = match action {
                PortAction::Start if !start => return,
                PortAction::Stop if row.state.is_none() => return,
                PortAction::Start | PortAction::Toggle if start => {
                    HostCommand::StartPortForward { remote_port }
                }
                _ => HostCommand::StopPortForward { remote_port },
            };
            self.send(self.active, command);
        } else if let Some(State::Active { local }) = row.state {
            if let Some(url) = ports::forwarded_url(local) {
                self.open_link(url);
            }
        } else if let Some(url) = ports::open_url(locality, &key.address, remote_port) {
            self.open_link(url);
        } else if let Some(command) =
            ports::ssh_forward_command(&host.endpoint, &key.address, remote_port)
        {
            let notice = format!("Copied ssh -L command for {}", host.label);
            tx.copy(command);
            self.inform(notice);
        }
    }
}

pub fn port_row(
    entry: &Entry,
    port: &Presentation,
    index: usize,
    selected: bool,
    search_focused: bool,
) -> El {
    let Intent::Port(key) = &entry.action else {
        unreachable!()
    };
    let id = key.id();
    let copy = key.clone();
    let controls = key.clone();
    let mut result = row()
        .key(format!("entry:{index}"))
        .role("menuitem")
        .label(format!("{}, {}", entry.label, entry.detail))
        .w_full()
        .h(44.)
        .px(9.)
        .center_y()
        .cursor(Cursor::Pointer)
        // A live report can move a different row under a resting pointer.
        // Only pointer movement should take the selection from the keyboard.
        .on_pointer_move_local(move |s: &mut Workspace, _, tx| {
            if selected {
                tx.live_only();
                return;
            }
            if let Some(i) = s
                .entries()
                .iter()
                .position(|e| e.id.as_deref() == Some(id.as_str()))
            {
                s.select_row(i);
            }
        })
        .on_press(move |s: &mut Workspace, tx: &mut Tx| s.use_port(&copy, PortAction::Copy, tx));
    if selected {
        result = result.child(list_highlight("sel:ports", false, search_focused));
    }
    let secondary = rgb(if selected {
        muted_on_selected()
    } else {
        muted_on_popover()
    });
    let primary = row()
        .w_full()
        .gap(10.)
        .center_y()
        .child(text(entry.label.clone()).font(mono(13.)).color(rgb(ink())))
        .children(port.process.as_ref().map(|p| {
            text(p.clone())
                .key(format!("port-process:{index}"))
                .font(mono(12.))
                .color(secondary)
                .shrink()
                .min_w(0.)
                .truncate_middle()
                .help_when_truncated(p.clone())
        }));
    let content = col()
        .grow(1.)
        .shrink()
        .min_w(0.)
        .gap(2.)
        .child(primary)
        .child(
            text(entry.detail.clone())
                .key(format!("port-scope:{index}"))
                .font(ui(11.))
                .color(
                    if matches!(
                        port.state,
                        Some(State::Failed { .. } | State::Reconnecting { .. })
                    ) {
                        rgb(warning())
                    } else {
                        secondary
                    },
                )
                .truncate()
                .help_when_truncated(entry.detail.clone()),
        );
    result.child(content).children(selected.then(|| {
        let button = |label, action| {
            let key = controls.clone();
            port_button(label)
                .on_press(move |s: &mut Workspace, tx: &mut Tx| s.use_port(&key, action, tx))
        };
        row()
            .ml(8.)
            .gap(5.)
            .child(button("Copy", PortAction::Copy))
            .children(
                port.reach
                    .map(|action| button(action.label(), PortAction::Reach(action))),
            )
            .children(port.toggle().map(|label| {
                button(
                    label,
                    if matches!(port.state, None | Some(State::Failed { .. })) {
                        PortAction::Start
                    } else {
                        PortAction::Stop
                    },
                )
            }))
            .children(
                matches!(port.state, Some(State::Failed { .. }))
                    .then(|| button("Dismiss", PortAction::Stop)),
            )
    }))
}

fn port_button(label: &'static str) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .h(24.)
        .px(8.)
        .center()
        .radius(6.)
        .fill(tint(0.065))
        .hover(tint(0.12))
        .press(tint(0.16))
        .preserve_focus_on_press(true)
        .tab_index(-1)
        .cursor(Cursor::Pointer)
        .child(text(label).font(medium(11.5)).color(rgb(ink())))
}

pub fn remote_line(s: &Workspace, label: &str) -> El {
    let count = s
        .model()
        .port_forwards
        .values()
        .filter(|state| {
            matches!(
                state,
                State::Starting | State::Active { .. } | State::Reconnecting { .. }
            )
        })
        .count();
    let host = s.hosts[s.active].id;
    row()
        .w_full()
        .h(24.)
        .px(10.)
        .center_y()
        .gap(8.)
        .child(
            text(label.to_owned())
                .font(ui(11.))
                .color(rgb(muted_on_popover()))
                .grow(1.)
                .shrink()
                .min_w(0.)
                .truncate()
                .help_when_truncated(label.to_owned()),
        )
        .children((count > 1).then(|| {
            port_button("Stop all").on_press(move |s: &mut Workspace, _: &mut Tx| {
                if s.remote_dispatch.is_none()
                    && s.ports_target()
                        .is_some_and(|target| target.host == host && s.ports_in_context(target))
                {
                    s.send(s.active, HostCommand::StopAllPortForwards);
                }
            })
        }))
}

pub fn ports_footer(coverage: &Coverage, selected: Option<&Presentation>) -> El {
    let hint = |modifier: bool, shift: bool, label: &str| {
        row()
            .gap(3.)
            .center_y()
            .children(modifier.then(|| keycap(super::platform::keys::primary_name(), false)))
            .children(shift.then(|| keycap("Shift", false)))
            .child(keycap("Enter", false))
            .child(
                text(label.to_owned())
                    .ml(2.)
                    .font(ui(11.))
                    .color(rgb(muted_on_popover())),
            )
    };
    let mut footer = col().w_full().gap(1.);
    if coverage.api15 {
        footer = footer.child(coverage_line(API_15));
    }
    if coverage.locality.is_some() {
        footer = footer.child(
            row()
                .h(28.)
                .px(10.)
                .gap(12.)
                .center_y()
                .child(hint(false, false, "Copy"))
                .children(
                    selected
                        .and_then(|p| p.reach)
                        .map(|reach| hint(true, false, reach.label())),
                )
                .children(
                    selected
                        .and_then(Presentation::toggle)
                        .map(|label| hint(true, true, label)),
                ),
        );
    }
    footer
}

pub fn coverage_line(label: &str) -> El {
    row().w_full().h(23.).px(10.).center_y().child(
        text(label.to_owned())
            .font(ui(11.))
            .color(rgb(muted_on_popover()))
            .truncate()
            .help_when_truncated(label.to_owned()),
    )
}

pub fn partial_line() -> El {
    row()
        .w_full()
        .h(23.)
        .px(10.)
        .gap(6.)
        .center_y()
        .child(
            row()
                .key("ports-partial")
                .h(20.)
                .px(6.)
                .radius(6.)
                .center()
                .fill(rgb(warning()).alpha(0.12))
                .child(
                    text("Partial")
                        .font(medium(10.5))
                        .color(rgb(chip_ink(warning()))),
                ),
        )
        .child(
            text(PARTIAL)
                .font(ui(11.))
                .color(rgb(muted_on_popover()))
                .truncate()
                .help_when_truncated(PARTIAL),
        )
}
