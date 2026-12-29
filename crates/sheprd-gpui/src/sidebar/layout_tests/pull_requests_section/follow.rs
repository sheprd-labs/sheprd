//! The section follows the window: a chat's update, the tick's order, and
//! what the cached sidebar is told.

use super::*;
use crate::window::host_regions::Region;
use gpui::{IntoElement, ParentElement, Styled, div};

fn other_host(pane: &str) -> Target {
    Target {
        route: Route::Ssh("host-a".into()),
        ..target(pane)
    }
}

#[gpui::test]
fn a_resting_chat_of_another_host_gives_no_row_under_this_host(cx: &mut TestAppContext) {
    // Host A's chat has the pane id `p10`, as a pane of this host does.
    // This host's own chat in the same workspace is the control.
    let listing = vec![
        (other_host("p10"), vec![pull(101)]),
        (target("p11"), vec![pull(102)]),
        (target("p20"), vec![pull(999)]),
    ];
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open_listing(cx, style, (800., 900.), listing, true);
    draw(cx);
    assert_eq!(rows(cx), 1, "only this host's chat counts");
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            reconcile_for_test(
                &mut view.chats,
                vec![target("p11"), target("p20")],
                vec![other_host("p10"), target("p11"), target("p20")],
            );
            assert!(view.chats.has_resting("p10"), "host A's chat rests");
        })
    });
    draw(cx);
    assert_eq!(rows(cx), 1, "a resting chat of host A adds no row");
    view.read_with(cx, |view, cx| {
        assert_eq!(view.pull_request_rows(cx).1, 1);
    });
}

#[gpui::test]
fn a_51st_pull_request_that_sorts_last_updates_the_count_without_a_forced_redraw(
    cx: &mut TestAppContext,
) {
    let (view, cx, mut guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        (1..=50).collect(),
        Vec::new(),
    );
    // What the chat poll and the tick do: apply the chats' updates, then
    // follow the section.
    let follow_step = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                apply_for_test(&mut view.chats);
                view.follow_pull_requests(cx);
            });
        });
    };
    // With 50 the section lists them all and has no "more" line.
    follow_step(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(rows(cx), 50);
    assert!(cx.debug_bounds("pull-requests-more").is_none());
    // The 51st sorts last, beyond the rows drawn: only the total changes.
    read_open(&view, 51, cx);
    guards[0].add_pull_request(pull(51));
    for _ in 0..400 {
        follow_step(cx);
        // A plain frame: the cached sidebar is rebuilt only if it was told.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        if cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1) == 51 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        cx.debug_bounds("pull-requests-more").is_some(),
        "the drawn section does not say 1 more"
    );
}

/// Puts the repository's branch pull request #8 on workspace `w3`, where no
/// chat runs, and brings `w3` to the front.
fn show_branch_pull_request(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            snap.focused_workspace_id = Some("w3".into());
            snap.panes.push(shell_pane("p30", "w3"));
            view.live.snapshot = Some(Arc::new(snap));
            // The tick reads the host's state back from its endpoint, and
            // takes the connection's inbox if it holds news.
            view.endpoints[0].live = view.live.clone();
            {
                let mut inbox = view.endpoints[0].connection.inbox.lock().unwrap();
                *inbox = view.live.clone();
                inbox.dirty = false;
            }
            view.endpoints[0].never_connect();
            // With no chat program to find, the tick's agent probe does not
            // redraw the window each time, as a window with one does not.
            view.chats.program = crate::chat::Program::Missing;
            let pr = crate::pull_request::fixture().unwrap();
            view.seed_chat_own_pull_request("p30", pr);
            cx.notify();
        })
    });
}

/// Makes the window safe to tick: the tick reads the host's state back from
/// its endpoint, so that state is what the window holds now; no chat
/// program is looked for; and the daemon names a chat program in each pane
/// of `panes`, so the tick's chat poll keeps the fixture's chats.
fn settle_for_tick(
    view: &Entity<SheprdWindow>,
    panes: &[(&str, &str)],
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            let model = snap.agents[0].clone();
            for (pane, workspace) in panes {
                let mut agent = model.clone();
                agent.pane_id = (*pane).into();
                agent.workspace_id = (*workspace).into();
                agent.tab_id = format!("{workspace}:t1");
                agent.tokens = vec![(
                    sheprd_chat_protocol::TOKEN.into(),
                    "0123456789abcdef0123456789abcdef".into(),
                )];
                snap.agents.push(agent);
            }
            view.live.snapshot = Some(Arc::new(snap));
            view.endpoints[0].live = view.live.clone();
            {
                let mut inbox = view.endpoints[0].connection.inbox.lock().unwrap();
                *inbox = view.live.clone();
                inbox.dirty = false;
            }
            view.endpoints[0].never_connect();
            view.chats.program = crate::chat::Program::Missing;
            cx.notify();
        })
    });
}

#[gpui::test]
fn an_unchanged_tick_does_not_rebuild_the_list(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        Vec::new(),
        Vec::new(),
    );
    // With chats off, the tick lets every fixture chat go once and then
    // leaves the window as it is.
    view.update(cx, |view, _| view.config.features.acp_chats = false);
    show_branch_pull_request(&view, cx);
    let rebuilds = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).sidebar_pull_requests_list.borrow().rebuilds)
    };
    let run = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.update(cx, |view, cx| view.tick(window, cx)));
    };
    for _ in 0..2 {
        run(cx);
    }
    draw(cx);
    assert_eq!(rows(cx), 1, "the branch's pull request");
    let settled = rebuilds(cx);
    assert!(settled > 0);
    let keys = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).sidebar_pull_requests_list.borrow().keys)
    };
    let before = keys(cx);
    run(cx);
    assert_eq!(keys(cx), before + 1, "one tick works out the key once");
    for _ in 0..2 {
        run(cx);
    }
    draw(cx);
    assert_eq!(rebuilds(cx), settled, "unchanged ticks rebuilt the list");
    // A new selection changes its sources.
    focus(&view, "w2", cx);
    view.read_with(cx, |view, cx| view.pull_request_rows(cx));
    assert!(rebuilds(cx) > settled);
}

/// What a Moonframe host draws for `Region::Sidebar`, beside the window.
struct SidebarRegionShell {
    view: Entity<SheprdWindow>,
}

impl Render for SidebarRegionShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let region = self.view.update(cx, |view, cx| {
            view.render_region(Region::Sidebar, window, cx)
        });
        div().size_full().child(region)
    }
}

#[gpui::test]
fn a_moonframe_window_has_no_section_even_in_its_sidebar_region(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (shell, cx) = cx.add_window_view(|window, cx| SidebarRegionShell {
        view: cx.new(|cx| {
            let mut view = window_of(window, cx, style, true);
            view.hosted = true;
            view
        }),
    });
    let view = shell.read_with(cx, |shell, _| shell.view.clone());
    // A chat of the workspace in front lists a pull request.
    let _guards = cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.chats
                .attach_listing_for_test(vec![(target("p10"), vec![pull(101)])])
        })
    });
    cx.simulate_resize(size(px(300.), px(900.)));
    // The tick's follow step, then the host draws `Region::Sidebar`.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.follow_pull_requests(cx));
        window.draw(cx).clear(cx);
    });
    assert!(
        cx.debug_bounds("sidebar").is_some(),
        "the region drew the sidebar"
    );
    assert!(cx.debug_bounds("pull-requests-section").is_none());
    view.read_with(cx, |view, _| {
        assert_eq!(view.sidebar_pull_requests_height.get(), 0.);
        assert!(!view.sidebar_wants_pull_requests());
        assert!(!view.sidebar_shows_pull_requests());
    });
}

#[gpui::test]
fn a_corrected_number_for_the_same_url_shows_in_the_row(cx: &mut TestAppContext) {
    let (view, cx, mut guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    let numbers = |cx: &mut VisualTestContext| -> Vec<u64> {
        cx.update(|_, cx| {
            let (drawn, _) = view.read(cx).pull_request_rows(cx);
            drawn.iter().map(|row| row.number).collect()
        })
    };
    assert_eq!(numbers(cx), [101]);
    // A later snapshot of the chat names the same address with another number.
    let mut corrected = pull(101);
    corrected.number = 7;
    guards[0].resend_listing(vec![corrected]);
    for _ in 0..400 {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                apply_for_test(&mut view.chats);
                view.follow_pull_requests(cx);
            });
        });
        if numbers(cx) == [7] {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(numbers(cx), [7]);
}

#[gpui::test]
fn the_window_tick_redraws_the_cached_sidebar_when_a_chat_lists_a_pull_request(
    cx: &mut TestAppContext,
) {
    let (view, cx, mut guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    settle_for_tick(&view, &[("p10", "w0"), ("p11", "w0"), ("p20", "w1")], cx);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    // Counts each time the sidebar view is told to redraw.
    let told = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counter = told.clone();
    cx.update(|_, cx| {
        cx.observe(&sidebar, move |_, _| counter.set(counter.get() + 1))
            .detach();
    });
    let tick = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.tick(window, cx));
            window.draw(cx).clear(cx);
        });
    };
    let total =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1);
    for _ in 0..3 {
        tick(cx);
    }
    assert_eq!(total(cx), 1, "the tick kept the chat");
    // Ticks that bring nothing new leave the cached sidebar alone. (A tick
    // that happens to cross a clock boundary may redraw it, so look for a
    // quiet one.)
    let quiet = (0..50).any(|_| {
        let before = told.get();
        tick(cx);
        told.get() == before
    });
    assert!(quiet, "every tick told the sidebar to redraw");
    // The chat lists another pull request. Only the window's tick, which
    // polls the chats, follows the section: the tick that takes the new
    // pull request in must tell the sidebar.
    read_open(&view, 102, cx);
    guards[0].add_pull_request(pull(102));
    let mut told_by_that_tick = false;
    for _ in 0..400 {
        let before = told.get();
        tick(cx);
        if total(cx) == 2 {
            told_by_that_tick = told.get() > before;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(total(cx), 2, "the chat's new pull request");
    assert!(told_by_that_tick, "the tick did not tell the sidebar");
    // The next plain frame draws it.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(rows(cx), 2);
}
