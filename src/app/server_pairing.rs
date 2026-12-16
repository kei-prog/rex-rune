//! Device pairing owned by the Rex server on its local socket.
use super::{
    dialogs,
    panel::PanelKind,
    server_page::endpoint_is_local_or_ssh,
    settings_kit::{self as kit, button, card, footnote},
    widgets::{Pill, pill},
    workspace::{HostId, Workspace},
};
use rex_rune::connection::{HostCommand, HostModel, pairing};
use rune::{El, col, el, row};

pub const REMOVE: &str = "server.pairing.remove";
pub const ACTION: &str = "client.pairing.open";

#[derive(Clone, Debug)]
pub struct Sheet {
    pub host: HostId,
    pub epoch: u64,
    pub show_link: bool,
}
#[derive(Clone, Debug)]
pub struct RemoveTarget {
    host: HostId,
    epoch: u64,
    endpoint: String,
    device_id: String,
}
#[derive(Clone)]
struct PairTarget {
    host: HostId,
    epoch: u64,
    endpoint: String,
}
impl PairTarget {
    fn active(s: &Workspace) -> Option<Self> {
        let (host, saved) = s.hosts.get(s.active).zip(s.settings.hosts.get(s.active))?;
        Some(Self {
            host: host.id,
            epoch: host.model.connection_epoch,
            endpoint: saved.endpoint.clone(),
        })
    }
    fn matches(&self, s: &Workspace) -> bool {
        s.hosts
            .get(s.active)
            .zip(s.settings.hosts.get(s.active))
            .is_some_and(|(host, saved)| {
                host.id == self.host
                    && host.model.connection_epoch == self.epoch
                    && saved.endpoint == self.endpoint
            })
    }
}

pub fn available(model: &HostModel, endpoint: &str) -> Result<(), &'static str> {
    if !model.connected {
        return Err("Available while this host is connected.");
    }
    if !endpoint_is_local_or_ssh(endpoint) {
        return Err("Pairing is managed on the server's own machine or over SSH.");
    }
    if !model
        .protocol
        .api_revision_at_least(pairing::MIN_API_REVISION)
    {
        return Err("Requires Rex Server API revision 30 or newer.");
    }
    if model
        .server_info
        .process
        .reported()
        .and_then(|p| p.pairing.as_ref())
        .is_none()
    {
        return Err("This connection does not report owner pairing.");
    }
    Ok(())
}
impl Workspace {
    pub(super) fn pairing_sheet_current(&self) -> bool {
        match self.panel.as_ref().map(|p| &p.kind) {
            Some(PanelKind::PairingSheet(sheet)) => self.hosts.get(self.active).is_some_and(|h| {
                h.id == sheet.host && h.model.connection_epoch == sheet.epoch && h.model.connected
            }),
            _ => true,
        }
    }
    pub(super) fn leave_pairing_host(&mut self, next: usize) {
        if self.active == next {
            return;
        }
        if let Some(host) = self.hosts.get(self.active) {
            let (id, epoch) = (host.id, host.model.connection_epoch);
            self.forget_pairing_link(id, epoch);
        }
    }
    pub fn open_server_pairing(&mut self) {
        let Some((host, saved)) = self
            .hosts
            .get(self.active)
            .zip(self.settings.hosts.get(self.active))
        else {
            return;
        };
        if available(&host.model, &saved.endpoint).is_err() || host.model.pairing_in_flight {
            return;
        }
        let (host_id, epoch) = (host.id, host.model.connection_epoch);
        self.open_panel(
            PanelKind::PairingSheet(Sheet {
                host: host_id,
                epoch,
                show_link: false,
            }),
            "Pair new device",
            &[],
        );
        self.send(self.active, HostCommand::OpenPairing { epoch });
    }
    pub fn renew_server_pairing(&mut self) {
        if !self.pairing_sheet_current() {
            return;
        }
        let Some(host) = self.hosts.get(self.active) else {
            return;
        };
        let epoch = host.model.connection_epoch;
        if host.model.pairing_in_flight
            || available(&host.model, &self.settings.hosts[self.active].endpoint).is_err()
        {
            return;
        }
        if let Some(panel) = &mut self.panel
            && let PanelKind::PairingSheet(sheet) = &mut panel.kind
        {
            sheet.show_link = false;
        }
        self.send(self.active, HostCommand::OpenPairing { epoch });
    }
    pub fn close_server_pairing(&mut self) {
        if !self.pairing_sheet_current() {
            return;
        }
        let Some(host) = self.hosts.get(self.active) else {
            return;
        };
        let epoch = host.model.connection_epoch;
        if host.model.pairing_in_flight
            || available(&host.model, &self.settings.hosts[self.active].endpoint).is_err()
        {
            return;
        }
        self.send(self.active, HostCommand::ClosePairing { epoch });
    }
    pub fn answer_server_pairing(&mut self, confirm: bool) {
        if !self.pairing_sheet_current() {
            return;
        }
        let Some(host) = self.hosts.get(self.active) else {
            return;
        };
        if host.model.pairing_in_flight
            || available(&host.model, &self.settings.hosts[self.active].endpoint).is_err()
        {
            return;
        }
        let Some(request) = host
            .model
            .server_info
            .process
            .reported()
            .and_then(|p| p.pairing.as_ref())
            .and_then(|p| p.request.as_ref())
        else {
            return;
        };
        if confirm && !pairing::valid_code(&request.code) {
            return;
        }
        let (epoch, device_id) = (host.model.connection_epoch, request.device_id.clone());
        self.send(
            self.active,
            if confirm {
                HostCommand::ConfirmPairing { epoch, device_id }
            } else {
                HostCommand::RejectPairing { epoch, device_id }
            },
        );
    }
    pub fn ask_remove_pairing(&mut self, device_id: String) {
        let Some((host, saved)) = self
            .hosts
            .get(self.active)
            .zip(self.settings.hosts.get(self.active))
        else {
            return;
        };
        if available(&host.model, &saved.endpoint).is_err()
            || host.model.pairing_in_flight
            || !pairing::valid_id(&device_id)
            || !host
                .model
                .server_info
                .process
                .reported()
                .and_then(|p| p.pairing.as_ref())
                .is_some_and(|p| p.devices.iter().any(|d| d.id == device_id))
        {
            return;
        }
        let device = host
            .model
            .server_info
            .process
            .reported()
            .and_then(|p| p.pairing.as_ref())
            .and_then(|p| p.devices.iter().find(|d| d.id == device_id))
            .expect("checked device");
        let name = device
            .name
            .as_deref()
            .map(rex_rune::connection::tailscale::display)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Unnamed device".into());
        let short = &device_id[..16];
        let host_label = rex_rune::connection::tailscale::display(&saved.label);
        let description = format!(
            "Remove {name} ({short}…) from {host_label}? It will need to pair again to connect."
        );
        let target = RemoveTarget {
            host: host.id,
            epoch: host.model.connection_epoch,
            endpoint: saved.endpoint.clone(),
            device_id,
        };
        self.confirm(
            "Remove paired device?",
            REMOVE,
            serde_json::json!({}),
            &description,
        );
        self.panel.as_mut().unwrap().pairing_remove = Some(target);
    }
    pub(super) fn confirm_remove_pairing(&mut self, target: RemoveTarget) {
        let Some((host, saved)) = self
            .hosts
            .get(self.active)
            .zip(self.settings.hosts.get(self.active))
        else {
            return;
        };
        if host.id != target.host
            || host.model.connection_epoch != target.epoch
            || saved.endpoint != target.endpoint
            || available(&host.model, &saved.endpoint).is_err()
            || host.model.pairing_in_flight
            || !host
                .model
                .server_info
                .process
                .reported()
                .and_then(|p| p.pairing.as_ref())
                .is_some_and(|p| p.devices.iter().any(|d| d.id == target.device_id))
        {
            self.inform(
                "Device removal not sent: the host or device changed. Review the list again.",
            );
            return;
        }
        self.send(
            self.active,
            HostCommand::RemovePairedDevice {
                epoch: target.epoch,
                device_id: target.device_id,
            },
        );
    }
    pub(super) fn forget_pairing_link(&mut self, host_id: HostId, epoch: u64) {
        if let Some(index) = self
            .hosts
            .iter()
            .position(|h| h.id == host_id && h.model.connection_epoch == epoch)
        {
            if let Some(link) = &self.hosts[index].model.pairing_link {
                link.clear();
            }
            self.hosts[index].model.pairing_link = None;
            self.hosts[index].model.pairing_symbol = None;
            self.send(index, HostCommand::ForgetPairingLink { epoch });
        }
    }
    pub fn toggle_pairing_link(&mut self) {
        if let Some(panel) = &mut self.panel
            && let PanelKind::PairingSheet(sheet) = &mut panel.kind
        {
            sheet.show_link = !sheet.show_link;
        }
    }
}

fn request_card(
    s: &Workspace,
    pairing: &rexrs::api::server::Pairing,
    busy: bool,
    scope: &str,
) -> Option<El> {
    let request = pairing.request.as_ref()?;
    let target = PairTarget::active(s)?;
    let confirm_target = target.clone();
    let request_id = request.device_id.clone();
    let confirm_id = request_id.clone();
    let name = request
        .name
        .as_deref()
        .map(rex_rune::connection::tailscale::display)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Unnamed device".into());
    let valid = pairing::valid_code(&request.code);
    let confirm_key = format!("{scope}-pair-confirm");
    let reject_key = format!("{scope}-pair-reject");
    let code = if valid {
        format!("{} {}", &request.code[..3], &request.code[3..])
    } else {
        "Code unavailable".into()
    };
    Some(card([
        kit::fact_inline("Pairing request", name, None),
        kit::fact_inline("Verification code", code, None),
        footnote(
            "Compare this code with the code on the device in your hand. Confirm only if they match.",
        ),
        kit::row_frame(false)
            .justify_end()
            .gap(8.)
            .child(if busy {
                kit::unavailable(&confirm_key, "Confirm", "Waiting for Rex")
            } else if !valid {
                kit::unavailable(&confirm_key, "Confirm", "Verification code unavailable")
            } else {
                button(&confirm_key, "Confirm", Pill::Primary, move |s, _| {
                    if confirm_target.matches(s)
                        && s.hosts[s.active]
                            .model
                            .server_info
                            .process
                            .reported()
                            .and_then(|p| p.pairing.as_ref())
                            .and_then(|p| p.request.as_ref())
                            .is_some_and(|r| r.device_id == confirm_id)
                    {
                        s.answer_server_pairing(true);
                    }
                })
            })
            .child(if busy {
                kit::unavailable(&reject_key, "Reject", "Waiting for Rex")
            } else {
                button(&reject_key, "Reject", Pill::Danger, move |s, _| {
                    if target.matches(s)
                        && s.hosts[s.active]
                            .model
                            .server_info
                            .process
                            .reported()
                            .and_then(|p| p.pairing.as_ref())
                            .and_then(|p| p.request.as_ref())
                            .is_some_and(|r| r.device_id == request_id)
                    {
                        s.answer_server_pairing(false);
                    }
                })
            }),
    ]))
}

pub fn section(s: &Workspace, model: &HostModel, endpoint: &str) -> El {
    let target = PairTarget::active(s).expect("server page host");
    let manage = available(model, endpoint);
    let pairing = model
        .server_info
        .process
        .reported()
        .and_then(|p| p.pairing.as_ref());
    let busy = model.pairing_in_flight;
    let open = pairing
        .and_then(|p| p.open_until.as_deref())
        .and_then(|t| pairing::remaining(t, std::time::SystemTime::now()));
    let mut status_rows = vec![kit::fact_inline(
        "Pairing window",
        if let Some(left) = open {
            format!(
                "Open, {}:{:02} remaining",
                left.as_secs() / 60,
                left.as_secs() % 60
            )
        } else {
            "Closed".into()
        },
        None,
    )];
    if let Some(pairing) = pairing {
        let state = match pairing.state.as_str() {
            "off" => "Off",
            "on" => "On",
            _ => "Starting",
        };
        status_rows.push(kit::fact_inline("Pairing state", state, None));
        if pairing.error.is_some() {
            status_rows.push(footnote("Pairing needs attention on the Rex server."));
        }
    }
    let mut contents = Vec::new();
    if let Some(why) = manage.as_ref().err() {
        status_rows.push(kit::row_frame(false).justify_end().child(kit::unavailable(
            "pair-open",
            "Pair new device…",
            why,
        )));
        contents.push(footnote(*why));
    } else {
        let open_target = target.clone();
        let close_target = target.clone();
        status_rows.push(
            kit::row_frame(false)
                .justify_end()
                .gap(8.)
                .child(if busy {
                    kit::unavailable("pair-open", "Pair new device…", "Waiting for Rex")
                } else {
                    button(
                        "pair-open",
                        if open.is_some() {
                            "New link…"
                        } else {
                            "Pair new device…"
                        },
                        Pill::Neutral,
                        move |s, _| {
                            if open_target.matches(s) {
                                s.open_server_pairing();
                            }
                        },
                    )
                })
                .children(open.map(|_| {
                    if busy {
                        kit::unavailable("pair-close", "Close window", "Waiting for Rex")
                    } else {
                        button("pair-close", "Close window", Pill::Neutral, move |s, _| {
                            if close_target.matches(s) {
                                s.close_server_pairing();
                            }
                        })
                    }
                })),
        );
        if let Some(pairing) = pairing
            && let Some(card) = request_card(s, pairing, busy, "page")
        {
            contents.push(card);
        }
    }
    contents.insert(0, card(status_rows));
    if let Some(result) = &model.pairing_result {
        contents.push(footnote(result.clone()));
    }
    let mut devices = Vec::new();
    if let Some(pairing) = pairing {
        for (idx, device) in pairing.devices.iter().enumerate() {
            let name = device
                .name
                .as_deref()
                .map(rex_rune::connection::tailscale::display)
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Unnamed device".into());
            let short = if pairing::valid_id(&device.id) {
                format!("{}…", device.id.chars().take(16).collect::<String>())
            } else {
                "Unknown ID".into()
            };
            let state = if device.connected == Some(true) {
                "Connected"
            } else {
                "Not connected"
            };
            let paired = device
                .paired_at
                .as_deref()
                .and_then(|t| {
                    rex_rune::connection::activity::time::reported_elapsed(
                        t,
                        std::time::SystemTime::now(),
                    )
                })
                .map(|age| {
                    let secs = age.as_secs();
                    if secs < 60 {
                        " · Paired just now".into()
                    } else if secs < 3600 {
                        format!(" · Paired {}m ago", secs / 60)
                    } else if secs < 86400 {
                        format!(" · Paired {}h ago", secs / 3600)
                    } else {
                        format!(" · Paired {}d ago", secs / 86400)
                    }
                })
                .unwrap_or_default();
            let label = format!("{name} · {short} · {state}{paired}");
            let id = device.id.clone();
            let remove_target = target.clone();
            devices.push(kit::fact_inline(
                "Paired device",
                label,
                (manage.is_ok() && !busy && pairing::valid_id(&device.id)).then(|| {
                    button(
                        &format!("pair-remove:{idx}"),
                        "Remove…",
                        Pill::Danger,
                        move |s, _| {
                            if remove_target.matches(s) {
                                s.ask_remove_pairing(id.clone());
                            }
                        },
                    )
                }),
            ));
        }
    }
    if devices.is_empty() {
        devices.push(footnote("No paired devices reported."));
    }
    contents.push(card(devices));
    kit::section("Device pairing", contents)
}

pub fn dialog(s: &Workspace, sheet: &Sheet, viewport: [f32; 2], px: f32) -> El {
    let model = s
        .hosts
        .get(s.active)
        .filter(|h| {
            h.id == sheet.host && h.model.connection_epoch == sheet.epoch && h.model.connected
        })
        .map(|h| &h.model);
    let mut body = col()
        .w(520f32.min(viewport[0] * 0.9))
        .max_h(viewport[1] - 24.)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .padding(16.)
        .gap(8.)
        .child(dialogs::title("Pair new device"));
    if let Some(model) = model {
        let pairing = model
            .server_info
            .process
            .reported()
            .and_then(|p| p.pairing.as_ref());
        let left = pairing
            .and_then(|p| p.open_until.as_deref())
            .and_then(|t| pairing::remaining(t, std::time::SystemTime::now()));
        if model.pairing_in_flight {
            body = body.child(footnote("Waiting for Rex to update pairing…"));
        }
        if let Some(left) = left {
            body = body.child(footnote(format!(
                "Window closes in {}:{:02}",
                left.as_secs() / 60,
                left.as_secs() % 60
            )));
            if let Some(link) = &model.pairing_link {
                if let Some(symbol) = &model.pairing_symbol {
                    let modules = (symbol.size() + 8) as f32;
                    let budget = if viewport[1] < 600. { 220. } else { 280. };
                    let unit = (budget * px / modules).floor().max(1.) / px;
                    let mut code = el()
                        .key("pairing-code")
                        .size(modules * unit, modules * unit)
                        .pixel_snap(true)
                        .fill(rune::Color::WHITE)
                        .role("img")
                        .label("QR code of pairing link");
                    for y in 0..symbol.size() {
                        let mut x = 0;
                        while x < symbol.size() {
                            if !symbol.dark(x, y) {
                                x += 1;
                                continue;
                            }
                            let start = x;
                            while x < symbol.size() && symbol.dark(x, y) {
                                x += 1;
                            }
                            code = code.child(
                                el().absolute((start + 4) as f32 * unit, (y + 4) as f32 * unit)
                                    .size((x - start) as f32 * unit, unit)
                                    .fill(rune::Color::BLACK),
                            );
                        }
                    }
                    body = body.child(row().w_full().justify_center().child(code));
                } else {
                    body = body.child(footnote(
                        "QR code unavailable. Copy the pairing link instead.",
                    ));
                }
                let target = PairTarget::active(s).expect("pairing sheet host");
                if model.pairing_in_flight {
                    body = body.child(
                        row()
                            .gap(8.)
                            .child(kit::unavailable(
                                "pairing-copy",
                                "Copy pairing link",
                                "Waiting for Rex",
                            ))
                            .child(kit::unavailable(
                                "pairing-show",
                                "Show link",
                                "Waiting for Rex",
                            )),
                    );
                } else {
                    body = body.child(row().gap(8.).child(button("pairing-copy", "Copy pairing link", Pill::Neutral, move |s, tx| {
                    let link = s.hosts.get(s.active).filter(|h| target.matches(s) && h.model.connected)
                        .filter(|h| h.model.server_info.process.reported().and_then(|p| p.pairing.as_ref()).and_then(|p| p.open_until.as_deref())
                            .and_then(|t| pairing::remaining(t, std::time::SystemTime::now())).is_some())
                        .and_then(|h| h.model.pairing_link.as_ref());
                    if let Some(link) = link {
                        let text = link.with_bytes(|b| String::from_utf8(b.to_vec()).ok());
                        if let Some(text) = text { tx.copy(text); s.inform("Copied pairing link. It grants a pairing request until the window closes."); }
                    }
                })).child(button("pairing-show", if sheet.show_link { "Hide link" } else { "Show link" }, Pill::Neutral, |s, _| s.toggle_pairing_link())));
                }
                body = body.child(
                    kit::value(if sheet.show_link {
                        link.with_bytes(|b| String::from_utf8_lossy(b).into_owned())
                    } else {
                        "Pairing link hidden".into()
                    })
                    .w_full()
                    .wrap_anywhere()
                    .max_h(48.)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    }),
                );
            } else if !model.pairing_in_flight {
                body = body.child(footnote(
                    "Pairing is open on another client. Choose New link to show one here.",
                ));
            }
            if let Some(pairing) = pairing
                && let Some(card) = request_card(s, pairing, model.pairing_in_flight, "sheet")
            {
                body = body.child(card);
            }
            let target = PairTarget::active(s).expect("pairing sheet host");
            let new_target = target.clone();
            body = body.child(
                row()
                    .gap(8.)
                    .child(if model.pairing_in_flight {
                        kit::unavailable("pairing-new", "New link", "Waiting for Rex")
                    } else {
                        button("pairing-new", "New link", Pill::Neutral, move |s, _| {
                            if new_target.matches(s) {
                                s.renew_server_pairing();
                            }
                        })
                    })
                    .child(if model.pairing_in_flight {
                        kit::unavailable("pairing-close", "Close pairing window", "Waiting for Rex")
                    } else {
                        button(
                            "pairing-close",
                            "Close pairing window",
                            Pill::Neutral,
                            move |s, _| {
                                if target.matches(s) {
                                    s.close_server_pairing();
                                }
                            },
                        )
                    }),
            );
        } else if !model.pairing_in_flight {
            body = body.child(footnote(
                model
                    .pairing_result
                    .clone()
                    .unwrap_or_else(|| "Pairing window closed or expired.".into()),
            ));
        }
    } else {
        body = body.child(footnote("This host or connection changed."));
    }
    body = body.child(
        row().justify_end().child(
            pill("pairing-done", "Done", Pill::Primary, 32., |s, tx| {
                s.cancel_panel(tx)
            })
            .default_button(),
        ),
    );
    dialogs::modal_over_settings(s, viewport, body)
}
