//! The Settings shell and the building blocks its pages share (`settings_kit`).
use super::pane_verb_tests::Camera;
use super::*;
use crate::app::panel::SettingsSection;
use rex_rune::settings::{
    NoticePosition,
    interface::{AnimationStyle, CloseConfirm},
};

/// Settings open on `section`, in a window large enough for the whole dialog, at rest.
fn settings_at(section: SettingsSection, scale: f32, size: (f32, f32)) -> Runtime<Workspace> {
    let mut ws = workspace_hosts(2);
    ws.settings.ui_scale = scale;
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(section);
    let mut rt = runtime_at(ws, size);
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
}

/// Where the element keyed `key` is drawn, `[x, y, w, h]`.
fn rect(rt: &Runtime<Workspace>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn kind(rt: &Runtime<Workspace>) -> Option<&PanelKind> {
    rt.state.panel.as_ref().map(|p| &p.kind)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.
}

#[test]
fn settings_is_816_wide_and_shrinks_with_a_small_window() {
    let rt = settings_at(SettingsSection::Interface, 1., (1440., 1000.));
    let dialog = rect(&rt, "dialog");
    assert!(
        close(dialog[2], 816.) && close(dialog[3], 680.),
        "{dialog:?}"
    );

    // A small window, and a larger one at a zoom that leaves as little room: the dialog
    // takes what is under the toolbar, 12 pt clear of it and of the window's bottom edge.
    for (scale, size) in [(1., (640., 480.)), (1.3, (1280., 800.))] {
        let rt = settings_at(SettingsSection::Interface, scale, size);
        let (dialog, toolbar) = (rect(&rt, "dialog"), rect(&rt, "toolbar"));
        // Rects are in window pixels; the dialog is laid out in points of the zoom.
        let (width, height) = (size.0 / scale, size.1 / scale);
        assert!(
            close(dialog[2], (width * 0.92).min(816.) * scale)
                && close(dialog[3], (height - 24.) * scale - toolbar[3]),
            "{dialog:?} at {scale}"
        );
        assert!(
            close(dialog[1], toolbar[1] + toolbar[3] + 12. * scale),
            "{dialog:?} starts under {toolbar:?} at {scale}"
        );
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn interface_defaults_and_terminal_padding_fit_both_page_widths() {
    for size in [(640., 480.), (1280., 800.)] {
        let mut rt = settings_at(SettingsSection::Interface, 1., size);
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some("zoom-reset") && e.disabled && !e.focusable)
        );
        let density = rect(&rt, "pane-density");
        let label = elements
            .iter()
            .find(|e| e.text.as_deref() == Some("Pane density"))
            .unwrap();
        let words = &elements[label.parent.unwrap()];
        assert!(words.rect[2] >= 160., "{:?}", words.rect);
        assert_eq!(density[1] >= words.rect[1] + words.rect[3], size.0 == 640.);
        assert!((168. ..=224.).contains(&density[2]), "{density:?}");
        let labels: Vec<_> = elements
            .iter()
            .filter(|e| e.path.contains("pane-density") && e.role == "radio")
            .filter_map(|e| e.label.as_deref())
            .collect();
        assert_eq!(labels, ["Comfortable", "Compact"]);
        let active = rect(&rt, "tab-icons-preview-icon");
        let inactive = rect(&rt, "tab-icons-preview-inactive");
        assert!(close(active[1], inactive[1]) && active[0] + active[2] < inactive[0]);

        rt.update(|s, _| s.open_section(SettingsSection::Terminal));
        settle(&mut rt);
        let x = rect(&rt, "pane-padding-larger");
        let y = rect(&rt, "pane-padding-y-larger");
        if size.0 == 640. {
            assert!(close(x[0], y[0]) && x[1] + x[3] < y[1], "{x:?} {y:?}");
        } else {
            assert!(close(x[1], y[1]) && x[0] + x[2] < y[0], "{x:?} {y:?}");
        }
    }
}

#[test]
fn terminal_with_the_standard_linux_metrics_reaches_cursor_in_the_first_view() {
    let mut ws = workspace();
    ws.settings.font_size = 11.;
    ws.fonts.terminal = Some("IBM Plex Mono");
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Terminal);
    let mut rt = runtime_at(ws, (1280., 800.));
    settle(&mut rt);
    let view = rect(&rt, "settings-scroll:terminal");
    let headings: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "heading" && e.path.contains("settings-scroll:terminal"))
        .map(|e| (e.text, e.rect))
        .collect();
    let cursor = headings
        .iter()
        .find(|(label, _)| label.as_deref() == Some("Cursor"))
        .unwrap()
        .1;
    assert!(
        cursor[1] + cursor[3] <= view[1] + view[3] + 0.5,
        "{headings:?} in {view:?}"
    );
}

#[test]
fn hosts_header_and_first_hosts_permissions_are_above_the_fold() {
    let rt = settings_at(SettingsSection::Hosts, 1., (1280., 800.));
    let add = rect(&rt, "settings-add-host");
    let host = rect(&rt, "host-row:0");
    let control = rect(&rt, "remote-control:0");
    let prompts = rect(&rt, "host-prompts:0");
    let view = rect(
        &rt,
        &format!("settings-scroll:{}", SettingsSection::Hosts.key()),
    );
    assert!(add[1] >= view[1] && add[1] + add[3] < host[1]);
    assert!(host[1] < control[1] && control[1] < prompts[1]);
    assert!(prompts[1] + prompts[3] <= view[1] + view[3]);
    assert!(!rt.state.settings.hosts[0].remote_control);
    assert!(rt.state.settings.hosts[0].prompts);
}

/// Every element of `role` under the element at `index`.
fn inside(elements: &[rune::ElementInfo], index: usize, role: &str) -> usize {
    let mut within = vec![index];
    let mut count = 0;
    for (i, e) in elements.iter().enumerate().skip(index + 1) {
        if e.parent.is_some_and(|p| within.contains(&p)) {
            within.push(i);
            count += usize::from(e.role == role);
        }
    }
    count
}

#[test]
fn every_page_is_cards_with_a_rule_between_each_pair_of_rows_and_one_trailing_edge() {
    for section in SettingsSection::ALL {
        for scale in [1., 1.3] {
            let mut rt = settings_at(section, scale, (1440., 1000.));
            if section == SettingsSection::Integrations {
                rt.update(|s, _| {
                    s.apply_agent_status(Ok(SKILL_STATUS.into()));
                });
                settle(&mut rt);
            }
            let elements = rt.elements();
            let name = section.key();
            let scroll = rect(&rt, &format!("settings-scroll:{name}"));
            let headings = elements.iter().filter(|e| e.role == "heading").count();
            let rules = elements.iter().filter(|e| e.role == "separator").count();
            assert!(headings + rules > 0, "{name} is built from sections");
            // A rule is always between two rows of one card: never first or last in it, and
            // inset from the card's edges by the same amount on both sides.
            for (i, rule) in elements.iter().enumerate() {
                if rule.role != "separator" {
                    continue;
                }
                let line = rule.parent.expect("a rule's row");
                let card = elements[line].parent.expect("a rule's card");
                let siblings: Vec<usize> = (0..elements.len())
                    .filter(|&j| elements[j].parent == Some(card))
                    .collect();
                let at = siblings.iter().position(|&j| j == line).unwrap();
                assert!(
                    at > 0 && at + 1 < siblings.len(),
                    "{name}: rule {i} at an end"
                );
                assert_ne!(elements[siblings[at - 1]].role, "separator", "{name}");
                assert_eq!(inside(&elements, siblings[at - 1], "separator"), 0);
                assert_eq!(siblings.len() % 2, 1, "{name}: rows and rules alternate");
                let (card, rule) = (elements[card].rect, rule.rect);
                let (left, right) = (rule[0] - card[0], card[0] + card[2] - rule[0] - rule[2]);
                assert!(
                    close(left, right) && left > 4.,
                    "{name}: {left} and {right}"
                );
            }
            // Controls end on one x: in each row, the last switch, stepper, popup button,
            // segmented control or button, and the actions under the agents' card. Remote
            // Hosts' action under its cards starts at their edge, and the copy buttons of
            // About's header are centred with it.
            let edge = |e: &rune::ElementInfo| e.rect[0] + e.rect[2];
            let mut controls: Vec<&rune::ElementInfo> = elements
                .iter()
                .filter(|e| {
                    !e.exiting
                        && e.path.contains("settings-scroll:")
                        && matches!(e.role, "switch" | "combobox" | "radiogroup" | "button")
                        && e.rect[2] < 300.
                        && !e.key.as_deref().is_some_and(|k| {
                            matches!(k, "settings-add-host" | "about-copy" | "about-copy-debug")
                        })
                })
                .collect();
            controls.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
            let mut trailing: Vec<f32> = Vec::new();
            let mut row_bottom = f32::MIN;
            for control in controls {
                let middle = control.rect[1] + control.rect[3] / 2.;
                match trailing.last_mut() {
                    Some(last) if middle < row_bottom => *last = last.max(edge(control)),
                    _ => trailing.push(edge(control)),
                }
                row_bottom = row_bottom.max(control.rect[1] + control.rect[3]);
            }
            for x in &trailing {
                assert!(
                    close(*x, trailing[0]),
                    "{name} at {scale}: controls end at {trailing:?}"
                );
            }
            // Nothing a row holds is cut by the page's sides.
            for e in elements.iter().filter(|e| {
                !e.exiting
                    && e.path.contains("settings-scroll:")
                    && matches!(
                        e.role,
                        "switch" | "combobox" | "radiogroup" | "button" | "text"
                    )
            }) {
                assert!(
                    e.rect[0] >= scroll[0] - 0.5 && edge(e) <= scroll[0] + scroll[2] + 0.5,
                    "{name} at {scale}: {:?} {:?} leaves the page {scroll:?}",
                    e.key.as_deref().or(e.text.as_deref()),
                    e.rect
                );
            }
            std::fs::remove_file(&rt.state.settings_path).ok();
        }
    }
}

#[test]
fn a_picker_opens_over_settings_against_its_control_and_gives_focus_back() {
    for scale in [1., 1.3] {
        let mut rt = settings_at(SettingsSection::Terminal, scale, (1440., 1000.));
        let scroll_before = rect(&rt, "settings-scroll:terminal");
        click(&mut rt, "terminal-theme");
        settle(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Themes)));
        // Settings stays where it was under the list, and takes no input.
        assert_eq!(rect(&rt, "settings-scroll:terminal"), scroll_before);
        let dialog = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("dialog"))
            .unwrap();
        assert!(dialog.inert, "the page under the list is inert");
        let (control, list) = (rect(&rt, "terminal-theme"), rect(&rt, "menu-surface"));
        let gap = 4. * scale;
        assert!(
            close(list[0] + list[2], control[0] + control[2]),
            "at {scale}: trailing edges {list:?} {control:?}"
        );
        let below = close(list[1], control[1] + control[3] + gap);
        let above = close(list[1] + list[3], control[1] - gap);
        assert!(
            below || above,
            "at {scale}: the list {list:?} abuts its control {control:?}"
        );
        assert!(
            list[1] >= 0. && list[1] + list[3] <= 1000.,
            "at {scale}: the list is on screen"
        );
        // Its search field has the keyboard.
        press(&mut rt, Key::Text("z".into()));
        assert_eq!(rt.state.panel.as_ref().unwrap().inputs[0].text, "z");
        press(&mut rt, Key::Escape);
        settle(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
        assert!(
            focused(&rt).is_some_and(|path| path.ends_with("terminal-theme")),
            "focus returns to the control, not {:?}",
            focused(&rt)
        );
        // Return opens it again from the keyboard; a press outside goes back to Settings.
        press(&mut rt, Key::Enter);
        settle(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Themes)));
        let dialog = rect(&rt, "dialog");
        rt.pointer_down(dialog[0] + 40., dialog[1] + dialog[3] - 40.);
        rt.pointer_up(dialog[0] + 40., dialog[1] + dialog[3] - 40.);
        settle(&mut rt);
        assert!(
            matches!(kind(&rt), Some(PanelKind::Settings)),
            "a press outside the list returns to Settings instead of closing it"
        );
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}

#[test]
fn a_select_row_lists_its_values_and_applies_the_chosen_one() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (1440., 1000.));
    rt.pointer_move(900., 500.);
    rt.wheel(900., 500., -4000.);
    settle(&mut rt);
    click(&mut rt, "notice-position");
    settle(&mut rt);
    let Some(PanelKind::Choice(choice)) = kind(&rt) else {
        panic!("a choice list, not {:?}", kind(&rt));
    };
    assert_eq!(choice.options, ["Top right", "Bottom right"]);
    let rows: Vec<_> = rt
        .state
        .entries()
        .into_iter()
        .map(|e| (e.label, e.current))
        .collect();
    assert_eq!(
        rows,
        [
            ("Top right".to_owned(), true),
            ("Bottom right".to_owned(), false)
        ]
    );
    let (control, list) = (rect(&rt, "notice-position"), rect(&rt, "menu-surface"));
    assert!(close(list[2], 220.), "{list:?}");
    assert!(close(list[0] + list[2], control[0] + control[2]));
    assert!(
        close(list[1], control[1] + control[3] + 4.) || close(list[1] + list[3], control[1] - 4.),
        "list {list:?}, control {control:?}"
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Position") && e.path.contains("menu-surface")),
        "the row names the list; it has no title of its own"
    );

    // The keyboard walks the list although the control it came from was focused.
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
    assert_eq!(
        rt.state.settings.notice_position,
        NoticePosition::BottomRight
    );
    assert_eq!(
        Settings::load(&rt.state.settings_path)
            .unwrap()
            .notice_position,
        NoticePosition::BottomRight
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("notice-position")
                && e.label.as_deref() == Some("Bottom right")),
        "the control shows the new value"
    );
    assert!(focused(&rt).is_some_and(|path| path.ends_with("notice-position")));

    // Escape leaves the value alone.
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(matches!(kind(&rt), Some(PanelKind::Choice(_))));
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
    assert_eq!(
        rt.state.settings.notice_position,
        NoticePosition::BottomRight
    );

    // A pointer choice.
    click(&mut rt, "notice-position");
    settle(&mut rt);
    let top = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "menuitem" && e.label.as_deref() == Some("Top right"))
        .expect("a Top right row")
        .rect;
    rt.pointer_down(top[0] + top[2] / 2., top[1] + top[3] / 2.);
    rt.pointer_up(top[0] + top[2] / 2., top[1] + top[3] / 2.);
    settle(&mut rt);
    assert_eq!(rt.state.settings.notice_position, NoticePosition::TopRight);
    assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
    std::fs::remove_file(&rt.state.settings_path).ok();
}

fn scroll_to_close_setting(rt: &mut Runtime<Workspace>) {
    rt.update(|_, tx| tx.scroll_center("close-confirm"));
    settle(rt);
}

#[test]
fn rounded_window_corners_are_searchable_and_save_locally() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (640., 480.));
    let key = "rounded-window-corners";
    assert!(!rt.state.settings.interface.rounded_window_corners);
    if !crate::app::platform::chrome::ROUND_WINDOW {
        assert!(!has(&rt, key));
        return;
    }
    let requests = capture_host(&mut rt.state, 0);
    rt.update(|s, _| {
        s.settings_nav.search.text = "window corners".into();
        s.settings_search_changed();
    });
    let hit = rt
        .state
        .settings_nav
        .hits()
        .iter()
        .position(|h| h.label == "Rounded window corners")
        .unwrap();
    rt.update(|s, tx| s.open_settings_hit(hit, tx));
    settle(&mut rt);
    let saved = |rt: &Runtime<Workspace>| {
        relaunch(&rt.state)
            .settings
            .interface
            .rounded_window_corners
    };
    click(&mut rt, key);
    settle(&mut rt);
    assert!(saved(&rt));
    rt.update(|_, tx| tx.focus(key, true));
    settle(&mut rt);
    press(&mut rt, Key::Text(" ".into()));
    assert!(!saved(&rt));
    let disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert!(disk["interface"].get("rounded_window_corners").is_none());
    assert!(requests.is_empty());
}

#[test]
fn closing_preference_is_searchable_and_saves_each_choice_locally() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (640., 480.));
    let requests = capture_host(&mut rt.state, 0);
    rt.update(|s, _| {
        s.settings_nav.search.text = "Ask before closing".into();
        s.settings_search_changed();
    });
    let hit = &rt.state.settings_nav.hits()[0];
    assert_eq!(hit.label, "Ask before closing");
    assert_eq!(hit.page, SettingsSection::Interface);
    rt.update(|s, _| {
        s.settings_nav.search.text.clear();
        s.settings_search_changed();
    });
    scroll_to_close_setting(&mut rt);
    for (index, saved) in [
        (2, CloseConfirm::Never),
        (1, CloseConfirm::IfProgram),
        (0, CloseConfirm::Always),
    ] {
        click(&mut rt, "close-confirm");
        settle(&mut rt);
        click(&mut rt, &format!("entry:{index}"));
        settle(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
        assert_eq!(rt.state.settings.interface.close_confirm, saved);
        assert_eq!(
            Settings::load(&rt.state.settings_path)
                .unwrap()
                .interface
                .close_confirm,
            saved
        );
    }
    assert!(requests.is_empty() && rt.state.claimed.is_empty());
}

#[test]
fn the_undo_close_time_limit_is_searchable_and_saved_only_when_not_a_minute() {
    use rex_rune::settings::interface::UndoClose;
    let mut rt = settings_at(SettingsSection::Interface, 1., (640., 480.));
    let requests = capture_host(&mut rt.state, 0);
    assert_eq!(rt.state.settings.interface.undo_close, UndoClose::Minute);
    rt.update(|s, _| {
        s.settings_nav.search.text = "undo close".into();
        s.settings_search_changed();
    });
    let hit = rt
        .state
        .settings_nav
        .hits()
        .iter()
        .position(|h| h.label == "Undo Close time limit" && h.page == SettingsSection::Interface)
        .expect("found by name");
    rt.update(|s, tx| s.open_settings_hit(hit, tx));
    settle(&mut rt);
    let texts = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    for (index, limit, written) in [
        (0, UndoClose::Off, Some("off")),
        (1, UndoClose::Seconds30, Some("30s")),
        (3, UndoClose::Minutes2, Some("2m")),
        (4, UndoClose::Minutes5, Some("5m")),
        (2, UndoClose::Minute, None),
    ] {
        click(&mut rt, "undo-close");
        settle(&mut rt);
        click(&mut rt, &format!("entry:{index}"));
        settle(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
        assert_eq!(rt.state.settings.interface.undo_close, limit);
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
        assert_eq!(
            disk["interface"].get("undo_close").and_then(|v| v.as_str()),
            written
        );
        assert_eq!(relaunch(&rt.state).settings.interface.undo_close, limit);
        let helper = if limit == UndoClose::Off {
            "Closed programs end right away."
        } else {
            "Closed programs keep running until the time is up."
        };
        assert!(texts(&rt).iter().any(|t| t == helper), "{limit:?}");
    }
    // The limit's footnote names what each server does, and says a close that skipped its
    // question keeps its hold.
    let footnote = |rt: &Runtime<Workspace>| {
        texts(rt)
            .into_iter()
            .find(|t| t.starts_with("Undo close in Commands reopens"))
            .unwrap()
    };
    let skipped = "held for 10 minutes, whatever this limit";
    assert!(footnote(&rt).contains(skipped));
    assert!(footnote(&rt).contains("Rex Server API 33 or later (Rex 1.0.2-preview.1 or newer)"));
    assert!(footnote(&rt).contains(
        "Rex servers on API 20 to 32 hold a close for 1 minute unless this is Off, and earlier \
         servers cannot undo a close."
    ));
    // With If a program is running chosen, its own footnote says the ten minutes, once.
    rt.update(|s, _| s.settings.interface.close_confirm = CloseConfirm::IfProgram);
    settle(&mut rt);
    assert!(!footnote(&rt).contains(skipped));
    assert_eq!(
        texts(&rt)
            .iter()
            .filter(|t| t.contains("10 minutes"))
            .count(),
        1
    );
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t.contains("whatever the Undo Close time limit"))
    );
    // A value from a newer version reads as the minute every server gave before.
    let newer: Settings = serde_json::from_str(r#"{"interface": {"undo_close": "1h"}}"#).unwrap();
    assert_eq!(newer.interface.undo_close, UndoClose::Minute);
    assert!(requests.is_empty() && rt.state.claimed.is_empty());
}

#[test]
#[ignore = "run individually with REX_TEST_SNAP_DIR"]
fn close_confirmation_settings_draw() {
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    let mut ws = workspace();
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Interface);
    let size = if std::env::var_os("REX_CLOSE_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let suffix = if size.0 == 640. {
        "minimum"
    } else {
        "standard"
    };
    let mut rt = Runtime::with_text(
        ws,
        view,
        size,
        Env::new(true, 1.),
        rune::text::TextSystem::new(fonts.files, fonts.families),
    );
    settle(&mut rt);
    scroll_to_close_setting(&mut rt);
    camera.snap(&mut rt, &format!("close-confirm-row-{suffix}"));
    click(&mut rt, "close-confirm");
    settle(&mut rt);
    let (control, list) = (rect(&rt, "close-confirm"), rect(&rt, "menu-surface"));
    assert!(list[2] > 220., "the helper widens the value list: {list:?}");
    assert!(close(list[0] + list[2], control[0] + control[2]));
    assert!(
        close(list[1], control[1] + control[3] + 4.) || close(list[1] + list[3], control[1] - 4.),
        "list {list:?}, control {control:?}"
    );
    let options: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("menu-surface"))
        .filter_map(|e| e.text.map(|text| (text, e.text_cut)))
        .collect();
    for label in [
        "Always",
        "If a program is running",
        "Best effort. Undo close can bring it back.",
        "Never",
        "Closes without undo are permanent.",
    ] {
        assert!(
            options.iter().any(|(t, cut)| t == label && !cut),
            "{options:?}"
        );
    }
    camera.snap(&mut rt, &format!("close-confirm-popup-{suffix}"));
    for (entry, words, name) in [
        (2, "Closes without undo are permanent.", "never"),
        (
            1,
            "Unless every pane that closes is an idle shell.",
            "if-program",
        ),
    ] {
        if !rt
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("menu-surface"))
        {
            click(&mut rt, "close-confirm");
            settle(&mut rt);
        }
        click(&mut rt, &format!("entry:{entry}"));
        settle(&mut rt);
        scroll_to_close_setting(&mut rt);
        assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(words) && !e.text_cut),
            "{name}"
        );
        camera.snap(&mut rt, &format!("close-confirm-row-{name}-{suffix}"));
    }
    // The best-effort footnote shows only with its choice, whole and wrapped.
    let footnote = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.starts_with("If a program is running is a best-effort"))
        })
        .expect("the footnote");
    assert!(!footnote.text_cut);
}

#[test]
fn the_best_effort_footnote_follows_its_choice() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (1024., 700.));
    let footnote = |rt: &Runtime<Workspace>| {
        rt.elements().iter().any(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.contains("Undo close in Commands brings such a close back"))
        })
    };
    scroll_to_close_setting(&mut rt);
    assert!(!footnote(&rt));
    rt.update(|s, _| s.settings.interface.close_confirm = CloseConfirm::IfProgram);
    settle(&mut rt);
    assert!(footnote(&rt));
    rt.update(|s, _| s.settings.interface.close_confirm = CloseConfirm::Never);
    settle(&mut rt);
    assert!(!footnote(&rt));
}

#[test]
fn a_choice_without_settings_behind_it_closes_and_ignores_a_stale_index() {
    fn apply(s: &mut Workspace, index: usize, _: &mut rune::Tx) {
        s.settings.pane_padding = index as f32;
    }
    let mut ws = workspace();
    let choice = || crate::app::panel::Choice {
        options: vec!["a".into(), "b".into()],
        current: Some(1),
        notes: &[],
        apply,
    };
    ws.open_choice("nowhere", "Letters", choice());
    assert_eq!(
        ws.panel.as_ref().unwrap().selected,
        1,
        "starts on the current"
    );
    ws.perform(Intent::Choose(7), &mut rune::Tx::default());
    assert!(ws.panel.is_none());
    assert_eq!(
        ws.settings.pane_padding, 8.,
        "an index out of range is dropped"
    );
    ws.open_choice("nowhere", "Letters", choice());
    ws.perform(Intent::Choose(0), &mut rune::Tx::default());
    assert!(ws.panel.is_none());
    assert_eq!(ws.settings.pane_padding, 0.);
    // Choosing with no list open does nothing.
    ws.perform(Intent::Choose(1), &mut rune::Tx::default());
    assert_eq!(ws.settings.pane_padding, 0.);
    std::fs::remove_file(&ws.settings_path).ok();
}

#[test]
fn animation_style_is_searchable_keyboard_accessible_and_persistent() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (640., 480.));
    rt.update(|s, _| {
        s.settings_nav.search.text = "natural".into();
        s.settings_search_changed();
    });
    let hit = rt
        .state
        .settings_nav
        .hits()
        .iter()
        .position(|h| h.label == "Animation style")
        .unwrap();
    rt.update(|s, tx| s.open_settings_hit(hit, tx));
    rt.update(|_, tx| tx.scroll_center("animation-style"));
    settle(&mut rt);
    let [x, y, w, h] = rect(&rt, "animation-style");
    assert!(x > 0. && x + w <= 640. && y > 0. && y + h <= 480.);
    let saved = |rt: &Runtime<Workspace>| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap()
    };
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_up(x + w / 2., y + h / 2.);
    settle(&mut rt);
    assert_eq!(saved(&rt)["interface"]["animation"], "natural");
    assert_eq!(
        relaunch(&rt.state).settings.interface.animation,
        AnimationStyle::Natural
    );
    assert!(!rt.reduced_motion());
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Text(" ".into()));
    settle(&mut rt);
    assert_eq!(saved(&rt)["interface"]["animation"], "off");
    assert_eq!(
        relaunch(&rt.state).settings.interface.animation,
        AnimationStyle::Off
    );
    assert!(rt.reduced_motion());
    assert!(!rt.state.cursor_blink.reduced_motion.get());
    rt.pointer_down(x + w / 6., y + h / 2.);
    rt.pointer_up(x + w / 6., y + h / 2.);
    settle(&mut rt);
    assert!(saved(&rt)["interface"].get("animation").is_none());
    assert_eq!(
        relaunch(&rt.state).settings.interface.animation,
        AnimationStyle::Snappy
    );
    assert!(!rt.reduced_motion());
    assert!(matches!(kind(&rt), Some(PanelKind::Settings)));
}

#[test]
fn animation_tab_selection_moves_only_the_highlight_on_host_update() {
    let travel = |sidebar, pinned, style, reduced| {
        let (mut ws, _host) = tabbed_workspace("single");
        ws.settings.interface.animation = style;
        ws.settings.vertical_tabs = sidebar;
        ws.sidebar.set_open(sidebar);
        if pinned {
            ws.settings.experimental.multi_server_workspaces = true;
            ws.settings.pinned_tabs.push(rex_rune::settings::PinnedTab {
                endpoint: ws.settings.hosts[0].endpoint.clone(),
                session: "s".into(),
                window: "single".into(),
                label: "server".into(),
            });
        }
        let (mut rt, handle) = server_runtime(ws, "block:b");
        rt.set_system_reduced_motion(reduced);
        settle(&mut rt);
        let (key, axis) = if sidebar {
            ("sidebar-current", 1)
        } else {
            ("tab-pill", 0)
        };
        let start = rect(&rt, key)[axis];
        let shared = rt.state.hosts[0].connection.model.clone();
        shared
            .lock()
            .unwrap()
            .views
            .get_mut("s")
            .unwrap()
            .active_window_id = Some("split".into());
        handle.update(|s, tx| s.sync_host(s.hosts[0].id, tx));
        rt.frame(1. / 60.);
        assert!(!has(&rt, "pane:block:a"));
        let grid = rect(&rt, "grid:block:b");
        for _ in 0..5 {
            rt.frame(1. / 60.);
        }
        let mid = rect(&rt, key)[axis];
        settle(&mut rt);
        assert_eq!(rect(&rt, "grid:block:b"), grid);
        let end = rect(&rt, key)[axis];
        assert!(end > start);
        (mid - start) / (end - start)
    };
    for (sidebar, pinned) in [(true, false), (false, false), (false, true)] {
        let natural = travel(sidebar, pinned, AnimationStyle::Natural, false);
        let snappy = travel(sidebar, pinned, AnimationStyle::Snappy, false);
        assert!(
            0. < natural && natural < snappy && snappy < 1.,
            "{sidebar} {pinned} {natural} {snappy}"
        );
        assert_eq!(travel(sidebar, pinned, AnimationStyle::Off, false), 1.);
        assert_eq!(travel(sidebar, pinned, AnimationStyle::Natural, true), 1.);
    }
}

#[test]
fn animation_zoom_moves_the_whole_pane_and_reverses_without_resizing_the_grid() {
    let zoom_distance = |style, reduced| {
        let (mut ws, host) = tabbed_workspace("split");
        ws.settings.interface.animation = style;
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
            Some("block:c".into());
        let key = ws.term_key("block:c");
        let (mut rt, handle) = server_runtime(ws, "block:c");
        let shared = rt.state.hosts[0].connection.model.clone();
        rt.set_system_reduced_motion(reduced);
        settle(&mut rt);
        assert_eq!(rt.state.cursor_blink.reduced_motion.get(), reduced);
        let instant = reduced || style == AnimationStyle::Off;
        assert_eq!(rt.reduced_motion(), instant);
        let original = rect(&rt, "pane:block:c");
        let inset = rect(&rt, "grid:block:c")[0] - original[0];
        let right = original[0] + original[2];
        let actions = rect(&rt, "pane-actions:block:c");
        let mut distance = 0.;
        for zoom in [true, false] {
            shared.lock().unwrap().views.get_mut("s").unwrap().windows[1].zoomed_block_id =
                zoom.then(|| "block:c".into());
            handle.update(|s, tx| s.sync_host(s.hosts[0].id, tx));
            rt.frame(1. / 60.);
            // Deliver the layout callback for this server update.
            rt.frame(1. / 60.);
            let target = rt.state.terminals[&key].rect;
            let mut last = rect(&rt, "pane:block:c")[0];
            // Reverse mid-flight. Only the presentation moves, even on the way back.
            for _ in 0..if zoom { 5 } else { 60 } {
                let pane = rect(&rt, "pane:block:c");
                let header = rect(&rt, "pane-header:block:c");
                let grid = rect(&rt, "grid:block:c");
                assert!(close(pane[0], header[0]) && close(pane[2], header[2]));
                assert!(close(pane[0] + pane[2], right));
                assert!(close(rect(&rt, "pane-actions:block:c")[0], actions[0]));
                assert!(close(grid[0], pane[0] + inset));
                assert_eq!(rt.state.terminals[&key].rect, target);
                assert!(close(grid[2], target[2]), "{grid:?} {target:?}");
                if instant {
                    assert!(close(grid[0], target[0]));
                }
                assert!(if zoom {
                    pane[0] <= last
                } else {
                    pane[0] >= last
                });
                last = pane[0];
                rt.frame(1. / 60.);
            }
            if zoom {
                distance = original[0] - last;
                assert!(target[2] > original[2]);
                click(&mut rt, "pane-zoomed:block:c");
                let sent = requests(&host);
                let mut zooms = sent.iter().filter(|r| r.0 == "session.zoom_block");
                assert_eq!(zooms.next().unwrap().2["block_id"], "block:c");
                assert!(zooms.next().is_none());
                assert_eq!(focused(&rt), None);
            } else {
                assert_eq!(rect(&rt, "pane:block:c"), original);
            }
        }
        distance
    };
    let snappy = zoom_distance(AnimationStyle::Snappy, false);
    let natural = zoom_distance(AnimationStyle::Natural, false);
    let off = zoom_distance(AnimationStyle::Off, false);
    assert!(0. < natural && natural < snappy && snappy < off);
    assert_eq!(off, zoom_distance(AnimationStyle::Natural, true));
}

#[test]
fn animation_restoring_either_side_keeps_the_moving_edge_visible() {
    let restore = |block: &str| {
        let (mut ws, _host) = tabbed_workspace("split");
        ws.settings.interface.animation = AnimationStyle::Natural;
        let window = &mut ws.hosts[0].model.views.get_mut("s").unwrap().windows[1];
        window.focused_block_id = Some(block.into());
        window.zoomed_block_id = Some(block.into());
        let (mut rt, handle) = server_runtime(ws, block);
        let shared = rt.state.hosts[0].connection.model.clone();
        settle(&mut rt);
        shared.lock().unwrap().views.get_mut("s").unwrap().windows[1].zoomed_block_id = None;
        handle.update(|s, tx| s.sync_host(s.hosts[0].id, tx));
        let key = format!("pane:{block}");
        let mut widths = Vec::new();
        for _ in 0..12 {
            rt.frame(1. / 60.);
            let [x, y, w, h] = rect(&rt, &key);
            widths.push(w);
            // Probe just inside the moving edge, away from the split handle.
            let px = if block == "block:b" {
                x + w - 10.
            } else {
                x + 10.
            };
            let py = y + h / 2.;
            let drawn = rt.element_at_in(&key, px, py).unwrap();
            assert_eq!(rt.element_at_in("panes", px, py).unwrap(), drawn);
        }
        widths
    };
    let left = restore("block:b");
    let right = restore("block:c");
    assert!(left[0] > left[11]);
    assert!(left.iter().zip(right).all(|(a, b)| close(*a, b)));
}

#[test]
fn animation_sidebar_moves_the_rail_both_panes_and_divider_together() {
    let (mut ws, _host) = tabbed_workspace("split");
    ws.settings.interface.animation = AnimationStyle::Natural;
    let (mut rt, _) = server_runtime(ws, "block:c");
    settle(&mut rt);
    let original = rect(&rt, "pane:block:c");
    let left = rect(&rt, "pane:block:b")[0];
    let inset = rect(&rt, "grid:block:c")[0] - original[0];
    let mut last = original[0];
    for open in [true, false] {
        rt.update(|s, tx| {
            s.toggle_sidebar();
            tx.animated();
        });
        for i in 0..60 {
            rt.frame(1. / 60.);
            let a = rect(&rt, "pane:block:b");
            let b = rect(&rt, "pane:block:c");
            let divider = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("divider:")))
                .unwrap()
                .rect;
            assert!(close(
                divider[0] + divider[2] / 2.,
                (a[0] + a[2] + b[0]) / 2.
            ));
            assert!(close(b[0] + inset, rect(&rt, "grid:block:c")[0]));
            assert!(close(a[2], b[2]));
            if open {
                let rail = rect(&rt, "sidebar");
                let edge = rect(&rt, "sidebar-edge");
                assert!(close(edge[0] + edge[2] / 2., rail[0] + rail[2]));
                assert!(close(a[0], left + rail[0] + rail[2]));
                if i == 4 {
                    assert!(rail[0] < 0. && rail[0] > -rail[2]);
                }
            }
            assert!(if open { b[0] >= last } else { b[0] <= last });
            last = b[0];
        }
    }
    assert_eq!(rect(&rt, "pane:block:c"), original);
}

#[test]
fn animation_swap_and_reattachment_place_the_grid_immediately() {
    let (ws, _host) = tabbed_workspace("split");
    let (mut rt, handle) = server_runtime(ws, "block:b");
    let shared = rt.state.hosts[0].connection.model.clone();
    settle(&mut rt);
    for reconnect in [false, true] {
        let start = rect(&rt, "grid:block:b");
        {
            let mut model = shared.lock().unwrap();
            if reconnect {
                model.connection_epoch += 1;
            }
            let window = &mut model.views.get_mut("s").unwrap().windows[1];
            let split = window.layers[0]
                .layout
                .as_mut()
                .unwrap()
                .split
                .as_mut()
                .unwrap();
            std::mem::swap(&mut split.before, &mut split.after);
        }
        handle.update(|s, tx| s.sync_host(s.hosts[0].id, tx));
        rt.frame(1. / 60.);
        let grid = rect(&rt, "grid:block:b");
        assert!((start[0] - grid[0]).abs() > 100.);
        let card = rect(&rt, "pane:block:b");
        settle(&mut rt);
        assert_eq!(grid, rect(&rt, "grid:block:b"));
        assert_eq!(card, rect(&rt, "pane:block:b"));
    }
}

#[test]
fn by_state_is_searchable_and_opens_the_rail_even_at_minimum_width() {
    for size in [(640., 480.), (1024., 700.)] {
        let mut rt = settings_at(SettingsSection::Interface, 1., size);
        rt.update(|s, _| {
            s.settings_nav.search.text = "by state".into();
            s.settings_search_changed();
        });
        let hit = rt
            .state
            .settings_nav
            .hits()
            .iter()
            .position(|h| h.label == "Tab position")
            .unwrap();
        rt.update(|s, tx| s.open_settings_hit(hit, tx));
        rt.update(|_, tx| tx.scroll_center("tab-position"));
        settle(&mut rt);
        let [x, y, w, h] = rect(&rt, "tab-position");
        assert!(x > 0. && x + w <= size.0 && y > 0. && y + h <= size.1);
        let density = rect(&rt, "pane-density");
        assert!(close(x + w, density[0] + density[2]));
        let segment = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "radio" && e.label.as_deref() == Some("By state"))
            .unwrap()
            .rect;
        assert!(close(segment[0] + segment[2], x + w) && segment[2] >= 110.);
        rt.pointer_down(segment[0] + 10., y + 12.);
        rt.pointer_up(segment[0] + 10., y + 12.);
        settle(&mut rt);
        assert!(rt.state.by_state());
        assert!(relaunch(&rt.state).by_state());
    }
}

#[test]
fn disclosure_rows_and_segments_work_from_the_keyboard() {
    let mut rt = settings_at(SettingsSection::Terminal, 1., (1440., 1000.));
    press(&mut rt, Key::Tab); // Close
    press(&mut rt, Key::Tab); // Font family
    assert!(focused(&rt).unwrap().ends_with("font-choose"));
    press(&mut rt, Key::Enter);
    assert!(matches!(kind(&rt), Some(PanelKind::Fonts(_))));
    press(&mut rt, Key::Escape);
    assert!(matches!(kind(&rt), Some(PanelKind::Settings)));

    // A host's default shell is a row that opens its form, showing what is set.
    assert!(
        element_text(&rt, "host-shell:0").contains(&"Server default".to_owned()),
        "{:?}",
        element_text(&rt, "host-shell:0")
    );
    // Terminal now includes cursor and selection cards; bring the shell row into view.
    rt.update(|_, tx| tx.scroll_center("host-shell:1"));
    settle(&mut rt);
    click(&mut rt, "host-shell:1");
    assert!(matches!(
        kind(&rt),
        Some(PanelKind::Form(Form::HostShell(1)))
    ));
    press(&mut rt, Key::Escape);

    // Segments: Tab reaches the selected one, arrows move, Space picks.
    click(&mut rt, "settings-section:interface");
    settle(&mut rt);
    let density = rect(&rt, "pane-density");
    let tabs = rect(&rt, "tab-position");
    assert!(
        close(density[0] + density[2], tabs[0] + tabs[2]) && close(density[2] / 2., tabs[2] / 3.),
        "same trailing edge and segment width: {density:?} {tabs:?}"
    );
    assert!(!rt.state.settings.vertical_tabs);
    // Panes includes two fading switches; the following group may now be below the fold.
    rt.update(|_, tx| tx.scroll_center("tab-position"));
    settle(&mut rt);
    let sidebar = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "radio" && e.label.as_deref() == Some("Sidebar"))
        .expect("the Sidebar segment")
        .rect;
    rt.pointer_down(sidebar[0] + 4., sidebar[1] + 4.);
    rt.pointer_up(sidebar[0] + 4., sidebar[1] + 4.);
    settle(&mut rt);
    assert!(rt.state.settings.vertical_tabs, "the whole segment presses");
    press(&mut rt, Key::Left);
    press(&mut rt, Key::Text(" ".into()));
    assert!(
        !rt.state.settings.vertical_tabs,
        "Left then Space picks Top"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn a_long_page_scrolls_with_a_thumb_and_a_short_one_has_none() {
    let rt = settings_at(SettingsSection::Shortcuts, 1., (1440., 1000.));
    let [x, y, w, h] = rt.state.settings_fx.thumb.get();
    let scroll = rect(&rt, "settings-scroll:shortcuts");
    assert!(w > 0. && h >= 24. && h < scroll[3], "a thumb: {w} x {h}");
    assert!(x + w <= scroll[2] && y >= 0., "inside the page: {x}, {y}");

    let rt = settings_at(SettingsSection::About, 1., (1440., 1000.));
    assert_eq!(
        rt.state.settings_fx.thumb.get(),
        [0.; 4],
        "nothing to scroll"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// The drawn text `words`, and where.
fn text_rects(rt: &Runtime<Workspace>, words: &str) -> Vec<[f32; 4]> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.text.as_deref() == Some(words))
        .map(|e| e.rect)
        .collect()
}

#[test]
fn a_long_row_label_is_cut_short_before_its_value() {
    let label = "unix:///home/someone/.cache/a-rather-long-directory/run/rex/server.sock";
    assert!(label.len() >= 60);
    let mut ws = workspace_hosts(2);
    ws.settings.hosts[1].label = label.into();
    ws.perform(Intent::Settings, &mut rune::Tx::default());
    ws.open_section(SettingsSection::Terminal);
    let mut rt = runtime_at(ws, (1280., 800.));
    settle(&mut rt);

    let row = rect(&rt, "host-shell:1");
    let name = text_rects(&rt, label);
    assert_eq!(name.len(), 1, "the label is drawn once");
    let name = name[0];
    // The row's value: the "Server default" on this row, not the one on the row above.
    let value = text_rects(&rt, "Server default")
        .into_iter()
        .find(|v| v[1] >= row[1] && v[1] + v[3] <= row[1] + row[3])
        .expect("the row's value");
    assert!(
        name[0] + name[2] <= value[0] - 8.,
        "the label ends before the value: {name:?} then {value:?}"
    );
    assert!(
        name[0] >= row[0] && value[0] + value[2] <= row[0] + row[2],
        "both are inside the row: {name:?} {value:?} in {row:?}"
    );
    // A short label takes only its own width and the value keeps the same trailing edge.
    let short = rect(&rt, "host-shell:0");
    let other = text_rects(&rt, "Server default")
        .into_iter()
        .find(|v| v[1] >= short[1] && v[1] + v[3] <= short[1] + short[3])
        .expect("the first row's value");
    assert!(close(other[0] + other[2], value[0] + value[2]));
    std::fs::remove_file(&rt.state.settings_path).ok();
}

/// `scripts/remote-control-acceptance.py` clicks Remote Hosts in Settings by window
/// coordinates, under a real pointer in a 1440 by 900 window. Nothing else runs that script
/// here, so this holds its click to the row it means.
#[test]
fn the_acceptance_scripts_settings_click_lands_on_remote_hosts() {
    let script = include_str!("../../scripts/remote-control-acceptance.py");
    let line = script
        .lines()
        .find(|l| l.contains(r#"desk.x("mousemove", "--window", window, "#))
        .expect("the script's Settings click");
    let numbers: Vec<f32> = line
        .trim_end_matches(')')
        .rsplit(", ")
        .take(2)
        .map(|n| n.trim().parse().expect("a coordinate"))
        .collect();
    let (x, y) = (numbers[1], numbers[0]);
    let rt = settings_at(SettingsSection::Interface, 1., (1440., 900.));
    let row = rect(&rt, "settings-section:hosts");
    assert!(
        x > row[0] + 8. && x < row[0] + row[2] - 8. && y > row[1] + 4. && y < row[1] + row[3] - 4.,
        "({x}, {y}) is well inside Remote Hosts at {row:?}"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn working_in_tabs_sits_under_activity_and_needs_it() {
    let mut rt = settings_at(SettingsSection::Notifications, 1., (1440., 1000.));
    assert!(has(&rt, "notify-tabs") && has(&rt, "notify-working-tabs"));
    assert!(!rt.state.settings.notifications.show_working_in_tabs);
    assert!(
        rect(&rt, "notify-working-tabs")[1] > rect(&rt, "notify-tabs")[1],
        "directly under Activity in tabs"
    );
    click(&mut rt, "notify-working-tabs");
    assert!(rt.state.settings.notifications.show_working_in_tabs);
    assert!(
        rt.state.settings.notifications.show_in_tabs,
        "the parent switch is unchanged"
    );

    // With Activity in tabs off, the dependent switch is disabled and keeps its choice.
    click(&mut rt, "notify-tabs");
    assert!(!rt.state.settings.notifications.show_in_tabs);
    click(&mut rt, "notify-working-tabs");
    assert!(
        rt.state.settings.notifications.show_working_in_tabs,
        "a disabled switch does nothing"
    );
    std::fs::remove_file(&rt.state.settings_path).ok();
}

#[test]
fn app_icon_picker_offers_five_icons_and_defaults_to_shell() {
    use rex_rune::settings::interface::AppIcon;
    let mut rt = settings_at(SettingsSection::Interface, 1., (1024., 700.));
    rt.update(|_, tx| tx.scroll_center("app-icons"));
    settle(&mut rt);
    assert_eq!(rt.state.settings.interface.app_icon, AppIcon::Shell);
    let tiles: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key?.strip_prefix("app-icon-").map(str::to_owned))
        .collect();
    assert_eq!(tiles, ["Bright", "Twilight", "Vibe", "Shell", "Spookie"]);
    let saved = |rt: &Runtime<Workspace>| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap()
    };
    click(&mut rt, "app-icon-Vibe");
    assert_eq!(saved(&rt)["interface"]["app_icon"], "vibe");
    assert_eq!(
        relaunch(&rt.state).settings.interface.app_icon,
        AppIcon::Vibe
    );
    press(&mut rt, Key::Right);
    assert!(focused(&rt).unwrap().contains("app-icon-Shell"));
    press(&mut rt, Key::Enter);
    assert!(saved(&rt)["interface"].get("app_icon").is_none());
    assert_eq!(
        relaunch(&rt.state).settings.interface.app_icon,
        AppIcon::Shell
    );

    // Search Settings highlights the App icon card behind its tiles, and keeps tile focus
    // when the search mark expires.
    click(&mut rt, "settings-search");
    for c in "spookie".chars() {
        press(&mut rt, Key::Text(c.to_string()));
    }
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    let found = rect(&rt, "settings-found");
    let group = rect(&rt, "app-icons");
    assert!(
        found[0] >= group[0] - 0.5 && found[1] >= group[1] - 0.5,
        "{found:?} in {group:?}"
    );
    click(&mut rt, "app-icon-Spookie");
    assert_eq!(rt.state.settings.interface.app_icon, AppIcon::Spookie);
    let active_focus = focused(&rt).unwrap();
    assert!(active_focus.contains("app-icon-Spookie"));
    rt.update(|s, tx| {
        let later = std::time::Instant::now() + std::time::Duration::from_secs(10);
        s.poll_settings(later, tx);
    });
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some(active_focus.as_str()));
}

#[test]
fn app_icon_picker_wraps_and_keeps_keyboard_navigation_at_minimum_size() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (640., 480.));
    rt.update(|_, tx| tx.scroll_center("app-icons"));
    settle(&mut rt);
    let first = rect(&rt, "app-icon-Bright");
    let second = rect(&rt, "app-icon-Shell");
    assert!(
        close(first[0], second[0]) && first[1] + first[3] <= second[1],
        "{first:?} {second:?}"
    );
    click(&mut rt, "app-icon-Vibe");
    press(&mut rt, Key::Right);
    assert!(focused(&rt).unwrap().contains("app-icon-Shell"));
}

#[test]
fn app_icon_stays_on_default_if_saving_fails() {
    let mut rt = settings_at(SettingsSection::Interface, 1., (1024., 700.));
    rt.update(|s, tx| {
        std::fs::create_dir(&s.settings_path).unwrap();
        tx.scroll_center("app-icons");
    });
    settle(&mut rt);
    click(&mut rt, "app-icon-Bright");
    assert_eq!(
        rt.state.settings.interface.app_icon,
        rex_rune::settings::interface::AppIcon::Shell
    );
}

#[test]
fn keep_tabs_in_toolbar_is_searchable_from_top_and_saved_only_when_on() {
    use rex_rune::settings::TabPosition;
    for (scale, size) in [
        (1., (640., 480.)),
        (1., (1024., 700.)),
        (1.3, (1280., 800.)),
    ] {
        let mut rt = settings_at(SettingsSection::Interface, scale, size);
        let switch = "keep-tabs-in-toolbar";
        assert_eq!(rt.state.settings.tab_position(), TabPosition::Top);
        assert!(!rt.state.settings.interface.keep_tabs_in_toolbar);

        // Searchable even while Tab position is Top.
        rt.update(|s, _| {
            s.settings_nav.search.text = "keep tabs in toolbar".into();
            s.settings_search_changed();
        });
        let hit = rt
            .state
            .settings_nav
            .hits()
            .iter()
            .position(|h| h.label == "Keep tabs in toolbar")
            .unwrap();
        rt.update(|s, tx| s.open_settings_hit(hit, tx));
        settle(&mut rt);
        let [x, y, w, h] = rect(&rt, switch);
        assert!(x > 0. && x + w <= size.0 && y > 0. && y + h <= size.1);

        click(&mut rt, switch);
        settle(&mut rt);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
        assert_eq!(saved["interface"]["keep_tabs_in_toolbar"], true);
        assert!(relaunch(&rt.state).settings.interface.keep_tabs_in_toolbar);

        for position in [TabPosition::Sidebar, TabPosition::ByState, TabPosition::Top] {
            rt.update(|s, _| s.set_tab_position(position));
            settle(&mut rt);
            assert!(rt.state.settings.interface.keep_tabs_in_toolbar);
        }

        click(&mut rt, switch);
        settle(&mut rt);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
        assert!(saved["interface"].get("keep_tabs_in_toolbar").is_none());
        assert!(!relaunch(&rt.state).settings.interface.keep_tabs_in_toolbar);
        std::fs::remove_file(&rt.state.settings_path).ok();
    }
}
