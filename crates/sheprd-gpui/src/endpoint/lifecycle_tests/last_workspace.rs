//! The workspace each window comes back to, and what is recorded of it.
use super::{
    endpoint_switch::{open_hosted, open_saved, open_saved_on, start, update},
    *,
};
use crate::{
    OwnedNavigationTarget,
    browser::{Store, scope},
    window_state::WindowState,
};

type Window = gpui::Entity<SheprdWindow>;

/// A daemon with the workspaces `ids`, each in the folder `/ID`, that shows
/// `focused`.
fn daemon(boot: &str, ids: &[&str], focused: &str) -> ClientShellSnapshot {
    let mut snapshot = snapshot();
    let (workspace, tab, pane) = (
        snapshot.workspaces.remove(0),
        snapshot.tabs.remove(0),
        snapshot.panes.remove(0),
    );
    snapshot.boot_id = boot.into();
    snapshot.agents.clear();
    snapshot.agent_order.clear();
    for id in ids {
        let (mut workspace, mut tab, mut pane) = (workspace.clone(), tab.clone(), pane.clone());
        workspace.workspace_id = (*id).into();
        workspace.label = (*id).into();
        workspace.focused = *id == focused;
        workspace.active_tab_id = format!("{id}:t1");
        tab.workspace_id.clone_from(&workspace.workspace_id);
        tab.tab_id.clone_from(&workspace.active_tab_id);
        tab.focused = workspace.focused;
        pane.workspace_id.clone_from(&workspace.workspace_id);
        pane.tab_id.clone_from(&tab.tab_id);
        pane.pane_id = format!("{id}:p1");
        pane.cwd = Some(format!("/{id}"));
        pane.focused = workspace.focused;
        snapshot.workspaces.push(workspace);
        snapshot.tabs.push(tab);
        snapshot.panes.push(pane);
    }
    snapshot.focused_workspace_id = Some(focused.into());
    snapshot.focused_tab_id = Some(format!("{focused}:t1"));
    snapshot.focused_pane_id = Some(format!("{focused}:p1"));
    snapshot
}

/// The device at `index` shows `snapshot`, with its surface.
fn shows(view: &mut SheprdWindow, index: usize, snapshot: &ClientShellSnapshot) {
    let endpoint = &mut view.endpoints[index];
    endpoint.request_surface_for_test();
    let mut state = endpoint.connection.inbox.lock().unwrap();
    state.activation = None;
    state.snapshot = Some(Arc::new(snapshot.clone()));
    state.surface = Some(surface(snapshot));
    endpoint.live = state.clone();
    if index == view.selected_endpoint {
        view.live = state.clone();
    }
}

fn saved(records: &serde_json::Value, cx: &mut gpui::TestAppContext) -> tempfile::TempDir {
    let mut records = records.clone();
    for record in records.as_array_mut().unwrap() {
        for (key, value) in [("x", 0), ("y", 0), ("width", 900), ("height", 700)] {
            record[key] = value.into();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    std::fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    cx.update(|cx| WindowState::install_at(&path, cx));
    dir
}

/// A record on `ssh:a` in the Herdr 1 workspace `id` of the process `boot-v1`.
fn on_a(id: &str) -> serde_json::Value {
    serde_json::json!({"device": "ssh:a", "workspace":
        {"id": id, "boot": "boot-v1", "folder": format!("/{id}"), "name": id}})
}

/// The workspace the window has asked its Herdr 1 for and not yet reached.
fn asked(view: &Window, cx: &mut gpui::TestAppContext) -> Option<String> {
    view.read_with(cx, |view, _| {
        match view.live.activation.as_ref()?.focus.as_ref()? {
            OwnedNavigationTarget::Workspace(id) => Some(id.clone()),
            other => panic!("asked for {other:?}"),
        }
    })
}

fn follow(view: &Window, cx: &mut gpui::TestAppContext) {
    view.update(cx, |view, cx| view.follow_workspace(cx));
}

fn recorded(cx: &mut gpui::TestAppContext) -> Vec<Option<String>> {
    cx.update(|cx| WindowState::workspaces(false, cx))
}

fn ids(ids: &[&str]) -> Vec<Option<String>> {
    ids.iter().map(|id| Some((*id).to_owned())).collect()
}

const ALL: [&str; 3] = ["w1", "w2", "w3"];

#[gpui::test]
fn three_windows_come_back_on_their_three_workspaces(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w3"), on_a("w1"), on_a("w2")]), cx);
    let mut open = Vec::new();
    for _ in 0..3 {
        let window = open_saved(cx);
        window.0.update(cx, |view, _| {
            shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        });
        assert_eq!(start(&window.0, &["a", "b"], cx), "ssh:a");
        follow(&window.0, cx);
        open.push(window);
    }
    // The second is there already and asks for nothing.
    let wanted: Vec<_> = open.iter().map(|window| asked(&window.0, cx)).collect();
    assert_eq!(wanted, [Some("w3".into()), None, Some("w2".into())]);
    // The records stand while the daemon has not answered, and after it has.
    for window in &open {
        follow(&window.0, cx);
    }
    assert_eq!(recorded(cx), ids(&["w3", "w1", "w2"]));
    for (window, id) in open.iter().zip(["w3", "w1", "w2"]) {
        window.0.update(cx, |view, _| {
            shows(view, 1, &daemon("boot-v1", &ALL, id));
        });
        follow(&window.0, cx);
        assert_eq!(asked(&window.0, cx), None);
    }
    assert_eq!(recorded(cx), ids(&["w3", "w1", "w2"]));
}

#[gpui::test]
fn the_restore_is_one_focus_request_of_the_windows_connection(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, [mut server, _other], _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    let request = loop {
        if let ClientMessage::ClientShellEndpointRequest { request, .. } = server.receive() {
            let request: serde_json::Value = serde_json::from_str(&request).unwrap();
            if request["method"] != Method::ClientShellSurfaceSet.as_str() {
                break request;
            }
        }
    };
    assert_eq!(request["method"], Method::WorkspaceFocus.as_str());
    assert_eq!(request["params"], serde_json::json!({"workspace_id": "w2"}));
    // Something else moves the window to `w3`: it stays there.
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w3"));
    });
    for _ in 0..3 {
        follow(&view, cx);
        assert_eq!(asked(&view, cx), None);
    }
    assert_eq!(recorded(cx), ids(&["w3"]));
}

#[gpui::test]
fn a_gone_workspace_leaves_what_the_daemon_shows(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w9")]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(asked(&view, cx), None);
    view.read_with(cx, |view, _| {
        assert!(view.catalog.awaited_workspace.is_none());
    });
    assert_eq!(recorded(cx), ids(&["w1"]));
}

#[gpui::test]
fn another_workspace_in_the_folder_of_a_closed_one_is_left_alone(cx: &mut gpui::TestAppContext) {
    let mut record = on_a("w2");
    record["workspace"]["folder"] = "/w3".into();
    let _dir = saved(&serde_json::json!([record]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &["w1", "w3"], "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(asked(&view, cx), None);
    assert_eq!(recorded(cx), ids(&["w1"]));
}

/// The computer was shut down, and Herdr numbered its workspaces anew.
#[gpui::test]
fn a_daemon_started_afresh_is_searched_by_folder(cx: &mut gpui::TestAppContext) {
    let mut record = on_a("w1");
    record["workspace"]["folder"] = "/w3".into();
    let _dir = saved(&serde_json::json!([record]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v2", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(asked(&view, cx).as_deref(), Some("w3"));
}

#[gpui::test]
fn a_workspace_waits_for_its_offline_device(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        view.endpoints[1].live.snapshot = None;
        // Local has a workspace of the same ID.
        shows(view, 0, &daemon("boot-v1", &ALL, "w1"));
    });
    assert_eq!(start(&view, &["a", "b"], cx), LOCAL);
    follow(&view, cx);
    assert_eq!(asked(&view, cx), None, "not on another device");
    // Nor does a choice there change the wait or the record.
    view.update(cx, |view, _| view.workspace_chosen());
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["w2"]));
    view.update(cx, |view, cx| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        view.restore_selection(cx);
        assert_eq!(view.selected_endpoint, 1);
    });
    follow(&view, cx);
    assert_eq!(asked(&view, cx).as_deref(), Some("w2"));
}

#[gpui::test]
fn a_device_that_stands_in_changes_no_record(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    // Another device comes in front, and the user did not choose it.
    view.update(cx, |view, cx| {
        assert!(view.switch_endpoint("ssh:b", cx));
        view.pending_releases.clear();
        shows(view, 2, &daemon("boot-v1", &ALL, "w3"));
        assert!(view.surface_activation_ready());
        view.follow_workspace(cx);
        assert!(view.catalog.awaited_workspace.is_some());
    });
    assert_eq!(asked(&view, cx), None);
    assert_eq!(recorded(cx), ids(&["w2"]));
}

#[gpui::test]
fn a_choice_of_the_user_ends_the_wait(cx: &mut gpui::TestAppContext) {
    let choices: [fn(&mut SheprdWindow, &mut Context<SheprdWindow>); 3] = [
        |view, cx| {
            view.navigate_endpoint("ssh:a", NavigationTarget::Workspace("w3"), cx);
        },
        |view, cx| {
            view.navigate(NavigationTarget::Tab("w3:t1"), cx);
        },
        |view, cx| view.choose_endpoint(LOCAL, cx),
    ];
    for choose in choices {
        let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
        let (view, _servers, _) = open_saved(cx);
        view.update(cx, |view, _| {
            shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        });
        start(&view, &["a", "b"], cx);
        view.update(cx, |view, cx| {
            // The surface is still on its way as the user chooses.
            view.live.surface = None;
            view.follow_workspace(cx);
            assert!(view.catalog.awaited_workspace.is_some());
            // No write of the shared file.
            view.catalog.queued_write = None;
            let live = std::mem::replace(
                &mut view.catalog,
                Catalog::new(&ConnectTarget::Socket("/unused.sock".into())),
            );
            view.catalog.window = live.window;
            view.catalog.desired = live.desired;
            view.catalog.awaited_workspace = live.awaited_workspace;
            choose(view, cx);
            assert!(view.catalog.awaited_workspace.is_none());
        });
    }
}

#[gpui::test]
fn choosing_another_device_drops_the_workspace_of_the_old_one(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w2"));
        shows(view, 2, &daemon("boot-b", &ALL, "w3"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    view.update(cx, |view, cx| {
        assert!(view.switch_endpoint("ssh:b", cx));
        view.choose_endpoint("ssh:b", cx);
    });
    assert_eq!(recorded(cx), [None]);
    view.update(cx, |view, _| {
        view.pending_releases.clear();
        shows(view, 2, &daemon("boot-b", &ALL, "w3"));
    });
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["w3"]));
}

#[gpui::test]
fn a_hosted_main_window_comes_back_on_the_first_records_workspace(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2"), on_a("w3")]), cx);
    let (main, _server, _) = open_hosted(cx);
    main.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    assert_eq!(start(&main, &["a"], cx), "ssh:a");
    follow(&main, cx);
    assert_eq!(asked(&main, cx).as_deref(), Some("w2"));
    main.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    follow(&main, cx);
    assert_eq!(recorded(cx), ids(&["w1", "w3"]));
}

#[gpui::test]
fn a_dev_launch_keeps_its_own_workspace(cx: &mut gpui::TestAppContext) {
    let mut record = on_a("w2");
    record["dev_device"] = "ssh:a".into();
    record["dev_workspace"] = on_a("w3")["workspace"].clone();
    let _dir = saved(&serde_json::json!([record]), cx);
    let dev = ConnectTarget::Session {
        name: "default".into(),
        development: true,
    };
    let (view, _servers, _) = open_saved_on(&dev, cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(asked(&view, cx).as_deref(), Some("w3"));
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["w2"]), "the normal launch's");
    assert_eq!(
        cx.update(|cx| WindowState::workspaces(true, cx)),
        ids(&["w1"])
    );
}

#[gpui::test]
fn a_file_without_workspaces_leaves_what_the_daemon_shows(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([{"device": "ssh:a"}, {}]), cx);
    let open = [open_saved(cx), open_saved(cx)];
    for (view, _, _) in &open {
        view.update(cx, |view, _| {
            shows(view, 1, &daemon("boot-v1", &ALL, "w2"));
            shows(view, 2, &daemon("boot-b", &ALL, "w3"));
        });
        start(view, &["a", "b"], cx);
        follow(view, cx);
        assert_eq!(asked(view, cx), None);
    }
    assert_eq!(recorded(cx), ids(&["w2", "w3"]));
}

/// The device's ID changes as another saved device turns out to be the same.
#[gpui::test]
fn a_merged_device_keeps_the_workspace(cx: &mut gpui::TestAppContext) {
    let mut record = on_a("w2");
    record["device"] = "ssh:old".into();
    let _dir = saved(&serde_json::json!([record]), cx);
    let (view, _servers, _) = open_saved(cx);
    let mut merged = update(&["a", "b"], None);
    merged.hosts[0].merged.push(routes::MergedProfile {
        id: "old".into(),
        target: "old".into(),
        session: "default".into(),
        enabled: true,
    });
    view.update(cx, |view, cx| {
        view.endpoints[1].live.snapshot = None;
        view.accept_catalog(&merged, cx);
    });
    assert_eq!(recorded(cx), ids(&["w2"]));
    view.update(cx, |view, cx| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        view.restore_selection(cx);
    });
    follow(&view, cx);
    assert_eq!(asked(&view, cx).as_deref(), Some("w2"));
}

/// A window on `ssh:a`, where the app keeps two workspaces, and its record in
/// the second. Its Herdr 1 answers and shows `w1`.
fn beside_kept(
    cx: &mut gpui::TestAppContext,
) -> (Window, [String; 2], (tempfile::TempDir, [Server; 2])) {
    let dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, servers, _) = open_saved(cx);
    let kept = view.update(cx, |view, cx| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        let scope = scope(&view.endpoints[1]);
        ["api", "web"].map(|name| {
            Store::update(cx, |store| {
                store.keep_workspace(&scope, name, &format!("/{name}"), true)
            })
            .unwrap()
        })
    });
    (view, kept, (dir, servers))
}

#[gpui::test]
fn a_kept_workspace_comes_back_and_is_recorded(cx: &mut gpui::TestAppContext) {
    let (view, [api, web], _held) = beside_kept(cx);
    view.update(cx, |view, cx| {
        let window = view.catalog.window.unwrap();
        let workspace = crate::window_state::Workspace {
            id: web.clone(),
            ..Default::default()
        };
        WindowState::set_workspace(window, false, "ssh:a", workspace.clone(), cx);
        view.catalog.awaited_workspace.as_mut().unwrap().workspace = workspace;
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    // Nothing is listed yet, and the record stands.
    assert_eq!(recorded(cx), [Some(web.clone())]);
    view.update(cx, |view, cx| {
        view.refresh_core_session(cx);
        view.follow_workspace(cx);
        assert_eq!(view.kept_in_front(), Some(web.as_str()));
        // Only one time: the user goes to the other one and back to Herdr 1.
        assert!(view.focus_kept_workspace(&api, cx));
        view.follow_workspace(cx);
        assert_eq!(view.kept_in_front(), Some(api.as_str()));
    });
    assert_eq!(asked(&view, cx), None);
    assert_eq!(recorded(cx), [Some(api)]);
    view.update(cx, |view, cx| {
        view.leave_kept_workspace();
        view.follow_workspace(cx);
    });
    assert_eq!(recorded(cx), ids(&["w1"]));
}

/// Its last one was closed elsewhere, so the device has no session of its core.
#[gpui::test]
fn a_device_without_kept_workspaces_records_herdr_1s(cx: &mut gpui::TestAppContext) {
    let record = serde_json::json!({"device": "ssh:a", "workspace": {"id": "space-gone"}});
    let _dir = saved(&serde_json::json!([record]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    // The store is not loaded yet, which is not an empty one.
    cx.update(|cx| {
        if cx.has_global::<Store>() {
            cx.remove_global::<Store>();
        }
    });
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["space-gone"]));
    cx.update(|cx| cx.set_global(Store::default()));
    view.update(cx, |view, cx| {
        view.endpoints[1].connection.target = ConnectTarget::Ssh {
            target: "a".into(),
            session: "default".into(),
        };
        view.refresh_core_session(cx);
        assert!(
            view.core_terminals
                .session_of(&scope(&view.endpoints[1]))
                .is_none()
        );
        view.follow_workspace(cx);
    });
    assert_eq!(asked(&view, cx), None);
    assert_eq!(recorded(cx), ids(&["w1"]));
}

/// A window whose record names a workspace of the Herdr app, which are never
/// saved: its core lists them anew each run, here `spaces` once the test lets
/// it. `front` is then the kept workspace in front, and `then` the record.
fn awaits_the_herdr_app(
    spaces: serde_json::Value,
    front: Option<&str>,
    then: &str,
    cx: &mut gpui::TestAppContext,
) {
    let saved_one = serde_json::json!({"device": "ssh:a", "workspace": {"id": "herdr-app:web"}});
    let _dir = saved(&serde_json::json!([saved_one]), cx);
    cx.update(|cx| cx.set_global(Store::default()));
    let (view, _servers, window) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    let core = tempfile::tempdir_in("/tmp").unwrap();
    let (allow, allowed) = std::sync::mpsc::channel::<()>();
    view.update(cx, |view, _| {
        let target = ConnectTarget::Ssh {
            target: "a".into(),
            session: "default".into(),
        };
        view.endpoints[1].connection.target = target.clone();
        let scope = scope(&view.endpoints[1]);
        let hub =
            crate::core_terminals::Hub::with_join(|_| Err(crate::core_terminals::Error::NotRemote));
        view.core_terminals
            .set_remote_hub_for_test(scope.clone(), target, hub);
        let host = crate::core_terminals::Host::of(&scope);
        view.connect_answering_core_for_test(&host, core.path(), move |request| {
            match request["method"].as_str()? {
                "doc.get" if request["params"]["name"] == "herdr-app" => {
                    let _ = allowed.recv();
                    Some(serde_json::json!({"version": 1, "value": {"spaces": spaces}}))
                }
                "terminal.list" => Some(serde_json::json!({"terminals": []})),
                _ => None,
            }
        });
    });
    let tick = |cx: &mut gpui::TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.poll_core_terminals(window, cx);
                    view.follow_workspace(cx);
                    view.catalog.awaited_workspace.is_some()
                })
            })
            .unwrap()
    };
    // However long it takes, the window waits and the record stands.
    for _ in 0..20 {
        assert!(tick(cx), "gave up before the list came");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(recorded(cx), ids(&["herdr-app:web"]));
    allow.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while tick(cx) {
        assert!(Instant::now() < deadline, "the list was never taken");
        std::thread::sleep(Duration::from_millis(5));
    }
    tick(cx);
    view.read_with(cx, |view, _| assert_eq!(view.kept_in_front(), front));
    assert_eq!(recorded(cx), ids(&[then]));
}

#[gpui::test]
fn a_workspace_of_the_herdr_app_comes_back_once_it_is_listed(cx: &mut gpui::TestAppContext) {
    let web = serde_json::json!([{"id": "web", "folder": "/web", "name": "web", "tabs": []}]);
    awaits_the_herdr_app(web, Some("herdr-app:web"), "herdr-app:web", cx);
}

#[gpui::test]
fn a_first_empty_list_of_the_herdr_app_ends_the_wait(cx: &mut gpui::TestAppContext) {
    awaits_the_herdr_app(serde_json::json!([]), None, "w1", cx);
}

/// The device has no core any more, so nothing will ever list it.
#[gpui::test]
fn a_device_without_a_core_ends_the_wait_for_the_herdr_app(cx: &mut gpui::TestAppContext) {
    let record = serde_json::json!({"device": "ssh:a", "workspace": {"id": "herdr-app:web"}});
    let _dir = saved(&serde_json::json!([record]), cx);
    cx.update(|cx| cx.set_global(Store::default()));
    let (view, _servers, window) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["herdr-app:web"]));
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                let target = ConnectTarget::Ssh {
                    target: "a".into(),
                    session: "default".into(),
                };
                view.endpoints[1].connection.target = target.clone();
                let scope = scope(&view.endpoints[1]);
                let hub = crate::core_terminals::Hub::with_join(|_| {
                    Err(crate::core_terminals::Error::Bridge(
                        sheprd_client::core_bridge::Error::Missing.into(),
                    ))
                });
                view.core_terminals
                    .set_remote_hub_for_test(scope.clone(), target, hub);
                let host = crate::core_terminals::Host::of(&scope);
                let deadline = Instant::now() + Duration::from_secs(5);
                while !view.core_terminals.lacks_core(&host) {
                    assert!(Instant::now() < deadline);
                    view.poll_core_terminals(window, cx);
                    std::thread::yield_now();
                }
                view.follow_workspace(cx);
            });
        })
        .unwrap();
    assert_eq!(recorded(cx), ids(&["w1"]));
}

/// Rex is off, or not in the build, so nothing will ever list its sessions.
/// What herdr-core lists, here nothing yet, does not count.
#[gpui::test]
fn a_workspace_of_rex_is_not_awaited_without_rex(cx: &mut gpui::TestAppContext) {
    let record = serde_json::json!({"device": "ssh:a", "workspace": {"id": "rex-session:s1"}});
    let _dir = saved(&serde_json::json!([record]), cx);
    cx.update(|cx| cx.set_global(Store::default()));
    let (view, _servers, _window) = open_saved(cx);
    view.update(cx, |view, _| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        let host = crate::core_terminals::Host::of(&scope(&view.endpoints[1]));
        assert!(!view.core_terminals.lacks_core(&host));
    });
    start(&view, &["a", "b"], cx);
    follow(&view, cx);
    assert_eq!(recorded(cx), ids(&["w1"]));
}

/// The first kept workspace is in front only while Herdr 1 is away.
#[gpui::test]
fn a_stand_in_for_herdr_1_is_not_recorded(cx: &mut gpui::TestAppContext) {
    let (view, [api, _], _held) = beside_kept(cx);
    start(&view, &["a", "b"], cx);
    view.update(cx, |view, cx| {
        view.refresh_core_session(cx);
        view.live.missing_installation = true;
        view.live.surface = None;
        view.follow_workspace(cx);
        assert_eq!(view.kept_in_front(), Some(api.as_str()));
        assert!(view.catalog.awaited_workspace.is_some(), "still waits");
        view.catalog.awaited_workspace = None;
        view.follow_workspace(cx);
    });
    assert_eq!(recorded(cx), ids(&["w2"]));
}

/// The poll that shows the device does the restore, before the step to a tab
/// of the workspace that goes.
#[gpui::test]
fn a_poll_restores_before_a_deferred_navigation(cx: &mut gpui::TestAppContext) {
    let _dir = saved(&serde_json::json!([on_a("w2")]), cx);
    let (view, _servers, _) = open_saved(cx);
    view.update(cx, |view, cx| {
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        let awaited = view.catalog.awaited_workspace.take();
        let window = view.catalog.window;
        // A catalog that reads no file.
        view.catalog = Catalog::new(&ConnectTarget::Socket("/unused.sock".into()));
        view.catalog.initialized = true;
        view.catalog.window = window;
        view.catalog.desired = Some("ssh:a".into());
        view.endpoints[0].detached = true;
        assert!(view.switch_endpoint("ssh:a", cx));
        view.pending_releases.clear();
        view.catalog.awaited_workspace = awaited;
        view.options = ConnectOptions::default();
        view.pending_navigation = Some(OwnedNavigationTarget::Tab("w1:t1".into()));
        shows(view, 1, &daemon("boot-v1", &ALL, "w1"));
        view.poll_endpoints(cx);
        assert!(view.pending_navigation.is_none());
    });
    assert_eq!(asked(&view, cx).as_deref(), Some("w2"));
}

/// A catalog in place of the window's own that reads and writes no file.
fn quiet_catalog(view: &mut SheprdWindow) {
    let quiet = Catalog::new(&ConnectTarget::Socket("/unused.sock".into()));
    let live = std::mem::replace(&mut view.catalog, quiet);
    view.catalog.initialized = true;
    view.catalog.window = live.window;
    view.catalog.desired = live.desired;
    view.catalog.awaited_workspace = live.awaited_workspace;
}

/// A window on `w1` with the tabs `w1:t1`, in front, and `w1:t2`, that waits
/// for a workspace of the Herdr app nobody has listed yet.
fn waits_for_web(
    cx: &mut gpui::TestAppContext,
) -> (
    Window,
    gpui::AnyWindowHandle,
    (tempfile::TempDir, [Server; 2]),
) {
    let record = serde_json::json!({"device": "ssh:a", "workspace": {"id": "herdr-app:web"}});
    let dir = saved(&serde_json::json!([record]), cx);
    cx.update(|cx| cx.set_global(Store::default()));
    let (view, servers, window) = open_saved(cx);
    view.update(cx, |view, _| shows(view, 1, &two_tabs("w1:t1")));
    start(&view, &["a", "b"], cx);
    view.update(cx, |view, cx| {
        quiet_catalog(view);
        view.options = ConnectOptions::default();
        view.follow_workspace(cx);
        assert!(view.catalog.awaited_workspace.is_some());
    });
    (view, window, (dir, servers))
}

fn two_tabs(focused: &str) -> ClientShellSnapshot {
    let mut snapshot = daemon("boot-v1", &ALL, "w1");
    let mut tab = snapshot.tabs[0].clone();
    tab.tab_id = "w1:t2".into();
    snapshot.tabs.insert(1, tab);
    for tab in &mut snapshot.tabs {
        tab.focused = tab.tab_id == focused;
    }
    snapshot.focused_tab_id = Some(focused.into());
    snapshot
}

/// The Herdr app lists the workspace now.
fn list_web(view: &Window, cx: &mut gpui::TestAppContext) {
    view.update(cx, |view, cx| {
        let scope = scope(&view.endpoints[1]);
        let web = crate::browser::HerdrSpace {
            id: "herdr-app:web".into(),
            label: "web".into(),
            custom: true,
            cwd: "/web".into(),
            tabs: Vec::new(),
        };
        let spaces = crate::browser::HerdrSpaces {
            listed: [web.id.clone()].into(),
            spaces: vec![web],
        };
        Store::update(cx, |store| store.mirror_herdr_app(&scope, &spaces));
        view.refresh_core_session(cx);
        view.follow_workspace(cx);
    });
}

/// Steps the app takes on its own, after which the window still comes back to
/// its workspace once that is listed.
#[gpui::test]
fn a_step_of_the_app_does_not_end_the_wait(cx: &mut gpui::TestAppContext) {
    type Step = fn(&mut SheprdWindow, &mut Context<SheprdWindow>);
    let second = || Some(OwnedNavigationTarget::Tab("w1:t2".into()));
    let steps: [(&str, Step, Option<OwnedNavigationTarget>); 4] = [
        (
            "the tab of the saved layout",
            |view, cx| {
                let layout =
                    r#"{"groups":[{"pick":{"kind":"herdr","id":"w1:t2"},"share":1.0}],"active":0}"#;
                let key = view.browser_key().unwrap();
                let layout = serde_json::from_str(layout).unwrap();
                view.browser.layouts.remove(&key);
                view.browser.saved.insert(key, layout);
                view.ensure_layout();
                view.reconcile_group_terminals(cx);
            },
            second(),
        ),
        (
            "a deferred tab",
            |view, cx| {
                view.endpoints[0].detached = true;
                view.pending_navigation = Some(OwnedNavigationTarget::Tab("w1:t2".into()));
                view.poll_endpoints(cx);
            },
            second(),
        ),
        (
            "the tab beside one that leaves",
            |view, cx| view.leave_tab(&crate::browser::Pick::Herdr("w1:t1".into()), cx),
            second(),
        ),
        (
            "the workspace above one that is gone",
            |view, cx| {
                shows(view, 1, &daemon("boot-v1", &ALL, "w3"));
                view.follow_removed_front(cx);
                shows(view, 1, &daemon("boot-v1", &["w1", "w2"], "w1"));
                view.follow_removed_front(cx);
            },
            Some(OwnedNavigationTarget::Workspace("w2".into())),
        ),
    ];
    for (name, step, asks) in steps {
        let (view, _, _held) = waits_for_web(cx);
        view.update(cx, |view, cx| {
            step(view, cx);
            let activation = view.live.activation.as_ref();
            assert_eq!(activation.and_then(|a| a.focus.clone()), asks, "{name}");
            // The daemon has answered.
            shows(view, 1, &two_tabs("w1:t2"));
            view.follow_workspace(cx);
        });
        assert_eq!(recorded(cx), ids(&["herdr-app:web"]), "{name}");
        list_web(&view, cx);
        view.read_with(cx, |view, _| {
            assert_eq!(view.kept_in_front(), Some("herdr-app:web"), "{name}");
        });
        assert_eq!(recorded(cx), ids(&["herdr-app:web"]), "{name}");
    }
}

/// It would bring the workspace that goes back in front.
#[gpui::test]
fn a_kept_workspace_that_comes_back_drops_a_deferred_step(cx: &mut gpui::TestAppContext) {
    let (view, _, _held) = waits_for_web(cx);
    view.update(cx, |view, _| {
        view.pending_navigation = Some(OwnedNavigationTarget::Tab("w1:t2".into()));
    });
    list_web(&view, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.kept_in_front(), Some("herdr-app:web"));
        assert!(view.pending_navigation.is_none());
    });
}

/// The user's tab waits for the surface, and the workspace is theirs already.
#[gpui::test]
fn a_tab_the_user_chooses_early_ends_the_wait(cx: &mut gpui::TestAppContext) {
    let (view, window, _held) = waits_for_web(cx);
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.live.surface = None;
                view.ensure_layout();
                let group = view.group_slots()[0].id;
                view.choose_herdr_tab(group, "w1:t2", window, cx);
                assert!(view.pending_navigation.is_some());
                assert!(view.catalog.awaited_workspace.is_none());
            });
        })
        .unwrap();
}

/// A workspace the user makes in Herdr 1 comes in front by itself, so nothing
/// may take the window away from it later.
#[gpui::test]
fn a_herdr_1_workspace_the_user_makes_ends_the_wait(cx: &mut gpui::TestAppContext) {
    type Make = fn(&mut SheprdWindow, &mut gpui::Window, &mut Context<SheprdWindow>);
    let ways: [(&str, Make); 3] = [
        ("New Workspace", |view, window, cx| {
            view.new_space_on(sheprd_backend::TerminalBackend::Herdr, window, cx);
        }),
        ("New Workspace, named first", |view, window, cx| {
            let named = "[ui]\nprompt_new_workspace_name = true\n";
            view.settings.shared =
                Some(crate::herdr_settings::Settings::parse_text(named).unwrap());
            view.new_space_on(sheprd_backend::TerminalBackend::Herdr, window, cx);
            assert!(view.menu.page.is_some());
            assert!(view.catalog.awaited_workspace.is_some(), "not made yet");
            crate::menu::workspace_tests::submit_dialog(view, window, cx);
        }),
        ("a checkout from a link", |view, window, cx| {
            // It opens on this computer, which the window then waits on.
            view.endpoints.swap(0, 1);
            view.endpoints[0].id = LOCAL.into();
            view.selected_endpoint = 0;
            view.catalog.desired = None;
            view.catalog.awaited_workspace.as_mut().unwrap().device = LOCAL.into();
            view.ask_to_open_checkout("/checkout".into(), window, cx);
            view.confirm_open_checkout(window, cx);
        }),
    ];
    for (name, make) in ways {
        let (view, window, _held) = waits_for_web(cx);
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.choose_herdr_1_for_test();
                    // The daemon has answered the steps of the start.
                    view.activation_deadline = None;
                    make(view, window, cx);
                    assert!(view.activation_deadline.is_some(), "{name}: not asked for");
                    assert!(view.catalog.awaited_workspace.is_none(), "{name}");
                });
            })
            .unwrap();
    }
}
