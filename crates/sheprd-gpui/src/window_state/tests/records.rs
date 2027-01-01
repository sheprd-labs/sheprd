//! What a window's record keeps beside its place: whether it is maximized or
//! in full screen.
use super::*;
use gpui::{AppContext as _, Empty, TestAppContext};

fn in_state(x: f32, state: State) -> Record {
    Record { state, ..record(x) }
}

/// Waits for the worker, without the quit that would also flush it.
fn saved(state: &WindowState, path: &Path) -> Vec<Record> {
    let writer = state.writer.as_ref().unwrap();
    for _ in 0..500 {
        if writer.written() != state_file::Written::Pending {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(writer.written(), state_file::Written::Saved);
    read(path).unwrap()
}

#[test]
fn a_file_with_places_only_opens_normal_windows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    fs::write(
        &path,
        br#"[{"x":0,"y":50,"width":900,"height":700,"display":"00000000-0000-0000-0000-000000000007"},{"x":300.0,"y":50.0,"width":900.0,"height":700.0}]"#,
    )
    .unwrap();
    let on_external = Record::from(Geometry {
        display: Some(Uuid::from_u128(7)),
        ..geometry(0.)
    });
    assert_eq!(read(&path).unwrap(), vec![on_external, record(300.)]);
}

#[test]
fn the_state_round_trips_and_builds_without_it_still_read_the_places() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let records = vec![
        in_state(0., State::Fullscreen),
        in_state(300., State::Maximized),
        record(600.),
    ];
    write(&path, &records).unwrap();
    assert_eq!(read(&path).unwrap(), records);
    let text = fs::read(&path).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(json[0]["state"], "fullscreen");
    assert_eq!(json[1]["state"], "maximized");
    assert_eq!(json[2].get("state"), None);
    // An entry was a bare `Geometry` before.
    let places: Vec<Geometry> = serde_json::from_slice(&text).unwrap();
    assert_eq!(places, [geometry(0.), geometry(300.), geometry(600.)]);
}

#[test]
fn a_record_opens_in_its_state_and_goes_back_to_its_rectangle() {
    let screen = Bounds::new(point(px(0.), px(0.)), size(px(1512.), px(982.)));
    let normal = geometry(300.).bounds();
    for (state, expected) in [
        (State::Windowed, WindowBounds::Windowed(normal)),
        (State::Maximized, WindowBounds::Maximized(normal)),
        (State::Fullscreen, WindowBounds::Fullscreen(normal)),
    ] {
        assert_eq!(in_state(300., state).window_bounds(Some(screen)), expected);
    }
    // On another screen it keeps the state, its rectangle pulled onto it.
    assert_eq!(
        in_state(5000., State::Fullscreen).window_bounds(Some(screen)),
        WindowBounds::Fullscreen(geometry(612.).bounds())
    );
}

#[test]
fn only_a_window_that_fills_its_screen_counts_as_maximized() {
    let screen = size(px(1920.), px(1040.));
    assert!(fills(screen, screen));
    assert!(fills(size(px(1900.), px(1020.)), screen));
    assert!(!fills(size(px(950.), px(1040.)), screen));
}

#[test]
fn a_further_window_opens_beside_a_full_screen_one_as_a_normal_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = stored(&dir.path().join("windows.json"), Vec::new());
    state.update(WindowId::from(1), in_state(0., State::Fullscreen));
    let next = state.next_record(Bounds::default());
    assert_eq!((next.place.x, next.place.y), (28., 78.));
    assert_eq!(next.state, State::Windowed);
}

#[test]
fn windows_not_open_again_yet_stay_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let last = vec![record(0.), in_state(300., State::Fullscreen), record(600.)];
    let mut state = stored(&path, last.clone());
    let first = state.next_record(Bounds::default());
    state.update(WindowId::from(1), first);
    assert_eq!(saved(&state, &path), last);
}

#[test]
fn a_hosted_main_window_keeps_the_first_record_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let last = vec![
        in_state(0., State::Fullscreen),
        in_state(300., State::Fullscreen),
    ];
    let mut state = stored(&path, last.clone());
    assert_eq!(state.hold_main(record(-900.)), 1);
    let second = state.next_record(Bounds::default());
    state.update(WindowId::from(1), second);
    assert_eq!(saved(&state, &path), last);
}

#[cfg(feature = "moonframe")]
#[test]
fn the_main_windows_state_is_carried_over() {
    let dir = tempfile::tempdir().unwrap();
    let hosted = dir.path().join("window.json");
    let main = in_state(40., State::Fullscreen);
    let state = stored(&dir.path().join("window-state.json"), vec![main]);
    assert!(!hosted_full_screen(&hosted));
    assert!(state.carry_over(&hosted).unwrap());
    assert!(hosted_full_screen(&hosted));
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&hosted).unwrap()).unwrap();
    assert_eq!(json["state"], "fullscreen");
    for other in [&br#"{"state":"windowed"}"#[..], b"broken"] {
        fs::write(&hosted, other).unwrap();
        assert!(!hosted_full_screen(&hosted));
    }
}

#[gpui::test]
fn a_restored_window_keeps_its_state_until_it_changes_and_saves_each_change(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let state = stored(&path, vec![in_state(0., State::Fullscreen)]);
    cx.update(|cx| cx.set_global(state));
    let opened = cx.update(|cx| {
        let ((bounds, _), record) = WindowState::placement(Bounds::default(), cx);
        assert!(matches!(bounds, WindowBounds::Fullscreen(_)));
        record
    });
    let window = cx.add_window(|window, cx| {
        WindowState::observe(opened, window, cx);
        Empty
    });
    let states = |cx: &mut TestAppContext| -> Vec<State> {
        cx.run_until_parked();
        cx.update(|cx| {
            saved(cx.global::<WindowState>(), &path)
                .iter()
                .map(|record| record.state)
                .collect()
        })
    };
    // Not in full screen yet: the platform enters it once the window is open.
    cx.update_window(window.into(), |_, window, cx| window.bounds_changed(cx))
        .unwrap();
    assert_eq!(states(cx), [State::Fullscreen]);
    let toggle = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .unwrap();
    };
    toggle(cx);
    assert_eq!(states(cx), [State::Fullscreen]);
    // A test window has no AppKit window to say so.
    #[cfg(target_os = "macos")]
    cx.update(|cx| {
        let id = window.window_id();
        assert!(WindowState::awaits(id, cx));
        cx.global_mut::<WindowState>().entered(id);
        assert!(!WindowState::awaits(id, cx));
    });
    toggle(cx);
    assert_eq!(states(cx), [State::Windowed]);
    toggle(cx);
    assert_eq!(states(cx), [State::Fullscreen]);
}

#[test]
fn a_refused_state_stays_saved_until_the_window_is_moved_or_resized() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let resized = Record::from(Geometry {
        width: 1000.,
        ..geometry(0.)
    });
    for wanted in [State::Fullscreen, State::Maximized] {
        for changed in [record(20.), resized.clone()] {
            let mut state = stored(&path, Vec::new());
            state.open(id, in_state(0., wanted), record(0.));
            // macOS reports the state for a moment as it refuses it.
            state.update(id, in_state(0., wanted));
            state.update(id, record(0.));
            assert_eq!(saved(&state, &path), [in_state(0., wanted)]);
            state.update(id, changed.clone());
            assert_eq!(saved(&state, &path), std::slice::from_ref(&changed));
            // Nothing is awaited any more.
            state.update(id, in_state(0., wanted));
            state.update(id, record(0.));
            assert_eq!(saved(&state, &path), [record(0.)]);
        }
    }
}

#[test]
fn a_state_entered_once_is_followed_from_then_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let mut state = stored(&path, Vec::new());
    state.open(id, in_state(0., State::Fullscreen), record(0.));
    state.entered(id);
    state.update(id, in_state(0., State::Fullscreen));
    assert_eq!(saved(&state, &path), [in_state(0., State::Fullscreen)]);
    state.update(id, record(0.));
    assert_eq!(saved(&state, &path), [record(0.)]);
}

#[test]
fn a_refused_state_keeps_the_display_a_locked_screen_does_not_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let on = |display: u128| Record {
        state: State::Fullscreen,
        devices: Devices::default(),
        place: Geometry {
            display: Some(Uuid::from_u128(display)),
            ..geometry(0.)
        },
    };
    let id = WindowId::from(1);
    let mut state = stored(&path, Vec::new());
    state.open(id, on(7), record(0.));
    state.update(id, record(0.));
    assert_eq!(saved(&state, &path), [on(7)]);
    // One it does name is where the window now is.
    let mut now = on(8);
    now.state = State::Windowed;
    state.update(id, now);
    assert_eq!(saved(&state, &path), [on(8)]);
}

#[gpui::test]
fn full_screen_that_never_fills_the_screen_was_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let state = stored(&path, vec![in_state(0., State::Fullscreen)]);
    cx.update(|cx| cx.set_global(state));
    let opened = cx.update(|cx| WindowState::placement(Bounds::default(), cx).1);
    let window = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        WindowState::observe(opened, window, cx);
        Empty
    });
    // The window reports full screen at its normal size, then falls back.
    for fullscreen in [true, false] {
        window
            .update(cx, |_, window, _| {
                window.toggle_fullscreen();
                assert_eq!(window.is_fullscreen(), fullscreen);
            })
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let records = saved(cx.global::<WindowState>(), &path);
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].state, State::Fullscreen);
        });
    }
}

/// The window covers the screen from the start of the animation, which macOS
/// can still break off.
#[cfg(target_os = "macos")]
#[gpui::test]
fn covering_the_screen_is_not_yet_full_screen_on_macos(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let state = stored(&path, vec![in_state(0., State::Fullscreen)]);
    cx.update(|cx| cx.set_global(state));
    let opened = cx.update(|cx| WindowState::placement(Bounds::default(), cx).1);
    // As large as the test display.
    let window = cx.add_window(|window, cx| {
        WindowState::observe(opened, window, cx);
        Empty
    });
    for fullscreen in [true, false] {
        window
            .update(cx, |_, window, cx| {
                window.toggle_fullscreen();
                assert_eq!(window.is_fullscreen(), fullscreen);
                let display = window.display(cx).unwrap().visible_bounds();
                assert!(fills(window.bounds().size, display.size));
            })
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let records = saved(cx.global::<WindowState>(), &path);
            assert_eq!(records[0].state, State::Fullscreen);
            assert!(WindowState::awaits(window.window_id(), cx));
        });
    }
}

/// Opens a window that wants full screen and is refused, does `change` to it
/// while the second request waits, and says whether that request then ran.
#[cfg(target_os = "macos")]
fn asked_again(
    hosted: bool,
    change: impl FnOnce(gpui::AnyWindowHandle, &mut TestAppContext),
    cx: &mut TestAppContext,
) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let state = stored(
        &dir.path().join("windows.json"),
        vec![in_state(0., State::Fullscreen)],
    );
    cx.update(|cx| cx.set_global(state));
    let opened = cx.update(|cx| WindowState::placement(Bounds::default(), cx).1);
    let window = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        crate::opening::enter_full_screen(window, cx);
        if hosted {
            WindowState::observe_hosted(window, cx);
        } else {
            WindowState::observe(opened, window, cx);
        }
        Empty
    });
    cx.run_until_parked();
    change(window.into(), cx);
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    cx.run_until_parked();
    window
        .update(cx, |_, window, _| window.is_fullscreen())
        .unwrap()
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_hosted_window_resized_meanwhile_is_not_asked_again(cx: &mut TestAppContext) {
    let resize = |window, cx: &mut TestAppContext| {
        cx.simulate_window_resize(window, size(px(1000.), px(700.)));
    };
    assert!(!asked_again(true, resize, cx));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_classic_window_resized_meanwhile_is_not_asked_again(cx: &mut TestAppContext) {
    let resize = |window, cx: &mut TestAppContext| {
        cx.simulate_window_resize(window, size(px(1000.), px(700.)));
    };
    assert!(!asked_again(false, resize, cx));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_hosted_window_left_alone_is_asked_again(cx: &mut TestAppContext) {
    assert!(asked_again(true, |_, _| {}, cx));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_classic_window_left_alone_is_asked_again(cx: &mut TestAppContext) {
    assert!(asked_again(false, |_, _| {}, cx));
}

#[test]
fn a_hosted_window_ends_its_wait_as_the_others_do_and_is_never_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let mut state = stored(&path, vec![record(600.)]);
    state.hold_main(record(0.));
    state.update(WindowId::from(2), record(300.));
    let expected = [record(600.), record(300.)];
    assert_eq!(saved(&state, &path), expected);
    for changed in [
        record(20.),
        Record::from(Geometry {
            width: 1000.,
            ..geometry(0.)
        }),
    ] {
        state.hosted = Some(Live::open(id, in_state(0., State::Fullscreen), record(0.)));
        state.update(id, record(0.));
        assert!(state.hosted.as_ref().unwrap().awaited);
        state.update(id, changed);
        assert!(!state.hosted.as_ref().unwrap().awaited);
    }
    state.closed(id);
    assert!(state.hosted.is_none());
    assert_eq!(state.live.len(), 1);
    assert_eq!(saved(&state, &path), expected);
}

/// A window at the same rectangle on `display`, as macOS reports it.
fn on_display(display: Option<u128>, state: State) -> Record {
    Record {
        state,
        devices: Devices::default(),
        place: Geometry {
            display: display.map(Uuid::from_u128),
            ..geometry(0.)
        },
    }
}

#[test]
fn a_move_to_another_display_ends_the_wait_at_the_same_rectangle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let wanted = on_display(Some(7), State::Fullscreen);
    let before = on_display(Some(7), State::Windowed);
    let moved = on_display(Some(8), State::Windowed);

    let mut state = stored(&path, Vec::new());
    state.open(id, wanted.clone(), before.clone());
    state.update(id, moved.clone());
    assert!(!state.live[0].awaited);
    assert_eq!(saved(&state, &path), std::slice::from_ref(&moved));

    let mut state = stored(&path, Vec::new());
    state.hosted = Some(Live::open(id, wanted, before));
    state.update(id, moved);
    assert!(!state.hosted.unwrap().awaited);
}

#[test]
fn an_unknown_display_is_no_move() {
    let wanted = on_display(Some(7), State::Fullscreen);
    let now = |display| on_display(display, State::Windowed);
    // Locked and unlocked again.
    let mut live = Live::open(WindowId::from(1), wanted.clone(), now(Some(7)));
    for display in [None, Some(7)] {
        live.follow(now(display));
        assert!(live.awaited);
        assert_eq!(live.record, wanted);
    }
    // The display it was on before the lock still counts.
    live.follow(now(None));
    live.follow(now(Some(8)));
    assert!(!live.awaited);
    // Opened while locked: the first display named is no move.
    let mut live = Live::open(WindowId::from(1), wanted, now(None));
    live.follow(now(Some(8)));
    assert!(live.awaited);
}

#[test]
fn opening_elsewhere_as_the_saved_display_is_gone_is_no_move() {
    let wanted = on_display(Some(7), State::Fullscreen);
    let now = on_display(Some(8), State::Windowed);
    let mut live = Live::open(WindowId::from(1), wanted, now.clone());
    live.follow(now);
    assert!(live.awaited);
    assert_eq!(live.record, on_display(Some(8), State::Fullscreen));
}

/// Linux and Windows may show the window in its state before it is observed.
#[gpui::test]
fn a_state_entered_before_the_first_look_is_followed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let mut state = stored(&path, vec![in_state(0., State::Fullscreen)]);
    state.by_size = true;
    cx.update(|cx| cx.set_global(state));
    let opened = cx.update(|cx| WindowState::placement(Bounds::default(), cx).1);
    // As large as the test display.
    let window = cx.add_window(|_, _| Empty);
    window
        .update(cx, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    // Its own report of that is over before anyone listens.
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            WindowState::observe(opened, window, cx);
        })
        .unwrap();
    let state = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update(|cx| saved(cx.global::<WindowState>(), &path)[0].state)
    };
    assert_eq!(state(cx), State::Fullscreen);
    // The first change reported is the person leaving full screen.
    window
        .update(cx, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    assert_eq!(state(cx), State::Windowed);
}

fn on_device(x: f32, device: &str) -> Record {
    Record {
        devices: Devices::normal(Some(device)),
        ..record(x)
    }
}

#[test]
fn the_device_round_trips_and_a_file_without_one_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let records = vec![
        on_device(0., "local"),
        on_device(300., "ssh:a"),
        record(600.),
    ];
    write(&path, &records).unwrap();
    assert_eq!(read(&path).unwrap(), records);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json[0]["device"], "local");
    assert_eq!(json[2].get("device"), None);
    fs::write(
        &path,
        br#"[{"x":0,"y":50,"width":900,"height":700,"state":"fullscreen"}]"#,
    )
    .unwrap();
    assert_eq!(read(&path).unwrap(), [in_state(0., State::Fullscreen)]);
}

#[test]
fn a_device_is_saved_at_once_and_outlives_moves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let mut state = stored(&path, vec![record(600.)]);
    state.update(id, record(0.));
    state.put_on(id, false, "ssh:a");
    assert_eq!(saved(&state, &path), [on_device(0., "ssh:a"), record(600.)]);
    state.update(id, record(20.));
    assert_eq!(saved(&state, &path)[0], on_device(20., "ssh:a"));
    // A further window opens beside it, but on no device of its own yet.
    state.restored.clear();
    assert_eq!(
        state.next_record(Bounds::default()).devices,
        Devices::default()
    );
    // One not kept here changes nothing.
    state.put_on(WindowId::from(9), false, "ssh:b");
    assert_eq!(saved(&state, &path)[0], on_device(20., "ssh:a"));
}

#[test]
fn a_hosted_main_windows_device_is_in_the_first_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let main = WindowId::from(1);
    let mut state = stored(
        &path,
        vec![on_device(0., "ssh:a"), on_device(300., "local")],
    );
    state.main = Some(main);
    state.hold_main(record(-900.));
    assert_eq!(
        state.held.as_ref().unwrap().devices.get(false),
        Some("ssh:a")
    );
    let second = state.next_record(Bounds::default());
    state.open(WindowId::from(2), second, record(300.));
    state.put_on(main, false, "ssh:b");
    assert_eq!(
        saved(&state, &path),
        [on_device(0., "ssh:b"), on_device(300., "local")]
    );
}

#[test]
fn a_dev_launch_keeps_its_own_device_in_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let id = WindowId::from(1);
    let mut state = stored(&path, Vec::new());
    state.update(id, on_device(0., "ssh:a"));
    state.put_on(id, true, "ssh:dev");
    let kept = saved(&state, &path);
    assert_eq!(kept[0].devices.get(false), Some("ssh:a"));
    assert_eq!(kept[0].devices.get(true), Some("ssh:dev"));
    state.put_on(id, false, "local");
    let kept = saved(&state, &path);
    assert_eq!(kept[0].devices.get(false), Some("local"));
    assert_eq!(kept[0].devices.get(true), Some("ssh:dev"));
}

/// The largest file the app can write, of texts that JSON doubles.
#[test]
fn the_most_windows_with_the_longest_texts_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let most = "\"".repeat(1024);
    let workspace = || Workspace {
        id: most.clone(),
        boot: Some(most.clone()),
        folder: Some("\"".repeat(4096)),
        branch: Some(most.clone()),
        name: most.clone(),
    };
    let mut devices = Devices::default();
    for development in [false, true] {
        assert!(devices.set(development, &most));
        assert!(devices.set_workspace(development, &most, workspace()));
    }
    let record = Record {
        place: Geometry {
            x: -1.175_494_4e-38,
            y: -1.175_494_4e-38,
            width: 1.175_494_4e-38,
            height: 1.175_494_4e-38,
            display: Some(Uuid::from_u128(u128::MAX)),
        },
        state: State::Fullscreen,
        devices,
    };
    let windows = vec![record; MAX_WINDOWS];
    write(&path, &windows).unwrap();
    let size = fs::metadata(&path).unwrap().len();
    println!("worst case {size} of {MAX_FILE_BYTES} bytes");
    assert!(size <= MAX_FILE_BYTES);
    // Nor is the limit much more than that.
    assert!(MAX_FILE_BYTES - size < MAX_FILE_BYTES / 50);
    assert_eq!(read(&path).unwrap(), windows);
}

/// A new Herdr 1 process gave other IDs, so only the folder finds it.
#[test]
fn a_workspace_in_a_long_folder_is_found_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let workspace = |id: &str, boot: &str, folder: &str| Workspace {
        id: id.into(),
        boot: Some(boot.into()),
        folder: Some(folder.into()),
        ..Default::default()
    };
    let deep = format!("/{}", "deep/".repeat(224))[..1118].to_owned();
    // 2,807 bytes in JSON, which writes a line feed as two.
    let line_feeds = format!("/{}abcdef", "\n".repeat(1400));
    assert_eq!(line_feeds.len(), 1407);
    for folder in [deep, line_feeds] {
        let mut window = record(0.);
        assert!(window.devices.set(false, "ssh:a"));
        let shown = workspace("w1", "one", &folder);
        assert!(window.devices.set_workspace(false, "ssh:a", shown));
        write(&path, &[window]).unwrap();
        let windows = read(&path).unwrap();
        let saved = windows[0].devices.workspace(false).unwrap();
        let listed = [
            workspace("w1", "two", "/web"),
            workspace("w7", "two", &folder),
        ];
        assert_eq!(saved.find(&listed), Some(&listed[1]));
    }
}

#[test]
fn a_text_too_long_to_keep_costs_no_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let long = "x".repeat(1025);
    let place = serde_json::json!({"x": 0, "y": 50, "width": 900, "height": 700});
    let with = |device: &str, id: &str, boot: &str| {
        let mut record = place.clone();
        record["device"] = device.into();
        record["workspace"] = serde_json::json!({"id": id, "boot": boot});
        record
    };
    let file = [
        with("ssh:a", &long, "one"),
        with("ssh:a", "w1", &long),
        with(&long, "w1", "one"),
        with("ssh:a", "w1", "one"),
    ];
    fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    let windows = read(&path).unwrap();
    let kept: Vec<_> = windows
        .iter()
        .map(|record| {
            let workspace = record.devices.workspace(false);
            (record.devices.get(false), workspace.map(|w| w.id.as_str()))
        })
        .collect();
    let a = Some("ssh:a");
    assert_eq!(kept, [(a, None), (a, None), (None, None), (a, Some("w1"))]);
}

#[test]
fn an_id_too_long_to_keep_replaces_the_one_before_it_by_none() {
    let long = "x".repeat(1025);
    let workspace = |id: &str, boot: &str| Workspace {
        id: id.into(),
        boot: Some(boot.into()),
        ..Default::default()
    };
    for unfit in [workspace(&long, "one"), workspace("w2", &long)] {
        let mut devices = Devices::default();
        assert!(devices.set(false, "ssh:a"));
        assert!(devices.set_workspace(false, "ssh:a", workspace("w1", "one")));
        assert!(devices.set_workspace(false, "ssh:a", unfit.clone()));
        assert_eq!(devices.workspace(false), None);
        // Nothing to save again at the next poll.
        assert!(!devices.set_workspace(false, "ssh:a", unfit));
        assert!(devices.set(false, &long));
        assert_eq!(devices.get(false), None);
        assert!(!devices.set(false, &long));
    }
}
