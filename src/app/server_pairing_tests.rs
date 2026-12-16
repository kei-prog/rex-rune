use super::*;
use crate::app::panel::Panel;
use crate::app::server_pairing;

fn pairing_fixture() -> Workspace {
    let mut ws = fixture();
    ws.hosts[0].model.protocol.api_revision = Some(30);
    let Answer::Reported(process) = &mut ws.hosts[0].model.server_info.process else {
        panic!("process")
    };
    process.pairing = Some(rexrs::api::server::Pairing {
        state: "on".into(),
        open_until: Some("2099-01-01T00:00:00Z".into()),
        request: Some(rexrs::api::server::Request {
            device_id: format!("nodekey:{}", "a".repeat(64)),
            name: Some("Phone\u{1b}[31m".into()),
            code: "123456".into(),
            requested_at: "2026-12-15T00:00:00Z".into(),
        }),
        devices: vec![rexrs::api::server::Device {
            id: format!("nodekey:{}", "b".repeat(64)),
            name: Some("Tablet".into()),
            connected: Some(true),
            ..Default::default()
        }],
        ..Default::default()
    });
    ws
}

#[test]
fn owner_pairing_requires_revision_and_local_socket() {
    let mut ws = pairing_fixture();
    assert!(server_pairing::available(&ws.hosts[0].model, &ws.settings.hosts[0].endpoint).is_ok());
    ws.hosts[0].model.protocol.api_revision = Some(29);
    assert!(server_pairing::available(&ws.hosts[0].model, &ws.settings.hosts[0].endpoint).is_err());
    ws.hosts[0].model.protocol.api_revision = Some(30);
    assert!(server_pairing::available(&ws.hosts[0].model, "https://example.test").is_err());
    ws.hosts[0].model.connected = false;
    assert!(server_pairing::available(&ws.hosts[0].model, &ws.settings.hosts[0].endpoint).is_err());
}

#[test]
fn pairing_page_and_sheet_render_at_both_viewports_without_token_text() {
    let _families = rune::text::with_families("Inter", "Inter");
    for size in [(1024., 700.), (640., 480.)] {
        let mut rt = open(pairing_fixture(), size);
        assert!(has(&rt, "pair-open"));
        assert!(has(&rt, "page-pair-confirm"));
        assert!(has(&rt, "page-pair-reject"));
        assert!(has(&rt, "pair-remove:0"));
        assert!(page_text(&rt).contains("123 456"));
        assert!(!page_text(&rt).contains("\u{1b}"));
        rt.update(|s, _| {
            s.open_panel(
                PanelKind::PairingSheet(server_pairing::Sheet {
                    host: s.hosts[0].id,
                    epoch: s.hosts[0].model.connection_epoch,
                    show_link: false,
                }),
                "Pair new device",
                &[],
            );
        });
        assert!(matches!(
            rt.state.panel.as_ref().unwrap().kind,
            PanelKind::PairingSheet(_)
        ));
        settle(&mut rt);
        let texts = rt
            .elements()
            .iter()
            .filter_map(|e| e.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(texts.contains("Pair new device"));
        assert!(texts.contains("123 456"));
        assert!(!texts.contains("rex://pair?"));
        let [x, y, w, h] = rect(&rt, "settings-modal");
        assert!(x >= 0. && y >= 0. && x + w <= size.0 + 1. && y + h <= size.1 + 1.);
    }
}

#[test]
fn removing_a_device_rechecks_epoch_and_endpoint() {
    let mut ws = pairing_fixture();
    let sent = capture_host(&mut ws, 0);
    let id = format!("nodekey:{}", "b".repeat(64));
    ws.ask_remove_pairing(id.clone());
    let target = ws.panel.as_ref().unwrap().pairing_remove.clone().unwrap();
    ws.hosts[0].model.connection_epoch += 1;
    ws.confirm_remove_pairing(target);
    assert!(sent.try_recv().is_err());
    ws.ask_remove_pairing(id);
    let target = ws.panel.as_ref().unwrap().pairing_remove.clone().unwrap();
    ws.confirm_remove_pairing(target);
    assert!(matches!(
        sent.try_recv(),
        Ok(rex_rune::connection::HostCommand::RemovePairedDevice { .. })
    ));
}

#[test]
fn invalid_code_cannot_be_confirmed_but_can_be_rejected() {
    let mut ws = pairing_fixture();
    let Answer::Reported(process) = &mut ws.hosts[0].model.server_info.process else {
        panic!("process")
    };
    process
        .pairing
        .as_mut()
        .unwrap()
        .request
        .as_mut()
        .unwrap()
        .code = "12 456".into();
    let sent = capture_host(&mut ws, 0);
    ws.answer_server_pairing(true);
    assert!(sent.try_recv().is_err());
    ws.answer_server_pairing(false);
    assert!(matches!(
        sent.try_recv(),
        Ok(rex_rune::connection::HostCommand::RejectPairing { .. })
    ));
}

#[test]
fn new_link_hides_previous_reveal_and_disconnect_invalidates_sheet() {
    let mut ws = pairing_fixture();
    ws.panel = Some(Panel::new(
        PanelKind::PairingSheet(server_pairing::Sheet {
            host: ws.hosts[0].id,
            epoch: ws.hosts[0].model.connection_epoch,
            show_link: true,
        }),
        "Pair new device",
        &[],
    ));
    ws.renew_server_pairing();
    assert!(
        !matches!(&ws.panel.as_ref().unwrap().kind, PanelKind::PairingSheet(sheet) if sheet.show_link)
    );
    ws.hosts[0].model.connected = false;
    assert!(!ws.pairing_sheet_current());
}

#[test]
fn closing_sheet_stops_pairing_watch() {
    let mut ws = pairing_fixture();
    let sent = capture_host(&mut ws, 0);
    ws.panel = Some(Panel::new(
        PanelKind::PairingSheet(server_pairing::Sheet {
            host: ws.hosts[0].id,
            epoch: ws.hosts[0].model.connection_epoch,
            show_link: false,
        }),
        "Pair new device",
        &[],
    ));
    let now = std::time::Instant::now();
    ws.refresh_server_at(now);
    assert!(matches!(
        sent.try_recv(),
        Ok(rex_rune::connection::HostCommand::WatchPairing { enabled: true, .. })
    ));
    ws.panel = None;
    ws.refresh_server_at(now);
    assert!(matches!(
        sent.try_recv(),
        Ok(rex_rune::connection::HostCommand::WatchPairing { enabled: false, .. })
    ));
}

#[test]
fn closing_sheet_while_open_is_in_flight_never_starts_pairing_watch() {
    let mut ws = pairing_fixture();
    let Answer::Reported(process) = &mut ws.hosts[0].model.server_info.process else {
        panic!("process")
    };
    process.pairing.as_mut().unwrap().open_until = None;
    let sent = capture_host(&mut ws, 0);
    ws.open_server_pairing();
    assert!(matches!(
        sent.try_recv(),
        Ok(rex_rune::connection::HostCommand::OpenPairing { .. })
    ));
    assert!(sent.try_recv().is_err());
    ws.hosts[0].model.pairing_in_flight = true;
    ws.panel = None;
    let Answer::Reported(process) = &mut ws.hosts[0].model.server_info.process else {
        panic!("process")
    };
    process.pairing.as_mut().unwrap().open_until = Some("2099-01-01T00:00:00Z".into());
    ws.hosts[0].model.pairing_in_flight = false;
    ws.refresh_server_at(std::time::Instant::now());
    assert!(ws.pairing_watch.is_none());
    assert!(sent.try_recv().is_err());
}

#[test]
fn remove_confirmation_names_device_host_and_buttons() {
    let _families = rune::text::with_families("Inter", "Inter");
    let mut rt = open(pairing_fixture(), (640., 480.));
    let id = format!("nodekey:{}", "b".repeat(64));
    rt.update(|s, _| s.ask_remove_pairing(id.clone()));
    settle(&mut rt);
    let text = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Tablet"));
    assert!(text.contains("nodekey:bbbbbbbb"));
    assert!(text.contains("Cancel"));
    assert!(text.contains("Remove device"));
}

#[test]
fn busy_sheet_keeps_request_visible() {
    let _families = rune::text::with_families("Inter", "Inter");
    let mut rt = open(pairing_fixture(), (640., 480.));
    rt.update(|s, _| {
        s.hosts[0].model.pairing_in_flight = true;
        s.open_panel(
            PanelKind::PairingSheet(server_pairing::Sheet {
                host: s.hosts[0].id,
                epoch: s.hosts[0].model.connection_epoch,
                show_link: false,
            }),
            "Pair new device",
            &[],
        );
    });
    settle(&mut rt);
    let text = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Waiting for Rex to update pairing"));
    assert!(text.contains("123 456"));
    assert!(!text.contains("Opening pairing window"));
}
