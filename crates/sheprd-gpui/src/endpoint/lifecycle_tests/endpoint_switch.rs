use super::*;

#[gpui::test]
fn saved_selection_waits_for_snapshot_without_overwriting_preference(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        Fixture(cx.new(|cx| crate::sidebar::layout_tests::fixture_window(window, cx)))
    });
    let view = fixture.update(cx, |fixture, _| fixture.0.clone());
    let (mut remote, _server) = connected_endpoint("ssh:saved");
    let ready = remote.live.clone();
    remote.live.snapshot = None;
    remote.initial_surface = false;
    view.update(cx, |view, cx| {
        view.catalog.desired = Some("ssh:saved".into());
        view.catalog.initialized = true;
        view.catalog.restore_pending = true;
        // The catalog and then its connection can arrive long after startup.
        view.restore_selection(cx);
        assert!(view.catalog.restore_pending);
        view.endpoints.push(remote);
        for _ in 0..10 {
            view.restore_selection(cx);
            assert_eq!(view.selected_endpoint, 0);
            assert!(view.activation_deadline.is_none());
        }
        view.endpoints[1].live = ready;
        view.restore_selection(cx);
        assert_eq!(view.selected_endpoint, 1);
        assert!(!view.catalog.restore_pending);
        assert!(view.catalog.queued_write.is_none());
        // Automatic fallback is not a user choice and must not cause a loop.
        view.switch_endpoint(LOCAL, cx);
        view.restore_selection(cx);
        assert_eq!(view.selected_endpoint, 0);
        assert_eq!(view.catalog.desired.as_deref(), Some("ssh:saved"));
        assert!(view.catalog.queued_write.is_none());
        // An explicit Local click cancels even a not-yet-ready restore.
        view.catalog.restore_pending = true;
        view.select_endpoint(LOCAL, cx);
        view.restore_selection(cx);
        assert_eq!(view.catalog.desired, None);
        assert_eq!(view.selected_endpoint, 0);
    });
}

/// Another host changing redraws the window but leaves the selected host's
/// window state alone: a split request the window is still waiting on must
/// not vanish because a different endpoint had news, and the selected host's
/// own news still arrives.
#[gpui::test]
fn another_endpoint_changing_keeps_the_selected_window_state(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        Fixture(cx.new(|cx| crate::sidebar::layout_tests::fixture_window(window, cx)))
    });
    let view = fixture.update(cx, |fixture, _| fixture.0.clone());
    let (selected, _server) = connected_endpoint("ssh:selected");
    let (other, _other_server) = connected_endpoint("ssh:other");
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            prepare_mouse(view, selected, cx);
            view.endpoints.push(other);
            view.poll_endpoints(cx);
            view.live.drag_request = Some("gpui-pending".into());

            view.endpoints[2].connection.inbox.lock().unwrap().dirty = true;
            view.poll_endpoints(cx);
            assert_eq!(view.live.drag_request.as_deref(), Some("gpui-pending"));

            view.endpoints[1].connection.inbox.lock().unwrap().error = Some("news".into());
            view.endpoints[1].connection.inbox.lock().unwrap().dirty = true;
            view.poll_endpoints(cx);
            assert_eq!(view.live.error.as_deref(), Some("news"));
        });
    });
}

#[gpui::test]
fn deferred_release_is_generation_fenced_and_local_can_escape(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        Fixture(cx.new(|cx| crate::sidebar::layout_tests::fixture_window(window, cx)))
    });
    let view = fixture.update(cx, |fixture, _| fixture.0.clone());
    for change in ["retire", "boot", "local"] {
        let (source, _source_server) = connected_endpoint("ssh:source");
        let (mut target, _target_server) = connected_endpoint("ssh:target");
        target.initial_surface = false;
        let inbox = source.connection.inbox.clone();
        let drained = source.connection.drained.clone();
        let handle = source.connection.handle.clone().unwrap();
        let mut held = inbox.lock().unwrap();
        view.update(cx, |view, cx| {
            view.pending_releases.clear();
            view.endpoints.truncate(1);
            view.endpoints[0].detached = true;
            view.endpoints.extend([source, target]);
            view.selected_endpoint = 1;
            view.reset_selected(cx);
            assert!(view.select_endpoint("ssh:target", cx));
            assert!(matches!(
                view.pending_releases[0].phase,
                ReleasePhase::Deferred(_)
            ));
            match change {
                "retire" => {
                    view.endpoints[1].stop();
                    view.endpoints[1].detached = true;
                    assert!(!Arc::ptr_eq(&inbox, &view.endpoints[1].connection.inbox));
                    assert!(handle.is_disconnected());
                }
                "boot" => {
                    Arc::make_mut(held.snapshot.as_mut().unwrap()).boot_id = "replacement".into()
                }
                _ => {
                    assert!(view.select_endpoint(LOCAL, cx));
                    assert!(view.pending_releases.is_empty());
                    assert!(handle.is_disconnected());
                }
            }
            assert!(!view.endpoints[2].initial_surface);
        });
        drop(held);
        view.update(cx, |view, cx| {
            if change == "boot" {
                project_until(view, cx, "stale source retired", |_| {
                    handle.is_disconnected()
                });
                view.endpoints[1].detached = true;
            }
        });
        wait_until(|| drained.load(Ordering::Acquire));
        if change != "local" {
            view.update(cx, |view, cx| {
                project_until(view, cx, "retired source drained", |view| {
                    view.endpoints[2].initial_surface
                });
                assert!(view.pending_releases.is_empty());
            });
        }
    }
}

#[gpui::test]
fn retiring_release_source_unblocks_destination_without_waiting_for_timeout(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        Fixture(cx.new(|cx| crate::sidebar::layout_tests::fixture_window(window, cx)))
    });
    let view = fixture.update(cx, |fixture, _| fixture.0.clone());
    for change in ["remove", "disable", "retarget", "disconnect"] {
        let (mut source, mut source_server) = connected_endpoint("ssh:source");
        let (mut target, mut target_server) = connected_endpoint("ssh:target");
        let profile = |id: &str| SavedHost {
            id: id.into(),
            label: id.into(),
            target: id.into(),
            session: "default".into(),
            enabled: true,
        };
        // These already-connected test transports stand in for SSH profiles;
        // catalog reconciliation must not try opening actual SSH connections.
        source.connection.target = ConnectTarget::Ssh {
            target: "source".into(),
            session: "default".into(),
        };
        target.connection.target = ConnectTarget::Ssh {
            target: "target".into(),
            session: "default".into(),
        };
        target.initial_surface = false;
        let drained = source.connection.drained.clone();
        let source_handle = source.connection.handle.clone().unwrap();
        view.update(cx, |view, cx| {
            view.endpoints.truncate(1);
            view.endpoints[0].detached = true;
            view.endpoints.extend([source, target]);
            view.selected_endpoint = 1;
            view.reset_selected(cx);
            view.select_endpoint("ssh:target", cx);
            assert_eq!(view.pending_releases.len(), 1);
            view.poll_endpoints(cx);
            assert!(!view.endpoints[2].initial_surface);
        });
        // The release went onto the old transport but is never acknowledged.
        assert!(matches!(
            source_server.receive(),
            ClientMessage::ClientShellFocus { focused: false }
        ));
        assert!(matches!(
            source_server.receive(),
            ClientMessage::ClientShellEndpointRequest { .. }
        ));
        view.update(cx, |view, cx| {
            let mut source_profile = profile("source");
            match change {
                "remove" => view.reconcile_catalog(vec![profile("target")], Vec::new(), cx),
                "disable" => {
                    source_profile.enabled = false;
                    view.reconcile_catalog(vec![source_profile, profile("target")], Vec::new(), cx);
                }
                "retarget" => {
                    source_profile.session = "new-session".into();
                    view.reconcile_catalog(vec![source_profile, profile("target")], Vec::new(), cx);
                }
                _ => {}
            }
            for endpoint in &mut view.endpoints {
                endpoint.retry_at = Instant::now() + Duration::from_secs(120);
            }
        });
        if change == "disconnect" {
            source_server
                .stream
                .shutdown(std::net::Shutdown::Both)
                .unwrap();
        }
        wait_until(|| drained.load(Ordering::Acquire));
        assert!(source_handle.is_disconnected());
        view.update(cx, |view, cx| {
            assert!(!view.pending_releases.is_empty());
            view.poll_endpoints(cx);
            assert!(view.pending_releases.is_empty(), "{change}");
            assert_eq!(view.endpoints[view.selected_endpoint].id, "ssh:target");
            assert!(view.endpoints[view.selected_endpoint].initial_surface);
            assert!(view.activation_deadline.unwrap() > Instant::now());
        });
        assert!(matches!(
            target_server.receive(),
            ClientMessage::ClientShellResize { .. }
        ));
        let ClientMessage::ClientShellEndpointRequest { request, .. } = target_server.receive()
        else {
            panic!("destination not activated");
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&request).unwrap()["method"],
            Method::ClientShellSurfaceSet.as_str()
        );
    }
}

pub(super) fn update(hosts: &[&str], chosen_last: Option<&str>) -> catalog::CatalogUpdate {
    catalog::CatalogUpdate {
        hosts: hosts
            .iter()
            .map(|id| routes::dedup::GroupedHost {
                canonical: tests::host(id, true),
                ssh_user: None,
                host_keys: Vec::new(),
                merged: Vec::new(),
            })
            .collect(),
        wsl: Vec::new(),
        selection: Some(chosen_last.map(str::to_owned)),
        #[cfg(feature = "cloud")]
        cloud: Some(Vec::new()),
    }
}

/// Opens the next saved window as the app does, on a catalog that reads and
/// writes no file, with the devices `ssh:a` and `ssh:b` listed.
pub(super) fn open_saved(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<SheprdWindow>,
    [Server; 2],
    gpui::AnyWindowHandle,
) {
    open_saved_on(&ConnectTarget::Local, cx)
}

/// As [`open_saved`], in a launch that connects to `target`.
pub(super) fn open_saved_on(
    target: &ConnectTarget,
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<SheprdWindow>,
    [Server; 2],
    gpui::AnyWindowHandle,
) {
    let record =
        cx.update(|cx| crate::window_state::WindowState::placement(gpui::Bounds::default(), cx).1);
    let (a, a_server) = connected_endpoint("ssh:a");
    let (b, b_server) = connected_endpoint("ssh:b");
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|cx| {
            let mut view = crate::sidebar::layout_tests::fixture_window(window, cx);
            view.catalog = Catalog::new(target);
            view.catalog.follow_record(
                window.window_handle().window_id(),
                &record
                    .as_ref()
                    .map(crate::window_state::Record::devices)
                    .unwrap_or_default(),
            );
            for mut endpoint in [a, b] {
                endpoint.initial_surface = false;
                view.endpoints.push(endpoint);
            }
            crate::window_state::WindowState::observe(record, window, cx);
            view
        });
        Fixture(view)
    });
    let view = window
        .update(cx, |fixture, _, _| fixture.0.clone())
        .unwrap();
    (view, [a_server, b_server], window.into())
}

fn saved_windows(devices: &[Option<&str>], cx: &mut gpui::TestAppContext) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let records: Vec<_> = devices
        .iter()
        .map(|device| {
            let mut record = serde_json::json!({"x": 0, "y": 0, "width": 900, "height": 700});
            if let Some(device) = device {
                record["device"] = (*device).into();
            }
            record
        })
        .collect();
    std::fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    cx.update(|cx| crate::window_state::WindowState::install_at(&path, cx));
    dir
}

fn devices(cx: &mut gpui::TestAppContext) -> Vec<Option<String>> {
    cx.update(|cx| crate::window_state::WindowState::devices(false, cx))
}

/// The device `view` shows after its first load of the saved devices, of which
/// `ssh:b` was chosen last in some window.
pub(super) fn start(
    view: &gpui::Entity<SheprdWindow>,
    hosts: &[&str],
    cx: &mut gpui::TestAppContext,
) -> String {
    view.update(cx, |view, cx| {
        view.accept_catalog(&update(hosts, Some("ssh:b")), cx);
        view.restore_selection(cx);
        assert!(view.catalog.queued_write.is_none());
        view.endpoints[view.selected_endpoint].id.clone()
    })
}

#[gpui::test]
fn each_window_comes_back_on_its_own_device(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a"), Some("ssh:b"), Some(LOCAL), None], cx);
    let mut shown = Vec::new();
    let mut open = Vec::new();
    for _ in 0..4 {
        let window = open_saved(cx);
        shown.push(start(&window.0, &["a", "b"], cx));
        open.push(window);
    }
    // The last one, from an older file, follows the device chosen last.
    assert_eq!(shown, ["ssh:a", "ssh:b", LOCAL, "ssh:b"]);
    // It keeps that one from now on, whatever another window chooses.
    let kept = ["ssh:a", "ssh:b", LOCAL, "ssh:b"].map(|id| Some(id.to_owned()));
    assert_eq!(devices(cx), kept);
}

#[gpui::test]
fn choosing_a_device_changes_only_that_windows_record(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a"), Some("ssh:b")], cx);
    let first = open_saved(cx);
    let second = open_saved(cx);
    start(&first.0, &["a", "b"], cx);
    start(&second.0, &["a", "b"], cx);
    first.0.update(cx, |view, cx| {
        assert!(view.switch_endpoint(LOCAL, cx));
        view.choose_endpoint(LOCAL, cx);
        // A further window and an older version still follow the shared file.
        assert_eq!(view.catalog.queued_write, Some(None));
    });
    assert_eq!(devices(cx), [Some(LOCAL.to_owned()), Some("ssh:b".into())]);
    second.0.update(cx, |view, cx| {
        view.choose_endpoint("ssh:a", cx);
    });
    assert_eq!(devices(cx), [Some(LOCAL.to_owned()), Some("ssh:a".into())]);
}

/// Both launches open the windows of one file, and each has its own devices.
#[gpui::test]
fn a_dev_launch_and_a_normal_one_each_come_back_on_their_own_device(cx: &mut gpui::TestAppContext) {
    use crate::window_state::WindowState;
    let dev = ConnectTarget::Session {
        name: "default".into(),
        development: true,
    };
    let dir = saved_windows(&[Some(LOCAL)], cx);
    let path = dir.path().join("windows.json");
    // What each launch shows at its start, and what the user then chooses.
    for (target, shown, chosen) in [
        // No device of its own yet: the one chosen last in its own list.
        (&dev, "ssh:b", "ssh:a"),
        (&ConnectTarget::Local, LOCAL, "ssh:b"),
        (&dev, "ssh:a", LOCAL),
        (&ConnectTarget::Local, "ssh:b", "ssh:b"),
        (&dev, LOCAL, LOCAL),
    ] {
        let (view, _servers, window) = open_saved_on(target, cx);
        assert_eq!(start(&view, &["a", "b"], cx), shown);
        view.update(cx, |view, cx| view.choose_endpoint(chosen, cx));
        // Quit, and start the next launch on the file this one wrote.
        cx.update(WindowState::quit_for_test);
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| WindowState::install_at(&path, cx));
    }
}

/// The picker, the sidebar and `sheprd` all come through here.
#[gpui::test]
fn selecting_an_endpoint_records_it(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some(LOCAL)], cx);
    let (view, _servers, window) = open_saved(cx);
    view.update(cx, |view, cx| {
        // No real catalog: selecting also starts the write of the shared file.
        view.catalog = Catalog::new(&ConnectTarget::Socket("/unused.sock".into()));
        view.catalog.window = Some(window.window_id());
        assert!(view.select_endpoint("ssh:a", cx));
        assert!(view.catalog.queued_write.is_none());
    });
    assert_eq!(devices(cx), [Some("ssh:a".to_owned())]);
}

#[gpui::test]
fn an_offline_device_is_waited_for_and_stays_recorded(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, _) = open_saved(cx);
    let ready = view.update(cx, |view, _| {
        let ready = view.endpoints[1].live.clone();
        view.endpoints[1].live.snapshot = None;
        ready
    });
    assert_eq!(start(&view, &["a", "b"], cx), LOCAL);
    assert_eq!(devices(cx), [Some("ssh:a".to_owned())]);
    view.update(cx, |view, cx| {
        view.endpoints[1].live = ready;
        view.restore_selection(cx);
        assert_eq!(view.endpoints[view.selected_endpoint].id, "ssh:a");
    });
}

#[gpui::test]
fn a_deleted_device_leaves_the_window_on_local(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:gone"), Some("unknown:kind")], cx);
    for _ in 0..2 {
        let (view, _servers, _) = open_saved(cx);
        assert_eq!(start(&view, &["a", "b"], cx), LOCAL);
        view.update(cx, |view, _| {
            assert!(!view.catalog.restore_pending);
            assert_eq!(view.catalog.desired, None);
        });
    }
}

#[gpui::test]
fn a_device_without_herdr_1_comes_back_once_its_core_answers(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, _) = open_saved(cx);
    let core = tempfile::tempdir_in("/tmp").unwrap();
    view.update(cx, |view, cx| {
        let endpoint = &mut view.endpoints[1];
        endpoint.stop();
        endpoint.connection.target = ConnectTarget::Ssh {
            target: "box.example".into(),
            session: "default".into(),
        };
        endpoint.live.snapshot = None;
        endpoint.live.status = ConnectionStatus::Connecting;
        view.accept_catalog(&update(&["a", "b"], None), cx);
        let host = crate::core_terminals::Host::of(&crate::browser::scope(&view.endpoints[1]));
        view.connect_idle_core_for_test(&host, core.path());
        // Its Herdr 1 may still answer, and then says what to show.
        view.restore_selection(cx);
        assert_eq!(view.selected_endpoint, 0);
        view.endpoints[1].live.missing_installation = true;
        view.restore_selection(cx);
        assert_eq!(view.selected_endpoint, 1);
        assert!(!view.catalog.restore_pending);
    });
}

/// Opens the main window on the first record as `embed::Host::new` does: shown
/// by a host, it has no record of its own, and keeps its device in the first.
pub(super) fn open_hosted(
    cx: &mut gpui::TestAppContext,
) -> (gpui::Entity<SheprdWindow>, Server, gpui::AnyWindowHandle) {
    use crate::window_state::WindowState;
    let (a, server) = connected_endpoint("ssh:a");
    let window = cx.add_window(|window, cx| {
        WindowState::host_main(window, cx);
        let view = cx.new(|cx| {
            let mut view = crate::sidebar::layout_tests::fixture_window(window, cx);
            view.hosted = true;
            view.catalog = Catalog::new(&ConnectTarget::Local);
            view.catalog.follow_record(
                window.window_handle().window_id(),
                &WindowState::main_devices(cx),
            );
            view.endpoints.push(a);
            view.endpoints[1].initial_surface = false;
            view
        });
        Fixture(view)
    });
    let view = window
        .update(cx, |fixture, _, _| fixture.0.clone())
        .unwrap();
    (view, server, window.into())
}

#[gpui::test]
fn a_hosted_main_window_comes_back_on_the_first_records_device(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a"), Some("ssh:b")], cx);
    let (main, _server, _) = open_hosted(cx);
    let (second, _servers, _) = open_saved(cx);
    assert_eq!(start(&main, &["a", "b"], cx), "ssh:a");
    assert_eq!(start(&second, &["a", "b"], cx), "ssh:b");
    main.update(cx, |view, cx| view.choose_endpoint(LOCAL, cx));
    assert_eq!(devices(cx), [Some(LOCAL.to_owned()), Some("ssh:b".into())]);
}

/// Starts `view` with its device `ssh:a` an SSH host that has no Herdr 1 and
/// whose herdr-core `join` reaches. Nothing has asked for that core, and no
/// saved tab needs it. Its Herdr 1 has not been found missing yet.
fn start_without_herdr_1(
    view: &gpui::Entity<SheprdWindow>,
    join: impl Fn()
        -> std::result::Result<sheprd_core_client::CoreBackend, crate::core_terminals::Error>
    + Send
    + Sync
    + 'static,
    cx: &mut gpui::TestAppContext,
) {
    let target = ConnectTarget::Ssh {
        target: "box.example".into(),
        session: "default".into(),
    };
    view.update(cx, |view, _| {
        let endpoint = &mut view.endpoints[1];
        endpoint.stop();
        endpoint.never_connect();
        endpoint.connection.target = target.clone();
        endpoint.live.snapshot = None;
        endpoint.live.status = ConnectionStatus::Connecting;
        let scope = crate::browser::scope(endpoint);
        let hub = crate::core_terminals::Hub::with_join(move |_| join());
        view.core_terminals
            .set_remote_hub_for_test(scope, target, hub);
    });
    #[cfg(feature = "tmux")]
    tmux_on_a(view, false, cx);
    assert_eq!(start(view, &["a", "b"], cx), LOCAL);
}

/// Counts the commands sent to a host, whose tmux answers when `answers`.
#[cfg(feature = "tmux")]
struct TmuxHost {
    answers: bool,
    asked: Arc<AtomicU64>,
}

#[cfg(feature = "tmux")]
impl sheprd_tmux::CommandHost for TmuxHost {
    fn with_command(
        &self,
        _script: &str,
        _persistent: bool,
        run: sheprd_tmux::CommandTask<'_>,
    ) -> std::result::Result<(), sheprd_tmux::Error> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if !self.answers {
            return Err(sheprd_tmux::Error::Invalid);
        }
        // Installed, with no session: an empty list.
        run(sheprd_client::new_command("/usr/bin/true").into())
    }
}

/// How often the tmux of `ssh:a` was asked, which answers when `answers`.
#[cfg(feature = "tmux")]
fn tmux_on_a(
    view: &gpui::Entity<SheprdWindow>,
    answers: bool,
    cx: &mut gpui::TestAppContext,
) -> Arc<AtomicU64> {
    tmux_on(view, 1, answers, cx)
}

#[cfg(feature = "tmux")]
fn tmux_on(
    view: &gpui::Entity<SheprdWindow>,
    index: usize,
    answers: bool,
    cx: &mut gpui::TestAppContext,
) -> Arc<AtomicU64> {
    let asked = Arc::new(AtomicU64::new(0));
    let host = TmuxHost {
        answers,
        asked: asked.clone(),
    };
    view.update(cx, |view, _| {
        let id = crate::core_terminals::Host::of(&crate::browser::scope(&view.endpoints[index]));
        view.core_terminals
            .set_tmux_for_test(&id, sheprd_tmux::Tmux::new(0).on_host(host));
    });
    asked
}

/// One tick of the window: its core terminals, then its devices.
fn tick(
    view: &gpui::Entity<SheprdWindow>,
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::TestAppContext,
) {
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.poll_core_terminals(window, cx);
                view.restore_selection(cx);
            });
        })
        .unwrap();
}

fn shown_after_wait(
    view: &gpui::Entity<SheprdWindow>,
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::TestAppContext,
) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        tick(view, window, cx);
        let shown = view.read_with(cx, |view, _| {
            view.endpoints[view.selected_endpoint].id.clone()
        });
        if shown != LOCAL || Instant::now() > deadline {
            return shown;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn core_dials(view: &gpui::Entity<SheprdWindow>, cx: &mut gpui::TestAppContext) -> usize {
    view.read_with(cx, |view, _| {
        let host = crate::core_terminals::Host::of(&crate::browser::scope(&view.endpoints[1]));
        view.core_terminals.hub_of(&host).unwrap().dials()
    })
}

#[gpui::test]
fn a_saved_device_with_only_herdr_core_is_joined_and_shown(cx: &mut gpui::TestAppContext) {
    for hosted in [false, true] {
        let _dir = saved_windows(&[Some("ssh:a")], cx);
        let (view, _servers, window) = if hosted {
            let (view, server, window) = open_hosted(cx);
            (view, vec![server], window)
        } else {
            let (view, servers, window) = open_saved(cx);
            (view, servers.into(), window)
        };
        let core = tempfile::tempdir_in("/tmp").unwrap();
        let socket = core.path().to_owned();
        start_without_herdr_1(
            &view,
            move || Ok(crate::core_terminals::testing::idle_core(&socket)),
            cx,
        );
        // Its Herdr 1 may still answer, and then no core is started there.
        tick(&view, window, cx);
        assert_eq!(core_dials(&view, cx), 0);
        view.update(cx, |view, _| {
            view.endpoints[1].outage = Some("refused".into());
        });
        assert_eq!(shown_after_wait(&view, window, cx), "ssh:a");
        assert_eq!(core_dials(&view, cx), 1);
        assert_eq!(devices(cx), [Some("ssh:a".to_owned())]);
    }
}

#[gpui::test]
fn a_saved_device_that_is_offline_is_not_dialled_on_every_tick(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, window) = open_saved(cx);
    start_without_herdr_1(&view, || Err(crate::core_terminals::Error::NotRemote), cx);
    view.update(cx, |view, _| {
        view.endpoints[1].outage = Some("offline".into());
    });
    for _ in 0..50 {
        tick(&view, window, cx);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(core_dials(&view, cx), 1, "a failed join waits its retry");
    view.update(cx, |view, cx| {
        assert_eq!(view.selected_endpoint, 0);
        // Once the user picks a device, nothing waits for the saved one.
        assert!(view.awaited_host().is_some());
        view.choose_endpoint(LOCAL, cx);
        assert!(view.awaited_host().is_none());
    });
}

#[cfg(feature = "tmux")]
#[gpui::test]
fn a_saved_device_with_only_tmux_is_asked_and_shown(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, window) = open_saved(cx);
    start_without_herdr_1(&view, || Err(crate::core_terminals::Error::NotBundled), cx);
    let asked = tmux_on_a(&view, true, cx);
    tick(&view, window, cx);
    assert_eq!(asked.load(Ordering::Relaxed), 0, "Herdr 1 may still answer");
    view.update(cx, |view, _| {
        view.endpoints[1].outage = Some("refused".into());
    });
    // No tab of that device is open, and none is saved.
    assert_eq!(shown_after_wait(&view, window, cx), "ssh:a");
    assert_eq!(devices(cx), [Some("ssh:a".to_owned())]);
    // Its tmux still answers, so it stays online while it is shown.
    let status = |cx: &mut gpui::TestAppContext| {
        tick(&view, window, cx);
        view.read_with(cx, |view, _| view.endpoint_status(1))
    };
    assert_eq!(status(cx), "online");
    // A device that is not shown is not asked.
    view.update(cx, |view, cx| {
        assert!(view.switch_endpoint(LOCAL, cx));
        assert!(view.shown_host_without_herdr_1().is_none());
    });
    assert_ne!(status(cx), "online");
    // One that the user chooses is asked as one the window came back to.
    view.update(cx, |view, cx| {
        view.choose_endpoint("ssh:a", cx);
        assert!(view.switch_endpoint("ssh:a", cx));
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while status(cx) != "online" {
        assert!(Instant::now() < deadline, "its tmux was never asked");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// herdr-core already says that the device is online.
#[cfg(feature = "tmux")]
#[gpui::test]
fn the_tmux_of_a_device_with_herdr_core_is_not_asked(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some(LOCAL)], cx);
    let (view, _servers, window) = open_saved(cx);
    let core = tempfile::tempdir_in("/tmp").unwrap();
    start_without_herdr_1(&view, || Err(crate::core_terminals::Error::NotRemote), cx);
    let asked = tmux_on_a(&view, true, cx);
    view.update(cx, |view, cx| {
        view.endpoints[1].outage = Some("refused".into());
        let host = crate::core_terminals::Host::of(&crate::browser::scope(&view.endpoints[1]));
        view.connect_refusing_core_for_test(&host, core.path());
        view.choose_endpoint("ssh:a", cx);
        assert!(view.switch_endpoint("ssh:a", cx));
    });
    // Longer than the time between two reads of a tmux that answers.
    let end = Instant::now() + Duration::from_millis(2_500);
    while Instant::now() < end {
        tick(&view, window, cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.endpoint_status(1)),
            "online"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}

/// A daemon's focus request can show `ssh:b` while `ssh:a` is waited for.
#[cfg(feature = "tmux")]
#[gpui::test]
fn the_shown_device_is_asked_while_another_is_waited_for(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, window) = open_saved(cx);
    start_without_herdr_1(&view, || Err(crate::core_terminals::Error::NotRemote), cx);
    let target = ConnectTarget::Ssh {
        target: "other.example".into(),
        session: "default".into(),
    };
    view.update(cx, |view, cx| {
        view.endpoints[1].outage = Some("offline".into());
        view.endpoints[2].focus_requested = true;
        view.follow_focus(window.window_id(), Instant::now(), cx);
        assert_eq!(view.selected_endpoint, 2);
        assert!(view.catalog.restore_pending, "ssh:a is still waited for");
        // Its Herdr 1 then goes away, and its tmux stays.
        let endpoint = &mut view.endpoints[2];
        endpoint.stop();
        endpoint.never_connect();
        endpoint.connection.target = target.clone();
        endpoint.live.status = ConnectionStatus::Disconnected;
        endpoint.outage = Some("connection lost".into());
        view.live = endpoint.live.clone();
        view.core_terminals.set_remote_hub_for_test(
            crate::browser::scope(&view.endpoints[2]),
            target,
            crate::core_terminals::Hub::with_join(|_| Err(crate::core_terminals::Error::NotRemote)),
        );
    });
    tmux_on(&view, 2, true, cx);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        tick(&view, window, cx);
        let status = view.read_with(cx, |view, _| view.endpoint_status(2));
        if status == "online" {
            break;
        }
        assert!(Instant::now() < deadline, "ssh:b is {status}");
        std::thread::sleep(Duration::from_millis(5));
    }
    view.read_with(cx, |view, _| {
        assert_eq!(view.selected_endpoint, 2);
        assert_ne!(view.endpoint_status(1), "online");
    });
}

/// The next look comes only after the first one's wait, as each opens a
/// connection to the host.
#[cfg(feature = "tmux")]
#[gpui::test]
fn the_tmux_of_an_offline_device_is_not_asked_again_at_once(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some("ssh:a")], cx);
    let (view, _servers, window) = open_saved(cx);
    start_without_herdr_1(&view, || Err(crate::core_terminals::Error::NotRemote), cx);
    let asked = tmux_on_a(&view, false, cx);
    view.update(cx, |view, _| {
        view.endpoints[1].outage = Some("offline".into());
    });
    // Longer than the time between two reads of a tmux that answers.
    let end = Instant::now() + Duration::from_millis(2_500);
    while Instant::now() < end {
        tick(&view, window, cx);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    view.update(cx, |view, _| {
        let host = crate::core_terminals::Host::of(&crate::browser::scope(&view.endpoints[1]));
        view.core_terminals.expire_tmux_failure_for_test(&host);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while asked.load(Ordering::Relaxed) < 2 {
        assert!(Instant::now() < deadline, "it was never asked again");
        tick(&view, window, cx);
    }
}

/// The user did not choose that device: the record keeps the one they did.
#[gpui::test]
fn a_switch_that_a_daemon_asks_for_is_not_recorded(cx: &mut gpui::TestAppContext) {
    let _dir = saved_windows(&[Some(LOCAL)], cx);
    let (view, _servers, window) = open_saved(cx);
    assert_eq!(start(&view, &["a", "b"], cx), LOCAL);
    view.update(cx, |view, cx| {
        view.endpoints[1].focus_requested = true;
        view.follow_focus(window.window_id(), Instant::now(), cx);
        assert_eq!(view.endpoints[view.selected_endpoint].id, "ssh:a");
        assert!(view.catalog.queued_write.is_none());
    });
    assert_eq!(devices(cx), [Some(LOCAL.to_owned())]);
}
