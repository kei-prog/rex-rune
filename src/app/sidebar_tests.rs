//! Layout and input contracts shared by all three docked sidebar modes.
use super::activity_list_tests::fixture;
use super::pane_verb_tests::rect;
use super::tab_icon_tests::element;
use super::*;
use crate::app::theme;
use rex_rune::settings::{ChromeTheme, MutedTab, TabPosition};

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..45 {
        rt.frame(1. / 60.);
    }
}

#[test]
fn overflowing_rails_keep_both_insets_the_thumb_and_the_saved_width() {
    for chrome in ["midnight", "s2-dark", "catppuccin_latte"] {
        for (size, saved, expected) in [
            ((640., 480.), 360., 200.),
            ((1024., 700.), 236., 236.),
            ((1280., 800.), 360., 360.),
        ] {
            let (mut ws, _rx) = tabbed_workspace("single");
            ws.chrome.palette = theme::palette_of(&ChromeTheme::from_id(chrome));
            ws.sidebar.set_open(true);
            ws.sidebar.drag_to(saved);
            ws.hosts[0]
                .model
                .sessions
                .extend((0..32).map(|i| session(&format!("extra-{i}"))));
            let mut rt = runtime_at(ws, size);
            settle(&mut rt);
            let [left, top, w, h] = rect(&rt, "sidebar");
            assert_eq!(w, expected, "{chrome} {size:?}");
            assert_eq!(rt.state.sidebar.width(), saved);
            assert_eq!(rt.state.area[0], left + w);
            assert_eq!(
                element(&rt, "sidebar").fill,
                theme::rgb(rt.state.chrome.palette.surface_rail)
            );
            let [x, _, width, _] = rect(&rt, "session:0:s");
            assert_eq!([x - left, left + w - x - width], [8., 8.]);
            let [_, y, _, footer] = rect(&rt, "sidebar-footer");
            assert_eq!([footer, y + footer], [38., top + h]);
            assert!(has(&rt, "sidebar-thumb"));
            // The paint-time live rect is relative to the scroller.
            let [x, y, width, height] = rt.state.sidebar_fx.thumb.get();
            let [sx, _, sw, sh] = rect(&rt, "sidebar-list");
            assert_eq!([x, width], [sw - 6., 4.]);
            assert!(height >= 16. && height < sh && y >= 0. && y + height <= sh);
            assert!(sx + x + width <= left + w);
            rt.update(|s, _| s.hosts[0].model.sessions.truncate(1));
            settle(&mut rt);
            assert!(!has(&rt, "sidebar-thumb"));
        }
    }
}

#[test]
fn dragging_back_to_the_constrained_edge_restores_the_saved_width() {
    let (mut ws, _rx) = tabbed_workspace("single");
    ws.sidebar.set_open(true);
    ws.sidebar.drag_to(360.);
    ws.save();
    let mut rt = runtime(ws);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 360.);
    rt.set_viewport((700., 600.), 1.);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 260.);
    let [left, top, width, _] = rect(&rt, "sidebar-edge");
    let (x, y) = (left + width / 2., top + 120.);
    rt.pointer_down(x, y);
    rt.pointer_move(x - 20., y);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 240.);
    rt.pointer_move(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 260.);
    assert_eq!(rt.state.sidebar.width(), 360.);
    assert_eq!(relaunch(&rt.state).sidebar.width(), 360.);
    rt.set_viewport((640., 480.), 1.);
    settle(&mut rt);
    let [left, top, width, _] = rect(&rt, "sidebar-edge");
    let (x, y) = (left + width / 2., top + 120.);
    rt.pointer_down(x, y);
    rt.pointer_move(x - 1., y);
    rt.pointer_up(x - 1., y);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 200.);
    assert_eq!(relaunch(&rt.state).sidebar.width(), 360.);
    rt.set_viewport((1024., 700.), 1.);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar")[2], 360.);
}

#[test]
fn host_create_button_keeps_the_whole_accessible_name() {
    let (mut ws, _rx) = tabbed_workspace("single");
    ws.settings.hosts[0].label = "Build · prod".into();
    ws.sidebar.set_open(true);
    let mut rt = runtime_at(ws, (640., 480.));
    for mode in [TabPosition::Top, TabPosition::ByState] {
        rt.update(|s, _| s.set_tab_position(mode));
        settle(&mut rt);
        let button = element(&rt, "host-new-session:0");
        assert_eq!(button.label.as_deref(), Some("New session on Build · prod"));
        assert_eq!(button.help, button.label);
    }
}

#[test]
fn current_rows_share_a_flat_fill_and_vertical_tabs_have_one_guide_per_session() {
    let (mut ws, _rx) = tabbed_workspace("single");
    ws.hosts[0].model.sessions.push(session("other"));
    ws.sidebar.set_open(true);
    let mut rt = runtime_at(ws, (640., 480.));
    let check = |rt: &Runtime<Workspace>, key: &str, height| {
        let row = element(rt, key);
        let fill = element(rt, "sidebar-current");
        assert_eq!(row.rect[3], height);
        assert_eq!(row.radius, 8.);
        assert_eq!(fill.rect, row.rect);
        assert_eq!(fill.radius, 8.);
        assert_eq!(fill.fill, theme::tint(0.10));
        assert_eq!(fill.border_color, Some(theme::border_strong()));
    };
    settle(&mut rt);
    check(&rt, "session:0:s", 32.);
    rt.update(|s, _| s.set_tab_position(TabPosition::Sidebar));
    settle(&mut rt);
    check(&rt, "sidebar-tab:0:s:single", 32.);
    let heading = rect(&rt, "session:0:s");
    let first = rect(&rt, "sidebar-tab:0:s:single");
    let last = rect(&rt, "sidebar-tab:0:s:split");
    assert_eq!(heading[3], 24.);
    assert_eq!(first[0] - heading[0], 14.);
    assert_eq!(
        rect(&rt, "sidebar-guide:0:s"),
        [heading[0] + 10., first[1], 1., 66.]
    );
    assert_eq!(rect(&rt, "session:0:other")[1] - last[1] - last[3], 8.);
    assert!(!has(&rt, "sidebar-guide:0:other"));
    rt.update(|s, _| s.set_tab_position(TabPosition::ByState));
    settle(&mut rt);
    let key = crate::app::terminals::terminal_key(rt.state.hosts[0].id, "s", "single");
    check(&rt, &key, 44.);
    assert_eq!(element_text(&rt, "sidebar-session-count"), ["2 terminals"]);
}

#[test]
fn collapsed_and_offline_summaries_only_read_the_cache() {
    let (mut ws, rx) = fixture();
    ws.sidebar.set_open(true);
    ws.settings.hosts[0].collapsed = true;
    ws.hosts[1].model.connected = false;
    let bells = ws.unseen_bells.clone();
    let done = ws.unseen_done.clone();
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    assert_eq!(element_text(&rt, "host-count:0"), ["3"]);
    assert_eq!(element_text(&rt, "host-word:0"), ["Needs approval"]);
    assert_eq!(
        rect(&rt, "sidebar-host-icon:0")[0],
        rect(&rt, "sidebar-host-icon:1")[0]
    );
    let [x, _, width, _] = rect(&rt, "host-word:0");
    assert!(rect(&rt, "host-count:0")[0] >= x + width + 6.);
    assert_eq!(element_text(&rt, "host-offline:1"), ["Offline"]);
    assert!(has(&rt, "session:1:s") && !has(&rt, "session-word:1:other"));
    let header = rect(&rt, "host:1");
    let retry = rect(&rt, "retry-host:1");
    assert!(
        retry[3] >= 24. && retry[1] >= header[1] && retry[1] + retry[3] <= header[1] + header[3]
    );
    rt.update(|s, _| {
        s.settings.muted_tabs.push(MutedTab {
            endpoint: s.settings.hosts[0].endpoint.clone(),
            session: "s".into(),
            window: "blocked".into(),
        })
    });
    settle(&mut rt);
    assert_eq!(element_text(&rt, "host-word:0"), ["Error"]);
    click(&mut rt, "host-disclosure:1");
    settle(&mut rt);
    assert!(has(&rt, "retry-host:1") && !has(&rt, "session:1:s"));
    assert_eq!(rt.state.unseen_bells, bells);
    assert_eq!(rt.state.unseen_done, done);
    assert!(rx.iter().all(flume::Receiver::is_empty));
    click(&mut rt, "retry-host:1");
    assert!(matches!(rx[1].try_recv(), Ok(HostCommand::Reconnect)));
    assert!(rx.iter().all(flume::Receiver::is_empty));
}

#[test]
fn offline_names_and_counts_dim_only_outside_the_current_row() {
    let (mut ws, _rx) = fixture();
    ws.chrome.palette = theme::palette_of(&ChromeTheme::from_id("catppuccin_latte"));
    ws.sidebar.set_open(true);
    for host in &mut ws.hosts {
        host.model.connected = false;
    }
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    let p = &rt.state.chrome.palette;
    let (current, stale) = (theme::rgb(p.muted_on_rail), theme::rgb(p.stale_on_rail));
    assert_ne!(current, stale);
    for (host, expected) in [(0, current), (1, stale)] {
        let prefix = format!("{}/", element(&rt, &format!("session:{host}:s")).path);
        let name = rt
            .elements()
            .into_iter()
            .find(|e| e.path.starts_with(&prefix) && e.text.as_deref() == Some("s-label"))
            .unwrap();
        assert_eq!(name.text_color, Some(expected));
        assert_eq!(
            element(&rt, &format!("session-count:{host}:s")).text_color,
            Some(expected)
        );
    }
    rt.update(|s, _| s.set_tab_position(TabPosition::Sidebar));
    settle(&mut rt);
    assert_eq!(
        element(&rt, "sidebar-tab-name:0:s:front").text_color,
        Some(current)
    );
    assert_eq!(
        element(&rt, "sidebar-tab-name:0:s:blocked").text_color,
        Some(stale)
    );
}

#[test]
fn by_state_hint_fits_inside_the_narrow_rail() {
    let (mut ws, _rx) = fixture();
    ws.set_tab_position(TabPosition::ByState);
    let mut rt = runtime_at(ws, (640., 480.));
    settle(&mut rt);
    let [left, _, width, _] = rect(&rt, "sidebar");
    let hint = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some("More terminals below"))
        .unwrap();
    let [x, _, w, _] = hint.rect;
    assert!(hint.truncate && !hint.text_cut);
    assert!(x >= left + 12. && x + w <= left + width - 12.);
}

#[test]
fn list_popups_clip_their_contents_but_not_their_shadows() {
    for activity in [true, false] {
        let (mut ws, _rx) = fixture();
        if activity {
            ws.show_activity();
        } else {
            ws.picker(false);
        }
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        let frame = element(&rt, "menu-surface");
        assert!(!frame.clips);
        let pose = rt.presented_pose("menu-surface").unwrap();
        assert!(
            pose.shadows()
                .iter()
                .any(|s| !s.inset && (!activity || [s.x, s.y, s.blur] == [0., 10., 26.]))
        );
        let body = element(&rt, "menu-content");
        assert!(body.clips && body.path.starts_with(&format!("{}/", frame.path)));
        assert_eq!(body.radius, 12.);
        assert_eq!(body.rect, frame.rect);
        for key in ["popup-search", "results-scroll"] {
            assert!(
                element(&rt, key)
                    .path
                    .starts_with(&format!("{}/", body.path))
            );
        }
    }
}

#[test]
fn only_the_sidebar_search_anchors_to_the_rail_and_dismissal_returns_all_terminal_keys() {
    for mode in [TabPosition::Top, TabPosition::Sidebar, TabPosition::ByState] {
        let (mut ws, _rx) = tabbed_workspace("single");
        ws.sidebar.set_open(true);
        ws.set_tab_position(mode);
        let (tx, rx) = flume::unbounded();
        live_terminal(&mut ws, "block:a", &tx);
        let mut rt = runtime_at(ws, (640., 480.));
        settle(&mut rt);
        let field = rect(&rt, "session-search");
        click(&mut rt, "session-search");
        settle(&mut rt);
        let menu = rect(&rt, "menu-surface");
        if mode == TabPosition::ByState {
            assert!(matches!(
                rt.state.panel.as_ref().unwrap().kind,
                PanelKind::Terminals
            ));
        } else {
            assert_eq!(menu[0], field[0]);
            assert_eq!(
                menu[1],
                field[1] + field[3] + crate::app::popups::CONTROL_GAP
            );
        }
        assert!(menu[1] + menu[3] <= 480.);
        press(&mut rt, Key::Escape);
        settle(&mut rt);
        assert!(rt.state.panel.is_none());
        assert!(sent_keys(&rx).is_empty());
        for key in [Key::Tab, Key::Text(" ".into()), Key::Enter] {
            press(&mut rt, key.clone());
            assert_eq!(focused(&rt), None, "{mode:?} {key:?}");
            assert_eq!(sent_keys(&rx).len(), 1, "{mode:?} {key:?}");
        }
        if mode != TabPosition::ByState {
            rt.update(|s, _| s.switch_or_find());
            settle(&mut rt);
            assert!(rect(&rt, "menu-surface")[1] < menu[1]);
        }
    }
}
